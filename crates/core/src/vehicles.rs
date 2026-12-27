//! Vehicle inventory: records keyed by permanent UUIDs, with price and status history, manual
//! overrides of decoded specifications, archive/delete/restore and the publish checklist.

use crate::audit::{self, Actor};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::sync;
use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, Row, params};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const STATUSES: &[&str] = &["draft", "available", "reserved", "sold"];

/// Fields a VIN decode can fill. Typing over one records a manual override, which later
/// lookups never replace.
pub const DECODABLE: &[&str] =
    &["year", "make", "model", "trim", "vehicle_type", "body_style", "transmission", "drivetrain", "engine", "fuel_type", "doors"];

/// Private: never sent to people without `vehicles.costs`, never published.
pub const PRIVATE_FIELDS: &[&str] =
    &["purchase_price", "recon_cost", "other_expenses", "notes", "sold_price", "total_investment", "estimated_gross"];

#[derive(Serialize, Clone, Debug, Default)]
pub struct Vehicle {
    pub id: String,
    pub stock_number: String,
    pub vin: String,
    pub year: Option<i64>,
    pub make: String,
    pub model: String,
    pub trim: String,
    pub vehicle_type: String,
    pub body_style: String,
    pub mileage: Option<i64>,
    pub exterior_color: String,
    pub interior_color: String,
    pub transmission: String,
    pub drivetrain: String,
    pub engine: String,
    pub fuel_type: String,
    pub doors: Option<i64>,
    pub condition: String,
    pub asking_price: Option<String>,
    pub purchase_price: Option<String>,
    pub recon_cost: Option<String>,
    pub other_expenses: Option<String>,
    pub notes: String,
    pub sold_price: Option<String>,
    pub total_investment: Option<String>,
    pub estimated_gross: Option<String>,
    pub listing_title: String,
    pub short_description: String,
    pub description: String,
    pub promo_text: String,
    pub status: String,
    pub published: bool,
    pub web_state: String,
    pub web_error: Option<String>,
    pub page_slug: Option<String>,
    pub synced_at: Option<String>,
    pub verified_live_at: Option<String>,
    pub drive_folder_id: Option<String>,
    pub archived_at: Option<String>,
    pub deleted_at: Option<String>,
    pub sold_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub in_stock_since: String,
    pub revision: i64,
    // Derived
    pub title: String,
    pub days_in_inventory: i64,
    pub photo_count: i64,
    pub online_photo_count: i64,
    pub main_photo_id: Option<String>,
    pub buyers_guide: String,
}

const COLS: &str = "v.id, v.stock_number, v.vin, v.year, v.make, v.model, v.trim, v.vehicle_type, v.body_style, v.mileage,
    v.exterior_color, v.interior_color, v.transmission, v.drivetrain, v.engine, v.fuel_type, v.doors, v.condition,
    v.asking_price, v.purchase_price, v.recon_cost, v.other_expenses, v.notes, v.sold_price, v.listing_title,
    v.short_description, v.description, v.promo_text, v.status, v.published, v.web_state, v.web_error, v.page_slug,
    v.synced_at, v.verified_live_at, v.drive_folder_id, v.archived_at, v.deleted_at, v.sold_at, v.created_at,
    v.updated_at, v.in_stock_since, v.revision,
    (SELECT COUNT(*) FROM vehicle_photos p WHERE p.vehicle_id = v.id) AS photo_count,
    (SELECT COUNT(*) FROM vehicle_photos p WHERE p.vehicle_id = v.id AND p.url_verified_at IS NOT NULL) AS online_photo_count,
    (SELECT p.id FROM vehicle_photos p WHERE p.vehicle_id = v.id ORDER BY p.position, p.created_at LIMIT 1) AS main_photo_id,
    CASE WHEN EXISTS (SELECT 1 FROM vehicle_documents d WHERE d.vehicle_id = v.id AND d.kind = 'buyers_guide_signed') THEN 'signed'
         WHEN EXISTS (SELECT 1 FROM vehicle_documents d WHERE d.vehicle_id = v.id AND d.kind = 'buyers_guide') THEN 'generated'
         ELSE 'missing' END AS buyers_guide";

fn money_sum(parts: &[&Option<String>]) -> Option<Decimal> {
    let vals: Vec<Decimal> = parts.iter().filter_map(|p| db::parse_money(p.as_deref())).collect();
    if vals.is_empty() { None } else { Some(vals.iter().sum()) }
}

pub fn title_of(year: Option<i64>, make: &str, model: &str, trim: &str) -> String {
    let y = year.map(|y| y.to_string()).unwrap_or_default();
    db::clean(&format!("{y} {make} {model} {trim}"))
}

fn days_between(from: &str, to: Option<&str>) -> i64 {
    let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&chrono::Utc));
    let start = parse(from).unwrap_or_else(chrono::Utc::now);
    let end = to.and_then(parse).unwrap_or_else(chrono::Utc::now);
    (end - start).num_days().max(0)
}

fn row(r: &Row) -> rusqlite::Result<Vehicle> {
    let mut v = Vehicle {
        id: r.get("id")?,
        stock_number: r.get("stock_number")?,
        vin: r.get("vin")?,
        year: r.get("year")?,
        make: r.get("make")?,
        model: r.get("model")?,
        trim: r.get("trim")?,
        vehicle_type: r.get("vehicle_type")?,
        body_style: r.get("body_style")?,
        mileage: r.get("mileage")?,
        exterior_color: r.get("exterior_color")?,
        interior_color: r.get("interior_color")?,
        transmission: r.get("transmission")?,
        drivetrain: r.get("drivetrain")?,
        engine: r.get("engine")?,
        fuel_type: r.get("fuel_type")?,
        doors: r.get("doors")?,
        condition: r.get("condition")?,
        asking_price: r.get("asking_price")?,
        purchase_price: r.get("purchase_price")?,
        recon_cost: r.get("recon_cost")?,
        other_expenses: r.get("other_expenses")?,
        notes: r.get("notes")?,
        sold_price: r.get("sold_price")?,
        listing_title: r.get("listing_title")?,
        short_description: r.get("short_description")?,
        description: r.get("description")?,
        promo_text: r.get("promo_text")?,
        status: r.get("status")?,
        published: r.get("published")?,
        web_state: r.get("web_state")?,
        web_error: r.get("web_error")?,
        page_slug: r.get("page_slug")?,
        synced_at: r.get("synced_at")?,
        verified_live_at: r.get("verified_live_at")?,
        drive_folder_id: r.get("drive_folder_id")?,
        archived_at: r.get("archived_at")?,
        deleted_at: r.get("deleted_at")?,
        sold_at: r.get("sold_at")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        in_stock_since: r.get("in_stock_since")?,
        revision: r.get("revision")?,
        photo_count: r.get("photo_count")?,
        online_photo_count: r.get("online_photo_count")?,
        main_photo_id: r.get("main_photo_id")?,
        buyers_guide: r.get("buyers_guide")?,
        ..Default::default()
    };
    v.title = if v.listing_title.is_empty() { title_of(v.year, &v.make, &v.model, &v.trim) } else { v.listing_title.clone() };
    v.days_in_inventory = days_between(&v.in_stock_since, v.sold_at.as_deref());
    let inv = money_sum(&[&v.purchase_price, &v.recon_cost, &v.other_expenses]);
    v.total_investment = inv.map(|d| d.round_dp(2).to_string());
    let price = db::parse_money(v.sold_price.as_deref().or(v.asking_price.as_deref()));
    v.estimated_gross = match (price, inv) {
        (Some(p), Some(i)) => Some((p - i).round_dp(2).to_string()),
        _ => None,
    };
    Ok(v)
}

