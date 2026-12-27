//! Import (CSV, Excel, the connected Google Sheet) with a preview, and export (CSV, Excel,
//! JSON). Spreadsheet cells that start with = + - @ are prefixed with ' on export so a
//! spreadsheet app never runs them as formulas.

use crate::audit::{self, Actor};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::vehicles::{self, Filter, Input, Vehicle};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn csv_err(e: csv::Error) -> AppError {
    AppError::Other(format!("CSV error: {e}"))
}

/// Neutralize spreadsheet formula injection.
pub fn cell(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() }
}

const COLUMNS: &[(&str, &str)] = &[
    ("id", "Vehicle ID"),
    ("stock_number", "Stock Number"),
    ("vin", "VIN"),
    ("year", "Year"),
    ("make", "Make"),
    ("model", "Model"),
    ("trim", "Trim"),
    ("body_style", "Body Style"),
    ("vehicle_type", "Vehicle Type"),
    ("mileage", "Mileage"),
    ("asking_price", "Asking Price"),
    ("exterior_color", "Exterior Color"),
    ("interior_color", "Interior Color"),
    ("engine", "Engine"),
    ("transmission", "Transmission"),
    ("drivetrain", "Drivetrain"),
    ("fuel_type", "Fuel Type"),
    ("doors", "Doors"),
    ("condition", "Condition"),
    ("status", "Status"),
    ("published", "Published"),
    ("web_state", "Website"),
    ("days_in_inventory", "Days In Inventory"),
    ("photo_count", "Photos"),
    ("buyers_guide", "Buyers Guide"),
    ("listing_title", "Listing Title"),
    ("description", "Description"),
    ("in_stock_since", "In Stock Since"),
    ("sold_at", "Sold At"),
    ("updated_at", "Last Updated"),
];

const COST_COLUMNS: &[(&str, &str)] = &[
    ("purchase_price", "Purchase Price"),
    ("recon_cost", "Reconditioning"),
    ("other_expenses", "Other Expenses"),
    ("total_investment", "Total Investment"),
    ("sold_price", "Sold Price"),
    ("estimated_gross", "Estimated Gross"),
    ("notes", "Internal Notes"),
];

fn all(conn: &Connection, f: &Filter, ids: Option<&[String]>) -> AppResult<Vec<Vehicle>> {
    match ids {
        Some(ids) => ids.iter().map(|id| vehicles::get(conn, id)).collect(),
        None => Ok(vehicles::list(conn, &Filter { page: Some(1), per_page: Some(500), ..f.clone() })?.items),
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => {
            if *b {
                "yes".into()
            } else {
                "no".into()
            }
        }
        other => other.to_string(),
    }
}

