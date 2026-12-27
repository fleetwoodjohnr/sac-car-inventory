//! The public inventory feed: Google Sheets rows for the BOLT ON / PitStop dynamic collection.
//!
//! * A strict allowlist ([`PUBLIC_FIELDS`]) is the only source of cell values; costs, notes,
//!   customer data and private Drive links have no entry, so they can't be mapped or written.
//! * Rows are found by VIN (re-read on every sync), never by row number.
//! * The production widget shows only rows whose Status is "available" and drops rows without
//!   a VIN or title, so listed vehicles get Status = Available and every other vehicle's row is
//!   removed. A sheet update is "awaiting website refresh", never "live" on its own.
//!
//! ponytail: rows are located from a fresh read just before one batchUpdate; a person editing
//! the sheet in that ~second could shift rows. Use Sheets developer metadata as row tags if
//! people edit the sheet by hand while the app syncs.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::google;
use crate::settings;
use crate::state::Core;
use crate::sync::Outcome;
use crate::vehicles::Vehicle;
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// The website sheet the app makes when Google is first connected.
pub const SHEET_NAME: &str = "Surratt Auto Inventory (website)";

pub const TEMPLATE_CSV: &str = include_str!("../../../templates/inventory-template.csv");

/// (field, label). Everything that may ever be published. Nothing private is listed.
pub const PUBLIC_FIELDS: &[(&str, &str)] = &[
    ("vehicle_id", "Vehicle ID (permanent)"),
    ("page_slug", "Page slug"),
    ("vin", "VIN"),
    ("year", "Year"),
    ("make", "Make"),
    ("model", "Model"),
    ("trim", "Trim"),
    ("title", "Title"),
    ("price", "Asking price"),
    ("mileage", "Mileage"),
    ("stock_number", "Stock number"),
    ("body_style", "Body style"),
    ("engine", "Engine"),
    ("transmission", "Transmission"),
    ("drivetrain", "Drivetrain"),
    ("fuel_type", "Fuel type"),
    ("exterior_color", "Exterior color"),
    ("interior_color", "Interior color"),
    ("doors", "Doors"),
    ("condition", "Condition"),
    ("vehicle_type", "Vehicle type"),
    ("description", "Description (with features)"),
    ("short_description", "Short description"),
    ("features", "Features"),
    ("promo_text", "Promotional text"),
    ("main_photo", "Main photo"),
    ("photo_2", "Photo 2"),
    ("photo_3", "Photo 3"),
    ("photo_4", "Photo 4"),
    ("photo_5", "Photo 5"),
    ("photo_6", "Photo 6"),
    ("photo_7", "Photo 7"),
    ("photo_8", "Photo 8"),
    ("photo_9", "Photo 9"),
    ("photo_10", "Photo 10"),
    ("photo_11", "Photo 11"),
    ("photo_12", "Photo 12"),
    ("photo_13", "Photo 13"),
    ("photo_14", "Photo 14"),
    ("photo_15", "Photo 15"),
    ("photo_16", "Photo 16"),
    ("photo_17", "Photo 17"),
    ("photo_18", "Photo 18"),
    ("photo_19", "Photo 19"),
    ("photo_20", "Photo 20"),
    ("photo_count", "Number of photos"),
    ("gallery", "All photos (one per line)"),
    ("image_preview", "Image preview (=IMAGE formula)"),
    ("status", "Status"),
    ("page_url", "Vehicle page address"),
    ("date_added", "Date added"),
    ("last_updated", "Last updated"),
];

/// The default mapping, matching the dealership's sheet headers.
pub const DEFAULT_MAPPING: &[(&str, &str)] = &[
    ("page_slug", "PageSlug"),
    ("vin", "VIN"),
    ("year", "Year"),
    ("make", "Make"),
    ("model", "Model"),
    ("trim", "Trim"),
    ("title", "Title"),
    ("price", "Price"),
    ("mileage", "Mileage"),
    ("stock_number", "StockNumber"),
    ("body_style", "BodyStyle"),
    ("engine", "Engine"),
    ("transmission", "Transmission"),
    ("drivetrain", "Drivetrain"),
    ("fuel_type", "FuelType"),
    ("exterior_color", "ExteriorColor"),
    ("interior_color", "InteriorColor"),
    ("description", "Description"),
    ("main_photo", "MainPhoto"),
    ("photo_2", "Photo2"),
    ("photo_3", "Photo3"),
    ("photo_4", "Photo4"),
    ("photo_5", "Photo5"),
    ("photo_6", "Photo6"),
    ("status", "Status"),
    ("image_preview", "ImagePreview"),
    // Added in 0.3.1 after the original 26 columns, so nothing the website reads moves.
    ("photo_7", "Photo7"),
    ("photo_8", "Photo8"),
    ("photo_9", "Photo9"),
    ("photo_10", "Photo10"),
    ("photo_11", "Photo11"),
    ("photo_12", "Photo12"),
    ("photo_13", "Photo13"),
    ("photo_14", "Photo14"),
    ("photo_15", "Photo15"),
    ("photo_16", "Photo16"),
    ("photo_17", "Photo17"),
    ("photo_18", "Photo18"),
    ("photo_19", "Photo19"),
    ("photo_20", "Photo20"),
    // Added in 0.3.3: the rest of each car's details, so the one Inventory tab has everything.
    ("doors", "Doors"),
    ("condition", "Condition"),
    ("vehicle_type", "VehicleType"),
    ("features", "Features"),
    ("short_description", "ShortDescription"),
    ("promo_text", "PromoText"),
    ("photo_count", "PhotoCount"),
    ("date_added", "DateAdded"),
    ("page_url", "PageLink"),
];

pub fn template_headers() -> Vec<String> {
    TEMPLATE_CSV.lines().next().unwrap_or_default().split(',').map(|s| s.trim().to_string()).collect()
}

pub fn mapping(conn: &Connection) -> AppResult<Vec<(String, String)>> {
    let mut st = conn.prepare("SELECT field, column_name FROM spreadsheet_mappings ORDER BY rowid")?;
    let m: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(if m.is_empty() { DEFAULT_MAPPING.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() } else { m })
}

pub fn save_mapping(conn: &Connection, m: &[(String, String)]) -> AppResult<()> {
    let mut seen_cols = vec![];
    for (field, col) in m {
        if !PUBLIC_FIELDS.iter().any(|(f, _)| f == field) {
            // The allowlist is enforced here too: nothing else can be mapped.
            return Err(AppError::msg(format!("“{field}” can't be published.")));
        }
        let key = norm(col);
        if key.is_empty() {
            return Err(AppError::msg(format!("Choose a column for {field}.")));
        }
        if seen_cols.contains(&key) {
            return Err(AppError::msg(format!("The column “{col}” is used twice.")));
        }
        seen_cols.push(key);
    }
    if !m.iter().any(|(f, _)| f == "vin") {
        return Err(AppError::msg("Map the VIN: it's how the app finds each vehicle's row."));
    }
    conn.execute("DELETE FROM spreadsheet_mappings", [])?;
    for (f, c) in m {
        conn.execute("INSERT INTO spreadsheet_mappings (field, column_name) VALUES (?1, ?2)", params![f, c.trim()])?;
    }
    Ok(())
}

/// Header matching ignores case, spaces and punctuation ("Stock #" = "stock").
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(80).collect()
}

/// One cell's value, typed for Sheets (numbers stay numbers; the preview is a formula).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Cell {
    Text(String),
    Number(f64),
    Formula(String),
}

