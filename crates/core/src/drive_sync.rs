//! Google Drive work for the sync queue: the folder tree, vehicle folders, photos, documents,
//! VIN reports and backups. Only website photos are shared publicly; everything else stays
//! private to the dealership's account.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::google;
use crate::settings;
use crate::state::Core;
use crate::sync::Outcome;
use rusqlite::{OptionalExtension, params};
use std::sync::Arc;
use std::time::Duration;

pub const ROOT_NAME: &str = "Surratt Auto Inventory";

/// Make sure there is exactly one Drive folder tree and one website sheet: keep the ones in use
/// while they're still there (not in the Drive trash, reachable with this Google account), else
/// reuse the ones this app made before (a fresh start, a reinstall, a restore), else create them.
/// Moving away from a folder or sheet that was in use re-sends everything there and leaves a
/// notice for Settings → Google. Runs after sign-in, from the Create/Check buttons, after a
/// restore, and when a sync pass finds the folder or sheet gone.
pub async fn provision(core: &Arc<Core>) -> AppResult<settings::Google> {
    let _one = core.google.provisioning.lock().await;
    let before = core.read(settings::google)?;
    let root = if google::usable(core, &before.root_folder_id).await? {
        Some(before.root_folder_id.clone())
    } else {
        google::find_file(core, ROOT_NAME, google::FOLDER_MIME, None).await?
    };
    setup_folders(core, ROOT_NAME, root.as_deref()).await?;
    let g = core.read(settings::google)?;
    if !google::usable(core, &g.spreadsheet_id).await? {
        let found = google::find_file(core, crate::publish::SHEET_NAME, google::SHEET_MIME, Some(&g.root_folder_id)).await?;
        let (g, what) = match found {
            Some(id) => (crate::publish::select_sheet(core, &id, "Inventory").await?, "Using the existing inventory sheet"),
            None => (crate::publish::create_inventory_sheet(core, crate::publish::SHEET_NAME).await?, "Created the inventory sheet"),
        };
        core.tx(|c| {
            crate::audit::record(
                c,
                &crate::audit::Actor::system(),
                "google.sheet_create",
                None,
                &format!("{what} “{}”", g.spreadsheet_name),
                None,
                None,
            )
        })?;
    }
    let after = core.read(settings::google)?;
    let moved = |was: &str, now: &str| !was.is_empty() && was != now;
    if moved(&before.root_folder_id, &after.root_folder_id) || moved(&before.spreadsheet_id, &after.spreadsheet_id) {
        let notice = format!(
            "The Google Drive folder or website sheet the app was using is in the Drive trash or can't be reached with this Google account, so the app now uses the folder “{}” and the sheet “{}”. Photos and website rows are being sent there. If your website reads the old sheet, point it at this one.",
            after.root_folder_name, after.spreadsheet_name
        );
        core.tx(|c| {
            let mut g = settings::google(c)?;
            g.notice = notice.clone();
            settings::save_google(c, &g)?;
            crate::audit::record(c, &crate::audit::Actor::system(), "google.switched", None, &notice, None, None)?;
            c.execute(
                "INSERT INTO sync_history (id, job_id, kind, target_id, outcome, message, at) VALUES (?1, NULL, ?2, 'all', 'ok', ?3, ?4)",
                params![db::new_id(), crate::sync::GOOGLE_CHECK, notice, db::now()],
            )?;
            crate::sync::resync_all(c).map(|_| ())
        })?;
    }
    core.sync_wake.notify_one();
    core.emit("google", None);
    core.read(settings::google)
}

