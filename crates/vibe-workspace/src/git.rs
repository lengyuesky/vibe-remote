use crate::{Workspace, path_str, text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;

const MAX_OUTPUT: usize = 512 * 1024;

fn read_bounded(mut stream: impl Read) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    stream
        .by_ref()
        .take(MAX_OUTPUT as u64 + 1)
        .read_to_end(&mut output)?;
    std::io::copy(&mut stream, &mut std::io::sink())?;
    Ok(output)
}

fn run(cwd: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    // Git variables exported by a hook, IDE or parent shell must not redirect the selected repository.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        cmd.env_remove(name);
    }
    let mut child = cmd
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_PAGER", "cat")
        .args([
            "--literal-pathspecs",
            "-c",
            "color.ui=false",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("启动 Git 失败，请检查 Git 是否已安装")?;
    let out = child.stdout.take().context("Git 输出不可用")?;
    let err = child.stderr.take().context("Git 错误流不可用")?;
    let stdout = thread::spawn(move || read_bounded(out));
    let stderr = thread::spawn(move || read_bounded(err));
    let Some(status) = child.wait_timeout(Duration::from_secs(120))? else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("Git 操作超时，请检查仓库的实际状态");
    };
    let stdout = stdout
        .join()
        .map_err(|_| anyhow::anyhow!("Git 输出接收失败"))??;
    let stderr = stderr
        .join()
        .map_err(|_| anyhow::anyhow!("Git 错误接收失败"))??;
    if !status.success() {
        let reason = String::from_utf8_lossy(&stderr);
        if reason.contains("://") || reason.contains("@") {
            bail!("Git 无法完成请求，请在主机检查远端与身份配置");
        }
        bail!(
            "Git 操作失败 {}",
            reason.trim().chars().take(800).collect::<String>()
        );
    }
    ensure!(
        stdout.len() <= MAX_OUTPUT,
        "Git 输出过大，请缩小范围或使用原生终端"
    );
    String::from_utf8(stdout).context("Git 输出包含非 UTF-8 路径或内容")
}

fn branch(root: &Path, name: &str) -> Result<()> {
    ensure!(!name.starts_with('-') && name != "HEAD", "无效的分支名称");
    run(root, &["check-ref-format", &format!("refs/heads/{name}")])?;
    Ok(())
}

fn selected_files<'a>(args: &'a Value, root: &Path) -> Result<Vec<&'a str>> {
    let selected = args["files"].as_array().context("请选择文件")?;
    ensure!(
        !selected.is_empty() && selected.len() <= 500,
        "请选择 1 至 500 个文件"
    );
    selected
        .iter()
        .map(|item| {
            let name = item.as_str().context("路径无效")?;
            check_file(root, name)?;
            Ok(name)
        })
        .collect()
}

fn check_file(root: &Path, name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.contains('\0')
            && Path::new(name)
                .components()
                .all(|c| matches!(c,Component::Normal(v) if !v.eq_ignore_ascii_case(".git"))),
        "请选择仓库范围内的文件"
    );
    let path = root.join(name);
    let parent = path.parent().context("请选择仓库文件")?;
    let first = parent
        .ancestors()
        .find(|p| p.exists())
        .context("目录不存在")?;
    ensure!(
        dunce::canonicalize(first)?.starts_with(root),
        "文件路径已离开该工作区"
    );
    ensure!(!path.is_dir(), "应选择具体文件");
    Ok(())
}

fn valid_remote(value: &str) -> bool {
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) || value.starts_with('-') {
        return false;
    }
    if let Some(rest) = value.strip_prefix("https://") {
        return rest.split_once('/').is_some_and(|(host, path)| {
            !host.is_empty() && !host.contains('@') && !path.is_empty()
        }) && !rest.contains(['?', '#']);
    }
    let location = value.strip_prefix("ssh://").unwrap_or(value);
    let Some((account, server)) = location.split_once('@') else {
        return false;
    };
    !account.is_empty()
        && account
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !server.starts_with(['-', ':', '/'])
        && server.contains([':', '/'])
        && !server.contains('@')
        && (value.starts_with("ssh://")
            || server
                .split_once(':')
                .is_some_and(|(h, _)| !h.contains('/')))
}

