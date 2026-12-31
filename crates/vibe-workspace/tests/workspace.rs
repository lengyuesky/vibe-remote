use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
use vibe_workspace::Workspace;

struct Fixture {
    _tmp: TempDir,
    dir: PathBuf,
    data: PathBuf,
    ws: Workspace,
}

impl Fixture {
    fn new() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let path = dunce::canonicalize(tmp.path())?;
        let dir = path.join("开发目录");
        let data = path.join("data");
        fs::create_dir(&dir)?;
        let ws = Workspace::new(&data, vec![dir.clone()])?;
        Ok(Self {
            _tmp: tmp,
            dir,
            data,
            ws,
        })
    }
}

#[tokio::test]
async fn trust_is_explicit_persistent_and_bound_to_the_actual_directory() -> Result<()> {
    let Fixture {
        _tmp,
        dir,
        data,
        ws,
    } = Fixture::new()?;
    let project = dir.join("project");
    fs::create_dir(&project)?;
    let params = json!({"path":project});
    let result = ws.handle("project.add", params.clone()).await?;
    assert_eq!(result["trusted"], false);
    assert!(ws.trusted_dir(project.to_str().unwrap()).is_err());
    ws.handle("project.trust", params.clone()).await?;
    let restored = Workspace::new(&data, vec![dir.clone()])?;
    assert_eq!(restored.trusted_dir(project.to_str().unwrap())?, project);
    fs::rename(&project, dir.join("previous"))?;
    assert_eq!(
        restored.handle("project.list", json!({})).await?[0]["missing"],
        true
    );
    fs::create_dir(&project)?;
    assert!(restored.trusted_dir(project.to_str().unwrap()).is_err());
    restored.handle("project.remove", params).await?;
    assert!(project.exists());
    assert_eq!(restored.handle("project.list", json!({})).await?, json!([]));
    Ok(())
}