/// Export vehicles. `costs` adds the private cost columns (only for people allowed to see them).
pub fn export(
    conn: &Connection,
    f: &Filter,
    ids: Option<&[String]>,
    format: &str,
    costs: bool,
) -> AppResult<(Vec<u8>, &'static str, &'static str)> {
    let list = all(conn, f, ids)?;
    let mut cols: Vec<(&str, &str)> = COLUMNS.to_vec();
    if costs {
        cols.extend_from_slice(COST_COLUMNS);
    }
    let rows: Vec<Value> = list
        .iter()
        .map(|v| serde_json::to_value(if costs { v.clone() } else { v.clone().without_costs() }).unwrap_or(Value::Null))
        .collect();
    match format {
        "json" => {
            let out: Vec<Value> =
                rows.iter().map(|r| Value::Object(cols.iter().map(|(k, _)| (k.to_string(), r[*k].clone())).collect())).collect();
            Ok((serde_json::to_vec_pretty(&json!({"exported_at": db::now(), "vehicles": out}))?, "application/json", "json"))
        }
        "xlsx" => {
            let mut wb = rust_xlsxwriter::Workbook::new();
            let ws = wb.add_worksheet();
            let bold = rust_xlsxwriter::Format::new().set_bold();
            let x = |e: rust_xlsxwriter::XlsxError| AppError::Other(format!("Excel export: {e}"));
            for (c, (_, label)) in cols.iter().enumerate() {
                ws.write_string_with_format(0, c as u16, *label, &bold).map_err(x)?;
            }
            for (r, row) in rows.iter().enumerate() {
                for (c, (k, _)) in cols.iter().enumerate() {
                    let (rr, cc) = (r as u32 + 1, c as u16);
                    match &row[*k] {
                        Value::Number(n) => {
                            ws.write_number(rr, cc, n.as_f64().unwrap_or_default()).map_err(x)?;
                        }
                        v => {
                            let t = text_of(v);
                            // Money stored as text is written as a number so it adds up in Excel.
                            match (
                                k.ends_with("price")
                                    || k.ends_with("cost")
                                    || k.ends_with("expenses")
                                    || k.ends_with("investment")
                                    || k.ends_with("gross"),
                                t.parse::<f64>(),
                            ) {
                                (true, Ok(n)) => ws.write_number(rr, cc, n).map_err(x)?,
                                _ => ws.write_string(rr, cc, cell(&t)).map_err(x)?,
                            };
                        }
                    }
                }
            }
            ws.autofit();
            Ok((wb.save_to_buffer().map_err(x)?, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"))
        }
        _ => {
            let mut w = csv::Writer::from_writer(Vec::new());
            w.write_record(cols.iter().map(|(_, l)| *l)).map_err(csv_err)?;
            for row in &rows {
                w.write_record(cols.iter().map(|(k, _)| cell(&text_of(&row[*k])))).map_err(csv_err)?;
            }
            Ok((w.into_inner().map_err(|e| AppError::Other(e.to_string()))?, "text/csv", "csv"))
        }
    }
}

// ---------------------------------------------------------------- import

/// Fields an import can fill, with header names recognized automatically.
pub const IMPORT_FIELDS: &[(&str, &[&str])] = &[
    ("stock_number", &["stocknumber", "stock", "stockno", "stockid"]),
    ("vin", &["vin", "vinnumber", "vehicleidentificationnumber"]),
    ("year", &["year", "modelyear"]),
    ("make", &["make", "manufacturer"]),
    ("model", &["model"]),
    ("trim", &["trim"]),
    ("body_style", &["bodystyle", "body", "bodytype"]),
    ("mileage", &["mileage", "miles", "odometer"]),
    ("asking_price", &["price", "askingprice", "saleprice"]),
    ("purchase_price", &["purchaseprice", "cost", "acv"]),
    ("exterior_color", &["exteriorcolor", "exterior", "color"]),
    ("interior_color", &["interiorcolor", "interior"]),
    ("engine", &["engine"]),
    ("transmission", &["transmission"]),
    ("drivetrain", &["drivetrain", "drivetype"]),
    ("fuel_type", &["fueltype", "fuel"]),
    ("doors", &["doors"]),
    ("listing_title", &["title", "vehicletitle", "listingtitle"]),
    ("description", &["description", "vehicledescription"]),
    ("features", &["features"]),
    ("status", &["status", "availability", "listingstatus"]),
    // Photo1…Photo20 too (see `auto_map`).
    ("photos", &["mainphoto", "gallery", "photos", "image", "imageurl"]),
];

/// Read a CSV or Excel file into a header row and data rows.
pub fn read_table(name: &str, bytes: &[u8]) -> AppResult<(Vec<String>, Vec<Vec<String>>)> {
    let lower = name.to_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        return crate::webpage::table(&String::from_utf8_lossy(bytes));
    }
    if lower.ends_with(".xlsx") || lower.ends_with(".xls") || lower.ends_with(".ods") {
        use calamine::{Reader, open_workbook_auto_from_rs};
        let mut wb = open_workbook_auto_from_rs(std::io::Cursor::new(bytes.to_vec()))
            .map_err(|e| AppError::msg(format!("That spreadsheet couldn't be read: {e}")))?;
        let first = wb.sheet_names().first().cloned().ok_or_else(|| AppError::msg("That workbook has no sheets."))?;
        let range = wb.worksheet_range(&first).map_err(|e| AppError::msg(format!("That sheet couldn't be read: {e}")))?;
        let mut rows = range.rows().map(|r| r.iter().map(|c| c.to_string().trim().to_string()).collect::<Vec<_>>());
        let headers = rows.next().unwrap_or_default();
        return Ok((headers, rows.collect()));
    }
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)).to_string();
    let mut r = csv::ReaderBuilder::new().flexible(true).from_reader(text.as_bytes());
    let headers = r.headers().map_err(csv_err)?.iter().map(|s| s.trim().to_string()).collect();
    let rows = r
        .records()
        .map(|x| x.map(|rec| rec.iter().map(|s| s.trim().to_string()).collect()))
        .collect::<Result<Vec<Vec<String>>, _>>()
        .map_err(csv_err)?;
    Ok((headers, rows))
}

