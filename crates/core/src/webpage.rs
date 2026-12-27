//! Vehicles from a web page (an inventory or auction listing page), as rows for the importer.
//!
//! Most listing pages describe their cars for search engines in JSON-LD (schema.org `Car` /
//! `Vehicle`); those give the details and photos. Pages without it still name each VIN somewhere
//! (often `data-vin="…"`), so every VIN with a correct check digit becomes a row the importer can
//! fill in from the VIN. Pages that draw their cars with JavaScript have neither until a browser
//! runs them: saving the page from the browser gives the drawn copy.

use crate::error::{AppError, AppResult};
use serde_json::Value;

const HEADERS: &[&str] = &[
    "VIN",
    "Year",
    "Make",
    "Model",
    "Trim",
    "Price",
    "Mileage",
    "ExteriorColor",
    "InteriorColor",
    "BodyStyle",
    "Transmission",
    "Drivetrain",
    "FuelType",
    "Description",
    "Photos",
];

pub const NOTHING_FOUND: &str = "No vehicles found on that page. If the page loads its cars as you scroll, open it in your browser, \
     save it (Ctrl+S, “Webpage, Complete”) and drop the saved .html file here.";

/// A schema.org value as text: names of things, values of quantities, first of a list.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => a.first().map(text).unwrap_or_default(),
        Value::Object(o) => {
            ["name", "value", "@value", "price"].iter().filter_map(|k| o.get(*k)).map(text).find(|s| !s.is_empty()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// "https://schema.org/FourWheelDriveConfiguration" → "FourWheelDriveConfiguration".
fn term(v: &Value) -> String {
    let t = text(v);
    if t.starts_with("http") { t.rsplit('/').next().unwrap_or_default().to_string() } else { t }
}

fn images(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.starts_with("https://") => {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        Value::Array(a) => a.iter().for_each(|x| images(x, out)),
        Value::Object(o) => ["url", "contentUrl"].iter().filter_map(|k| o.get(*k)).for_each(|x| images(x, out)),
        _ => {}
    }
}

fn is_vehicle(o: &serde_json::Map<String, Value>) -> bool {
    let types: Vec<String> = match o.get("@type") {
        Some(Value::Array(a)) => a.iter().map(text).collect(),
        Some(t) => vec![text(t)],
        None => vec![],
    };
    o.contains_key("vehicleIdentificationNumber") || types.iter().any(|t| ["Car", "Vehicle", "Motorcycle"].contains(&t.as_str()))
}

fn walk(v: &Value, out: &mut Vec<Vec<String>>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        Value::Object(o) if is_vehicle(o) => {
            let g = |k: &str| o.get(k).map(text).unwrap_or_default();
            let year: String = ["vehicleModelDate", "modelDate", "productionDate"]
                .iter()
                .map(|k| g(k))
                .find(|s| !s.is_empty())
                .unwrap_or_default()
                .chars()
                .take(4)
                .collect();
            let offers = o.get("offers").map(|x| if let Value::Array(a) = x { a.first().cloned().unwrap_or_default() } else { x.clone() });
            let price = offers
                .map(|x| {
                    ["price", "lowPrice", "priceSpecification"]
                        .iter()
                        .filter_map(|k| x.get(*k))
                        .map(text)
                        .find(|s| !s.is_empty())
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let mut photos = vec![];
            if let Some(i) = o.get("image") {
                images(i, &mut photos);
            }
            let row = vec![
                crate::vin::normalize(&g("vehicleIdentificationNumber")),
                year,
                [g("brand"), g("manufacturer")].into_iter().find(|s| !s.is_empty()).unwrap_or_default(),
                g("model"),
                g("vehicleConfiguration"),
                price,
                g("mileageFromOdometer"),
                g("color"),
                g("vehicleInteriorColor"),
                g("bodyType"),
                o.get("vehicleTransmission").map(term).unwrap_or_default(),
                o.get("driveWheelConfiguration").map(term).unwrap_or_default(),
                o.get("fuelType").map(term).unwrap_or_default(),
                g("description"),
                photos.join("\n"),
            ];
            let dup = out.iter().any(|r| (!row[0].is_empty() && r[0] == row[0]) || (row[0].is_empty() && r == &row));
            if (!row[0].is_empty() || !row[2].is_empty()) && !dup {
                out.push(row);
            }
        }
        Value::Object(o) => o.values().for_each(|x| walk(x, out)),
        _ => {}
    }
}

/// The page's vehicles as a header row and data rows (header names the importer recognizes).
pub fn table(html: &str) -> AppResult<(Vec<String>, Vec<Vec<String>>)> {
    let mut rows = vec![];
    let ld = regex::Regex::new(r#"(?is)<script[^>]*application/ld\+json[^>]*>(.*?)</script>"#).expect("valid regex");
    for m in ld.captures_iter(html) {
        if let Ok(v) = serde_json::from_str::<Value>(m[1].trim()) {
            walk(&v, &mut rows);
        }
    }
    if rows.is_empty() {
        let vins = regex::Regex::new(r"\b[A-HJ-NPR-Z0-9]{17}\b").expect("valid regex");
        for m in vins.find_iter(html) {
            let vin = m.as_str().to_string();
            if matches!(crate::vin::check(&vin), crate::vin::VinCheck::Valid { .. }) && !rows.iter().any(|r: &Vec<String>| r[0] == vin) {
                let mut row = vec![String::new(); HEADERS.len()];
                row[0] = vin;
                rows.push(row);
            }
        }
    }
    if rows.is_empty() {
        return Err(AppError::msg(NOTHING_FOUND));
    }
    Ok((HEADERS.iter().map(|h| h.to_string()).collect(), rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_json_ld_vehicles() {
        let html = r#"<html><head><script type="application/ld+json">{"@context":"https://schema.org","@type":"ItemList","itemListElement":[
            {"@type":"ListItem","position":1,"item":{"@type":["Product","Car"],"name":"2019 Honda Civic LX","vehicleIdentificationNumber":"2hgfc2f59kh000000",
             "vehicleModelDate":"2019","brand":{"@type":"Brand","name":"Honda"},"model":"Civic","vehicleConfiguration":"LX",
             "mileageFromOdometer":{"@type":"QuantitativeValue","value":45120,"unitCode":"SMI"},"color":"Blue",
             "driveWheelConfiguration":"https://schema.org/FrontWheelDriveConfiguration",
             "offers":{"@type":"Offer","price":"15995.00","priceCurrency":"USD"},
             "image":["https://img.example.com/a.jpg",{"@type":"ImageObject","url":"https://img.example.com/b.jpg"},"http://insecure/c.jpg"]}},
            {"@type":"ListItem","position":2,"item":{"@type":"Car","brand":"Ford","model":"F-150","modelDate":"2018-01-01","offers":[{"price":28500}]}}
        ]}</script></head><body>no VINs here 1HGCM82633A004352</body></html>"#;
        let (h, rows) = table(html).unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        let get = |r: &Vec<String>, k: &str| r[h.iter().position(|x| x == k).unwrap()].clone();
        assert_eq!(get(&rows[0], "VIN"), "2HGFC2F59KH000000");
        assert_eq!((get(&rows[0], "Year"), get(&rows[0], "Make"), get(&rows[0], "Trim")), ("2019".into(), "Honda".into(), "LX".into()));
        assert_eq!((get(&rows[0], "Price"), get(&rows[0], "Mileage")), ("15995.00".into(), "45120".into()));
        assert_eq!(get(&rows[0], "Drivetrain"), "FrontWheelDriveConfiguration");
        assert_eq!(get(&rows[0], "Photos"), "https://img.example.com/a.jpg\nhttps://img.example.com/b.jpg", "https only");
        assert_eq!((get(&rows[1], "Make"), get(&rows[1], "Year"), get(&rows[1], "Price")), ("Ford".into(), "2018".into(), "28500".into()));
        // The importer recognizes every column.
        assert!(crate::export::auto_map(&h).iter().all(|f| !f.is_empty()), "{:?}", crate::export::auto_map(&h));
    }

    #[test]
    fn falls_back_to_vins_with_a_good_check_digit() {
        let html = r#"<div data-vin="1HGCM82633A004352">Accord</div><a href="/v/1HGCM82633A004352">again</a>
            <span>1HGCM82633A004353</span><i class="ABCDEFGHJKLMNPRST"></i>"#;
        let (_, rows) = table(html).unwrap();
        assert_eq!(rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(), vec!["1HGCM82633A004352"]);
        assert_eq!(table("<html>nothing</html>").unwrap_err().to_string(), NOTHING_FOUND);
    }

    /// RUSTSEC-2026-0650: this used to overflow the stack, which ends the whole program.
    #[test]
    fn hostile_nesting_is_survived() {
        let mut nested = "1".to_string();
        for _ in 0..400 {
            let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120)).replace('\\', "\\u005c").replace('"', "\\u0022");
            nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        assert!(table(&format!("<script type=\"application/ld+json\">{nested}</script>")).is_err());
    }
}
