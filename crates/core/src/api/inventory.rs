//! Vehicles, photos, VIN lookups and scanning, documents, import/export, sync and live events.

use super::{Local, Me, S, file_response};
use crate::error::{AppError, AppResult};
use crate::state::Core;
use crate::vehicles::{self, Filter, Input};
use crate::{documents, export, photos, publish, sync, vinlog};
use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post, put};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type J = AppResult<Json<Value>>;
const UPLOAD_LIMIT: usize = 80 * 1024 * 1024;

pub fn routes() -> Router<Arc<Core>> {
    let uploads = Router::new()
        .route("/api/vehicles/{id}/photos", post(add_photos))
        .route("/api/vehicles/{id}/documents/signed", post(upload_signed))
        .route("/api/scan", post(scan))
        .route("/api/import/preview", post(import_preview))
        .route("/api/import/commit", post(import_commit))
        .layer(DefaultBodyLimit::max(UPLOAD_LIMIT));
    Router::new()
        .merge(uploads)
        .route("/api/events", get(events))
        .route("/api/import/page", post(import_page))
        .route("/api/dashboard", get(dashboard))
        .route("/api/vehicles", get(list).post(create))
        .route("/api/vehicles/facets", get(facets))
        .route("/api/vehicles/next-stock", get(next_stock))
        .route("/api/vehicles/bulk", post(bulk))
        .route("/api/vehicles/{id}", get(detail).put(update))
        .route("/api/vehicles/{id}/status", post(set_status))
        .route("/api/vehicles/{id}/publish", post(set_published))
        .route("/api/vehicles/{id}/duplicate", post(duplicate))
        .route("/api/vehicles/{id}/archive", post(archive))
        .route("/api/vehicles/{id}/delete", post(soft_delete))
        .route("/api/vehicles/{id}/restore", post(restore))
        .route("/api/vehicles/{id}/purge", post(purge))
        .route("/api/vehicles/{id}/overrides/{field}", axum::routing::delete(clear_override))
        .route("/api/vehicles/{id}/verify-specs", post(verify_specs))
        .route("/api/vehicles/{id}/nhtsa", post(nhtsa_refresh))
        .route("/api/vehicles/{id}/description", post(describe))
        .route("/api/vehicles/{id}/confirm-live", post(confirm_live))
        .route("/api/vehicles/{id}/sync", post(sync_vehicle))
        .route("/api/vehicles/{id}/photos/order", put(reorder_photos))
        .route("/api/photos/{id}", put(edit_photo).delete(delete_photo))
        .route("/api/photos/{id}/{size}", get(photo_file))
        .route("/api/vin/{vin}", get(vin_lookup))
        .route("/api/vin-lookups", get(vin_history))
        .route("/api/vin-lookups/batch", post(vin_batch))
        .route("/api/vin-lookups/compare", get(vin_compare))
        .route("/api/vin-lookups/{id}", get(vin_get))
        .route("/api/vin-lookups/{id}/raw", get(vin_raw))
        .route("/api/vin-lookups/{id}/csv", get(vin_csv))
        .route("/api/vin-lookups/{id}/apply", post(vin_apply))
        .route("/api/vin-lookups/{id}/drive", post(vin_to_drive))
        .route("/api/vehicles/{id}/documents", get(docs))
        .route("/api/vehicles/{id}/buyers-guide", post(buyers_guide))
        .route("/api/vehicles/{id}/buyers-guide/preview", post(buyers_guide_preview))
        .route("/api/vehicles/{id}/buyers-guide/preview/open", post(buyers_guide_preview_open))
        .route("/api/buyers-guides/batch", post(buyers_guide_batch))
        .route("/api/documents/{id}", get(doc_file))
        .route("/api/documents/{id}/open", post(doc_open))
        .route("/api/documents/templates", get(doc_templates))
        .route("/api/documents/templates/check", post(doc_templates_check))
        .route("/api/documents/templates/{id}/approve", post(doc_template_approve))
        .route("/api/export", get(export_vehicles))
        .route("/api/sync", get(sync_status))
        .route("/api/sync/run", post(sync_run))
        .route("/api/sync/retry-all", post(sync_retry_all))
        .route("/api/sync/resync-all", post(sync_resync_all))
        .route("/api/sync/{id}/retry", post(sync_retry))
        .route("/api/sync/{id}/cancel", post(sync_cancel))
}

fn blocking_err(e: tokio::task::JoinError) -> AppError {
    AppError::Other(e.to_string())
}

/// Something changed for a vehicle: refresh browsers and wake the sync worker.
fn changed(core: &Core, id: &str) {
    core.emit("vehicles", Some(id));
    core.sync_wake.notify_one();
}