fn clean(root: &Path) -> Result<()> {
    let dirty = run(
        root,
        &[
            "status",
            "--porcelain=v1",
            "--ignored",
            "--untracked-files=normal",
            "-z",
        ],
    )?;
    ensure!(
        dirty.is_empty(),
        "工作区存在未提交、未跟踪或被忽略的文件，请先在本机处理"
    );
    Ok(())
}

fn require_confirm(args: &Value) -> Result<()> {
    ensure!(args["confirm"].as_bool() == Some(true), "该操作需要确认");
    Ok(())
}

fn new_file_diff(root: &Path, name: &str) -> Result<String> {
    let path = root.join(name);
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_OUTPUT as u64,
        "文件过大或不是普通文件"
    );
    let data = fs::read_to_string(path).context("二进制文件无法展示文本差异")?;
    ensure!(!data.contains('\0'), "二进制文件无法展示文本差异");
    let mut result = format!(
        "--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{} @@\n",
        data.lines().count()
    );
    for line in data.lines() {
        result.push('+');
        result.push_str(line);
        result.push('\n');
    }
    Ok(result)
}

impl Workspace {
    fn git_path(&self, parent: &Path, value: &str) -> Result<PathBuf> {
        let raw = parent.join(value.trim_end_matches(['\r', '\n']));
        self.resolve(path_str(&raw)?).or_else(|_| {
            // Relative '..' in Git's commondir file is normal for linked worktrees.
            let resolved = dunce::canonicalize(&raw)?;
            self.resolve(path_str(&resolved)?)
        })
    }

    fn repo(&self, root: &Path) -> Result<PathBuf> {
        let dot = root.join(".git");
        let git_dir = if dot.is_file() {
            ensure!(
                dot.symlink_metadata()?.is_file() && dot.metadata()?.len() < 32768,
                "无效的 .git 索引"
            );
            let info = fs::read_to_string(&dot)?;
            self.git_path(
                root,
                info.strip_prefix("gitdir: ")
                    .context("未识别的 .git 文件")?,
            )?
        } else {
            self.resolve(path_str(&dot)?)
                .context("目录顶层不是可访问的 Git 工作区")?
        };
        ensure!(git_dir.is_dir(), "Git 元数据目录不存在");
        let common = git_dir.join("commondir");
        let shared = if common.try_exists()? {
            let common = self.resolve(path_str(&common)?)?;
            ensure!(
                common.is_file() && common.metadata()?.len() < 32768,
                "无效的 commondir"
            );
            self.git_path(&git_dir, &fs::read_to_string(common)?)?
        } else {
            git_dir.clone()
        };
        for file in [
            git_dir.join("index"),
            git_dir.join("HEAD"),
            shared.join("objects"),
            shared.join("config"),
            shared.join("refs"),
        ] {
            if file.try_exists()? {
                self.resolve(path_str(&file)?)?;
            }
        }
        let top = run(root, &["rev-parse", "--show-toplevel"])?;
        ensure!(
            self.git_path(root, &top)? == root,
            "Git 所在目录与当前项目不一致"
        );
        Ok(shared)
    }

