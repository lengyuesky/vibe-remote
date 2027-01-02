use crate::{Workspace, path_str, text};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ignore::WalkBuilder;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use tempfile::NamedTempFile;
use uuid::Uuid;

const CHUNK: usize = 384 * 1024;
const ATTACHMENT_TTL: Duration = Duration::from_secs(86400);

pub(crate) struct Upload {
    destination: PathBuf,
    attachment: bool,
    file: NamedTempFile,
    expected: Option<String>,
    offset: u64,
    last: Instant,
}

pub(crate) type Uploads = HashMap<String, Upload>;

pub(crate) fn expire_attachments(private: &Path) {
    let folder = private.join("attachments");
    if dunce::canonicalize(&folder).as_ref().ok() != Some(&folder) {
        return;
    }
    if let Ok(entries) = fs::read_dir(folder) {
        for entry in entries.flatten() {
            let Some(dir) = entry
                .file_name()
                .to_str()
                .and_then(|s| Uuid::parse_str(s).ok())
            else {
                continue;
            };
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > ATTACHMENT_TTL)
            {
                let _ = fs::remove_dir_all(private.join("attachments").join(dir.to_string()));
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct AttachmentStats {
    pub files: usize,
    pub bytes: u64,
    pub expired_files: usize,
    pub expired_bytes: u64,
    pub cleanable_files: usize,
    pub cleanable_bytes: u64,
    pub protected_files: usize,
}

fn dir_files_and_bytes(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_file() {
            files += 1;
            bytes = bytes.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    (files, bytes)
}

fn is_protected_dir(dir: &Path, protected: &HashSet<PathBuf>) -> bool {
    protected.iter().any(|path| path.starts_with(dir))
}

pub(crate) fn attachment_stats(
    private: &Path,
    protected: &HashSet<PathBuf>,
    active_uploads: &HashSet<String>,
) -> AttachmentStats {
    let mut stats = AttachmentStats::default();
    let folder = private.join("attachments");
    if dunce::canonicalize(&folder).as_ref().ok() != Some(&folder) {
        return stats;
    }
    let Ok(entries) = fs::read_dir(&folder) else {
        return stats;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if Uuid::parse_str(&name).is_err() || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = folder.join(&name);
        let (files, bytes) = dir_files_and_bytes(&path);
        stats.files += files;
        stats.bytes = stats.bytes.saturating_add(bytes);
        let busy = active_uploads.contains(&name) || is_protected_dir(&path, protected);
        if busy {
            stats.protected_files += files;
            continue;
        }
        stats.cleanable_files += files;
        stats.cleanable_bytes = stats.cleanable_bytes.saturating_add(bytes);
        let expired = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > ATTACHMENT_TTL);
        if expired {
            stats.expired_files += files;
            stats.expired_bytes = stats.expired_bytes.saturating_add(bytes);
        }
    }
    stats
}

pub(crate) fn clear_attachments(
    private: &Path,
    protected: &HashSet<PathBuf>,
    active_uploads: &HashSet<String>,
    only_expired: bool,
) -> (usize, u64) {
    let folder = private.join("attachments");
    if dunce::canonicalize(&folder).as_ref().ok() != Some(&folder) {
        return (0, 0);
    }
    let Ok(entries) = fs::read_dir(&folder) else {
        return (0, 0);
    };
    let mut removed_files = 0usize;
    let mut freed_bytes = 0u64;
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if Uuid::parse_str(&name).is_err() || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = folder.join(&name);
        if active_uploads.contains(&name) || is_protected_dir(&path, protected) {
            continue;
        }
        if only_expired {
            let expired = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > ATTACHMENT_TTL);
            if !expired {
                continue;
            }
        }
        let (files, bytes) = dir_files_and_bytes(&path);
        if fs::remove_dir_all(&path).is_ok() {
            removed_files += files;
            freed_bytes = freed_bytes.saturating_add(bytes);
        }
    }
    (removed_files, freed_bytes)
}

fn version(m: &Metadata) -> Result<String> {
    let modified = m
        .modified()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let basic = format!("{}-{}", m.len(), modified.as_nanos());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!(
            "{basic}-{}-{}-{}",
            m.ino(),
            m.ctime(),
            m.ctime_nsec()
        ))
    }
    #[cfg(not(unix))]
    Ok(format!("{basic}-{:?}", m.created()?))
}

