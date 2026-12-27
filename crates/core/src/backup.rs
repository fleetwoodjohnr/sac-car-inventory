//! Backups: a consistent SQLite snapshot (`VACUUM INTO`) plus documents and attachments plus a manifest with
//! SHA-256 checksums, in one zip. Restores are verified (checksums, integrity_check,
//! foreign_key_check, schema version) in a scratch folder before anything is replaced.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::Paths;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "sac-inventory-backup";
pub const FORMAT_VERSION: u32 = 1;
pub const DB_NAME: &str = "inventory.db";
/// Data folders a backup carries (recursively).
pub const DATA_DIRS: [&str; 3] = ["photos", "documents", "templates"];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub format: String,
    pub format_version: u32,
    pub app_version: String,
    pub schema_version: i64,
    pub created_at: String,
    pub reason: String,
    pub files: Vec<ManifestFile>,
}

#[derive(Serialize, Clone, Debug)]
pub struct BackupInfo {
    pub path: String,
    pub file_name: String,
    pub size: u64,
    pub manifest: Option<Manifest>,
    pub error: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(p: &Path) -> AppResult<(String, u64)> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        h.update(&buf[..n]);
    }
    Ok((hex(&h.finalize()), size))
}

fn stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ").to_string()
}

/// Sign-ins aren't part of a backup: restoring one must not sign a lost phone or a removed session
/// back in. Overwritten rather than just unlinked, so nothing is left in the file.
fn forget_sessions(conn: &Connection) -> AppResult<()> {
    Ok(conn.execute_batch("PRAGMA secure_delete = ON; DELETE FROM user_sessions;")?)
}

/// Write a backup zip into `dir` (file name derived from reason + time) and return its path.
pub fn create(conn: &Connection, paths: &Paths, reason: &str) -> AppResult<PathBuf> {
    let dir = paths.backups();
    std::fs::create_dir_all(&dir)?;
    let out = dir.join(format!("{reason}-{}.zip", stamp()));
    create_at(conn, paths, &out, reason)?;
    Ok(out)
}