impl Cell {
    fn json(&self) -> Value {
        match self {
            Cell::Text(s) => json!({"userEnteredValue": {"stringValue": s}}),
            Cell::Number(n) => json!({"userEnteredValue": {"numberValue": n}}),
            Cell::Formula(f) => json!({"userEnteredValue": {"formulaValue": f}}),
        }
    }
    pub fn display(&self) -> String {
        match self {
            Cell::Text(s) | Cell::Formula(s) => s.clone(),
            Cell::Number(n) => {
                if n.fract() == 0.0 {
                    format!("{n:.0}")
                } else {
                    n.to_string()
                }
            }
        }
    }
}

/// Values for every public field of a listed vehicle. Built from an explicit list of public
/// vehicle attributes; private ones are never read here.
pub fn public_values(
    v: &Vehicle,
    features: &[String],
    photos: &[String],
    slug: &str,
    available_status: &str,
    page_url: &str,
) -> HashMap<&'static str, Cell> {
    let t = |s: &str| Cell::Text(s.to_string());
    let mut m: HashMap<&'static str, Cell> = HashMap::new();
    m.insert("vehicle_id", t(&v.id));
    m.insert("page_slug", t(slug));
    m.insert("vin", t(&v.vin));
    m.insert("year", v.year.map(|y| Cell::Number(y as f64)).unwrap_or(t("")));
    m.insert("make", t(&v.make));
    m.insert("model", t(&v.model));
    m.insert("trim", t(&v.trim));
    m.insert("title", t(&v.title));
    m.insert(
        "price",
        db::parse_money(v.asking_price.as_deref()).and_then(|d| d.to_string().parse::<f64>().ok()).map(Cell::Number).unwrap_or(t("")),
    );
    m.insert("mileage", v.mileage.map(|x| Cell::Number(x as f64)).unwrap_or(t("")));
    m.insert("stock_number", t(&v.stock_number));
    m.insert("body_style", t(&v.body_style));
    m.insert("engine", t(&v.engine));
    m.insert("transmission", t(&v.transmission));
    m.insert("drivetrain", t(&v.drivetrain));
    m.insert("fuel_type", t(&v.fuel_type));
    m.insert("exterior_color", t(&v.exterior_color));
    m.insert("interior_color", t(&v.interior_color));
    m.insert("doors", v.doors.map(|d| Cell::Number(d as f64)).unwrap_or(t("")));
    m.insert("condition", t(&v.condition));
    m.insert("vehicle_type", t(&v.vehicle_type));
    let base = if v.description.is_empty() { v.short_description.clone() } else { v.description.clone() };
    let desc = if features.is_empty() { base } else { format!("{base}\n\nFeatures: {}", features.join(", ")).trim().to_string() };
    m.insert("description", t(&desc));
    m.insert("short_description", t(&v.short_description));
    m.insert("features", t(&features.join(", ")));
    m.insert("promo_text", t(&v.promo_text));
    const SLOTS: [&str; 20] = [
        "main_photo",
        "photo_2",
        "photo_3",
        "photo_4",
        "photo_5",
        "photo_6",
        "photo_7",
        "photo_8",
        "photo_9",
        "photo_10",
        "photo_11",
        "photo_12",
        "photo_13",
        "photo_14",
        "photo_15",
        "photo_16",
        "photo_17",
        "photo_18",
        "photo_19",
        "photo_20",
    ];
    for (i, slot) in SLOTS.iter().enumerate() {
        m.insert(slot, t(photos.get(i).map(String::as_str).unwrap_or("")));
    }
    m.insert("gallery", t(&photos.join("\n")));
    m.insert("photo_count", Cell::Number(photos.len() as f64));
    m.insert("image_preview", photos.first().map(|u| Cell::Formula(format!("=IMAGE(\"{}\")", u.replace('"', "")))).unwrap_or(t("")));
    m.insert("status", t(available_status));
    m.insert("page_url", t(page_url));
    m.insert("date_added", t(v.in_stock_since.get(..10).unwrap_or("")));
    m.insert("last_updated", t(v.updated_at.get(..10).unwrap_or("")));
    m
}

/// Columns (by header position) for each mapped field. Missing headers are reported.
pub fn resolve(headers: &[String], mapping: &[(String, String)]) -> (Vec<(String, usize)>, Vec<String>) {
    let mut cols = vec![];
    let mut missing = vec![];
    for (field, col) in mapping {
        let exact = headers.iter().position(|h| h.trim() == col.trim());
        match exact.or_else(|| headers.iter().position(|h| norm(h) == norm(col))) {
            Some(i) => cols.push((field.clone(), i)),
            None => missing.push(col.clone()),
        }
    }
    (cols, missing)
}

/// Group (col, cell) into runs of adjacent columns, so unmapped columns are never touched.
fn runs(mut cells: Vec<(usize, Cell)>) -> Vec<(usize, Vec<Cell>)> {
    cells.sort_by_key(|(c, _)| *c);
    let mut out: Vec<(usize, Vec<Cell>)> = vec![];
    for (c, v) in cells {
        match out.last_mut() {
            Some((start, vals)) if *start + vals.len() == c => vals.push(v),
            _ => out.push((c, vec![v])),
        }
    }
    out
}

struct Plan {
    /// Vehicles to write: (vehicle, slug, cells by column)
    list: Vec<(String, String, String, Vec<(usize, Cell)>)>,
    remove: Vec<String>,
}