fn costs_ok(me: &Me, v: vehicles::Vehicle) -> vehicles::Vehicle {
    if me.user.can("vehicles.costs") { v } else { v.without_costs() }
}

// ---------------------------------------------------------------- live events

async fn events(State(core): S, _me: Me) -> Sse<impl futures_util::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = tokio_stream::wrappers::BroadcastStream::new(core.events.subscribe());
    let stream = rx.map(|e| {
        Ok(match e {
            // Never empty: browsers drop events that have no data.
            Ok(ev) => Event::default().event(ev.topic).data(ev.id.as_deref().unwrap_or("-")),
            // Missed events: tell the page to refresh everything.
            Err(_) => Event::default().event("all").data("-"),
        })
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// ---------------------------------------------------------------- vehicles

async fn dashboard(State(core): S, me: Me) -> J {
    me.require("vehicles.view")?;
    let costs = me.user.can("vehicles.costs");
    core.read(|c| {
        let n = |sql: &str| -> AppResult<i64> { Ok(c.query_row(sql, [], |r| r.get(0))?) };
        let active = "deleted_at IS NULL AND archived_at IS NULL";
        let mut out = json!({
            "on_lot": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status <> 'sold'"))?,
            "available": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status = 'available'"))?,
            "draft": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status = 'draft'"))?,
            "reserved": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status = 'reserved'"))?,
            "live": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND web_state = 'live'"))?,
            "listed": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND published = 1 AND status = 'available'"))?,
            "sold_30": n("SELECT COUNT(*) FROM vehicles WHERE deleted_at IS NULL AND status = 'sold' AND sold_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-30 days')")?,
            "no_photos": n(&format!("SELECT COUNT(*) FROM vehicles v WHERE {active} AND status <> 'sold' AND NOT EXISTS (SELECT 1 FROM vehicle_photos p WHERE p.vehicle_id = v.id)"))?,
            "no_guide": n(&format!("SELECT COUNT(*) FROM vehicles v WHERE {active} AND status <> 'sold' AND NOT EXISTS (SELECT 1 FROM vehicle_documents d WHERE d.vehicle_id = v.id AND d.kind IN ('buyers_guide','buyers_guide_signed'))"))?,
            "no_price": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status <> 'sold' AND (asking_price IS NULL OR asking_price = '')"))?,
            "avg_days": c.query_row(&format!("SELECT COALESCE(AVG(julianday('now') - julianday(in_stock_since)), 0) FROM vehicles WHERE {active} AND status <> 'sold'"), [], |r| r.get::<_, f64>(0))?.round(),
            "aging_60": n(&format!("SELECT COUNT(*) FROM vehicles WHERE {active} AND status <> 'sold' AND in_stock_since < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-60 days')"))?,
            "sync": sync::summary(c)?,
            "recent": crate::audit::search(c, &crate::audit::Query { limit: Some(12), ..Default::default() })?,
        });
        out["inventory_value"] = json!(c.query_row(&format!("SELECT COALESCE(SUM(CAST(asking_price AS REAL)), 0) FROM vehicles WHERE {active} AND status <> 'sold'"), [], |r| r.get::<_, f64>(0))?);
        if costs {
            out["invested"] = json!(c.query_row(
                &format!("SELECT COALESCE(SUM(COALESCE(CAST(purchase_price AS REAL),0) + COALESCE(CAST(recon_cost AS REAL),0) + COALESCE(CAST(other_expenses AS REAL),0)), 0) FROM vehicles WHERE {active} AND status <> 'sold'"),
                [],
                |r| r.get::<_, f64>(0)
            )?);
            out["gross_30"] = json!(c.query_row(
                "SELECT COALESCE(SUM(CAST(sold_price AS REAL) - COALESCE(CAST(purchase_price AS REAL),0) - COALESCE(CAST(recon_cost AS REAL),0) - COALESCE(CAST(other_expenses AS REAL),0)), 0) FROM vehicles WHERE deleted_at IS NULL AND status = 'sold' AND sold_price IS NOT NULL AND sold_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-30 days')",
                [],
                |r| r.get::<_, f64>(0)
            )?);
        }
        Ok(Json(out))
    })
}

async fn list(State(core): S, me: Me, Query(f): Query<Filter>) -> J {
    me.require("vehicles.view")?;
    let mut page = core.read(|c| vehicles::list(c, &f))?;
    page.items = page.items.into_iter().map(|v| costs_ok(&me, v)).collect();
    Ok(Json(json!(page)))
}

async fn facets(State(core): S, me: Me) -> J {
    me.require("vehicles.view")?;
    Ok(Json(core.read(vehicles::facets)?))
}

async fn next_stock(State(core): S, me: Me) -> J {
    me.require("vehicles.edit")?;
    Ok(Json(json!({"stock_number": core.read(vehicles::next_stock_number)?})))
}

fn check_input(me: &Me, i: &Input) -> AppResult<()> {
    me.require("vehicles.edit")?;
    if i.touches_costs() {
        me.require("vehicles.costs")?;
    }
    Ok(())
}

async fn create(State(core): S, me: Me, Json(i): Json<Input>) -> J {
    check_input(&me, &i)?;
    let v = core.tx(|c| vehicles::create(c, &me.actor(), &i))?;
    changed(&core, &v.id);
    Ok(Json(json!(costs_ok(&me, v))))
}

async fn detail(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.view")?;
    let mut d = core.read(|c| vehicles::detail(c, &id))?;
    d.vehicle = costs_ok(&me, d.vehicle);
    if !me.user.can("vehicles.costs") {
        d.price_history.clear();
    }
    Ok(Json(json!(d)))
}

async fn update(State(core): S, me: Me, Path(id): Path<String>, Json(i): Json<Input>) -> J {
    check_input(&me, &i)?;
    let v = core.tx(|c| vehicles::update(c, &me.actor(), &id, &i))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

#[derive(Deserialize)]
struct StatusIn {
    status: String,
    #[serde(default)]
    note: String,
    sold_price: Option<String>,
}

async fn set_status(State(core): S, me: Me, Path(id): Path<String>, Json(b): Json<StatusIn>) -> J {
    me.require("vehicles.edit")?;
    if b.sold_price.is_some() {
        me.require("vehicles.costs")?;
    }
    let v = core.tx(|c| vehicles::set_status(c, &me.actor(), &id, &b.status, &b.note, b.sold_price.clone()))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

#[derive(Deserialize)]
struct On {
    on: bool,
}

async fn set_published(State(core): S, me: Me, Path(id): Path<String>, Json(b): Json<On>) -> J {
    me.require("vehicles.publish")?;
    let v = core.tx(|c| vehicles::publish(c, &me.actor(), &id, b.on))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

async fn duplicate(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    let v = core.tx(|c| vehicles::duplicate(c, &me.actor(), &id))?;
    changed(&core, &v.id);
    Ok(Json(json!(costs_ok(&me, v))))
}

async fn archive(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.archive")?;
    let v = core.tx(|c| vehicles::remove(c, &me.actor(), &id, false))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

async fn soft_delete(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.archive")?;
    let v = core.tx(|c| vehicles::remove(c, &me.actor(), &id, true))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

async fn restore(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.archive")?;
    let v = core.tx(|c| vehicles::restore(c, &me.actor(), &id))?;
    changed(&core, &id);
    Ok(Json(json!(costs_ok(&me, v))))
}

#[derive(Deserialize)]
struct Purge {
    confirm_stock: String,
}

async fn purge(State(core): S, me: Me, Path(id): Path<String>, Json(b): Json<Purge>) -> J {
    me.require("vehicles.purge")?;
    core.tx(|c| vehicles::purge(c, &core.paths, &me.actor(), &id, &b.confirm_stock))?;
    core.emit("vehicles", None);
    Ok(Json(json!({"ok": true})))
}

async fn clear_override(State(core): S, me: Me, Path((id, field)): Path<(String, String)>) -> J {
    me.require("vehicles.edit")?;
    core.tx(|c| vehicles::clear_override(c, &me.actor(), &id, &field))?;
    changed(&core, &id);
    Ok(Json(json!({"ok": true})))
}

async fn verify_specs(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    core.tx(|c| vehicles::verify_specs(c, &me.actor(), &id))?;
    changed(&core, &id);
    Ok(Json(json!({"ok": true})))
}

/// Look up the recalls and safety ratings now (the Refresh button).
async fn nhtsa_refresh(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    core.read(|c| vehicles::get(c, &id))?;
    let message = match crate::nhtsa::refresh(&core, &id).await? {
        crate::sync::Outcome::Done(m) | crate::sync::Outcome::Wait(_, m) => m,
    };
    Ok(Json(json!({"message": message, "nhtsa": core.read(|c| crate::nhtsa::stored(c, &id))?})))
}

async fn describe(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    Ok(Json(json!({"description": core.read(|c| vehicles::generate_description(c, &id))?})))
}

async fn confirm_live(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.publish")?;
    core.tx(|c| publish::confirm_live(c, &me.actor(), &id))?;
    changed(&core, &id);
    Ok(Json(json!({"ok": true})))
}

async fn sync_vehicle(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.publish")?;
    core.tx(|c| sync::vehicle_changed(c, &id))?;
    changed(&core, &id);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Bulk {
    ids: Vec<String>,
    action: String,
    #[serde(default)]
    value: String,
}

/// The same action on many vehicles; each result is reported, one failure doesn't stop the rest.
async fn bulk(State(core): S, me: Me, Json(b): Json<Bulk>) -> J {
    let perm = match b.action.as_str() {
        "status" => "vehicles.edit",
        "publish" | "unpublish" => "vehicles.publish",
        "archive" | "restore" => "vehicles.archive",
        _ => return Err(AppError::msg("Unknown bulk action.")),
    };
    me.require(perm)?;
    if b.ids.len() > 500 {
        return Err(AppError::msg("Choose at most 500 vehicles at a time."));
    }
    let who = me.actor();
    let results: Vec<Value> = b
        .ids
        .iter()
        .map(|id| {
            let r = core.tx(|c| match b.action.as_str() {
                "status" => vehicles::set_status(c, &who, id, &b.value, "Bulk change", None).map(|_| ()),
                "publish" => vehicles::publish(c, &who, id, true).map(|_| ()),
                "unpublish" => vehicles::publish(c, &who, id, false).map(|_| ()),
                "archive" => vehicles::remove(c, &who, id, false).map(|_| ()),
                _ => vehicles::restore(c, &who, id).map(|_| ()),
            });
            json!({"id": id, "ok": r.is_ok(), "error": r.err().map(|e| e.to_string())})
        })
        .collect();
    core.emit("vehicles", None);
    core.sync_wake.notify_one();
    Ok(Json(json!(results)))
}

// ---------------------------------------------------------------- photos

async fn add_photos(State(core): S, me: Me, Path(id): Path<String>, mut mp: Multipart) -> J {
    me.require("vehicles.edit")?;
    core.read(|c| vehicles::get(c, &id))?;
    let mut added = vec![];
    let mut errors = vec![];
    while let Some(field) = mp.next_field().await.map_err(|e| AppError::msg(format!("Upload interrupted: {e}")))? {
        let name = field.file_name().unwrap_or("photo").to_string();
        let bytes = field.bytes().await.map_err(|e| AppError::msg(format!("Upload interrupted: {e}")))?.to_vec();
        let core2 = core.clone();
        let (who, vid, n2) = (me.actor(), id.clone(), name.clone());
        let r = tokio::task::spawn_blocking(move || {
            let rendered = photos::render_web(&bytes, 0, None)?;
            core2.tx(|c| photos::add(c, &core2.paths, &who, &vid, &n2, &bytes, rendered))
        })
        .await
        .map_err(blocking_err)?;
        match r {
            Ok(p) => added.push(p),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    changed(&core, &id);
    Ok(Json(json!({"added": added, "errors": errors})))
}

#[derive(Deserialize)]
struct PhotoEdit {
    rotation: i64,
    crop: Option<photos::Crop>,
}

async fn edit_photo(State(core): S, me: Me, Path(id): Path<String>, Json(b): Json<PhotoEdit>) -> J {
    me.require("vehicles.edit")?;
    let c2 = core.clone();
    let who = me.actor();
    let p = tokio::task::spawn_blocking(move || c2.tx(|c| photos::edit(c, &c2.paths, &who, &id, b.rotation, b.crop)))
        .await
        .map_err(blocking_err)??;
    changed(&core, &p.vehicle_id);
    Ok(Json(json!(p)))
}

async fn delete_photo(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    let vid = core.read(|c| photos::get(c, &id))?.vehicle_id;
    let drive = core.tx(|c| photos::delete(c, &core.paths, &me.actor(), &id))?;
    if let Some(ids) = drive {
        crate::drive_sync::trash_later(&core, ids);
    }
    changed(&core, &vid);
    Ok(Json(json!({"ok": true})))
}

async fn reorder_photos(State(core): S, me: Me, Path(id): Path<String>, Json(ids): Json<Vec<String>>) -> J {
    me.require("vehicles.edit")?;
    let p = core.tx(|c| photos::reorder(c, &me.actor(), &id, &ids))?;
    changed(&core, &id);
    Ok(Json(json!(p)))
}

/// A photo's website copy ("web") or the untouched original ("original").
async fn photo_file(State(core): S, me: Me, Path((id, size)): Path<(String, String)>) -> AppResult<Response> {
    me.require("vehicles.view")?;
    let (original, web) = core.read(|c| photos::files(c, &id))?;
    let rel = if size == "original" { original } else { web };
    let bytes = tokio::fs::read(core.paths.inside(&rel)?).await?;
    let mime = mime_guess::from_path(&rel).first_or_octet_stream();
    let mut r = file_response(bytes, mime.as_ref(), rel.rsplit('/').next().unwrap_or("photo"), true);
    // Photo files never change (edits make a new file name).
    r.headers_mut().insert(axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, max-age=86400"));
    Ok(r)
}

// ---------------------------------------------------------------- VIN

#[derive(Deserialize)]
struct VinQ {
    vehicle_id: Option<String>,
    #[serde(default)]
    refresh: bool,
}

async fn vin_lookup(State(core): S, me: Me, Path(vin): Path<String>, Query(q): Query<VinQ>) -> J {
    me.require("vehicles.view")?;
    let l = vinlog::lookup(&core, &me.actor(), &vin, q.vehicle_id.as_deref(), q.refresh).await?;
    Ok(Json(json!(l)))
}

#[derive(Deserialize)]
struct HistQ {
    #[serde(default)]
    q: String,
    vehicle_id: Option<String>,
}

async fn vin_history(State(core): S, me: Me, Query(q): Query<HistQ>) -> J {
    me.require("vehicles.view")?;
    Ok(Json(json!(core.read(|c| vinlog::history(c, &q.q, q.vehicle_id.as_deref(), 500))?)))
}

async fn vin_get(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.view")?;
    Ok(Json(json!(vinlog::get(&core, &id)?)))
}

async fn vin_raw(State(core): S, me: Me, Path(id): Path<String>) -> AppResult<Response> {
    me.require("vehicles.view")?;
    let (raw, vin) = core.read(|c| Ok((vinlog::raw(c, &id)?, vinlog::get_conn(c, &id)?.vin)))?;
    Ok(file_response(raw.into_bytes(), "application/json", &format!("nhtsa-{vin}.json"), false))
}

async fn vin_csv(State(core): S, me: Me, Path(id): Path<String>) -> AppResult<Response> {
    me.require("vehicles.view")?;
    let l = vinlog::get(&core, &id)?;
    Ok(file_response(vinlog::csv(&l)?, "text/csv", &format!("nhtsa-{}.csv", l.vin), false))
}

#[derive(Deserialize)]
struct Cmp {
    older: String,
    newer: String,
}

async fn vin_compare(State(core): S, me: Me, Query(q): Query<Cmp>) -> J {
    me.require("vehicles.view")?;
    Ok(Json(json!(core.read(|c| vinlog::compare(c, &q.older, &q.newer))?)))
}

#[derive(Deserialize)]
struct ApplyIn {
    vehicle_id: String,
}

async fn vin_apply(State(core): S, me: Me, Path(id): Path<String>, Json(b): Json<ApplyIn>) -> J {
    me.require("vehicles.edit")?;
    let changed_fields = core.tx(|c| vinlog::apply_to_vehicle(c, &me.actor(), &b.vehicle_id, &id))?;
    changed(&core, &b.vehicle_id);
    Ok(Json(json!({"changed": changed_fields})))
}

async fn vin_to_drive(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.edit")?;
    core.tx(|c| sync::enqueue(c, sync::VIN_REPORT, &id))?;
    core.sync_wake.notify_one();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct BatchVins {
    vins: Vec<String>,
}

async fn vin_batch(State(core): S, me: Me, Json(b): Json<BatchVins>) -> J {
    me.require("vehicles.view")?;
    if b.vins.len() > 50 {
        return Err(AppError::msg("Look up at most 50 VINs at a time."));
    }
    let mut out = vec![];
    for v in &b.vins {
        out.push(match vinlog::lookup(&core, &me.actor(), v, None, false).await {
            Ok(l) => json!({"vin": v, "lookup": l}),
            Err(e) => json!({"vin": v, "error": e.to_string()}),
        });
    }
    Ok(Json(json!(out)))
}

/// Read VINs from a photo (barcode on the door jamb or windshield, or the printed text).
async fn scan(me: Me, mut mp: Multipart) -> J {
    me.require("vehicles.view")?;
    let field = mp.next_field().await.map_err(|e| AppError::msg(e.to_string()))?.ok_or_else(|| AppError::msg("Choose a photo."))?;
    let bytes = field.bytes().await.map_err(|e| AppError::msg(e.to_string()))?.to_vec();
    let r = tokio::task::spawn_blocking(move || crate::scan::scan(&bytes)).await.map_err(blocking_err)??;
    Ok(Json(json!(r)))
}

// ---------------------------------------------------------------- documents

async fn docs(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("vehicles.view")?;
    let d = core.read(|c| documents::list(c, &id))?;
    let defaults = core.read(crate::settings::dealership)?;
    Ok(Json(json!({"documents": d, "default_warranty": defaults.default_warranty, "default_language": defaults.default_language})))
}

async fn buyers_guide(State(core): S, me: Me, Path(id): Path<String>, Json(t): Json<documents::Terms>) -> J {
    me.require("documents.generate")?;
    let c2 = core.clone();
    let who = me.actor();
    let d = tokio::task::spawn_blocking(move || documents::generate(&c2, &who, &id, &t)).await.map_err(blocking_err)??;
    Ok(Json(json!(d)))
}

async fn buyers_guide_preview(State(core): S, me: Me, Path(id): Path<String>, Json(t): Json<documents::Terms>) -> AppResult<Response> {
    me.require("documents.generate")?;
    let c2 = core.clone();
    let pdf = tokio::task::spawn_blocking(move || documents::preview(&c2, &id, &t)).await.map_err(blocking_err)??;
    Ok(file_response(pdf, "application/pdf", "buyers-guide-preview.pdf", true))
}

/// The preview in the system PDF viewer (this computer only; the desktop window can't open tabs).
async fn buyers_guide_preview_open(State(core): S, me: Me, _l: Local, Path(id): Path<String>, Json(t): Json<documents::Terms>) -> J {
    me.require("documents.generate")?;
    let c2 = core.clone();
    let pdf = tokio::task::spawn_blocking(move || documents::preview(&c2, &id, &t)).await.map_err(blocking_err)??;
    let dir = core.paths.root.join("tmp");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join("buyers-guide-preview.pdf");
    std::fs::write(&p, &pdf)?;
    core.host.open_path(&p)?;
    Ok(Json(json!({"ok": true})))
}

/// Open a stored document in the system viewer (this computer only).
async fn doc_open(State(core): S, me: Me, _l: Local, Path(id): Path<String>) -> J {
    me.require("vehicles.view")?;
    let (path, _, _) = documents::file(&core, &id)?;
    core.host.open_path(&path)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct GuideBatch {
    ids: Vec<String>,
    terms: documents::Terms,
}

async fn buyers_guide_batch(State(core): S, me: Me, Json(b): Json<GuideBatch>) -> J {
    me.require("documents.generate")?;
    if b.ids.len() > 200 {
        return Err(AppError::msg("Choose at most 200 vehicles at a time."));
    }
    let c2 = core.clone();
    let who = me.actor();
    let r = tokio::task::spawn_blocking(move || documents::batch(&c2, &who, &b.ids, &b.terms)).await.map_err(blocking_err)?;
    Ok(Json(json!(
        r.into_iter()
            .map(|(id, r)| match r {
                Ok(d) => json!({"id": id, "ok": true, "document": d}),
                Err(e) => json!({"id": id, "ok": false, "error": e}),
            })
            .collect::<Vec<_>>()
    )))
}

async fn upload_signed(State(core): S, me: Me, Path(id): Path<String>, mut mp: Multipart) -> J {
    me.require("documents.generate")?;
    let mut lang = "en".to_string();
    let mut file: Option<(String, Vec<u8>)> = None;
    while let Some(f) = mp.next_field().await.map_err(|e| AppError::msg(e.to_string()))? {
        if f.name() == Some("language") {
            lang = f.text().await.map_err(|e| AppError::msg(e.to_string()))?;
        } else {
            let name = f.file_name().unwrap_or("signed").to_string();
            file = Some((name, f.bytes().await.map_err(|e| AppError::msg(e.to_string()))?.to_vec()));
        }
    }
    let (name, bytes) = file.ok_or_else(|| AppError::msg("Choose the signed copy (PDF or photo)."))?;
    let d = documents::upload_signed(&core, &me.actor(), &id, &name, &lang, &bytes)?;
    Ok(Json(json!(d)))
}

async fn doc_file(State(core): S, me: Me, Path(id): Path<String>) -> AppResult<Response> {
    me.require("vehicles.view")?;
    let (path, name, _) = documents::file(&core, &id)?;
    let mime = mime_guess::from_path(&name).first_or_octet_stream();
    Ok(file_response(tokio::fs::read(path).await?, mime.as_ref(), &name, true))
}

async fn doc_templates(State(core): S, me: Me) -> J {
    me.require("documents.generate")?;
    Ok(Json(json!(core.read(documents::templates)?)))
}

async fn doc_templates_check(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    Ok(Json(json!({"notes": documents::check_for_update(&core).await?})))
}

async fn doc_template_approve(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("settings.manage")?;
    core.tx(|c| documents::approve_template(c, &me.actor(), &id))?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- import / export

#[derive(Deserialize)]
struct ExportQ {
    #[serde(default)]
    format: String,
    #[serde(default)]
    ids: String,
    #[serde(flatten)]
    filter: Filter,
}

async fn export_vehicles(State(core): S, me: Me, Query(q): Query<ExportQ>) -> AppResult<Response> {
    me.require("vehicles.view")?;
    let ids: Vec<String> = q.ids.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
    let costs = me.user.can("vehicles.costs");
    let (bytes, mime, ext) = core.read(|c| export::export(c, &q.filter, (!ids.is_empty()).then_some(&ids[..]), &q.format, costs))?;
    core.tx(|c| {
        crate::audit::record(
            c,
            &me.actor(),
            "export",
            None,
            &format!("Exported inventory ({ext}{})", if costs { ", with costs" } else { "" }),
            None,
            None,
        )
    })?;
    Ok(file_response(bytes, mime, &format!("inventory-{}.{ext}", chrono::Local::now().format("%Y-%m-%d")), false))
}

/// Import is two steps: upload + choices → preview (nothing saved), then commit the same
/// file with the same choices. The file comes back from the browser for the commit, so
/// nothing half-imported is kept on the server.
async fn import_preview(State(core): S, me: Me, mut mp: Multipart) -> J {
    me.require("vehicles.edit")?;
    let (name, bytes, opts) = read_import(&mut mp).await?;
    if opts.import_costs {
        me.require("vehicles.costs")?;
    }
    let (headers, rows) = export::read_table(&name, &bytes)?;
    let mapping = if opts.mapping.is_empty() { export::auto_map(&headers) } else { opts.mapping.clone() };
    let preview = core.read(|c| export::preview(c, &headers, &rows, &export::ImportOptions { mapping: mapping.clone(), ..opts }))?;
    Ok(Json(
        json!({"headers": headers, "mapping": mapping, "fields": export::IMPORT_FIELDS.iter().map(|(f, _)| *f).collect::<Vec<_>>(), "rows": preview}),
    ))
}

async fn read_import(mp: &mut Multipart) -> AppResult<(String, Vec<u8>, export::ImportOptions)> {
    let mut file = None;
    let mut opts = export::ImportOptions::default();
    while let Some(f) = mp.next_field().await.map_err(|e| AppError::msg(e.to_string()))? {
        if f.name() == Some("options") {
            let t = f.text().await.map_err(|e| AppError::msg(e.to_string()))?;
            opts = serde_json::from_str(&t).map_err(|e| AppError::msg(format!("Bad import options: {e}")))?;
        } else {
            let name = f.file_name().unwrap_or("import.csv").to_string();
            file = Some((name, f.bytes().await.map_err(|e| AppError::msg(e.to_string()))?.to_vec()));
        }
    }
    let (n, b) = file.ok_or_else(|| AppError::msg("Choose a CSV or Excel file."))?;
    Ok((n, b, opts))
}

async fn import_commit(State(core): S, me: Me, mp: Multipart) -> J {
    me.require("vehicles.edit")?;
    let mut mp = mp;
    let (name, bytes, opts) = read_import(&mut mp).await?;
    if opts.import_costs {
        me.require("vehicles.costs")?;
    }
    let (headers, rows) = export::read_table(&name, &bytes)?;
    let who = me.actor();
    let done = core.tx(|conn| {
        let preview = export::preview(conn, &headers, &rows, &opts)?;
        export::commit(conn, &who, &preview)
    })?;
    // VIN decoding and photos from addresses happen in the background; failures are in the log.
    let to_decode = if opts.decode { done.to_decode.clone() } else { vec![] };
    let photo_urls = done.photo_urls.clone();
    if !photo_urls.is_empty() || !to_decode.is_empty() {
        let core2 = core.clone();
        tokio::spawn(async move {
            for (vid, vin) in to_decode {
                let r = async {
                    let l = vinlog::lookup(&core2, &who, &vin, Some(&vid), false).await?;
                    core2.tx(|c| vinlog::apply_to_vehicle(c, &who, &vid, &l.id))
                }
                .await;
                if let Err(e) = r {
                    tracing::warn!("import decode {vin}: {e}");
                }
                changed(&core2, &vid);
            }
            for (vid, urls) in photo_urls {
                for url in urls {
                    let r = async {
                        let reply = core2.http.send(&url, crate::http::Body::None, crate::http::Auth::None, None, "download").await?;
                        if reply.status != 200 {
                            return Err(AppError::provider(format!("HTTP {}", reply.status)));
                        }
                        let bytes = reply.body;
                        let c3 = core2.clone();
                        let (vid2, url2) = (vid.clone(), url.clone());
                        tokio::task::spawn_blocking(move || {
                            let rendered = photos::render_web(&bytes, 0, None)?;
                            c3.tx(|c| photos::add(c, &c3.paths, &crate::audit::Actor::system(), &vid2, &url2, &bytes, rendered))
                        })
                        .await
                        .map_err(blocking_err)??;
                        Ok::<_, AppError>(())
                    }
                    .await;
                    if let Err(e) = r {
                        tracing::warn!("import photo {url}: {e}");
                    }
                }
                changed(&core2, &vid);
            }
        });
    }
    core.emit("vehicles", None);
    core.sync_wake.notify_one();
    Ok(Json(json!({
        "created": done.created,
        "updated": done.updated,
        "skipped": done.skipped,
        "vehicles": done.vehicles.iter().map(|(line, id)| json!({"line": line, "id": id})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct PageImport {
    url: String,
}

/// Read the vehicles on a web page into a CSV the importer previews like any other file. Only
/// the vehicle rows come back, never the page itself.
async fn import_page(State(core): S, me: Me, Json(b): Json<PageImport>) -> AppResult<Response> {
    me.require("vehicles.edit")?;
    let url =
        reqwest::Url::parse(b.url.trim()).map_err(|_| AppError::invalid("url", "Enter the page's full address, starting with https://"))?;
    if url.scheme() != "https" {
        return Err(AppError::invalid("url", "Enter the page's full address, starting with https://"));
    }
    // Phones can ask for this too: never let it reach this computer or the dealership network.
    let host = url.host_str().unwrap_or_default().to_string();
    let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), url.port_or_known_default().unwrap_or(443)))
        .await
        .map_err(|_| AppError::invalid("url", format!("“{host}” couldn't be found. Check the address and the internet connection.")))?
        .collect();
    if addrs.is_empty() || addrs.iter().any(|a| crate::net::is_private(&a.ip()) || a.ip().is_unspecified()) {
        return Err(AppError::invalid("url", "Only public web pages can be read."));
    }
    let html = core.http.get_text(url.as_str(), "That website").await?;
    let (headers, rows) = crate::webpage::table(&html)?;
    let mut w = csv::Writer::from_writer(vec![]);
    w.write_record(&headers).map_err(export::csv_err)?;
    for r in &rows {
        w.write_record(r).map_err(export::csv_err)?;
    }
    let bytes = w.into_inner().map_err(|e| AppError::Other(e.to_string()))?;
    Ok(file_response(bytes, "text/csv; charset=utf-8", "page.csv", true))
}

// ---------------------------------------------------------------- sync

#[derive(Deserialize)]
struct SyncQ {
    #[serde(default)]
    status: String,
}

async fn sync_status(State(core): S, me: Me, Query(q): Query<SyncQ>) -> J {
    me.require("vehicles.view")?;
    core.read(|c| {
        Ok(Json(json!({"summary": sync::summary(c)?, "jobs": sync::jobs(c, &q.status, 300)?, "history": sync::history(c, 100)?})))
    })
}

async fn sync_run(State(core): S, me: Me) -> J {
    me.require("sync.manage")?;
    let n = sync::run_due(&core).await?;
    Ok(Json(json!({"ran": n})))
}

async fn sync_retry(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("sync.manage")?;
    core.tx(|c| sync::retry(c, &id))?;
    core.sync_wake.notify_one();
    Ok(Json(json!({"ok": true})))
}

async fn sync_retry_all(State(core): S, me: Me) -> J {
    me.require("sync.manage")?;
    let n = core.tx(sync::retry_all)?;
    core.sync_wake.notify_one();
    Ok(Json(json!({"retried": n})))
}

async fn sync_resync_all(State(core): S, me: Me) -> J {
    me.require("sync.manage")?;
    let n = core.tx(sync::resync_all)?;
    core.tx(|c| {
        crate::audit::record(c, &me.actor(), "sync.resync_all", None, &format!("Queued a full re-sync of {n} vehicles"), None, None)
    })?;
    core.sync_wake.notify_one();
    Ok(Json(json!({"queued": n})))
}

async fn sync_cancel(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("sync.manage")?;
    core.tx(|c| sync::cancel(c, &id))?;
    Ok(Json(json!({"ok": true})))
}