/// Write a backup zip to an exact path (manual backups chosen in a save dialog).
pub fn create_at(conn: &Connection, paths: &Paths, out: &Path, reason: &str) -> AppResult<Manifest> {
    let parent = out.parent().ok_or_else(|| AppError::Other("Invalid backup path.".into()))?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".sac-backup-tmp-{}", stamp()));
    std::fs::create_dir_all(&tmp)?;
    let result = (|| {
        let snap = tmp.join(DB_NAME);
        conn.execute("VACUUM INTO ?1", [snap.to_string_lossy()])?;
        forget_sessions(&Connection::open(&snap)?)?;
        let mut entries: Vec<(String, PathBuf)> = vec![(DB_NAME.into(), snap)];
        for dir in DATA_DIRS {
            walk(&paths.root.join(dir), dir, &mut entries)?;
        }
        let mut files = Vec::new();
        for (name, path) in &entries {
            let (sha256, size) = sha256_file(path)?;
            files.push(ManifestFile { path: name.clone(), sha256, size });
        }
        let manifest = Manifest {
            format: FORMAT.into(),
            format_version: FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").into(),
            schema_version: db::user_version(conn)?,
            created_at: db::now(),
            reason: reason.into(),
            files,
        };
        let partial = out.with_extension("partial");
        {
            let f = std::fs::File::create(&partial)?;
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            z.start_file("manifest.json", opts).map_err(zip_err)?;
            z.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
            for (name, path) in &entries {
                z.start_file(name.as_str(), opts).map_err(zip_err)?;
                std::io::copy(&mut std::fs::File::open(path)?, &mut z)?;
            }
            z.finish().map_err(zip_err)?.sync_all()?;
        }
        std::fs::rename(&partial, out)?;
        Ok(manifest)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn zip_err(e: zip::result::ZipError) -> AppError {
    AppError::Other(format!("Backup archive error: {e}"))
}

pub fn read_manifest(zip_path: &Path) -> AppResult<Manifest> {
    let mut z =
        zip::ZipArchive::new(std::fs::File::open(zip_path)?).map_err(|_| AppError::msg("This file is not a valid backup archive."))?;
    let mut s = String::new();
    z.by_name("manifest.json")
        .map_err(|_| AppError::msg("This archive has no backup manifest; it was not made by the Inventory Manager."))?
        .read_to_string(&mut s)?;
    let m: Manifest = serde_json::from_str(&s).map_err(|e| AppError::msg(format!("Backup manifest is unreadable: {e}")))?;
    if m.format != FORMAT {
        return Err(AppError::msg("This archive is not an Inventory Manager backup."));
    }
    if m.format_version > FORMAT_VERSION {
        return Err(AppError::msg("This backup was made by a newer version of the app. Update the app to restore it."));
    }
    Ok(m)
}

/// Extract into `scratch`, verify everything, and upgrade the copy to the current schema.
/// Returns the manifest; `scratch` then holds the database, `documents/` and `attachments/`.
pub fn verify_and_extract(zip_path: &Path, scratch: &Path) -> AppResult<Manifest> {
    let m = read_manifest(zip_path)?;
    if !m.files.iter().any(|f| f.path == DB_NAME) {
        return Err(AppError::msg("Backup is missing its database."));
    }
    for d in DATA_DIRS {
        std::fs::create_dir_all(scratch.join(d))?;
    }
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip_path)?).map_err(zip_err)?;
    for f in &m.files {
        let rel = Path::new(&f.path);
        let normal = rel.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        let safe = f.path == DB_NAME
            || (normal
                && DATA_DIRS.iter().any(|d| rel.starts_with(d))
                && rel.file_name().is_some_and(|n| !n.to_string_lossy().starts_with('.')));
        if !safe || f.path.contains("..") || f.path.contains('\\') {
            return Err(AppError::msg(format!("Backup contains an unexpected path: {}", f.path)));
        }
        let dest = scratch.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        {
            let mut entry = z.by_name(&f.path).map_err(|_| AppError::msg(format!("Backup is incomplete: {} is missing.", f.path)))?;
            let mut out = std::fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
        }
        let (sha, size) = sha256_file(&dest)?;
        if sha != f.sha256 || size != f.size {
            return Err(AppError::msg(format!("Backup is damaged: checksum mismatch for {}.", f.path)));
        }
    }
    let mut conn = Connection::open(scratch.join(DB_NAME))?;
    let ok: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(AppError::msg(format!("Backup database failed its integrity check: {ok}")));
    }
    if db::user_version(&conn)? > db::schema_version() {
        return Err(AppError::msg("This backup was made by a newer version of the app. Update the app to restore it."));
    }
    db::configure(&conn)?;
    let fk: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if fk > 0 {
        return Err(AppError::msg("Backup database has broken references and cannot be restored safely."));
    }
    db::migrate(&mut conn, |_, _| Ok(()))?;
    forget_sessions(&conn)?; // backups made before 0.3.4 still have them
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    drop(conn);
    Ok(m)
}

pub fn list(dir: &Path) -> AppResult<Vec<BackupInfo>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("zip") {
            continue;
        }
        let (manifest, error) = match read_manifest(&p) {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(e.to_string())),
        };
        out.push(BackupInfo {
            path: p.to_string_lossy().into(),
            file_name: e.file_name().to_string_lossy().into(),
            size: e.metadata()?.len(),
            manifest,
            error,
        });
    }
    out.sort_by(|a, b| b.file_name.cmp(&a.file_name));
    out.sort_by(|a, b| {
        let ka = a.manifest.as_ref().map(|m| m.created_at.clone()).unwrap_or_default();
        let kb = b.manifest.as_ref().map(|m| m.created_at.clone()).unwrap_or_default();
        kb.cmp(&ka)
    });
    Ok(out)
}