impl Vehicle {
    /// Remove private cost fields (for people without `vehicles.costs`).
    pub fn without_costs(mut self) -> Self {
        self.purchase_price = None;
        self.recon_cost = None;
        self.other_expenses = None;
        self.sold_price = None;
        self.total_investment = None;
        self.estimated_gross = None;
        self.notes = String::new();
        self
    }
    pub fn on_lot(&self) -> bool {
        self.archived_at.is_none() && self.deleted_at.is_none()
    }
    /// Should a row for this vehicle be on the public spreadsheet right now?
    pub fn wants_listing(&self) -> bool {
        self.on_lot() && self.published && self.status == "available"
    }
}

/// Every vehicle that isn't deleted, by stock number (the NHTSA sheet).
pub fn all(conn: &Connection) -> AppResult<Vec<Vehicle>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM vehicles v WHERE v.deleted_at IS NULL ORDER BY v.stock_number"))?;
    Ok(st.query_map([], row)?.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> AppResult<Vehicle> {
    conn.query_row(&format!("SELECT {COLS} FROM vehicles v WHERE v.id = ?1"), [id], row)
        .optional()?
        .ok_or_else(|| AppError::not_found("That vehicle"))
}

// ---------------------------------------------------------------- listing

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Filter {
    pub q: Option<String>,
    /// active (default), sold, archived, deleted, all
    pub view: Option<String>,
    pub status: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub body_style: Option<String>,
    pub year_min: Option<i64>,
    pub year_max: Option<i64>,
    pub price_min: Option<f64>,
    pub price_max: Option<f64>,
    pub mileage_min: Option<i64>,
    pub mileage_max: Option<i64>,
    pub web_state: Option<String>,
    pub missing_photos: Option<bool>,
    pub missing_documents: Option<bool>,
    pub sort: Option<String>,
    pub dir: Option<String>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Serialize, Debug)]
pub struct Page {
    pub items: Vec<Vehicle>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
}

pub fn list(conn: &Connection, f: &Filter) -> AppResult<Page> {
    let mut wh: Vec<String> = vec![];
    let mut ps: Vec<Box<dyn ToSql>> = vec![];
    fn add(wh: &mut Vec<String>, ps: &mut Vec<Box<dyn ToSql>>, clause: &str, v: Box<dyn ToSql>) {
        ps.push(v);
        wh.push(clause.replace('?', &format!("?{}", ps.len())));
    }
    match f.view.as_deref().unwrap_or("active") {
        "sold" => wh.push("v.status = 'sold' AND v.deleted_at IS NULL AND v.archived_at IS NULL".into()),
        "archived" => wh.push("v.archived_at IS NOT NULL AND v.deleted_at IS NULL".into()),
        "deleted" => wh.push("v.deleted_at IS NOT NULL".into()),
        "all" => {}
        _ => wh.push("v.status <> 'sold' AND v.archived_at IS NULL AND v.deleted_at IS NULL".into()),
    }
    if let Some(q) = f.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        let like = format!("%{q}%");
        ps.push(Box::new(like));
        let n = ps.len();
        wh.push(format!(
            "(v.stock_number LIKE ?{n} OR v.vin LIKE ?{n} OR v.make LIKE ?{n} OR v.model LIKE ?{n} OR v.trim LIKE ?{n} OR v.exterior_color LIKE ?{n} OR CAST(v.year AS TEXT) LIKE ?{n})"
        ));
    }
    if let Some(s) = f.status.as_deref().filter(|s| !s.is_empty()) {
        let list: Vec<&str> = s.split(',').filter(|x| STATUSES.contains(x)).collect();
        if !list.is_empty() {
            wh.push(format!("v.status IN ({})", list.iter().map(|x| format!("'{x}'")).collect::<Vec<_>>().join(",")));
        }
    }
    if let Some(m) = f.make.clone().filter(|s| !s.is_empty()) {
        add(&mut wh, &mut ps, "v.make = ? COLLATE NOCASE", Box::new(m));
    }
    if let Some(m) = f.model.clone().filter(|s| !s.is_empty()) {
        add(&mut wh, &mut ps, "v.model = ? COLLATE NOCASE", Box::new(m));
    }
    if let Some(m) = f.body_style.clone().filter(|s| !s.is_empty()) {
        add(&mut wh, &mut ps, "v.body_style = ? COLLATE NOCASE", Box::new(m));
    }
    if let Some(x) = f.year_min {
        add(&mut wh, &mut ps, "v.year >= ?", Box::new(x));
    }
    if let Some(x) = f.year_max {
        add(&mut wh, &mut ps, "v.year <= ?", Box::new(x));
    }
    if let Some(x) = f.price_min {
        add(&mut wh, &mut ps, "CAST(v.asking_price AS REAL) >= ?", Box::new(x));
    }
    if let Some(x) = f.price_max {
        add(&mut wh, &mut ps, "CAST(v.asking_price AS REAL) <= ?", Box::new(x));
    }
    if let Some(x) = f.mileage_min {
        add(&mut wh, &mut ps, "v.mileage >= ?", Box::new(x));
    }
    if let Some(x) = f.mileage_max {
        add(&mut wh, &mut ps, "v.mileage <= ?", Box::new(x));
    }
    if let Some(s) = f.web_state.clone().filter(|s| !s.is_empty()) {
        add(&mut wh, &mut ps, "v.web_state = ?", Box::new(s));
    }
    if f.missing_photos == Some(true) {
        wh.push("NOT EXISTS (SELECT 1 FROM vehicle_photos p WHERE p.vehicle_id = v.id)".into());
    }
    if f.missing_documents == Some(true) {
        wh.push("NOT EXISTS (SELECT 1 FROM vehicle_documents d WHERE d.vehicle_id = v.id AND d.kind IN ('buyers_guide', 'buyers_guide_signed'))".into());
    }
    let where_sql = if wh.is_empty() { String::new() } else { format!("WHERE {}", wh.join(" AND ")) };
    let order = match f.sort.as_deref().unwrap_or("updated") {
        "stock" => "v.stock_number COLLATE NOCASE",
        "year" => "v.year",
        "make" => "v.make COLLATE NOCASE, v.model COLLATE NOCASE",
        "price" => "CAST(v.asking_price AS REAL)",
        "mileage" => "v.mileage",
        "days" => "v.in_stock_since",
        "status" => "v.status",
        "created" => "v.created_at",
        "sold" => "v.sold_at",
        _ => "v.updated_at",
    };
    // "days" sorts by the stock date, which runs the other way.
    let mut desc = f.dir.as_deref() != Some("asc");
    if f.sort.as_deref() == Some("days") {
        desc = !desc;
    }
    let per_page = f.per_page.unwrap_or(25).clamp(1, 500);
    let page = f.page.unwrap_or(1).max(1);
    let params_ref: Vec<&dyn ToSql> = ps.iter().map(|b| b.as_ref()).collect();
    let total: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM vehicles v {where_sql}"), params_ref.as_slice(), |r| r.get(0))?;
    let sql = format!(
        "SELECT {COLS} FROM vehicles v {where_sql} ORDER BY {order} {}, v.id LIMIT {per_page} OFFSET {}",
        if desc { "DESC" } else { "ASC" },
        (page - 1) * per_page
    );
    let mut st = conn.prepare(&sql)?;
    let items = st.query_map(params_ref.as_slice(), row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(Page { items, total, page, per_page })
}

