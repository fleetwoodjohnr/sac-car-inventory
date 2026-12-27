//! The desktop shell: a window showing the local server's web app, a tray icon, launch at
//! login, single instance and updates. Everything else is in sac-core; the window has no IPC
//! access and talks to the API exactly as a phone does.

use sac_core::error::{AppError, AppResult};
use sac_core::state::{BoxFuture, Core, Host, NoHost, Paths, UpdateInfo};
use sac_core::{api, logging, state};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

const TITLE: &str = "Surratt Auto Inventory Manager";
const IDENTIFIER: &str = "com.surrattauto.inventory";

fn fatal(what: &str, e: impl std::fmt::Display) -> ! {
    eprintln!("sac-inventory: {what}: {e}");
    tracing::error!("{what}: {e}");
    std::process::exit(1);
}

/// The data folder when running without Tauri (headless): the same place Tauri uses.
fn platform_data_dir() -> std::path::PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(std::path::PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")))
    };
    base.unwrap_or_else(|| std::path::PathBuf::from(".")).join(IDENTIFIER)
}

/// The bundled text-recognition models, found without a running Tauri app so the headless server
/// and the self-test use them too. Windows installs keep resources beside the program; Linux
/// packages (RPM, AppImage) under ../lib/<product name>/.
fn ocr_dir(resource_dir: Option<std::path::PathBuf>) -> std::path::PathBuf {
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()));
    let candidates = [
        resource_dir.map(|d| d.join("ocr")),
        exe.as_ref().map(|d| d.join("ocr")),
        exe.as_ref().map(|d| d.join("../lib/Surratt Auto Inventory Manager/ocr")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|d| d.join("text-recognition.onnx").exists())
        .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/ocr"))
}

/// A plain GET to the loopback server (the app's HTTP client only speaks https, on purpose).
fn loopback_get(port: u16, path: &str) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    let mut out = Vec::new();
    s.read_to_end(&mut out)?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Exports, backups and the like are saved to the Downloads folder (never overwriting a file) and
/// shown in the file manager when done; without this the window has nowhere to put them.
fn downloads(webview: tauri::Webview, event: tauri::webview::DownloadEvent<'_>) -> bool {
    use tauri::webview::DownloadEvent;
    match event {
        DownloadEvent::Requested { destination, .. } => {
            let Ok(dir) = webview.app_handle().path().download_dir() else { return false };
            let name = destination
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "download".into());
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) => (s.to_string(), format!(".{e}")),
                None => (name.clone(), String::new()),
            };
            let mut path = dir.join(&name);
            for n in 1.. {
                if !path.exists() {
                    break;
                }
                path = dir.join(format!("{stem} ({n}){ext}"));
            }
            *destination = path;
            true
        }
        DownloadEvent::Finished { path: Some(p), success: true, .. } => {
            let _ = webview.app_handle().opener().reveal_item_in_dir(&p);
            true
        }
        _ => true,
    }
}

pub fn self_test() -> i32 {
    let Some(dir) = std::env::var_os("SAC_DATA_DIR") else {
        eprintln!("self-test: set SAC_DATA_DIR to a scratch folder");
        return 2;
    };
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("self-test: {e}");
            return 1;
        }
    };
    sac_core::scan::set_models_dir(ocr_dir(None));
    let result: AppResult<String> = rt.block_on(async {
        let core = Core::open(Paths::new(dir.clone().into()), Arc::new(NoHost))?;
        sac_core::documents::ensure_templates(&core)?;
        let (integrity, schema) = core.read(|c| Ok((sac_core::db::integrity(c)?, sac_core::db::user_version(c)?)))?;
        if integrity != "ok" {
            return Err(AppError::Other(format!("integrity check failed: {integrity}")));
        }
        // The bundled forms can be filled.
        for (lang, _, bytes) in sac_core::documents::BUNDLED {
            let v =
                sac_core::vehicles::Vehicle { id: "x".into(), vin: "1HGCM82633A004352".into(), make: "Honda".into(), ..Default::default() };
            let t = sac_core::documents::Terms {
                language: lang.to_string(),
                version: "as_is".into(),
                dealer_warranty: "none".into(),
                confirmed: true,
                ..Default::default()
            };
            sac_core::documents::fill(bytes, &v, &Default::default(), &t)?;
        }
        // The server answers on loopback.
        let port = api::serve_loopback(core.clone(), 0).await?;
        let (setup, page) =
            tokio::task::spawn_blocking(move || Ok::<_, std::io::Error>((loopback_get(port, "/api/setup")?, loopback_get(port, "/")?)))
                .await
                .map_err(|e| AppError::Other(e.to_string()))??;
        if !setup.starts_with("HTTP/1.1 200") {
            return Err(AppError::Other(format!("server answered {}", setup.lines().next().unwrap_or(""))));
        }
        if !page.starts_with("HTTP/1.1 200") || page.contains("isn't built") {
            return Err(AppError::Other("the web app isn't built into this program".into()));
        }
        Ok(format!(
            "{{\"version\":\"{}\",\"schema\":{schema},\"integrity\":\"ok\",\"server\":\"ok\",\"ocr\":{}}}",
            env!("CARGO_PKG_VERSION"),
            sac_core::scan::ocr_available()
        ))
    });
    match result {
        Ok(line) => {
            println!("{line}");
            // Windows release builds have no console: leave the answer where a script can read it.
            let _ = std::fs::write(std::path::Path::new(&dir).join("self-test.json"), &line);
            0
        }
        Err(e) => {
            eprintln!("self-test: {e}");
            1
        }
    }
}