#[tokio::test]
async fn transfer_is_chunked_atomic_and_detects_external_changes() -> Result<()> {
    let Fixture { _tmp, dir, ws, .. } = Fixture::new()?;
    let file = dir.join("大文件.txt");
    let data = vec![b'X'; 384 * 1024];
    let first = ws
        .handle(
            "fs.upload",
            json!({"path":file,"data":STANDARD.encode(&data),"done":false}),
        )
        .await?;
    assert!(!file.exists());
    let saved=ws.handle("fs.upload",json!({"id":first["id"],"offset":data.len(),"data":STANDARD.encode("\n第二行"),"done":true})).await?;
    let read = ws.handle("fs.read", json!({"path":file})).await?;
    assert_eq!(read["data"], STANDARD.encode(&data));
    let more = ws
        .handle(
            "fs.read",
            json!({"path":file,"version":read["version"],"offset":data.len()}),
        )
        .await?;
    assert_eq!(more["data"], STANDARD.encode("\n第二行"));
    let hits = ws
        .handle("fs.search", json!({"path":dir,"q":"第二"}))
        .await?;
    assert_eq!(hits["hits"][0]["line"], 2);
    fs::write(&file, "changed by an external editor")?;
    assert!(
        ws.handle(
            "fs.upload",
            json!({"path":file,"version":saved["version"],"data":"","done":true})
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read_to_string(&file)?, "changed by an external editor");
    assert!(
        ws.handle("fs.upload", json!({"path":file,"data":"","done":true}))
            .await
            .is_err()
    );
    ws.handle("project.trust", json!({"path":dir})).await?;
    let attached = ws
        .handle(
            "fs.upload",
            json!({"path":dir,"attachment":true,"name":"图片.png","data":"AQID","done":true}),
        )
        .await?;
    let attachment = attached["path"].as_str().unwrap();
    assert_eq!(fs::read(ws.attachment(attachment)?)?, [1, 2, 3]);
    assert!(ws.resolve(attachment).is_err());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn permissions_follow_real_paths_and_guard_git_metadata() -> Result<()> {
    use std::os::unix::fs::symlink;
    let Fixture {
        _tmp,
        dir,
        data,
        ws,
    } = Fixture::new()?;
    let outside = data.join("unlisted");
    fs::write(&outside, "private")?;
    symlink(&outside, dir.join("alias"))?;
    symlink(&data, dir.join("outside"))?;
    for path in [outside, dir.join("alias"), dir.join("outside/unlisted")] {
        assert!(ws.handle("fs.read", json!({"path":path})).await.is_err());
    }
    assert!(
        ws.handle("fs.mkdir", json!({"path":dir.join("outside/subdir")}))
            .await
            .is_err()
    );
    assert!(
        ws.handle(
            "fs.upload",
            json!({"path":dir.join("outside/file"),"data":"","done":true})
        )
        .await
        .is_err()
    );
    let hits = ws
        .handle("fs.search", json!({"path":dir,"q":"private"}))
        .await?;
    assert_eq!(hits["hits"], json!([]));
    fs::write(dir.join(".git"), format!("gitdir: {}", data.display()))?;
    ws.handle("project.trust", json!({"path":dir})).await?;
    assert!(ws.handle("git.status", json!({"path":dir})).await.is_err());
    Ok(())
}

fn git(cwd: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("git").current_dir(cwd).args(args).output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[tokio::test]
async fn git_roundtrip_with_two_worktrees_and_a_local_remote() -> Result<()> {
    let Fixture { _tmp, dir, ws, .. } = Fixture::new()?;
    let root = dir.join("main");
    let target = dir.join("isolated");
    let remote = dir.join("remote.git");
    fs::create_dir(&root)?;
    git(&root, &["init", "-b", "main"])?;
    git(&dir, &["init", "--bare", "remote.git"])?;
    git(&root, &["config", "user.name", "Workspace Test"])?;
    git(&root, &["config", "user.email", "test@example.invalid"])?;
    git(&root, &["config", "commit.gpgsign", "false"])?;
    git(
        &root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    )?;
    let call = |method: &'static str, mut payload: Value| {
        payload["path"] = json!(root);
        ws.handle(method, payload)
    };
    assert!(call("git.status", json!({})).await.is_err());
    call("project.trust", json!({})).await?;
    let name = "- 变更.txt";
    fs::write(root.join(name), "hello")?;
    assert_eq!(
        call("git.status", json!({})).await?["files"][0]["file"],
        name
    );
    assert!(
        call("git.diff", json!({"file":name})).await?["text"]
            .as_str()
            .unwrap()
            .contains("+hello")
    );
    call("git.stage", json!({"files":[name]})).await?;
    call("git.unstage", json!({"files":[name]})).await?;
    call("git.stage", json!({"files":[name]})).await?;
    assert!(
        call("git.diff", json!({"file":name,"staged":true})).await?["text"]
            .as_str()
            .unwrap()
            .contains("+hello")
    );
    let initial = call("git.status", json!({})).await?;
    let confirmation = json!({"branch":"main","confirm":true,"message":"first",
        "indexVersion":initial["indexVersion"]});
    fs::write(root.join("elsewhere"), "staged by another editor")?;
    git(&root, &["add", "--", "elsewhere"])?;
    let stale = call("git.commit", confirmation.clone()).await.unwrap_err();
    assert!(stale.to_string().contains("暂存区"));
    git(&root, &["rm", "--cached", "--", "elsewhere"])?;
    fs::write(root.join(name), "changed by another editor")?;
    git(&root, &["add", "--", name])?;
    assert!(call("git.commit", confirmation).await.is_err());
    let latest = call("git.status", json!({})).await?;
    call(
        "git.commit",
        json!({"branch":"main","confirm":true,"message":"first",
        "indexVersion":latest["indexVersion"]}),
    )
    .await?;
    let current = call("git.status", json!({})).await?;
    assert!(
        call(
            "git.push",
            json!({"branch":"wrong","confirm":true,"origin":remote,"head":current["head"]})
        )
        .await
        .is_err()
    );
    assert!(
        call(
            "git.push",
            json!({"branch":"main","confirm":true,
        "origin":remote,"head":"stale"})
        )
        .await
        .is_err()
    );
    call(
        "git.push",
        json!({"branch":"main","confirm":true,"origin":remote,"head":current["head"]}),
    )
    .await?;
    git(&remote, &["rev-parse", "--verify", "refs/heads/main"])?;
    call(
        "git.switch",
        json!({"branch":"task","confirm":true,"create":true}),
    )
    .await?;
    call("git.switch", json!({"branch":"main","confirm":true})).await?;
    let project = call(
        "git.worktree.add",
        json!({"branch":"branch","target":target}),
    )
    .await?;
    assert_eq!(project["trusted"], false);
    assert_eq!(
        call("git.worktree.list", json!({}))
            .await?
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        call("git.switch", json!({"branch":"branch","confirm":true}))
            .await
            .is_err()
    );
    fs::write(target.join("local"), "unsaved")?;
    let remove = json!({"target":target,"confirm":true});
    assert!(call("git.worktree.remove", remove.clone()).await.is_err());
    fs::remove_file(target.join("local"))?;
    call("git.worktree.remove", remove).await?;
    assert!(!target.exists());
    ws.handle("git.clone", json!({"url":root,"path":dir.join("cloned")}))
        .await?;
    assert!(dir.join("cloned").join(name).is_file());
    Ok(())
}
