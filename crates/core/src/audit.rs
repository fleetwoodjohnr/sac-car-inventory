//! The activity log. Written in the same transaction as the change it describes. Never holds
//! passwords, tokens or other secrets: callers pass field values, and [`scrub`] drops any key
//! that looks like a secret as a backstop.

use crate::db;
use crate::error::AppResult;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who did something, and from where.
#[derive(Clone, Debug, Default)]
pub struct Actor {
    pub user_id: Option<String>,
    pub username: String,
    pub ip: String,
}

impl Actor {
    pub fn system() -> Self {
        Actor { user_id: None, username: "system".into(), ip: String::new() }
    }
}

fn scrub(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .filter(|(k, _)| {
                    let k = k.to_lowercase();
                    !["password", "token", "secret", "authorization", "cookie", "refresh"].iter().any(|s| k.contains(s))
                })
                .map(|(k, v)| (k, scrub(v)))
                .collect(),
        ),
        other => other,
    }
}

pub fn record(
    conn: &Connection,
    who: &Actor,
    action: &str,
    vehicle_id: Option<&str>,
    summary: &str,
    before: Option<Value>,
    after: Option<Value>,
) -> AppResult<()> {
    conn.execute(
        "INSERT INTO audit_logs (id, at, user_id, username, action, vehicle_id, summary, before, after, ip) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            db::new_id(),
            db::now(),
            who.user_id,
            who.username,
            action,
            vehicle_id,
            summary,
            before.map(|b| scrub(b).to_string()),
            after.map(|a| scrub(a).to_string()),
            who.ip
        ],
    )?;
    Ok(())
}

/// Only the fields that differ between two JSON objects, as (before, after).
pub fn diff(before: &Value, after: &Value) -> (Value, Value) {
    let (mut b, mut a) = (serde_json::Map::new(), serde_json::Map::new());
    if let (Some(bo), Some(ao)) = (before.as_object(), after.as_object()) {
        for (k, av) in ao {
            let bv = bo.get(k).unwrap_or(&Value::Null);
            if bv != av {
                b.insert(k.clone(), bv.clone());
                a.insert(k.clone(), av.clone());
            }
        }
    }
    (Value::Object(b), Value::Object(a))
}

#[derive(Serialize, Debug)]
pub struct Entry {
    pub id: String,
    pub at: String,
    pub username: String,
    pub action: String,
    pub vehicle_id: Option<String>,
    pub vehicle: Option<String>,
    pub summary: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub ip: String,
}

#[derive(Deserialize, Default, Debug)]
pub struct Query {
    pub q: Option<String>,
    pub action: Option<String>,
    pub vehicle_id: Option<String>,
    pub user: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Leave out sign-ins, users, settings and the like (set by the server, not the request).
    #[serde(skip)]
    pub vehicles_only: bool,
}

pub fn search(conn: &Connection, q: &Query) -> AppResult<Vec<Entry>> {
    let like = q.q.as_deref().map(|s| format!("%{}%", s.trim())).unwrap_or_else(|| "%".into());
    let mut st = conn.prepare(
        "SELECT a.id, a.at, a.username, a.action, a.vehicle_id, a.summary, a.before, a.after, a.ip,
                CASE WHEN v.id IS NULL THEN NULL ELSE v.stock_number || ' · ' || COALESCE(v.year, '') || ' ' || v.make || ' ' || v.model END
         FROM audit_logs a LEFT JOIN vehicles v ON v.id = a.vehicle_id
         WHERE (a.summary LIKE ?1 OR a.username LIKE ?1 OR a.action LIKE ?1)
           AND (?2 IS NULL OR a.action = ?2) AND (?3 IS NULL OR a.vehicle_id = ?3) AND (?4 IS NULL OR a.username = ?4)
           AND (?5 IS NULL OR a.at >= ?5) AND (?6 IS NULL OR a.at <= ?6) AND (NOT ?9 OR a.vehicle_id IS NOT NULL)
         ORDER BY a.at DESC LIMIT ?7 OFFSET ?8",
    )?;
    let parse = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
    let rows = st.query_map(
        params![
            like,
            q.action,
            q.vehicle_id,
            q.user,
            q.from,
            q.to,
            q.limit.unwrap_or(200).clamp(1, 5000),
            q.offset.unwrap_or(0).max(0),
            q.vehicles_only
        ],
        |r| {
            Ok(Entry {
                id: r.get(0)?,
                at: r.get(1)?,
                username: r.get(2)?,
                action: r.get(3)?,
                vehicle_id: r.get(4)?,
                summary: r.get(5)?,
                before: parse(r.get(6)?),
                after: parse(r.get(7)?),
                ip: r.get(8)?,
                vehicle: r.get(9)?,
            })
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Take cost figures and notes out of the before/after values, for people who can't see costs.
pub fn hide_costs(entries: &mut [Entry]) {
    for v in entries.iter_mut().flat_map(|e| [&mut e.before, &mut e.after]).flatten() {
        if let Some(o) = v.as_object_mut() {
            o.retain(|k, _| !crate::vehicles::PRIVATE_FIELDS.contains(&k.as_str()));
        }
    }
}

pub fn csv(entries: &[Entry]) -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(["time", "user", "action", "vehicle", "summary", "before", "after", "address"]).map_err(crate::export::csv_err)?;
    for e in entries {
        w.write_record([
            e.at.as_str(),
            &crate::export::cell(&e.username),
            &e.action,
            &crate::export::cell(e.vehicle.as_deref().unwrap_or("")),
            &crate::export::cell(&e.summary),
            &crate::export::cell(&e.before.as_ref().map(|v| v.to_string()).unwrap_or_default()),
            &crate::export::cell(&e.after.as_ref().map(|v| v.to_string()).unwrap_or_default()),
            &e.ip,
        ])
        .map_err(crate::export::csv_err)?;
    }
    w.into_inner().map_err(|e| crate::error::AppError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_never_logged() {
        let conn = db::open_memory().unwrap();
        record(
            &conn,
            &Actor::system(),
            "test",
            None,
            "x",
            None,
            Some(serde_json::json!({"password": "p", "price": "1", "nested": {"refresh_token": "t"}})),
        )
        .unwrap();
        let after: String = conn.query_row("SELECT after FROM audit_logs", [], |r| r.get(0)).unwrap();
        assert!(!after.contains("\"p\"") && !after.contains("refresh") && after.contains("price"));
    }

    #[test]
    fn diffs_only_changes() {
        let (b, a) = diff(&serde_json::json!({"a": 1, "b": 2}), &serde_json::json!({"a": 1, "b": 3}));
        assert_eq!(b, serde_json::json!({"b": 2}));
        assert_eq!(a, serde_json::json!({"b": 3}));
    }
}
