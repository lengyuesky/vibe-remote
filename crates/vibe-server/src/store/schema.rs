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

// Only a verified login may turn an administrator's browser into a host peer.
// Members retain the individual approvals made by the previous signing browser.
const ADMIN_SCHEMA: &str = "
ALTER TABLE users ADD COLUMN admin INTEGER NOT NULL DEFAULT 0;
UPDATE users SET admin=1 WHERE id IN
  (SELECT user_id FROM devices WHERE kind='browser' AND admin=1);
DELETE FROM pairings;
ALTER TABLE pairings ADD COLUMN login TEXT REFERENCES logins(hash) ON DELETE CASCADE;
ALTER TABLE logins ADD COLUMN verified INTEGER NOT NULL DEFAULT 0;
ALTER TABLE devices ADD COLUMN account_access INTEGER NOT NULL DEFAULT 0;
ALTER TABLE grants ADD COLUMN issuer TEXT NOT NULL DEFAULT '';
UPDATE grants SET issuer=coalesce(
  (SELECT signer FROM devices WHERE kind='browser' AND admin=1 LIMIT 1),'')
  WHERE signature NOT IN ('local','owner');
DELETE FROM logins WHERE browser IN
  (SELECT id FROM devices WHERE user_id IN (SELECT id FROM users WHERE admin=1));
DELETE FROM grants WHERE browser IN
  (SELECT id FROM devices WHERE user_id IN (SELECT id FROM users WHERE admin=1));
-- Keep known browser identities and subscriptions just as on logout. Clearing
-- trusted would let the pending-device sweep delete any record over a day old.
-- Access for this account requires a fresh verified login, never this flag alone.
UPDATE devices SET expires=0
  WHERE user_id IN (SELECT id FROM users WHERE admin=1);
ALTER TABLE devices DROP COLUMN admin;
CREATE INDEX logins_browser ON logins(browser,verified,expires);
CREATE VIEW verified_admins AS
  SELECT d.id FROM devices d JOIN users u ON d.user_id=u.id
  WHERE d.kind='browser' AND u.admin=1 AND u.two_factor IS NOT NULL
    AND d.trusted=1 AND EXISTS (
      SELECT 1 FROM logins l WHERE l.browser=d.id AND l.verified=1
        AND l.expires>unixepoch('subsec')*1000
    );
";

const POLICY_SCHEMA: &str = "
ALTER TABLE users ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN auth_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN preferences TEXT NOT NULL DEFAULT '{}';
ALTER TABLE devices ADD COLUMN pending_until INTEGER NOT NULL DEFAULT 0;
UPDATE devices SET pending_until=created+86400000 WHERE trusted=0;
DROP VIEW IF EXISTS host_access;
CREATE VIEW host_access AS
  SELECT g.host,g.browser,g.signature,g.issuer,0 AS admin
    FROM grants g JOIN devices d ON d.id=g.browser JOIN users u ON d.user_id=u.id
    WHERE u.admin=0 AND u.disabled=0
  UNION ALL
  SELECT h.id,d.id,'admin','',1
    FROM devices h CROSS JOIN verified_admins d WHERE h.kind='host';
";

pub(super) fn initialized(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |r| r.get(0))?)
}