/// Distinct values for filter drop-downs.
pub fn facets(conn: &Connection) -> AppResult<Value> {
    let col = |c: &str| -> AppResult<Vec<String>> {
        let mut st =
            conn.prepare(&format!("SELECT DISTINCT {c} FROM vehicles WHERE {c} <> '' AND deleted_at IS NULL ORDER BY {c} COLLATE NOCASE"))?;
        let r = st.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(r)
    };
    Ok(json!({ "makes": col("make")?, "models": col("model")?, "body_styles": col("body_style")? }))
}

// ---------------------------------------------------------------- create / update

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Input {
    pub stock_number: Option<String>,
    pub vin: Option<String>,
    pub year: Option<Option<i64>>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub trim: Option<String>,
    pub vehicle_type: Option<String>,
    pub body_style: Option<String>,
    pub mileage: Option<Option<i64>>,
    pub exterior_color: Option<String>,
    pub interior_color: Option<String>,
    pub transmission: Option<String>,
    pub drivetrain: Option<String>,
    pub engine: Option<String>,
    pub fuel_type: Option<String>,
    pub doors: Option<Option<i64>>,
    pub condition: Option<String>,
    pub asking_price: Option<Option<String>>,
    pub purchase_price: Option<Option<String>>,
    pub recon_cost: Option<Option<String>>,
    pub other_expenses: Option<Option<String>>,
    pub notes: Option<String>,
    pub listing_title: Option<String>,
    pub short_description: Option<String>,
    pub description: Option<String>,
    pub promo_text: Option<String>,
    pub features: Option<Vec<String>>,
    /// A VIN lookup made before the vehicle existed (Add Vehicle): its decoded values are
    /// attached first, so only fields the employee changed count as manual overrides.
    pub lookup_id: Option<String>,
    /// The revision the editor started from; a newer one on disk is a conflict.
    pub revision: Option<i64>,
}

impl Input {
    pub fn touches_costs(&self) -> bool {
        self.purchase_price.is_some() || self.recon_cost.is_some() || self.other_expenses.is_some() || self.notes.is_some()
    }
}

fn money(field: &str, v: &Option<String>) -> AppResult<Option<String>> {
    match v.as_deref().map(|s| s.trim().replace(['$', ','], "")) {
        None => Ok(None),
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => {
            let d: Decimal = s.parse().map_err(|_| AppError::invalid(field, "Enter an amount like 12995 or 12995.50."))?;
            if d.is_sign_negative() || d > Decimal::from(10_000_000) {
                return Err(AppError::invalid(field, "Enter an amount between 0 and 10,000,000."));
            }
            Ok(Some(d.round_dp(2).normalize().to_string()))
        }
    }
}

fn text(field: &str, s: &str, max: usize) -> AppResult<String> {
    let t = if matches!(field, "description" | "short_description" | "promo_text" | "notes") { s.trim().to_string() } else { db::clean(s) };
    if t.chars().count() > max {
        return Err(AppError::invalid(field, format!("Keep this under {max} characters.")));
    }
    Ok(t)
}

fn check_year(y: Option<i64>) -> AppResult<Option<i64>> {
    let max = chrono::Datelike::year(&chrono::Utc::now()) as i64 + 2;
    match y {
        Some(y) if !(1900..=max).contains(&y) => Err(AppError::invalid("year", format!("Enter a model year between 1900 and {max}."))),
        _ => Ok(y),
    }
}

/// The next free stock number: the configured prefix and a running number.
pub fn next_stock_number(conn: &Connection) -> AppResult<String> {
    let prefix = crate::settings::dealership(conn)?.stock_prefix;
    let prefix = if prefix.trim().is_empty() { "SA".to_string() } else { prefix.trim().to_uppercase() };
    let mut st = conn.prepare("SELECT stock_number FROM vehicles WHERE stock_number LIKE ?1 || '%'")?;
    let max = st
        .query_map([&prefix], |r| r.get::<_, String>(0))?
        .filter_map(Result::ok)
        .filter_map(|s| s.get(prefix.len()..)?.parse::<u64>().ok())
        .max()
        .unwrap_or(1000);
    Ok(format!("{prefix}{}", max + 1))
}