fn read_chunk(file: &Path, args: &Value) -> Result<Value> {
    ensure!(file.is_file(), "只支持普通文件");
    let mut reader = File::open(file)?;
    let meta = reader.metadata()?;
    let before = version(&meta)?;
    if let Some(expected) = args["version"].as_str() {
        ensure!(expected == before, "文件在下载时发生了变化，请重新打开");
    }
    let offset = args["offset"].as_u64().unwrap_or(0);
    ensure!(offset <= meta.len(), "无效的偏移");
    reader.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0; (meta.len() - offset).min(CHUNK as u64) as usize];
    reader.read_exact(&mut bytes)?;
    ensure!(
        version(&reader.metadata()?)? == before,
        "文件已变化，请重新打开"
    );
    Ok(json!({"path":file,"version":before,"size":meta.len(),"data":STANDARD.encode(bytes)}))
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        ) && !name.contains(['/', '\\', ':']),
        "请输入不含分隔符的文件名"
    );
    Ok(())
}

impl Workspace {
    pub(crate) fn files(&self, method: &str, args: &Value) -> Result<Value> {
        match method {
            "fs.list" => self.list(args),
            "fs.read" => read_chunk(&self.resolve(text(args, "path")?)?, args),
            "fs.upload" => self.upload(args),
            "fs.cancel" => {
                self.0
                    .uploads
                    .lock()
                    .map_err(|_| anyhow::anyhow!("上传已中断"))?
                    .remove(text(args, "id")?);
                Ok(Value::Null)
            }
            "fs.mkdir" => {
                let path = self.vacant(text(args, "path")?)?;
                fs::create_dir(&path)?;
                Ok(json!({"path":path}))
            }
            "fs.search" => self.search(args),
            _ => bail!("未知的文件操作"),
        }
    }

