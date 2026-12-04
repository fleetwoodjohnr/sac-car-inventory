//! Backup scheduling and history around [`crate::backup`]: automatic and manual backups,
//! optional copies to the Google Drive "Backups" folder, and restores. Backups hold the
//! database, photos, documents and templates; never passwords or Google tokens (those live
//! in the OS keyring, so a restored copy reconnects Google once).

use crate::audit::{self, Actor};
use crate::backup;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::Core;
use rusqlite::params;
use std::path::Path;

fn record(core: &Core, path: &Path, reason: &str, who: &Actor) -> AppResult<()> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) as i64;
    let sha = backup::file_sha256(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    core.tx(|c| {
        c.execute(
            "INSERT INTO backup_history (id, at, reason, file_name, size, sha256, destination, ok) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'local', 1)",
            params![db::new_id(), db::now(), reason, name, size, sha],
        )?;
        audit::record(c, who, "backup.create", None, &format!("Backup {name} ({reason})"), None, None)?;
        if crate::settings::app(c)?.backup_to_drive {
            crate::sync::enqueue(c, crate::sync::BACKUP, &name)?;
        }
        Ok(())
    })
}

pub fn maybe_auto_backup(core: &Core) -> AppResult<()> {
    let app = core.read(crate::settings::app)?;
    if !app.backup_auto {
        return Ok(());
    }
    let made = core.read(|c| backup::auto_backup_if_due(c, &core.paths, app.backup_interval_hours as i64, app.backup_keep as usize))?;
    if let Some(p) = made {
        record(core, &p, "auto", &Actor::system())?;
    }
    Ok(())
}

pub fn create(core: &Core, who: &Actor, reason: &str) -> AppResult<std::path::PathBuf> {
    let p = core.read(|c| backup::create(c, &core.paths, reason))?;
    record(core, &p, reason, who)?;
    Ok(p)
}

/// A backup file in the backups folder, by name (never a path from outside it).
pub fn path_of(core: &Core, name: &str) -> AppResult<std::path::PathBuf> {
    if name.contains(['/', '\\']) || name.starts_with('.') || !name.ends_with(".zip") {
        return Err(AppError::msg("Unknown backup."));
    }
    let p = core.paths.backups().join(name);
    if !p.exists() {
        return Err(AppError::not_found("That backup"));
    }
    Ok(p)
}

pub fn restore(core: &Core, who: &Actor, zip: &Path) -> AppResult<backup::Manifest> {
    // Check before closing anything: a bad file leaves everything as it was.
    backup::read_manifest(zip)?;
    let m = core.restore(zip)?;
    core.tx(|c| {
        audit::record(c, who, "backup.restore", None, &format!("Restored the backup from {} ({})", m.created_at, m.reason), None, None)?;
        // A restored copy may be on a new computer: put everything online again.
        crate::sync::resync_all(c)?;
        Ok(())
    })?;
    core.sync_wake.notify_one();
    Ok(m)
}

pub fn history(core: &Core) -> AppResult<Vec<serde_json::Value>> {
    core.read(|c| {
        let mut st = c.prepare("SELECT at, reason, file_name, size, destination, drive_file_id, ok, error FROM backup_history ORDER BY at DESC LIMIT 200")?;
        let rows = st.query_map([], |r| {
            Ok(serde_json::json!({"at": r.get::<_, String>(0)?, "reason": r.get::<_, String>(1)?, "file_name": r.get::<_, String>(2)?, "size": r.get::<_, i64>(3)?, "destination": r.get::<_, String>(4)?, "drive_file_id": r.get::<_, Option<String>>(5)?, "ok": r.get::<_, bool>(6)?, "error": r.get::<_, Option<String>>(7)?}))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_restore_round_trip_with_photos() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::open(crate::state::Paths::new(dir.path().join("data")), std::sync::Arc::new(crate::state::NoHost)).unwrap();
        let who = Actor::system();
        let v = core
            .tx(|c| crate::vehicles::create(c, &who, &crate::vehicles::Input { make: Some("Honda".into()), ..Default::default() }))
            .unwrap();
        std::fs::create_dir_all(core.paths.photos().join(&v.id)).unwrap();
        std::fs::write(core.paths.photos().join(&v.id).join("x.jpg"), b"jpeg").unwrap();
        let zip = create(&core, &who, "manual").unwrap();
        core.tx(|c| crate::vehicles::update(c, &who, &v.id, &crate::vehicles::Input { make: Some("Ford".into()), ..Default::default() }))
            .unwrap();
        std::fs::remove_dir_all(core.paths.photos().join(&v.id)).unwrap();
        restore(&core, &who, &zip).unwrap();
        assert_eq!(core.read(|c| crate::vehicles::get(c, &v.id)).unwrap().make, "Honda");
        assert!(core.paths.photos().join(&v.id).join("x.jpg").exists());
        assert!(path_of(&core, "../etc/passwd").is_err());
        assert!(restore(&core, &who, &dir.path().join("nope.zip")).is_err());
    }
}