fn snapshot(v: &Vehicle) -> Value {
    let mut j = serde_json::to_value(v).unwrap_or(Value::Null);
    if let Some(o) = j.as_object_mut() {
        for k in [
            "photo_count",
            "online_photo_count",
            "main_photo_id",
            "buyers_guide",
            "days_in_inventory",
            "title",
            "updated_at",
            "revision",
            "total_investment",
            "estimated_gross",
        ] {
            o.remove(k);
        }
    }
    j
}

/// Apply editable fields to a row. Shared by create and update.
fn apply(conn: &Connection, id: &str, i: &Input, who: &Actor, record_overrides: bool) -> AppResult<()> {
    let mut sets: Vec<(&str, Box<dyn ToSql>)> = vec![];
    macro_rules! s {
        ($f:ident, $max:expr) => {
            if let Some(v) = &i.$f {
                sets.push((stringify!($f), Box::new(text(stringify!($f), v, $max)?)));
            }
        };
    }
    if let Some(sn) = &i.stock_number {
        let sn = db::clean(sn).to_uppercase();
        if sn.is_empty() || sn.len() > 30 {
            return Err(AppError::invalid("stock_number", "Enter a stock number (up to 30 characters)."));
        }
        sets.push(("stock_number", Box::new(sn)));
    }
    if let Some(vin) = &i.vin {
        let n = crate::vin::normalize(vin);
        if !n.is_empty()
            && let crate::vin::VinCheck::Invalid { reason } = crate::vin::check(&n)
        {
            return Err(AppError::invalid("vin", reason));
        }
        sets.push(("vin", Box::new(n)));
    }
    if let Some(y) = i.year {
        sets.push(("year", Box::new(check_year(y)?)));
    }
    s!(make, 60);
    s!(model, 80);
    s!(trim, 80);
    s!(vehicle_type, 80);
    s!(body_style, 80);
    if let Some(m) = i.mileage {
        if m.is_some_and(|m| !(0..=2_000_000).contains(&m)) {
            return Err(AppError::invalid("mileage", "Enter the odometer reading in miles."));
        }
        sets.push(("mileage", Box::new(m)));
    }
    s!(exterior_color, 60);
    s!(interior_color, 60);
    s!(transmission, 80);
    s!(drivetrain, 60);
    s!(engine, 120);
    s!(fuel_type, 60);
    if let Some(d) = i.doors {
        if d.is_some_and(|d| !(0..=8).contains(&d)) {
            return Err(AppError::invalid("doors", "Enter the number of doors."));
        }
        sets.push(("doors", Box::new(d)));
    }
    s!(condition, 60);
    if let Some(p) = &i.asking_price {
        sets.push(("asking_price", Box::new(money("asking_price", p)?)));
    }
    if let Some(p) = &i.purchase_price {
        sets.push(("purchase_price", Box::new(money("purchase_price", p)?)));
    }
    if let Some(p) = &i.recon_cost {
        sets.push(("recon_cost", Box::new(money("recon_cost", p)?)));
    }
    if let Some(p) = &i.other_expenses {
        sets.push(("other_expenses", Box::new(money("other_expenses", p)?)));
    }
    s!(notes, 5000);
    s!(listing_title, 120);
    s!(short_description, 300);
    s!(description, 8000);
    s!(promo_text, 300);
    if !sets.is_empty() {
        let sql = format!(
            "UPDATE vehicles SET {} WHERE id = ?{}",
            sets.iter().enumerate().map(|(n, (c, _))| format!("{c} = ?{}", n + 1)).collect::<Vec<_>>().join(", "),
            sets.len() + 1
        );
        let mut ps: Vec<&dyn ToSql> = sets.iter().map(|(_, v)| v.as_ref()).collect();
        ps.push(&id);
        conn.execute(&sql, ps.as_slice()).map_err(AppError::from_vehicle)?;
    }
    if record_overrides {
        let v = get(conn, id)?;
        let j = serde_json::to_value(&v)?;
        for f in DECODABLE {
            let touched = sets.iter().any(|(c, _)| c == f);
            let decoded: Option<String> = conn
                .query_row(
                    "SELECT value FROM vehicle_specifications WHERE vehicle_id = ?1 AND key = ?2 AND source = 'nhtsa'",
                    params![id, format!("field.{f}")],
                    |r| r.get(0),
                )
                .optional()?;
            if touched {
                let now = match &j[*f] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                };
                // Only a value that differs from what the decoder said is an override.
                if decoded.as_deref() != Some(now.as_str()) {
                    conn.execute(
                        "INSERT INTO manual_overrides (vehicle_id, field, value, user_id, at) VALUES (?1, ?2, ?3, ?4, ?5)
                         ON CONFLICT(vehicle_id, field) DO UPDATE SET value = excluded.value, user_id = excluded.user_id, at = excluded.at",
                        params![id, f, now, who.user_id, db::now()],
                    )?;
                } else {
                    conn.execute("DELETE FROM manual_overrides WHERE vehicle_id = ?1 AND field = ?2", params![id, f])?;
                }
            }
        }
    }
    if let Some(features) = &i.features {
        conn.execute("DELETE FROM vehicle_features WHERE vehicle_id = ?1", [id])?;
        for (n, f) in features.iter().map(|f| db::clean(f)).filter(|f| !f.is_empty()).take(100).enumerate() {
            if f.chars().count() > 120 {
                return Err(AppError::invalid("features", "Keep each feature under 120 characters."));
            }
            conn.execute(
                "INSERT INTO vehicle_features (id, vehicle_id, feature, position) VALUES (?1, ?2, ?3, ?4)",
                params![db::new_id(), id, f, n as i64],
            )?;
        }
    }
    Ok(())
}

