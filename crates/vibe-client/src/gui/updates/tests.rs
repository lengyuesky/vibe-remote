use super::*;
use serde_json::{Value, json};

const NEXT: &str = "12345.0.0";

fn release() -> Value {
    let digest = format!("sha256:{}", "ab".repeat(32));
    json!({
        "tag_name": format!("v{NEXT}"), "draft": false, "prerelease": false,
        "assets": [
            {"name": filename(NEXT).unwrap(), "digest": digest},
            {"name": SUMS, "digest": digest},
            {"name": "unrelated-file", "digest": null}
        ]
    })
}

fn parse_meta(meta: Value) -> Result<Option<Release>> {
    parse(&serde_json::to_vec(&meta)?)
}

#[test]
fn automatic_install_needs_current_consent_and_a_fresh_result() -> Result<()> {
    let mut update = super::super::state::Update::default();
    let next = parse_meta(release())?;
    // 用户可以在后台检查返回前关掉自动更新。
    update.checked(Ok(next.clone()), true);
    assert!(!update.pending);
    update.auto = true;
    update.checked(Ok(next.clone()), false);
    assert!(!update.pending);
    update.checked(Ok(next), true);
    assert!(update.pending);
    assert_eq!(json!(update)["version"], NEXT);
    let status = report(&Ok(update.release.clone()));
    assert_eq!(status["available"], true);
    assert!(update.matches_version(&status["version"]));
    assert!(!update.matches_version(&json!("0.0.1")));
    assert!(!update.matches_version(&Value::Null));
    update.checked(Err(anyhow::anyhow!("检查失败")), true);
    assert!(!update.pending && update.release.is_none());
    assert!(!update.matches_version(&json!(NEXT)));
    assert_eq!(report(&Ok(None))["available"], false);
    assert_eq!(
        report(&Err(anyhow::anyhow!("检查失败")))["error"],
        "检查失败"
    );
    assert_eq!(json!(update)["version"], "");
    assert_eq!(update.error, "检查失败");
    Ok(())
}

#[test]
fn only_new_stable_releases() -> Result<()> {
    let next = parse_meta(release())?.unwrap();
    assert_eq!(next.version, NEXT);
    assert_eq!(next.name, filename(NEXT)?);
    for tag in [format!("v{VERSION}"), "v0.0.0".to_owned()] {
        let mut same_or_older = release();
        same_or_older["tag_name"] = json!(tag);
        same_or_older["assets"] = json!([]);
        assert_eq!(parse_meta(same_or_older)?, None);
    }
    for field in ["draft", "prerelease"] {
        let mut hidden = release();
        hidden[field] = json!(true);
        assert!(parse_meta(hidden).is_err());
    }
    for tag in [
        "12345.0.0",
        "v12345.0.0-rc1",
        "v12345.0.0+build",
        "v12345.0.0/other",
    ] {
        let mut invalid = release();
        invalid["tag_name"] = json!(tag);
        assert!(parse_meta(invalid).is_err());
    }
    Ok(())
}

#[test]
fn both_digests_required_once_for_this_platform() {
    for index in [0, 1] {
        let mut missing = release();
        missing["assets"][index]["name"] = json!("other");
        assert!(parse_meta(missing).is_err());
        let mut duplicate = release();
        duplicate["assets"][2] = duplicate["assets"][index].clone();
        assert!(parse_meta(duplicate).is_err());
        for digest in [
            Value::Null,
            json!("sha256:ab"),
            json!(format!("sha256:{}", "z".repeat(64))),
        ] {
            let mut invalid = release();
            invalid["assets"][index]["digest"] = digest;
            assert!(parse_meta(invalid).is_err());
        }
    }
}

#[test]
fn sums_and_archive_must_match_release() -> Result<()> {
    let mut entry = parse_meta(release())?.unwrap();
    let bytes = b"package";
    entry.hash = format!("{:x}", Sha256::digest(bytes));
    let line = format!("{}  {}\n", entry.hash, entry.name);
    let list = format!("{}  unrelated-file\n{line}", entry.hash);
    entry.sums_hash = format!("{:x}", Sha256::digest(&list));
    entry.verify_sums(list.as_bytes())?;
    verify_hash(bytes, &entry.hash)?;
    assert!(verify_hash(b"changed", &entry.hash).is_err());
    assert!(entry.verify_sums(line.as_bytes()).is_err());
    for invalid in [
        line.repeat(2),
        line.replace(&entry.name, "other"),
        line.replace(&entry.hash, "other"),
    ] {
        entry.sums_hash = format!("{:x}", Sha256::digest(&invalid));
        assert!(entry.verify_sums(invalid.as_bytes()).is_err());
    }
    Ok(())
}

