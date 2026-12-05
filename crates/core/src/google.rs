//! Google sign-in (OAuth 2.0 for desktop apps: system browser, PKCE S256, loopback redirect to
//! this app's own server on 127.0.0.1) and thin Drive v3 / Sheets v4 calls.
//!
//! Scope is `drive.file` (plus `openid email` to show which account is connected): the app can
//! only see files it created, so nothing else in the account is exposed. Tokens stay in this
//! process: the refresh token in the OS keyring, the access token in memory. Browsers and
//! phones never receive either.

use crate::db;
use crate::error::{AppError, AppResult};
use crate::http::{Auth, Body, Reply};
use crate::settings;
use crate::state::Core;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SCOPES: &[&str] = &["https://www.googleapis.com/auth/drive.file", "openid", "email"];
const WHO: &str = "Google";
const CLIENT_KEY: &str = "google:client";
const REFRESH_KEY: &str = "google:refresh";
pub const NOT_CONNECTED: &str = "Google isn't connected. An administrator can connect it in Settings → Google.";
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const SHEET_MIME: &str = "application/vnd.google-apps.spreadsheet";

pub const NOT_SET_UP: &str = "Google Drive isn't set up yet. An administrator can create the Drive folders in Settings → Google.";

/// Errors that mean "waiting for an administrator", not "this job is broken": they don't use
/// up a job's attempts.
pub fn is_not_connected(e: &AppError) -> bool {
    let m = e.to_string();
    m == NOT_CONNECTED || m == NOT_SET_UP
}

pub fn not_set_up() -> AppError {
    AppError::Other(NOT_SET_UP.into())
}

fn not_connected() -> AppError {
    AppError::Other(NOT_CONNECTED.into())
}

#[derive(Default)]
pub struct State {
    token: Mutex<Option<(String, Instant)>>,
    pending: Mutex<Option<Pending>>,
    /// One folder-and-sheet setup at a time, so two can never make two trees.
    pub provisioning: tokio::sync::Mutex<()>,
}

