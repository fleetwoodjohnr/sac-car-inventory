//! The local web server: one REST API and the web app, used by the desktop window (over
//! 127.0.0.1) and by phones and other computers on the dealership network.
//!
//! Every request passes [`guard`]:
//! * only loopback and private-network clients (or the configured networks);
//! * the Host header must be this computer (blocks DNS rebinding);
//! * state-changing requests must be same-origin and carry the session's CSRF token;
//! * security headers on every answer.
//!
//! Google tokens and other credentials never leave this process.

mod admin;
mod inventory;

use crate::audit::Actor;
use crate::auth::{self, User};
use crate::error::{AppError, AppResult};
use crate::state::Core;
use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

pub type S = State<Arc<Core>>;
/// The sign-in cookie over https.
pub const COOKIE: &str = "sac_session";
/// The sign-in cookie over plain http. It needs its own name: browsers don't let an http page
/// replace a Secure cookie, so a phone that ever signed in over https couldn't sign in over http.
pub const COOKIE_HTTP: &str = "sac_session_http";

#[derive(rust_embed::Embed)]
#[folder = "$CARGO_MANIFEST_DIR/../../dist"]
struct Assets;

/// The signed-in person making a request.
pub struct Me {
    pub user: User,
    pub token: String,
    pub ip: String,
}

impl Me {
    pub fn actor(&self) -> Actor {
        Actor { user_id: Some(self.user.id.clone()), username: self.user.username.clone(), ip: self.ip.clone() }
    }
    pub fn require(&self, perm: &str) -> AppResult<()> {
        self.user.require(perm)
    }
}

pub fn cookie_token(h: &HeaderMap, https: bool) -> Option<String> {
    let find = |name: &str| {
        h.get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|kv| kv.trim().split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.to_string())
    };
    // Https never takes the http cookie, which others on the Wi-Fi could have read. Http
    // still takes the older name, so this computer's own window stays signed in after updating.
    if https { find(COOKIE) } else { find(COOKIE_HTTP).or_else(|| find(COOKIE)) }
}

fn peer(parts: &Parts) -> IpAddr {
    parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_canonical()).unwrap_or(IpAddr::from([127, 0, 0, 1]))
}

impl FromRequestParts<Arc<Core>> for Me {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, core: &Arc<Core>) -> Result<Self, AppError> {
        let https = parts.extensions.get::<admin::Https>().is_some_and(|h| h.0);
        let token = cookie_token(&parts.headers, https).ok_or(AppError::Unauthorized)?;
        let (user, _) = core.read(|c| auth::session_user(c, &token))?.ok_or(AppError::Unauthorized)?;
        // CSRF: changes need the token only this session's pages were given.
        if !matches!(parts.method, Method::GET | Method::HEAD) {
            let sent = parts.headers.get("x-csrf-token").and_then(|v| v.to_str().ok()).unwrap_or("");
            if sent != auth::csrf_for(&token) {
                return Err(AppError::Forbidden("This page is out of date. Reload it and try again.".into()));
            }
        }
        // A password someone else set only gets as far as replacing it.
        if user.must_change_password && !matches!(parts.uri.path(), "/api/session" | "/api/password" | "/api/logout") {
            return Err(AppError::Forbidden("Choose your own password first.".into()));
        }
        Ok(Me { user, token, ip: peer(parts).to_string() })
    }
}

/// Only requests from this computer itself (Google sign-in, first-run setup).
pub struct Local(pub IpAddr);

impl FromRequestParts<Arc<Core>> for Local {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &Arc<Core>) -> Result<Self, AppError> {
        let ip = peer(parts);
        if ip.is_loopback() {
            Ok(Local(ip))
        } else {
            Err(AppError::Forbidden("Do this on the computer running the Inventory Manager.".into()))
        }
    }
}

pub struct ClientIp(pub String);
impl FromRequestParts<Arc<Core>> for ClientIp {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &Arc<Core>) -> Result<Self, AppError> {
        Ok(ClientIp(peer(parts).to_string()))
    }
}

/// A Host header without its port.
fn host_name(host: &str) -> &str {
    host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map(|(h, _)| h).unwrap_or(host)
}

fn host_allowed(host: &str, core: &Core) -> bool {
    let name = host_name(host).trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if name.parse::<IpAddr>().is_ok() || name == "localhost" {
        return true;
    }
    let app = core.read(crate::settings::app).unwrap_or_default();
    name == format!("{}.local", app.server.hostname.to_ascii_lowercase())
        || app.server.extra_hosts.iter().any(|h| h.eq_ignore_ascii_case(&name))
}

