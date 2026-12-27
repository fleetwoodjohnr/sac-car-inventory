//! The open application: data folder, database, HTTP client, secrets, live events and the
//! hooks into the desktop shell.
//!
//! Layout under the data root (platform app-data dir, or $SAC_DATA_DIR):
//!   inventory.db           database (authoritative inventory)
//!   photos/<vehicle>/      original/ and web/ copies, named by content hash
//!   documents/<vehicle>/   generated and signed Buyer's Guides, VIN reports
//!   templates/             approved official form templates
//!   backups/               automatic, manual, pre-migration, pre-update and pre-restore backups
//!   tls/                   the local HTTPS certificate authority and server certificate
//!   logs/                  rotating log files

use crate::db;
use crate::error::{AppError, AppResult};
use crate::http::Http;
use crate::secrets::Secrets;
use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: PathBuf) -> Self {
        Paths { root }
    }
    pub fn db(&self) -> PathBuf {
        self.root.join("inventory.db")
    }
    pub fn photos(&self) -> PathBuf {
        self.root.join("photos")
    }
    pub fn documents(&self) -> PathBuf {
        self.root.join("documents")
    }
    pub fn templates(&self) -> PathBuf {
        self.root.join("templates")
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn tls(&self) -> PathBuf {
        self.root.join("tls")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn ensure(&self) -> AppResult<()> {
        for d in [self.root.clone(), self.photos(), self.documents(), self.templates(), self.backups(), self.tls(), self.logs()] {
            std::fs::create_dir_all(d)?;
        }
        // Costs, password hashes and backups are in here: only this account may look inside. Not
        // fatal where the disk has no permissions (a USB stick).
        #[cfg(unix)]
        let _ = std::fs::set_permissions(&self.root, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        Ok(())
    }
    /// A path relative to the data root, refusing anything that could escape it.
    pub fn inside(&self, rel: &str) -> AppResult<PathBuf> {
        let p = Path::new(rel);
        if p.is_absolute() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(AppError::Other(format!("Unsafe file path: {rel}")));
        }
        Ok(self.root.join(p))
    }
}

/// Where the Fedora package writes its install id (see linux/allow-phones.sh).
pub const INSTALL_ID: &str = "/var/lib/com.surrattauto.inventory/install-id";

/// What [`fresh_after_reinstall`] did with an earlier install's data.
#[derive(Debug, PartialEq)]
pub enum Reinstalled {
    /// Same install, an update, or nothing there: the data stays.
    No,
    /// Started fresh; the earlier data is this backup in the new Backups folder.
    BackedUp(PathBuf),
    /// Started fresh, but no backup could be made: the earlier folder is kept here as it was.
    KeptAt(PathBuf),
}

/// The RPM writes a new install id when the package is installed, not when it's updated. An
/// earlier, since removed install's data in `root` is set aside, so removing the app and installing
/// it again starts fresh (as the Windows uninstaller does), but never deleted without a copy: it
/// becomes a `before-reinstall-….zip` in the new Backups list, or, if that can't be made, stays in
/// a `….removed-…` folder beside `root`. An id starting `kept-` marks an update from a copy without
/// install ids, whose data stays. Call before anything opens the folder.
pub fn fresh_after_reinstall(stamp: &Path, root: &Path) -> Reinstalled {
    let Some(id) = std::fs::read_to_string(stamp).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else {
        return Reinstalled::No;
    };
    let mine = root.join("install-id");
    let ours = std::fs::read_to_string(&mine).ok().map(|s| s.trim().to_string());
    if ours.as_deref() == Some(id.as_str()) {
        return Reinstalled::No;
    }
    let reinstalled = Paths::new(root.to_path_buf()).db().exists() && (ours.is_some() || !id.starts_with("kept-"));
    let mut done = Reinstalled::No;
    if reinstalled {
        let ts = chrono::Utc::now().format("%Y%m%dT%H%M%S%3fZ");
        let mut aside = root.as_os_str().to_owned();
        aside.push(format!(".removed-{ts}"));
        let aside = PathBuf::from(aside);
        // Keep the old id if this fails, so the next start tries again.
        if std::fs::rename(root, &aside).is_err() {
            return Reinstalled::No;
        }
        let zip = root.join("backups").join(format!("before-reinstall-{ts}.zip"));
        let old = Paths::new(aside.clone());
        let made = Connection::open(old.db())
            .map_err(AppError::from)
            .and_then(|conn| crate::backup::create_at(&conn, &old, &zip, "before-reinstall").map(|_| ()));
        done = match made {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&aside);
                Reinstalled::BackedUp(zip)
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(root.join("backups"));
                Reinstalled::KeptAt(aside)
            }
        };
    }
    let _ = std::fs::create_dir_all(root).and_then(|()| std::fs::write(&mine, &id));
    done
}