/// Automatic backup when the newest is older than `interval_hours`; keeps the newest `keep`.
/// Returns the new backup's path when one was made.
pub fn auto_backup_if_due(conn: &Connection, paths: &Paths, when: &crate::settings::Schedule, keep: usize) -> AppResult<Option<PathBuf>> {
    let dir = paths.backups();
    let autos: Vec<BackupInfo> = list(&dir)?.into_iter().filter(|b| b.file_name.starts_with("auto-")).collect();
    let last = autos
        .first()
        .and_then(|b| b.manifest.as_ref())
        .and_then(|m| chrono::DateTime::parse_from_rfc3339(&m.created_at).ok())
        .map(|t| t.with_timezone(&chrono::Utc));
    let due = when.is_due(last, chrono::Local::now());
    let empty: bool =
        conn.query_row("SELECT NOT EXISTS (SELECT 1 FROM vehicles) AND NOT EXISTS (SELECT 1 FROM users)", [], |r| r.get(0))?;
    if !due || empty {
        return Ok(None);
    }
    let out = create(conn, paths, "auto")?;
    let autos: Vec<BackupInfo> = list(&dir)?.into_iter().filter(|b| b.file_name.starts_with("auto-")).collect();
    for old in autos.iter().skip(keep.max(1)) {
        let _ = std::fs::remove_file(&old.path);
    }
    Ok(Some(out))
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> AppResult<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut names: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let t = e.file_type()?;
        if t.is_dir() {
            walk(&e.path(), &format!("{rel}/{name}"), out)?;
        } else if t.is_file() {
            out.push((format!("{rel}/{name}"), e.path()));
        }
    }
    Ok(())
}