fn same_origin(h: &HeaderMap) -> bool {
    if let Some(site) = h.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && (site == "cross-site" || site == "same-site")
    {
        return false;
    }
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    match h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some("null") => false,
        Some(o) => o.split_once("://").map(|(_, rest)| rest.trim_end_matches('/') == host).unwrap_or(false),
        None => true,
    }
}

pub async fn guard(State(core): S, ConnectInfo(addr): ConnectInfo<SocketAddr>, req: Request, next: Next) -> Response {
    let ip = addr.ip().to_canonical();
    let allowed = core.read(|c| Ok(crate::settings::app(c)?.server.allowed_networks)).unwrap_or_default();
    if !crate::net::client_allowed(&ip, &allowed) {
        return (StatusCode::FORBIDDEN, "This device's network isn't allowed to use the Inventory Manager.").into_response();
    }
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if !host_allowed(host, &core) {
        return (StatusCode::MISDIRECTED_REQUEST, "Unknown host name.").into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) && !same_origin(req.headers()) {
        return AppError::Forbidden("Requests from other websites aren't accepted.".into()).into_response();
    }
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("permissions-policy", "camera=(self), microphone=(), geolocation=()"),
        ("cross-origin-opener-policy", "same-origin"),
        (
            "content-security-policy",
            "default-src 'self'; img-src 'self' data: blob: https:; style-src 'self' 'unsafe-inline'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; worker-src 'self' blob:; frame-src 'self' blob:; object-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    ] {
        h.entry(k).or_insert(HeaderValue::from_static(v));
    }
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

async fn static_file(uri: axum::http::Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (file, cache) = match Assets::get(path) {
        Some(f) if !path.is_empty() => (f, path.starts_with("assets/")),
        // Client-side routes all load the app.
        _ if !path.starts_with("api/") => match Assets::get("index.html") {
            Some(f) => (f, false),
            None => return (StatusCode::NOT_FOUND, "The web app isn't built. Run npm run build.").into_response(),
        },
        _ => return AppError::NotFound("No such API route.".into()).into_response(),
    };
    let mime =
        mime_guess::from_path(if path.is_empty() || Assets::get(path).is_none() { "index.html" } else { path }).first_or_octet_stream();
    let mut r = Response::new(Body::from(file.data.into_owned()));
    r.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_str(mime.as_ref()).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    if cache {
        r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    }
    r
}

/// A file download (or inline view).
pub fn file_response(bytes: Vec<u8>, mime: &str, name: &str, inline: bool) -> Response {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || " ._-()".contains(c) { c } else { '_' }).collect();
    let mut r = Response::new(Body::from(bytes));
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    if let Ok(v) = HeaderValue::from_str(&format!("{}; filename=\"{safe}\"", if inline { "inline" } else { "attachment" })) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    r
}

pub fn router(core: Arc<Core>, https: bool) -> Router {
    Router::new()
        .merge(admin::routes())
        .merge(inventory::routes())
        .route("/phone-setup", axum::routing::get(phone_setup))
        .fallback(static_file)
        .layer(axum::middleware::from_fn_with_state(core.clone(), guard))
        .layer(axum::Extension(admin::Https(https)))
        .with_state(core)
}

/// How to install this computer's certificate on a phone, so the https address opens without a warning.
async fn phone_setup(State(core): S, headers: HeaderMap) -> axum::response::Html<String> {
    // The same name or address the phone just used ([`guard`] only lets this computer's through).
    let host = host_name(headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or(""));
    let https = core.lan.lock().unwrap_or_else(|e| e.into_inner()).https_url.clone();
    let port = https.and_then(|u| reqwest::Url::parse(&u).ok()).and_then(|u| u.port_or_known_default());
    let body = match port {
        Some(p) => include_str!("phone_setup.html").replace("{app}", &crate::net::url("https", host, p)),
        None => "<h1>Surratt Auto Inventory</h1><p>The secure address isn't running. On the dealership computer, open Settings → Phones &amp; network to see why.</p>".into(),
    };
    axum::response::Html(format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Surratt Auto Inventory</title><style>body{{font:17px/1.5 system-ui,sans-serif;max-width:34rem;margin:0 auto;padding:1.25rem;color:#1c2430;background:#fff}}h1{{font-size:1.4rem}}h2{{font-size:1.1rem;margin-top:1.75rem}}a.b{{display:inline-block;padding:.7rem 1.1rem;border-radius:.6rem;background:#1f3a5f;color:#fff;text-decoration:none;font-weight:600}}li{{margin:.4rem 0}}</style><body>{body}</body></html>"
    ))
}

// ---------------------------------------------------------------- listeners

/// Serve the desktop window on 127.0.0.1 (port 0 = any free port). Returns the port.
pub async fn serve_loopback(core: Arc<Core>, port: u16) -> AppResult<u16> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    let app = router(core, false).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!("local server stopped: {e}");
        }
    });
    Ok(port)
}