pub fn headless() -> i32 {
    let paths = Paths::new(state::data_root(&platform_data_dir()));
    if let Err(e) = paths.ensure() {
        fatal("cannot create the data folder", e);
    }
    let _guard = logging::init(&paths.logs()).ok();
    sac_core::scan::set_models_dir(ocr_dir(None));
    let rt = tokio::runtime::Runtime::new().unwrap_or_else(|e| fatal("cannot start", e));
    rt.block_on(async {
        let core = Core::open(paths, Arc::new(NoHost)).unwrap_or_else(|e| fatal("cannot open the database", e));
        let port: u16 = std::env::var("SAC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(0);
        let port = api::start(core.clone(), port).await.unwrap_or_else(|e| fatal("cannot start the server", e));
        println!("Surratt Auto Inventory Manager is running. On this computer: http://127.0.0.1:{port}/");
        let lan = core.lan.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(u) = lan.https_url.or(lan.http_url) {
            println!("On the network: {u}");
        }
        let _ = tokio::signal::ctrl_c().await;
    });
    0
}

// ---------------------------------------------------------------- desktop

/// Install a downloaded RPM. Fedora's rpm (6 and later) refuses packages without a GPG signature,
/// and the updater plugin's `rpm -U` can't be told otherwise. These bytes were already checked
/// against this app's own update key when they were downloaded, so rpm is asked to check only
/// that the package is intact (its digests), not who signed it.
#[cfg(target_os = "linux")]
fn install_rpm(bytes: &[u8]) -> AppResult<()> {
    use std::os::unix::fs::DirBuilderExt;
    // A folder only this user can open, so nothing can swap the file before rpm reads it as root.
    let dir = std::env::temp_dir().join(format!("sac-update-{}", sac_core::db::new_id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    let pkg = dir.join("update.rpm");
    let out = std::fs::write(&pkg, bytes)
        .and_then(|()| std::process::Command::new("pkexec").args(["rpm", "-U", "--define", "_pkgverify_level digest"]).arg(&pkg).output());
    let _ = std::fs::remove_dir_all(&dir);
    let out = out.map_err(|e| AppError::msg(format!("The update couldn't be installed: {e}")))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err(AppError::msg("The update needs the computer's administrator password, and it wasn't given.")),
        _ => Err(AppError::msg(format!("The update couldn't be installed: {}", String::from_utf8_lossy(&out.stderr).trim()))),
    }
}

static APP: OnceLock<AppHandle> = OnceLock::new();

struct DesktopHost {
    pending: Mutex<Option<(tauri_plugin_updater::Update, Option<Vec<u8>>)>>,
}

fn app() -> AppResult<&'static AppHandle> {
    APP.get().ok_or_else(|| AppError::Other("The app is still starting.".into()))
}

fn err(e: impl std::fmt::Display) -> AppError {
    AppError::Other(e.to_string())
}

impl Host for DesktopHost {
    fn open_url(&self, url: &str) -> AppResult<()> {
        app()?.opener().open_url(url, None::<&str>).map_err(err)
    }
    fn open_path(&self, path: &std::path::Path) -> AppResult<()> {
        app()?.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(err)
    }
    fn autostart(&self) -> Option<bool> {
        app().ok()?.autolaunch().is_enabled().ok()
    }
    fn set_autostart(&self, on: bool) -> AppResult<()> {
        let a = app()?.autolaunch();
        if on { a.enable() } else { a.disable() }.map_err(err)
    }
    fn bundle(&self) -> String {
        match tauri::utils::platform::bundle_type() {
            Some(b) => format!("{b:?}").to_lowercase(),
            None if cfg!(debug_assertions) => "dev".into(),
            None => "unknown".into(),
        }
    }
    fn check_update<'a>(&'a self, endpoint: &'a str) -> BoxFuture<'a, AppResult<UpdateInfo>> {
        Box::pin(async move {
            let url = endpoint.parse().map_err(err)?;
            let found = app()?.updater_builder().endpoints(vec![url]).map_err(err)?.build().map_err(err)?.check().await.map_err(err)?;
            let mut info = UpdateInfo { current: env!("CARGO_PKG_VERSION").into(), ..Default::default() };
            if let Some(u) = found {
                info.available = Some(u.version.clone());
                info.notes = u.body.clone();
                info.date = u.date.map(|d| d.to_string());
                *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((u, None));
            }
            Ok(info)
        })
    }
    fn download_update(&self) -> BoxFuture<'_, AppResult<()>> {
        Box::pin(async move {
            let update = self.pending.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(u, _)| u.clone());
            let u = update.ok_or_else(|| AppError::msg("Check for updates first."))?;
            // The signature is checked against the key built into this app; a bad file is refused.
            let bytes = u
                .download(|_, _| {}, || {})
                .await
                .map_err(|e| AppError::msg(format!("The update couldn't be downloaded or its signature is wrong: {e}")))?;
            *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((u, Some(bytes)));
            Ok(())
        })
    }
    fn install_update(&self) -> BoxFuture<'_, AppResult<()>> {
        Box::pin(async move {
            let (u, bytes) =
                self.pending.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or_else(|| AppError::msg("Download the update first."))?;
            let bytes = bytes.ok_or_else(|| AppError::msg("Download the update first."))?;
            #[cfg(target_os = "linux")]
            if tauri::utils::platform::bundle_type() == Some(tauri::utils::config::BundleType::Rpm) {
                return install_rpm(&bytes);
            }
            u.install(bytes).map_err(|e| AppError::msg(format!("The update couldn't be installed: {e}")))
        })
    }
    fn restart(&self) {
        if let Ok(a) = app() {
            a.restart();
        }
    }
    fn show(&self) {
        if let Ok(a) = app() {
            show_window(a);
        }
    }
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn core(app: &AppHandle) -> Arc<Core> {
    app.state::<Arc<Core>>().inner().clone()
}