fn photo_urls(conn: &Connection, vehicle_id: &str) -> AppResult<(Vec<String>, i64, i64)> {
    let mut st =
        conn.prepare("SELECT public_url, url_verified_at FROM vehicle_photos WHERE vehicle_id = ?1 ORDER BY position, created_at")?;
    let rows: Vec<(Option<String>, Option<String>)> =
        st.query_map([vehicle_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let total = rows.len() as i64;
    let urls: Vec<String> = rows.iter().filter(|(u, at)| u.is_some() && at.is_some()).filter_map(|(u, _)| u.clone()).collect();
    let pending = total - urls.len() as i64;
    Ok((urls, total, pending))
}

fn features(conn: &Connection, id: &str) -> AppResult<Vec<String>> {
    let mut st = conn.prepare("SELECT feature FROM vehicle_features WHERE vehicle_id = ?1 ORDER BY position")?;
    Ok(st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

pub fn page_url(w: &settings::Website, v: &Vehicle, slug: &str) -> String {
    if w.detail_url_pattern.is_empty() {
        return w.inventory_url.clone();
    }
    w.detail_url_pattern.replace("{slug}", slug).replace("{vin}", &v.vin).replace("{stock}", &v.stock_number)
}

/// The slug a vehicle has (frozen after it's first published) or would get.
pub fn slug_for(v: &Vehicle) -> String {
    v.page_slug.clone().unwrap_or_else(|| {
        slugify(&format!("{} {} {} {} {}", v.year.map(|y| y.to_string()).unwrap_or_default(), v.make, v.model, v.trim, v.stock_number))
    })
}

/// Exactly what would be written for a vehicle (the mapping preview uses this too).
pub fn row_for(conn: &Connection, v: &Vehicle, cols: &[(String, usize)]) -> AppResult<Vec<(usize, Cell)>> {
    let w = settings::website(conn)?;
    let (urls, _, _) = photo_urls(conn, &v.id)?;
    let slug = slug_for(v);
    let vals = public_values(v, &features(conn, &v.id)?, &urls, &slug, &w.available_status, &page_url(&w, v, &slug));
    Ok(cols.iter().filter_map(|(f, c)| vals.get(f.as_str()).map(|v| (*c, v.clone()))).collect())
}

/// Write the current state of these vehicles to the sheet in one batch. Returns a result per
/// vehicle; an Err for the whole call means nothing was written.
pub async fn reconcile(core: &Arc<Core>, ids: &[String]) -> AppResult<HashMap<String, Result<Outcome, String>>> {
    let g = core.read(settings::google)?;
    if g.spreadsheet_id.is_empty() || g.sheet_title.is_empty() {
        return Err(google::not_set_up());
    }
    let values = google::read_values(core, &g.spreadsheet_id, &g.sheet_title).await?;
    let mut headers = values.first().cloned().unwrap_or_default();
    let map = core.read(mapping)?;
    let sheet_id = match g.sheet_id {
        Some(id) => id,
        None => google::sheet_info(core, &g.spreadsheet_id)
            .await?
            .into_iter()
            .find(|(_, t)| *t == g.sheet_title)
            .map(|(id, _)| id)
            .ok_or_else(|| AppError::provider("The inventory tab was renamed or deleted. Choose it again in Settings."))?,
    };
    let (mut cols, missing) = resolve(&headers, &map);
    if !missing.is_empty() && !headers.is_empty() {
        // Mapped columns the sheet doesn't have yet (Photo7…Photo20 after updating): add them
        // after the last header, so no column the website reads moves.
        google::batch_update(
            core,
            &g.spreadsheet_id,
            &json!({"requests": [
                {"appendDimension": {"sheetId": sheet_id, "dimension": "COLUMNS", "length": missing.len()}},
                {"updateCells": {
                    "start": {"sheetId": sheet_id, "rowIndex": 0, "columnIndex": headers.len()},
                    "rows": [{"values": missing.iter().map(|h| json!({"userEnteredValue": {"stringValue": h}, "userEnteredFormat": {"textFormat": {"bold": true}}})).collect::<Vec<_>>()}],
                    "fields": "userEnteredValue,userEnteredFormat.textFormat.bold"
                }}
            ]}),
        )
        .await?;
        headers.extend(missing.iter().cloned());
        cols = resolve(&headers, &map).0;
    }
    let vin_col = cols.iter().find(|(f, _)| f == "vin").map(|(_, c)| *c).ok_or_else(|| {
        AppError::provider(format!("The sheet “{}” has no VIN column. Check the column mapping in Settings → Google.", g.sheet_title))
    })?;
    let mut out: HashMap<String, Result<Outcome, String>> = HashMap::new();
    // Decide per vehicle from its state right now.
    let plan = core.read(|c| {
        let w = settings::website(c)?;
        let mut p = Plan { list: vec![], remove: vec![] };
        for id in ids {
            let Ok(v) = crate::vehicles::get(c, id) else {
                out.insert(id.clone(), Ok(Outcome::Done("Vehicle no longer exists".into())));
                continue;
            };
            if v.wants_listing() {
                let (urls, total, pending) = photo_urls(c, id)?;
                if pending > 0 {
                    let jobs_open = db::exists(c, "SELECT 1 FROM sync_jobs j JOIN vehicle_photos p ON p.id = j.target_id WHERE p.vehicle_id = ?1 AND j.kind = 'photo_upload' AND j.status IN ('queued', 'running')", [id])?;
                    if jobs_open {
                        c.execute("UPDATE vehicles SET web_state = 'uploading_photos' WHERE id = ?1", [id])?;
                        out.insert(id.clone(), Ok(Outcome::Wait(Duration::from_secs(45), "Waiting for photos to upload".into())));
                    } else {
                        out.insert(id.clone(), Err(format!("{pending} photo(s) couldn't be put online. Check the failed photo uploads in Synchronization.")));
                    }
                    continue;
                }
                if (total as u32) < w.min_photos {
                    out.insert(id.clone(), Err(format!("Add at least {} photo(s) before this vehicle can be listed.", w.min_photos)));
                    continue;
                }
                let cells = row_for(c, &v, &cols)?;
                let slug = slug_for(&v);
                let _ = urls;
                p.list.push((id.clone(), v.vin.clone(), slug, cells));
            } else {
                p.remove.push(id.clone());
            }
        }
        Ok(p)
    })?;
    // Rows by VIN (data rows start at index 1).
    let mut by_vin: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, row) in values.iter().enumerate().skip(1) {
        let vin = row.get(vin_col).map(|s| s.trim().to_uppercase()).unwrap_or_default();
        if !vin.is_empty() {
            by_vin.entry(vin).or_default().push(i);
        }
    }
    let synced: HashMap<String, Option<String>> = core.read(|c| {
        let mut m = HashMap::new();
        for id in ids {
            let s: Option<String> = c.query_row("SELECT synced_vin FROM vehicles WHERE id = ?1", [id], |r| r.get(0)).unwrap_or(None);
            m.insert(id.clone(), s);
        }
        Ok(m)
    })?;
    let mut requests: Vec<Value> = vec![];
    let mut deletes: Vec<usize> = vec![];
    let mut appends: Vec<Value> = vec![];
    // Rows already exactly as they should be: no write, and a verified listing stays verified.
    let mut unchanged: Vec<String> = vec![];
    let width = headers.len().max(cols.iter().map(|(_, c)| c + 1).max().unwrap_or(0));
    for (id, vin, _, cells) in &plan.list {
        let mut rows: Vec<usize> = by_vin.get(&vin.to_uppercase()).cloned().unwrap_or_default();
        if let Some(Some(old)) = synced.get(id)
            && old != vin
        {
            rows.extend(by_vin.get(&old.to_uppercase()).cloned().unwrap_or_default());
        }
        rows.sort();
        rows.dedup();
        let same = |r: &usize| cells.iter().all(|(c, v)| values[*r].get(*c).map(String::as_str).unwrap_or("") == v.display());
        if let ([only], Some(Some(old))) = (rows.as_slice(), synced.get(id))
            && old == vin
            && same(only)
        {
            unchanged.push(id.clone());
            continue;
        }
        match rows.split_first() {
            Some((first, extra)) => {
                for (start, vals) in runs(cells.clone()) {
                    requests.push(json!({"updateCells": {
                        "start": {"sheetId": sheet_id, "rowIndex": first, "columnIndex": start},
                        "rows": [{"values": vals.iter().map(Cell::json).collect::<Vec<_>>()}],
                        "fields": "userEnteredValue"
                    }}));
                }
                deletes.extend(extra);
            }
            None => {
                let mut row: Vec<Value> = vec![json!({}); width];
                for (c, v) in cells {
                    row[*c] = v.json();
                }
                appends.push(json!({"values": row}));
            }
        }
    }
    // Only rows this app wrote (found by the VIN it last wrote) are removed.
    for id in &plan.remove {
        if let Some(Some(old)) = synced.get(id) {
            deletes.extend(by_vin.get(&old.to_uppercase()).cloned().unwrap_or_default());
        }
    }
    if !appends.is_empty() {
        requests.push(json!({"appendCells": {"sheetId": sheet_id, "rows": appends, "fields": "userEnteredValue"}}));
    }
    deletes.sort();
    deletes.dedup();
    for r in deletes.iter().rev() {
        requests
            .push(json!({"deleteDimension": {"range": {"sheetId": sheet_id, "dimension": "ROWS", "startIndex": r, "endIndex": r + 1}}}));
    }
    if !requests.is_empty() {
        google::batch_update(core, &g.spreadsheet_id, &json!({"requests": requests})).await?;
    }
    let now = db::now();
    let verify = core.read(|c| Ok(!settings::website(c)?.detail_url_pattern.is_empty()))?;
    core.tx(|c| {
        for id in &unchanged {
            c.execute(
                "UPDATE vehicles SET web_state = CASE WHEN verified_live_at IS NULL THEN 'awaiting_refresh' ELSE 'live' END, web_error = NULL WHERE id = ?1",
                [id],
            )?;
            out.insert(id.clone(), Ok(Outcome::Done("Listing already up to date".into())));
        }
        for (id, vin, slug, _) in plan.list.iter().filter(|(id, ..)| !unchanged.contains(id)) {
            c.execute(
                "UPDATE vehicles SET synced_vin = ?1, synced_at = ?2, page_slug = COALESCE(page_slug, ?3), web_state = 'awaiting_refresh', web_error = NULL, verified_live_at = NULL WHERE id = ?4",
                params![vin, now, slug, id],
            )?;
            if verify {
                crate::sync::enqueue(c, crate::sync::VERIFY, id)?;
            }
            out.insert(id.clone(), Ok(Outcome::Done("Listing written to Google Sheets".into())));
        }
        for id in &plan.remove {
            c.execute("UPDATE vehicles SET synced_vin = NULL, web_state = CASE WHEN synced_at IS NULL THEN 'saved_locally' ELSE 'unpublished' END, web_error = NULL, verified_live_at = NULL WHERE id = ?1", [id])?;
            out.insert(id.clone(), Ok(Outcome::Done("Not listed on the website".into())));
        }
        let mut g2 = settings::google(c)?;
        g2.last_sync_at = now.clone();
        g2.last_error.clear();
        g2.sheet_id = Some(sheet_id);
        settings::save_google(c, &g2)?;
        Ok(())
    })?;
    Ok(out)
}

/// The private spreadsheet holding NHTSA's data for every vehicle. The website doesn't read it.
pub const NHTSA_SHEET_NAME: &str = "Surratt Auto Inventory (NHTSA)";
const NHTSA_TAB: &str = "NHTSA";
/// The website spreadsheet's second tab before 0.3.3; everything is on the one Inventory tab now.
const OLD_ALL_TAB: &str = "All inventory";
/// Google Sheets holds at most 50,000 characters in a cell.
const CELL_MAX: usize = 45_000;

/// Every vehicle that isn't deleted (drafts and sold ones too): its recalls and safety ratings,
/// then one column for each value NHTSA's VIN decode returned. No prices, costs or notes.
fn nhtsa_rows(conn: &Connection) -> AppResult<Vec<Vec<Cell>>> {
    let text = |s: &str| Cell::Text(s.to_string());
    let vehicles = crate::vehicles::all(conn)?;
    // Every NHTSA decode value, one column per key any vehicle has.
    let mut specs: HashMap<String, HashMap<String, String>> = HashMap::new();
    {
        let mut st = conn
            .prepare("SELECT vehicle_id, key, value, unit FROM vehicle_specifications WHERE source = 'nhtsa' AND key NOT LIKE 'field.%'")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?))
        })?;
        for row in rows {
            let (v, k, val, unit) = row?;
            specs.entry(v).or_default().insert(k, unit.map(|u| format!("{val} {u}")).unwrap_or(val));
        }
    }
    let mut keys: Vec<String> = specs.values().flat_map(|m| m.keys().cloned()).collect();
    keys.sort_by_key(|k| (crate::vinlog::order(k), k.clone()));
    keys.dedup();
    let mut header: Vec<String> = [
        "Stock",
        "VIN",
        "Year",
        "Make",
        "Model",
        "Trim",
        "Status",
        "Recalls",
        "Recall campaigns",
        "Recall details",
        "Safety rating",
        "Front crash",
        "Side crash",
        "Rollover",
        "Checked",
    ]
    .iter()
    .map(|h| h.to_string())
    .collect();
    header.extend(keys.iter().map(|k| format!("NHTSA {}", crate::vinlog::label(k))));
    let mut rows = vec![header.iter().map(|h| text(h)).collect::<Vec<_>>()];
    for v in &vehicles {
        let status = if v.archived_at.is_some() { "Archived".to_string() } else { capitalize(&v.status) };
        let mut row = vec![
            text(&v.stock_number),
            text(&v.vin),
            v.year.map(|y| Cell::Number(y as f64)).unwrap_or_else(|| text("")),
            text(&v.make),
            text(&v.model),
            text(&v.trim),
            text(&status),
        ];
        match crate::nhtsa::stored(conn, &v.id)? {
            Some(n) => {
                let (count, campaigns, rating) = crate::nhtsa::summary(&n);
                let field = |r: &Value, k: &str| r[k].as_str().unwrap_or("").trim().to_string();
                let details: Vec<String> = n["recalls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let head = [field(r, "NHTSACampaignNumber"), field(r, "ReportReceivedDate"), field(r, "Component")]
                            .into_iter()
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                        format!("{head} — {}", field(r, "Summary"))
                    })
                    .collect();
                let mut details = details.join("\n");
                if details.len() > CELL_MAX {
                    let cut = (0..=CELL_MAX).rev().find(|i| details.is_char_boundary(*i)).unwrap_or(0);
                    details.truncate(cut);
                    details.push('…');
                }
                // Older cars (before 2011) have driver-side scores but no overall ones.
                let stars = |keys: &[&str]| {
                    let mut seen: Vec<String> = vec![];
                    for r in n["ratings"].as_array().into_iter().flatten() {
                        let s = keys.iter().map(|k| field(r, k)).find(|s| s.len() == 1 && s.chars().all(|c| c.is_ascii_digit()));
                        let s = s.unwrap_or_else(|| "Not Rated".into());
                        if !seen.contains(&s) {
                            seen.push(s);
                        }
                    }
                    text(&seen.join(" / "))
                };
                row.extend([
                    Cell::Number(count as f64),
                    text(&campaigns),
                    text(&details),
                    text(&rating),
                    stars(&["OverallFrontCrashRating", "FrontCrashDriversideRating"]),
                    stars(&["OverallSideCrashRating", "SideCrashDriversideRating"]),
                    stars(&["RolloverRating", "RolloverRating2"]),
                    text(n["fetched_at"].as_str().and_then(|s| s.get(..10)).unwrap_or("")),
                ]);
            }
            None => row.extend((0..8).map(|_| text(""))),
        }
        let mine = specs.get(&v.id);
        row.extend(keys.iter().map(|k| text(mine.and_then(|m| m.get(k)).map(String::as_str).unwrap_or(""))));
        rows.push(row);
    }
    Ok(rows)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Rewrite the NHTSA spreadsheet, finding or making it in the inventory folder first (it follows
/// the app to a new folder by itself). The first time, the old "All inventory" tab is removed
/// from the website spreadsheet, which keeps only its Inventory tab.
/// ponytail: the whole sheet every time; write only changed rows if inventory passes a few thousand.
pub async fn write_nhtsa_sheet(core: &Arc<Core>) -> AppResult<Outcome> {
    let g = core.read(settings::google)?;
    if g.root_folder_id.is_empty() {
        return Err(google::not_set_up());
    }
    let rows = core.read(nhtsa_rows)?;
    let id = if google::usable(core, &g.nhtsa_spreadsheet_id).await? {
        g.nhtsa_spreadsheet_id.clone()
    } else {
        let id = match google::find_file(core, NHTSA_SHEET_NAME, google::SHEET_MIME, Some(&g.root_folder_id)).await? {
            Some(id) => id,
            None => {
                let header: Vec<String> = rows[0].iter().map(Cell::display).collect();
                google::create_sheet(core, NHTSA_SHEET_NAME, &g.root_folder_id, NHTSA_TAB, &header).await?
            }
        };
        if !g.spreadsheet_id.is_empty()
            && let Some((tab, _)) =
                google::sheet_info(core, &g.spreadsheet_id).await?.into_iter().find(|(tab, t)| t == OLD_ALL_TAB && Some(*tab) != g.sheet_id)
        {
            google::batch_update(core, &g.spreadsheet_id, &json!({"requests": [{"deleteSheet": {"sheetId": tab}}]})).await?;
        }
        // Saved only now: if removing the old tab failed, the next run finds this sheet and tries again.
        core.tx(|c| {
            let mut g = settings::google(c)?;
            g.nhtsa_spreadsheet_id = id.clone();
            g.nhtsa_spreadsheet_name = NHTSA_SHEET_NAME.into();
            settings::save_google(c, &g)
        })?;
        core.emit("google", None);
        id
    };
    let sheet_id = google::sheet_info(core, &id)
        .await?
        .into_iter()
        .next()
        .map(|(sheet, _)| sheet)
        .ok_or_else(|| AppError::provider("The NHTSA spreadsheet has no tab."))?;
    let width = rows[0].len();
    let body = json!({"requests": [
        {"updateSheetProperties": {
            "properties": {"sheetId": sheet_id, "gridProperties": {"rowCount": rows.len().max(2), "columnCount": width, "frozenRowCount": 1}},
            "fields": "gridProperties.rowCount,gridProperties.columnCount,gridProperties.frozenRowCount"
        }},
        {"updateCells": {
            "range": {"sheetId": sheet_id},
            "rows": rows.iter().map(|r| json!({"values": r.iter().map(Cell::json).collect::<Vec<_>>()})).collect::<Vec<_>>(),
            "fields": "userEnteredValue"
        }},
        {"repeatCell": {
            "range": {"sheetId": sheet_id, "startRowIndex": 0, "endRowIndex": 1},
            "cell": {"userEnteredFormat": {"textFormat": {"bold": true}}},
            "fields": "userEnteredFormat.textFormat.bold"
        }}
    ]});
    google::batch_update(core, &id, &body).await?;
    Ok(Outcome::Done(format!("{} vehicle(s) written to the NHTSA sheet", rows.len() - 1)))
}

/// Check the vehicle's own web page shows it (only when a page address pattern is set).
pub async fn verify_live(core: &Arc<Core>, vehicle_id: &str) -> AppResult<Outcome> {
    let (w, v) = core.read(|c| Ok((settings::website(c)?, crate::vehicles::get(c, vehicle_id).ok())))?;
    let Some(v) = v else { return Ok(Outcome::Done("Vehicle no longer exists".into())) };
    if w.detail_url_pattern.is_empty() || v.web_state != "awaiting_refresh" {
        return Ok(Outcome::Done("Nothing to check".into()));
    }
    let url = page_url(&w, &v, &slug_for(&v));
    let seen = match core.http.get_public_text(&url, "the dealership website").await {
        Ok(body) => body.to_uppercase().contains(&v.vin.to_uppercase()),
        Err(_) => false,
    };
    if seen {
        core.tx(|c| {
            c.execute(
                "UPDATE vehicles SET web_state = 'live', verified_live_at = ?1 WHERE id = ?2 AND web_state = 'awaiting_refresh'",
                params![db::now(), vehicle_id],
            )?;
            crate::audit::record(
                c,
                &crate::audit::Actor::system(),
                "website.verified",
                Some(vehicle_id),
                &format!("{} seen on {url}", v.stock_number),
                None,
                None,
            )
        })?;
        return Ok(Outcome::Done("Seen on the website".into()));
    }
    let since = v
        .synced_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| chrono::Utc::now().signed_duration_since(t).num_hours())
        .unwrap_or(99);
    if since >= 24 {
        return Ok(Outcome::Done("Not seen on the website after 24 hours; check the website connection.".into()));
    }
    Ok(Outcome::Wait(Duration::from_secs(600), "Waiting for the website to refresh".into()))
}