pub struct Lan {
    handles: Vec<axum_server::Handle<SocketAddr>>,
    _mdns: Option<mdns_sd::ServiceDaemon>,
}

impl Lan {
    pub fn stop(self) {
        for h in self.handles {
            h.shutdown();
        }
        if let Some(d) = self._mdns {
            let _ = d.shutdown();
        }
    }
}

fn tls_config(t: &crate::net::Tls) -> AppResult<axum_server::tls_rustls::RustlsConfig> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(t.cert_pem.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| AppError::Other(format!("TLS: {e}")))?;
    let key = PrivateKeyDer::from_pem_slice(t.key_pem.as_bytes()).map_err(|e| AppError::Other(format!("TLS: {e}")))?;
    // ring rather than aws-lc-rs: no C toolchain needed for the Windows build. Phones on the
    // local network don't need post-quantum key exchange.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| AppError::Other(format!("TLS: {e}")))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| AppError::Other(format!("TLS: {e}")))?;
    Ok(axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(cfg)))
}

#[cfg(target_os = "linux")]
const PORT_FIX: &str = "To drop the port number, press “Allow phones to connect” in Settings → Phones & network on this computer (it asks for the administrator password once).";
#[cfg(not(target_os = "linux"))]
const PORT_FIX: &str = "Another program on this computer (often IIS or another web server) is using the standard port. Stop it, then press Save and apply in Settings → Phones & network.";

/// Bind `port`. When the standard port isn't available (Fedora keeps ports below 1024 for
/// administrators until “Allow phones to connect” is pressed; on Windows another web server may
/// hold it), use the old 8080 / 8443 instead so phones still connect.
fn bind_port(bind: IpAddr, port: u16, errors: &mut Vec<String>, fell_back: &mut bool) -> Option<(std::net::TcpListener, u16)> {
    let e = match std::net::TcpListener::bind((bind, port)) {
        Ok(l) => return Some((l, port)),
        Err(e) => e,
    };
    let alt = match port {
        80 => 8080,
        443 => 8443,
        _ => {
            errors.push(format!("Port {port} is in use or not allowed ({e}). Choose another port in Settings → Phones & network."));
            return None;
        }
    };
    match std::net::TcpListener::bind((bind, alt)) {
        Ok(l) => {
            errors.push(format!("Port {port} isn't available ({e}), so for now the address needs :{alt}."));
            *fell_back = true;
            Some((l, alt))
        }
        Err(e2) => {
            errors.push(format!(
                "Ports {port} and {alt} are in use or not allowed ({e}; {e2}). Choose another port in Settings → Phones & network."
            ));
            None
        }
    }
}

