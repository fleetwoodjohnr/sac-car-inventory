//! NHTSA vPIC VIN decoding (https://vpic.nhtsa.dot.gov/api/, DecodeVinValuesExtended) with a
//! permanent log: every lookup records the endpoint, HTTP status, NHTSA error codes and text,
//! the complete raw JSON, the normalized values and who asked.
//!
//! NHTSA notes a missing value means "no data", not that a feature is absent, so missing values
//! stay missing, and decoded values are "unverified" until an employee confirms them. A decode
//! describes how the vehicle was built; it is not a history, title or condition report.

use crate::audit::{self, Actor};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::http::{Auth, Body};
use crate::state::Core;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

const WHO: &str = "NHTSA vPIC";
const CACHE_DAYS: i64 = 30;

/// vPIC variable → (our key, unit). Unmapped non-empty variables are kept as `vpic.<Name>`.
const MAP: &[(&str, &str, Option<&str>)] = &[
    ("ModelYear", "model_year", None),
    ("Make", "make", None),
    ("Model", "model", None),
    ("Trim", "trim", None),
    ("Series", "series", None),
    ("Manufacturer", "manufacturer", None),
    ("VehicleType", "vehicle_type", None),
    ("BodyClass", "body_class", None),
    ("EngineManufacturer", "engine_manufacturer", None),
    ("EngineModel", "engine_model", None),
    ("DisplacementL", "engine_displacement_l", Some("L")),
    ("EngineCylinders", "engine_cylinders", None),
    ("EngineConfiguration", "engine_configuration", None),
    ("EngineHP", "engine_hp", Some("hp")),
    ("FuelTypePrimary", "fuel_type", None),
    ("FuelTypeSecondary", "fuel_type_secondary", None),
    ("TransmissionStyle", "transmission_style", None),
    ("TransmissionSpeeds", "transmission_speeds", None),
    ("DriveType", "drive_type", None),
    ("Doors", "doors", None),
    ("Seats", "seats", None),
    ("Axles", "axles", None),
    ("GVWR", "gvwr", None),
    ("PlantCountry", "plant_country", None),
    ("PlantCity", "plant_city", None),
    ("PlantState", "plant_state", None),
    ("PlantCompanyName", "plant_company", None),
    ("AirBagLocFront", "airbags_front", None),
    ("AirBagLocSide", "airbags_side", None),
    ("AirBagLocCurtain", "airbags_curtain", None),
    ("AirBagLocKnee", "airbags_knee", None),
    ("ABS", "abs", None),
    ("ESC", "electronic_stability_control", None),
    ("TPMS", "tpms", None),
    ("BackupCamera", "backup_camera", None),
    ("BlindSpotMon", "blind_spot_warning", None),
    ("ForwardCollisionWarning", "forward_collision_warning", None),
    ("LaneDepartureWarning", "lane_departure_warning", None),
    ("AdaptiveCruiseControl", "adaptive_cruise_control", None),
];

/// Lookup bookkeeping, not facts about the vehicle (kept in the lookup log instead).
const SKIP: &[&str] = &["VIN", "ErrorCode", "ErrorText", "AdditionalErrorText", "SuggestedVIN", "PossibleValues"];

/// Where a decoded key sorts among columns: the main values first, in [`MAP`] order.
pub fn order(key: &str) -> usize {
    MAP.iter().position(|(_, k, _)| *k == key).unwrap_or(MAP.len())
}

/// A decoded key as NHTSA names it, spaced for people: "engine_hp" → "Engine HP",
/// "vpic.AirBagLocFront" → "Air Bag Loc Front".
pub fn label(key: &str) -> String {
    let name = MAP.iter().find(|(_, k, _)| *k == key).map(|(f, _, _)| *f).unwrap_or_else(|| key.strip_prefix("vpic.").unwrap_or(key));
    let c: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &ch) in c.iter().enumerate() {
        if ch == '_' {
            out.push(' ');
            continue;
        }
        let prev = i.checked_sub(1).map(|j| c[j]);
        let next = c.get(i + 1);
        let boundary = ch.is_uppercase()
            && prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit() || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase())));
        if boundary && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DecodedValue {
    pub key: String,
    pub value: String,
    pub unit: Option<String>,
    pub source_ref: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Decoded {
    pub vin: String,
    pub error_codes: Vec<String>,
    pub message: String,
    pub identified: bool,
    pub values: Vec<DecodedValue>,
    pub suggested_vin: Option<String>,
}

fn text(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!s.is_empty() && s != "Not Applicable").then_some(s)
}

