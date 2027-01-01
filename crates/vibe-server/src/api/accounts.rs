use super::*;

/// The hash also acts as a version check when the lock is reacquired after
/// password verification. A concurrent password change cannot validate an old proof.
pub(super) fn password_for(store: &Store, account: &str) -> Result<String> {
    Ok(store
        .db
        .query_row("SELECT password FROM users WHERE id=?", [account], |r| {
            r.get(0)
        })?)
}

pub(super) async fn change_password(app: &App, hash: &str, input: &Value) -> Result<()> {
    let (account, encoded) = {
        let mut store = app.lock();
        let user = store.user(hash)?;
        ensure!(user.trusted, "请先完成验证和授权");
        store.attempt(format!("change-password:{}", user.account_id), 10)?;
        let encoded = password_for(&store, &user.account_id)?;
        (user.account_id, encoded)
    };
    let proof = json!({"password": field(input, "currentPassword")?});
    let previous = password_hash(&proof, Some(encoded)).await?;
    let new = password_hash(input, None).await?;
    let mut store = app.lock();
    ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
    ensure!(store.user(hash)?.account_id == account, "请重新登录");
    let tx = store.db.transaction()?;
    let changed = tx.execute(
        "UPDATE users SET password=?, auth_version=auth_version+1 WHERE id=? AND password=?",
        params![new, account, previous],
    )?;
    ensure!(changed == 1, "密码已更改，请重试");
    tx.execute(
        "DELETE FROM logins WHERE hash<>? AND browser IN (SELECT id FROM devices WHERE user_id=?)",
        params![hash, account],
    )?;
    tx.commit()?;
    store.two_factor.cancel_account(&account);
    store.close_invalid();
    store.changed();
    Ok(())
}

pub(super) async fn manage_user(app: &App, hash: &str, input: &Value) -> Result<()> {
    let target = field(input, "id")?;
    let op = field(input, "op")?;
    ensure!(
        matches!(op, "disable" | "enable" | "logout" | "reset"),
        "未知账号操作"
    );
    let password = if op == "reset" {
        {
            let mut store = app.lock();
            store.user(hash)?.require_admin()?;
            store.attempt("reset-password", 10)?;
        }
        Some(password_hash(input, None).await?)
    } else {
        None
    };
    let mut store = app.lock();
    ensure!(!app.updates.restarting(), "正在重启服务端，请稍后再试");
    store.user(hash)?.require_admin()?;
    let disabled = match op {
        "disable" => Some(true),
        "enable" => Some(false),
        _ => None,
    };
    let tx = store.db.transaction()?;
    // Invalidate authentication attempts that started before this change.
    let changed = tx.execute(
        "UPDATE users SET disabled=coalesce(?1,disabled),password=coalesce(?2,password),
         auth_version=auth_version+1 WHERE admin=0 AND id=?3 AND (?1 IS NULL OR disabled<>?1)",
        params![disabled, password, target],
    )?;
    ensure!(changed == 1, "仅可操作普通账号，请刷新后重试");
    tx.execute(
        "DELETE FROM logins WHERE browser IN (SELECT id FROM devices WHERE user_id=?)",
        [target],
    )?;
    tx.commit()?;
    store.two_factor.cancel_account(target);
    store.close_invalid();
    store.changed();
    Ok(())
}

pub(super) fn logout_device(store: &mut Store, user: &User, target: &str) -> Result<Value> {
    ensure!(user.trusted && target != user.id, "请选择其他登录设备");
    let removed = store.db.execute(
        "DELETE FROM logins WHERE browser=?1 AND EXISTS
        (SELECT 1 FROM devices WHERE id=?1 AND user_id=?2 AND kind='browser')",
        params![target, user.account_id],
    )?;
    ensure!(removed > 0, "未找到账号的登录设备");
    store.close_invalid();
    store.changed();
    Ok(json!({"ok":true}))
}
