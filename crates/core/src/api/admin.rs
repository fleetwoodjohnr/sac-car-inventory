//! Sign-in, first-run setup, users, settings, Google, network, backups, activity log,
//! updates and diagnostics.

use super::{COOKIE, COOKIE_HTTP, ClientIp, Local, Me, S, file_response};
use crate::audit::{self, Actor};
use crate::auth::{self, NewUser, UserPatch};
use crate::error::{AppError, AppResult};
use crate::settings;
use crate::state::Core;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

type J = AppResult<Json<Value>>;

/// Set on routers served over HTTPS so the session cookie is marked Secure.
#[derive(Clone, Copy)]
pub struct Https(pub bool);

pub fn routes() -> Router<Arc<Core>> {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", post(change_password))
        .route("/api/setup", get(setup_status))
        .route("/api/setup/admin", post(setup_admin))
        .route("/api/setup/complete", post(setup_complete))
        .route("/api/users", get(users).post(create_user))
        .route("/api/users/{id}", put(update_user))
        .route("/api/sessions", get(sessions))
        .route("/api/sessions/{id}", delete(revoke_session))
        .route("/api/settings", get(get_settings))
        .route("/api/settings/dealership", put(put_dealership))
        .route("/api/settings/app", put(put_app))
        .route("/api/settings/website", put(put_website))
        .route("/api/google", get(google_status))
        .route("/api/google/client", post(google_client).delete(google_forget))
        .route("/api/google/connect", post(google_connect))
        .route("/api/google/disconnect", post(google_disconnect))
        .route("/oauth/google/callback", get(google_callback))
        .route("/api/google/folders", post(google_provision))
        .route("/api/google/sheet", post(google_provision))
        .route("/api/google/notice/dismiss", post(google_notice_dismiss))
        .route("/api/google/sheet/select", post(google_select_sheet))
        .route("/api/google/mapping", get(get_mapping).put(put_mapping))
        .route("/api/google/preview", get(sheet_preview))
        .route("/api/google/test", post(google_test))
        .route("/api/network", get(network))
        .route("/api/network/restart", post(network_restart))
        .route("/api/network/firewall", post(firewall))
        .route("/ca.cer", get(ca_cert))
        .route("/api/backups", get(backups).post(backup_now))
        .route("/api/backups/{name}", get(backup_download))
        .route("/api/backups/{name}/restore", post(backup_restore))
        // No size limit: streamed to disk, administrators only, on this computer only.
        .route("/api/backups/upload-restore", post(backup_upload_restore).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/api/audit", get(audit_search))
        .route("/api/audit.csv", get(audit_csv))
        .route("/api/updates", get(update_check))
        .route("/api/updates/install", post(update_install))
        .route("/api/diagnostics", get(diagnostics))
        .route("/api/erase", post(erase))
        .route("/api/templates/sheet.csv", get(template_csv))
}

fn cookie(token: &str, max_age: i64, https: Option<Extension<Https>>) -> HeaderValue {
    let (name, secure) = if https.is_some_and(|h| h.0.0) { (COOKIE, "; Secure") } else { (COOKIE_HTTP, "") };
    let v = format!("{name}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}");
    HeaderValue::from_str(&v).unwrap_or(HeaderValue::from_static("sac_session=; Path=/; Max-Age=0"))
}

fn user_json(core: &Core, u: &auth::User, token: &str) -> AppResult<Value> {
    let setup_complete = core.read(|c| Ok(settings::app(c)?.setup_complete))?;
    Ok(json!({"user": u, "csrf": auth::csrf_for(token), "setup_complete": setup_complete, "permissions": auth::PERMISSIONS}))
}

async fn session(State(core): S, me: Me) -> J {
    Ok(Json(user_json(&core, &me.user, &me.token)?))
}

#[derive(Deserialize)]
struct Login {
    username: String,
    password: String,
    #[serde(default)]
    remember: bool,
}

async fn login(
    State(core): S,
    ClientIp(ip): ClientIp,
    https: Option<Extension<Https>>,
    headers: HeaderMap,
    Json(b): Json<Login>,
) -> AppResult<Response> {
    core.limiter.attempt(&ip, &b.username)?;
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().take(200).collect::<String>();
    let res = core.tx(|c| {
        let r = auth::login(c, &b.username, &b.password, b.remember, &ip, &ua);
        let who =
            Actor { user_id: r.as_ref().ok().map(|(u, _)| u.id.clone()), username: b.username.chars().take(60).collect(), ip: ip.clone() };
        audit::record(
            c,
            &who,
            if r.is_ok() { "auth.login" } else { "auth.login_failed" },
            None,
            if r.is_ok() { "Signed in" } else { "Sign-in failed" },
            None,
            None,
        )?;
        Ok(r)
    })?;
    let (user, token) = res?;
    core.limiter.succeeded(&ip, &b.username);
    let max_age = if b.remember { 30 * 86400 } else { 12 * 3600 };
    let mut r = Json(user_json(&core, &user, &token)?).into_response();
    r.headers_mut().insert(header::SET_COOKIE, cookie(&token, max_age, https));
    Ok(r)
}

async fn logout(State(core): S, me: Me, https: Option<Extension<Https>>) -> AppResult<Response> {
    core.tx(|c| {
        auth::logout(c, &me.token)?;
        audit::record(c, &me.actor(), "auth.logout", None, "Signed out", None, None)
    })?;
    let mut r = Json(json!({"ok": true})).into_response();
    r.headers_mut().insert(header::SET_COOKIE, cookie("", 0, https));
    Ok(r)
}

#[derive(Deserialize)]
struct PasswordChange {
    current: String,
    new: String,
}

async fn change_password(State(core): S, me: Me, Json(b): Json<PasswordChange>) -> J {
    auth::check_new_password(&b.current, &b.new)?;
    core.limiter.attempt(&me.ip, &me.user.username)?;
    core.tx(|c| {
        auth::change_own_password(c, &me.user.id, &me.token, &b.current, &b.new)?;
        audit::record(c, &me.actor(), "auth.password_change", None, "Changed own password", None, None)
    })?;
    core.limiter.succeeded(&me.ip, &me.user.username);
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- setup

async fn setup_status(State(core): S, ClientIp(ip): ClientIp) -> J {
    let (users, app) = core.read(|c| Ok((auth::user_count(c)?, settings::app(c)?)))?;
    let local = ip.parse::<std::net::IpAddr>().is_ok_and(|i| i.is_loopback());
    Ok(Json(
        json!({"needs_admin": users == 0, "setup_complete": app.setup_complete, "local": local, "version": env!("CARGO_PKG_VERSION"), "theme": app.theme}),
    ))
}

/// Create the first administrator. Only on this computer, and only while there are no users.
async fn setup_admin(State(core): S, Local(ip): Local, https: Option<Extension<Https>>, Json(u): Json<NewUser>) -> AppResult<Response> {
    let token = core.tx(|c| {
        if auth::user_count(c)? > 0 {
            return Err(AppError::Conflict("An administrator already exists. Sign in instead.".into()));
        }
        let user = auth::create_user(c, &NewUser { role: "admin".into(), must_change_password: false, ..u.clone() })?;
        audit::record(
            c,
            &Actor { user_id: Some(user.id.clone()), username: user.username.clone(), ip: ip.to_string() },
            "users.create",
            None,
            "Created the first administrator",
            None,
            None,
        )?;
        let (_, token) = auth::login(c, &user.username, &u.password, true, &ip.to_string(), "setup")?;
        Ok(token)
    })?;
    let user = core.read(|c| auth::session_user(c, &token))?.ok_or(AppError::Unauthorized)?.0;
    let mut r = Json(user_json(&core, &user, &token)?).into_response();
    r.headers_mut().insert(header::SET_COOKIE, cookie(&token, 30 * 86400, https));
    Ok(r)
}

async fn setup_complete(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    core.tx(|c| {
        let mut a = settings::app(c)?;
        a.setup_complete = true;
        settings::save_app(c, &a)?;
        audit::record(c, &me.actor(), "settings.setup_complete", None, "Finished the setup wizard", None, None)
    })?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- users

async fn users(State(core): S, me: Me) -> J {
    me.require("users.manage")?;
    Ok(Json(json!({"users": core.read(auth::list_users)?, "roles": auth::ROLES, "permissions": auth::PERMISSIONS})))
}

async fn create_user(State(core): S, me: Me, Json(u): Json<NewUser>) -> J {
    me.require("users.manage")?;
    let user = core.tx(|c| {
        let user = auth::create_user(c, &u)?;
        auth::may_manage(&me.user, &user)?;
        audit::record(c, &me.actor(), "users.create", None, &format!("Created user {} ({})", user.username, user.role), None, None)?;
        Ok(user)
    })?;
    Ok(Json(json!(user)))
}

async fn update_user(State(core): S, me: Me, Path(id): Path<String>, Json(p): Json<UserPatch>) -> J {
    me.require("users.manage")?;
    let user = core.tx(|c| {
        let before = auth::get_user(c, &id)?;
        auth::may_manage(&me.user, &before)?;
        let user = auth::update_user(c, &id, &p)?;
        auth::may_manage(&me.user, &user)?;
        // Turning someone off, changing their role or password signs them out everywhere.
        if p.active == Some(false) || p.role.is_some() || p.password.is_some() || p.overrides.is_some() {
            auth::revoke_user_sessions(c, &id)?;
        }
        let (b, a) = audit::diff(&json!(before), &json!(user));
        audit::record(c, &me.actor(), "users.update", None, &format!("Changed user {}", user.username), Some(b), Some(a))?;
        Ok(user)
    })?;
    Ok(Json(json!(user)))
}

async fn sessions(State(core): S, me: Me) -> J {
    me.require("users.manage")?;
    Ok(Json(json!(core.read(auth::list_sessions)?)))
}

async fn revoke_session(State(core): S, me: Me, Path(id): Path<String>) -> J {
    me.require("users.manage")?;
    core.tx(|c| {
        let owner: Option<String> = c.query_row("SELECT user_id FROM user_sessions WHERE id = ?1", [&id], |r| r.get(0)).optional()?;
        if let Some(owner) = owner {
            auth::may_manage(&me.user, &auth::get_user(c, &owner)?)?;
        }
        auth::revoke_session(c, &id)?;
        audit::record(c, &me.actor(), "users.session_revoke", None, "Signed out a session", None, None)
    })?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- settings

async fn get_settings(State(core): S, me: Me) -> J {
    let (d, a, w, g) = core.read(|c| Ok((settings::dealership(c)?, settings::app(c)?, settings::website(c)?, settings::google(c)?)))?;
    let autostart = core.host.autostart();
    // Everyone sees dealership and display settings; integration details only for managers.
    let admin = me.user.can("settings.manage");
    let mut a = json!(a);
    if let Some(o) = a.as_object_mut().filter(|_| !admin) {
        o.remove("server");
    }
    Ok(Json(
        json!({"dealership": d, "app": a, "website": w, "google": if admin { json!(g) } else { Value::Null }, "autostart": autostart, "bundle": core.host.bundle(), "data_dir": if admin { json!(core.paths.root) } else { Value::Null }, "secret_store": if admin { json!(core.secret_store) } else { Value::Null }}),
    ))
}

async fn put_dealership(State(core): S, me: Me, Json(d): Json<settings::Dealership>) -> J {
    me.require("settings.manage")?;
    core.tx(|c| {
        let before = settings::dealership(c)?;
        settings::save_dealership(c, &d)?;
        let (b, a) = audit::diff(&json!(before), &json!(d));
        audit::record(c, &me.actor(), "settings.dealership", None, "Changed dealership details", Some(b), Some(a))
    })?;
    Ok(Json(json!(d)))
}

#[derive(Deserialize)]
struct AppIn {
    #[serde(flatten)]
    app: settings::App,
    autostart: Option<bool>,
}

async fn put_app(State(core): S, me: Me, Json(b): Json<AppIn>) -> J {
    me.require("settings.manage")?;
    let restart = core.tx(|c| {
        let before = settings::app(c)?;
        settings::save_app(c, &b.app)?;
        let (x, y) = audit::diff(&json!(before), &json!(b.app));
        audit::record(c, &me.actor(), "settings.app", None, "Changed application settings", Some(x), Some(y))?;
        Ok(before.server != b.app.server)
    })?;
    if let Some(on) = b.autostart {
        core.host.set_autostart(on)?;
    }
    if restart {
        super::lan().restart(core.clone()).await;
    }
    core.sync_wake.notify_one();
    Ok(Json(json!(core.read(settings::app)?)))
}

async fn put_website(State(core): S, me: Me, Json(w): Json<settings::Website>) -> J {
    me.require("settings.manage")?;
    core.tx(|c| {
        let before = settings::website(c)?;
        settings::save_website(c, &w)?;
        let (x, y) = audit::diff(&json!(before), &json!(w));
        audit::record(c, &me.actor(), "settings.website", None, "Changed website publishing settings", Some(x), Some(y))?;
        // Status text or rules changed: rewrite every listed row.
        if before.available_status != w.available_status || before.min_photos != w.min_photos {
            crate::sync::resync_all(c)?;
        }
        Ok(())
    })?;
    core.sync_wake.notify_one();
    Ok(Json(json!(w)))
}

// ---------------------------------------------------------------- Google

async fn google_status(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    let g = core.read(settings::google)?;
    let client = crate::google::client(&core).map(|(c, source)| json!({"client_id": c.client_id, "source": source}));
    Ok(Json(json!({"connected": crate::google::connected(&core), "client": client, "settings": g, "scopes": crate::google::SCOPES})))
}

#[derive(Deserialize)]
struct ClientJson {
    json: String,
}

async fn google_client(State(core): S, me: Me, _l: Local, Json(b): Json<ClientJson>) -> J {
    me.require("settings.manage")?;
    let id = crate::google::import_client(&core, &b.json)?;
    core.tx(|c| audit::record(c, &me.actor(), "google.client", None, "Saved the Google OAuth client", None, None))?;
    Ok(Json(json!({"client_id": id})))
}

async fn google_forget(State(core): S, me: Me, _l: Local) -> J {
    me.require("settings.manage")?;
    crate::google::forget_client(&core).await?;
    core.tx(|c| audit::record(c, &me.actor(), "google.client_forget", None, "Removed the Google OAuth client", None, None))?;
    Ok(Json(json!({"ok": true})))
}

/// Start Google sign-in in the system browser. Only on this computer: the answer comes back
/// to 127.0.0.1.
async fn google_connect(State(core): S, me: Me, _l: Local) -> J {
    me.require("settings.manage")?;
    let port = core.loopback_port.load(std::sync::atomic::Ordering::SeqCst);
    let url = crate::google::begin(&core, &format!("http://127.0.0.1:{port}/oauth/google/callback"))?;
    let opened = core.host.open_url(&url).is_ok();
    Ok(Json(json!({"url": url, "opened": opened})))
}

#[derive(Deserialize)]
struct Callback {
    #[serde(default)]
    state: String,
    code: Option<String>,
    error: Option<String>,
}

async fn google_callback(State(core): S, _l: Local, Query(q): Query<Callback>) -> Html<String> {
    let (title, body) = match crate::google::finish(&core, &q.state, q.code.as_deref(), q.error.as_deref()).await {
        Ok(email) => {
            core.host.show();
            let who = format!("Signed in as {}.", html_escape(&email));
            match crate::drive_sync::provision(&core).await {
                Ok(g) => (
                    "Google connected",
                    format!(
                        "{who} Photos and documents go in the Google Drive folder “{}”, and the website reads the sheet <a href=\"https://docs.google.com/spreadsheets/d/{}/edit\">{}</a>. You can close this tab and return to the Inventory Manager.",
                        html_escape(&g.root_folder_name),
                        html_escape(&g.spreadsheet_id),
                        html_escape(&g.spreadsheet_name),
                    ),
                ),
                Err(e) => {
                    let msg = e.to_string();
                    let _ = core.tx(|c| {
                        let mut g = settings::google(c)?;
                        g.last_error = msg.clone();
                        settings::save_google(c, &g)
                    });
                    core.emit("google", None);
                    (
                        "Google connected, setup not finished",
                        format!(
                            "{who} The Drive folders or the website sheet couldn't be made yet: {}<br><br>Fix that, then in the Inventory Manager open Settings → Google and press <strong>Create folders</strong> or <strong>Create sheet</strong>.",
                            html_escape(&msg)
                        ),
                    )
                }
            }
        }
        Err(e) => ("Google sign-in didn't finish", html_escape(&e.to_string())),
    };
    Html(format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title><body style=\"font-family:system-ui;max-width:36rem;margin:4rem auto;line-height:1.5\"><h1 style=\"color:#790f16\">{title}</h1><p>{body}</p></body>"
    ))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn google_disconnect(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    crate::google::disconnect(&core).await?;
    core.tx(|c| audit::record(c, &me.actor(), "google.disconnect", None, "Disconnected Google", None, None))?;
    Ok(Json(json!({"ok": true})))
}

/// "Create folders" / "Check folders" / "Create sheet": the same find-or-make as after sign-in.
async fn google_provision(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    let g = crate::drive_sync::provision(&core).await?;
    core.tx(|c| audit::record(c, &me.actor(), "google.folders", None, "Checked the Drive folders and the website sheet", None, None))?;
    Ok(Json(json!(g)))
}

async fn google_notice_dismiss(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    core.tx(|c| {
        let mut g = settings::google(c)?;
        g.notice.clear();
        settings::save_google(c, &g)
    })?;
    core.emit("google", None);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct SheetIn {
    #[serde(default)]
    spreadsheet_id: String,
    #[serde(default)]
    tab: String,
}

async fn google_select_sheet(State(core): S, me: Me, Json(b): Json<SheetIn>) -> J {
    me.require("settings.manage")?;
    let g = crate::publish::select_sheet(&core, b.spreadsheet_id.trim(), b.tab.trim()).await?;
    core.tx(|c| {
        audit::record(c, &me.actor(), "google.sheet_select", None, "Chose the inventory sheet", None, None)?;
        crate::sync::resync_all(c)?;
        Ok(())
    })?;
    core.sync_wake.notify_one();
    Ok(Json(json!(g)))
}

async fn get_mapping(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    Ok(Json(
        json!({"mapping": core.read(crate::publish::mapping)?, "fields": crate::publish::PUBLIC_FIELDS, "template": crate::publish::template_headers()}),
    ))
}

async fn put_mapping(State(core): S, me: Me, Json(m): Json<Vec<(String, String)>>) -> J {
    me.require("settings.manage")?;
    core.tx(|c| {
        crate::publish::save_mapping(c, &m)?;
        audit::record(c, &me.actor(), "google.mapping", None, "Changed the spreadsheet column mapping", None, Some(json!(m)))?;
        crate::sync::resync_all(c)?;
        Ok(())
    })?;
    core.sync_wake.notify_one();
    Ok(Json(json!({"ok": true})))
}

async fn sheet_preview(State(core): S, me: Me) -> J {
    me.require("sync.manage")?;
    Ok(Json(json!(crate::publish::preview(&core).await?)))
}

#[derive(Deserialize)]
struct TestWhat {
    what: String,
}

async fn google_test(State(core): S, me: Me, Json(b): Json<TestWhat>) -> J {
    me.require("settings.manage")?;
    let r = match b.what.as_str() {
        "drive" => crate::drive_sync::test_drive(&core).await,
        "sheet" => crate::publish::test_sheet(&core).await,
        _ => Err(AppError::msg("Unknown test.")),
    };
    Ok(Json(match r {
        Ok(m) => json!({"ok": true, "message": m}),
        Err(e) => json!({"ok": false, "message": e.to_string()}),
    }))
}

async fn template_csv(_me: Me) -> Response {
    file_response(crate::publish::TEMPLATE_CSV.as_bytes().to_vec(), "text/csv", "inventory-template.csv", false)
}

// ---------------------------------------------------------------- network

async fn network(State(core): S, _me: Me) -> J {
    let lan = core.lan.lock().unwrap_or_else(|e| e.into_inner()).clone();
    // Plain http by name (opens without a certificate warning); else by address.
    let best = lan.mdns_url.clone().or(lan.http_url.clone()).or(lan.https_url.clone());
    let qr = best.as_deref().map(crate::net::qr_svg).transpose()?;
    Ok(Json(json!({"status": lan, "interfaces": crate::net::interfaces(), "qr_svg": qr, "os": std::env::consts::OS})))
}

async fn network_restart(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    super::lan().restart(core.clone()).await;
    Ok(Json(json!(core.lan.lock().unwrap_or_else(|e| e.into_inner()).clone())))
}

/// Fedora: let the app serve the standard ports and let phones through the firewall (ports and
/// mDNS). Asks for the administrator password, then restarts the network server so the address
/// needs no port number. The RPM does the same when it's installed.
async fn firewall(State(core): S, me: Me, _l: Local) -> J {
    me.require("settings.manage")?;
    if !cfg!(target_os = "linux") {
        return Err(AppError::msg(
            "Windows asks the first time the network server starts: choose Private networks. If phones can't connect, allow the app on Private networks in Windows Security → Firewall & network protection → Allow an app through firewall.",
        ));
    }
    let s = core.read(settings::app)?.server;
    let (http, https) = (s.port.to_string(), s.https_port.to_string());
    let out = tokio::task::spawn_blocking(move || {
        std::process::Command::new("pkexec")
            .args(["env", &format!("SAC_HTTP_PORT={http}"), &format!("SAC_HTTPS_PORT={https}"), "sh", "-c", ALLOW_PHONES])
            .output()
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
    .map_err(|e| AppError::msg(format!("Couldn't ask for the administrator password (pkexec): {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AppError::msg(match out.status.code() {
            Some(126 | 127) => "Nothing was changed: the administrator password wasn't given.".to_string(),
            _ => format!("Not everything could be changed: {}", if err.is_empty() { "unknown error" } else { &err }),
        }));
    }
    core.tx(|c| {
        audit::record(
            c,
            &me.actor(),
            "network.firewall",
            None,
            &format!("Allowed phones to connect (ports {} and {}, mDNS)", s.port, s.https_port),
            None,
            None,
        )
    })?;
    super::lan().restart(core.clone()).await;
    Ok(Json(json!(core.lan.lock().unwrap_or_else(|e| e.into_inner()).clone())))
}

const ALLOW_PHONES: &str = include_str!("../../linux/allow-phones.sh");

/// The local certificate authority, for phones to trust (public information).
async fn ca_cert(State(core): S) -> AppResult<Response> {
    let der = crate::net::ca_der(&core.paths.tls())?;
    Ok(file_response(der, "application/x-x509-ca-cert", "surratt-inventory-ca.cer", false))
}

// ---------------------------------------------------------------- backups

async fn backups(State(core): S, me: Me) -> J {
    me.require("backups.manage")?;
    Ok(Json(
        json!({"files": crate::backup::list(&core.paths.backups())?, "history": crate::backup_jobs::history(&core)?, "dir": core.paths.backups(), "schedule": core.read(crate::settings::app)?.backup_schedule}),
    ))
}

async fn backup_now(State(core): S, me: Me) -> J {
    me.require("backups.manage")?;
    let c2 = core.clone();
    let who = me.actor();
    let p = tokio::task::spawn_blocking(move || crate::backup_jobs::create(&c2, &who, "manual"))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
    core.sync_wake.notify_one();
    Ok(Json(json!({"file": p.file_name().map(|n| n.to_string_lossy().to_string())})))
}

async fn backup_download(State(core): S, me: Me, Path(name): Path<String>) -> AppResult<Response> {
    me.require("backups.manage")?;
    let p = crate::backup_jobs::path_of(&core, &name)?;
    core.tx(|c| audit::record(c, &me.actor(), "backup.download", None, &format!("Downloaded backup {name}"), None, None))?;
    Ok(file_response(tokio::fs::read(&p).await?, "application/zip", &name, false))
}

async fn restore_from(core: Arc<Core>, me: &Me, path: std::path::PathBuf) -> J {
    me.require("backups.manage")?;
    let who = me.actor();
    let c2 = core.clone();
    // Core::restore keeps the previous data beside the restored copy, so it can be undone.
    let m = tokio::task::spawn_blocking(move || crate::backup_jobs::restore(&c2, &who, &path))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
    // The restored copy's folder and sheet may be in the Drive trash or in another Google
    // account: check them now (switching if needed), so the answer says where everything goes.
    let connected = crate::google::connected(&core);
    let google = if connected {
        match crate::drive_sync::provision(&core).await {
            Ok(g) => Some(g),
            Err(e) => {
                tracing::warn!("checking Google after the restore: {e}");
                None
            }
        }
    } else {
        None
    };
    core.emit("all", None);
    Ok(Json(json!({"manifest": m, "connected": connected, "google": google})))
}

async fn backup_restore(State(core): S, me: Me, _l: Local, Path(name): Path<String>) -> J {
    let p = crate::backup_jobs::path_of(&core, &name)?;
    restore_from(core, &me, p).await
}

async fn backup_upload_restore(State(core): S, me: Me, _l: Local, mut mp: Multipart) -> J {
    me.require("backups.manage")?;
    let mut field =
        mp.next_field().await.map_err(|e| AppError::msg(e.to_string()))?.ok_or_else(|| AppError::msg("Choose a backup file."))?;
    let dir = core.paths.backups().join("uploaded");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!("uploaded-{}.zip", crate::db::new_id()));
    // Backups with photos can be gigabytes: write to disk as it arrives.
    let written = async {
        use tokio::io::AsyncWriteExt;
        let mut f = tokio::fs::File::create(&p).await?;
        while let Some(chunk) = field.chunk().await.map_err(|e| AppError::msg(format!("Upload interrupted: {e}")))? {
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        Ok::<_, AppError>(())
    }
    .await;
    if let Err(e) = written {
        let _ = std::fs::remove_file(&p);
        return Err(e);
    }
    let r = restore_from(core, &me, p.clone()).await;
    let _ = std::fs::remove_file(&p);
    r
}

// ---------------------------------------------------------------- activity log

fn entries(core: &Core, me: &Me, q: &audit::Query) -> AppResult<Vec<audit::Entry>> {
    let mut rows = core.read(|c| audit::search(c, q))?;
    if !me.user.can("vehicles.costs") {
        audit::hide_costs(&mut rows);
    }
    Ok(rows)
}

async fn audit_search(State(core): S, me: Me, Query(q): Query<audit::Query>) -> J {
    me.require("audit.view")?;
    Ok(Json(json!(entries(&core, &me, &q)?)))
}

async fn audit_csv(State(core): S, me: Me, Query(q): Query<audit::Query>) -> AppResult<Response> {
    me.require("audit.view")?;
    let rows = entries(&core, &me, &audit::Query { limit: Some(100_000), ..q })?;
    Ok(file_response(audit::csv(&rows)?, "text/csv", "activity-log.csv", false))
}

// ---------------------------------------------------------------- updates

async fn update_check(State(core): S, me: Me) -> J {
    me.require("updates.manage")?;
    let app = core.read(settings::app)?;
    let endpoint = format!("https://github.com/{}/releases/latest/download/latest.json", app.update_repo);
    Ok(Json(json!(core.host.check_update(&endpoint).await?)))
}

async fn update_install(State(core): S, me: Me) -> J {
    me.require("updates.manage")?;
    if core.read(crate::sync::summary)?.running > 0 {
        return Err(AppError::Conflict("Sync is running. Try again when it finishes.".into()));
    }
    core.host.download_update().await?;
    let c2 = core.clone();
    let who = me.actor();
    tokio::task::spawn_blocking(move || crate::backup_jobs::create(&c2, &who, "pre-update"))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
    core.tx(|c| audit::record(c, &me.actor(), "updates.install", None, "Installed an update", None, None))?;
    core.host.install_update().await?;
    core.host.restart();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Erase {
    confirm: String,
}

/// Erase everything and start setup again. Only on this computer, only when typed out.
async fn erase(State(core): S, me: Me, _l: Local, Json(b): Json<Erase>) -> J {
    me.require("settings.manage")?;
    if b.confirm != "ERASE" {
        return Err(AppError::msg("Type ERASE to confirm."));
    }
    tracing::warn!(by = %me.actor().username, "erasing all data");
    let c2 = core.clone();
    tokio::task::spawn_blocking(move || c2.erase()).await.map_err(|e| AppError::Other(e.to_string()))??;
    crate::documents::ensure_templates(&core)?;
    // A clean start for the network server, tray and sync too.
    core.host.restart();
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- diagnostics

async fn diagnostics(State(core): S, me: Me) -> J {
    me.require("settings.manage")?;
    let (integrity, version, sync, g, users) = core.read(|c| {
        Ok((crate::db::integrity(c)?, crate::db::user_version(c)?, crate::sync::summary(c)?, settings::google(c)?, auth::user_count(c)?))
    })?;
    let online =
        core.http.send(&core.endpoints.connectivity, crate::http::Body::None, crate::http::Auth::None, None, "download").await.is_ok();
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "bundle": core.host.bundle(),
        "data_dir": core.paths.root,
        "database": {"integrity": integrity, "schema": version, "expected": crate::db::schema_version()},
        "secret_store": core.secret_store,
        "internet": online,
        "google": {"connected": crate::google::connected(&core), "spreadsheet": !g.spreadsheet_id.is_empty(), "folders": !g.root_folder_id.is_empty(), "last_error": g.last_error, "notice": g.notice, "last_sync_at": g.last_sync_at},
        "sync": sync,
        "network": core.lan.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        "ocr": crate::scan::ocr_available(),
        "users": users,
    })))
}