pub fn parse_result(r: &HashMap<String, Value>) -> Decoded {
    let get = |k: &str| r.get(k).and_then(text);
    let error_codes: Vec<String> = r
        .get("ErrorCode")
        .and_then(|v| v.as_str())
        .map(|c| c.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let mut message = r.get("ErrorText").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    if let Some(extra) = get("AdditionalErrorText") {
        message = format!("{message} {extra}").trim().to_string();
    }
    let mut values = Vec::new();
    let mut used: Vec<&str> = SKIP.to_vec();
    for (field, key, unit) in MAP {
        used.push(field);
        if let Some(v) = get(field) {
            values.push(DecodedValue { key: (*key).into(), value: v, unit: unit.map(Into::into), source_ref: (*field).into() });
        }
    }
    let mut rest: Vec<(&String, String)> =
        r.iter().filter(|(k, _)| !used.contains(&k.as_str())).filter_map(|(k, v)| text(v).map(|t| (k, t))).collect();
    rest.sort();
    for (k, v) in rest {
        values.push(DecodedValue { key: format!("vpic.{k}"), value: v, unit: None, source_ref: k.clone() });
    }
    let identified = values.iter().any(|v| v.key == "make") && values.iter().any(|v| v.key == "model" || v.key == "model_year");
    Decoded {
        vin: get("VIN").unwrap_or_default(),
        error_codes,
        message,
        identified,
        values,
        suggested_vin: get("SuggestedVIN").filter(|s| !s.contains('!')),
    }
}

pub fn parse(body: &str) -> AppResult<Decoded> {
    #[derive(serde::Deserialize)]
    struct Envelope {
        #[serde(rename = "Results")]
        results: Vec<HashMap<String, Value>>,
    }
    let env: Envelope =
        serde_json::from_str(body).map_err(|_| AppError::provider(format!("{WHO} sent a response the app couldn't read.")))?;
    env.results.first().map(parse_result).ok_or_else(|| AppError::provider(format!("{WHO} returned no result.")))
}

/// "HONDA" → "Honda", "MERCEDES-BENZ" → "Mercedes-Benz"; short acronyms (BMW, GMC) stay.
fn tidy_make(s: &str) -> String {
    if s.len() <= 3 || s.chars().any(|c| c.is_lowercase()) {
        return s.to_string();
    }
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        out.extend(if start { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() });
        start = !c.is_alphanumeric();
    }
    out
}

/// Vehicle fields proposed by a decode. Only filled from values NHTSA actually returned.
pub fn proposed(d: &Decoded) -> serde_json::Map<String, Value> {
    let g = |k: &str| d.values.iter().find(|v| v.key == k).map(|v| v.value.clone());
    let mut m = serde_json::Map::new();
    if let Some(y) = g("model_year").and_then(|y| y.parse::<i64>().ok()) {
        m.insert("year".into(), json!(y));
    }
    for (field, key) in [
        ("model", "model"),
        ("trim", "trim"),
        ("vehicle_type", "vehicle_type"),
        ("body_style", "body_class"),
        ("drivetrain", "drive_type"),
        ("fuel_type", "fuel_type"),
    ] {
        if let Some(v) = g(key) {
            m.insert(field.into(), json!(v));
        }
    }
    if let Some(v) = g("make") {
        m.insert("make".into(), json!(tidy_make(&v)));
    }
    if let Some(t) = g("transmission_style") {
        let t = match g("transmission_speeds") {
            Some(n) => format!("{n}-Speed {t}"),
            None => t,
        };
        m.insert("transmission".into(), json!(t));
    }
    let disp = g("engine_displacement_l").and_then(|d| d.parse::<f64>().ok()).map(|d| format!("{d:.1}L"));
    let cyl = g("engine_cylinders").map(|c| match g("engine_configuration").as_deref() {
        Some(x) if x.starts_with('V') => format!("V{c}"),
        Some(x) if x.starts_with("In-Line") => format!("I{c}"),
        Some(x) if x.contains("Horizontal") || x.contains("Flat") => format!("H{c}"),
        _ => format!("{c}-cyl"),
    });
    let engine = [disp, cyl].into_iter().flatten().collect::<Vec<_>>().join(" ");
    if !engine.is_empty() {
        m.insert("engine".into(), json!(engine));
    }
    if let Some(d) = g("doors").and_then(|d| d.parse::<i64>().ok()) {
        m.insert("doors".into(), json!(d));
    }
    m
}

