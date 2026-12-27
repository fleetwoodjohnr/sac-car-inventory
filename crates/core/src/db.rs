//! SQLite: connection setup, migrations and small row helpers.

use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OptionalExtension};
use rust_decimal::Decimal;
use std::path::Path;

pub const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_init.sql"),
    include_str!("../migrations/0002_default_ports.sql"),
    include_str!("../migrations/0003_photos_nhtsa.sql"),
    include_str!("../migrations/0004_one_sheet.sql"),
    include_str!("../migrations/0005_https_only.sql"),
];

pub fn schema_version() -> i64 {
    MIGRATIONS.len() as i64
}

pub fn configure(conn: &Connection) -> AppResult<()> {
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    Ok(())
}

pub fn user_version(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Apply pending migrations, each in its own transaction. `before_migrate` runs once (with the
/// current version) when an existing database needs upgrading; it takes a backup first.
pub fn migrate(conn: &mut Connection, before_migrate: impl FnOnce(&Connection, i64) -> AppResult<()>) -> AppResult<()> {
    let current = user_version(conn)?;
    let target = schema_version();
    if current > target {
        return Err(AppError::Other(format!(
            "This inventory was saved by a newer version of the app (data version {current}; this version supports {target}). Update the app to open it."
        )));
    }
    if current == target {
        return Ok(());
    }
    if current > 0 {
        before_migrate(conn, current)?;
    }
    for (i, sql) in MIGRATIONS.iter().enumerate() {
        let v = i as i64 + 1;
        if v <= current {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        if v == 3 && current > 0 {
            // Bring the inventory already in use up to date too (not only new setups).
            crate::sync::upgrade_0_3_1(&tx)?;
        }
        if v == 4 && current > 0 {
            crate::sync::upgrade_0_3_3(&tx)?;
        }
        tx.execute("INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)", rusqlite::params![v, now()])?;
        tx.pragma_update(None, "user_version", v)?;
        tx.commit()?;
    }
    let bad: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if bad > 0 {
        return Err(AppError::Other("Foreign-key check failed after migration.".into()));
    }
    Ok(())
}

pub fn open(path: &Path, before_migrate: impl FnOnce(&Connection, i64) -> AppResult<()>) -> AppResult<Connection> {
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&mut conn, before_migrate)?;
    Ok(conn)
}

pub fn open_memory() -> AppResult<Connection> {
    let mut conn = Connection::open_in_memory()?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn, |_, _| Ok(()))?;
    Ok(conn)
}

/// `PRAGMA integrity_check` + foreign keys, for diagnostics and self-test.
pub fn integrity(conn: &Connection) -> AppResult<String> {
    let ok: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    let fk: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    Ok(if ok == "ok" && fk == 0 { "ok".into() } else { format!("{ok}; {fk} broken references") })
}

pub fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

pub fn exists(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> AppResult<bool> {
    Ok(conn.query_row(sql, params, |_| Ok(())).optional()?.is_some())
}

/// Trim and collapse inner whitespace.
pub fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_money(s: Option<&str>) -> Option<Decimal> {
    s.filter(|s| !s.is_empty()).and_then(|s| s.parse().ok())
}

// ------------------------------------------------------------------ key/value settings tables

/// One of the three settings tables (kept apart so backups/exports can treat them differently).
#[derive(Clone, Copy)]
pub enum Store {
    Dealership,
    Integration,
    Application,
}

impl Store {
    fn table(self) -> &'static str {
        match self {
            Store::Dealership => "dealership_settings",
            Store::Integration => "integration_settings",
            Store::Application => "application_settings",
        }
    }
}

pub fn get_setting<T: serde::de::DeserializeOwned>(conn: &Connection, store: Store, key: &str) -> AppResult<Option<T>> {
    let v: Option<String> =
        conn.query_row(&format!("SELECT value FROM {} WHERE key = ?1", store.table()), [key], |r| r.get(0)).optional()?;
    Ok(match v {
        Some(s) => Some(serde_json::from_str(&s)?),
        None => None,
    })
}

pub fn set_setting<T: serde::Serialize>(conn: &Connection, store: Store, key: &str, value: &T) -> AppResult<()> {
    conn.execute(
        &format!("INSERT INTO {} (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", store.table()),
        rusqlite::params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_is_healthy() {
        let conn = open_memory().unwrap();
        assert_eq!(user_version(&conn).unwrap(), schema_version());
        assert_eq!(integrity(&conn).unwrap(), "ok");
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0)).unwrap();
        assert_eq!(n, schema_version());
    }

    #[test]
    fn rejects_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", schema_version() + 1).unwrap();
        assert!(migrate(&mut conn, |_, _| Ok(())).is_err());
    }

    #[test]
    fn moves_old_default_ports_only() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let set = |c: &Connection, k: &str, port: u16, https: u16| {
            c.execute("INSERT INTO application_settings (key, value) VALUES (?1, json_object('server', json_object('port', ?2, 'https_port', ?3)))", rusqlite::params![k, port, https]).unwrap();
        };
        set(&conn, "app", 8080, 8443);
        set(&conn, "other", 8080, 8443);
        migrate(&mut conn, |_, _| Ok(())).unwrap();
        let ports = |c: &Connection, k: &str| -> (i64, i64) {
            c.query_row(
                "SELECT value ->> '$.server.port', value ->> '$.server.https_port' FROM application_settings WHERE key = ?1",
                [k],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(ports(&conn, "app"), (80, 443));
        assert_eq!(ports(&conn, "other"), (8080, 8443), "only the app settings");
        // A port someone chose on purpose stays.
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        set(&conn, "app", 9000, 8443);
        migrate(&mut conn, |_, _| Ok(())).unwrap();
        assert_eq!(ports(&conn, "app"), (9000, 8443));
    }

    #[test]
    fn settings_round_trip() {
        let conn = open_memory().unwrap();
        set_setting(&conn, Store::Application, "x", &vec![1, 2]).unwrap();
        assert_eq!(get_setting::<Vec<i32>>(&conn, Store::Application, "x").unwrap(), Some(vec![1, 2]));
        assert_eq!(get_setting::<i32>(&conn, Store::Dealership, "x").unwrap(), None);
    }

    #[test]
    fn duplicate_guards() {
        let conn = open_memory().unwrap();
        let ins = |id: &str, stock: &str, vin: &str, status: &str| {
            conn.execute(
                "INSERT INTO vehicles (id, stock_number, vin, status, created_at, updated_at, in_stock_since) VALUES (?1, ?2, ?3, ?4, 't', 't', 't')",
                rusqlite::params![id, stock, vin, status],
            )
        };
        ins("a", "S1", "1HGCM82633A004352", "available").unwrap();
        assert!(ins("b", "S2", "1HGCM82633A004352", "draft").is_err(), "same VIN twice on the lot");
        assert!(ins("c", "s1", "", "draft").is_err(), "stock numbers are case-insensitive unique");
        conn.execute("UPDATE vehicles SET status = 'sold' WHERE id = 'a'", []).unwrap();
        ins("d", "S3", "1HGCM82633A004352", "draft").unwrap();
    }

    #[test]
    fn https_update_signs_phones_out_but_not_this_computer() {
        let mut conn = Connection::open_in_memory().unwrap();
        for m in &MIGRATIONS[..4] {
            conn.execute_batch(m).unwrap();
        }
        conn.pragma_update(None, "user_version", 4).unwrap();
        conn.execute("INSERT INTO users (id, username, display_name, password_hash, role, created_at) VALUES ('u', 'boss', 'Boss', 'h', 'admin', 't')", [])
            .unwrap();
        for ip in ["127.0.0.1", "192.168.1.9"] {
            conn.execute("INSERT INTO user_sessions (id, user_id, token_hash, created_at, last_seen_at, expires_at, ip) VALUES (?1, 'u', ?1, 't', 't', 't', ?1)", [ip])
                .unwrap();
        }
        migrate(&mut conn, |_, _| Ok(())).unwrap();
        let open: Vec<String> = conn
            .prepare("SELECT ip FROM user_sessions WHERE revoked_at IS NULL")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(open, ["127.0.0.1"]);
    }
}