/// $SAC_DATA_DIR wins (tests, portable installs), else the platform dir.
pub fn data_root(platform_dir: &Path) -> PathBuf {
    std::env::var_os("SAC_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| platform_dir.to_path_buf())
}

/// External service addresses; tests point them at local mock servers.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub vpic: String,
    /// NHTSA recalls and safety ratings.
    pub nhtsa: String,
    pub google_auth: String,
    pub google_token: String,
    pub google_revoke: String,
    pub drive: String,
    pub drive_upload: String,
    pub sheets: String,
    /// Public image host for Drive files ({id} is replaced).
    pub drive_image: String,
    pub drive_thumb: String,
    pub connectivity: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            vpic: "https://vpic.nhtsa.dot.gov/api/vehicles".into(),
            nhtsa: "https://api.nhtsa.gov".into(),
            google_auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            google_token: "https://oauth2.googleapis.com/token".into(),
            google_revoke: "https://oauth2.googleapis.com/revoke".into(),
            drive: "https://www.googleapis.com/drive/v3".into(),
            drive_upload: "https://www.googleapis.com/upload/drive/v3".into(),
            sheets: "https://sheets.googleapis.com/v4".into(),
            drive_image: "https://lh3.googleusercontent.com/d/{id}".into(),
            drive_thumb: "https://drive.google.com/thumbnail?id={id}&sz=w2000".into(),
            connectivity: "https://www.googleapis.com/generate_204".into(),
        }
    }
}

impl Endpoints {
    /// `SAC_ENDPOINT_BASE=http://127.0.0.1:PORT` sends every service to one fixture server (E2E).
    pub fn from_env() -> Self {
        let mut e = Endpoints::default();
        if let Ok(base) = std::env::var("SAC_ENDPOINT_BASE") {
            e.point_at(&base);
        }
        e
    }
    pub fn point_at(&mut self, base: &str) {
        let b = base.trim_end_matches('/');
        *self = Endpoints {
            vpic: format!("{b}/vpic"),
            nhtsa: format!("{b}/nhtsa"),
            google_auth: format!("{b}/oauth/auth"),
            google_token: format!("{b}/oauth/token"),
            google_revoke: format!("{b}/oauth/revoke"),
            drive: format!("{b}/drive/v3"),
            drive_upload: format!("{b}/upload/drive/v3"),
            sheets: format!("{b}/sheets/v4"),
            drive_image: format!("{b}/img/{{id}}"),
            drive_thumb: format!("{b}/thumb/{{id}}"),
            connectivity: format!("{b}/generate_204"),
        };
    }
}

/// Something changed; browsers refresh what they show (server-sent events).
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub topic: &'static str,
    pub id: Option<String>,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Clone, Debug, Serialize, Default)]
pub struct UpdateInfo {
    pub current: String,
    pub available: Option<String>,
    pub notes: Option<String>,
    pub date: Option<String>,
    pub size: Option<u64>,
    pub downloaded: bool,
}