    fn status(&self, root: &Path) -> Result<Value> {
        let output = run(
            root,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "-z",
                "--no-renames",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
            ],
        )?;
        let mut files = Vec::new();
        let mut hidden = 0;
        let mut branch = "";
        let mut head = "";
        // This is an optimistic concurrency token. Only staged changes and the
        // current commit should invalidate a confirmation, not unrelated edits.
        let mut index = DefaultHasher::new();
        for row in output.split_terminator('\0') {
            if let Some(value) = row.strip_prefix("# branch.oid ") {
                if value != "(initial)" {
                    head = value;
                    head.hash(&mut index);
                }
                continue;
            }
            if let Some(value) = row.strip_prefix("# branch.head ") {
                if value != "(detached)" {
                    branch = value;
                }
                continue;
            }
            if row.starts_with('#') {
                continue;
            }
            // Porcelain v2 terminates fields with spaces, except the final
            // path which may contain spaces or newlines and is NUL-delimited.
            let (name, xy) = if let Some(name) = row.strip_prefix("? ") {
                (name, "??")
            } else if row.starts_with("1 ") {
                let fields: Vec<_> = row.splitn(9, ' ').collect();
                ensure!(fields.len() == 9, "无法识别文件状态");
                if !fields[1].starts_with('.') {
                    // Index mode, index object ID and path.
                    (fields[4], fields[7], fields[8]).hash(&mut index);
                }
                (fields[8], fields[1])
            } else if row.starts_with("u ") {
                row.hash(&mut index);
                let name = row.splitn(11, ' ').nth(10).context("无法识别冲突路径")?;
                (name, "UU")
            } else {
                bail!("无法识别 Git 文件状态，请在终端核查");
            };
            if !self.permitted(&root.join(name))
                || check_file(root, name).is_err()
                || name
                    .split('/')
                    .any(|part| part.starts_with(".vibe-upload-"))
            {
                hidden += 1;
                continue;
            }
            ensure!(xy.is_ascii() && xy.len() == 2, "无法识别 Git 文件状态");
            let xy = xy.replace('.', " ");
            files.push(json!({"file":name,"index":&xy[..1],"work":&xy[1..]}));
        }
        let index_version = format!("{:016x}", index.finish());
        let origin = run(root, &["remote", "get-url", "--push", "origin"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| valid_remote(s) || self.resolve(s).is_ok());
        Ok(
            json!({"repo":true,"branch":branch,"origin":origin,"head":head,
            "indexVersion":index_version,"files":files,"hidden":hidden}),
        )
    }

    fn worktrees(&self, root: &Path) -> Result<Vec<Value>> {
        let output = run(root, &["worktree", "list", "--porcelain", "-z"])?;
        let mut trees = Vec::new();
        for (i, record) in output.split("\0\0").enumerate() {
            let Some(name) = record
                .split('\0')
                .next()
                .and_then(|v| v.strip_prefix("worktree "))
            else {
                continue;
            };
            let Ok(path) = self.resolve(name) else {
                continue;
            };
            let branch = record
                .split('\0')
                .find_map(|v| v.strip_prefix("branch refs/heads/"));
            let locked = record.split('\0').any(|v| v.starts_with("locked"));
            trees.push(json!({"path":path,"branch":branch,"main":i==0,"locked":locked}));
        }
        Ok(trees)
    }

    fn clone_repo(&self, args: &Value) -> Result<Value> {
        let source = text(args, "url")?;
        let dest = self.vacant(text(args, "path")?)?;
        let parent = dest.parent().context("缺少父目录")?;
        if !valid_remote(source) {
            let path = self
                .resolve(source)
                .context("请使用 HTTPS、SSH 或已授权的本地仓库路径")?;
            self.repo(&path)?;
        }
        run(
            parent,
            &["clone", "--no-local", "--", source, path_str(&dest)?],
        )?;
        self.register(&dest, false)
    }