/// Suggested mapping: header → field ("" = ignore).
pub fn auto_map(headers: &[String]) -> Vec<String> {
    headers
        .iter()
        .map(|h| {
            let n = crate::publish::norm(h);
            if n.strip_prefix("photo").and_then(|d| d.parse::<u32>().ok()).is_some_and(|d| (1..=20).contains(&d)) {
                return "photos".to_string();
            }
            IMPORT_FIELDS.iter().find(|(_, names)| names.contains(&n.as_str())).map(|(f, _)| f.to_string()).unwrap_or_default()
        })
        .collect()
}

#[derive(Serialize, Debug, Clone)]
pub struct ImportRow {
    pub line: usize,
    /// create, update, skip, error
    pub action: String,
    pub message: String,
    pub stock_number: String,
    pub vin: String,
    pub title: String,
    pub existing_id: Option<String>,
    #[serde(skip)]
    pub input: Input,
    #[serde(skip)]
    pub status: Option<String>,
    /// Photo addresses (https) to download.
    pub photos: Vec<String>,
    /// Photo file names (not addresses): the importer matches them to the files dropped with it.
    pub photo_files: Vec<String>,
}

#[derive(Deserialize, Debug, Default)]
pub struct ImportOptions {
    /// header index → field
    pub mapping: Vec<String>,
    /// What to do with rows whose VIN or stock number is already in inventory: skip or update.
    #[serde(default)]
    pub duplicates: String,
    #[serde(default)]
    pub import_costs: bool,
    /// Fill in a new vehicle's details from its VIN when the file only gives the VIN.
    #[serde(default)]
    pub decode: bool,
}

fn opt_num(s: &str) -> Option<i64> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    t.parse::<f64>().ok().map(|f| f.round() as i64)
}