    fn list(&self, args: &Value) -> Result<Value> {
        let path = self.resolve(text(args, "path")?)?;
        let folders = args["folders"].as_bool().unwrap_or(false);
        let mut entries = Vec::new();
        for entry in fs::read_dir(&path)?.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(kind) = entry.file_type().ok() else {
                continue;
            };
            if !self.permitted(&entry.path()) || name.starts_with(".vibe-upload-") {
                continue;
            }
            let symlink = kind.is_symlink();
            let target = if symlink {
                let Ok(actual) = self.resolve(path_str(&entry.path())?) else {
                    continue;
                };
                actual
            } else {
                entry.path()
            };
            let dir = if symlink {
                target.is_dir()
            } else {
                kind.is_dir()
            };
            if !dir && (folders || (!kind.is_file() && (!symlink || !target.is_file()))) {
                continue;
            }
            entries.push((
                !dir,
                name.to_lowercase(),
                json!({"name":name,"path":target,"dir":dir,"link":symlink}),
            ));
        }
        entries.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let total = entries.len();
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let files = entries
            .into_iter()
            .skip(offset)
            .take(500)
            .map(|r| r.2)
            .collect::<Vec<_>>();
        let parent = path.parent().filter(|parent| self.permitted(parent));
        Ok(json!({"path":path,"parent":parent,"entries":files,"total":total}))
    }

    fn begin_upload(&self, args: &Value, id: &str) -> Result<Upload> {
        let attachment = args["attachment"].as_bool() == Some(true);
        let expected = args["version"].as_str().map(str::to_owned);
        let path = text(args, "path")?;
        let destination = if attachment {
            self.trusted_dir(path)?;
            let name = text(args, "name")?;
            validate_name(name)?;
            expire_attachments(&self.0.private);
            let folder = self.0.private.join("attachments");
            fs::create_dir_all(&folder)?;
            ensure!(dunce::canonicalize(&folder)? == folder, "无效的附件目录");
            let folder = folder.join(id);
            fs::create_dir(&folder)?;
            folder.join(name)
        } else if expected.is_some() {
            let path = self.resolve(path)?;
            ensure!(path.is_file(), "目标不是文件");
            path
        } else {
            self.vacant(path)?
        };
        let parent = destination.parent().context("需要父目录")?;
        let file = tempfile::Builder::new()
            .prefix(".vibe-upload-")
            .tempfile_in(parent)?;
        Ok(Upload {
            destination,
            file,
            expected,
            attachment,
            offset: 0,
            last: Instant::now(),
        })
    }

    fn upload(&self, args: &Value) -> Result<Value> {
        let data = STANDARD.decode(args["data"].as_str().context("缺少数据")?)?;
        ensure!(data.len() <= CHUNK, "数据块超过限制");
        let offset = args["offset"].as_u64().unwrap_or(0);
        let mut uploads = self
            .0
            .uploads
            .lock()
            .map_err(|_| anyhow::anyhow!("上传已中断"))?;
        uploads.retain(|_, u| u.last.elapsed() < Duration::from_secs(600));
        let (id, mut upload) = if let Some(id) = args["id"].as_str() {
            (
                id.to_owned(),
                uploads.remove(id).context("上传已过期，请重新开始")?,
            )
        } else {
            ensure!(uploads.len() < 32, "同时上传的文件过多");
            let id = Uuid::new_v4().to_string();
            let upload = self.begin_upload(args, &id)?;
            (id, upload)
        };
        ensure!(offset == upload.offset, "上传顺序发生变化，请重新开始");
        let parent = upload.destination.parent().context("文件目录已删除")?;
        ensure!(
            dunce::canonicalize(parent)? == parent && (upload.attachment || self.permitted(parent)),
            "文件目录发生变化"
        );
        upload.file.write_all(&data)?;
        upload.offset += data.len() as u64;
        if args["done"].as_bool() != Some(true) {
            upload.last = Instant::now();
            uploads.insert(id.clone(), upload);
            return Ok(json!({"id":id}));
        }
        let path = upload.destination;
        upload.file.as_file().sync_all()?;
        if let Some(expected) = upload.expected {
            let info = fs::symlink_metadata(&path).context("目标已变化，请另存为新文件")?;
            ensure!(
                info.is_file() && version(&info)? == expected,
                "文件已被外部修改，请比较磁盘版本或另存为新文件"
            );
            upload.file.as_file().set_permissions(info.permissions())?;
            upload.file.persist(&path)?;
        } else {
            upload
                .file
                .persist_noclobber(&path)
                .context("同名目标已存在或保存失败")?;
        }
        Ok(json!({"path":path,"version":version(&path.metadata()?)?}))
    }

    fn search(&self, args: &Value) -> Result<Value> {
        let root = self.resolve(text(args, "path")?)?;
        ensure!(root.is_dir(), "请选择搜索目录");
        let needle = args["q"].as_str().unwrap_or("").to_lowercase();
        ensure!(needle.len() <= 1024, "关键字太长");
        let names = args["mode"].as_str() == Some("name");
        let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 300) as usize;
        ensure!(names || !needle.is_empty(), "请输入搜索内容");
        let started = Instant::now();
        let mut hits = Vec::new();
        let this = self.clone();
        let walk = WalkBuilder::new(&root)
            .hidden(false)
            .parents(false)
            .git_global(false)
            .follow_links(false)
            .filter_entry(move |entry| {
                let name = entry.file_name().to_string_lossy();
                this.permitted(entry.path())
                    && !matches!(&*name, ".git" | "node_modules" | "target")
                    && !name.starts_with(".vibe-upload-")
            })
            .build();
        let mut truncated = false;
        for entry in walk.flatten() {
            if hits.len() >= limit || started.elapsed() > Duration::from_secs(5) {
                truncated = true;
                break;
            }
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(path) = path_str(entry.path()) else {
                continue;
            };
            let relative = entry.path().strip_prefix(&root)?;
            let name = entry.file_name().to_string_lossy();
            if names {
                if relative.to_string_lossy().to_lowercase().contains(&needle) {
                    hits.push(json!({"path":path,"relative":relative,"name":name}));
                }
                continue;
            }
            if !entry.metadata().is_ok_and(|m| m.len() <= 2 * 1024 * 1024) {
                continue;
            }
            let Ok(real) = self.resolve(path) else {
                continue;
            };
            let Ok(contents) = fs::read_to_string(real) else {
                continue;
            };
            if contents.contains('\0') {
                continue;
            }
            for (n, line) in contents.lines().enumerate() {
                let Some(i) = line.to_lowercase().find(&needle) else {
                    continue;
                };
                let start = line.floor_char_boundary(i.saturating_sub(72).min(line.len()));
                let preview: String = line[start..].chars().take(230).collect();
                hits.push(json!({"path":path,"relative":relative,"name":name,"line":n+1,"preview":preview}));
                if hits.len() >= limit {
                    truncated = true;
                    break;
                }
            }
        }
        Ok(json!({"hits":hits,"truncated":truncated}))
    }
}
