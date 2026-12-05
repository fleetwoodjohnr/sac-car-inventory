//! The durable synchronization queue. Jobs live in SQLite, so they survive restarts and work
//! resumes when the internet comes back.
//!
//! * One open job per (kind, target): asking again coalesces into it.
//! * Jobs read the record's state when they run, never a snapshot from when they were queued,
//!   so an old job can't republish a vehicle that was sold or deleted since.
//! * Offline and "Google not connected" don't use up attempts; other errors back off
//!   exponentially and give up after the configured number of attempts (manual retry restarts).

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::Core;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

pub const DRIVE_FOLDER: &str = "drive_folder";
pub const PHOTO: &str = "photo_upload";
pub const SHEET: &str = "sheet_vehicle";
pub const DOCUMENT: &str = "document_upload";
pub const VIN_REPORT: &str = "vin_report_upload";
pub const BACKUP: &str = "backup_upload";
pub const VERIFY: &str = "verify_live";
/// The private NHTSA spreadsheet: every vehicle, rewritten after changes. Target is always "all".
/// (Stored as "sheet_all", its name from when it was the website sheet's "All inventory" tab.)
pub const NHTSA_SHEET: &str = "sheet_all";
/// Sync history only: a scheduled full sync ran.
pub const FULL_SYNC: &str = "full_sync";
/// NHTSA recalls and safety ratings for a vehicle's year, make and model.
pub const NHTSA: &str = "nhtsa_safety";
/// Not a queued job: history entries for a switch to another Drive folder or sheet.
pub const GOOGLE_CHECK: &str = "google_check";

pub fn label(kind: &str) -> &'static str {
    match kind {
        DRIVE_FOLDER => "Vehicle folder in Google Drive",
        PHOTO => "Photo upload",
        SHEET => "Website listing (Google Sheets)",
        DOCUMENT => "Document upload",
        VIN_REPORT => "VIN report upload",
        BACKUP => "Backup upload",
        VERIFY => "Website check",
        NHTSA_SHEET => "NHTSA sheet (Google Sheets)",
        FULL_SYNC => "Scheduled full sync",
        NHTSA => "NHTSA recalls and safety ratings",
        GOOGLE_CHECK => "Google Drive folder and sheet",
        _ => "Job",
    }
}

/// Queue (or re-queue) work. Safe to call inside any transaction.
pub fn enqueue(conn: &Connection, kind: &str, target: &str) -> AppResult<()> {
    let now = db::now();
    conn.execute(
        "INSERT INTO sync_jobs (id, kind, target_id, status, next_attempt_at, created_at, updated_at) VALUES (?1, ?2, ?3, 'queued', ?4, ?4, ?4)
         ON CONFLICT(kind, target_id) WHERE status IN ('queued', 'running', 'failed')
         DO UPDATE SET status = CASE WHEN status = 'running' THEN 'running' ELSE 'queued' END,
                       attempts = CASE WHEN status = 'failed' THEN 0 ELSE attempts END,
                       next_attempt_at = excluded.next_attempt_at, updated_at = excluded.updated_at",
        params![db::new_id(), kind, target, now],
    )?;
    Ok(())
}

/// A vehicle changed: work out whether the website needs updating and say so on the vehicle.
pub fn vehicle_changed(conn: &Connection, id: &str) -> AppResult<()> {
    enqueue(conn, NHTSA_SHEET, "all")?;
    let v = crate::vehicles::get(conn, id)?;
    let has_row: bool = db::exists(conn, "SELECT 1 FROM vehicles WHERE id = ?1 AND synced_vin IS NOT NULL", [id])?;
    if v.wants_listing() || has_row {
        enqueue(conn, SHEET, id)?;
        conn.execute("UPDATE vehicles SET web_state = 'pending_sync', web_error = NULL WHERE id = ?1", [id])?;
    } else {
        let state = if v.synced_at.is_some() { "unpublished" } else { "saved_locally" };
        conn.execute("UPDATE vehicles SET web_state = ?1, web_error = NULL WHERE id = ?2", params![state, id])?;
    }
    Ok(())
}