/// An employee confirms they can see the listing on the public site.
pub fn confirm_live(conn: &Connection, who: &crate::audit::Actor, id: &str) -> AppResult<()> {
    let n = conn.execute("UPDATE vehicles SET web_state = 'live', verified_live_at = ?1 WHERE id = ?2 AND web_state IN ('awaiting_refresh', 'synced', 'live')", params![db::now(), id])?;
    if n == 0 {
        return Err(AppError::Conflict("This vehicle hasn't been sent to the website yet.".into()));
    }
    crate::audit::record(conn, who, "website.verified", Some(id), "Confirmed the listing is visible on the website", None, None)
}

// ---------------------------------------------------------------- sheet setup

pub async fn create_inventory_sheet(core: &Core, name: &str) -> AppResult<settings::Google> {
    let g = core.read(settings::google)?;
    if g.root_folder_id.is_empty() {
        return Err(google::not_set_up());
    }
    let headers: Vec<String> = core.read(|c| {
        let m = mapping(c)?;
        let mut h = template_headers();
        for (_, col) in &m {
            if !h.iter().any(|x| norm(x) == norm(col)) {
                h.push(col.clone());
            }
        }
        Ok(h)
    })?;
    let id = google::create_sheet(core, name, &g.root_folder_id, "Inventory", &headers).await?;
    select_sheet(core, &id, "Inventory").await
}