/// What only the desktop shell can do. The headless server uses [`NoHost`].
pub trait Host: Send + Sync {
    fn open_url(&self, url: &str) -> AppResult<()>;
    fn autostart(&self) -> Option<bool> {
        None
    }
    fn set_autostart(&self, _on: bool) -> AppResult<()> {
        Err(AppError::msg("Start-up launch is only available in the installed desktop app."))
    }
    /// How this copy was installed: "nsis", "msi", "rpm", "appimage", "deb", "dev" or "headless".
    fn bundle(&self) -> String {
        "headless".into()
    }
    fn check_update<'a>(&'a self, _endpoint: &'a str) -> BoxFuture<'a, AppResult<UpdateInfo>> {
        Box::pin(async { Err(AppError::msg("Updates are only available in the installed desktop app.")) })
    }
    fn download_update(&self) -> BoxFuture<'_, AppResult<()>> {
        Box::pin(async { Err(AppError::msg("Updates are only available in the installed desktop app.")) })
    }
    fn install_update(&self) -> BoxFuture<'_, AppResult<()>> {
        Box::pin(async { Err(AppError::msg("Updates are only available in the installed desktop app.")) })
    }
    fn restart(&self) {}
    /// Bring the desktop window forward (tray "Open").
    fn show(&self) {}
    /// Open a file in the computer's default app (PDFs: the system viewer, which can print).
    /// The desktop window can't open new windows itself.
    fn open_path(&self, _path: &std::path::Path) -> AppResult<()> {
        Err(AppError::msg("Only the desktop app can open files on this computer."))
    }
}

pub struct NoHost;
impl Host for NoHost {
    fn open_url(&self, url: &str) -> AppResult<()> {
        tracing::info!("open in a browser: {url}");
        Ok(())
    }
}

pub struct Core {
    pub paths: Paths,
    pub http: Http,
    pub endpoints: Endpoints,
    pub secrets: Arc<dyn Secrets>,
    pub secret_store: &'static str,
    pub events: tokio::sync::broadcast::Sender<Event>,
    pub host: Arc<dyn Host>,
    pub sync_wake: tokio::sync::Notify,
    pub google: crate::google::State,
    pub limiter: crate::auth::Limiter,
    pub lan: Mutex<crate::net::LanStatus>,
    /// The 127.0.0.1 port the desktop window and Google sign-in use.
    pub loopback_port: std::sync::atomic::AtomicU16,
    db: Mutex<Option<Connection>>,
}

impl Core {
    /// Open (creating or migrating) the database. A backup is taken before any migration.
    pub fn open(paths: Paths, host: Arc<dyn Host>) -> AppResult<Arc<Core>> {
        paths.ensure()?;
        let conn = Self::open_db(&paths)?;
        let (secrets, kind) = crate::secrets::store(&paths.root);
        Ok(Arc::new(Self::with(paths, conn, secrets, kind, host)))
    }

    fn open_db(paths: &Paths) -> AppResult<Connection> {
        db::open(&paths.db(), |conn, from| crate::backup::create(conn, paths, &format!("pre-migration-v{from}")).map(|_| ()))
    }

    fn with(paths: Paths, conn: Connection, secrets: Arc<dyn Secrets>, kind: &'static str, host: Arc<dyn Host>) -> Core {
        Core {
            paths,
            http: Http::new(),
            endpoints: Endpoints::from_env(),
            secrets,
            secret_store: kind,
            events: tokio::sync::broadcast::channel(256).0,
            host,
            sync_wake: tokio::sync::Notify::new(),
            google: Default::default(),
            limiter: Default::default(),
            lan: Mutex::new(Default::default()),
            loopback_port: Default::default(),
            db: Mutex::new(Some(conn)),
        }
    }

    /// An in-memory core for tests, with secrets in memory.
    pub fn memory(root: PathBuf) -> AppResult<Core> {
        let paths = Paths::new(root);
        paths.ensure()?;
        let secrets: Arc<dyn Secrets> = Arc::new(crate::secrets::Memory::default());
        Ok(Self::with(paths, db::open_memory()?, secrets, "memory", Arc::new(NoHost)))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let guard = self.lock();
        let conn =
            guard.as_ref().ok_or_else(|| AppError::Other("The database is closed while a restore runs. Try again in a moment.".into()))?;
        f(conn)
    }

