//! The authority for all filesystem and Git operations lives on the host.
mod files;
mod git;

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
pub use files::AttachmentStats;
use tokio::sync::Semaphore;

#[derive(Clone)]
pub struct Workspace(Arc<Inner>);

struct Inner {
    roots: Vec<PathBuf>,
    private: PathBuf,
    db: Mutex<Connection>,
    uploads: Mutex<files::Uploads>,
    jobs: Arc<Semaphore>,
    // Serialize mutations, including checking a version immediately before replacing a file.
    writes: Mutex<()>,
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args[name]
        .as_str()
        .filter(|s| !s.contains('\0') && !s.is_empty())
        .with_context(|| format!("缺少或无效的参数 {name}"))
}

fn path_str(path: &Path) -> Result<&str> {
    path.to_str().context("路径不是 UTF-8 编码")
}

fn check_absolute(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "需要绝对路径");
    for component in path.components() {
        ensure!(
            !matches!(component, Component::ParentDir),
            "请指定目标目录的完整路径"
        );
        #[cfg(windows)]
        if let Component::Normal(name) = component {
            ensure!(!name.to_string_lossy().contains(':'), "路径包含无效字符");
        }
    }
    Ok(())
}

fn identity(dir: &Path) -> Result<String> {
    let meta = dir.metadata()?;
    ensure!(meta.is_dir(), "请选择一个文件夹");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(format!("{:?}", meta.created()?))
    }
}