/// Create (or find) the folder tree: <root>/Vehicles, /Backups, /Archived Vehicles. Moving to a
/// different root re-uploads every vehicle's files there; checking the same root changes nothing.
pub async fn setup_folders(core: &Core, root_name: &str, existing_root: Option<&str>) -> AppResult<settings::Google> {
    let root = match existing_root {
        Some(id) => {
            let m = google::file_meta(core, id).await?;
            if m["mimeType"] != google::FOLDER_MIME || m["capabilities"]["canAddChildren"] != true {
                return Err(AppError::msg(
                    "The app can't add files to that folder. Choose a folder the app created, or let it create a new one.",
                ));
            }
            id.to_string()
        }
        None => google::create_folder(core, root_name, None).await?,
    };
    let vehicles = google::ensure_folder(core, "Vehicles", &root).await?;
    let backups = google::ensure_folder(core, "Backups", &root).await?;
    let archive = google::ensure_folder(core, "Archived Vehicles", &root).await?;
    let name = google::file_meta(core, &root).await?["name"].as_str().unwrap_or(root_name).to_string();
    core.tx(|c| {
        let mut g = settings::google(c)?;
        let moved = g.root_folder_id != root;
        g.root_folder_id = root.clone();
        g.root_folder_name = name.clone();
        g.vehicles_folder_id = vehicles.clone();
        g.backups_folder_id = backups.clone();
        g.archive_folder_id = archive.clone();
        settings::save_google(c, &g)?;
        if !moved {
            // Same tree, checked again: nothing to redo.
            return Ok(g);
        }
        // Vehicles' folders belong to the old tree; make them again under the new one.
        c.execute("UPDATE vehicles SET drive_folder_id = NULL", [])?;
        c.execute("DELETE FROM google_drive_files WHERE kind LIKE 'folder:%'", [])?;
        c.execute("UPDATE vehicle_photos SET drive_original_id = NULL, drive_web_id = NULL, uploaded_web_sha256 = NULL, public_url = NULL, url_verified_at = NULL", [])?;
        crate::sync::resync_all(c)?;
        let ids: Vec<String> = c.prepare("SELECT id FROM vehicles WHERE deleted_at IS NULL")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in ids {
            crate::sync::enqueue(c, crate::sync::DRIVE_FOLDER, &id)?;
        }
        crate::audit::record(c, &crate::audit::Actor::system(), "google.drive_folder", None, &format!("Inventory folder set to “{name}”"), None, None)?;
        Ok(g)
    })
}

/// Read+write test: create, read back and trash a small file in the inventory folder.
pub async fn test_drive(core: &Core) -> AppResult<String> {
    let g = core.read(settings::google)?;
    if g.root_folder_id.is_empty() {
        return Err(google::not_set_up());
    }
    let id = google::upload(core, ".sac-connection-test.txt", "text/plain", b"connection test", &g.root_folder_id).await?;
    let back = google::download(core, &id).await?;
    google::trash(core, &id).await?;
    if back != b"connection test" {
        return Err(AppError::provider("Google Drive returned different content than was written."));
    }
    Ok(format!("Wrote, read and removed a test file in “{}”.", g.root_folder_name))
}

/// "SA1001 2019 Nissan Sentra": stock number, then year, make and model.
fn folder_name(v: &crate::vehicles::Vehicle) -> String {
    let title = crate::vehicles::title_of(v.year, &v.make, &v.model, "");
    let name = if title.is_empty() { v.stock_number.clone() } else { format!("{} {title}", v.stock_number) };
    name.replace(['/', '\\'], "-")
}

fn sub(core: &Core, vehicle_id: &str, kind: &str) -> AppResult<Option<String>> {
    core.read(|c| {
        Ok(c.query_row(
            "SELECT drive_id FROM google_drive_files WHERE vehicle_id = ?1 AND kind = ?2",
            params![vehicle_id, format!("folder:{kind}")],
            |r| r.get(0),
        )
        .optional()?)
    })
}