struct Pending {
    state: String,
    verifier: String,
    redirect: String,
    created: Instant,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Client {
    pub client_id: String,
    pub client_secret: String,
}

/// Where the OAuth client came from: imported by an administrator, or built into this copy.
pub fn client(core: &Core) -> Option<(Client, &'static str)> {
    if let Ok(Some(s)) = core.secrets.get(CLIENT_KEY)
        && let Ok(c) = serde_json::from_str::<Client>(&s)
    {
        return Some((c, "imported"));
    }
    let id = option_env!("SAC_GOOGLE_CLIENT_ID").filter(|s| !s.is_empty())?;
    Some((Client { client_id: id.into(), client_secret: option_env!("SAC_GOOGLE_CLIENT_SECRET").unwrap_or_default().into() }, "built_in"))
}

/// Import the JSON file Google Cloud Console downloads for a Desktop OAuth client.
pub fn import_client(core: &Core, json_text: &str) -> AppResult<String> {
    let v: Value =
        serde_json::from_str(json_text).map_err(|_| AppError::msg("That file isn't the OAuth client JSON from Google Cloud Console."))?;
    if v.get("web").is_some() {
        return Err(AppError::msg("That's a Web application client. Create an OAuth client of type “Desktop app” and download its JSON."));
    }
    let i =
        v.get("installed").ok_or_else(|| AppError::msg("That file isn't a Desktop app OAuth client (it has no “installed” section)."))?;
    let id = i["client_id"].as_str().unwrap_or_default().trim();
    let secret = i["client_secret"].as_str().unwrap_or_default().trim();
    if !id.ends_with(".apps.googleusercontent.com") || id.len() > 200 {
        return Err(AppError::msg("The client ID in that file doesn't look like a Google OAuth client ID."));
    }
    core.secrets.set(CLIENT_KEY, &serde_json::to_string(&Client { client_id: id.into(), client_secret: secret.into() })?)?;
    Ok(id.to_string())
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Start signing in. `redirect` is this app's loopback callback, e.g.
/// http://127.0.0.1:PORT/oauth/google/callback. Returns the address to open in the browser.
pub fn begin(core: &Core, redirect: &str) -> AppResult<String> {
    let (c, _) = client(core).ok_or_else(|| AppError::msg("Import your Google OAuth client file first (Settings → Google → Step 1)."))?;
    let mut r = [0u8; 32];
    getrandom::fill(&mut r).map_err(|e| AppError::Other(e.to_string()))?;
    let verifier = b64(&r);
    getrandom::fill(&mut r).map_err(|e| AppError::Other(e.to_string()))?;
    let state = b64(&r);
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let url = reqwest::Url::parse_with_params(
        &core.endpoints.google_auth,
        &[
            ("client_id", c.client_id.as_str()),
            ("redirect_uri", redirect),
            ("response_type", "code"),
            ("scope", &SCOPES.join(" ")),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("state", &state),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )
    .map_err(|e| AppError::Other(e.to_string()))?
    .to_string();
    *core.google.pending.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Pending { state, verifier, redirect: redirect.into(), created: Instant::now() });
    Ok(url)
}

/// The browser came back to the loopback callback with `code` and `state`.
pub async fn finish(core: &Core, state: &str, code: Option<&str>, error: Option<&str>) -> AppResult<String> {
    let pending = {
        let mut p = core.google.pending.lock().unwrap_or_else(|e| e.into_inner());
        match p.as_ref() {
            Some(x) if x.state == state && x.created.elapsed() < Duration::from_secs(600) => p.take(),
            _ => None,
        }
    }
    .ok_or_else(|| AppError::msg("This sign-in answer doesn't match the one the app started. Start connecting again."))?;
    if let Some(e) = error {
        return Err(if e == "access_denied" {
            AppError::msg("Google access wasn't allowed.")
        } else {
            AppError::msg(format!("Google didn't connect ({e})."))
        });
    }
    let code = code.filter(|c| !c.is_empty()).ok_or_else(|| AppError::msg("Google's answer had no authorization code."))?;
    let (c, _) = client(core).ok_or_else(not_connected)?;
    let form = [
        ("code", code),
        ("client_id", c.client_id.as_str()),
        ("client_secret", c.client_secret.as_str()),
        ("redirect_uri", pending.redirect.as_str()),
        ("grant_type", "authorization_code"),
        ("code_verifier", pending.verifier.as_str()),
    ];
    let r = core.http.send(&core.endpoints.google_token, Body::Form(&form), Auth::None, None, WHO).await?;
    let j = r.json();
    if !r.ok() {
        return Err(AppError::provider(format!(
            "Google refused the sign-in: {}",
            j["error_description"].as_str().or(j["error"].as_str()).unwrap_or("unknown error")
        )));
    }
    let refresh = j["refresh_token"].as_str().ok_or_else(|| {
        AppError::provider(
            "Google didn't return a refresh token. Remove the app's access at myaccount.google.com/permissions and connect again.",
        )
    })?;
    let granted: Vec<String> = j["scope"].as_str().unwrap_or_default().split(' ').map(String::from).collect();
    if !granted.iter().any(|s| s.ends_with("/auth/drive.file")) {
        return Err(AppError::msg("Google Drive access wasn't granted. Connect again and leave the Google Drive box ticked."));
    }
    core.secrets.set(REFRESH_KEY, refresh)?;
    if let (Some(t), Some(exp)) = (j["access_token"].as_str(), j["expires_in"].as_u64()) {
        *core.google.token.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((t.to_string(), Instant::now() + Duration::from_secs(exp.saturating_sub(60))));
    }
    let email = j["id_token"].as_str().and_then(id_token_email).unwrap_or_default();
    core.tx(|conn| {
        let mut g = settings::google(conn)?;
        let changed_account = !g.account_email.is_empty() && !email.is_empty() && g.account_email != email;
        if changed_account {
            // A different account can't see the old account's app-created files.
            g = settings::Google::default();
        }
        g.account_email = email.clone();
        g.connected_at = db::now();
        g.scopes = granted.clone();
        g.last_error.clear();
        settings::save_google(conn, &g)?;
        crate::audit::record(
            conn,
            &crate::audit::Actor::system(),
            "google.connect",
            None,
            &format!("Connected Google account {email}"),
            None,
            None,
        )
    })?;
    core.emit("google", None);
    core.sync_wake.notify_one();
    Ok(email)
}

/// The email in an ID token from Google's token endpoint (received over TLS straight from
/// Google, so its signature isn't re-checked; it's only shown, never trusted for access).
fn id_token_email(t: &str) -> Option<String> {
    let payload = t.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()?["email"].as_str().map(String::from)
}

pub fn connected(core: &Core) -> bool {
    matches!(core.secrets.get(REFRESH_KEY), Ok(Some(_)))
}

pub async fn disconnect(core: &Core) -> AppResult<()> {
    if let Ok(Some(t)) = core.secrets.get(REFRESH_KEY) {
        // Best effort: also tell Google, so the grant disappears from the account.
        let _ = core.http.send(&core.endpoints.google_revoke, Body::Form(&[("token", t.as_str())]), Auth::None, None, WHO).await;
    }
    core.secrets.delete(REFRESH_KEY)?;
    *core.google.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
    core.tx(|c| {
        let mut g = settings::google(c)?;
        let who = g.account_email.clone();
        g.account_email.clear();
        g.connected_at.clear();
        g.scopes.clear();
        settings::save_google(c, &g)?;
        crate::audit::record(
            c,
            &crate::audit::Actor::system(),
            "google.disconnect",
            None,
            &format!("Disconnected Google account {who}"),
            None,
            None,
        )
    })?;
    core.emit("google", None);
    Ok(())
}

/// Forget this install's Google client and sign-in without asking Google: for a fresh start.
pub fn forget_secrets(core: &Core) {
    let _ = core.secrets.delete(REFRESH_KEY);
    let _ = core.secrets.delete(CLIENT_KEY);
    *core.google.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Forget the imported OAuth client (and the connection made with it).
pub async fn forget_client(core: &Core) -> AppResult<()> {
    disconnect(core).await?;
    core.secrets.delete(CLIENT_KEY)
}

async fn access_token(core: &Core, force: bool) -> AppResult<String> {
    if !force
        && let Some((t, exp)) = core.google.token.lock().unwrap_or_else(|e| e.into_inner()).clone()
        && Instant::now() < exp
    {
        return Ok(t);
    }
    let refresh = core.secrets.get(REFRESH_KEY)?.ok_or_else(not_connected)?;
    let (c, _) = client(core).ok_or_else(not_connected)?;
    let form = [
        ("client_id", c.client_id.as_str()),
        ("client_secret", c.client_secret.as_str()),
        ("refresh_token", refresh.as_str()),
        ("grant_type", "refresh_token"),
    ];
    let r = core.http.send(&core.endpoints.google_token, Body::Form(&form), Auth::None, None, WHO).await?;
    let j = r.json();
    if !r.ok() {
        if j["error"] == "invalid_grant" {
            // Revoked, password changed, or a Testing-mode app's 7-day limit: sign in again.
            core.secrets.delete(REFRESH_KEY)?;
            let msg = "Google sign-in expired or was revoked. An administrator needs to reconnect Google in Settings. (If this happens weekly, publish the OAuth consent screen to Production.)";
            core.tx(|conn| {
                let mut g = settings::google(conn)?;
                g.last_error = msg.into();
                settings::save_google(conn, &g)
            })?;
            core.emit("google", None);
            return Err(not_connected());
        }
        return Err(AppError::provider(format!("Google token refresh failed ({}).", j["error"].as_str().unwrap_or("unknown"))));
    }
    let t = j["access_token"].as_str().ok_or_else(|| AppError::provider("Google sent no access token."))?.to_string();
    let exp = j["expires_in"].as_u64().unwrap_or(3600);
    *core.google.token.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((t.clone(), Instant::now() + Duration::from_secs(exp.saturating_sub(60))));
    Ok(t)
}

/// Call a Google API, refreshing the access token once on 401. Errors carry Google's message.
pub async fn call(core: &Core, method: reqwest::Method, url: &str, body: Body<'_>) -> AppResult<Reply> {
    let mut token = access_token(core, false).await?;
    for attempt in 0..2 {
        let r = core.http.send_method(method.clone(), url, body, Auth::Bearer(&token), Some("application/json"), WHO).await?;
        if r.status == 401 && attempt == 0 {
            token = access_token(core, true).await?;
            continue;
        }
        if !r.ok() {
            let j = r.json();
            let m = j["error"]["message"].as_str().unwrap_or("").to_string();
            return Err(match r.status {
                // The Drive or Sheets API isn't turned on in the Cloud project the client belongs to.
                403 if m.contains("has not been used") || m.contains("is disabled") || j.to_string().contains("SERVICE_DISABLED") => {
                    AppError::provider(format!(
                        "Turn this API on for your Google Cloud project, wait a minute, then try again. Google says: {m}"
                    ))
                }
                403 if m.contains("insufficient") || m.contains("scope") => {
                    AppError::provider("Google says the app doesn't have permission for that. Reconnect Google and allow Drive access.")
                }
                // NotFound, not a provider error: the file is gone (or this Google account can't
                // see it), as opposed to a rate limit or an outage.
                404 => AppError::NotFound(format!(
                    "Google couldn't find that file or the app can't open it ({}). Files must be created by this app.",
                    if m.is_empty() { r.status.to_string() } else { m }
                )),
                403 => AppError::provider(format!(
                    "Google couldn't find that file or the app can't open it ({}). Files must be created by this app.",
                    if m.is_empty() { r.status.to_string() } else { m }
                )),
                _ => AppError::provider(format!("Google answered with an error ({}): {m}", r.status)),
            });
        }
        return Ok(r);
    }
    Err(not_connected())
}

pub async fn get_json(core: &Core, url: &str) -> AppResult<Value> {
    Ok(call(core, reqwest::Method::GET, url, Body::None).await?.json())
}

// ---------------------------------------------------------------- Drive

fn q(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

pub async fn create_folder(core: &Core, name: &str, parent: Option<&str>) -> AppResult<String> {
    let mut meta = json!({"name": name, "mimeType": FOLDER_MIME});
    if let Some(p) = parent {
        meta["parents"] = json!([p]);
    }
    let r =
        call(core, reqwest::Method::POST, &format!("{}/files?fields=id&supportsAllDrives=true", core.endpoints.drive), Body::Json(&meta))
            .await?;
    r.json()["id"].as_str().map(String::from).ok_or_else(|| AppError::provider("Google Drive didn't return the new folder."))
}

/// Find a file by name and type, in `parent` or anywhere, newest first (only files this app
/// created are visible).
pub async fn find_file(core: &Core, name: &str, mime: &str, parent: Option<&str>) -> AppResult<Option<String>> {
    let mut query = format!("name = '{}' and mimeType = '{}' and trashed = false", q(name), q(mime));
    if let Some(p) = parent {
        query.push_str(&format!(" and '{}' in parents", q(p)));
    }
    let url = reqwest::Url::parse_with_params(
        &format!("{}/files", core.endpoints.drive),
        &[("q", query.as_str()), ("fields", "files(id,name)"), ("pageSize", "10"), ("orderBy", "createdTime desc")],
    )
    .map_err(|e| AppError::Other(e.to_string()))?;
    Ok(get_json(core, url.as_str()).await?["files"][0]["id"].as_str().map(String::from))
}

pub async fn find_folder(core: &Core, name: &str, parent: &str) -> AppResult<Option<String>> {
    find_file(core, name, FOLDER_MIME, Some(parent)).await
}

/// The file exists, isn't trashed, and this sign-in can open it. Only "not found" counts as
/// gone; outages and rate limits are errors, so nothing is made twice because of them.
pub async fn usable(core: &Core, id: &str) -> AppResult<bool> {
    if id.is_empty() {
        return Ok(false);
    }
    match file_meta(core, id).await {
        Ok(m) => Ok(m["trashed"] != true),
        Err(AppError::NotFound(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

pub async fn ensure_folder(core: &Core, name: &str, parent: &str) -> AppResult<String> {
    match find_folder(core, name, parent).await? {
        Some(id) => Ok(id),
        None => create_folder(core, name, Some(parent)).await,
    }
}

/// Folders and spreadsheets this app can open (it only sees what it created).
pub async fn list_files(core: &Core, mime: &str) -> AppResult<Vec<Value>> {
    let query = format!("mimeType = '{mime}' and trashed = false");
    let url = reqwest::Url::parse_with_params(
        &format!("{}/files", core.endpoints.drive),
        &[
            ("q", query.as_str()),
            ("fields", "files(id,name,parents,modifiedTime,webViewLink)"),
            ("pageSize", "200"),
            ("orderBy", "modifiedTime desc"),
        ],
    )
    .map_err(|e| AppError::Other(e.to_string()))?;
    Ok(get_json(core, url.as_str()).await?["files"].as_array().cloned().unwrap_or_default())
}

pub async fn file_meta(core: &Core, id: &str) -> AppResult<Value> {
    get_json(
        core,
        &format!(
            "{}/files/{}?fields=id,name,mimeType,parents,trashed,webViewLink,capabilities(canEdit,canAddChildren)&supportsAllDrives=true",
            core.endpoints.drive, id
        ),
    )
    .await
}

/// Rename and/or move a file or folder.
pub async fn update_file(
    core: &Core,
    id: &str,
    name: Option<&str>,
    add_parent: Option<&str>,
    remove_parent: Option<&str>,
) -> AppResult<()> {
    let mut url = format!("{}/files/{}?fields=id&supportsAllDrives=true", core.endpoints.drive, id);
    if let Some(p) = add_parent {
        url.push_str(&format!("&addParents={p}"));
    }
    if let Some(p) = remove_parent {
        url.push_str(&format!("&removeParents={p}"));
    }
    let meta = match name {
        Some(n) => json!({"name": n}),
        None => json!({}),
    };
    call(core, reqwest::Method::PATCH, &url, Body::Json(&meta)).await?;
    Ok(())
}

fn multipart(meta: &Value, mime: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("sac-{}", db::new_id());
    let mut body = Vec::with_capacity(bytes.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/related; boundary={boundary}"), body)
}

/// Upload a new file into a folder. Returns its id.
pub async fn upload(core: &Core, name: &str, mime: &str, bytes: &[u8], parent: &str) -> AppResult<String> {
    let (ct, body) = multipart(&json!({"name": name, "parents": [parent]}), mime, bytes);
    let r = call(
        core,
        reqwest::Method::POST,
        &format!("{}/files?uploadType=multipart&fields=id&supportsAllDrives=true", core.endpoints.drive_upload),
        Body::Raw(&ct, &body),
    )
    .await?;
    r.json()["id"].as_str().map(String::from).ok_or_else(|| AppError::provider("Google Drive didn't return the uploaded file."))
}

/// Replace a file's contents (same id, so links keep working).
pub async fn replace(core: &Core, id: &str, mime: &str, bytes: &[u8]) -> AppResult<()> {
    let (ct, body) = multipart(&json!({}), mime, bytes);
    call(
        core,
        reqwest::Method::PATCH,
        &format!("{}/files/{}?uploadType=multipart&fields=id&supportsAllDrives=true", core.endpoints.drive_upload, id),
        Body::Raw(&ct, &body),
    )
    .await?;
    Ok(())
}

/// Anyone with the link can view this one file (website photos only).
pub async fn share_public(core: &Core, id: &str) -> AppResult<()> {
    call(
        core,
        reqwest::Method::POST,
        &format!("{}/files/{}/permissions?supportsAllDrives=true", core.endpoints.drive, id),
        Body::Json(&json!({"role": "reader", "type": "anyone"})),
    )
    .await?;
    Ok(())
}

pub async fn trash(core: &Core, id: &str) -> AppResult<()> {
    call(
        core,
        reqwest::Method::PATCH,
        &format!("{}/files/{}?supportsAllDrives=true", core.endpoints.drive, id),
        Body::Json(&json!({"trashed": true})),
    )
    .await?;
    Ok(())
}

pub async fn download(core: &Core, id: &str) -> AppResult<Vec<u8>> {
    Ok(call(core, reqwest::Method::GET, &format!("{}/files/{}?alt=media&supportsAllDrives=true", core.endpoints.drive, id), Body::None)
        .await?
        .body)
}

/// Can the public fetch this image without signing in? (unauthenticated GET, image/* back)
pub async fn public_image_ok(core: &Core, url: &str) -> bool {
    match core.http.send(url, Body::None, Auth::None, Some("image/*"), "the image host").await {
        Ok(r) => r.ok() && r.content_type.starts_with("image/") && r.body.len() > 100,
        Err(_) => false,
    }
}

/// The public address for a shared Drive image: the lh3 host if it serves the image without
/// sign-in, else the thumbnail endpoint. None when neither works (yet).
pub async fn public_image_url(core: &Core, id: &str) -> Option<String> {
    for pattern in [&core.endpoints.drive_image, &core.endpoints.drive_thumb] {
        let url = pattern.replace("{id}", id);
        if public_image_ok(core, &url).await {
            return Some(url);
        }
    }
    None
}

// ---------------------------------------------------------------- Sheets

/// Create a spreadsheet inside a folder with one sheet and a header row.
pub async fn create_sheet(core: &Core, name: &str, folder: &str, tab: &str, headers: &[String]) -> AppResult<String> {
    let meta = json!({"name": name, "mimeType": SHEET_MIME, "parents": [folder]});
    let r =
        call(core, reqwest::Method::POST, &format!("{}/files?fields=id&supportsAllDrives=true", core.endpoints.drive), Body::Json(&meta))
            .await?;
    let id = r.json()["id"].as_str().map(String::from).ok_or_else(|| AppError::provider("Google didn't return the new spreadsheet."))?;
    let info = sheet_info(core, &id).await?;
    let first = info.first().ok_or_else(|| AppError::provider("The new spreadsheet has no sheet."))?;
    let rename = json!({"requests": [
        {"updateSheetProperties": {"properties": {"sheetId": first.0, "title": tab, "gridProperties": {"frozenRowCount": 1, "columnCount": headers.len().max(1)}}, "fields": "title,gridProperties.frozenRowCount,gridProperties.columnCount"}},
        {"updateCells": {"start": {"sheetId": first.0, "rowIndex": 0, "columnIndex": 0}, "rows": [{"values": headers.iter().map(|h| json!({"userEnteredValue": {"stringValue": h}, "userEnteredFormat": {"textFormat": {"bold": true}}})).collect::<Vec<_>>()}], "fields": "userEnteredValue,userEnteredFormat.textFormat.bold"}}
    ]});
    batch_update(core, &id, &rename).await?;
    Ok(id)
}

/// (sheetId, title) for each tab.
pub async fn sheet_info(core: &Core, spreadsheet: &str) -> AppResult<Vec<(i64, String)>> {
    let j =
        get_json(core, &format!("{}/spreadsheets/{}?fields=sheets.properties(sheetId,title)", core.endpoints.sheets, spreadsheet)).await?;
    Ok(j["sheets"]
        .as_array()
        .map(|a| {
            a.iter().filter_map(|s| Some((s["properties"]["sheetId"].as_i64()?, s["properties"]["title"].as_str()?.to_string()))).collect()
        })
        .unwrap_or_default())
}

/// All values of a tab as text (formulas as written, so =IMAGE() cells read back as formulas).
pub async fn read_values(core: &Core, spreadsheet: &str, tab: &str) -> AppResult<Vec<Vec<String>>> {
    let range = format!("'{}'", tab.replace('\'', "''"));
    let url = reqwest::Url::parse_with_params(
        &format!("{}/spreadsheets/{}/values/{}", core.endpoints.sheets, spreadsheet, urlencode(&range)),
        &[("valueRenderOption", "FORMULA"), ("majorDimension", "ROWS")],
    )
    .map_err(|e| AppError::Other(e.to_string()))?;
    let j = get_json(core, url.as_str()).await?;
    Ok(j["values"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    r.as_array()
                        .map(|c| {
                            c.iter()
                                .map(|v| match v {
                                    Value::String(s) => s.clone(),
                                    Value::Null => String::new(),
                                    other => other.to_string(),
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default())
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~!".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Tests: act as signed in, with a short-lived access token.
#[cfg(test)]
pub fn test_sign_in(core: &Core) {
    *core.google.token.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(("test-token".into(), Instant::now() + std::time::Duration::from_secs(600)));
}

pub async fn batch_update(core: &Core, spreadsheet: &str, body: &Value) -> AppResult<Value> {
    Ok(call(core, reqwest::Method::POST, &format!("{}/spreadsheets/{}:batchUpdate", core.endpoints.sheets, spreadsheet), Body::Json(body))
        .await?
        .json())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_email_from_id_token() {
        let payload = b64(br#"{"email":"lot@example.com","sub":"1"}"#);
        assert_eq!(id_token_email(&format!("x.{payload}.y")).as_deref(), Some("lot@example.com"));
        assert_eq!(id_token_email("garbage"), None);
    }

    #[test]
    fn imports_only_desktop_clients() {
        let core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        assert!(import_client(&core, r#"{"web":{"client_id":"a.apps.googleusercontent.com"}}"#).is_err());
        assert!(import_client(&core, "nope").is_err());
        import_client(&core, r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","client_secret":"GOCSPX-x"}}"#).unwrap();
        assert_eq!(client(&core).unwrap().1, "imported");
    }

    #[tokio::test]
    async fn pkce_flow_and_refresh() {
        use wiremock::matchers::{body_string_contains, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let id_token = format!("h.{}.s", b64(br#"{"email":"lot@example.com"}"#));
        Mock::given(method("POST")).and(path("/oauth/token")).and(body_string_contains("code_verifier="))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": "a1", "expires_in": 3600, "refresh_token": "r1", "scope": "openid https://www.googleapis.com/auth/drive.file email", "id_token": id_token})))
            .mount(&server).await;
        Mock::given(method("POST"))
            .and(path("/oauth/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
            .mount(&server)
            .await;
        let mut core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        core.endpoints.point_at(&server.uri());
        import_client(&core, r#"{"installed":{"client_id":"1.apps.googleusercontent.com","client_secret":"s"}}"#).unwrap();
        let url = begin(&core, "http://127.0.0.1:9/oauth/google/callback").unwrap();
        assert!(url.contains("code_challenge_method=S256") && url.contains("drive.file"));
        let state = reqwest::Url::parse(&url).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.to_string();
        assert!(finish(&core, "wrong", Some("c"), None).await.is_err(), "a foreign state is refused");
        let state2 = {
            let u = begin(&core, "http://127.0.0.1:9/cb").unwrap();
            reqwest::Url::parse(&u).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.to_string()
        };
        assert_ne!(state, state2);
        assert_eq!(finish(&core, &state2, Some("c"), None).await.unwrap(), "lot@example.com");
        assert!(connected(&core));
        // Expired access + revoked refresh token: disconnected, and said so.
        *core.google.token.lock().unwrap() = None;
        let e = access_token(&core, false).await.unwrap_err();
        assert!(is_not_connected(&e));
        assert!(!connected(&core));
        assert!(core.read(settings::google).unwrap().last_error.contains("reconnect"));
    }
}