impl Workspace {
    pub fn new(dir: &Path, roots: Vec<PathBuf>) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let private = dunce::canonicalize(dir)?;
        let mut approved = Vec::new();
        for root in roots {
            let root = dunce::canonicalize(&root)
                .with_context(|| format!("找不到授权目录 {}", root.display()))?;
            path_str(&root)?;
            ensure!(root.is_dir(), "授权根应为目录");
            if !approved.contains(&root) {
                approved.push(root);
            }
        }
        let db = Connection::open(private.join("workspace.sqlite3"))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS projects(
                path TEXT PRIMARY KEY, trusted_identity TEXT
            );",
        )?;
        files::expire_attachments(&private);
        Ok(Self(Arc::new(Inner {
            roots: approved,
            private,
            db: Mutex::new(db),
            uploads: Mutex::default(),
            jobs: Arc::new(Semaphore::new(8)),
            writes: Mutex::new(()),
        })))
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.0.roots
    }

    pub fn private_dir(&self) -> &Path {
        &self.0.private
    }

    fn active_uploads(&self) -> HashSet<String> {
        self.0
            .uploads
            .lock()
            .map(|u| u.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn attachment_stats(&self, protected: &HashSet<PathBuf>) -> AttachmentStats {
        let active = self.active_uploads();
        files::attachment_stats(&self.0.private, protected, &active)
    }

    pub fn clear_attachments(
        &self,
        protected: &HashSet<PathBuf>,
        only_expired: bool,
    ) -> (usize, u64) {
        let active = self.active_uploads();
        files::clear_attachments(&self.0.private, protected, &active, only_expired)
    }

    pub fn db_metrics(&self) -> Result<(u64, u64, u64)> {
        let db = self.db()?;
        let path = self.0.private.join("workspace.sqlite3");
        Ok(sqlite_metrics(&db, &path))
    }

    pub fn compact_db(&self, run_vacuum: bool) -> Result<()> {
        let db = self.db()?;
        compact_sqlite(&db, run_vacuum)
    }

    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.0
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("项目索引不可用"))
    }

    fn permitted(&self, path: &Path) -> bool {
        self.roots().iter().any(|root| path.starts_with(root)) && !path.starts_with(&self.0.private)
    }

    pub fn resolve(&self, path: &str) -> Result<PathBuf> {
        let original = Path::new(path);
        check_absolute(original)?;
        let real = dunce::canonicalize(original).context("目标已移动、已删除或无访问权限")?;
        ensure!(
            self.permitted(&real),
            "目标位于授权目录之外或属于接入端私有数据"
        );
        path_str(&real)?;
        Ok(real)
    }

    pub fn attachment(&self, path: &str) -> Result<PathBuf> {
        let original = Path::new(path);
        check_absolute(original)?;
        let real = dunce::canonicalize(original)?;
        ensure!(real.is_file(), "附件必须为普通文件");
        if real.starts_with(self.0.private.join("attachments")) {
            return Ok(real);
        }
        self.resolve(path)
    }

    // New entries always use an existing, resolved parent. Broken symlinks also count as existing.
    fn vacant(&self, path: &str) -> Result<PathBuf> {
        let target = Path::new(path);
        check_absolute(target)?;
        let parent = self.resolve(path_str(target.parent().context("需要父目录")?)?)?;
        ensure!(parent.is_dir(), "父路径不是目录");
        let path = parent.join(target.file_name().context("缺少文件名")?);
        ensure!(self.permitted(&path), "接入端私有目录");
        ensure!(
            fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            "目标已存在或无法创建，请选择其他名称"
        );
        Ok(path)
    }

    fn trusted_identity(&self, path: &Path) -> Result<Option<String>> {
        let value: Option<Option<String>> = self
            .db()?
            .query_row(
                "SELECT trusted_identity FROM projects WHERE path=?1",
                [path_str(path)?],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value.flatten())
    }

    pub fn trusted_dir(&self, path: &str) -> Result<PathBuf> {
        let real = self.resolve(path)?;
        ensure!(
            self.trusted_identity(&real)? == Some(identity(&real)?),
            "请先确认信任该项目目录"
        );
        Ok(real)
    }

    fn project(&self, path: &Path) -> Result<Value> {
        let id = self
            .resolve(path_str(path)?)
            .and_then(|resolved| {
                ensure!(resolved == path, "目录指向发生变化");
                identity(&resolved)
            })
            .ok();
        Ok(json!({
            "path":path,
            "name":path.file_name().and_then(|v|v.to_str()).unwrap_or(path_str(path)?),
            "trusted":id.is_some() && id == self.trusted_identity(path)?,
            "missing":id.is_none(),
        }))
    }

    fn projects(&self) -> Result<Value> {
        let paths = {
            let db = self.db()?;
            let mut query = db.prepare("SELECT path FROM projects ORDER BY rowid DESC")?;
            query
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let projects = paths
            .iter()
            .map(Path::new)
            .filter(|p| self.permitted(p))
            .map(|path| self.project(path))
            .collect::<Result<Vec<_>>>()?;
        Ok(Value::Array(projects))
    }

    fn register(&self, path: &Path, trust: bool) -> Result<Value> {
        let id = identity(path)?;
        if trust {
            self.db()?.execute(
                "INSERT INTO projects(path,trusted_identity) VALUES(?1,?2)
                ON CONFLICT(path) DO UPDATE SET trusted_identity=excluded.trusted_identity",
                params![path_str(path)?, id],
            )?;
        } else {
            self.db()?.execute(
                "INSERT OR IGNORE INTO projects(path) VALUES(?1)",
                [path_str(path)?],
            )?;
        }
        self.project(path)
    }

    fn remove(&self, path: &str) -> Result<Value> {
        self.db()?
            .execute("DELETE FROM projects WHERE path=?1", [path])?;
        Ok(Value::Null)
    }

    pub async fn handle(&self, method: &str, params: Value) -> Result<Value> {
        let job = self.0.jobs.clone().acquire_owned().await?;
        let workspace = self.clone();
        let method = method.to_owned();
        tokio::task::spawn_blocking(move || {
            let _job = job;
            let output = workspace.dispatch(&method, params)?;
            ensure!(
                serde_json::to_vec(&output)?.len() < 1_500_000,
                "结果过大，请缩小范围"
            );
            Ok(output)
        })
        .await?
    }

    fn dispatch(&self, method: &str, args: Value) -> Result<Value> {
        let read = matches!(
            method,
            "project.list"
                | "fs.list"
                | "fs.read"
                | "fs.search"
                | "git.status"
                | "git.diff"
                | "git.branches"
                | "git.worktree.list"
        );
        let _guard = if read {
            None
        } else {
            Some(
                self.0
                    .writes
                    .lock()
                    .map_err(|_| anyhow::anyhow!("工作区写入队列不可用"))?,
            )
        };
        match method {
            "project.list" => self.projects(),
            "project.add" | "project.trust" => {
                let path = text(&args, "path")?;
                let real = self.resolve(path)?;
                if method == "project.trust" {
                    ensure!(
                        Path::new(path) == real,
                        "请核对真实目录 {} 后再信任",
                        real.display()
                    );
                }
                self.register(&real, method == "project.trust")
            }
            "project.remove" => self.remove(text(&args, "path")?),
            s if s.starts_with("fs.") => self.files(method, &args),
            s if s.starts_with("git.") => self.git(method, &args),
            _ => bail!("未知的工作区操作"),
        }
    }
}

pub fn sqlite_metrics(db: &Connection, path: &Path) -> (u64, u64, u64) {
    let file_len = |p: PathBuf| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let main_bytes = file_len(path.to_path_buf());
    let mut wal_name = path.as_os_str().to_os_string();
    wal_name.push("-wal");
    let wal_bytes = file_len(PathBuf::from(wal_name));
    let mut shm_name = path.as_os_str().to_os_string();
    shm_name.push("-shm");
    let shm_bytes = file_len(PathBuf::from(shm_name));
    let page_size: u64 = db
        .query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0);
    let freelist_count: u64 = db
        .query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0);
    let freelist_bytes = page_size.saturating_mul(freelist_count);
    let total_bytes = main_bytes
        .saturating_add(wal_bytes)
        .saturating_add(shm_bytes);
    (total_bytes, wal_bytes, freelist_bytes)
}

pub fn compact_sqlite(db: &Connection, run_vacuum: bool) -> Result<()> {
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    if run_vacuum {
        db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
    }
    db.execute_batch("PRAGMA shrink_memory;")?;
    Ok(())
}