#[derive(Serialize, Debug)]
pub struct Lookup {
    pub id: String,
    pub vin: String,
    pub requested_at: String,
    pub endpoint: String,
    /// ok, warning (NHTSA flagged something), error, offline (saved copy used), cached
    pub status: String,
    pub http_status: Option<i64>,
    pub error_codes: Vec<String>,
    pub error_text: String,
    pub values: Vec<DecodedValue>,
    pub proposed: serde_json::Map<String, Value>,
    pub suggested_vin: Option<String>,
    pub identified: bool,
    pub vehicle_id: Option<String>,
    pub username: Option<String>,
    pub vin_check: Value,
    pub raw_response_id: Option<String>,
}

fn store_raw(conn: &Connection, body: &str) -> AppResult<String> {
    let sha = crate::auth::hex(&Sha256::digest(body.as_bytes()));
    if let Some(id) = conn.query_row("SELECT id FROM vin_raw_responses WHERE sha256 = ?1", [&sha], |r| r.get::<_, String>(0)).optional()? {
        return Ok(id);
    }
    let id = db::new_id();
    conn.execute(
        "INSERT INTO vin_raw_responses (id, sha256, body, received_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, sha, body, db::now()],
    )?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
fn log(
    conn: &Connection,
    who: &Actor,
    vin: &str,
    vehicle_id: Option<&str>,
    endpoint: &str,
    status: &str,
    http_status: Option<u16>,
    d: Option<&Decoded>,
    error_text: &str,
    raw_id: Option<&str>,
) -> AppResult<String> {
    let id = db::new_id();
    conn.execute(
        "INSERT INTO vin_lookup_history (id, vin, vehicle_id, requested_at, endpoint, status, http_status, error_codes, error_text, normalized, raw_response_id, user_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            vin,
            vehicle_id,
            db::now(),
            endpoint,
            status,
            http_status,
            d.map(|d| d.error_codes.join(",")).unwrap_or_default(),
            if error_text.is_empty() { d.map(|d| d.message.clone()).unwrap_or_default() } else { error_text.to_string() },
            serde_json::to_string(&d.map(|d| d.values.clone()).unwrap_or_default())?,
            raw_id,
            who.user_id
        ],
    )?;
    audit::record(conn, who, "vin.lookup", vehicle_id, &format!("VIN lookup {vin}: {status}"), None, None)?;
    Ok(id)
}

/// A decode status from NHTSA's codes: "0" is clean; anything else is worth a look.
fn status_of(d: &Decoded) -> &'static str {
    if !d.identified {
        "error"
    } else if d.error_codes.iter().all(|c| c == "0") {
        "ok"
    } else {
        "warning"
    }
}