/// SHA-256 of a file, hex.
pub fn file_sha256(p: &Path) -> AppResult<String> {
    Ok(sha256_file(p)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tamper_detection() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("data"));
        paths.ensure().unwrap();
        let mut conn = Connection::open(paths.db()).unwrap();
        db::configure(&conn).unwrap();
        db::migrate(&mut conn, |_, _| Ok(())).unwrap();
        conn.execute(
            "INSERT INTO vehicles (id, stock_number, make, model, created_at, updated_at, in_stock_since) VALUES ('v1', 'S1', 'Honda', 'Accord', 't', 't', 't')",
            [],
        )
        .unwrap();
        std::fs::create_dir_all(paths.photos().join("v1/original")).unwrap();
        std::fs::write(paths.photos().join("v1/original/abc.jpg"), b"photo").unwrap();
        std::fs::create_dir_all(paths.documents().join("v1")).unwrap();
        std::fs::write(paths.documents().join("v1/def.pdf"), b"%PDF-manual").unwrap();

        let zip_path = create(&conn, &paths, "manual").unwrap();
        let m = verify_and_extract(&zip_path, &root.path().join("restore1")).unwrap();
        assert_eq!(m.files.len(), 3);
        let restored = Connection::open(root.path().join("restore1").join(DB_NAME)).unwrap();
        let v: String = restored.query_row("SELECT model FROM vehicles WHERE id='v1'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "Accord");
        assert_eq!(std::fs::read(root.path().join("restore1/photos/v1/original/abc.jpg")).unwrap(), b"photo");
        assert_eq!(std::fs::read(root.path().join("restore1/documents/v1/def.pdf")).unwrap(), b"%PDF-manual");

        // Tamper: rewrite the archive with a modified document but the original manifest.
        let tampered = root.path().join("tampered.zip");
        {
            let mut src = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
            let mut z = zip::ZipWriter::new(std::fs::File::create(&tampered).unwrap());
            for i in 0..src.len() {
                let mut e = src.by_index(i).unwrap();
                let name = e.name().unwrap().to_string();
                let mut buf = Vec::new();
                e.read_to_end(&mut buf).unwrap();
                if name == "documents/v1/def.pdf" {
                    buf = b"%PDF-forged".to_vec();
                }
                z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(&buf).unwrap();
            }
            z.finish().unwrap();
        }
        let err = verify_and_extract(&tampered, &root.path().join("restore2")).unwrap_err().to_string();
        assert!(err.contains("checksum"), "{err}");

        let bytes = std::fs::read(&zip_path).unwrap();
        std::fs::write(root.path().join("trunc.zip"), &bytes[..bytes.len() / 2]).unwrap();
        assert!(verify_and_extract(&root.path().join("trunc.zip"), &root.path().join("restore3")).is_err());
    }

    #[test]
    fn rejects_path_traversal() {
        let root = tempfile::tempdir().unwrap();
        let evil = root.path().join("evil.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&evil).unwrap());
            let m = serde_json::json!({"format": FORMAT, "format_version": 1, "app_version": "0", "schema_version": 1,
                "created_at": "2026-01-01T00:00:00Z", "reason": "x",
                "files": [{"path": "photos/../../x", "sha256": "", "size": 0}, {"path": DB_NAME, "sha256": "", "size": 0}]});
            z.start_file("manifest.json", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(m.to_string().as_bytes()).unwrap();
            z.finish().unwrap();
        }
        let err = verify_and_extract(&evil, &root.path().join("out")).unwrap_err().to_string();
        assert!(err.contains("unexpected path"), "{err}");
    }

    /// Neither a new backup nor one made before 0.3.4 (which held sessions) signs anyone in.
    #[test]
    fn restoring_never_brings_sessions_back() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::new(root.path().join("data"));
        paths.ensure().unwrap();
        let conn = db::open(&paths.db(), |_, _| Ok(())).unwrap();
        let token = "f00d".repeat(16);
        conn.execute("INSERT INTO users (id, username, display_name, password_hash, role, created_at) VALUES ('u', 'boss', 'Boss', 'h', 'admin', 't')", [])
            .unwrap();
        conn.execute("INSERT INTO user_sessions (id, user_id, token_hash, created_at, last_seen_at, expires_at) VALUES ('s', 'u', ?1, 't', 't', 't')", [&token])
            .unwrap();
        let has_token = |db: &[u8]| db.windows(token.len()).any(|w| w == token.as_bytes());

        let new = create(&conn, &paths, "manual").unwrap();
        let mut db_file = vec![];
        zip::ZipArchive::new(std::fs::File::open(&new).unwrap()).unwrap().by_name(DB_NAME).unwrap().read_to_end(&mut db_file).unwrap();
        assert!(!has_token(&db_file), "not even in the file's unused space");
        let sessions: i64 = conn.query_row("SELECT COUNT(*) FROM user_sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(sessions, 1, "backing up signs nobody out");

        // The same backup as an earlier version made it: the whole database.
        let snap = root.path().join("old.db");
        conn.execute("VACUUM INTO ?1", [snap.to_string_lossy()]).unwrap();
        assert!(has_token(&std::fs::read(&snap).unwrap()));
        let mut m = read_manifest(&new).unwrap();
        let (sha256, size) = sha256_file(&snap).unwrap();
        m.files = vec![ManifestFile { path: DB_NAME.into(), sha256, size }];
        let old = root.path().join("old.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&old).unwrap());
        for (name, bytes) in [("manifest.json", serde_json::to_vec(&m).unwrap()), (DB_NAME, std::fs::read(&snap).unwrap())] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&bytes).unwrap();
        }
        z.finish().unwrap();
        let out = root.path().join("restored");
        verify_and_extract(&old, &out).unwrap();
        assert!(!has_token(&std::fs::read(out.join(DB_NAME)).unwrap()));
        let users: i64 = Connection::open(out.join(DB_NAME)).unwrap().query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap();
        assert_eq!(users, 1, "accounts are still restored");
    }
}
