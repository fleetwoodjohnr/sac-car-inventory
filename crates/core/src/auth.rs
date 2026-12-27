//! Local accounts: argon2id password hashes, revocable sessions (only a SHA-256 of the token is
//! stored), role permissions with per-user overrides, and sign-in rate limiting.

use crate::db;
use crate::error::{AppError, AppResult};
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const PERMISSIONS: &[(&str, &str)] = &[
    ("vehicles.view", "View inventory"),
    ("vehicles.edit", "Add and edit vehicles, upload photos, change status (reserved, sold)"),
    ("vehicles.publish", "Publish and unpublish vehicles on the website"),
    ("vehicles.costs", "See purchase prices, expenses and profit"),
    ("vehicles.archive", "Archive, delete and restore vehicles"),
    ("vehicles.purge", "Permanently delete archived vehicles"),
    ("documents.generate", "Generate and upload Buyer's Guides"),
    ("sync.manage", "Run and retry synchronization"),
    ("audit.view", "View and export the activity log"),
    ("backups.manage", "Create and restore backups"),
    ("settings.manage", "Change settings and integrations"),
    ("users.manage", "Manage user accounts and sessions"),
    ("updates.manage", "Install application updates"),
];

pub const ROLES: &[&str] = &["admin", "manager", "employee", "viewer"];

fn role_default(role: &str, perm: &str) -> bool {
    match role {
        "admin" => true,
        "manager" => !matches!(perm, "vehicles.purge" | "backups.manage" | "settings.manage" | "users.manage" | "updates.manage"),
        "employee" => matches!(perm, "vehicles.view" | "vehicles.edit" | "documents.generate"),
        _ => perm == "vehicles.view",
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct User {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub overrides: BTreeMap<String, bool>,
    pub active: bool,
    pub must_change_password: bool,
    pub created_at: String,
    pub last_login_at: Option<String>,
    /// Effective permissions (role defaults with overrides applied).
    pub permissions: Vec<String>,
}

impl User {
    pub fn can(&self, perm: &str) -> bool {
        self.permissions.iter().any(|p| p == perm)
    }
    pub fn require(&self, perm: &str) -> AppResult<()> {
        if self.can(perm) { Ok(()) } else { Err(AppError::forbidden()) }
    }
}

fn effective(role: &str, overrides: &BTreeMap<String, bool>) -> Vec<String> {
    PERMISSIONS
        .iter()
        .filter(|(p, _)| overrides.get(*p).copied().unwrap_or_else(|| role_default(role, p)))
        .map(|(p, _)| p.to_string())
        .collect()
}

const USER_COLS: &str = "id, username, display_name, role, permissions, active, must_change_password, created_at, last_login_at";

fn user_row(r: &rusqlite::Row) -> rusqlite::Result<User> {
    let role: String = r.get(3)?;
    let overrides: BTreeMap<String, bool> = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
    Ok(User {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        permissions: effective(&role, &overrides),
        role,
        overrides,
        active: r.get(5)?,
        must_change_password: r.get(6)?,
        created_at: r.get(7)?,
        last_login_at: r.get(8)?,
    })
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| AppError::Other(format!("No secure random numbers: {e}")))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| AppError::Other(e.to_string()))?;
    Ok(Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| AppError::Other(e.to_string()))?.to_string())
}

fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).map(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok()).unwrap_or(false)
}

/// Someone who manages users but isn't an administrator can't give out, or change an account that
/// has, a permission they don't have themselves; otherwise "manage users" would mean every permission.
pub fn may_manage(actor: &User, target: &User) -> AppResult<()> {
    if actor.role == "admin" || (target.role != "admin" && target.permissions.iter().all(|p| actor.can(p))) {
        return Ok(());
    }
    Err(AppError::Forbidden("Only an administrator can give or change permissions you don't have yourself.".into()))
}

/// A hash to compare against when the username doesn't exist, so timing doesn't reveal it.
fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| hash_password("not-a-real-password").unwrap_or_default())
}

pub fn check_password_rules(password: &str) -> AppResult<()> {
    if password.chars().count() < 10 {
        return Err(AppError::invalid("password", "Use at least 10 characters."));
    }
    if password.len() > 256 {
        return Err(AppError::invalid("password", "That password is too long."));
    }
    Ok(())
}

