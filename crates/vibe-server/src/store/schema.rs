use anyhow::{Result, ensure};
use rusqlite::Connection;
use vibe_protocol::id;

const DEVICE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS settings(name TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS devices(
  id TEXT PRIMARY KEY, name TEXT NOT NULL, key TEXT UNIQUE NOT NULL, signer TEXT NOT NULL,
  kind TEXT NOT NULL, admin INTEGER NOT NULL DEFAULT 0, trusted INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL, expires INTEGER NOT NULL DEFAULT 0, token TEXT UNIQUE, version TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS logins(hash TEXT PRIMARY KEY,browser TEXT REFERENCES devices ON DELETE CASCADE,expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS pairings(hash TEXT PRIMARY KEY,issuer TEXT REFERENCES devices ON DELETE CASCADE,expires INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS grants(host TEXT REFERENCES devices ON DELETE CASCADE,browser TEXT REFERENCES devices ON DELETE CASCADE,
  signature TEXT NOT NULL,PRIMARY KEY(host,browser));
CREATE TABLE IF NOT EXISTS subscriptions(browser TEXT PRIMARY KEY REFERENCES devices ON DELETE CASCADE, endpoint TEXT UNIQUE NOT NULL,kinds TEXT NOT NULL);
";

const ACCOUNT_SCHEMA: &str = "
CREATE TABLE users(
  id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE, password TEXT NOT NULL, two_factor TEXT);
ALTER TABLE devices ADD COLUMN user_id TEXT REFERENCES users(id);
CREATE INDEX devices_user ON devices(user_id);
-- An older server must not issue a fresh setup link after credential migration.
CREATE TRIGGER guard_setup BEFORE INSERT ON settings
  WHEN NEW.name='setup' AND EXISTS(SELECT 1 FROM users)
  BEGIN SELECT RAISE(ABORT, 'site already initialized'); END;
";

pub(super) fn initialized(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |r| r.get(0))?)
}

pub(super) fn migrate(db: &mut Connection) -> Result<()> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(version <= 2, "数据库版本过高，请使用新版服务端");
    if version == 2 {
        return Ok(());
    }
    let tx = db.transaction()?;
    tx.execute_batch(DEVICE_SCHEMA)?;
    // v0.1.4 writes user_version=1 at startup, even if guard_setup then stops it.
    // In that case the accounts and their browser associations already exist.
    let has_account_schema: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='users')",
        [],
        |r| r.get(0),
    )?;
    if !has_account_schema {
        tx.execute_batch(ACCOUNT_SCHEMA)?;
    }
    if !initialized(&tx)? {
        let account_id = id();
        let migrated = tx.execute(
            "INSERT INTO users(id,username,password,two_factor)
             SELECT ?,'admin',value,(SELECT value FROM settings WHERE name='two_factor')
             FROM settings WHERE name='password'",
            [&account_id],
        )?;
        if migrated == 1 {
            tx.execute(
                "UPDATE devices SET user_id=? WHERE kind='browser'",
                [&account_id],
            )?;
            tx.execute(
                "DELETE FROM settings WHERE name IN ('password','two_factor','setup')",
                [],
            )?;
        } else {
            let orphaned: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM devices) OR EXISTS(SELECT 1 FROM settings WHERE name='two_factor')",
                [], |r| r.get(0),
            )?;
            ensure!(!orphaned, "旧站点缺少登录凭据，请从备份恢复");
        }
    }
    tx.pragma_update(None, "user_version", 2)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use rusqlite::params;
    use vibe_protocol::{db, now, token};

    #[test]
    fn upgrade_preserves_browser_rights_and_recovers_after_legacy_startup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy = db(&dir.path().join("server.sqlite3"))?;
        legacy.execute_batch(DEVICE_SCHEMA)?;
        legacy.pragma_update(None, "user_version", 1)?;
        // The migration must treat both serialized credentials as opaque values.
        let encoded = token();
        let factor = token();
        legacy.execute(
            "INSERT INTO settings VALUES('password',?),('two_factor',?)",
            [&encoded, &factor],
        )?;
        legacy.execute_batch(
            "INSERT INTO devices(id,name,key,signer,kind,admin,trusted,created) VALUES
             ('a','first','k1','s1','browser',1,1,0),
             ('b','second','k2','s2','browser',0,0,0),
             ('h','host','k3','','host',0,1,0);
             INSERT INTO grants VALUES('h','a','owner');",
        )?;
        legacy.execute(
            "INSERT INTO logins VALUES('first','a',?1),('second','b',?1)",
            [now() + 60_000],
        )?;
        drop(legacy);

        let (store, setup) = Store::new(dir.path())?;
        assert!(setup.is_none());
        let admin = store.user("first")?;
        let pending = store.user("second")?;
        assert_eq!(admin.username, "admin");
        assert!(admin.admin && admin.trusted && !pending.admin && !pending.trusted);
        assert!(admin.account_id == pending.account_id);
        assert!(store.authorized("h", &admin.id));
        assert!(!store.authorized("h", &pending.id));
        assert!(store.has_two_factor(&admin.account_id)?);
        assert!(store.db.query_row(
            "SELECT password=? AND two_factor=? FROM users WHERE id=?",
            params![encoded, factor, admin.account_id],
            |r| r.get::<_, bool>(0),
        )?);
        assert!(store.db.query_row(
            "SELECT user_id IS NULL FROM devices WHERE id='h'",
            [],
            |r| r.get::<_, bool>(0),
        )?);
        for field in ["password", "two_factor", "setup"] {
            assert!(store.setting(field)?.is_none());
        }

        // Match the two statements that an old server runs before serving requests.
        store.db.pragma_update(None, "user_version", 1)?;
        assert!(store.set("setup", &token()).is_err());
        drop(store);
        let (store, setup) = Store::new(dir.path())?;
        assert!(setup.is_none());
        assert!(store.user("first")?.account_id == admin.account_id);
        assert!(store.authorized("h", "a"));
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            2
        );
        Ok(())
    }

    #[test]
    fn unsupported_or_incomplete_database_is_left_intact() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(DEVICE_SCHEMA)?;
        db.execute("INSERT INTO settings VALUES('two_factor',?)", [token()])?;
        for version in [1, 3] {
            db.pragma_update(None, "user_version", version)?;
            assert!(migrate(&mut db).is_err());
            assert_eq!(
                db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
                version
            );
            assert!(db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='users')
                 AND EXISTS(SELECT 1 FROM settings WHERE name='two_factor')",
                [],
                |r| r.get::<_, bool>(0),
            )?);
        }
        Ok(())
    }
}