/// Use a spreadsheet tab the app can open (it must have been created by the app).
pub async fn select_sheet(core: &Core, spreadsheet: &str, tab: &str) -> AppResult<settings::Google> {
    let meta = google::file_meta(core, spreadsheet).await?;
    if meta["mimeType"] != google::SHEET_MIME {
        return Err(AppError::msg("That file isn't a Google Sheets spreadsheet."));
    }
    let tabs = google::sheet_info(core, spreadsheet).await?;
    let (sheet_id, title) =
        tabs.into_iter().find(|(_, t)| t == tab).ok_or_else(|| AppError::msg(format!("The spreadsheet has no tab named “{tab}”.")))?;
    core.tx(|c| {
        let mut g = settings::google(c)?;
        let changed = g.spreadsheet_id != spreadsheet || g.sheet_title != title;
        g.spreadsheet_id = spreadsheet.into();
        g.spreadsheet_name = meta["name"].as_str().unwrap_or_default().into();
        g.sheet_title = title.clone();
        g.sheet_id = Some(sheet_id);
        settings::save_google(c, &g)?;
        if changed {
            // A different sheet: nothing the app wrote is in it yet.
            c.execute("UPDATE vehicles SET synced_vin = NULL", [])?;
            crate::sync::resync_all(c)?;
        }
        crate::audit::record(
            c,
            &crate::audit::Actor::system(),
            "google.sheet",
            None,
            &format!("Inventory sheet set to “{}” / {title}", g.spreadsheet_name),
            None,
            None,
        )?;
        Ok(g)
    })
}

#[derive(Serialize, Debug)]
pub struct Preview {
    pub headers: Vec<String>,
    pub mapping: Vec<(String, String)>,
    pub missing_columns: Vec<String>,
    pub unmapped_columns: Vec<String>,
    pub sample_rows: Vec<Vec<String>>,
    pub row_count: usize,
    /// For each listed vehicle: (stock, column, current value, value the app would write).
    pub changes: Vec<(String, String, String, String)>,
}

/// A non-destructive look at the sheet and what the next sync would change.
pub async fn preview(core: &Core) -> AppResult<Preview> {
    let g = core.read(settings::google)?;
    if g.spreadsheet_id.is_empty() {
        return Err(google::not_set_up());
    }
    let values = google::read_values(core, &g.spreadsheet_id, &g.sheet_title).await?;
    let headers = values.first().cloned().unwrap_or_default();
    core.read(|c| {
        let map = mapping(c)?;
        let (cols, missing) = resolve(&headers, &map);
        let unmapped = headers
            .iter()
            .enumerate()
            .filter(|(i, h)| !h.is_empty() && !cols.iter().any(|(_, c)| c == i))
            .map(|(_, h)| h.clone())
            .collect();
        let vin_col = cols.iter().find(|(f, _)| f == "vin").map(|(_, c)| *c);
        let mut changes = vec![];
        let ids: Vec<String> = c
            .prepare("SELECT id FROM vehicles WHERE published = 1 AND status = 'available' AND archived_at IS NULL AND deleted_at IS NULL")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in ids {
            let v = crate::vehicles::get(c, &id)?;
            let existing = vin_col.and_then(|vc| values.iter().skip(1).find(|r| r.get(vc).is_some_and(|x| x.eq_ignore_ascii_case(&v.vin))));
            for (col, cell) in row_for(c, &v, &cols)? {
                let now = existing.and_then(|r| r.get(col)).cloned().unwrap_or_default();
                if now != cell.display() {
                    changes.push((v.stock_number.clone(), headers.get(col).cloned().unwrap_or_default(), now, cell.display()));
                }
            }
        }
        Ok(Preview {
            row_count: values.len().saturating_sub(1),
            sample_rows: values.iter().skip(1).take(5).cloned().collect(),
            headers: headers.clone(),
            mapping: map,
            missing_columns: missing,
            unmapped_columns: unmapped,
            changes,
        })
    })
}