#[test]
fn redirects_are_limited_to_release_assets() -> Result<()> {
    let from = [Url::parse(DOWNLOAD)?];
    let target = Url::parse("https://release-assets.githubusercontent.com/package")?;
    assert!(allowed_redirect(&from, &target));
    assert!(!allowed_redirect(&[Url::parse(API)?], &target));
    assert!(!allowed_redirect(
        &[Url::parse(DOWNLOAD)?, target.clone()],
        &target
    ));
    for url in [
        "http://release-assets.githubusercontent.com",
        "https://example.org",
        "https://user@objects.githubusercontent.com",
        "https://objects.githubusercontent.com:8888",
    ] {
        assert!(!allowed_redirect(&from, &Url::parse(url)?));
    }
    Ok(())
}

#[test]
fn do_not_replace_development_binaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(!packaged());
    assert_eq!(package_root(&dir.path().join(BINARY))?, dir.path());
    assert!(package_root(&dir.path().join("vibe-client")).is_err());
    Ok(())
}

#[cfg(unix)]
fn staged_app() -> Result<(tempfile::TempDir, tempfile::TempDir)> {
    let dir = tempfile::tempdir()?;
    let stage = tempfile::tempdir_in(dir.path())?;
    let current = dir.path().join(BINARY);
    let next = stage.path().join(BINARY);
    fs::create_dir_all(current.parent().unwrap())?;
    fs::create_dir_all(next.parent().unwrap())?;
    fs::write(&current, "original")?;
    fs::write(
        next,
        "#!/bin/sh\nprintf '%s' \"$VIBE_DESKTOP_RESTART\" > \"$0.restart\"\n",
    )?;
    Ok((dir, stage))
}

#[cfg(unix)]
#[test]
fn replace_and_restart_from_install_location() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for (reconnect, flag) in [(true, "reconnect"), (false, "1")] {
        let (dir, stage) = staged_app()?;
        let next = stage.path().join(BINARY);
        fs::set_permissions(&next, fs::Permissions::from_mode(0o700))?;
        let expected = fs::read(&next)?;
        assert!(replace(dir.path(), stage, reconnect)?.wait()?.success());
        let installed = dir.path().join(BINARY);
        assert_eq!(
            fs::read_to_string(installed.with_extension("restart"))?,
            flag
        );
        assert_eq!(fs::read(installed)?, expected);
        assert!(!next.exists());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn another_host_can_claim_the_directory_before_replacement() -> Result<()> {
    let (dir, stage) = staged_app()?;
    let data = tempfile::tempdir()?;
    let _other = vibe_protocol::lock_dir(data.path())?;
    let package = Prepared {
        root: dir.path().into(),
        stage,
    };
    let error = package.install(data.path(), true).unwrap_err();
    assert!(error.to_string().contains("无法锁定接入端目录"));
    assert_eq!(fs::read_to_string(dir.path().join(BINARY))?, "original");
    Ok(())
}

#[cfg(unix)]
#[test]
fn restore_previous_app_if_restart_fails() -> Result<()> {
    let (dir, stage) = staged_app()?;
    assert_eq!(
        replace(dir.path(), stage, true).unwrap_err().to_string(),
        "新版无法启动，已恢复原程序"
    );
    assert_eq!(fs::read_to_string(dir.path().join(BINARY))?, "original");
    Ok(())
}

#[tokio::test]
async fn reject_broken_package() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(unpack(dir.path(), b"broken", VERSION).await.is_err());
    Ok(())
}

// 本机和发布 CI 可指定刚生成的打包目录。仅在临时目录运行 --version 自检。
#[tokio::test]
async fn verify_native_package() -> Result<()> {
    let Some(root) = env::var_os("VIBE_DESKTOP_TEST_PACKAGE_DIR") else {
        return Ok(());
    };
    let archive = fs::read(Path::new(&root).join(filename(VERSION)?))?;
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    unpack(&dir, &archive, VERSION).await?;
    assert_eq!(package_root(&dir.join(BINARY))?, dir);
    let other = tempfile::tempdir_in(dir)?;
    assert_eq!(
        unpack(other.path(), &archive, NEXT)
            .await
            .unwrap_err()
            .to_string(),
        "安装包版本不匹配"
    );
    Ok(())
}