/// Quit, after asking when work would be interrupted (unsynced changes or phones connected).
fn quit(app: &AppHandle) {
    let c = core(app);
    let (confirm, pending) =
        c.read(|x| Ok((sac_core::settings::app(x)?.confirm_quit, sac_core::sync::summary(x)?))).unwrap_or((true, Default::default()));
    let lan = {
        let l = c.lan.lock().unwrap_or_else(|e| e.into_inner());
        l.http_url.is_some() || l.https_url.is_some()
    };
    let busy = pending.queued + pending.running > 0;
    if confirm && (busy || lan) {
        let mut why = vec![];
        if busy {
            why.push(format!(
                "{} change(s) haven't reached Google yet; they'll be sent next time the app runs.",
                pending.queued + pending.running
            ));
        }
        if lan {
            why.push("Phones and other computers won't be able to reach the inventory until you open it again.".into());
        }
        let app2 = app.clone();
        app.dialog()
            .message(why.join("\n\n"))
            .title("Quit the Inventory Manager?")
            .buttons(MessageDialogButtons::OkCancelCustom("Quit".into(), "Keep running".into()))
            .show(move |yes| {
                if yes {
                    app2.exit(0);
                }
            });
    } else {
        app.exit(0);
    }
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Inventory Manager", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "Sync now", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sync, &PredefinedMenuItem::separator(app)?, &quit_item])?;
    let mut b = TrayIconBuilder::with_id("main").tooltip(TITLE).menu(&menu).show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.on_menu_event(|app, e| match e.id.as_ref() {
        "open" => show_window(app),
        "sync" => core(app).sync_wake.notify_one(),
        "quit" => quit(app),
        _ => {}
    })
    .on_tray_icon_event(|tray, e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            show_window(tray.app_handle());
        }
    })
    .build(app)?;
    Ok(())
}