/// Validate every row and say what importing it would do. Nothing is saved.
pub fn preview(conn: &Connection, headers: &[String], rows: &[Vec<String>], o: &ImportOptions) -> AppResult<Vec<ImportRow>> {
    if o.mapping.len() != headers.len() {
        return Err(AppError::msg("The column choices don't match the file. Upload it again."));
    }
    let mut seen_vins: Vec<String> = vec![];
    let mut out = vec![];
    for (n, row) in rows.iter().enumerate() {
        if row.iter().all(|c| c.is_empty()) {
            continue;
        }
        let mut i = Input::default();
        let mut photos = vec![];
        let mut photo_files: Vec<String> = vec![];
        let mut status = None;
        for (col, field) in o.mapping.iter().enumerate() {
            let v = row.get(col).map(String::as_str).unwrap_or("").trim();
            if v.is_empty() {
                continue;
            }
            match field.as_str() {
                "stock_number" => i.stock_number = Some(v.into()),
                "vin" => i.vin = Some(v.into()),
                "year" => i.year = Some(opt_num(v)),
                "make" => i.make = Some(v.into()),
                "model" => i.model = Some(v.into()),
                "trim" => i.trim = Some(v.into()),
                "body_style" => i.body_style = Some(v.into()),
                "mileage" => i.mileage = Some(opt_num(v)),
                "asking_price" => i.asking_price = Some(Some(v.into())),
                "purchase_price" if o.import_costs => i.purchase_price = Some(Some(v.into())),
                "exterior_color" => i.exterior_color = Some(v.into()),
                "interior_color" => i.interior_color = Some(v.into()),
                "engine" => i.engine = Some(v.into()),
                "transmission" => i.transmission = Some(v.into()),
                "drivetrain" => i.drivetrain = Some(v.into()),
                "fuel_type" => i.fuel_type = Some(v.into()),
                "doors" => i.doors = Some(opt_num(v)),
                "listing_title" => i.listing_title = Some(v.into()),
                "description" => i.description = Some(v.into()),
                "features" => {
                    i.features = Some(v.split([',', ';', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                }
                "status" => status = Some(v.to_lowercase()),
                "photos" => {
                    let u = v.trim_start_matches("=IMAGE(\"").trim_end_matches("\")").trim_end_matches('"');
                    for line in u.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        if line.contains("://") {
                            // Addresses may contain commas (image services put sizes in them).
                            for url in line.split_whitespace().filter(|u| u.starts_with("https://")) {
                                if !photos.contains(&url.to_string()) {
                                    photos.push(url.to_string());
                                }
                            }
                        } else {
                            // File names; only the last part matters ("photos/front.jpg").
                            for f in line.split([',', ';']).map(str::trim).filter(|f| !f.is_empty()) {
                                photo_files.push(f.rsplit(['/', '\\']).next().unwrap_or(f).to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let vin = crate::vin::normalize(i.vin.as_deref().unwrap_or(""));
        let stock = i.stock_number.clone().unwrap_or_default().trim().to_uppercase();
        let title = vehicles::title_of(
            i.year.flatten(),
            i.make.as_deref().unwrap_or(""),
            i.model.as_deref().unwrap_or(""),
            i.trim.as_deref().unwrap_or(""),
        );
        let mut r = ImportRow {
            line: n + 2,
            action: "create".into(),
            message: String::new(),
            stock_number: stock.clone(),
            vin: vin.clone(),
            title,
            existing_id: None,
            input: i.clone(),
            status: status.clone(),
            photos,
            photo_files,
        };
        let mut problems = vec![];
        if !vin.is_empty() {
            if let crate::vin::VinCheck::Invalid { reason } = crate::vin::check(&vin) {
                problems.push(reason);
            }
            if seen_vins.contains(&vin) {
                problems.push("This VIN appears earlier in the file.".into());
            }
            seen_vins.push(vin.clone());
        }
        if vin.is_empty() && i.make.is_none() && stock.is_empty() {
            problems.push("No VIN, stock number or make.".into());
        }
        if let Some(Some(p)) = &i.asking_price
            && p.trim().replace(['$', ','], "").parse::<f64>().is_err()
        {
            problems.push(format!("Price “{p}” isn't a number."));
        }
        if !problems.is_empty() {
            r.action = "error".into();
            r.message = problems.join(" ");
            out.push(r);
            continue;
        }
        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM vehicles WHERE deleted_at IS NULL AND ((?1 <> '' AND vin = ?1 AND status <> 'sold') OR (?2 <> '' AND stock_number = ?2 COLLATE NOCASE)) LIMIT 1",
                rusqlite::params![vin, stock],
                |r| r.get(0),
            )
            .ok();
        if let Some(id) = existing {
            r.existing_id = Some(id);
            if o.duplicates == "update" {
                r.action = "update".into();
                r.message = "Matches a vehicle already in inventory; it will be updated.".into();
            } else {
                r.action = "skip".into();
                r.message = "Already in inventory (same VIN or stock number).".into();
            }
        } else if o.decode && !vin.is_empty() && i.make.is_none() {
            r.message = "The year, make and model are filled in from the VIN after importing.".into();
        }
        out.push(r);
    }
    Ok(out)
}

#[derive(Debug, Default)]
pub struct Imported {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    /// (file line, vehicle id) for every saved row.
    pub vehicles: Vec<(usize, String)>,
    /// Photo addresses to download, per vehicle.
    pub photo_urls: Vec<(String, Vec<String>)>,
    /// New vehicles with a VIN but no make: (vehicle id, VIN), for the VIN decoder.
    pub to_decode: Vec<(String, String)>,
}

/// Save previewed rows in one transaction.
pub fn commit(conn: &Connection, who: &Actor, rows: &[ImportRow]) -> AppResult<Imported> {
    let mut out = Imported::default();
    for r in rows {
        let id = match r.action.as_str() {
            "create" => {
                out.created += 1;
                let v = vehicles::create(conn, who, &r.input).map_err(|e| AppError::msg(format!("Line {}: {e}", r.line)))?;
                if !v.vin.is_empty() && v.make.is_empty() {
                    out.to_decode.push((v.id.clone(), v.vin.clone()));
                }
                v.id
            }
            "update" => {
                out.updated += 1;
                let id = r.existing_id.clone().unwrap_or_default();
                vehicles::update(conn, who, &id, &Input { stock_number: None, ..r.input.clone() })
                    .map_err(|e| AppError::msg(format!("Line {}: {e}", r.line)))?;
                id
            }
            _ => {
                out.skipped += 1;
                continue;
            }
        };
        out.vehicles.push((r.line, id.clone()));
        // "Available" in the old sheet → on the lot here, but not published until reviewed.
        if let Some(st) = r.status.as_deref()
            && ["available", "reserved", "sold"].contains(&st)
        {
            vehicles::set_status(conn, who, &id, st, "Imported", None)?;
        }
        if !r.photos.is_empty() {
            out.photo_urls.push((id, r.photos.clone()));
        }
    }
    let (c, u, s) = (out.created, out.updated, out.skipped);
    audit::record(conn, who, "import", None, &format!("Imported inventory: {c} added, {u} updated, {s} skipped"), None, None)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_injection_is_neutralized() {
        assert_eq!(cell("=HYPERLINK(\"x\")"), "'=HYPERLINK(\"x\")");
        assert_eq!(cell("-5"), "'-5");
        assert_eq!(cell("Honda"), "Honda");
    }

    #[test]
    fn photo_cells_keep_addresses_whole_and_list_file_names() {
        let conn = db::open_memory().unwrap();
        let h = vec!["VIN".to_string(), "Photos".to_string()];
        let cell = "https://res.cloudinary.com/x/image/upload/w_400,h_300/car.jpg http://insecure/a.jpg\nfront.jpg, pics/back.jpg";
        let rows = vec![vec!["1HGCM82633A004352".to_string(), cell.to_string()]];
        let p = preview(&conn, &h, &rows, &ImportOptions { mapping: auto_map(&h), ..Default::default() }).unwrap();
        assert_eq!(p[0].photos, vec!["https://res.cloudinary.com/x/image/upload/w_400,h_300/car.jpg"]);
        assert_eq!(p[0].photo_files, vec!["front.jpg", "back.jpg"]);
    }

    #[test]
    fn template_csv_imports() {
        let conn = db::open_memory().unwrap();
        let (h, rows) = read_table("t.csv", crate::publish::TEMPLATE_CSV.as_bytes()).unwrap();
        let mapping = auto_map(&h);
        assert_eq!(mapping[1], "vin");
        assert_eq!(mapping[18], "photos");
        assert_eq!(mapping[25], "", "ImagePreview isn't imported separately");
        let p = preview(&conn, &h, &rows, &ImportOptions { mapping: mapping.clone(), ..Default::default() }).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].action, "create", "{:?}", p[0].message);
        let c = commit(&conn, &Actor::system(), &p).unwrap().created;
        assert_eq!(c, 1);
        let again = preview(&conn, &h, &rows, &ImportOptions { mapping, ..Default::default() }).unwrap();
        assert_eq!(again[0].action, "skip", "duplicates detected");
        let v = vehicles::list(&conn, &Filter::default()).unwrap().items.remove(0);
        assert_eq!((v.status.as_str(), v.published, v.mileage), ("draft", false, Some(182000)));
    }

    #[test]
    fn bad_rows_are_reported() {
        let conn = db::open_memory().unwrap();
        let csv = "VIN,Price\n1HGCM82633A00435O,10\n1HGCM82633A004352,abc\n";
        let (h, rows) = read_table("x.csv", csv.as_bytes()).unwrap();
        let p = preview(&conn, &h, &rows, &ImportOptions { mapping: auto_map(&h), ..Default::default() }).unwrap();
        assert!(p.iter().all(|r| r.action == "error"), "{p:?}");
    }

    #[test]
    fn exports_hide_costs_unless_allowed() {
        let conn = db::open_memory().unwrap();
        vehicles::create(
            &conn,
            &Actor::system(),
            &Input { make: Some("=cmd".into()), purchase_price: Some(Some("2517731".into())), ..Default::default() },
        )
        .unwrap();
        let (b, _, _) = export(&conn, &Filter::default(), None, "csv", false).unwrap();
        let t = String::from_utf8(b).unwrap();
        assert!(!t.contains("2517731") && t.contains("'=cmd"));
        let (b, _, _) = export(&conn, &Filter::default(), None, "csv", true).unwrap();
        assert!(String::from_utf8(b).unwrap().contains("2517731"));
        let (x, _, _) = export(&conn, &Filter::default(), None, "xlsx", true).unwrap();
        assert!(x.starts_with(b"PK"));
        let (j, _, _) = export(&conn, &Filter::default(), None, "json", false).unwrap();
        assert!(serde_json::from_slice::<Value>(&j).unwrap()["vehicles"][0]["purchase_price"].is_null());
    }
}