pub(super) fn migrate(db: &mut Connection) -> Result<()> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(version <= 4, "数据库版本过高，请使用新版服务端");
    if version == 4 {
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
    // A legacy server can also overwrite user_version on an already-upgraded site.
    let migrated: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('users') WHERE name='admin')",
        [],
        |r| r.get(0),
    )?;
    if !migrated {
        tx.execute_batch(ADMIN_SCHEMA)?;
    }
    let has_policy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('users') WHERE name='auth_version')",
        [],
        |r| r.get(0),
    )?;
    if !has_policy {
        tx.execute_batch(POLICY_SCHEMA)?;
    }
    if initialized(&tx)? {
        let count: i64 =
            tx.query_row("SELECT count(*) FROM users WHERE admin=1", [], |r| r.get(0))?;
        ensure!(count == 1, "无法确定原管理员账号，请从完整备份恢复");
    }
    tx.pragma_update(None, "user_version", 4)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, activate_admin};
    use rusqlite::params;
    use vibe_protocol::{db, digest, now, token};

    #[test]
    fn single_account_upgrade_requires_fresh_verification_and_survives_legacy_startup() -> Result<()>
    {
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

        let (mut store, setup) = Store::new(dir.path())?;
        assert!(setup.is_none());
        assert!(store.user("first").is_err() && store.user("second").is_err());
        assert!(store.grants("h")?.is_empty());
        // Only a new, verified login can reactivate the old account on either browser.
        store.db.execute(
            "INSERT INTO logins(hash,browser,expires) VALUES('new','b',?)",
            [now() + 60_000],
        )?;
        let pending = store.user("new")?;
        assert!(pending.admin_account && !pending.admin && !pending.trusted);
        assert!(!store.authorized("h", &pending.id));
        let tx = store.db.transaction()?;
        activate_admin(&tx, "b", "new")?;
        tx.commit()?;
        let admin = store.user("new")?;
        assert_eq!(admin.username, "admin");
        assert!(admin.admin && admin.trusted);
        assert!(store.authorized("h", &admin.id));
        assert!(!store.authorized("h", "a"));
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
        assert!(store.user("new")?.account_id == admin.account_id);
        assert!(store.authorized("h", "b"));
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            4
        );
        Ok(())
    }

    #[test]
    fn multi_account_upgrade_keeps_hosts_and_member_grants_across_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy = db(&dir.path().join("server.sqlite3"))?;
        legacy.execute_batch(DEVICE_SCHEMA)?;
        legacy.execute_batch(ACCOUNT_SCHEMA)?;
        legacy.pragma_update(None, "user_version", 2)?;
        // The old admin browser, not the literal username "admin", determines the role.
        legacy.execute(
            "INSERT INTO users(id,username,password) VALUES('u1','custom',?),('u2','admin',?)",
            [token(), token()],
        )?;
        let until = now() + 60_000;
        legacy.execute(
            "INSERT INTO devices(id,name,key,signer,kind,admin,trusted,created,user_id,expires) VALUES
             ('a','first','k1','s1','browser',1,1,0,'u1',0),
             ('b','phone','k2','s2','browser',0,1,0,'u1',?1),
             ('c','member','k3','s3','browser',0,1,0,'u2',?1),
             ('d','local','k4','s4','browser',0,1,0,'u2',0)",
            [until],
        )?;
        let host_secret = token();
        legacy.execute(
            "INSERT INTO devices(id,name,key,signer,kind,trusted,created,token) VALUES
             ('h','host','k5','','host',1,0,?), ('other','second','k6','','host',1,0,?)",
            [digest(&host_secret), digest(token())],
        )?;
        legacy.execute_batch(
            "INSERT INTO grants VALUES('h','a','owner'),('other','a','owner'),
             ('h','b','old'),('h','c','signed'),('h','d','local');",
        )?;
        legacy.execute(
            "INSERT INTO logins VALUES('first','a',?1),('phone','b',?1),('member','c',?1)",
            [until],
        )?;
        legacy.execute("INSERT INTO pairings VALUES('unused','a',?)", [until])?;
        drop(legacy);

        for _ in 0..2 {
            let (mut store, setup) = Store::new(dir.path())?;
            // The server's cleanup timer runs immediately, including on the first upgrade.
            store.expire();
            assert!(setup.is_none());
            assert!(store.user("first").is_err() && store.user("phone").is_err());
            assert!(store.grant("a").is_ok() && store.grant("b").is_ok());
            assert!(!store.authorized("h", "a") && !store.authorized("h", "b"));
            assert!(store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE username='custom' AND admin=1 AND two_factor IS NULL)
                 AND NOT EXISTS(SELECT 1 FROM pairings)
                 AND NOT EXISTS(SELECT 1 FROM devices WHERE user_id='u1' AND expires!=0)
                 AND NOT EXISTS(SELECT 1 FROM verified_admins)
                 AND NOT EXISTS(SELECT 1 FROM grants WHERE browser IN ('a','b'))
                 AND NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
                [],
                |r| r.get::<_, bool>(0),
            )?);
            assert_eq!(store.host(&host_secret)?, "h");
            let member = store.user("member")?;
            assert!(member.trusted && !member.admin_account && !member.admin);
            let state = store.state(&member)?;
            assert_eq!(state["hosts"].as_array().unwrap().len(), 1);
            assert_eq!(state["hosts"][0]["id"], "h");
            assert_eq!(state["hosts"][0]["upgradeRequired"], true);
            let grants = store.grants("h")?;
            assert_eq!(grants.len(), 2);
            assert!(grants.iter().all(|g| !g.admin));
            assert_eq!(grants[0].grant.browser, "c");
            assert_eq!(grants[0].grant.expires, until);
            assert_eq!(grants[0].grant.signature, "signed");
            assert_eq!(grants[0].issuer, "s1");
            assert_eq!(grants[1].grant.signature, "local");
            assert!(grants[1].issuer.is_empty());
            assert!(store.grants("other")?.is_empty());
        }
        Ok(())
    }

    #[test]
    fn policy_upgrade_preserves_v3_logins_pairings_and_pending_deadlines() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let legacy = db(&dir.path().join("server.sqlite3"))?;
        legacy.execute_batch(DEVICE_SCHEMA)?;
        legacy.execute_batch(ACCOUNT_SCHEMA)?;
        legacy.execute_batch(ADMIN_SCHEMA)?;
        legacy.pragma_update(None, "user_version", 3)?;
        legacy.execute_batch(
            "CREATE VIEW host_access AS
                SELECT g.host,g.browser,g.signature,g.issuer,0 AS admin
                FROM grants g JOIN devices d ON d.id=g.browser JOIN users u ON d.user_id=u.id
                WHERE u.admin=0 UNION ALL
                SELECT h.id,d.id,'admin','',1
                FROM devices h CROSS JOIN verified_admins d WHERE h.kind='host';",
        )?;
        legacy.execute(
            "INSERT INTO users(id,username,password,two_factor,admin)
             VALUES ('a','owner',?,?,1),('b','member',?,NULL,0)",
            [token(), token(), token()],
        )?;
        let ts = now();
        legacy.execute(
            "INSERT INTO devices(id,name,key,signer,kind,trusted,created,user_id) VALUES
             ('owner','desktop','k1','s1','browser',1,0,'a'),
             ('member','tablet','k2','s2','browser',1,0,'b'),
             ('pending','phone','k3','s3','browser',0,?1,'b'),
             ('old','old','k4','','host',0,0,NULL),
             ('host','host','k5','','host',1,0,NULL)",
            [ts],
        )?;
        legacy.execute(
            "INSERT INTO logins(hash,browser,expires,verified)
             VALUES ('active','owner',?1,1),('waiting','pending',?1,0),('member','member',?1,0)",
            [ts + 120_000],
        )?;
        legacy.execute(
            "INSERT INTO pairings(hash,issuer,expires,login) VALUES ('unused','owner',?,'active')",
            [ts + 60_000],
        )?;
        legacy.execute(
            "INSERT INTO grants VALUES('host','member','signed','s1')",
            [],
        )?;
        drop(legacy);

        std::fs::write(dir.path().join("auto-check"), b"1")?;
        let (mut store, setup) = Store::new(dir.path())?;
        assert!(setup.is_none());
        store.expire();
        assert!(store.policy.auto_check);
        assert!(store.user("active")?.admin);
        assert!(store.user("member")?.trusted);
        assert!(!store.user("waiting")?.trusted);
        assert!(store.authorized("host", "owner") && store.authorized("host", "member"));
        assert!(store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE id='pending' AND pending_until=?)
             AND NOT EXISTS(SELECT 1 FROM devices WHERE id='old')
             AND EXISTS(SELECT 1 FROM pairings WHERE login='active' AND expires=?)
             AND NOT EXISTS(SELECT 1 FROM users WHERE disabled OR auth_version!=0 OR preferences!='{}')
             AND NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [ts + 86_400_000,ts + 60_000],
            |r| r.get::<_, bool>(0),
        )?);
        Ok(())
    }

    #[test]
    fn missing_admin_rolls_back_account_upgrade() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(DEVICE_SCHEMA)?;
        db.execute_batch(ACCOUNT_SCHEMA)?;
        db.pragma_update(None, "user_version", 2)?;
        db.execute(
            "INSERT INTO users(id,username,password) VALUES('u','admin',?)",
            [token()],
        )?;
        db.execute_batch(
            "INSERT INTO devices(id,name,key,signer,kind,trusted,created,user_id)
             VALUES('b','browser','k','s','browser',1,0,'u');
             INSERT INTO pairings VALUES('unused','b',0);",
        )?;
        assert!(migrate(&mut db).is_err());
        assert!(db.query_row(
            "SELECT (SELECT user_version FROM pragma_user_version)=2
             AND EXISTS(SELECT 1 FROM pairings WHERE hash='unused')
             AND EXISTS(SELECT 1 FROM devices WHERE admin=0 AND trusted=1)
             AND NOT EXISTS(SELECT 1 FROM pragma_table_info('users') WHERE name='admin')",
            [],
            |r| r.get::<_, bool>(0),
        )?);
        Ok(())
    }

    #[test]
    fn unsupported_or_incomplete_database_is_left_intact() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch(DEVICE_SCHEMA)?;
        db.execute("INSERT INTO settings VALUES('two_factor',?)", [token()])?;
        for version in [1, 5] {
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