pub fn run(background: bool) {
    // Before anything opens a TLS connection (the updater has its own HTTP client).
    sac_core::http::install_crypto();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--background"])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let _ = APP.set(app.handle().clone());
            let platform = app.path().app_data_dir().unwrap_or_else(|e| fatal("cannot find the application data folder", e));
            let paths = Paths::new(state::data_root(&platform));
            // Fedora: the package was removed and installed again, so start fresh (before
            // anything, logs and the webview included, opens the folder).
            #[cfg(target_os = "linux")]
            let reinstalled = if std::env::var_os("SAC_DATA_DIR").is_none() {
                state::fresh_after_reinstall(std::path::Path::new(state::INSTALL_ID), &paths.root)
            } else {
                state::Reinstalled::No
            };
            if let Err(e) = paths.ensure() {
                fatal("cannot create the data folder", e);
            }
            match logging::init(&paths.logs()) {
                Ok(guard) => {
                    app.manage(LogGuard(guard));
                }
                Err(e) => eprintln!("sac-inventory: logging disabled: {e}"),
            }
            tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");
            #[cfg(target_os = "linux")]
            match &reinstalled {
                state::Reinstalled::No => {}
                state::Reinstalled::BackedUp(zip) => {
                    tracing::warn!("reinstalled: started fresh; the earlier data is in Backups as {}", zip.display())
                }
                state::Reinstalled::KeptAt(dir) => {
                    tracing::warn!("reinstalled: started fresh; the earlier data couldn't be backed up and is kept in {}", dir.display())
                }
            }
            // Text-recognition models for reading VINs from photos.
            sac_core::scan::set_models_dir(ocr_dir(app.path().resource_dir().ok()));
            let host = Arc::new(DesktopHost { pending: Mutex::new(None) });
            // A new data folder (first run, or the old one was deleted) mustn't pick up an earlier
            // install's Google sign-in from the keyring. Not with SAC_DATA_DIR: test runs share the
            // real keyring.
            let fresh = !paths.db().exists() && std::env::var_os("SAC_DATA_DIR").is_none();
            let core = Core::open(paths, host.clone()).unwrap_or_else(|e| fatal("cannot open the database", e));
            if fresh {
                sac_core::google::forget_secrets(&core);
            }
            app.manage(core.clone());
            let port =
                tauri::async_runtime::block_on(api::start(core.clone(), 0)).unwrap_or_else(|e| fatal("cannot start the local server", e));
            let settings = core.read(sac_core::settings::app).unwrap_or_default();
            // Launch at login follows the setting once setup is done.
            if settings.setup_complete && host.autostart() != Some(settings.launch_at_login) {
                let _ = host.set_autostart(settings.launch_at_login);
            }
            let url = format!("http://127.0.0.1:{port}/").parse().map_err(|e| fatal("bad local address", e))?;
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title(TITLE)
                .inner_size(1320.0, 860.0)
                .min_inner_size(380.0, 560.0)
                .visible(!(background || settings.start_minimized))
                // Let the page take dropped files (Import); Tauri's own drop handler would swallow them.
                .disable_drag_drop_handler()
                .on_download(downloads)
                .on_new_window({
                    let app = app.handle().clone();
                    move |url, _| {
                        // Links that open a new tab (Google Cloud steps, the sheet, a listing) go
                        // to the browser; this window only ever shows the app.
                        if matches!(url.scheme(), "http" | "https") {
                            let _ = app.opener().open_url(url.as_str(), None::<&str>);
                        }
                        tauri::webview::NewWindowResponse::Deny
                    }
                })
                .build()?;
            camera::enable(&window);
            tray(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let to_tray = window
                    .app_handle()
                    .try_state::<Arc<Core>>()
                    .and_then(|c| c.read(sac_core::settings::app).ok())
                    .map(|a| a.close_to_tray)
                    .unwrap_or(true);
                if to_tray {
                    // Keep serving phones and syncing in the background.
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    api.prevent_close();
                    quit(window.app_handle());
                }
            }
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| fatal("cannot start the user interface", e));
    app.run(|_app, event| {
        if let RunEvent::ExitRequested { api, code: None, .. } = event {
            // Closing the last window isn't quitting: the tray keeps the server running.
            api.prevent_exit();
        }
    });
}

struct LogGuard(#[allow(dead_code)] logging::WorkerGuard);

/// Let the page use a camera for scanning VINs. WebKitGTK needs media capture switched on and
/// its permission requests answered: video only, never the microphone, and only for this
/// window (which shows only the app's own local server).
mod camera {
    #[cfg(target_os = "linux")]
    pub fn enable(w: &tauri::WebviewWindow) {
        let _ = w.with_webview(|wv| {
            use webkit2gtk::glib::object::Cast;
            use webkit2gtk::{PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, UserMediaPermissionRequestExt, WebViewExt};
            let view = wv.inner();
            if let Some(settings) = WebViewExt::settings(&view) {
                settings.set_enable_media_stream(true);
                if std::env::var_os("SAC_MOCK_CAMERA").is_some() {
                    settings.set_enable_mock_capture_devices(true);
                }
            }
            view.connect_permission_request(|_, req| match req.downcast_ref::<UserMediaPermissionRequest>() {
                Some(m) if m.is_for_video_device() && !m.is_for_audio_device() => {
                    req.allow();
                    true
                }
                _ => {
                    req.deny();
                    true
                }
            });
        });
    }

    #[cfg(not(target_os = "linux"))]
    pub fn enable(_: &tauri::WebviewWindow) {}
}
