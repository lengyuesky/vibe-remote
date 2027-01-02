use super::{Store, User};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use vibe_protocol::{Wire, now, save_private};

const MAX_GRANT_HOURS: i64 = 8760;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    name: String,
    welcome: String,
    announcement: String,
    pub login_days: i64,
    pub pair_minutes: i64,
    pub pending_hours: i64,
    pub grant_hours: i64,
    pub allow_permanent: bool,
    pub auto_check: bool,
}

impl Policy {
    pub(super) fn load(db: &Connection, dir: &Path) -> Result<Self> {
        let raw: Option<String> = db
            .query_row(
                "SELECT value FROM settings WHERE name='policy'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(raw) = raw {
            let policy = Self::parse(&serde_json::from_str(&raw).context("站点设置格式错误")?)?;
            policy.sync_update_flag(dir)?;
            return Ok(policy);
        }
        Ok(Self {
            name: "Vibe Remote".into(),
            welcome: String::new(),
            announcement: String::new(),
            login_days: 30,
            pair_minutes: 5,
            pending_hours: 24,
            grant_hours: 0,
            allow_permanent: true,
            auto_check: dir.join("auto-check").try_exists()?,
        })
    }

    pub fn parse(input: &Value) -> Result<Self> {
        let mut policy: Self = serde_json::from_value(input.clone()).context("站点设置格式错误")?;
        policy.name = policy.name.trim().to_string();
        policy.welcome = policy.welcome.trim().to_string();
        policy.announcement = policy.announcement.trim().to_string();
        ensure!(
            (1..=60).contains(&policy.name.chars().count())
                && !policy.name.contains(char::is_control),
            "站点名称应为 1 到 60 个字符"
        );
        ensure!(
            policy.welcome.chars().count() <= 300,
            "登录页欢迎语最多 300 个字符"
        );
        ensure!(
            policy.announcement.chars().count() <= 1000,
            "系统公告最多 1000 个字符"
        );
        ensure!(
            (1..=365).contains(&policy.login_days),
            "登录有效期应为 1 至 365 天"
        );
        ensure!(
            (1..=60).contains(&policy.pair_minutes),
            "配对码有效期应为 1 至 60 分钟"
        );
        ensure!(
            (1..=720).contains(&policy.pending_hours),
            "待授权保留时间应为 1 至 720 小时"
        );
        ensure!(
            (1..=MAX_GRANT_HOURS).contains(&policy.grant_hours)
                || (policy.grant_hours == 0 && policy.allow_permanent),
            "请选择有效的默认授权期限"
        );
        Ok(policy)
    }

    pub fn public(&self) -> Value {
        json!({"name":self.name,"welcome":self.welcome,"announcement":self.announcement})
    }

    pub fn pending_until(&self) -> i64 {
        now() + self.pending_hours * 3_600_000
    }

    pub fn validate_grant(&self, expires: i64, original: Option<i64>) -> Result<()> {
        if expires == 0 {
            ensure!(
                self.allow_permanent,
                "当前站点不允许长期授权，请在设备管理中调整授权期限"
            );
        } else {
            let ts = now();
            ensure!(expires > ts, "浏览器授权已过期");
            // Replacing a host list need not shorten an existing deadline.
            ensure!(
                original == Some(expires) || expires <= ts + MAX_GRANT_HOURS * 3_600_000,
                "临时授权最长为 {MAX_GRANT_HOURS} 小时，请核对设备时间和授权期限"
            );
        }
        Ok(())
    }

    // The shared updater reads this flag daily. Reconcile it from the database
    // before spawning the updater, including after a backup is restored.
    fn sync_update_flag(&self, dir: &Path) -> Result<()> {
        let flag = dir.join("auto-check");
        if self.auto_check != flag.try_exists()? {
            if self.auto_check {
                save_private(&flag, b"1")?;
            } else {
                std::fs::remove_file(flag)?;
            }
        }
        Ok(())
    }
}

fn valid_preference(key: &str, value: &Value) -> bool {
    match key {
        "theme" => matches!(value.as_str(), Some("system" | "light" | "dark")),
        "defaultAgent" => matches!(
            value.as_str(),
            Some("auto" | "codex" | "claude" | "pi" | "opencode")
        ),
        "gitDiff" => matches!(value.as_str(), Some("unified" | "split")),
        "gitRefresh" => matches!(value.as_str(), Some("auto" | "manual")),
        "editorIndent" => matches!(value.as_u64(), Some(1..=8)),
        "sendWithEnter" | "autoScroll" | "collapseThinking" | "collapseTools" | "editorWrap"
        | "editorLines" | "gitWrap" | "gitConfirmStage" => value.is_boolean(),
        _ => false,
    }
}