#[derive(Serialize, Debug)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub label: &'static str,
    pub target_id: String,
    pub target: Option<String>,
    pub status: String,
    pub attempts: i64,
    pub next_attempt_at: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub fn jobs(conn: &Connection, status: &str, limit: i64) -> AppResult<Vec<Job>> {
    let mut st = conn.prepare(
        "SELECT j.id, j.kind, j.target_id, j.status, j.attempts, j.next_attempt_at, j.last_error, j.created_at, j.updated_at,
                COALESCE(v.stock_number || ' ' || COALESCE(v.year, '') || ' ' || v.make || ' ' || v.model,
                         (SELECT v2.stock_number || ' photo' FROM vehicle_photos p JOIN vehicles v2 ON v2.id = p.vehicle_id WHERE p.id = j.target_id),
                         (SELECT v3.stock_number || ' document' FROM vehicle_documents d JOIN vehicles v3 ON v3.id = d.vehicle_id WHERE d.id = j.target_id))
         FROM sync_jobs j LEFT JOIN vehicles v ON v.id = j.target_id
         WHERE (?1 = 'all' OR j.status = ?1 OR (?1 = 'open' AND j.status IN ('queued', 'running', 'failed')))
         ORDER BY j.updated_at DESC LIMIT ?2",
    )?;
    let rows = st.query_map(params![status, limit.clamp(1, 1000)], |r| {
        let kind: String = r.get(1)?;
        Ok(Job {
            id: r.get(0)?,
            label: label(&kind),
            kind,
            target_id: r.get(2)?,
            status: r.get(3)?,
            attempts: r.get(4)?,
            next_attempt_at: r.get(5)?,
            last_error: r.get(6)?,
            created_at: r.get(7)?,
            updated_at: r.get(8)?,
            target: r.get(9)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Serialize, Debug, Default)]
pub struct Summary {
    pub queued: i64,
    pub running: i64,
    pub failed: i64,
    pub photos_pending: i64,
    pub done_today: i64,
    pub last_success: Option<String>,
    pub online: Option<bool>,
}

pub fn summary(conn: &Connection) -> AppResult<Summary> {
    let count = |sql: &str| -> AppResult<i64> { Ok(conn.query_row(sql, [], |r| r.get(0))?) };
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    Ok(Summary {
        queued: count("SELECT COUNT(*) FROM sync_jobs WHERE status = 'queued'")?,
        running: count("SELECT COUNT(*) FROM sync_jobs WHERE status = 'running'")?,
        failed: count("SELECT COUNT(*) FROM sync_jobs WHERE status = 'failed'")?,
        photos_pending: count("SELECT COUNT(*) FROM sync_jobs WHERE kind = 'photo_upload' AND status IN ('queued', 'running')")?,
        done_today: conn.query_row("SELECT COUNT(*) FROM sync_history WHERE outcome = 'ok' AND at >= ?1", [&today], |r| r.get(0))?,
        last_success: conn.query_row("SELECT MAX(at) FROM sync_history WHERE outcome = 'ok'", [], |r| r.get(0))?,
        online: None,
    })
}

pub fn history(conn: &Connection, limit: i64) -> AppResult<Vec<serde_json::Value>> {
    let mut st = conn.prepare("SELECT kind, target_id, outcome, message, at FROM sync_history ORDER BY at DESC LIMIT ?1")?;
    let rows = st.query_map([limit.clamp(1, 1000)], |r| {
        let kind: String = r.get(0)?;
        Ok(serde_json::json!({"kind": kind, "label": label(&kind), "target_id": r.get::<_, String>(1)?, "outcome": r.get::<_, String>(2)?, "message": r.get::<_, String>(3)?, "at": r.get::<_, String>(4)?}))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn retry(conn: &Connection, id: &str) -> AppResult<()> {
    let n = conn.execute("UPDATE sync_jobs SET status = 'queued', attempts = 0, next_attempt_at = ?1, updated_at = ?1 WHERE id = ?2 AND status IN ('failed', 'queued')", params![db::now(), id])?;
    if n == 0 { Err(AppError::not_found("That job")) } else { Ok(()) }
}

pub fn retry_all(conn: &Connection) -> AppResult<usize> {
    Ok(conn.execute(
        "UPDATE sync_jobs SET status = 'queued', attempts = 0, next_attempt_at = ?1, updated_at = ?1 WHERE status IN ('failed', 'queued')",
        [db::now()],
    )?)
}

/// Cancel a queued or failed job. Website listing jobs can't be cancelled: they keep the
/// public data matching the inventory.
pub fn cancel(conn: &Connection, id: &str) -> AppResult<()> {
    let kind: Option<String> =
        conn.query_row("SELECT kind FROM sync_jobs WHERE id = ?1 AND status IN ('queued', 'failed')", [id], |r| r.get(0)).optional()?;
    match kind.as_deref() {
        None => Err(AppError::Conflict("Only waiting or failed jobs can be cancelled.".into())),
        Some(SHEET) => Err(AppError::Conflict(
            "Website listing jobs keep the website matching your inventory and can't be cancelled. Unpublish the vehicle instead.".into(),
        )),
        Some(_) => {
            conn.execute("UPDATE sync_jobs SET status = 'cancelled', updated_at = ?1 WHERE id = ?2", params![db::now(), id])?;
            Ok(())
        }
    }
}

/// Everything that should be online, queued again (after reconnecting Google, say).
pub fn resync_all(conn: &Connection) -> AppResult<usize> {
    let ids: Vec<String> = {
        let mut st = conn.prepare("SELECT id FROM vehicles WHERE (published = 1 AND status = 'available' AND archived_at IS NULL AND deleted_at IS NULL) OR synced_vin IS NOT NULL")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for id in &ids {
        vehicle_changed(conn, id)?;
    }
    let photos: Vec<String> = {
        let mut st = conn.prepare("SELECT p.id FROM vehicle_photos p JOIN vehicles v ON v.id = p.vehicle_id WHERE v.deleted_at IS NULL AND (p.url_verified_at IS NULL OR p.uploaded_web_sha256 IS NOT p.web_sha256)")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for p in &photos {
        enqueue(conn, PHOTO, p)?;
    }
    // Recalls change now and then: look again weekly.
    let stale: Vec<String> = {
        let week_ago = (chrono::Utc::now() - chrono::Duration::days(7)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
        let mut st = conn.prepare(
            "SELECT id FROM vehicles v WHERE deleted_at IS NULL AND year IS NOT NULL AND make <> '' AND model <> ''
             AND NOT EXISTS (SELECT 1 FROM vehicle_nhtsa n WHERE n.vehicle_id = v.id AND n.fetched_at > ?1)",
        )?;
        st.query_map([week_ago], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for id in &stale {
        enqueue(conn, NHTSA, id)?;
    }
    enqueue(conn, NHTSA_SHEET, "all")?;
    Ok(ids.len() + photos.len() + stale.len() + 1)
}

/// Updating to 0.3.1 brings the inventory already in use up to date (runs once, inside the
/// migration, only for an existing database): every saved VIN decode is read again from NHTSA's
/// stored answer (keeping the values 0.3.0 dropped), recalls and ratings are looked up, Drive
/// folders get their new names, and the website sheet (Photo7…Photo20) and the NHTSA sheet
/// are written again.
/// Updating to 0.3.3: every listed car's website row is sent again, so the Inventory tab gains the
/// rest of each car's details; the NHTSA sheet is made, filled, and the old "All inventory" tab
/// removed from the website spreadsheet.
pub fn upgrade_0_3_3(conn: &Connection) -> AppResult<()> {
    resync_all(conn).map(|_| ())
}

pub fn upgrade_0_3_1(conn: &Connection) -> AppResult<()> {
    let decoded: Vec<(String, String)> = {
        let mut st = conn.prepare(
            "SELECT s.vehicle_id, MAX(s.lookup_id) FROM vehicle_specifications s JOIN vehicles v ON v.id = s.vehicle_id
             WHERE s.source = 'nhtsa' AND s.lookup_id IS NOT NULL AND v.deleted_at IS NULL GROUP BY s.vehicle_id",
        )?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    // Specifications someone already checked against the car stay checked: the decode is the same.
    let checked: Vec<String> = {
        let mut st = conn.prepare("SELECT DISTINCT vehicle_id FROM vehicle_specifications WHERE source = 'nhtsa' AND verified = 1")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for (vehicle, lookup) in &decoded {
        if let Err(e) = crate::vinlog::attach(conn, vehicle, lookup) {
            tracing::warn!("re-reading the VIN decode of {vehicle}: {e}");
        }
    }
    for vehicle in &checked {
        conn.execute("UPDATE vehicle_specifications SET verified = 1 WHERE vehicle_id = ?1 AND source = 'nhtsa'", [vehicle])?;
    }
    let folders: Vec<String> = {
        let mut st = conn.prepare("SELECT id FROM vehicles WHERE drive_folder_id IS NOT NULL AND deleted_at IS NULL")?;
        st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
    };
    for id in &folders {
        enqueue(conn, DRIVE_FOLDER, id)?;
    }
    resync_all(conn)?;
    Ok(())
}

/// When the scheduled full sync last ran.
pub fn last_full_sync(conn: &Connection) -> AppResult<Option<chrono::DateTime<chrono::Utc>>> {
    let at: Option<String> = conn.query_row("SELECT MAX(at) FROM sync_history WHERE kind = ?1", [FULL_SYNC], |r| r.get(0))?;
    Ok(at.and_then(|a| chrono::DateTime::parse_from_rfc3339(&a).ok()).map(|t| t.with_timezone(&chrono::Utc)))
}

/// The scheduled full sync: queue everything again and note that it ran.
pub fn full_sync(conn: &Connection) -> AppResult<usize> {
    let n = resync_all(conn)?;
    conn.execute(
        "INSERT INTO sync_history (id, job_id, kind, target_id, outcome, message, at) VALUES (?1, NULL, ?2, 'all', 'ok', ?3, ?4)",
        params![db::new_id(), FULL_SYNC, format!("{n} items queued"), db::now()],
    )?;
    Ok(n)
}

/// What a job run said.
pub enum Outcome {
    Done(String),
    /// Not ready yet (photos still uploading); try again after the delay without counting.
    Wait(Duration, String),
}

fn backoff(attempts: i64) -> Duration {
    Duration::from_secs((30u64 << attempts.clamp(0, 7) as u32).min(3600))
}

fn finish(core: &Core, id: &str, kind: &str, target: &str, started: &str, r: &AppResult<Outcome>, max_attempts: i64) -> AppResult<()> {
    core.tx(|c| {
        let attempts: i64 = c.query_row("SELECT attempts FROM sync_jobs WHERE id = ?1", [id], |r| r.get(0))?;
        let changed: bool = db::exists(c, "SELECT 1 FROM sync_jobs WHERE id = ?1 AND updated_at > ?2", params![id, started])?;
        let at = |d: Duration| (chrono::Utc::now() + chrono::Duration::from_std(d).unwrap_or_default()).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
        let hist = |outcome: &str, msg: &str| {
            c.execute(
                "INSERT INTO sync_history (id, job_id, kind, target_id, outcome, message, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![db::new_id(), id, kind, target, outcome, msg, db::now()],
            )
        };
        match r {
            Ok(Outcome::Done(msg)) => {
                hist("ok", msg)?;
                // Asked again while running: run once more with the newest state.
                let status = if changed { "queued" } else { "done" };
                c.execute("UPDATE sync_jobs SET status = ?1, last_error = NULL, attempts = 0, updated_at = ?2 WHERE id = ?3", params![status, db::now(), id])?;
            }
            Ok(Outcome::Wait(d, msg)) => {
                c.execute("UPDATE sync_jobs SET status = 'queued', last_error = ?1, next_attempt_at = ?2, updated_at = ?3 WHERE id = ?4", params![msg, at(*d), started, id])?;
            }
            Err(e) => {
                let soft = matches!(e, AppError::Provider { offline: true, .. }) || crate::google::is_not_connected(e);
                let msg = e.to_string();
                if soft {
                    c.execute("UPDATE sync_jobs SET status = 'queued', last_error = ?1, next_attempt_at = ?2, updated_at = ?3 WHERE id = ?4", params![msg, at(Duration::from_secs(120)), started, id])?;
                    hist("retry", &msg)?;
                } else if attempts + 1 >= max_attempts {
                    c.execute("UPDATE sync_jobs SET status = 'failed', attempts = attempts + 1, last_error = ?1, updated_at = ?2 WHERE id = ?3", params![msg, db::now(), id])?;
                    hist("failed", &msg)?;
                    if kind == SHEET {
                        c.execute("UPDATE vehicles SET web_state = 'failed', web_error = ?1 WHERE id = ?2", params![msg, target])?;
                    }
                } else {
                    c.execute(
                        "UPDATE sync_jobs SET status = 'queued', attempts = attempts + 1, last_error = ?1, next_attempt_at = ?2, updated_at = ?3 WHERE id = ?4",
                        params![msg, at(backoff(attempts)), started, id],
                    )?;
                    hist("retry", &msg)?;
                }
            }
        }
        Ok(())
    })
}

/// Run one job. Separated so tests can drive the queue without the background loop.
async fn run_one(core: &Arc<Core>, kind: &str, target: &str) -> AppResult<Outcome> {
    match kind {
        DRIVE_FOLDER => crate::drive_sync::vehicle_folder(core, target).await,
        PHOTO => crate::drive_sync::photo(core, target).await,
        DOCUMENT => crate::drive_sync::document(core, target).await,
        VIN_REPORT => crate::drive_sync::vin_report(core, target).await,
        BACKUP => crate::drive_sync::backup(core, target).await,
        VERIFY => crate::publish::verify_live(core, target).await,
        NHTSA_SHEET => crate::publish::write_nhtsa_sheet(core).await,
        NHTSA => crate::nhtsa::refresh(core, target).await,
        _ => Err(AppError::Other(format!("Unknown job kind {kind}"))),
    }
}

/// Process every job that is due now. Sheet jobs go to Google in one batch.
/// Never write into a folder tree or sheet that's in the Drive trash or out of this Google
/// account's reach (a restored backup, or one trashed by hand): Sheets still accepts writes to a
/// trashed sheet, so nothing would look wrong. Two quick checks; if either fails, move to a usable
/// folder and sheet first. Offline or a Google error: carry on, the jobs report it.
async fn check_google_target(core: &Arc<Core>) {
    let Ok(g) = core.read(crate::settings::google) else { return };
    let usable = async {
        Ok::<_, AppError>(crate::google::usable(core, &g.root_folder_id).await? && crate::google::usable(core, &g.spreadsheet_id).await?)
    };
    if let Ok(false) = usable.await
        && let Err(e) = crate::drive_sync::provision(core).await
    {
        tracing::warn!("checking the Google Drive folder and sheet: {e}");
    }
}

pub async fn run_due(core: &Arc<Core>) -> AppResult<usize> {
    let max_attempts = core.read(|c| Ok(crate::settings::app(c)?.sync_max_attempts as i64))?.max(1);
    let due: Vec<(String, String, String)> = core.tx(|c| {
        // A job "running" here belongs to a run that never finished (the app was closed).
        c.execute(
            "UPDATE sync_jobs SET status = 'queued' WHERE status = 'running' AND updated_at < ?1",
            [(chrono::Utc::now() - chrono::Duration::minutes(30)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()],
        )?;
        let mut st = c.prepare(
            "SELECT id, kind, target_id FROM sync_jobs WHERE status = 'queued' AND next_attempt_at <= ?1 ORDER BY created_at LIMIT 200",
        )?;
        let rows = st.query_map([db::now()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })?;
    if due.is_empty() {
        return Ok(0);
    }
    if due.iter().any(|(_, k, _)| ![VERIFY, NHTSA].contains(&k.as_str())) && crate::google::connected(core) {
        check_google_target(core).await;
    }
    let started = db::now();
    core.tx(|c| {
        for (id, _, _) in &due {
            c.execute("UPDATE sync_jobs SET status = 'running' WHERE id = ?1", [id])?;
        }
        Ok(())
    })?;
    // Folders and photos first: listings wait for their photos.
    let order = [DRIVE_FOLDER, PHOTO, DOCUMENT, VIN_REPORT, BACKUP, VERIFY, NHTSA];
    for kind in order {
        for (id, k, target) in due.iter().filter(|(_, k, _)| k == kind) {
            let r = run_one(core, k, target).await;
            if let Err(e) = &r {
                tracing::warn!("{}: {e}", label(k));
            }
            finish(core, id, k, target, &started, &r, max_attempts)?;
            core.emit("sync", Some(target));
        }
    }
    let sheet: Vec<&(String, String, String)> = due.iter().filter(|(_, k, _)| k == SHEET).collect();
    if !sheet.is_empty() {
        let targets: Vec<String> = sheet.iter().map(|(_, _, t)| t.clone()).collect();
        let results = crate::publish::reconcile(core, &targets).await;
        for (id, k, target) in sheet {
            let r = match &results {
                Ok(map) => map
                    .get(target)
                    .map(|r| match r {
                        Ok(o) => Ok(match o {
                            Outcome::Done(m) => Outcome::Done(m.clone()),
                            Outcome::Wait(d, m) => Outcome::Wait(*d, m.clone()),
                        }),
                        Err(e) => Err(AppError::provider(e.clone())),
                    })
                    .unwrap_or_else(|| Ok(Outcome::Done("Nothing to change".into()))),
                Err(e) => Err(match e {
                    AppError::Provider { message, offline } => AppError::Provider { message: message.clone(), offline: *offline },
                    other => AppError::Other(other.to_string()),
                }),
            };
            finish(core, id, k, target, &started, &r, max_attempts)?;
            core.emit("vehicles", Some(target));
        }
    }
    // Last, so it sees what the jobs above changed.
    for (id, k, target) in due.iter().filter(|(_, k, _)| k == NHTSA_SHEET) {
        let r = run_one(core, k, target).await;
        if let Err(e) = &r {
            tracing::warn!("{}: {e}", label(k));
        }
        finish(core, id, k, target, &started, &r, max_attempts)?;
    }
    core.emit("sync", None);
    Ok(due.len())
}

/// The background loop: runs due jobs, then sleeps until woken or the next interval.
pub async fn worker(core: Arc<Core>) {
    loop {
        let app = core.read(crate::settings::app).unwrap_or_default();
        let last = core.read(last_full_sync).unwrap_or(None);
        let full = app.sync_schedule.is_due(last, chrono::Local::now());
        if full && let Err(e) = core.tx(full_sync) {
            tracing::warn!("full sync: {e}");
        }
        // With "send right away" off, the schedule is the only time changes go out, so it sends
        // everything due (a pass takes at most 200 jobs; ones that can't go yet wait for later).
        if app.auto_sync || full {
            loop {
                match run_due(&core).await {
                    Ok(n) if full && !app.auto_sync && n >= 200 => continue,
                    Ok(_) => break,
                    Err(e) => {
                        tracing::warn!("sync: {e}");
                        break;
                    }
                }
            }
        }
        // Backups don't depend on sync being on.
        if let Err(e) = crate::backup_jobs::maybe_auto_backup(&core) {
            tracing::warn!("auto backup: {e}");
        }
        // Changes wake the worker at once; this only picks up retries that have come due.
        let wait = Duration::from_secs(20);
        tokio::select! {
            _ = core.sync_wake.notified() => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enqueue_coalesces_and_retry_resets() {
        let conn = db::open_memory().unwrap();
        enqueue(&conn, PHOTO, "p1").unwrap();
        enqueue(&conn, PHOTO, "p1").unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM sync_jobs", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        conn.execute("UPDATE sync_jobs SET status = 'failed', attempts = 9", []).unwrap();
        enqueue(&conn, PHOTO, "p1").unwrap();
        let (s, a): (String, i64) = conn.query_row("SELECT status, attempts FROM sync_jobs", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((s.as_str(), a), ("queued", 0));
        conn.execute("UPDATE sync_jobs SET status = 'done'", []).unwrap();
        enqueue(&conn, PHOTO, "p1").unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM sync_jobs", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "a finished job stays in history; new work gets a new job");
    }

    #[test]
    fn listing_jobs_cannot_be_cancelled() {
        let conn = db::open_memory().unwrap();
        enqueue(&conn, SHEET, "v1").unwrap();
        let id: String = conn.query_row("SELECT id FROM sync_jobs", [], |r| r.get(0)).unwrap();
        assert!(cancel(&conn, &id).is_err());
    }

    #[test]
    fn full_sync_queues_the_tab_and_is_remembered() {
        let conn = db::open_memory().unwrap();
        assert!(last_full_sync(&conn).unwrap().is_none());
        full_sync(&conn).unwrap();
        assert!(
            db::exists(&conn, "SELECT 1 FROM sync_jobs WHERE kind = ?1 AND target_id = 'all' AND status = 'queued'", [NHTSA_SHEET])
                .unwrap()
        );
        assert!(last_full_sync(&conn).unwrap().is_some_and(|t| (chrono::Utc::now() - t).num_seconds() < 60));
        assert_eq!(history(&conn, 5).unwrap()[0]["label"], "Scheduled full sync");
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(0), Duration::from_secs(30));
        assert_eq!(backoff(3), Duration::from_secs(240));
        assert_eq!(backoff(20), Duration::from_secs(3600));
    }
}