    /// Run `f` in an IMMEDIATE transaction; commits on Ok, rolls back on Err.
    pub fn tx<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let mut guard = self.lock();
        let conn =
            guard.as_mut().ok_or_else(|| AppError::Other("The database is closed while a restore runs. Try again in a moment.".into()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    pub fn emit(&self, topic: &'static str, id: Option<&str>) {
        let _ = self.events.send(Event { topic, id: id.map(String::from) });
    }

    /// Replace the live data with a verified backup. Takes a pre-restore backup first and keeps
    /// the previous data beside the new one (previous-<time>/).
    pub fn restore(&self, zip: &Path) -> AppResult<crate::backup::Manifest> {
        use crate::backup::{DATA_DIRS, DB_NAME};
        let ts = chrono::Utc::now().format("%Y%m%dT%H%M%S%3f").to_string();
        let scratch = self.paths.root.join(format!(".restore-{ts}"));
        let manifest = match crate::backup::verify_and_extract(zip, &scratch) {
            Ok(m) => m,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(e);
            }
        };
        let mut guard = self.lock();
        let mut signed_in = vec![];
        if let Some(conn) = guard.as_ref() {
            crate::backup::create(conn, &self.paths, "pre-restore")?;
            signed_in = crate::auth::open_sessions(conn)?;
        }
        *guard = None;
        let keep = self.paths.root.join(format!("previous-{ts}"));
        std::fs::create_dir_all(&keep)?;
        let mut names: Vec<&str> = vec![DB_NAME, "inventory.db-wal", "inventory.db-shm"];
        names.extend(DATA_DIRS);
        let swap = || -> AppResult<()> {
            for name in &names {
                let p = self.paths.root.join(name);
                if p.exists() {
                    std::fs::rename(&p, keep.join(name))?;
                }
            }
            for dir in DATA_DIRS {
                let from = scratch.join(dir);
                if from.exists() {
                    std::fs::rename(from, self.paths.root.join(dir))?;
                } else {
                    std::fs::create_dir_all(self.paths.root.join(dir))?;
                }
            }
            std::fs::rename(scratch.join(DB_NAME), self.paths.db())?;
            Ok(())
        };
        let swapped = swap();
        let _ = std::fs::remove_dir_all(&scratch);
        if let Err(e) = swapped {
            for name in &names {
                let from = keep.join(name);
                if from.exists() {
                    let to = self.paths.root.join(name);
                    let _ = if to.is_dir() { std::fs::remove_dir_all(&to) } else { std::fs::remove_file(&to) };
                    let _ = std::fs::rename(from, to);
                }
            }
            *guard = Some(Self::open_db(&self.paths)?);
            return Err(e);
        }
        let conn = Self::open_db(&self.paths)?;
        if let Err(e) = crate::auth::keep_sessions(&conn, &signed_in) {
            tracing::warn!("keeping sign-ins after the restore: {e}");
        }
        *guard = Some(conn);
        drop(guard);
        self.emit("all", None);
        Ok(manifest)
    }

    /// Start over: delete this install's data (vehicles, photos, documents, users, settings,
    /// backups, certificates) and its Google sign-in, then open an empty database. Logs stay.
    pub fn erase(&self) -> AppResult<()> {
        let mut guard = self.lock();
        *guard = None;
        crate::google::forget_secrets(self);
        let wipe = || -> AppResult<()> {
            for entry in std::fs::read_dir(&self.paths.root)? {
                let p = entry?.path();
                if p == self.paths.logs() {
                    continue;
                }
                if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }?;
            }
            self.paths.ensure()
        };
        let wiped = wipe();
        // Whatever happened, leave a working database behind.
        *guard = Some(Self::open_db(&self.paths)?);
        drop(guard);
        self.emit("all", None);
        wiped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erase_starts_over_but_keeps_logs() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::memory(dir.path().join("data")).unwrap();
        let who = crate::audit::Actor::system();
        core.tx(|c| crate::vehicles::create(c, &who, &Default::default())).unwrap();
        std::fs::write(core.paths.photos().join("x.jpg"), b"jpeg").unwrap();
        std::fs::write(core.paths.logs().join("app.log"), b"log").unwrap();
        core.secrets.set("google:refresh", "token").unwrap();

        core.erase().unwrap();

        let n: i64 = core.read(|c| Ok(c.query_row("SELECT count(*) FROM vehicles", [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 0);
        assert!(!core.paths.photos().join("x.jpg").exists());
        assert!(core.paths.photos().is_dir());
        assert!(core.paths.logs().join("app.log").exists());
        assert_eq!(core.secrets.get("google:refresh").unwrap(), None);
        assert!(!crate::google::connected(&core));
    }

    #[test]
    fn reinstall_starts_fresh_with_a_backup_but_updates_keep_data() {
        let dir = tempfile::tempdir().unwrap();
        let (stamp, root) = (dir.path().join("install-id"), dir.path().join("app"));
        // A real data folder: a database with a vehicle, and a photo.
        let with_data = |id: Option<&str>| {
            for e in std::fs::read_dir(dir.path()).unwrap().flatten() {
                if e.file_name() != "install-id" {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
            let core = Core::open(Paths::new(root.clone()), Arc::new(NoHost)).unwrap();
            let who = crate::audit::Actor::system();
            core.tx(|c| crate::vehicles::create(c, &who, &crate::vehicles::Input { make: Some("Honda".into()), ..Default::default() }))
                .unwrap();
            drop(core);
            std::fs::create_dir_all(root.join("photos/v")).unwrap();
            std::fs::write(root.join("photos/v/x.jpg"), b"jpeg").unwrap();
            if let Some(id) = id {
                std::fs::write(root.join("install-id"), id).unwrap();
            }
        };
        let id = |s: &str| std::fs::write(&stamp, s).unwrap();
        let siblings =
            || std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".removed-")).count();

        // No package id (AppImage, Windows): nothing happens.
        with_data(None);
        assert_eq!(fresh_after_reinstall(&stamp, &root), Reinstalled::No);
        assert!(!root.join("install-id").exists());
        // Same install: kept.
        id("a\n");
        with_data(Some("a"));
        assert_eq!(fresh_after_reinstall(&stamp, &root), Reinstalled::No);
        assert!(root.join("inventory.db").exists());
        // An update from a copy without install ids: kept, and adopts the id.
        id("kept-b");
        with_data(None);
        assert_eq!(fresh_after_reinstall(&stamp, &root), Reinstalled::No);
        assert!(root.join("inventory.db").exists());
        assert_eq!(std::fs::read_to_string(root.join("install-id")).unwrap(), "kept-b");
        // Removed and installed again: a fresh folder whose Backups hold everything from before.
        id("c");
        let Reinstalled::BackedUp(zip) = fresh_after_reinstall(&stamp, &root) else { panic!("no backup") };
        assert!(zip.starts_with(root.join("backups")) && zip.file_name().unwrap().to_string_lossy().starts_with("before-reinstall-"));
        assert!(!root.join("inventory.db").exists() && !root.join("photos").exists());
        assert_eq!(std::fs::read_to_string(root.join("install-id")).unwrap(), "c");
        let m = crate::backup::read_manifest(&zip).unwrap();
        assert!(m.files.iter().any(|f| f.path == "photos/v/x.jpg") && m.reason == "before-reinstall");
        assert_eq!(siblings(), 0, "the copy is in the backup, the old folder is gone");
        let back = Core::open(Paths::new(dir.path().join("restored")), Arc::new(NoHost)).unwrap();
        back.restore(&zip).unwrap();
        assert_eq!(back.read(|c| Ok(c.query_row("SELECT make FROM vehicles", [], |r| r.get::<_, String>(0))?)).unwrap(), "Honda");
        // Installed fresh over data from a copy without install ids: backed up too.
        with_data(None);
        assert!(matches!(fresh_after_reinstall(&stamp, &root), Reinstalled::BackedUp(_)));
        assert!(!root.join("inventory.db").exists());
        // No backup possible (a damaged database): the old folder is kept beside, untouched.
        with_data(Some("d"));
        std::fs::write(root.join("inventory.db"), b"not a database").unwrap();
        id("e");
        let Reinstalled::KeptAt(aside) = fresh_after_reinstall(&stamp, &root) else { panic!("should keep the folder") };
        assert_eq!(std::fs::read(aside.join("photos/v/x.jpg")).unwrap(), b"jpeg");
        assert!(!root.join("backups").exists() && !root.join("inventory.db").exists());
    }

    #[cfg(unix)]
    #[test]
    fn only_this_account_can_open_the_data_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        // A folder made by an earlier version, open to other accounts.
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, PermissionsExt::from_mode(0o755)).unwrap();
        Paths::new(root.clone()).ensure().unwrap();
        assert_eq!(std::fs::metadata(&root).unwrap().permissions().mode() & 0o777, 0o700);
    }
}