/// Start (or restart) serving the network, per settings. Errors are also kept in
/// `core.lan` for the Local Network page.
pub async fn start_lan(core: Arc<Core>) -> Option<Lan> {
    let app = core.read(crate::settings::app).unwrap_or_default();
    let s = app.server.clone();
    let mut status = crate::net::LanStatus { enabled: s.lan_enabled, ..Default::default() };
    if !s.lan_enabled {
        *core.lan.lock().unwrap_or_else(|e| e.into_inner()) = status;
        return None;
    }
    let ips: Vec<String> =
        if s.bind_address.is_empty() { crate::net::interfaces().into_iter().map(|i| i.ip).collect() } else { vec![s.bind_address.clone()] };
    status.addresses = ips.clone();
    let bind: IpAddr =
        if s.bind_address.is_empty() { IpAddr::from([0, 0, 0, 0]) } else { s.bind_address.parse().unwrap_or(IpAddr::from([0, 0, 0, 0])) };
    let mut handles = vec![];
    let mut errors = vec![];
    let mut fell_back = false;
    let first = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let host = format!("{}.local", s.hostname);
    // Plain http: nothing to install on the phone, but not encrypted on the Wi-Fi.
    let mut http_port = None;
    if let Some((l, port)) = bind_port(bind, s.port, &mut errors, &mut fell_back) {
        let _ = l.set_nonblocking(true);
        let h = axum_server::Handle::new();
        let svc = router(core.clone(), false).into_make_service_with_connect_info::<SocketAddr>();
        match axum_server::from_tcp(l) {
            Ok(server) => {
                let server = server.handle(h.clone());
                tokio::spawn(async move {
                    if let Err(e) = server.serve(svc).await {
                        tracing::error!("network server stopped: {e}");
                    }
                });
                handles.push(h);
                status.http_url = Some(crate::net::url("http", &first, port));
                http_port = Some(port);
            }
            Err(e) => errors.push(format!("Port {port}: {e}")),
        }
    }
    // The same app over https: encrypted, and phones need it for live camera scanning.
    let mut https_port = None;
    match crate::net::certificates(&core.paths.tls(), &s.hostname, &s.extra_hosts, &ips)
        .and_then(|t| Ok((tls_config(&t)?, t.ca_fingerprint)))
    {
        Ok((cfg, fp)) => {
            if let Some((l, port)) = bind_port(bind, s.https_port, &mut errors, &mut fell_back) {
                let _ = l.set_nonblocking(true);
                let h = axum_server::Handle::new();
                let svc = router(core.clone(), true).into_make_service_with_connect_info::<SocketAddr>();
                match axum_server::from_tcp_rustls(l, cfg) {
                    Ok(server) => {
                        let server = server.handle(h.clone());
                        tokio::spawn(async move {
                            if let Err(e) = server.serve(svc).await {
                                tracing::error!("HTTPS server stopped: {e}");
                            }
                        });
                        handles.push(h);
                        status.https_url = Some(crate::net::url("https", &first, port));
                        status.ca_fingerprint = Some(fp);
                        https_port = Some(port);
                    }
                    Err(e) => errors.push(format!("HTTPS port {port}: {e}")),
                }
            }
        }
        Err(e) => errors.push(e.to_string()),
    }
    if fell_back {
        errors.push(PORT_FIX.into());
    }
    let mdns = match (s.mdns, http_port.or(https_port)) {
        (true, Some(port)) => match crate::net::advertise(&s.hostname, &ips, port) {
            Ok(d) => {
                status.mdns_url = http_port.map(|p| crate::net::url("http", &host, p));
                status.mdns_https_url = https_port.map(|p| crate::net::url("https", &host, p));
                Some(d)
            }
            Err(e) => {
                errors.push(format!("Network name (mDNS) unavailable: {e}. Use the address instead."));
                None
            }
        },
        _ => None,
    };
    if !errors.is_empty() {
        status.error = Some(errors.join(" "));
    }
    *core.lan.lock().unwrap_or_else(|e| e.into_inner()) = status;
    core.emit("network", None);
    Some(Lan { handles, _mdns: mdns })
}

/// Keeps the network server matching settings: restart it when asked.
pub struct LanControl(tokio::sync::Mutex<Option<Lan>>);

impl LanControl {
    pub fn new() -> Self {
        LanControl(tokio::sync::Mutex::new(None))
    }
    pub async fn restart(&self, core: Arc<Core>) {
        let mut g = self.0.lock().await;
        if let Some(l) = g.take() {
            l.stop();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        *g = start_lan(core).await;
    }
}

impl Default for LanControl {
    fn default() -> Self {
        Self::new()
    }
}

pub static LAN: std::sync::OnceLock<LanControl> = std::sync::OnceLock::new();

pub fn lan() -> &'static LanControl {
    LAN.get_or_init(LanControl::new)
}

/// Start everything a running app needs: loopback server, network server, sync worker.
pub async fn start(core: Arc<Core>, loopback_port: u16) -> AppResult<u16> {
    let port = serve_loopback(core.clone(), loopback_port).await?;
    core.loopback_port.store(port, std::sync::atomic::Ordering::SeqCst);
    let auto = core.read(|c| Ok(crate::settings::app(c)?.auto_server)).unwrap_or(true);
    if auto {
        lan().restart(core.clone()).await;
    }
    tokio::spawn(crate::sync::worker(core.clone()));
    crate::documents::ensure_templates(&core)?;
    Ok(port)
}

#[cfg(test)]
mod tests;