/// Make sure the vehicle's folder exists, has its current name, and sits under Vehicles (on
/// the lot) or Archived Vehicles (archived/deleted). Returns the folder id.
pub async fn ensure_vehicle_folder(core: &Core, vehicle_id: &str) -> AppResult<String> {
    let g = core.read(settings::google)?;
    if g.vehicles_folder_id.is_empty() {
        return Err(google::not_set_up());
    }
    let v = core.read(|c| crate::vehicles::get(c, vehicle_id))?;
    let name = folder_name(&v);
    let parent = if v.on_lot() { &g.vehicles_folder_id } else { &g.archive_folder_id };
    let folder = match &v.drive_folder_id {
        Some(id) => {
            // Only a folder that is really gone (not found or trashed) is made again; an outage
            // or rate limit is an error and the job retries, so no duplicate folder appears.
            let m = match google::file_meta(core, id).await {
                Err(AppError::NotFound(_)) => None,
                other => Some(other?),
            };
            match m {
                Some(m) if m["trashed"] != true => {
                    let parents: Vec<String> = m["parents"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let rename = (m["name"].as_str() != Some(name.as_str())).then_some(name.as_str());
                    let moved = !parents.iter().any(|p| p == parent);
                    if rename.is_some() || moved {
                        let remove = parents.join(",");
                        google::update_file(
                            core,
                            id,
                            rename,
                            moved.then_some(parent.as_str()),
                            (moved && !remove.is_empty()).then_some(remove.as_str()),
                        )
                        .await?;
                    }
                    id.clone()
                }
                _ => {
                    // Trashed or gone: start a fresh folder; its contents upload again.
                    core.tx(|c| {
                        c.execute("DELETE FROM google_drive_files WHERE vehicle_id = ?1", [vehicle_id])?;
                        c.execute("UPDATE vehicle_photos SET drive_original_id = NULL, drive_web_id = NULL, uploaded_web_sha256 = NULL WHERE vehicle_id = ?1", [vehicle_id])?;
                        Ok(())
                    })?;
                    google::create_folder(core, &name, Some(parent)).await?
                }
            }
        }
        None => google::create_folder(core, &name, Some(parent)).await?,
    };
    // Subfolders, created once and remembered by id (so renames never break them).
    let mut ids = vec![];
    for (kind, label, within) in [
        ("photos", "Photos", None),
        ("photos_original", "Original", Some("photos")),
        ("photos_web", "Website", Some("photos")),
        ("documents", "Documents", None),
        ("buyers_guide", "Buyers Guide", Some("documents")),
        ("vin", "VIN Information", None),
    ] {
        if let Some(id) = sub(core, vehicle_id, kind)? {
            ids.push((kind, id));
            continue;
        }
        let parent_id = match within {
            Some(p) => ids.iter().find(|(k, _)| *k == p).map(|(_, id)| id.clone()).unwrap_or_else(|| folder.clone()),
            None => folder.clone(),
        };
        let id = google::ensure_folder(core, label, &parent_id).await?;
        core.tx(|c| {
            c.execute(
                "INSERT OR REPLACE INTO google_drive_files (drive_id, kind, name, parent_id, vehicle_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, format!("folder:{kind}"), label, parent_id, vehicle_id, db::now()],
            )?;
            Ok(())
        })?;
        ids.push((kind, id));
    }
    core.tx(|c| {
        let n =
            c.execute("UPDATE vehicles SET drive_folder_id = ?1 WHERE id = ?2 AND drive_folder_id IS NOT ?1", params![folder, vehicle_id])?;
        if n > 0 {
            // The tab links each vehicle's folder.
            crate::sync::enqueue(c, crate::sync::ALL_TAB, "all")?;
        }
        Ok(())
    })?;
    Ok(folder)
}

pub async fn vehicle_folder(core: &Arc<Core>, vehicle_id: &str) -> AppResult<Outcome> {
    if core.read(|c| db::exists(c, "SELECT 1 FROM vehicles WHERE id = ?1", [vehicle_id]))? {
        ensure_vehicle_folder(core, vehicle_id).await?;
        Ok(Outcome::Done("Folder ready".into()))
    } else {
        Ok(Outcome::Done("Vehicle no longer exists".into()))
    }
}

async fn subfolder(core: &Core, vehicle_id: &str, kind: &str) -> AppResult<String> {
    if let Some(id) = sub(core, vehicle_id, kind)? {
        return Ok(id);
    }
    ensure_vehicle_folder(core, vehicle_id).await?;
    sub(core, vehicle_id, kind)?.ok_or_else(|| AppError::Other("The vehicle's Drive folder is incomplete.".into()))
}

/// Upload a photo: the original (private) once, the website copy (public) whenever it changes,
/// then check the public address really serves the image without signing in.
pub async fn photo(core: &Arc<Core>, photo_id: &str) -> AppResult<Outcome> {
    type Row = (String, String, String, String, Option<String>, Option<String>, Option<String>, String);
    let row: Option<Row> = core.read(|c| {
        Ok(c.query_row(
            "SELECT vehicle_id, original_file, web_file, web_sha256, drive_original_id, drive_web_id, uploaded_web_sha256, original_name FROM vehicle_photos WHERE id = ?1",
            [photo_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )
        .optional()?)
    })?;
    let Some((vehicle_id, orig, web, web_sha, drive_orig, drive_web, uploaded, name)) = row else {
        return Ok(Outcome::Done("Photo was deleted".into()));
    };
    if drive_orig.is_none() {
        let folder = subfolder(core, &vehicle_id, "photos_original").await?;
        let bytes = std::fs::read(core.paths.inside(&orig)?)?;
        let mime = match orig.rsplit('.').next() {
            Some("png") => "image/png",
            Some("webp") => "image/webp",
            _ => "image/jpeg",
        };
        let fname = if name.is_empty() { orig.rsplit('/').next().unwrap_or("photo").to_string() } else { name.clone() };
        let id = google::upload(core, &fname, mime, &bytes, &folder).await?;
        core.tx(|c| Ok(c.execute("UPDATE vehicle_photos SET drive_original_id = ?1 WHERE id = ?2", params![id, photo_id])?))?;
    }
    let mut web_id = drive_web.clone();
    if uploaded.as_deref() != Some(web_sha.as_str()) || drive_web.is_none() {
        // A new file (new address) for every new rendering, so the website can't show a cached
        // old image; the previous one is removed after.
        let folder = subfolder(core, &vehicle_id, "photos_web").await?;
        let bytes = std::fs::read(core.paths.inside(&web)?)?;
        let id = google::upload(core, web.rsplit('/').next().unwrap_or("photo.jpg"), "image/jpeg", &bytes, &folder).await?;
        google::share_public(core, &id).await?;
        core.tx(|c| {
            c.execute("UPDATE vehicle_photos SET drive_web_id = ?1, uploaded_web_sha256 = ?2, public_url = NULL, url_verified_at = NULL WHERE id = ?3", params![id, web_sha, photo_id])?;
            c.execute("INSERT OR REPLACE INTO google_drive_files (drive_id, kind, name, parent_id, vehicle_id, local_ref, public, created_at) VALUES (?1, 'photo_web', ?2, ?3, ?4, ?5, 1, ?6)", params![id, web, folder, vehicle_id, photo_id, db::now()])?;
            Ok(())
        })?;
        if let Some(old) = &drive_web {
            let _ = google::trash(core, old).await;
        }
        web_id = Some(id);
    }
    let web_id = web_id.ok_or_else(|| AppError::Other("No website copy id".into()))?;
    match google::public_image_url(core, &web_id).await {
        Some(url) => {
            core.tx(|c| {
                c.execute(
                    "UPDATE vehicle_photos SET public_url = ?1, url_verified_at = ?2 WHERE id = ?3",
                    params![url, db::now(), photo_id],
                )?;
                crate::sync::vehicle_changed(c, &vehicle_id)
            })?;
            Ok(Outcome::Done("Uploaded; public address checked".into()))
        }
        None => Err(AppError::provider("The photo uploaded, but its public address doesn't show the image yet. Will check again.")),
    }
}

pub async fn document(core: &Arc<Core>, doc_id: &str) -> AppResult<Outcome> {
    let row: Option<(String, String, String, String, Option<String>)> = core.read(|c| {
        Ok(c.query_row("SELECT vehicle_id, kind, file, file_name, drive_file_id FROM vehicle_documents WHERE id = ?1", [doc_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?)
    })?;
    let Some((vehicle_id, kind, file, name, drive)) = row else { return Ok(Outcome::Done("Document was removed".into())) };
    if drive.is_some() {
        return Ok(Outcome::Done("Already in Drive".into()));
    }
    let folder = subfolder(core, &vehicle_id, if kind.starts_with("buyers_guide") { "buyers_guide" } else { "documents" }).await?;
    let bytes = std::fs::read(core.paths.inside(&file)?)?;
    let mime = if name.ends_with(".pdf") {
        "application/pdf"
    } else if name.ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    let id = google::upload(core, &name, mime, &bytes, &folder).await?;
    core.tx(|c| Ok(c.execute("UPDATE vehicle_documents SET drive_file_id = ?1 WHERE id = ?2", params![id, doc_id])?))?;
    Ok(Outcome::Done(format!("Uploaded {name}")))
}

pub async fn vin_report(core: &Arc<Core>, lookup_id: &str) -> AppResult<Outcome> {
    let l = crate::vinlog::get(core, lookup_id)?;
    let Some(vehicle_id) = l.vehicle_id.clone() else { return Ok(Outcome::Done("Lookup isn't attached to a vehicle".into())) };
    if core.read(|c| db::exists(c, "SELECT 1 FROM google_drive_files WHERE local_ref = ?1 AND kind = 'vin_json'", [lookup_id]))? {
        return Ok(Outcome::Done("Already in Drive".into()));
    }
    let folder = subfolder(core, &vehicle_id, "vin").await?;
    let stamp = l.requested_at.get(..10).unwrap_or("").to_string();
    let raw = core.read(|c| crate::vinlog::raw(c, lookup_id)).unwrap_or_else(|_| "{}".into());
    let json_id =
        google::upload(core, &format!("VIN {} {stamp} NHTSA response.json", l.vin), "application/json", raw.as_bytes(), &folder).await?;
    google::upload(core, &format!("VIN {} {stamp} specifications.csv", l.vin), "text/csv", &crate::vinlog::csv(&l)?, &folder).await?;
    core.tx(|c| {
        c.execute("INSERT OR REPLACE INTO google_drive_files (drive_id, kind, name, parent_id, vehicle_id, local_ref, created_at) VALUES (?1, 'vin_json', ?2, ?3, ?4, ?5, ?6)", params![json_id, l.vin, folder, vehicle_id, lookup_id, db::now()])?;
        Ok(())
    })?;
    Ok(Outcome::Done("VIN report saved to Drive".into()))
}

/// Upload a local backup (target = its file name in the backups folder).
pub async fn backup(core: &Arc<Core>, file_name: &str) -> AppResult<Outcome> {
    if file_name.contains('/') || file_name.contains('\\') || !file_name.ends_with(".zip") {
        return Err(AppError::Other("Bad backup name".into()));
    }
    let path = core.paths.backups().join(file_name);
    if !path.exists() {
        return Ok(Outcome::Done("Backup no longer exists locally".into()));
    }
    let g = core.read(settings::google)?;
    if g.backups_folder_id.is_empty() {
        return Err(google::not_set_up());
    }
    let bytes = std::fs::read(&path)?;
    let sha = crate::backup::file_sha256(&path)?;
    let id = google::upload(core, file_name, "application/zip", &bytes, &g.backups_folder_id).await?;
    core.tx(|c| {
        c.execute(
            "INSERT INTO backup_history (id, at, reason, file_name, size, sha256, destination, drive_file_id, ok) VALUES (?1, ?2, 'upload', ?3, ?4, ?5, 'drive', ?6, 1)",
            params![db::new_id(), db::now(), file_name, bytes.len() as i64, sha, id],
        )?;
        crate::audit::record(c, &crate::audit::Actor::system(), "backup.upload", None, &format!("Uploaded backup {file_name} to Google Drive"), None, None)
    })?;
    Ok(Outcome::Done("Backup uploaded".into()))
}

/// Trash a deleted photo's Drive copies. Best effort.
/// ponytail: fire-and-forget; if offline at that moment the Drive copies stay (the website one
/// stays shared). Queue it as a job if that ever matters.
pub fn trash_later(core: &Arc<Core>, ids: (Option<String>, Option<String>)) {
    let core = core.clone();
    tokio::spawn(async move {
        for id in [ids.0, ids.1].into_iter().flatten() {
            if let Err(e) = google::trash(&core, &id).await {
                tracing::warn!("couldn't remove a deleted photo from Drive: {e}");
            }
        }
    });
}

pub const RECHECK: Duration = Duration::from_secs(60);

#[cfg(test)]
mod tests {
    #[test]
    fn vehicle_folders_are_named_stock_then_year_make_model() {
        let conn = crate::db::open_memory().unwrap();
        let who = crate::audit::Actor::system();
        let input = crate::vehicles::Input {
            stock_number: Some("SA1001".into()),
            year: Some(Some(2019)),
            make: Some("Nissan".into()),
            model: Some("Sentra".into()),
            trim: Some("SV".into()),
            ..Default::default()
        };
        let v = crate::vehicles::create(&conn, &who, &input).unwrap();
        assert_eq!(super::folder_name(&v), "SA1001 2019 Nissan Sentra");
        let bare =
            crate::vehicles::create(&conn, &who, &crate::vehicles::Input { stock_number: Some("SA1002".into()), ..Default::default() })
                .unwrap();
        assert_eq!(super::folder_name(&bare), "SA1002");
    }
}
