//! FTC Used Car Buyers Guide (16 CFR 455), English and Spanish, from the official FTC
//! fillable PDFs bundled in templates/. The guide is filled by drawing the values onto the
//! official pages (and removing the form fields), so it prints the same in every viewer.
//!
//! Warranty terms are never assumed: each guide needs the employee to confirm the terms for
//! that vehicle. The app fills the federal form; it doesn't decide what a sale must disclose.

use crate::audit::{self, Actor};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::settings;
use crate::state::Core;
use crate::vehicles::Vehicle;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORM: &str = "ftc_buyers_guide";

/// The official forms bundled with the app (FTC, November 2016 revision).
pub const BUNDLED: &[(&str, &str, &[u8])] = &[
    (
        "en",
        "https://www.ftc.gov/system/files/documents/plain-language/cfr_buyers_guides_english.pdf",
        include_bytes!("../../../templates/ftc-buyers-guide-en.pdf"),
    ),
    (
        "es",
        "https://www.ftc.gov/system/files/documents/plain-language/cfr_buyers_guides_spanish_form.pdf",
        include_bytes!("../../../templates/ftc-buyers-guide-es.pdf"),
    ),
];

fn sha(b: &[u8]) -> String {
    crate::auth::hex(&Sha256::digest(b))
}

fn pdf_err(e: lopdf::Error) -> AppError {
    AppError::Other(format!("PDF error: {e}"))
}