pub fn create(conn: &Connection, who: &Actor, i: &Input) -> AppResult<Vehicle> {
    let id = db::new_id();
    let now = db::now();
    let stock = match i.stock_number.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.to_uppercase(),
        None => next_stock_number(conn)?,
    };
    conn.execute(
        "INSERT INTO vehicles (id, stock_number, created_by, created_at, updated_at, in_stock_since) VALUES (?1, ?2, ?3, ?4, ?4, ?4)",
        params![id, stock, who.user_id, now],
    )
    .map_err(AppError::from_vehicle)?;
    if let Some(l) = &i.lookup_id {
        crate::vinlog::attach(conn, &id, l)?;
    }
    apply(conn, &id, &Input { stock_number: None, ..i.clone() }, who, true)?;
    conn.execute(
        "INSERT INTO vehicle_status_history (id, vehicle_id, old_status, new_status, changed_by, changed_at) VALUES (?1, ?2, NULL, 'draft', ?3, ?4)",
        params![db::new_id(), id, who.user_id, now],
    )?;
    let v = get(conn, &id)?;
    if v.asking_price.is_some() {
        conn.execute(
            "INSERT INTO vehicle_price_history (id, vehicle_id, old_price, new_price, changed_by, changed_at) VALUES (?1, ?2, NULL, ?3, ?4, ?5)",
            params![db::new_id(), id, v.asking_price, who.user_id, now],
        )?;
    }
    audit::record(conn, who, "vehicle.create", Some(&id), &format!("Added {} {}", v.stock_number, v.title), None, Some(snapshot(&v)))?;
    sync::enqueue(conn, sync::DRIVE_FOLDER, &id)?;
    sync::enqueue(conn, sync::NHTSA_SHEET, "all")?;
    if v.year.is_some() && !v.make.is_empty() && !v.model.is_empty() {
        sync::enqueue(conn, sync::NHTSA, &id)?;
    }
    Ok(v)
}

pub fn update(conn: &Connection, who: &Actor, id: &str, i: &Input) -> AppResult<Vehicle> {
    let before = get(conn, id)?;
    if before.deleted_at.is_some() {
        return Err(AppError::Conflict("This vehicle was deleted. Restore it before editing.".into()));
    }
    if let Some(r) = i.revision
        && r != before.revision
    {
        return Err(AppError::Conflict(
            "Someone else saved changes to this vehicle while you were editing. Reload it to see their changes, then make yours again."
                .into(),
        ));
    }
    apply(conn, id, i, who, true)?;
    conn.execute("UPDATE vehicles SET updated_at = ?1, revision = revision + 1 WHERE id = ?2", params![db::now(), id])?;
    let after = get(conn, id)?;
    if before.asking_price != after.asking_price {
        conn.execute(
            "INSERT INTO vehicle_price_history (id, vehicle_id, old_price, new_price, changed_by, changed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![db::new_id(), id, before.asking_price, after.asking_price, who.user_id, db::now()],
        )?;
        audit::record(
            conn,
            who,
            "vehicle.price",
            Some(id),
            &format!(
                "Price of {} changed from {} to {}",
                after.stock_number,
                before.asking_price.as_deref().unwrap_or("none"),
                after.asking_price.as_deref().unwrap_or("none")
            ),
            Some(json!({"asking_price": before.asking_price})),
            Some(json!({"asking_price": after.asking_price})),
        )?;
    }
    let (b, a) = audit::diff(&snapshot(&before), &snapshot(&after));
    if a.as_object().is_some_and(|o| !o.is_empty()) {
        audit::record(conn, who, "vehicle.update", Some(id), &format!("Edited {} {}", after.stock_number, after.title), Some(b), Some(a))?;
    }
    if before.stock_number != after.stock_number || before.title != after.title {
        sync::enqueue(conn, sync::DRIVE_FOLDER, id)?;
    }
    if (before.year, &before.make, &before.model) != (after.year, &after.make, &after.model) {
        sync::enqueue(conn, sync::NHTSA, id)?;
    }
    sync::vehicle_changed(conn, id)?;
    get(conn, id)
}

pub fn set_status(conn: &Connection, who: &Actor, id: &str, status: &str, note: &str, sold_price: Option<String>) -> AppResult<Vehicle> {
    if !STATUSES.contains(&status) {
        return Err(AppError::invalid("status", "Unknown status."));
    }
    let before = get(conn, id)?;
    if !before.on_lot() {
        return Err(AppError::Conflict("Restore this vehicle before changing its status.".into()));
    }
    if before.status == status && sold_price.is_none() {
        return Ok(before);
    }
    let now = db::now();
    let sold_price = money("sold_price", &sold_price)?;
    match status {
        "sold" => conn.execute(
            "UPDATE vehicles SET status = 'sold', sold_at = ?1, sold_price = COALESCE(?2, sold_price), updated_at = ?1, revision = revision + 1 WHERE id = ?3",
            params![now, sold_price, id],
        ),
        // Relisting: a sold car back on the lot starts a new stretch in inventory.
        _ if before.status == "sold" => conn.execute(
            "UPDATE vehicles SET status = ?1, sold_at = NULL, sold_price = NULL, in_stock_since = ?2, updated_at = ?2, revision = revision + 1 WHERE id = ?3",
            params![status, now, id],
        ),
        _ => conn.execute("UPDATE vehicles SET status = ?1, updated_at = ?2, revision = revision + 1 WHERE id = ?3", params![status, now, id]),
    }
    .map_err(AppError::from_vehicle)?;
    conn.execute(
        "INSERT INTO vehicle_status_history (id, vehicle_id, old_status, new_status, note, changed_by, changed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![db::new_id(), id, before.status, status, db::clean(note), who.user_id, now],
    )?;
    let action = match (before.status.as_str(), status) {
        (_, "sold") => "vehicle.sold",
        ("sold", _) => "vehicle.relist",
        _ => "vehicle.status",
    };
    audit::record(
        conn,
        who,
        action,
        Some(id),
        &format!("{} status {} → {}", before.stock_number, before.status, status),
        Some(json!({"status": before.status})),
        Some(json!({"status": status, "note": note})),
    )?;
    sync::vehicle_changed(conn, id)?;
    get(conn, id)
}

/// What's still needed before a vehicle can go on the website.
pub fn publish_problems(conn: &Connection, v: &Vehicle) -> AppResult<Vec<String>> {
    let w = crate::settings::website(conn)?;
    let mut out = vec![];
    if !v.on_lot() {
        out.push("Restore the vehicle first.".into());
    }
    match crate::vin::check(&v.vin) {
        crate::vin::VinCheck::Valid { .. } | crate::vin::VinCheck::CheckDigitMismatch { .. } => {}
        _ if v.year.is_some_and(|y| y < 1981) && v.vin.len() >= 5 => {}
        _ => out.push("Enter the full 17-character VIN (the website hides vehicles without one).".into()),
    }
    if v.year.is_none() {
        out.push("Enter the model year.".into());
    }
    if v.make.is_empty() || v.model.is_empty() {
        out.push("Enter the make and model.".into());
    }
    if w.require_price && v.asking_price.is_none() {
        out.push("Enter the asking price.".into());
    }
    if v.mileage.is_none() {
        out.push("Enter the mileage.".into());
    }
    if v.photo_count < w.min_photos as i64 {
        out.push(format!("Add at least {} photo{}.", w.min_photos, if w.min_photos == 1 { "" } else { "s" }));
    }
    if v.status == "sold" {
        out.push("Sold vehicles can't be published. Relist it first.".into());
    }
    Ok(out)
}