/// Read and write test that changes nothing visible (sets the spreadsheet title to itself).
pub async fn test_sheet(core: &Core) -> AppResult<String> {
    let g = core.read(settings::google)?;
    if g.spreadsheet_id.is_empty() {
        return Err(google::not_set_up());
    }
    let values = google::read_values(core, &g.spreadsheet_id, &g.sheet_title).await?;
    let title = google::get_json(core, &format!("{}/spreadsheets/{}?fields=properties.title", core.endpoints.sheets, g.spreadsheet_id))
        .await?["properties"]["title"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    google::batch_update(
        core,
        &g.spreadsheet_id,
        &json!({"requests": [{"updateSpreadsheetProperties": {"properties": {"title": title}, "fields": "title"}}]}),
    )
    .await?;
    Ok(format!("Read {} rows and confirmed write access to “{}”.", values.len().saturating_sub(1), title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matches_the_dealership_sheet() {
        let h = template_headers();
        assert_eq!(h.len(), 49, "well under PitStop's 100-column limit");
        assert_eq!(h.first().map(String::as_str), Some("PageSlug"));
        // The website's 26 columns stay where they were; Photo7…Photo20, then the rest of the
        // car's details, come after them.
        assert_eq!(h[25], "ImagePreview");
        assert_eq!(h[26], "Photo7");
        assert_eq!(h[39], "Photo20");
        assert_eq!(
            h[40..],
            ["Doors", "Condition", "VehicleType", "Features", "ShortDescription", "PromoText", "PhotoCount", "DateAdded", "PageLink"]
        );
        let (cols, missing) = resolve(&h, &DEFAULT_MAPPING.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        assert!(missing.is_empty());
        assert_eq!(cols.len(), 49, "every column of the template is mapped");
        // The example row stays off the website.
        let example = TEMPLATE_CSV.lines().nth(1).unwrap();
        assert!(example.contains(",Draft,") && !example.to_lowercase().contains("available"));
    }

    #[test]
    fn private_fields_can_never_be_mapped_or_written() {
        let conn = db::open_memory().unwrap();
        for f in crate::vehicles::PRIVATE_FIELDS {
            assert!(!PUBLIC_FIELDS.iter().any(|(p, _)| p == f), "{f} must not be public");
            assert!(save_mapping(&conn, &[("vin".into(), "VIN".into()), (f.to_string(), "X".into())]).is_err());
        }
        let v = Vehicle {
            id: "id".into(),
            vin: "1HGCM82633A004352".into(),
            purchase_price: Some("1234.56".into()),
            recon_cost: Some("777".into()),
            notes: "SECRET-NOTE cust Jane 555-1212".into(),
            asking_price: Some("4995".into()),
            ..Default::default()
        };
        let vals = public_values(&v, &[], &[], "slug", "Available", "");
        let all: String = vals.values().map(Cell::display).collect::<Vec<_>>().join("|");
        assert!(!all.contains("1234.56") && !all.contains("777") && !all.contains("SECRET"), "{all}");
    }

    #[test]
    fn header_matching_and_runs() {
        let h: Vec<String> = ["Stock #", "VIN", "Custom", "Price"].iter().map(|s| s.to_string()).collect();
        let m: Vec<(String, String)> = [("stock_number", "stock"), ("vin", "vin"), ("price", "Price"), ("title", "Title")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let (cols, missing) = resolve(&h, &m);
        assert_eq!(
            cols,
            vec![("stock_number".to_string(), 0), ("vin".to_string(), 1), ("price".to_string(), 3)],
            "“Stock #” matches “stock”"
        );
        assert_eq!(missing, vec!["Title".to_string()]);
        let r = runs(vec![(3, Cell::Text("c".into())), (0, Cell::Text("a".into())), (1, Cell::Text("b".into()))]);
        assert_eq!(r.len(), 2, "column 2 (custom) is skipped, never overwritten");
        assert_eq!(slugify("2003 Honda Accord EX SA-1001"), "2003-honda-accord-ex-sa-1001");
    }

    /// The whole write to the live website feed, against a fake Sheets API: rows are matched by
    /// VIN, only rows this app wrote are removed, a person's rows are never touched, private
    /// values never leave, and a vehicle whose photos are still uploading waits.
    #[tokio::test]
    async fn reconcile_writes_only_what_it_should() {
        use wiremock::matchers::{method, path, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let mut core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        core.endpoints.point_at(&server.uri());
        let core = Arc::new(core);
        google::test_sign_in(&core);
        let who = crate::audit::Actor::system();
        let (vin_h, vin_a, vin_b, vin_c, vin_d, vin_e) =
            ("HUMANROW000000001", "AAAAAAAAAAAAAAAA1", "BBBBBBBBBBBBBBBB1", "CCCCCCCCCCCCCCCC1", "DDDDDDDDDDDDDDDD1", "EEEEEEEEEEEEEEEE1");
        let ids: Vec<String> = core
            .tx(|c| {
                let mut g = settings::google(c)?;
                (g.spreadsheet_id, g.sheet_title, g.sheet_id) = ("S1".into(), "Inventory".into(), Some(7));
                settings::save_google(c, &g)?;
                let mut w = settings::website(c)?;
                w.min_photos = 0;
                settings::save_website(c, &w)?;
                let mut ids = vec![];
                // (vin, status, published, synced_vin)
                for (vin, status, published, synced) in [
                    (vin_a, "available", true, Some(vin_a)),
                    (vin_b, "available", true, None),
                    (vin_c, "sold", true, Some(vin_c)),
                    (vin_d, "available", true, None),
                    (vin_e, "draft", false, None),
                ] {
                    let v = crate::vehicles::create(
                        c,
                        &who,
                        &crate::vehicles::Input {
                            make: Some("Honda".into()),
                            asking_price: Some(Some("4995".into())),
                            purchase_price: Some(Some("1234.56".into())),
                            notes: Some("SECRET-NOTE".into()),
                            ..Default::default()
                        },
                    )?;
                    c.execute(
                        "UPDATE vehicles SET vin = ?1, status = ?2, published = ?3, synced_vin = ?4, synced_at = CASE WHEN ?4 IS NULL THEN NULL ELSE '2026-01-01T00:00:00.000Z' END WHERE id = ?5",
                        rusqlite::params![vin, status, published, synced, v.id],
                    )?;
                    ids.push(v.id);
                }
                Ok(ids)
            })
            .unwrap();
        // D has a photo that hasn't been put online yet.
        let mut png = vec![];
        image::DynamicImage::new_rgb8(40, 30).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let rendered = crate::photos::render_web(&png, 0, None).unwrap();
        core.tx(|c| crate::photos::add(c, &core.paths, &who, &ids[3], "d.png", &png, rendered)).unwrap();

        let headers = template_headers();
        let vin_col = headers.iter().position(|h| h == "VIN").unwrap();
        let row = |vin: &str| {
            let mut r = vec![String::new(); headers.len()];
            r[vin_col] = vin.to_string();
            r
        };
        // Row 1 a person's, row 2 ours (A), row 3 ours (C, now sold), row 4 a person's row for E.
        let values = json!({"values": [headers, row(vin_h), row(vin_a), row(vin_c), row(vin_e)]});
        Mock::given(method("GET"))
            .and(path_regex(r"^/sheets/v4/spreadsheets/S1/values/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_json(values))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/sheets/v4/spreadsheets/S1:batchUpdate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;

        let out = reconcile(&core, &ids).await.unwrap();
        assert!(matches!(out[&ids[3]], Ok(Outcome::Wait(..))), "photos pending: wait");
        let sent: Vec<Value> = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path().ends_with(":batchUpdate"))
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect();
        assert_eq!(sent.len(), 1, "one batch");
        let body = sent[0].to_string();
        assert!(!body.contains("1234.56") && !body.contains("SECRET"), "private values never leave: {body}");
        let reqs = sent[0]["requests"].as_array().unwrap();
        let kind = |r: &Value| r.as_object().unwrap().keys().next().unwrap().clone();
        let kinds: Vec<String> = reqs.iter().map(kind).collect();
        let last_update = kinds.iter().rposition(|k| k == "updateCells").unwrap();
        let first_delete = kinds.iter().position(|k| k == "deleteDimension").unwrap();
        assert!(last_update < first_delete, "{kinds:?}");
        let updated_rows: Vec<i64> = reqs.iter().filter_map(|r| r["updateCells"]["start"]["rowIndex"].as_i64()).collect();
        assert!(!updated_rows.is_empty() && updated_rows.iter().all(|r| *r == 2), "A's row by VIN: {updated_rows:?}");
        let deleted: Vec<i64> = reqs.iter().filter_map(|r| r["deleteDimension"]["range"]["startIndex"].as_i64()).collect();
        assert_eq!(deleted, vec![3], "only the sold vehicle's row the app wrote; never rows 1 or 4");
        let appended = reqs.iter().find(|r| r.get("appendCells").is_some()).unwrap().to_string();
        assert!(appended.contains(vin_b) && !appended.contains(vin_d), "B is added, D waits");
        assert!(appended.contains("Available"));
        let (a, c) = core.read(|c| Ok((crate::vehicles::get(c, &ids[0])?, crate::vehicles::get(c, &ids[2])?))).unwrap();
        assert_eq!((a.web_state.as_str(), c.web_state.as_str()), ("awaiting_refresh", "unpublished"));
    }

    async fn fake_sheets() -> (wiremock::MockServer, Arc<Core>) {
        let server = wiremock::MockServer::start().await;
        let mut core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        core.endpoints.point_at(&server.uri());
        let core = Arc::new(core);
        google::test_sign_in(&core);
        core.tx(|c| {
            let mut g = settings::google(c)?;
            (g.spreadsheet_id, g.sheet_title, g.sheet_id) = ("S1".into(), "Inventory".into(), Some(7));
            settings::save_google(c, &g)
        })
        .unwrap();
        (server, core)
    }

    async fn batches(server: &wiremock::MockServer) -> Vec<String> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path().ends_with(":batchUpdate"))
            .map(|r| String::from_utf8_lossy(&r.body).to_string())
            .collect()
    }

    /// Every vehicle reaches the private NHTSA spreadsheet (drafts too), private values never do.
    /// The first time it's made in the inventory folder and the website spreadsheet's old "All
    /// inventory" tab is removed; afterwards the same spreadsheet is reused.
    #[tokio::test]
    async fn nhtsa_sheet_lists_every_vehicle_without_costs() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};
        let (server, core) = fake_sheets().await;
        let who = crate::audit::Actor::system();
        core.tx(|c| {
            let mut g = settings::google(c)?;
            g.root_folder_id = "R".into();
            settings::save_google(c, &g)?;
            for make in ["Honda", "Ford"] {
                let v = crate::vehicles::create(
                    c,
                    &who,
                    &crate::vehicles::Input {
                        make: Some(make.into()),
                        engine: Some("2.4L I4".into()),
                        purchase_price: Some(Some("1234.56".into())),
                        recon_cost: Some(Some("777.77".into())),
                        notes: Some("SECRET-NOTE".into()),
                        ..Default::default()
                    },
                )?;
                if make == "Honda" {
                    c.execute(
                        "INSERT INTO vehicle_specifications (vehicle_id, key, value, unit, source) VALUES (?1, 'engine_hp', '160', 'hp', 'nhtsa'), (?1, 'vpic.NCSAMake', 'Honda', NULL, 'nhtsa'), (?1, 'field.make', 'HONDA', NULL, 'nhtsa')",
                        [&v.id],
                    )?;
                    c.execute(
                        "INSERT INTO vehicle_nhtsa (vehicle_id, recalls, ratings, fetched_at) VALUES (?1, '[{\"NHTSACampaignNumber\":\"03V123000\",\"ReportReceivedDate\":\"14/03/2003\",\"Component\":\"AIR BAGS\",\"Summary\":\"The air bag may not deploy.\"}]', '[{\"OverallRating\":\"Not Rated\",\"FrontCrashDriversideRating\":\"4\",\"RolloverRating2\":\"5\"}]', '2026-01-01T00:00:00.000Z')",
                        [&v.id],
                    )?;
                }
            }
            Ok(())
        })
        .unwrap();
        // Drive: nothing named like the NHTSA sheet yet; creating one answers N1.
        Mock::given(method("GET"))
            .and(path("/drive/v3/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": []})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/drive/v3/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "N1"})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/drive/v3/files/N1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "N1", "trashed": false})))
            .mount(&server)
            .await;
        // The website spreadsheet still has 0.3.2's second tab.
        Mock::given(method("GET"))
            .and(path("/sheets/v4/spreadsheets/S1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"sheets": [{"properties": {"sheetId": 7, "title": "Inventory"}}, {"properties": {"sheetId": 42, "title": "All inventory"}}]}),
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/sheets/v4/spreadsheets/N1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sheets": [{"properties": {"sheetId": 0, "title": "NHTSA"}}]})))
            .mount(&server)
            .await;
        for id in ["S1", "N1"] {
            Mock::given(method("POST"))
                .and(path(format!("/sheets/v4/spreadsheets/{id}:batchUpdate")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
                .mount(&server)
                .await;
        }
        let out = write_nhtsa_sheet(&core).await.unwrap();
        assert!(matches!(out, Outcome::Done(m) if m.starts_with("2 vehicle")));
        let reqs = server.received_requests().await.unwrap();
        let made: Vec<Value> = reqs
            .iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path() == "/drive/v3/files")
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect();
        assert_eq!(made.len(), 1);
        assert_eq!(
            (made[0]["name"].as_str(), made[0]["parents"][0].as_str()),
            (Some(NHTSA_SHEET_NAME), Some("R")),
            "in the inventory folder"
        );
        let to = |id: &str| -> Vec<String> {
            reqs.iter()
                .filter(|r| r.url.path() == format!("/sheets/v4/spreadsheets/{id}:batchUpdate"))
                .map(|r| String::from_utf8_lossy(&r.body).to_string())
                .collect()
        };
        let website = to("S1");
        assert_eq!(website.len(), 1, "the website spreadsheet only loses its old tab");
        assert!(website[0].contains("deleteSheet") && website[0].contains("42") && !website[0].contains("\"sheetId\":7"));
        let nhtsa = to("N1");
        let written = nhtsa.last().unwrap();
        assert!(written.contains("Honda") && written.contains("Ford") && written.contains("Draft"));
        assert!(!written.contains("1234.56") && !written.contains("777.77") && !written.contains("SECRET"), "{written}");
        let w: Value = serde_json::from_str(written).unwrap();
        assert_eq!(w["requests"][0]["updateSheetProperties"]["properties"]["gridProperties"]["rowCount"], 3, "header + 2");
        let rows = &w["requests"][1]["updateCells"]["rows"];
        let header: Vec<&str> =
            rows[0]["values"].as_array().unwrap().iter().map(|v| v["userEnteredValue"]["stringValue"].as_str().unwrap()).collect();
        let col = |h: &str| header.iter().position(|x| *x == h).unwrap_or_else(|| panic!("{h} in {header:?}"));
        let honda = rows.as_array().unwrap().iter().find(|r| r.to_string().contains("Honda")).unwrap();
        let cell = |h: &str| honda["values"][col(h)]["userEnteredValue"].clone();
        assert_eq!(cell("NHTSA Engine HP")["stringValue"], "160 hp");
        assert_eq!(cell("NHTSA NCSA Make")["stringValue"], "Honda");
        assert_eq!(cell("Recalls")["numberValue"], 1.0);
        assert_eq!(cell("Recall campaigns")["stringValue"], "03V123000");
        assert_eq!(cell("Recall details")["stringValue"], "03V123000 · 14/03/2003 · AIR BAGS — The air bag may not deploy.");
        assert_eq!(cell("Safety rating")["stringValue"], "Not Rated");
        assert_eq!(
            (cell("Front crash")["stringValue"].as_str(), cell("Rollover")["stringValue"].as_str()),
            (Some("4"), Some("5")),
            "driver-side scores for older cars"
        );
        assert_eq!(cell("Checked")["stringValue"], "2026-01-01");
        assert!(col("NHTSA Engine HP") < col("NHTSA NCSA Make"), "main values first");
        assert!(!header.iter().any(|h| h.contains("field.") || h.contains("Price") || h.contains("Photo")));
        assert_eq!(core.read(settings::google).unwrap().nhtsa_spreadsheet_id, "N1");

        // Next time: the same spreadsheet, nothing made, the website spreadsheet left alone.
        write_nhtsa_sheet(&core).await.unwrap();
        let reqs = server.received_requests().await.unwrap();
        assert_eq!(reqs.iter().filter(|r| r.method.as_str() == "POST" && r.url.path() == "/drive/v3/files").count(), 1);
        assert_eq!(reqs.iter().filter(|r| r.url.path() == "/sheets/v4/spreadsheets/S1:batchUpdate").count(), 1);
    }

    /// A listed vehicle whose row already matches isn't written again, so it stays verified live
    /// (saving a private field, or a scheduled full sync, used to reset that).
    #[tokio::test]
    async fn unchanged_listing_is_not_rewritten() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, ResponseTemplate};
        let (server, core) = fake_sheets().await;
        let who = crate::audit::Actor::system();
        let vin = "1HGCM82633A004352";
        let (id, row) = core
            .tx(|c| {
                let mut w = settings::website(c)?;
                w.min_photos = 0;
                settings::save_website(c, &w)?;
                let v = crate::vehicles::create(
                    c,
                    &who,
                    &crate::vehicles::Input { make: Some("Honda".into()), asking_price: Some(Some("4995".into())), ..Default::default() },
                )?;
                c.execute(
                    "UPDATE vehicles SET vin = ?1, status = 'available', published = 1, synced_vin = ?1, synced_at = '2026-01-01T00:00:00.000Z', verified_live_at = '2026-01-02T00:00:00.000Z', web_state = 'live' WHERE id = ?2",
                    params![vin, v.id],
                )?;
                let v = crate::vehicles::get(c, &v.id)?;
                let headers = template_headers();
                let (cols, _) = resolve(&headers, &mapping(c)?);
                let mut row = vec![String::new(); headers.len()];
                for (col, cell) in row_for(c, &v, &cols)? {
                    row[col] = cell.display();
                }
                crate::sync::vehicle_changed(c, &v.id)?;
                Ok((v.id, row))
            })
            .unwrap();
        Mock::given(method("GET"))
            .and(path_regex(r"^/sheets/v4/spreadsheets/S1/values/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"values": [template_headers(), row]})))
            .mount(&server)
            .await;
        let out = reconcile(&core, std::slice::from_ref(&id)).await.unwrap();
        assert!(matches!(&out[&id], Ok(Outcome::Done(m)) if m.contains("up to date")));
        assert!(batches(&server).await.is_empty(), "nothing written");
        let v = core.read(|c| crate::vehicles::get(c, &id)).unwrap();
        assert_eq!((v.web_state.as_str(), v.verified_live_at.is_some()), ("live", true));
    }

    #[tokio::test]
    async fn existing_sheet_gains_the_new_photo_columns() {
        use wiremock::matchers::{method, path_regex};
        use wiremock::{Mock, ResponseTemplate};
        let (server, core) = fake_sheets().await;
        let who = crate::audit::Actor::system();
        let id = core
            .tx(|c| {
                let v = crate::vehicles::create(c, &who, &crate::vehicles::Input { make: Some("Honda".into()), ..Default::default() })?;
                c.execute(
                    "UPDATE vehicles SET vin = '1HGCM82633A004352', status = 'available', published = 1 WHERE id = ?1",
                    [&v.id],
                )?;
                for i in 1..=8 {
                    c.execute(
                        "INSERT INTO vehicle_photos (id, vehicle_id, position, sha256, original_file, web_file, web_sha256, width, height, public_url, url_verified_at, created_at)
                         VALUES (?1, ?2, ?3, ?1, 'o', 'w', 'w', 4, 3, ?4, '2026-01-01', '2026-01-01')",
                        params![format!("p{i}"), v.id, i, format!("https://img.example/{i}.jpg")],
                    )?;
                }
                Ok(v.id)
            })
            .unwrap();
        // A sheet made by 0.3.0: the website's 26 columns, up to ImagePreview.
        let old: Vec<String> = template_headers().into_iter().take(26).collect();
        Mock::given(method("GET"))
            .and(path_regex(r"^/sheets/v4/spreadsheets/S1/values/.*"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "values": [old] })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(wiremock::matchers::path("/sheets/v4/spreadsheets/S1:batchUpdate"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .mount(&server)
            .await;
        let out = reconcile(&core, std::slice::from_ref(&id)).await.unwrap();
        assert!(matches!(&out[&id], Ok(Outcome::Done(_))));
        let sent = batches(&server).await;
        assert_eq!(sent.len(), 2, "add the columns, then write the row");
        let add: Value = serde_json::from_str(&sent[0]).unwrap();
        assert_eq!(add["requests"][0]["appendDimension"]["length"], 23, "Photo7…Photo20 and the 9 detail columns");
        assert_eq!(add["requests"][1]["updateCells"]["start"]["columnIndex"], 26);
        assert_eq!(add["requests"][1]["updateCells"]["rows"][0]["values"][0]["userEnteredValue"]["stringValue"], "Photo7");
        let row: Value = serde_json::from_str(&sent[1]).unwrap();
        let cells = &row["requests"][0]["appendCells"]["rows"][0]["values"];
        assert_eq!(cells[26]["userEnteredValue"]["stringValue"], "https://img.example/7.jpg", "photo 7 lands in Photo7");
        assert_eq!(cells[27]["userEnteredValue"]["stringValue"], "https://img.example/8.jpg");
        assert_eq!(cells[23]["userEnteredValue"]["stringValue"], "https://img.example/6.jpg", "Photo6 is where it was");
        assert_eq!(cells[46]["userEnteredValue"]["numberValue"], 8.0, "PhotoCount");
        assert!(cells[48]["userEnteredValue"]["stringValue"].as_str().is_some(), "PageLink");
    }
}