fn check_username(u: &str) -> AppResult<String> {
    let u = u.trim().to_string();
    if u.is_empty() || u.len() > 64 || !u.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@')) {
        return Err(AppError::invalid("username", "Use letters, numbers, dots, dashes or underscores (up to 64)."));
    }
    Ok(u)
}

pub fn user_count(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?)
}

pub fn list_users(conn: &Connection) -> AppResult<Vec<User>> {
    let mut st = conn.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY username"))?;
    let rows = st.query_map([], user_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get_user(conn: &Connection, id: &str) -> AppResult<User> {
    conn.query_row(&format!("SELECT {USER_COLS} FROM users WHERE id = ?1"), [id], user_row)
        .optional()?
        .ok_or_else(|| AppError::not_found("That user"))
}

#[derive(Deserialize, Debug, Clone)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub role: String,
    #[serde(default)]
    pub must_change_password: bool,
}

pub fn create_user(conn: &Connection, u: &NewUser) -> AppResult<User> {
    let username = check_username(&u.username)?;
    check_password_rules(&u.password)?;
    if !ROLES.contains(&u.role.as_str()) {
        return Err(AppError::invalid("role", "Choose a role."));
    }
    let name = db::clean(&u.display_name);
    let id = db::new_id();
    conn.execute(
        "INSERT INTO users (id, username, display_name, password_hash, role, must_change_password, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, username, if name.is_empty() { &username } else { &name }, hash_password(&u.password)?, u.role, u.must_change_password, db::now()],
    )
    .map_err(|e| if e.to_string().contains("UNIQUE") { AppError::invalid("username", "That username is taken.") } else { e.into() })?;
    get_user(conn, &id)
}

#[derive(Deserialize, Debug, Default)]
pub struct UserPatch {
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub active: Option<bool>,
    pub overrides: Option<BTreeMap<String, bool>>,
    pub password: Option<String>,
    pub must_change_password: Option<bool>,
}

pub fn update_user(conn: &Connection, id: &str, p: &UserPatch) -> AppResult<User> {
    let before = get_user(conn, id)?;
    if let Some(n) = &p.display_name {
        conn.execute("UPDATE users SET display_name = ?1 WHERE id = ?2", params![db::clean(n), id])?;
    }
    if let Some(r) = &p.role {
        if !ROLES.contains(&r.as_str()) {
            return Err(AppError::invalid("role", "Choose a role."));
        }
        conn.execute("UPDATE users SET role = ?1 WHERE id = ?2", params![r, id])?;
    }
    if let Some(a) = p.active {
        conn.execute("UPDATE users SET active = ?1 WHERE id = ?2", params![a, id])?;
        if !a {
            revoke_user_sessions(conn, id)?;
        }
    }
    if let Some(o) = &p.overrides {
        let clean: BTreeMap<&String, &bool> = o.iter().filter(|(k, _)| PERMISSIONS.iter().any(|(p, _)| p == k)).collect();
        conn.execute("UPDATE users SET permissions = ?1 WHERE id = ?2", params![serde_json::to_string(&clean)?, id])?;
    }
    if let Some(pw) = &p.password {
        check_password_rules(pw)?;
        conn.execute("UPDATE users SET password_hash = ?1 WHERE id = ?2", params![hash_password(pw)?, id])?;
    }
    if let Some(m) = p.must_change_password {
        conn.execute("UPDATE users SET must_change_password = ?1 WHERE id = ?2", params![m, id])?;
    }
    // Never leave the inventory without an active administrator.
    let admins: i64 = conn.query_row(
        "SELECT COUNT(*) FROM users WHERE active = 1 AND (role = 'admin' OR json_extract(permissions, '$.\"users.manage\"') = 1)",
        [],
        |r| r.get(0),
    )?;
    if admins == 0 && before.can("users.manage") {
        return Err(AppError::Conflict("At least one active administrator must remain.".into()));
    }
    get_user(conn, id)
}

pub fn check_new_password(current: &str, new: &str) -> AppResult<()> {
    check_password_rules(new)?;
    if new == current {
        return Err(AppError::invalid("new", "Choose a password that's different from the current one."));
    }
    Ok(())
}

/// Change a password and sign the user out everywhere except the session making the change.
pub fn change_own_password(conn: &Connection, id: &str, token: &str, current: &str, new: &str) -> AppResult<()> {
    check_new_password(current, new)?;
    let hash: String = conn.query_row("SELECT password_hash FROM users WHERE id = ?1", [id], |r| r.get(0))?;
    if !verify_password(&hash, current) {
        return Err(AppError::invalid("current", "Your current password isn't right."));
    }
    conn.execute("UPDATE users SET password_hash = ?1, must_change_password = 0 WHERE id = ?2", params![hash_password(new)?, id])?;
    conn.execute(
        "UPDATE user_sessions SET revoked_at = ?1 WHERE user_id = ?2 AND token_hash <> ?3 AND revoked_at IS NULL",
        params![db::now(), id, token_hash(token)],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- sessions

pub fn token_hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

/// The CSRF value for a session: derivable only by someone holding the (HttpOnly) cookie.
pub fn csrf_for(token: &str) -> String {
    hex(&Sha256::digest(format!("sac-csrf|{token}").as_bytes()))[..32].to_string()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn random_token() -> AppResult<String> {
    use base64::Engine;
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| AppError::Other(format!("No secure random numbers: {e}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

const IDLE_HOURS: i64 = 12;
const SHORT_HOURS: i64 = 12;
const REMEMBER_DAYS: i64 = 30;

#[derive(Serialize, Clone, Debug)]
pub struct Session {
    pub id: String,
    pub user_id: String,
    pub username: String,
    pub created_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
    pub ip: String,
    pub user_agent: String,
}

/// Sign in. Returns the user and the raw session token (sent once as a cookie).
pub fn login(conn: &Connection, username: &str, password: &str, remember: bool, ip: &str, ua: &str) -> AppResult<(User, String)> {
    let row: Option<(String, String, bool)> = conn
        .query_row("SELECT id, password_hash, active FROM users WHERE username = ?1", [username.trim()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let ok = match &row {
        Some((_, hash, active)) => verify_password(hash, password) && *active,
        None => {
            let _ = verify_password(dummy_hash(), password);
            false
        }
    };
    let Some((id, _, _)) = row.filter(|_| ok) else {
        return Err(AppError::Validation { message: "That username and password don't match an active account.".into(), field: None });
    };
    let token = random_token()?;
    let now = chrono::Utc::now();
    let expires = if remember { now + chrono::Duration::days(REMEMBER_DAYS) } else { now + chrono::Duration::hours(SHORT_HOURS) };
    conn.execute(
        "INSERT INTO user_sessions (id, user_id, token_hash, created_at, last_seen_at, expires_at, remember, ip, user_agent) VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8)",
        params![db::new_id(), id, token_hash(&token), db::now(), expires.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(), remember, ip, ua.chars().take(200).collect::<String>()],
    )?;
    conn.execute("UPDATE users SET last_login_at = ?1 WHERE id = ?2", params![db::now(), id])?;
    Ok((get_user(conn, &id)?, token))
}

/// The signed-in user for a token, refreshing its idle timer. None when unknown/expired/revoked.
pub fn session_user(conn: &Connection, token: &str) -> AppResult<Option<(User, String)>> {
    let h = token_hash(token);
    let row: Option<(String, String, String, String, bool)> = conn
        .query_row(
            "SELECT s.id, s.user_id, s.last_seen_at, s.expires_at, s.remember FROM user_sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.revoked_at IS NULL AND u.active = 1",
            [&h],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((sid, uid, last, expires, remember)) = row else { return Ok(None) };
    let now = db::now();
    let idle_cut = (chrono::Utc::now() - chrono::Duration::hours(IDLE_HOURS)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    if expires < now || (!remember && last < idle_cut) {
        return Ok(None);
    }
    // Only write when a minute has passed, so every request isn't a write.
    let minute_ago = (chrono::Utc::now() - chrono::Duration::minutes(1)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    if last < minute_ago {
        conn.execute("UPDATE user_sessions SET last_seen_at = ?1 WHERE id = ?2", params![now, sid])?;
    }
    Ok(Some((get_user(conn, &uid)?, sid)))
}

pub fn logout(conn: &Connection, token: &str) -> AppResult<()> {
    conn.execute("UPDATE user_sessions SET revoked_at = ?1 WHERE token_hash = ?2", params![db::now(), token_hash(token)])?;
    Ok(())
}

pub fn list_sessions(conn: &Connection) -> AppResult<Vec<Session>> {
    let mut st = conn.prepare(
        "SELECT s.id, s.user_id, u.username, s.created_at, s.last_seen_at, s.expires_at, s.ip, s.user_agent FROM user_sessions s
         JOIN users u ON u.id = s.user_id WHERE s.revoked_at IS NULL AND s.expires_at > ?1 ORDER BY s.last_seen_at DESC",
    )?;
    let rows = st.query_map([db::now()], |r| {
        Ok(Session {
            id: r.get(0)?,
            user_id: r.get(1)?,
            username: r.get(2)?,
            created_at: r.get(3)?,
            last_seen_at: r.get(4)?,
            expires_at: r.get(5)?,
            ip: r.get(6)?,
            user_agent: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn revoke_session(conn: &Connection, id: &str) -> AppResult<()> {
    conn.execute("UPDATE user_sessions SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL", params![db::now(), id])?;
    Ok(())
}

pub fn revoke_user_sessions(conn: &Connection, user_id: &str) -> AppResult<()> {
    conn.execute("UPDATE user_sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL", params![db::now(), user_id])?;
    Ok(())
}

/// Who is signed in belongs to this computer, not to a backup (which holds no sessions): a restore
/// carries the open ones over with [`keep_sessions`], and ended ones never come back.
pub fn open_sessions(conn: &Connection) -> AppResult<Vec<Vec<rusqlite::types::Value>>> {
    let mut st = conn.prepare(
        "SELECT id, user_id, token_hash, created_at, last_seen_at, expires_at, remember, ip, user_agent FROM user_sessions WHERE revoked_at IS NULL",
    )?;
    let rows = st.query_map([], |r| (0..9).map(|i| r.get(i)).collect())?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn keep_sessions(conn: &Connection, open: &[Vec<rusqlite::types::Value>]) -> AppResult<()> {
    for s in open {
        conn.execute(
            "INSERT INTO user_sessions (id, user_id, token_hash, created_at, last_seen_at, expires_at, remember, ip, user_agent)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9 WHERE EXISTS (SELECT 1 FROM users WHERE id = ?2)",
            rusqlite::params_from_iter(s),
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------- sign-in rate limiting

const WINDOW: Duration = Duration::from_secs(15 * 60);
const PER_USER: usize = 5;
const PER_IP: usize = 20;

/// Failed sign-ins per username and per address within 15 minutes.
#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, Vec<Instant>>>);

/// The same account however the name is typed: `login` ignores spaces around it and its case.
fn limiter_keys(ip: &str, username: &str) -> (String, String) {
    (format!("ip:{ip}"), format!("user:{}", username.trim().to_lowercase().chars().take(64).collect::<String>()))
}

impl Limiter {
    /// Count an attempt, or refuse it when there were too many. Counted before the password is
    /// checked, so many sent at once can't all get in first; [`Limiter::succeeded`] takes it back.
    pub fn attempt(&self, ip: &str, username: &str) -> AppResult<()> {
        let (ip, user) = limiter_keys(ip, username);
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() > 10_000 {
            // Only expired entries go: a flood can't reset anyone's count.
            m.retain(|_, v| v.iter().any(|t| t.elapsed() < WINDOW));
        }
        for (key, max) in [(&ip, PER_IP), (&user, PER_USER)] {
            if m.get(key).is_some_and(|v| v.iter().filter(|t| t.elapsed() < WINDOW).count() >= max) {
                return Err(AppError::TooMany("Too many failed sign-ins. Wait 15 minutes and try again.".into()));
            }
        }
        for key in [ip, user] {
            let v = m.entry(key).or_default();
            v.retain(|t| t.elapsed() < WINDOW);
            v.push(Instant::now());
        }
        Ok(())
    }
    pub fn succeeded(&self, ip: &str, username: &str) {
        let (ip, user) = limiter_keys(ip, username);
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.remove(&user);
        if let Some(v) = m.get_mut(&ip) {
            v.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin(conn: &Connection) -> User {
        create_user(
            conn,
            &NewUser {
                username: "boss".into(),
                display_name: "Boss".into(),
                password: "correct horse battery".into(),
                role: "admin".into(),
                must_change_password: false,
            },
        )
        .unwrap()
    }

    #[test]
    fn login_session_logout() {
        let conn = db::open_memory().unwrap();
        admin(&conn);
        assert!(login(&conn, "boss", "wrong password!!", false, "1.2.3.4", "t").is_err());
        let (u, token) = login(&conn, "BOSS", "correct horse battery", false, "1.2.3.4", "t").unwrap();
        assert!(u.can("users.manage"));
        let stored: String = conn.query_row("SELECT token_hash FROM user_sessions", [], |r| r.get(0)).unwrap();
        assert_ne!(stored, token, "only a hash of the token is stored");
        assert!(session_user(&conn, &token).unwrap().is_some());
        logout(&conn, &token).unwrap();
        assert!(session_user(&conn, &token).unwrap().is_none());
    }

    #[test]
    fn roles_and_overrides() {
        let conn = db::open_memory().unwrap();
        admin(&conn);
        let e = create_user(
            &conn,
            &NewUser {
                username: "emp".into(),
                display_name: "".into(),
                password: "0123456789".into(),
                role: "employee".into(),
                must_change_password: false,
            },
        )
        .unwrap();
        assert!(e.can("vehicles.edit") && !e.can("vehicles.publish") && !e.can("vehicles.costs"));
        let e = update_user(
            &conn,
            &e.id,
            &UserPatch { overrides: Some([("vehicles.publish".to_string(), true)].into()), ..Default::default() },
        )
        .unwrap();
        assert!(e.can("vehicles.publish"));
        let v = create_user(
            &conn,
            &NewUser {
                username: "v".into(),
                display_name: "".into(),
                password: "0123456789".into(),
                role: "viewer".into(),
                must_change_password: false,
            },
        )
        .unwrap();
        assert_eq!(v.permissions, vec!["vehicles.view"]);
    }

    #[test]
    fn last_admin_is_kept() {
        let conn = db::open_memory().unwrap();
        let a = admin(&conn);
        assert!(update_user(&conn, &a.id, &UserPatch { active: Some(false), ..Default::default() }).is_err());
        assert!(update_user(&conn, &a.id, &UserPatch { role: Some("viewer".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn deactivating_revokes_sessions() {
        let conn = db::open_memory().unwrap();
        admin(&conn);
        let e = create_user(
            &conn,
            &NewUser {
                username: "emp".into(),
                display_name: "".into(),
                password: "0123456789".into(),
                role: "employee".into(),
                must_change_password: false,
            },
        )
        .unwrap();
        let (_, t) = login(&conn, "emp", "0123456789", true, "ip", "ua").unwrap();
        update_user(&conn, &e.id, &UserPatch { active: Some(false), ..Default::default() }).unwrap();
        assert!(session_user(&conn, &t).unwrap().is_none());
    }

    #[test]
    fn limiter_blocks_after_five() {
        let l = Limiter::default();
        for name in ["Bob", "bob", " bob", "BOB\t", "bob  "] {
            l.attempt("ip", name).unwrap();
        }
        assert!(l.attempt("other-ip", " BOB ").is_err(), "spaces and case don't start a new count");
        l.succeeded("ip", "bob");
        assert!(l.attempt("ip", "bob").is_ok());
    }

    #[test]
    fn limiter_survives_bursts_and_floods() {
        let l = Limiter::default();
        let passed = std::thread::scope(|s| {
            let all: Vec<_> = (0..40)
                .map(|i| {
                    s.spawn({
                        let l = &l;
                        move || l.attempt(&format!("ip{i}"), "boss").is_ok()
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count()
        });
        assert_eq!(passed, PER_USER, "attempts sent at once count one by one");
        for i in 0..10_100 {
            let _ = l.attempt(&format!("flood{i}"), &format!("nobody{i}"));
        }
        assert!(l.attempt("fresh", "boss").is_err(), "a flood of other names resets nothing");
        // Signing in fine never uses up an address's attempts.
        for _ in 0..PER_IP * 2 {
            l.attempt("office", "ann").unwrap();
            l.succeeded("office", "ann");
        }
    }
}