impl Store {
    /// A settings change only needs a browser refresh, never a host access sync.
    pub fn notify_browsers(&self, account_id: Option<&str>) {
        for peer in self.peers.values().filter(|p| !p.is_host()) {
            if account_id.is_none_or(|id| self.user(&peer.hash).is_ok_and(|u| u.account_id == id)) {
                peer.send(Wire::Changed);
            }
        }
    }

    pub fn save_policy(&mut self, policy: Policy) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO settings VALUES('policy',?)",
            [serde_json::to_string(&policy)?],
        )?;
        policy.sync_update_flag(&self.dir)?;
        if let Err(err) = tx.commit() {
            self.policy.sync_update_flag(&self.dir)?;
            return Err(err.into());
        }
        if (self.policy.grant_hours, self.policy.allow_permanent)
            != (policy.grant_hours, policy.allow_permanent)
        {
            self.local_approvals.clear();
        }
        self.policy = policy;
        self.notify_browsers(None);
        Ok(())
    }

    fn preferences(&self, account_id: &str) -> Result<Value> {
        let raw: String = self.db.query_row(
            "SELECT preferences FROM users WHERE id=?",
            [account_id],
            |r| r.get(0),
        )?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn patch_preferences(&self, user: &User, input: &Value) -> Result<Value> {
        ensure!(
            user.trusted && input["accountId"] == user.account_id,
            "请刷新后为当前账号设置偏好"
        );
        let patch = input["preferences"]
            .as_object()
            .context("个人偏好格式错误")?;
        let mut prefs = self.preferences(&user.account_id)?;
        for (key, value) in patch {
            ensure!(valid_preference(key, value), "不支持的个人偏好或无效的值");
            prefs[key] = value.clone();
        }
        let raw = serde_json::to_string(&prefs)?;
        let changed = self.db.execute(
            "UPDATE users SET preferences=?1 WHERE id=?2 AND preferences!=?1",
            params![raw, user.account_id],
        )?;
        if changed > 0 {
            self.notify_browsers(Some(&user.account_id));
        }
        Ok(json!({"preferences":prefs}))
    }

    pub fn account_state(&self, user: &User, state: &mut Value) -> Result<()> {
        if user.trusted {
            state["accountId"] = json!(user.account_id);
            state["preferences"] = self.preferences(&user.account_id)?;
            let mut devices = self.db.prepare(
                "SELECT d.id,d.name,max(l.expires)
                 FROM devices d JOIN logins l ON d.id=l.browser
                 WHERE d.user_id=?1 AND l.expires>?2 AND (d.expires=0 OR d.expires>?2)
                 AND (d.trusted OR ?4 OR d.pending_until>?2)
                 GROUP BY d.id ORDER BY d.id=?3 DESC,d.created DESC",
            )?;
            let list = devices
                .query_map(
                    params![user.account_id, now(), user.id, user.admin_account],
                    |row| {
                        let id: String = row.get(0)?;
                        // The current cookie may expire before an older login on
                        // the same browser if the administrator shortened the TTL.
                        let current = id == user.id;
                        let expires = if current {
                            user.login_expires
                        } else {
                            row.get(2)?
                        };
                        Ok(
                            json!({"id":id,"name":row.get::<_,String>(1)?,"current":current,
                        "loggedIn":true,"expires":expires}),
                        )
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            state["loginDevices"] = json!(list);
        }
        if user.admin {
            state["policy"] = json!(self.policy);
            let mut users = self.db.prepare(
                "SELECT id,username,admin,disabled,two_factor IS NOT NULL FROM users ORDER BY admin DESC,username"
            )?;
            let list = users.query_map([], |row| {
                Ok(json!({"id":row.get::<_,String>(0)?,"username":row.get::<_,String>(1)?,
                    "admin":row.get::<_,bool>(2)?,"disabled":row.get::<_,bool>(3)?,"twoFactor":row.get::<_,bool>(4)?}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
            state["accounts"] = json!(list);
        }
        Ok(())
    }
}