pub fn publish(conn: &Connection, who: &Actor, id: &str, on: bool) -> AppResult<Vehicle> {
    let v = get(conn, id)?;
    if on {
        let problems = publish_problems(conn, &v)?;
        if !problems.is_empty() {
            return Err(AppError::Validation { message: format!("Before publishing: {}", problems.join(" ")), field: None });
        }
        if v.status == "draft" {
            set_status(conn, who, id, "available", "Published", None)?;
        }
    }
    conn.execute("UPDATE vehicles SET published = ?1, updated_at = ?2, revision = revision + 1 WHERE id = ?3", params![on, db::now(), id])?;
    audit::record(
        conn,
        who,
        if on { "vehicle.publish" } else { "vehicle.unpublish" },
        Some(id),
        &format!("{} {}", if on { "Published" } else { "Unpublished" }, v.stock_number),
        None,
        None,
    )?;
    sync::vehicle_changed(conn, id)?;
    get(conn, id)
}

/// Copy a vehicle as a new draft with a new id and stock number (VIN left blank, no photos).
pub fn duplicate(conn: &Connection, who: &Actor, id: &str) -> AppResult<Vehicle> {
    let v = get(conn, id)?;
    let features: Vec<String> = {
        let mut st = conn.prepare("SELECT feature FROM vehicle_features WHERE vehicle_id = ?1 ORDER BY position")?;
        st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    create(
        conn,
        who,
        &Input {
            year: Some(v.year),
            make: Some(v.make),
            model: Some(v.model),
            trim: Some(v.trim),
            vehicle_type: Some(v.vehicle_type),
            body_style: Some(v.body_style),
            exterior_color: Some(v.exterior_color),
            interior_color: Some(v.interior_color),
            transmission: Some(v.transmission),
            drivetrain: Some(v.drivetrain),
            engine: Some(v.engine),
            fuel_type: Some(v.fuel_type),
            doors: Some(v.doors),
            condition: Some(v.condition),
            asking_price: Some(v.asking_price),
            short_description: Some(v.short_description),
            description: Some(v.description),
            features: Some(features),
            ..Default::default()
        },
    )
}

/// Archive (off the lot, kept) or delete (off the lot, in "Recently deleted"). Both take the
/// listing off the website and move the Drive folder to "Archived Vehicles"; records are kept.
pub fn remove(conn: &Connection, who: &Actor, id: &str, delete: bool) -> AppResult<Vehicle> {
    let v = get(conn, id)?;
    let now = db::now();
    if delete {
        conn.execute(
            "UPDATE vehicles SET deleted_at = ?1, published = 0, updated_at = ?1, revision = revision + 1 WHERE id = ?2",
            params![now, id],
        )?;
    } else {
        conn.execute(
            "UPDATE vehicles SET archived_at = ?1, published = 0, updated_at = ?1, revision = revision + 1 WHERE id = ?2",
            params![now, id],
        )?;
    }
    audit::record(
        conn,
        who,
        if delete { "vehicle.delete" } else { "vehicle.archive" },
        Some(id),
        &format!("{} {} {}", if delete { "Deleted" } else { "Archived" }, v.stock_number, v.title),
        Some(snapshot(&v)),
        None,
    )?;
    sync::vehicle_changed(conn, id)?;
    sync::enqueue(conn, sync::DRIVE_FOLDER, id)?;
    get(conn, id)
}

pub fn restore(conn: &Connection, who: &Actor, id: &str) -> AppResult<Vehicle> {
    let v = get(conn, id)?;
    conn.execute(
        "UPDATE vehicles SET archived_at = NULL, deleted_at = NULL, updated_at = ?1, revision = revision + 1 WHERE id = ?2",
        params![db::now(), id],
    )
    .map_err(|e| match AppError::from_vehicle(e) {
        AppError::Conflict(m) => AppError::Conflict(format!("Can't restore: {m}")),
        other => other,
    })?;
    audit::record(conn, who, "vehicle.restore", Some(id), &format!("Restored {} {}", v.stock_number, v.title), None, None)?;
    sync::vehicle_changed(conn, id)?;
    sync::enqueue(conn, sync::DRIVE_FOLDER, id)?;
    get(conn, id)
}

/// Days a deleted or archived sold vehicle's records are kept before permanent deletion is
/// allowed. Dealer records (Buyer's Guides, sales) are generally kept for years; the admin
/// confirms the retention period is satisfied.
pub const RETENTION_DAYS: i64 = 30;

/// Permanently remove a deleted vehicle and its local files. Only for vehicles in "Recently
/// deleted" for at least [`RETENTION_DAYS`] and never one with signed documents.
pub fn purge(conn: &Connection, paths: &crate::state::Paths, who: &Actor, id: &str, confirm_stock: &str) -> AppResult<()> {
    let v = get(conn, id)?;
    let Some(deleted) = &v.deleted_at else {
        return Err(AppError::Conflict("Delete the vehicle first; permanent deletion only applies to Recently deleted.".into()));
    };
    if !confirm_stock.trim().eq_ignore_ascii_case(&v.stock_number) {
        return Err(AppError::invalid("confirm", "Type the stock number to confirm."));
    }
    if days_between(deleted, None) < RETENTION_DAYS {
        return Err(AppError::Conflict(format!(
            "Vehicles stay in Recently deleted for {RETENTION_DAYS} days before they can be removed for good."
        )));
    }
    if db::exists(conn, "SELECT 1 FROM vehicle_documents WHERE vehicle_id = ?1 AND kind = 'buyers_guide_signed'", [id])? {
        return Err(AppError::Conflict("This vehicle has signed documents, which must be kept. Leave it archived.".into()));
    }
    if v.synced_at.is_some() && db::exists(conn, "SELECT 1 FROM vehicles WHERE id = ?1 AND synced_vin IS NOT NULL", [id])? {
        return Err(AppError::Conflict("The website listing hasn't been removed yet. Wait for synchronization to finish.".into()));
    }
    audit::record(
        conn,
        who,
        "vehicle.purge",
        Some(id),
        &format!("Permanently deleted {} {}", v.stock_number, v.title),
        Some(snapshot(&v)),
        None,
    )?;
    conn.execute("DELETE FROM sync_jobs WHERE target_id = ?1", [id])?;
    conn.execute("DELETE FROM vehicles WHERE id = ?1", [id])?;
    for dir in [paths.photos().join(id), paths.documents().join(id)] {
        let _ = std::fs::remove_dir_all(dir);
    }
    Ok(())
}

// ---------------------------------------------------------------- detail

#[derive(Serialize, Debug)]
pub struct Detail {
    pub vehicle: Vehicle,
    pub features: Vec<String>,
    pub specifications: Vec<Value>,
    pub overrides: Vec<Value>,
    pub price_history: Vec<Value>,
    pub status_history: Vec<Value>,
    pub publish_problems: Vec<String>,
    pub photos: Vec<crate::photos::Photo>,
    /// NHTSA recalls and safety ratings, once looked up: `{recalls, ratings, fetched_at}`.
    pub nhtsa: Option<Value>,
}

fn rows_json(conn: &Connection, sql: &str, id: &str) -> AppResult<Vec<Value>> {
    let mut st = conn.prepare(sql)?;
    let names: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
    let rows = st.query_map([id], |r| {
        let mut m = serde_json::Map::new();
        for (i, n) in names.iter().enumerate() {
            let v: rusqlite::types::Value = r.get(i)?;
            m.insert(
                n.clone(),
                match v {
                    rusqlite::types::Value::Null => Value::Null,
                    rusqlite::types::Value::Integer(i) => json!(i),
                    rusqlite::types::Value::Real(f) => json!(f),
                    rusqlite::types::Value::Text(t) => json!(t),
                    rusqlite::types::Value::Blob(_) => Value::Null,
                },
            );
        }
        Ok(Value::Object(m))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn detail(conn: &Connection, id: &str) -> AppResult<Detail> {
    let vehicle = get(conn, id)?;
    let features = {
        let mut st = conn.prepare("SELECT feature FROM vehicle_features WHERE vehicle_id = ?1 ORDER BY position")?;
        st.query_map([id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?
    };
    Ok(Detail {
        nhtsa: crate::nhtsa::stored(conn, id)?,
        photos: crate::photos::list(conn, id)?,
        publish_problems: publish_problems(conn, &vehicle)?,
        vehicle,
        features,
        specifications: rows_json(
            conn,
            "SELECT key, value, unit, source, verified FROM vehicle_specifications WHERE vehicle_id = ?1 AND key NOT LIKE 'field.%' ORDER BY key",
            id,
        )?,
        overrides: rows_json(
            conn,
            "SELECT o.field, o.value, o.at, u.display_name AS by FROM manual_overrides o LEFT JOIN users u ON u.id = o.user_id WHERE o.vehicle_id = ?1",
            id,
        )?,
        price_history: rows_json(
            conn,
            "SELECT h.old_price, h.new_price, h.changed_at, u.display_name AS by FROM vehicle_price_history h LEFT JOIN users u ON u.id = h.changed_by WHERE h.vehicle_id = ?1 ORDER BY h.changed_at DESC",
            id,
        )?,
        status_history: rows_json(
            conn,
            "SELECT h.old_status, h.new_status, h.note, h.changed_at, u.display_name AS by FROM vehicle_status_history h LEFT JOIN users u ON u.id = h.changed_by WHERE h.vehicle_id = ?1 ORDER BY h.changed_at DESC",
            id,
        )?,
    })
}

pub fn clear_override(conn: &Connection, who: &Actor, id: &str, field: &str) -> AppResult<()> {
    conn.execute("DELETE FROM manual_overrides WHERE vehicle_id = ?1 AND field = ?2", params![id, field])?;
    audit::record(conn, who, "vehicle.override_cleared", Some(id), &format!("Accepted the decoded value for {field}"), None, None)?;
    Ok(())
}

/// Mark specifications as checked by an employee.
pub fn verify_specs(conn: &Connection, who: &Actor, id: &str) -> AppResult<()> {
    conn.execute("UPDATE vehicle_specifications SET verified = 1 WHERE vehicle_id = ?1", [id])?;
    audit::record(conn, who, "vehicle.specs_verified", Some(id), "Confirmed the decoded specifications", None, None)?;
    Ok(())
}

/// Plain listing text from verified facts only (no invented features, condition or warranty).
pub fn generate_description(conn: &Connection, id: &str) -> AppResult<String> {
    let d = detail(conn, id)?;
    let v = &d.vehicle;
    let mut s = format!("This {}", title_of(v.year, &v.make, &v.model, &v.trim));
    let mut bits = vec![];
    if !v.exterior_color.is_empty() {
        bits.push(format!("{} exterior", v.exterior_color.to_lowercase()));
    }
    if !v.interior_color.is_empty() {
        bits.push(format!("{} interior", v.interior_color.to_lowercase()));
    }
    if !bits.is_empty() {
        s.push_str(&format!(" has a {}", bits.join(" and a ")));
    }
    s.push('.');
    let mut spec = vec![];
    if !v.engine.is_empty() {
        spec.push(format!("a {} engine", v.engine));
    }
    if !v.transmission.is_empty() {
        spec.push(format!("{} transmission", v.transmission.to_lowercase()));
    }
    if !v.drivetrain.is_empty() {
        spec.push(v.drivetrain.clone());
    }
    if !spec.is_empty() {
        s.push_str(&format!(" It comes with {}.", spec.join(", ")));
    }
    if let Some(m) = v.mileage {
        s.push_str(&format!(" The odometer shows {} miles.", group(m)));
    }
    if !d.features.is_empty() {
        s.push_str(&format!(" Features include {}.", d.features.join(", ")));
    }
    s.push_str(&format!(" Stock number {}.", v.stock_number));
    Ok(s)
}

pub fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(vin: &str) -> Input {
        Input {
            vin: Some(vin.into()),
            year: Some(Some(2003)),
            make: Some("Honda".into()),
            model: Some("Accord".into()),
            mileage: Some(Some(182000)),
            asking_price: Some(Some("$4,995".into())),
            purchase_price: Some(Some("3000".into())),
            recon_cost: Some(Some("500.5".into())),
            ..Default::default()
        }
    }

    #[test]
    fn create_update_history_and_costs() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        let v = create(&conn, &who, &input("1HGCM82633A004352")).unwrap();
        assert_eq!(v.stock_number, "SA1001");
        assert_eq!(v.asking_price.as_deref(), Some("4995"));
        assert_eq!(v.total_investment.as_deref(), Some("3500.5"));
        assert_eq!(v.estimated_gross.as_deref(), Some("1494.5"));
        assert_eq!(v.title, "2003 Honda Accord");
        let v2 = update(
            &conn,
            &who,
            &v.id,
            &Input { asking_price: Some(Some("4500".into())), revision: Some(v.revision), ..Default::default() },
        )
        .unwrap();
        assert_eq!(v2.revision, v.revision + 1);
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM vehicle_price_history WHERE vehicle_id = ?1", [&v.id], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // A stale editor is told, not silently overwritten.
        assert!(matches!(
            update(&conn, &who, &v.id, &Input { make: Some("X".into()), revision: Some(v.revision), ..Default::default() }),
            Err(AppError::Conflict(_))
        ));
        let cleaned = v2.without_costs();
        assert!(cleaned.purchase_price.is_none() && cleaned.estimated_gross.is_none());
    }

    #[test]
    fn duplicates_are_refused() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        create(&conn, &who, &input("1HGCM82633A004352")).unwrap();
        let e = create(&conn, &who, &input("1hgcm82633a004352")).unwrap_err();
        assert!(e.to_string().contains("VIN"), "{e}");
        let e = create(&conn, &who, &Input { stock_number: Some("sa1001".into()), ..Default::default() }).unwrap_err();
        assert!(e.to_string().contains("stock number"), "{e}");
        assert!(create(&conn, &who, &Input { vin: Some("1HGCM82633A00435O".into()), ..Default::default() }).is_err());
    }

    #[test]
    fn status_publish_archive_restore() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        let v = create(&conn, &who, &input("1HGCM82633A004352")).unwrap();
        let e = publish(&conn, &who, &v.id, true).unwrap_err();
        assert!(e.to_string().contains("photo"), "needs a photo first: {e}");
        conn.execute("INSERT INTO vehicle_photos (id, vehicle_id, sha256, original_file, web_file, web_sha256, width, height, created_at) VALUES ('p', ?1, 'h', 'o', 'w', 'wh', 1, 1, 't')", [&v.id]).unwrap();
        let p = publish(&conn, &who, &v.id, true).unwrap();
        assert!(p.published && p.status == "available" && p.wants_listing());
        let s = set_status(&conn, &who, &v.id, "sold", "", Some("4800".into())).unwrap();
        assert!(!s.wants_listing() && s.sold_at.is_some());
        assert_eq!(list(&conn, &Filter { view: Some("sold".into()), ..Default::default() }).unwrap().total, 1);
        let r = set_status(&conn, &who, &v.id, "available", "Deal fell through", None).unwrap();
        assert!(r.sold_at.is_none() && r.wants_listing(), "relisted and still published");
        let a = remove(&conn, &who, &v.id, false).unwrap();
        assert!(a.archived_at.is_some() && !a.published);
        assert_eq!(list(&conn, &Filter::default()).unwrap().total, 0);
        let back = restore(&conn, &who, &v.id).unwrap();
        assert!(back.on_lot() && !back.published, "restored vehicles aren't republished automatically");
    }

    #[test]
    fn manual_overrides_are_recorded_only_for_changes() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        let v = create(&conn, &who, &input("1HGCM82633A004352")).unwrap();
        conn.execute(
            "INSERT INTO vehicle_specifications (vehicle_id, key, value, source) VALUES (?1, 'field.make', 'HONDA', 'nhtsa')",
            [&v.id],
        )
        .unwrap();
        update(&conn, &who, &v.id, &Input { make: Some("HONDA".into()), ..Default::default() }).unwrap();
        assert!(!db::exists(&conn, "SELECT 1 FROM manual_overrides WHERE field = 'make'", []).unwrap());
        update(&conn, &who, &v.id, &Input { make: Some("Honda".into()), ..Default::default() }).unwrap();
        assert!(db::exists(&conn, "SELECT 1 FROM manual_overrides WHERE field = 'make' AND value = 'Honda'", []).unwrap());
    }

    #[test]
    fn filters_and_sorting() {
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        create(&conn, &who, &input("1HGCM82633A004352")).unwrap();
        create(
            &conn,
            &who,
            &Input { make: Some("Ford".into()), year: Some(Some(2018)), asking_price: Some(Some("15000".into())), ..Default::default() },
        )
        .unwrap();
        let f = |f: Filter| list(&conn, &f).unwrap();
        assert_eq!(f(Filter { make: Some("ford".into()), ..Default::default() }).total, 1);
        assert_eq!(f(Filter { price_min: Some(10000.0), ..Default::default() }).total, 1);
        assert_eq!(f(Filter { q: Some("accord".into()), ..Default::default() }).total, 1);
        assert_eq!(f(Filter { missing_photos: Some(true), ..Default::default() }).total, 2);
        let s = f(Filter { sort: Some("year".into()), dir: Some("asc".into()), ..Default::default() });
        assert_eq!(s.items[0].year, Some(2003));
    }

    #[test]
    fn description_uses_only_known_facts() {
        let conn = db::open_memory().unwrap();
        let v = create(
            &conn,
            &Actor::system(),
            &Input { exterior_color: Some("Silver".into()), features: Some(vec!["Sunroof".into()]), ..input("1HGCM82633A004352") },
        )
        .unwrap();
        let d = generate_description(&conn, &v.id).unwrap();
        assert!(d.contains("silver exterior") && d.contains("182,000 miles") && d.contains("Sunroof"));
        assert!(!d.to_lowercase().contains("warranty") && !d.to_lowercase().contains("accident"));
    }

    #[test]
    fn next_stock_number_survives_odd_numbers() {
        let conn = db::open_memory().unwrap();
        // "_" matches any letter in the search, including ones longer than a byte.
        let d = crate::settings::Dealership { stock_prefix: "S_".into(), ..Default::default() };
        crate::settings::save_dealership(&conn, &d).unwrap();
        let i = Input { stock_number: Some("Sé5".into()), make: Some("Honda".into()), ..Default::default() };
        create(&conn, &Actor::system(), &i).unwrap();
        assert_eq!(next_stock_number(&conn).unwrap(), "S_1001");
    }
}