/// Decode a VIN, logging the attempt. Uses a saved answer younger than 30 days unless
/// `refresh`; when NHTSA can't be reached, falls back to the newest saved answer.
pub async fn lookup(core: &Core, who: &Actor, raw_vin: &str, vehicle_id: Option<&str>, refresh: bool) -> AppResult<Lookup> {
    let vin = crate::vin::normalize(raw_vin);
    let check = crate::vin::check(&vin);
    if let crate::vin::VinCheck::Invalid { reason } = &check {
        return Err(AppError::invalid("vin", reason.clone()));
    }
    let endpoint = format!("{}/DecodeVinValuesExtended/{}?format=json", core.endpoints.vpic, vin);
    let saved = |max_age_days: Option<i64>| -> AppResult<Option<(String, String)>> {
        core.read(|c| {
            let cut = max_age_days
                .map(|d| (chrono::Utc::now() - chrono::Duration::days(d)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
                .unwrap_or_default();
            Ok(c.query_row(
                "SELECT r.id, r.body FROM vin_lookup_history h JOIN vin_raw_responses r ON r.id = h.raw_response_id
                 WHERE h.vin = ?1 AND h.status IN ('ok', 'warning') AND h.requested_at >= ?2 ORDER BY h.requested_at DESC LIMIT 1",
                params![vin, cut],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
    };
    if !refresh && let Some((raw_id, body)) = saved(Some(CACHE_DAYS))? {
        let d = parse(&body)?;
        let id = core.tx(|c| log(c, who, &vin, vehicle_id, &endpoint, "cached", None, Some(&d), "", Some(&raw_id)))?;
        return get(core, &id);
    }
    let result = core.http.send(&endpoint, Body::None, Auth::None, Some("application/json"), WHO).await;
    let id = match result {
        Ok(reply) if (200..300).contains(&reply.status) => {
            let body = String::from_utf8_lossy(&reply.body).to_string();
            match parse(&body) {
                Ok(d) => core.tx(|c| {
                    let raw = store_raw(c, &body)?;
                    log(c, who, &vin, vehicle_id, &endpoint, status_of(&d), Some(reply.status), Some(&d), "", Some(&raw))
                })?,
                Err(e) => core.tx(|c| {
                    let raw = store_raw(c, &body)?;
                    log(c, who, &vin, vehicle_id, &endpoint, "error", Some(reply.status), None, &e.to_string(), Some(&raw))
                })?,
            }
        }
        Ok(reply) => {
            let msg = if reply.status == 429 {
                "NHTSA is limiting requests. Try again in a few minutes."
            } else {
                "NHTSA answered with an error."
            };
            core.tx(|c| log(c, who, &vin, vehicle_id, &endpoint, "error", Some(reply.status), None, msg, None))?
        }
        Err(e) => {
            // Offline: use the newest saved answer, however old, and say so.
            if let Some((raw_id, body)) = saved(None)? {
                let d = parse(&body)?;
                core.tx(|c| {
                    log(
                        c,
                        who,
                        &vin,
                        vehicle_id,
                        &endpoint,
                        "offline",
                        None,
                        Some(&d),
                        &format!("{e} Showing the last saved answer."),
                        Some(&raw_id),
                    )
                })?
            } else {
                core.tx(|c| log(c, who, &vin, vehicle_id, &endpoint, "error", None, None, &e.to_string(), None))?;
                return Err(e);
            }
        }
    };
    get(core, &id)
}

pub fn get(core: &Core, id: &str) -> AppResult<Lookup> {
    core.read(|c| get_conn(c, id))
}

pub fn get_conn(conn: &Connection, id: &str) -> AppResult<Lookup> {
    let l = conn
        .query_row(
            "SELECT h.id, h.vin, h.requested_at, h.endpoint, h.status, h.http_status, h.error_codes, h.error_text, h.normalized, h.vehicle_id,
                    u.display_name, h.raw_response_id, r.body
             FROM vin_lookup_history h LEFT JOIN users u ON u.id = h.user_id LEFT JOIN vin_raw_responses r ON r.id = h.raw_response_id WHERE h.id = ?1",
            [id],
            |r| {
                let codes: String = r.get(6)?;
                let values: Vec<DecodedValue> = serde_json::from_str::<Vec<Value>>(&r.get::<_, String>(8)?)
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|v| {
                        Some(DecodedValue {
                            key: v["key"].as_str()?.into(),
                            value: v["value"].as_str()?.into(),
                            unit: v["unit"].as_str().map(Into::into),
                            source_ref: v["source_ref"].as_str().unwrap_or_default().into(),
                        })
                    })
                    .collect();
                let body: Option<String> = r.get(12)?;
                let vin: String = r.get(1)?;
                Ok((
                    Lookup {
                        id: r.get(0)?,
                        vin_check: serde_json::to_value(crate::vin::check(&vin)).unwrap_or(Value::Null),
                        vin,
                        requested_at: r.get(2)?,
                        endpoint: r.get(3)?,
                        status: r.get(4)?,
                        http_status: r.get(5)?,
                        error_codes: codes.split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
                        error_text: r.get(7)?,
                        identified: false,
                        proposed: Default::default(),
                        suggested_vin: None,
                        values,
                        vehicle_id: r.get(9)?,
                        username: r.get(10)?,
                        raw_response_id: r.get(11)?,
                    },
                    body,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| AppError::not_found("That VIN lookup"))?;
    let (mut lookup, body) = l;
    if let Some(d) = body.as_deref().and_then(|b| parse(b).ok()) {
        // Read again from NHTSA's full answer, so values an older version left out appear.
        lookup.values = d.values.clone();
        lookup.identified = d.identified;
        lookup.suggested_vin = d.suggested_vin.clone();
        lookup.proposed = proposed(&d);
    }
    Ok(lookup)
}

pub fn raw(conn: &Connection, id: &str) -> AppResult<String> {
    conn.query_row(
        "SELECT r.body FROM vin_lookup_history h JOIN vin_raw_responses r ON r.id = h.raw_response_id WHERE h.id = ?1",
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| AppError::not_found("A saved NHTSA response for that lookup"))
}

#[derive(Serialize, Debug)]
pub struct HistoryItem {
    pub id: String,
    pub vin: String,
    pub requested_at: String,
    pub status: String,
    pub error_text: String,
    pub vehicle_id: Option<String>,
    pub vehicle: Option<String>,
    pub username: Option<String>,
    pub summary: String,
}

pub fn history(conn: &Connection, q: &str, vehicle_id: Option<&str>, limit: i64) -> AppResult<Vec<HistoryItem>> {
    let mut st = conn.prepare(
        "SELECT h.id, h.vin, h.requested_at, h.status, h.error_text, h.vehicle_id,
                CASE WHEN v.id IS NULL THEN NULL ELSE v.stock_number END, u.display_name, h.normalized
         FROM vin_lookup_history h LEFT JOIN vehicles v ON v.id = h.vehicle_id LEFT JOIN users u ON u.id = h.user_id
         WHERE (h.vin LIKE ?1 OR v.stock_number LIKE ?1) AND (?2 IS NULL OR h.vehicle_id = ?2)
         ORDER BY h.requested_at DESC LIMIT ?3",
    )?;
    let rows = st.query_map(params![format!("%{}%", q.trim().to_uppercase()), vehicle_id, limit.clamp(1, 1000)], |r| {
        let vals: Vec<Value> = serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default();
        let g = |k: &str| vals.iter().find(|v| v["key"] == k).and_then(|v| v["value"].as_str()).unwrap_or("").to_string();
        Ok(HistoryItem {
            id: r.get(0)?,
            vin: r.get(1)?,
            requested_at: r.get(2)?,
            status: r.get(3)?,
            error_text: r.get(4)?,
            vehicle_id: r.get(5)?,
            vehicle: r.get(6)?,
            username: r.get(7)?,
            summary: db::clean(&format!("{} {} {}", g("model_year"), g("make"), g("model"))),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Values that differ between two lookups: (key, older, newer).
pub fn compare(conn: &Connection, older: &str, newer: &str) -> AppResult<Vec<(String, Option<String>, Option<String>)>> {
    let a = get_conn(conn, older)?;
    let b = get_conn(conn, newer)?;
    let mut keys: Vec<String> = a.values.iter().chain(b.values.iter()).map(|v| v.key.clone()).collect();
    keys.sort();
    keys.dedup();
    let val = |l: &Lookup, k: &str| l.values.iter().find(|v| v.key == k).map(|v| v.value.clone());
    Ok(keys
        .into_iter()
        .filter_map(|k| {
            let (x, y) = (val(&a, &k), val(&b, &k));
            (x != y).then_some((k, x, y))
        })
        .collect())
}

/// Save a lookup's decoded values on a vehicle as (unverified) specifications.
pub fn attach(conn: &Connection, vehicle_id: &str, lookup_id: &str) -> AppResult<()> {
    let l = get_conn(conn, lookup_id)?;
    conn.execute("UPDATE vin_lookup_history SET vehicle_id = ?1 WHERE id = ?2 AND vehicle_id IS NULL", params![vehicle_id, lookup_id])?;
    conn.execute("DELETE FROM vehicle_specifications WHERE vehicle_id = ?1 AND source = 'nhtsa'", [vehicle_id])?;
    let put = |k: &str, v: &str, unit: Option<&str>| {
        conn.execute(
            "INSERT INTO vehicle_specifications (vehicle_id, key, value, unit, source, verified, lookup_id) VALUES (?1, ?2, ?3, ?4, 'nhtsa', 0, ?5)
             ON CONFLICT(vehicle_id, key) DO UPDATE SET value = excluded.value, unit = excluded.unit, verified = 0, lookup_id = excluded.lookup_id
             WHERE vehicle_specifications.source = 'nhtsa'",
            params![vehicle_id, k, v, unit, lookup_id],
        )
    };
    for v in &l.values {
        put(&v.key, &v.value, v.unit.as_deref())?;
    }
    for (k, v) in &l.proposed {
        let s = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        put(&format!("field.{k}"), &s, None)?;
    }
    // Recalls and safety ratings follow the decoded year, make and model.
    crate::sync::enqueue(conn, crate::sync::NHTSA, vehicle_id)?;
    Ok(())
}

/// Re-run on an existing vehicle: attach the result and fill decodable fields, except those an
/// employee overrode. Returns the fields that were filled.
pub fn apply_to_vehicle(conn: &Connection, who: &Actor, vehicle_id: &str, lookup_id: &str) -> AppResult<Vec<String>> {
    attach(conn, vehicle_id, lookup_id)?;
    let l = get_conn(conn, lookup_id)?;
    let overridden: Vec<String> = {
        let mut st = conn.prepare("SELECT field FROM manual_overrides WHERE vehicle_id = ?1")?;
        st.query_map([vehicle_id], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    let mut filled = vec![];
    for (k, v) in &l.proposed {
        if overridden.contains(k) || !crate::vehicles::DECODABLE.contains(&k.as_str()) {
            continue;
        }
        conn.execute(
            &format!("UPDATE vehicles SET {k} = ?1 WHERE id = ?2"),
            params![
                match v {
                    Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                    Value::Number(n) => rusqlite::types::Value::Integer(n.as_i64().unwrap_or_default()),
                    _ => rusqlite::types::Value::Null,
                },
                vehicle_id
            ],
        )?;
        filled.push(k.clone());
    }
    conn.execute("UPDATE vehicles SET updated_at = ?1, revision = revision + 1 WHERE id = ?2", params![db::now(), vehicle_id])?;
    audit::record(
        conn,
        who,
        "vin.applied",
        Some(vehicle_id),
        &format!("Filled {} from the VIN decode (kept {} manual values)", filled.join(", "), overridden.len()),
        None,
        None,
    )?;
    crate::sync::vehicle_changed(conn, vehicle_id)?;
    if !filled.is_empty() {
        // The Drive folder is named after the year, make and model.
        crate::sync::enqueue(conn, crate::sync::DRIVE_FOLDER, vehicle_id)?;
    }
    Ok(filled)
}

/// A lookup's values as CSV.
pub fn csv(l: &Lookup) -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(["vin", "looked_up", "status", "field", "value", "unit", "nhtsa_variable"]).map_err(crate::export::csv_err)?;
    for v in &l.values {
        w.write_record([
            &l.vin,
            &l.requested_at,
            &l.status,
            &v.key,
            &crate::export::cell(&v.value),
            v.unit.as_deref().unwrap_or(""),
            &v.source_ref,
        ])
        .map_err(crate::export::csv_err)?;
    }
    w.into_inner().map_err(|e| AppError::Other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/vpic/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn proposes_only_returned_values() {
        let d = parse(&fixture("decode_1HGCM82633A004352.json")).unwrap();
        let p = proposed(&d);
        assert_eq!(p["year"], 2003);
        assert_eq!(p["make"], "Honda");
        assert_eq!(p["model"], "Accord");
        assert_eq!(p["engine"], "3.0L V6");
        assert!(p.get("drivetrain").is_none(), "NHTSA gave no drive type, so none is proposed");
        assert_eq!(tidy_make("MERCEDES-BENZ"), "Mercedes-Benz");
        assert_eq!(tidy_make("BMW"), "BMW");
    }

    #[test]
    fn flags_problem_decodes() {
        assert_eq!(status_of(&parse(&fixture("decode_checkdigit_error.json")).unwrap()), "warning");
        assert_eq!(status_of(&parse(&fixture("decode_unknown.json")).unwrap()), "error");
        assert!(parse("<html>").is_err());
    }

    fn core_with(server: &str) -> Core {
        let dir = tempfile::tempdir().unwrap().keep();
        let mut core = Core::memory(dir).unwrap();
        core.endpoints.vpic = server.to_string();
        core
    }

    #[tokio::test]
    async fn logs_every_lookup_caches_and_works_offline() {
        use wiremock::matchers::path_regex;
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(path_regex("/DecodeVinValuesExtended/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("decode_1HGCM82633A004352.json")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        let mut core = core_with(&server.uri());
        let who = Actor::system();
        let a = lookup(&core, &who, "1hgcm82633a004352", None, false).await.unwrap();
        assert_eq!((a.status.as_str(), a.http_status), ("ok", Some(200)));
        assert!(core.read(|c| raw(c, &a.id)).unwrap().contains("\"Results\""), "full raw JSON is kept");
        let b = lookup(&core, &who, "1HGCM82633A004352", None, false).await.unwrap();
        assert_eq!(b.status, "cached");
        // Nothing listens on port 9: connection refused, like being offline.
        core.endpoints.vpic = "http://127.0.0.1:9".into();
        let c = lookup(&core, &who, "1HGCM82633A004352", None, true).await.unwrap();
        assert_eq!(c.status, "offline");
        assert_eq!(c.proposed["model"], "Accord");
        let n = core.read(|c| Ok(history(c, "", None, 100)?.len())).unwrap();
        assert_eq!(n, 3, "every lookup is logged");
        assert!(lookup(&core, &who, "3N1AB7AP4KY250873", None, false).await.is_err(), "never-seen VIN offline is an error");
        assert_eq!(core.read(|c| Ok(history(c, "3N1", None, 100)?[0].status.clone())).unwrap(), "error");
    }

    #[test]
    fn rerun_respects_manual_values() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        let raw_id = store_raw(&conn, &fixture("decode_1HGCM82633A004352.json")).unwrap();
        let d = parse(&fixture("decode_1HGCM82633A004352.json")).unwrap();
        let l = log(&conn, &who, "1HGCM82633A004352", None, "x", "ok", Some(200), Some(&d), "", Some(&raw_id)).unwrap();
        let v = crate::vehicles::create(
            &conn,
            &who,
            &crate::vehicles::Input { lookup_id: Some(l.clone()), model: Some("Accord Coupe".into()), ..Default::default() },
        )
        .unwrap();
        let filled = apply_to_vehicle(&conn, &who, &v.id, &l).unwrap();
        let after = crate::vehicles::get(&conn, &v.id).unwrap();
        assert_eq!(after.model, "Accord Coupe", "manual model kept");
        assert_eq!(after.make, "Honda");
        assert!(filled.contains(&"make".to_string()) && !filled.contains(&"model".to_string()));
        let specs: i64 = conn
            .query_row("SELECT COUNT(*) FROM vehicle_specifications WHERE vehicle_id = ?1 AND verified = 0", [&v.id], |r| r.get(0))
            .unwrap();
        assert!(specs > 10, "decoded specs stored as unverified");
    }

    #[test]
    fn labels_read_like_nhtsa_names() {
        assert_eq!(label("engine_hp"), "Engine HP");
        assert_eq!(label("model_year"), "Model Year");
        assert_eq!(label("vpic.AirBagLocFront"), "Air Bag Loc Front");
        assert_eq!(label("vpic.NCSABodyType"), "NCSA Body Type");
        assert_eq!(label("vpic.GVWR_to"), "GVWR to");
        assert_eq!(label("vpic.DisplacementCC"), "Displacement CC");
        assert!(order("model_year") < order("abs") && order("abs") < order("vpic.ValveTrainDesign"));
    }

    /// Updating a 0.3.0 database brings the inventory in use up to date, offline.
    #[test]
    fn updating_from_0_3_0_refreshes_the_inventory_in_use() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        for (i, sql) in db::MIGRATIONS[..2].iter().enumerate() {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", i as i64 + 1).unwrap();
        }
        let who = Actor::system();
        let body = fixture("decode_1HGCM82633A004352.json");
        let raw_id = store_raw(&conn, &body).unwrap();
        let l = log(&conn, &who, "1HGCM82633A004352", None, "x", "ok", Some(200), Some(&parse(&body).unwrap()), "", Some(&raw_id)).unwrap();
        let v = crate::vehicles::create(&conn, &who, &crate::vehicles::Input { lookup_id: Some(l.clone()), ..Default::default() }).unwrap();
        // A second decoded car whose specifications someone checked against it.
        let checked = crate::vehicles::create(&conn, &who, &crate::vehicles::Input { lookup_id: Some(l), ..Default::default() }).unwrap();
        crate::vehicles::verify_specs(&conn, &who, &checked.id).unwrap();
        // What 0.3.0 left behind: no NCSA values (in the lookup log too), a Drive folder, a listed
        // car, a saved mapping.
        conn.execute("DELETE FROM vehicle_specifications WHERE key LIKE 'vpic.NCSA%' OR key = 'vpic.MakeID'", []).unwrap();
        conn.execute(
            "UPDATE vin_lookup_history SET normalized = (SELECT json_group_array(json(e.value)) FROM json_each(normalized) e
             WHERE NOT (json_extract(e.value, '$.key') LIKE 'vpic.NCSA%' OR json_extract(e.value, '$.key') = 'vpic.MakeID'))",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE vehicles SET vin = '1HGCM82633A004352', year = 2003, make = 'Honda', model = 'Accord', status = 'available', published = 1, drive_folder_id = 'F1' WHERE id = ?1",
            [&v.id],
        )
        .unwrap();
        conn.execute("INSERT INTO spreadsheet_mappings (field, column_name) VALUES ('vin', 'VIN'), ('photo_6', 'Photo6')", []).unwrap();
        conn.execute("DELETE FROM sync_jobs", []).unwrap();

        db::migrate(&mut conn, |_, _| Ok(())).unwrap();
        assert_eq!(db::user_version(&conn).unwrap(), db::schema_version());
        let has =
            |key: &str| db::exists(&conn, "SELECT 1 FROM vehicle_specifications WHERE vehicle_id = ?1 AND key = ?2", [&v.id, key]).unwrap();
        assert!(has("vpic.NCSAMake") && has("vpic.MakeID"), "re-read from the stored NHTSA answer");
        let unchecked = |id: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM vehicle_specifications WHERE vehicle_id = ?1 AND source = 'nhtsa' AND verified = 0",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(unchecked(&checked.id), 0, "checked specifications stay checked, new values included");
        assert!(unchecked(&v.id) > 0);
        for kind in ["drive_folder", "nhtsa_safety", "sheet_vehicle"] {
            assert!(db::exists(&conn, "SELECT 1 FROM sync_jobs WHERE kind = ?1 AND target_id = ?2", [kind, &v.id]).unwrap(), "{kind}");
        }
        assert!(db::exists(&conn, "SELECT 1 FROM sync_jobs WHERE kind = 'sheet_all'", []).unwrap());
        let photos: i64 =
            conn.query_row("SELECT COUNT(*) FROM spreadsheet_mappings WHERE field GLOB 'photo_[0-9]*'", [], |r| r.get(0)).unwrap();
        assert_eq!(photos, 15, "Photo6 plus Photo7…Photo20");
        // 0.3.3: the one Inventory tab carries the rest of each car's details.
        let details: Vec<String> = conn
            .prepare("SELECT column_name FROM spreadsheet_mappings WHERE field IN ('doors', 'condition', 'vehicle_type', 'features', 'short_description', 'promo_text', 'photo_count', 'date_added', 'page_url') ORDER BY column_name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            details,
            ["Condition", "DateAdded", "Doors", "Features", "PageLink", "PhotoCount", "PromoText", "ShortDescription", "VehicleType"]
        );
        // The jobs are due now (same time format as the queue uses).
        let due: i64 = conn.query_row("SELECT COUNT(*) FROM sync_jobs WHERE next_attempt_at <= ?1", [db::now()], |r| r.get(0)).unwrap();
        let all: i64 = conn.query_row("SELECT COUNT(*) FROM sync_jobs", [], |r| r.get(0)).unwrap();
        assert_eq!(due, all);

        // A new install has nothing to bring up to date.
        let fresh = db::open_memory().unwrap();
        assert!(!db::exists(&fresh, "SELECT 1 FROM sync_jobs", []).unwrap());
    }
}