    pub(crate) fn git(&self, method: &str, args: &Value) -> Result<Value> {
        if method == "git.clone" {
            return self.clone_repo(args);
        }
        let root = self.trusted_dir(text(args, "path")?)?;
        if method == "git.status" && !root.join(".git").try_exists()? {
            return Ok(json!({"repo":false,"files":[]}));
        }
        let common = self.repo(&root)?;
        match method {
            "git.status" => self.status(&root),
            "git.diff" => {
                let file = text(args, "file")?;
                check_file(&root, file)?;
                ensure!(self.permitted(&root.join(file)), "此路径受保护");
                let mut cmd = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
                let staged = args["staged"].as_bool() == Some(true);
                if staged {
                    cmd.push("--cached")
                }
                cmd.extend(["--", file]);
                let mut diff = run(&root, &cmd)?;
                if diff.is_empty()
                    && !staged
                    && !run(
                        &root,
                        &["ls-files", "--others", "--exclude-standard", "--", file],
                    )?
                    .is_empty()
                {
                    diff = new_file_diff(&root, file)?;
                }
                Ok(json!({"text":diff}))
            }
            "git.stage" | "git.unstage" => {
                let files = selected_files(args, &root)?;
                let mut cmd = if method == "git.stage" {
                    vec!["add", "--"]
                } else if run(&root, &["rev-parse", "--verify", "HEAD"]).is_err() {
                    vec!["rm", "--cached", "--"]
                } else {
                    vec!["restore", "--staged", "--"]
                };
                for name in files {
                    ensure!(self.permitted(&root.join(name)), "此路径受保护");
                    cmd.push(name);
                }
                run(&root, &cmd)?;
                Ok(Value::Null)
            }
            "git.commit" | "git.push" => {
                require_confirm(args)?;
                let branch = text(args, "branch")?;
                let actual = self.status(&root)?;
                ensure!(actual["branch"] == branch, "当前分支已发生变化，请重新确认");
                if method == "git.commit" {
                    ensure!(
                        actual["hidden"] == 0,
                        "存在无法显示的文件，请先在主机上检查"
                    );
                    ensure!(
                        actual["indexVersion"] == args["indexVersion"],
                        "暂存区或当前提交已变化，请核对最新文件和差异后重新确认"
                    );
                    let message = text(args, "message")?.trim();
                    ensure!(
                        !message.is_empty() && message.len() <= 8192,
                        "请输入有效的提交说明"
                    );
                    run(&root, &["commit", "-m", message])?;
                } else {
                    let head = text(args, "head")?;
                    ensure!(
                        actual["head"] == head,
                        "当前提交已变化，请重新核对要推送的提交"
                    );
                    let remote = text(args, "origin")?;
                    let urls = run(&root, &["remote", "get-url", "--push", "--all", "origin"])?;
                    ensure!(
                        urls.trim() == remote && actual["origin"] == remote,
                        "推送目标发生变化或不可用"
                    );
                    run(
                        &root,
                        &["push", "origin", &format!("{head}:refs/heads/{branch}")],
                    )?;
                }
                Ok(Value::Null)
            }
            "git.branches" => {
                let all = run(
                    &root,
                    &["for-each-ref", "--format=%(refname:short)", "refs/heads/"],
                )?;
                Ok(json!(all.lines().collect::<Vec<_>>()))
            }
            "git.switch" => {
                require_confirm(args)?;
                let name = text(args, "branch")?;
                branch(&root, name)?;
                if args["create"].as_bool() == Some(true) {
                    run(&root, &["switch", "--no-overwrite-ignore", "-c", name])?;
                } else {
                    run(
                        &root,
                        &["switch", "--no-overwrite-ignore", "--no-guess", name],
                    )?;
                }
                Ok(Value::Null)
            }
            "git.worktree.list" => Ok(Value::Array(self.worktrees(&root)?)),
            "git.worktree.add" => {
                let target = self.vacant(text(args, "target")?)?;
                let name = text(args, "branch")?;
                branch(&root, name)?;
                let base = args["base"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("HEAD");
                let rev = run(
                    &root,
                    &[
                        "rev-parse",
                        "--verify",
                        "--end-of-options",
                        &format!("{base}^{{commit}}"),
                    ],
                )?;
                run(
                    &root,
                    &[
                        "worktree",
                        "add",
                        "-b",
                        name,
                        "--",
                        path_str(&target)?,
                        rev.trim(),
                    ],
                )?;
                self.register(&target, false)
            }
            "git.worktree.remove" => {
                require_confirm(args)?;
                let raw = text(args, "target")?;
                let target = self.resolve(raw)?;
                ensure!(
                    target != root && target == Path::new(raw),
                    "请从其他工作区选择需要删除的实际路径"
                );
                ensure!(
                    !root.starts_with(&target)
                        && !self.0.private.starts_with(&target)
                        && !self.roots().iter().any(|r| r.starts_with(&target)),
                    "此目录包含受保护的路径"
                );
                let listed = self
                    .worktrees(&root)?
                    .into_iter()
                    .any(|w| w["path"] == raw && w["main"] == false && w["locked"] == false);
                ensure!(
                    listed && self.repo(&target)? == common,
                    "仅能移除此仓库下未锁定的关联工作树"
                );
                clean(&target)?;
                run(&root, &["worktree", "remove", "--", raw])?;
                self.remove(raw)
            }
            _ => bail!("未知的 Git 操作"),
        }
    }
}