/// Make sure each bundled form is on disk and registered. Runs at startup.
pub fn ensure_templates(core: &Core) -> AppResult<()> {
    for (lang, url, bytes) in BUNDLED {
        let hash = sha(bytes);
        let file = format!("templates/{FORM}-{lang}-{}.pdf", &hash[..12]);
        let path = core.paths.inside(&file)?;
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap_or(&core.paths.root))?;
            std::fs::write(&path, bytes)?;
        }
        core.tx(|c| {
            if !db::exists(c, "SELECT 1 FROM document_templates WHERE form = ?1 AND language = ?2", params![FORM, lang])? {
                c.execute(
                    "INSERT INTO document_templates (id, form, language, version, source_url, sha256, file, status, approved_at, created_at) VALUES (?1, ?2, ?3, '2016-11', ?4, ?5, ?6, 'approved', ?7, ?7)",
                    params![db::new_id(), FORM, lang, url, hash, file, db::now()],
                )?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[derive(Serialize, Debug, Clone)]
pub struct Template {
    pub id: String,
    pub language: String,
    pub version: String,
    pub source_url: String,
    pub sha256: String,
    pub status: String,
    pub approved_at: Option<String>,
    pub created_at: String,
}

pub fn templates(conn: &Connection) -> AppResult<Vec<Template>> {
    let mut st = conn.prepare("SELECT id, language, version, source_url, sha256, status, approved_at, created_at FROM document_templates WHERE form = ?1 ORDER BY language, created_at DESC")?;
    let rows = st.query_map([FORM], |r| {
        Ok(Template {
            id: r.get(0)?,
            language: r.get(1)?,
            version: r.get(2)?,
            source_url: r.get(3)?,
            sha256: r.get(4)?,
            status: r.get(5)?,
            approved_at: r.get(6)?,
            created_at: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn approved(conn: &Connection, lang: &str) -> AppResult<(String, String)> {
    conn.query_row(
        "SELECT id, file FROM document_templates WHERE form = ?1 AND language = ?2 AND status = 'approved'",
        params![FORM, lang],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or_else(|| AppError::msg("No approved Buyer's Guide template for that language."))
}

/// Download the FTC's current file. A changed file is saved as "pending" for an administrator
/// to review and approve; it's never used before that.
pub async fn check_for_update(core: &Core) -> AppResult<Vec<String>> {
    let mut notes = vec![];
    for (lang, url, _) in BUNDLED {
        let reply = core.http.send(url, crate::http::Body::None, crate::http::Auth::None, None, "download").await?;
        if reply.status != 200 || !reply.body.starts_with(b"%PDF") {
            notes.push(format!("{lang}: the FTC address didn't return a PDF (HTTP {}). Check ftc.gov/usedcars.", reply.status));
            continue;
        }
        let hash = sha(&reply.body);
        let known = core.read(|c| {
            db::exists(c, "SELECT 1 FROM document_templates WHERE form = ?1 AND language = ?2 AND sha256 = ?3", params![FORM, lang, hash])
        })?;
        if known {
            notes.push(format!("{lang}: up to date."));
            continue;
        }
        load(&reply.body).and_then(|d| layout(&d).map(|_| ())).map_err(|e| {
            AppError::msg(format!("{lang}: the FTC's new file has a layout this version can't fill ({e}). Keep using the current form."))
        })?;
        let file = format!("templates/{FORM}-{lang}-{}.pdf", &hash[..12]);
        std::fs::write(core.paths.inside(&file)?, &reply.body)?;
        core.tx(|c| {
            c.execute(
                "INSERT INTO document_templates (id, form, language, version, source_url, sha256, file, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?4)",
                params![db::new_id(), FORM, lang, db::now(), url, hash, file],
            )?;
            Ok(())
        })?;
        notes.push(format!("{lang}: a changed form was downloaded and is waiting for approval."));
    }
    Ok(notes)
}

pub fn approve_template(conn: &Connection, who: &Actor, id: &str) -> AppResult<()> {
    let lang: String = conn
        .query_row("SELECT language FROM document_templates WHERE id = ?1 AND status = 'pending'", [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| AppError::not_found("That pending template"))?;
    conn.execute(
        "UPDATE document_templates SET status = 'retired' WHERE form = ?1 AND language = ?2 AND status = 'approved'",
        params![FORM, lang],
    )?;
    conn.execute(
        "UPDATE document_templates SET status = 'approved', approved_by = ?1, approved_at = ?2 WHERE id = ?3",
        params![who.user_id, db::now(), id],
    )?;
    audit::record(conn, who, "documents.template_approve", None, &format!("Approved a new Buyer's Guide template ({lang})"), None, None)
}

// ---------------------------------------------------------------- terms

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Coverage {
    pub system: String,
    pub duration: String,
}

/// What the employee confirmed for this vehicle.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Terms {
    pub language: String,
    /// Which official version: "as_is" (no implied warranties) or "implied" (implied
    /// warranties only).
    pub version: String,
    /// "none" (the version's own box), "full" or "limited" dealer warranty.
    pub dealer_warranty: String,
    pub labor_percent: Option<u8>,
    pub parts_percent: Option<u8>,
    pub coverage: Vec<Coverage>,
    pub manufacturer_warranty: bool,
    pub manufacturer_used_warranty: bool,
    pub other_used_warranty: bool,
    pub service_contract: bool,
    /// The employee ticked "I confirm these warranty terms are correct for this vehicle".
    pub confirmed: bool,
}

pub const MAX_COVERAGE_ROWS: usize = 4;

impl Terms {
    pub fn validate(&self) -> AppResult<()> {
        if !["en", "es"].contains(&self.language.as_str()) {
            return Err(AppError::invalid("language", "Choose English or Spanish."));
        }
        if !["as_is", "implied"].contains(&self.version.as_str()) {
            return Err(AppError::invalid("version", "Choose “As Is - No Dealer Warranty” or “Implied Warranties Only”."));
        }
        match self.dealer_warranty.as_str() {
            "none" => {
                if self.labor_percent.is_some() || self.parts_percent.is_some() || !self.coverage.iter().all(|c| c.system.trim().is_empty())
                {
                    return Err(AppError::invalid("dealer_warranty", "Covered systems and percentages are only for a dealer warranty."));
                }
            }
            "full" | "limited" => {
                if self.coverage.iter().all(|c| c.system.trim().is_empty()) {
                    return Err(AppError::invalid("coverage", "List the systems the dealer warranty covers, with the duration of each."));
                }
                if self.coverage.iter().any(|c| !c.system.trim().is_empty() && c.duration.trim().is_empty()) {
                    return Err(AppError::invalid("coverage", "Give a duration for every covered system."));
                }
            }
            _ => return Err(AppError::invalid("dealer_warranty", "Choose whether the dealer gives a warranty.")),
        }
        if self.dealer_warranty == "limited" {
            for (p, f) in [(self.labor_percent, "labor_percent"), (self.parts_percent, "parts_percent")] {
                if !matches!(p, Some(0..=100)) {
                    return Err(AppError::invalid(f, "Enter the percentages of labor and parts the dealer pays (0–100)."));
                }
            }
        } else if self.labor_percent.is_some() || self.parts_percent.is_some() {
            return Err(AppError::invalid("labor_percent", "Percentages are only for a limited warranty."));
        }
        if self.coverage.len() > MAX_COVERAGE_ROWS {
            return Err(AppError::invalid("coverage", format!("The form has room for {MAX_COVERAGE_ROWS} covered systems.")));
        }
        if !self.confirmed {
            return Err(AppError::invalid("confirmed", "Confirm the warranty terms are correct for this vehicle."));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- PDF

struct Widget {
    /// e.g. "BG-AsIs[0].VIN[0]" (without "topmostSubform[0].")
    name: String,
    rect: [f32; 4],
    button: bool,
}

struct Layout {
    /// page number → (section, widgets); section is BG-AsIs, BG-Implied or BG-Back.
    pages: Vec<(u32, ObjectId, String, Vec<Widget>)>,
}

fn load(bytes: &[u8]) -> AppResult<Document> {
    Document::load_mem(bytes).map_err(pdf_err)
}

fn deref<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    doc.dereference(o).ok().map(|(_, o)| o)
}

fn full_name(doc: &Document, d: &Dictionary) -> (String, bool) {
    let mut parts = vec![];
    let mut button = false;
    let mut cur = Some(d);
    let mut guard = 0;
    while let Some(x) = cur {
        if let Ok(Object::String(t, _)) = x.get(b"T") {
            parts.push(String::from_utf8_lossy(t).to_string());
        }
        if let Ok(Object::Name(n)) = x.get(b"FT") {
            button = n == b"Btn";
        }
        cur = x.get(b"Parent").ok().and_then(|p| deref(doc, p)).and_then(|o| o.as_dict().ok());
        guard += 1;
        if guard > 20 {
            break;
        }
    }
    parts.reverse();
    let name = parts.join(".");
    (name.strip_prefix("topmostSubform[0].").unwrap_or(&name).to_string(), button)
}

fn layout(doc: &Document) -> AppResult<Layout> {
    let mut pages = vec![];
    for (n, id) in doc.get_pages() {
        let mut widgets = vec![];
        for a in doc.get_page_annotations(id).unwrap_or_default() {
            if !matches!(a.get(b"Subtype"), Ok(Object::Name(s)) if s == b"Widget") {
                continue;
            }
            let (name, button) = full_name(doc, a);
            let rect: Vec<f32> = a
                .get(b"Rect")
                .ok()
                .and_then(|r| r.as_array().ok())
                .map(|r| r.iter().filter_map(|x| x.as_float().ok()).collect())
                .unwrap_or_default();
            if rect.len() == 4 && !name.is_empty() {
                widgets.push(Widget {
                    name,
                    rect: [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])],
                    button,
                });
            }
        }
        let section = widgets.first().and_then(|w| w.name.split('[').next()).unwrap_or("").to_string();
        pages.push((n, id, section, widgets));
    }
    for s in ["BG-AsIs", "BG-Implied", "BG-Back"] {
        if !pages.iter().any(|p| p.2 == s) {
            return Err(AppError::Other(format!("the form has no {s} page")));
        }
    }
    Ok(Layout { pages })
}

/// Helvetica widths (per 1000 em) for ASCII 32..=126; others use 556.
const HELV: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278,
    278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722,
    667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556,
    556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn text_width(s: &str, size: f32) -> f32 {
    s.chars().map(|c| if (' '..='~').contains(&c) { HELV[c as usize - 32] } else { 556 } as f32).sum::<f32>() * size / 1000.0
}

/// A PDF literal string in WinAnsi (Latin-1 for the characters Spanish needs).
fn pdf_string(s: &str) -> String {
    let mut out = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            '\u{a0}'..='\u{ff}' => out.push_str(&format!("\\{:03o}", c as u32)),
            '‘' | '’' => out.push('\''),
            '“' | '”' => out.push('"'),
            '–' | '—' => out.push('-'),
            _ => out.push('?'),
        }
    }
    out.push(')');
    out
}

fn draw_text(ops: &mut String, r: [f32; 4], value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    let (w, h) = (r[2] - r[0] - 4.0, r[3] - r[1]);
    let mut size = (h * 0.62).clamp(6.0, 11.0);
    while size > 5.0 && text_width(value, size) > w {
        size -= 0.25;
    }
    let y = r[1] + (h - size * 0.72) / 2.0;
    ops.push_str(&format!("BT /SACHelv {size:.2} Tf {:.2} {y:.2} Td {} Tj ET\n", r[0] + 2.0, pdf_string(value)));
}

fn draw_check(ops: &mut String, r: [f32; 4]) {
    let inset = (r[2] - r[0]).min(r[3] - r[1]) * 0.2;
    let (x0, y0, x1, y1) = (r[0] + inset, r[1] + inset, r[2] - inset, r[3] - inset);
    let lw = ((x1 - x0) * 0.16).max(0.8);
    ops.push_str(&format!("{lw:.2} w 1 J {x0:.2} {y0:.2} m {x1:.2} {y1:.2} l S {x0:.2} {y1:.2} m {x1:.2} {y0:.2} l S\n"));
}

/// Fill the official form: keep the chosen front page and the back page, draw the values,
/// remove the form fields (and the XFA layer, which some viewers would show instead).
pub fn fill(template: &[u8], v: &Vehicle, dealer: &settings::Dealership, t: &Terms) -> AppResult<Vec<u8>> {
    t.validate()?;
    let mut doc = load(template)?;
    let lay = layout(&doc)?;
    let front = if t.version == "as_is" { "BG-AsIs" } else { "BG-Implied" };
    let complaints = [dealer.complaints_contact.as_str(), dealer.complaints_phone.as_str(), dealer.complaints_email.as_str()]
        .iter()
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let address = [dealer.street.as_str(), dealer.city.as_str(), &format!("{} {}", dealer.state, dealer.zip)]
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let mut text: Vec<(String, String)> = vec![
        ("VehicleMake[0]".into(), v.make.clone()),
        ("Model[0]".into(), [v.model.as_str(), v.trim.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ")),
        ("Year[0]".into(), v.year.map(|y| y.to_string()).unwrap_or_default()),
        ("VIN[0]".into(), v.vin.clone()),
        ("DealerName[0]".into(), dealer.name.clone()),
        ("DealerAddress[0]".into(), address),
        ("DealerPhone[0]".into(), dealer.phone.clone()),
        ("DealerEmail[0]".into(), dealer.email.clone()),
        ("ComplaintContact[0]".into(), complaints),
    ];
    if t.dealer_warranty == "limited" {
        text.push(("Labor[0]".into(), t.labor_percent.map(|p| p.to_string()).unwrap_or_default()));
        text.push(("Parts[0]".into(), t.parts_percent.map(|p| p.to_string()).unwrap_or_default()));
    }
    for (i, c) in t.coverage.iter().enumerate() {
        text.push((format!("SystemsCovered{}[0]", i + 1), c.system.clone()));
        text.push((format!("Duration{}[0]", i + 1), c.duration.clone()));
    }
    // Check boxes: (field, which of its boxes top to bottom).
    let mut checks: Vec<(&str, usize)> = vec![("Warranty[0]", if t.dealer_warranty == "none" { 0 } else { 1 })];
    match t.dealer_warranty.as_str() {
        "full" => checks.push(("DealerWarranty[0]", 0)),
        "limited" => checks.push(("DealerWarranty[0]", 1)),
        _ => {}
    }
    for (on, i) in [(t.manufacturer_warranty, 0), (t.manufacturer_used_warranty, 1), (t.other_used_warranty, 2)] {
        if on {
            checks.push(("NonDealerWarranty[0]", i));
        }
    }
    if t.service_contract {
        checks.push(("ServiceContract[0]", 0));
    }

    let font = doc.add_object(Dictionary::from_iter([
        ("Type", Object::Name(b"Font".to_vec())),
        ("Subtype", Object::Name(b"Type1".to_vec())),
        ("BaseFont", Object::Name(b"Helvetica".to_vec())),
        ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
    ]));
    for (_, page_id, section, widgets) in &lay.pages {
        if section != front && section != "BG-Back" {
            continue;
        }
        let mut ops = String::from("Q q 0 g 0 G\n");
        let short = |w: &Widget| w.name.split_once('.').map(|(_, s)| s.to_string()).unwrap_or_default();
        for (field, value) in &text {
            if let Some(w) = widgets.iter().find(|w| !w.button && &short(w) == field) {
                draw_text(&mut ops, w.rect, value);
            }
        }
        for (field, idx) in &checks {
            let mut boxes: Vec<&Widget> = widgets.iter().filter(|w| w.button && short(w) == *field).collect();
            boxes.sort_by(|a, b| b.rect[1].total_cmp(&a.rect[1]));
            if let Some(w) = boxes.get(*idx) {
                draw_check(&mut ops, w.rect);
            }
        }
        ops.push_str("Q\n");
        // Wrap the original content in q … Q so our drawing starts from a clean state.
        let start = doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let mut contents: Vec<Object> = match doc.get_dictionary(*page_id).map_err(pdf_err)?.get(b"Contents") {
            Ok(Object::Reference(id)) => match doc.get_object(*id) {
                Ok(Object::Array(a)) => a.clone(),
                _ => vec![Object::Reference(*id)],
            },
            Ok(Object::Array(a)) => a.clone(),
            _ => vec![],
        };
        contents.insert(0, Object::Reference(start));
        let overlay = doc.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
        contents.push(Object::Reference(overlay));
        // Font resource (the resource dictionary or its Font entry may be shared references).
        let fonts_ref = match doc.get_or_create_resources(*page_id).map_err(pdf_err)?.as_dict_mut().map_err(pdf_err)?.get(b"Font") {
            Ok(Object::Reference(r)) => Some(*r),
            _ => None,
        };
        match fonts_ref {
            Some(r) => doc.get_dictionary_mut(r).map_err(pdf_err)?.set("SACHelv", Object::Reference(font)),
            None => {
                let res = doc.get_or_create_resources(*page_id).map_err(pdf_err)?.as_dict_mut().map_err(pdf_err)?;
                if !matches!(res.get(b"Font"), Ok(Object::Dictionary(_))) {
                    res.set("Font", Dictionary::new());
                }
                if let Ok(Object::Dictionary(f)) = res.get_mut(b"Font") {
                    f.set("SACHelv", Object::Reference(font));
                }
            }
        }
        // Keep links, drop form fields.
        let annots: Vec<Object> = match doc.get_dictionary(*page_id).map_err(pdf_err)?.get(b"Annots") {
            Ok(o) => deref(&doc, o).and_then(|o| o.as_array().ok()).cloned().unwrap_or_default(),
            Err(_) => vec![],
        };
        let keep: Vec<Object> = annots
            .into_iter()
            .filter(|a| {
                !deref(&doc, a)
                    .and_then(|o| o.as_dict().ok())
                    .is_some_and(|d| matches!(d.get(b"Subtype"), Ok(Object::Name(s)) if s == b"Widget"))
            })
            .collect();
        let page = doc.get_dictionary_mut(*page_id).map_err(pdf_err)?;
        page.set("Contents", contents);
        if keep.is_empty() {
            page.remove(b"Annots");
        } else {
            page.set("Annots", keep);
        }
    }
    let catalog = doc.catalog_mut().map_err(pdf_err)?;
    catalog.remove(b"AcroForm");
    catalog.remove(b"NeedsRendering");
    catalog.remove(b"Names");
    catalog.remove(b"OpenAction");
    // The English file is ordered As-Is, back, Implied; Spanish As-Is, Implied, back. Rebuild
    // the page list as front then back.
    let pick =
        |s: &str| lay.pages.iter().find(|p| p.2 == s).map(|p| p.1).ok_or_else(|| AppError::Other(format!("the form has no {s} page")));
    let kept = [pick(front)?, pick("BG-Back")?];
    let root = doc.catalog().map_err(pdf_err)?.get(b"Pages").and_then(Object::as_reference).map_err(pdf_err)?;
    for id in kept {
        // Keep anything the page inherited from an intermediate node.
        for key in [&b"MediaBox"[..], b"CropBox", b"Rotate"] {
            if doc.get_dictionary(id).map_err(pdf_err)?.has(key) {
                continue;
            }
            let mut parent = doc.get_dictionary(id).map_err(pdf_err)?.get(b"Parent").and_then(Object::as_reference).ok();
            while let Some(pid) = parent {
                let pd = doc.get_dictionary(pid).map_err(pdf_err)?;
                if let Ok(v) = pd.get(key) {
                    let v = v.clone();
                    doc.get_dictionary_mut(id).map_err(pdf_err)?.set(key, v);
                    break;
                }
                parent = pd.get(b"Parent").and_then(Object::as_reference).ok();
            }
        }
        doc.get_dictionary_mut(id).map_err(pdf_err)?.set("Parent", Object::Reference(root));
    }
    let pages = doc.get_dictionary_mut(root).map_err(pdf_err)?;
    pages.set("Kids", kept.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>());
    pages.set("Count", 2);
    doc.prune_objects();
    doc.compress();
    let mut out = vec![];
    doc.save_to(&mut out)?;
    Ok(out)
}

// ---------------------------------------------------------------- stored documents

#[derive(Serialize, Debug, Clone)]
pub struct Doc {
    pub id: String,
    pub vehicle_id: String,
    pub kind: String,
    pub language: String,
    pub version: i64,
    pub file_name: String,
    pub data: serde_json::Value,
    pub drive_file_id: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
}

pub fn list(conn: &Connection, vehicle_id: &str) -> AppResult<Vec<Doc>> {
    let mut st = conn.prepare(
        "SELECT d.id, d.vehicle_id, d.kind, d.language, d.version, d.file_name, d.data, d.drive_file_id, u.username, d.created_at
         FROM vehicle_documents d LEFT JOIN users u ON u.id = d.created_by WHERE d.vehicle_id = ?1 ORDER BY d.created_at DESC",
    )?;
    let rows = st.query_map([vehicle_id], |r| {
        Ok(Doc {
            id: r.get(0)?,
            vehicle_id: r.get(1)?,
            kind: r.get(2)?,
            language: r.get(3)?,
            version: r.get(4)?,
            file_name: r.get(5)?,
            data: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
            drive_file_id: r.get(7)?,
            created_by: r.get(8)?,
            created_at: r.get(9)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// (absolute path, file name, vehicle id) of a stored document.
pub fn file(core: &Core, id: &str) -> AppResult<(std::path::PathBuf, String, String)> {
    let (rel, name, vid): (String, String, String) = core
        .read(|c| {
            Ok(c.query_row("SELECT file, file_name, vehicle_id FROM vehicle_documents WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?)
        })?
        .ok_or_else(|| AppError::not_found("That document"))?;
    Ok((core.paths.inside(&rel)?, name, vid))
}

fn template_bytes(core: &Core, lang: &str) -> AppResult<(String, Vec<u8>)> {
    let (id, rel) = core.read(|c| approved(c, lang))?;
    Ok((id, std::fs::read(core.paths.inside(&rel)?)?))
}

/// Fill a guide without saving it (for the preview).
pub fn preview(core: &Core, vehicle_id: &str, t: &Terms) -> AppResult<Vec<u8>> {
    let (v, dealer) = core.read(|c| Ok((crate::vehicles::get(c, vehicle_id)?, settings::dealership(c)?)))?;
    let (_, tpl) = template_bytes(core, &t.language)?;
    fill(&tpl, &v, &dealer, t)
}

fn save(
    core: &Core,
    who: &Actor,
    vehicle_id: &str,
    kind: &str,
    lang: &str,
    ext: &str,
    bytes: &[u8],
    template_id: Option<&str>,
    data: &serde_json::Value,
) -> AppResult<Doc> {
    let v = core.read(|c| crate::vehicles::get(c, vehicle_id))?;
    let id = db::new_id();
    core.tx(|c| {
        let version: i64 = c.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM vehicle_documents WHERE vehicle_id = ?1 AND kind = ?2", params![vehicle_id, kind], |r| r.get(0))?;
        let label = if kind == "buyers_guide_signed" { "Buyers Guide SIGNED" } else { "Buyers Guide" };
        let file_name = format!("{} {label} {} v{version}.{ext}", if v.stock_number.is_empty() { &v.id[..8] } else { &v.stock_number }, lang.to_uppercase());
        let rel = format!("documents/{vehicle_id}/{id}.{ext}");
        let path = core.paths.inside(&rel)?;
        std::fs::create_dir_all(path.parent().unwrap_or(&core.paths.root))?;
        std::fs::write(&path, bytes)?;
        c.execute(
            "INSERT INTO vehicle_documents (id, vehicle_id, kind, language, version, file, file_name, sha256, template_id, data, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![id, vehicle_id, kind, lang, version, rel, file_name, sha(bytes), template_id, data.to_string(), who.user_id, db::now()],
        )?;
        audit::record(c, who, &format!("documents.{kind}"), Some(vehicle_id), &format!("{file_name} saved"), None, Some(data.clone()))?;
        crate::sync::enqueue(c, crate::sync::DOCUMENT, &id)?;
        Ok(())
    })?;
    core.sync_wake.notify_one();
    core.emit("vehicles", Some(vehicle_id));
    core.read(|c| list(c, vehicle_id))?.into_iter().find(|d| d.id == id).ok_or_else(|| AppError::not_found("That document"))
}

pub fn generate(core: &Core, who: &Actor, vehicle_id: &str, t: &Terms) -> AppResult<Doc> {
    let (v, dealer) = core.read(|c| Ok((crate::vehicles::get(c, vehicle_id)?, settings::dealership(c)?)))?;
    if v.vin.is_empty() || v.make.is_empty() {
        return Err(AppError::msg("Add the VIN and make before making the Buyer's Guide."));
    }
    if dealer.name.trim().is_empty() || dealer.street.trim().is_empty() {
        return Err(AppError::msg(
            "Add the dealership's name and address in Settings → Dealership first; they go on the back of the guide.",
        ));
    }
    let (tid, tpl) = template_bytes(core, &t.language)?;
    let pdf = fill(&tpl, &v, &dealer, t)?;
    save(core, who, vehicle_id, "buyers_guide", &t.language, "pdf", &pdf, Some(&tid), &serde_json::to_value(t)?)
}

/// Generate for many vehicles with the same confirmed terms. Each vehicle is reported.
pub fn batch(core: &Core, who: &Actor, ids: &[String], t: &Terms) -> Vec<(String, Result<Doc, String>)> {
    ids.iter().map(|id| (id.clone(), generate(core, who, id, t).map_err(|e| e.to_string()))).collect()
}

/// Store the signed copy (a scan or photo of the guide the buyer signed).
pub fn upload_signed(core: &Core, who: &Actor, vehicle_id: &str, name: &str, lang: &str, bytes: &[u8]) -> AppResult<Doc> {
    let lang = if lang == "es" { "es" } else { "en" };
    let ext = if bytes.starts_with(b"%PDF") {
        "pdf"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"\x89PNG") {
        "png"
    } else {
        return Err(AppError::msg(format!("“{name}” isn't a PDF, JPEG or PNG.")));
    };
    save(core, who, vehicle_id, "buyers_guide_signed", lang, ext, bytes, None, &serde_json::json!({"original_name": name}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms() -> Terms {
        Terms {
            language: "en".into(),
            version: "as_is".into(),
            dealer_warranty: "none".into(),
            manufacturer_warranty: true,
            confirmed: true,
            ..Default::default()
        }
    }

    fn vehicle() -> Vehicle {
        let conn = db::open_memory().unwrap();

        crate::vehicles::create(
            &conn,
            &Actor::system(),
            &crate::vehicles::Input {
                vin: Some("1HGCM82633A004352".into()),
                year: Some(Some(2003)),
                make: Some("Honda".into()),
                model: Some("Accord".into()),
                trim: Some("EX".into()),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn dealer() -> settings::Dealership {
        settings::Dealership {
            name: "Surratt Auto".into(),
            street: "1 Main St".into(),
            city: "Richmond".into(),
            state: "VA".into(),
            zip: "23220".into(),
            phone: "(804) 555-0100".into(),
            complaints_contact: "Sales Manager (Peña)".into(),
            ..Default::default()
        }
    }

    fn text_of(pdf: &[u8]) -> String {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.pdf");
        std::fs::write(&p, pdf).unwrap();
        let out = std::process::Command::new("pdftotext").args(["-enc", "UTF-8", "-layout"]).arg(&p).arg("-").output();
        match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
            _ => String::new(), // pdftotext not installed: structural checks only
        }
    }

    #[test]
    fn bundled_forms_have_the_expected_fields() {
        for (lang, _, bytes) in BUNDLED {
            let l = layout(&load(bytes).unwrap()).unwrap_or_else(|e| panic!("{lang}: {e}"));
            assert_eq!(l.pages.len(), 3, "{lang}");
            for p in &l.pages {
                if p.2 != "BG-Back" {
                    assert_eq!(
                        p.3.iter().filter(|w| w.name.ends_with("Warranty[0]") && w.button && w.name.contains(".Warranty")).count(),
                        2,
                        "{lang} {}",
                        p.2
                    );
                    assert_eq!(p.3.iter().filter(|w| w.name.ends_with("NonDealerWarranty[0]")).count(), 3);
                    assert!(p.3.iter().any(|w| w.name.ends_with(".SystemsCovered4[0]")));
                }
            }
        }
    }

    #[test]
    fn fills_as_is_guide() {
        let pdf = fill(BUNDLED[0].2, &vehicle(), &dealer(), &terms()).unwrap();
        let d = load(&pdf).unwrap();
        assert_eq!(d.get_pages().len(), 2, "front + back");
        assert!(d.catalog().unwrap().get(b"AcroForm").is_err(), "flattened");
        let t = text_of(&pdf);
        if !t.is_empty() {
            assert!(t.contains("1HGCM82633A004352") && t.contains("Accord EX") && t.contains("AS IS"), "{t}");
            assert!(t.contains("Peña"), "Latin-1 text survives");
            assert!(!t.contains("IMPLIED WARRANTIES ONLY"));
        }
    }

    #[test]
    fn fills_spanish_implied_with_limited_warranty() {
        let t = Terms {
            language: "es".into(),
            version: "implied".into(),
            dealer_warranty: "limited".into(),
            labor_percent: Some(50),
            parts_percent: Some(100),
            coverage: vec![Coverage { system: "Motor y transmisión".into(), duration: "30 días o 1,000 millas".into() }],
            service_contract: true,
            confirmed: true,
            ..Default::default()
        };
        let pdf = fill(BUNDLED[1].2, &vehicle(), &dealer(), &t).unwrap();
        // SAC_PDF_OUT=dir writes the filled guides for a visual check.
        if let Ok(dir) = std::env::var("SAC_PDF_OUT") {
            std::fs::write(format!("{dir}/es-implied-limited.pdf"), &pdf).unwrap();
            std::fs::write(format!("{dir}/en-as-is.pdf"), fill(BUNDLED[0].2, &vehicle(), &dealer(), &terms()).unwrap()).unwrap();
        }
        let text = text_of(&pdf);
        if !text.is_empty() {
            assert!(text.contains("Motor y transmisión") && text.contains("GUÍA DEL COMPRADOR"), "{text}");
        }
    }

    fn page_text(pdf: &[u8], page: u32) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.pdf");
        std::fs::write(&p, pdf).unwrap();
        let n = page.to_string();
        let o = std::process::Command::new("pdftotext")
            .args(["-enc", "UTF-8", "-f", &n, "-l", &n, "-layout"])
            .arg(&p)
            .arg("-")
            .output()
            .ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
    }

    #[test]
    fn every_language_and_version_prints_front_then_back() {
        // (language, version, heading that must be on page 1, heading that must not)
        let cases = [
            ("en", "as_is", "AS IS - NO DEALER WARRANTY", "IMPLIED WARRANTIES ONLY"),
            ("en", "implied", "IMPLIED WARRANTIES ONLY", "AS IS - NO DEALER WARRANTY"),
            ("es", "as_is", "COMO ESTÁ", "SOLO GARANTÍAS IMPLÍCITAS"),
            ("es", "implied", "SOLO GARANTÍAS IMPLÍCITAS", "COMO ESTÁ"),
        ];
        for (lang, version, want, not) in cases {
            let tpl = BUNDLED.iter().find(|b| b.0 == lang).unwrap().2;
            let pdf = fill(tpl, &vehicle(), &dealer(), &Terms { language: lang.into(), version: version.into(), ..terms() }).unwrap();
            assert_eq!(load(&pdf).unwrap().get_pages().len(), 2);
            let Some(front) = page_text(&pdf, 1) else { return }; // pdftotext not installed
            let back = page_text(&pdf, 2).unwrap();
            assert!(front.contains(want) && !front.contains(not), "{lang} {version} page 1:\n{front}");
            assert!(front.contains("1HGCM82633A004352"), "{lang} {version}");
            assert!(back.contains("Surratt Auto") && !back.contains("1HGCM82633A004352"), "{lang} {version} page 2:\n{back}");
        }
    }

    #[test]
    fn terms_must_be_confirmed_and_consistent() {
        assert!(Terms { confirmed: false, ..terms() }.validate().is_err());
        assert!(Terms { dealer_warranty: "limited".into(), ..terms() }.validate().is_err(), "limited needs systems and percentages");
        assert!(Terms { labor_percent: Some(50), ..terms() }.validate().is_err());
        assert!(Terms { version: "".into(), ..terms() }.validate().is_err(), "the version is never assumed");
        assert!(terms().validate().is_ok());
    }

    #[test]
    fn stored_versions_and_template_registry() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::memory(dir.path().to_path_buf()).unwrap();
        ensure_templates(&core).unwrap();
        ensure_templates(&core).unwrap();
        assert_eq!(core.read(templates).unwrap().len(), 2);
        let who = Actor::system();
        let v = core
            .tx(|c| {
                crate::vehicles::create(
                    c,
                    &who,
                    &crate::vehicles::Input { vin: Some("1HGCM82633A004352".into()), make: Some("Honda".into()), ..Default::default() },
                )
            })
            .unwrap();
        assert!(generate(&core, &who, &v.id, &terms()).unwrap_err().to_string().contains("Dealership"));
        core.tx(|c| settings::save_dealership(c, &dealer())).unwrap();
        let a = generate(&core, &who, &v.id, &terms()).unwrap();
        let b = generate(&core, &who, &v.id, &terms()).unwrap();
        assert_eq!((a.version, b.version), (1, 2));
        assert!(file(&core, &b.id).unwrap().0.exists());
        assert!(upload_signed(&core, &who, &v.id, "x.txt", "en", b"hello").is_err());
        let s = upload_signed(&core, &who, &v.id, "signed.jpg", "en", &[0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert_eq!(s.kind, "buyers_guide_signed");
        assert_eq!(core.read(|c| crate::vehicles::get(c, &v.id)).unwrap().buyers_guide, "signed");
    }
}
