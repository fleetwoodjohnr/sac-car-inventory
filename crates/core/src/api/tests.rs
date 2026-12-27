use super::*;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct T {
    core: Arc<Core>,
    app: Router,
    _dir: tempfile::TempDir,
}

struct Reply {
    status: StatusCode,
    body: Value,
    headers: HeaderMap,
}

fn setup() -> T {
    let dir = tempfile::tempdir().unwrap();
    let core = Arc::new(Core::memory(dir.path().to_path_buf()).unwrap());
    T { app: router(core.clone(), false), core, _dir: dir }
}

#[derive(Default)]
struct Req<'a> {
    ip: &'a str,
    host: &'a str,
    cookie: Option<&'a str>,
    csrf: Option<&'a str>,
    origin: Option<&'a str>,
    fetch_site: Option<&'a str>,
}

impl T {
    async fn call(&self, method: &str, path: &str, body: Option<Value>, r: Req<'_>) -> Reply {
        let mut b = Request::builder().method(method).uri(path).header("host", if r.host.is_empty() { "127.0.0.1:5000" } else { r.host });
        if let Some(c) = r.cookie {
            b = b.header("cookie", format!("{COOKIE}={c}"));
        }
        if let Some(c) = r.csrf {
            b = b.header("x-csrf-token", c);
        }
        if let Some(o) = r.origin {
            b = b.header("origin", o);
        }
        if let Some(s) = r.fetch_site {
            b = b.header("sec-fetch-site", s);
        }
        let mut req = match body {
            Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let ip: IpAddr = (if r.ip.is_empty() { "127.0.0.1" } else { r.ip }).parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(ip, 50000)));
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        Reply { status, body: serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into())), headers }
    }

    /// A multipart upload of one file (plus optional text fields).
    async fn upload(&self, path: &str, tok: &str, csrf: &str, file: (&str, &[u8]), fields: &[(&str, &str)]) -> Reply {
        let boundary = "sacboundary7d1f";
        let mut body = Vec::new();
        for (k, v) in fields {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
        }
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n", file.0).as_bytes());
        body.extend_from_slice(file.1);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut req = Request::builder()
            .method("POST")
            .uri(path)
            .header("host", "127.0.0.1:5000")
            .header("cookie", format!("{COOKIE}={tok}"))
            .header("x-csrf-token", csrf)
            .header("content-type", format!("multipart/form-data; boundary={boundary}"))
            .body(Body::from(body))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::new(IpAddr::from([127, 0, 0, 1]), 50000)));
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        Reply { status, body: serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into())), headers }
    }

    /// Create the first admin; returns (session token, csrf).
    async fn admin(&self) -> (String, String) {
        let r = self
            .call(
                "POST",
                "/api/setup/admin",
                Some(json!({"username": "boss", "display_name": "Boss", "password": "correct horse battery", "role": "admin"})),
                Req::default(),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        let cookie = r.headers.get("set-cookie").unwrap().to_str().unwrap().to_string();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        let token = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
        (token, r.body["csrf"].as_str().unwrap().to_string())
    }

    async fn login(&self, user: &str, pass: &str) -> (String, String) {
        let r = self.call("POST", "/api/login", Some(json!({"username": user, "password": pass})), Req::default()).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        let cookie = r.headers.get("set-cookie").unwrap().to_str().unwrap();
        let token = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();
        (token, r.body["csrf"].as_str().unwrap().to_string())
    }
}

#[tokio::test]
async fn first_admin_only_from_this_computer_and_only_once() {
    let t = setup();
    let s = t.call("GET", "/api/setup", None, Req::default()).await;
    assert_eq!(s.body["needs_admin"], true);
    let body = json!({"username": "x", "display_name": "X", "password": "correct horse battery", "role": "admin"});
    let lan = t
        .call("POST", "/api/setup/admin", Some(body.clone()), Req { ip: "192.168.1.50", host: "192.168.1.10:8080", ..Default::default() })
        .await;
    assert_eq!(lan.status, StatusCode::FORBIDDEN);
    t.admin().await;
    let again = t.call("POST", "/api/setup/admin", Some(body), Req::default()).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn guard_blocks_foreign_hosts_networks_and_sites() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    let rebind = t.call("GET", "/api/session", None, Req { host: "evil.example.com", cookie: Some(&tok), ..Default::default() }).await;
    assert_eq!(rebind.status, StatusCode::MISDIRECTED_REQUEST, "DNS rebinding");
    let public = t.call("GET", "/api/setup", None, Req { ip: "8.8.8.8", ..Default::default() }).await;
    assert_eq!(public.status, StatusCode::FORBIDDEN, "public internet");
    let mdns = t
        .call(
            "GET",
            "/api/session",
            None,
            Req { host: "sac-car-inventory.local:8080", ip: "192.168.1.9", cookie: Some(&tok), ..Default::default() },
        )
        .await;
    assert_eq!(mdns.status, StatusCode::OK, "the .local name works");
    let body = Some(json!({"make": "Honda"}));
    let cross = t
        .call(
            "POST",
            "/api/vehicles",
            body.clone(),
            Req { cookie: Some(&tok), csrf: Some(&csrf), origin: Some("https://evil.example.com"), ..Default::default() },
        )
        .await;
    assert_eq!(cross.status, StatusCode::FORBIDDEN);
    let site = t
        .call(
            "POST",
            "/api/vehicles",
            body.clone(),
            Req { cookie: Some(&tok), csrf: Some(&csrf), fetch_site: Some("cross-site"), ..Default::default() },
        )
        .await;
    assert_eq!(site.status, StatusCode::FORBIDDEN);
    let no_csrf = t.call("POST", "/api/vehicles", body.clone(), Req { cookie: Some(&tok), ..Default::default() }).await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN, "CSRF token required");
    let ok = t
        .call(
            "POST",
            "/api/vehicles",
            body,
            Req { cookie: Some(&tok), csrf: Some(&csrf), origin: Some("http://127.0.0.1:5000"), ..Default::default() },
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.body);
    assert_eq!(ok.headers.get("x-frame-options").unwrap(), "DENY");
    assert!(ok.headers.get("content-security-policy").is_some());
}

#[tokio::test]
async fn sign_in_required_and_rate_limited() {
    let t = setup();
    assert_eq!(t.call("GET", "/api/vehicles", None, Req::default()).await.status, StatusCode::UNAUTHORIZED);
    t.admin().await;
    for _ in 0..5 {
        let r = t.call("POST", "/api/login", Some(json!({"username": "boss", "password": "wrong password!"})), Req::default()).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let r = t.call("POST", "/api/login", Some(json!({"username": "boss", "password": "correct horse battery"})), Req::default()).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    let audit = t
        .core
        .read(|c| crate::audit::search(c, &crate::audit::Query { action: Some("auth.login_failed".into()), ..Default::default() }))
        .unwrap();
    assert_eq!(audit.len(), 5);
}

#[tokio::test]
async fn roles_and_private_costs() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    let a = Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() };
    for (u, role) in [("sam", "employee"), ("vic", "viewer")] {
        let r = t
            .call(
                "POST",
                "/api/users",
                Some(json!({"username": u, "display_name": u, "password": "long enough pw 1", "role": role})),
                Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() },
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    }
    let v = t
        .call(
            "POST",
            "/api/vehicles",
            Some(json!({"make": "Honda", "asking_price": "4995", "purchase_price": "2500", "notes": "bought at auction"})),
            a,
        )
        .await;
    let id = v.body["id"].as_str().unwrap().to_string();
    assert_eq!(v.body["purchase_price"], "2500");

    let (et, ec) = t.login("sam", "long enough pw 1").await;
    let e = Req { cookie: Some(&et), csrf: Some(&ec), ..Default::default() };
    let seen = t.call("GET", &format!("/api/vehicles/{id}"), None, Req { cookie: Some(&et), ..Default::default() }).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(seen.body["vehicle"]["purchase_price"].is_null() && !seen.body.to_string().contains("auction"), "{:?}", seen.body["vehicle"]);
    assert_eq!(seen.body["vehicle"]["asking_price"], "4995");
    let list = t.call("GET", "/api/vehicles", None, Req { cookie: Some(&et), ..Default::default() }).await;
    assert!(!list.body.to_string().contains("auction"));
    let cost_edit = t.call("PUT", &format!("/api/vehicles/{id}"), Some(json!({"purchase_price": "1"})), e).await;
    assert_eq!(cost_edit.status, StatusCode::FORBIDDEN);
    let csv = t.call("GET", "/api/export?format=csv", None, Req { cookie: Some(&et), ..Default::default() }).await;
    assert!(!csv.body.as_str().unwrap_or("").contains("2500"));

    let (vt, vc) = t.login("vic", "long enough pw 1").await;
    let viewer = t
        .call("POST", "/api/vehicles", Some(json!({"make": "Ford"})), Req { cookie: Some(&vt), csrf: Some(&vc), ..Default::default() })
        .await;
    assert_eq!(viewer.status, StatusCode::FORBIDDEN);
    let users = t.call("GET", "/api/users", None, Req { cookie: Some(&vt), ..Default::default() }).await;
    assert_eq!(users.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deactivating_a_user_signs_them_out() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    let u = t
        .call(
            "POST",
            "/api/users",
            Some(json!({"username": "sam", "display_name": "Sam", "password": "long enough pw 1", "role": "employee"})),
            Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() },
        )
        .await;
    let (st, _) = t.login("sam", "long enough pw 1").await;
    let id = u.body["id"].as_str().unwrap();
    let r = t
        .call(
            "PUT",
            &format!("/api/users/{id}"),
            Some(json!({"active": false})),
            Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() },
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(t.call("GET", "/api/session", None, Req { cookie: Some(&st), ..Default::default() }).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn web_app_and_unknown_api_routes() {
    let t = setup();
    let page = t.call("GET", "/inventory/123", None, Req::default()).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.headers.get("content-type").unwrap().to_str().unwrap().starts_with("text/html"));
    let missing = t.call("GET", "/api/nope", None, Req::default()).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn template_csv_download_matches_the_sheet_contract() {
    let t = setup();
    let (tok, _) = t.admin().await;
    let r = t.call("GET", "/api/templates/sheet.csv", None, Req { cookie: Some(&tok), ..Default::default() }).await;
    let text = r.body.as_str().unwrap().to_string();
    assert!(text.starts_with("PageSlug,VIN,Year,Make,Model,Trim,Title,Price,Mileage,StockNumber,"));
    let header = text.lines().next().unwrap();
    assert!(header.contains(",Photo6,Status,ImagePreview,Photo7,") && header.contains(",Photo20,Doors,"), "{header}");
    assert!(header.ends_with(",PageLink") && header.split(',').count() == 49, "{header}");
}

#[tokio::test]
async fn large_imports_and_backup_restores_are_accepted() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    // A 3 MB CSV (well over axum's 2 MB default).
    let mut csv = String::from("VIN,Make,Description\n1HGCM82633A004352,Honda,");
    csv.push_str(&"x".repeat(3 * 1024 * 1024));
    csv.push('\n');
    let opts = r#"{"mapping":["vin","make",""]}"#;
    let r = t.upload("/api/import/commit", &tok, &csrf, ("big.csv", csv.as_bytes()), &[("options", opts)]).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["created"], 1);
    // The page uploads the dropped photos to the vehicles it gets back.
    assert_eq!(r.body["vehicles"][0]["line"], 2);
    let id = r.body["vehicles"][0]["id"].as_str().unwrap();
    assert_eq!(t.core.read(|c| crate::vehicles::get(c, id)).unwrap().make, "Honda");

    // A backup holding a 3 MB photo, restored by upload.
    let photo_dir = t.core.paths.photos().join("v1");
    std::fs::create_dir_all(&photo_dir).unwrap();
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let big: Vec<u8> = (0..3 * 1024 * 1024)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect();
    std::fs::write(photo_dir.join("big.jpg"), &big).unwrap();
    let zip = crate::backup_jobs::create(&t.core, &crate::audit::Actor::system(), "manual").unwrap();
    std::fs::remove_dir_all(&photo_dir).unwrap();
    let bytes = std::fs::read(&zip).unwrap();
    assert!(bytes.len() > 2 * 1024 * 1024);
    let r = t.upload("/api/backups/upload-restore", &tok, &csrf, ("backup.zip", &bytes), &[]).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(std::fs::read(photo_dir.join("big.jpg")).unwrap(), big);
}

/// Reading a web page for import never reaches this computer or the dealership network (phones
/// can ask for it too), and only web addresses are accepted.
#[tokio::test]
async fn page_import_refuses_local_addresses() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    for url in [
        "https://127.0.0.1:8080/",
        "https://192.168.1.1/admin",
        "https://localhost/",
        "http://example.com/",
        "file:///etc/passwd",
        "nonsense",
    ] {
        let r = t
            .call(
                "POST",
                "/api/import/page",
                Some(json!({"url": url})),
                Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() },
            )
            .await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{url}: {:?}", r.body);
    }
}

/// Signing in makes the Drive folders and the website sheet once. Signing in again, pressing
/// "Check folders", or a fresh start (an empty database) reuses them; only a tree this Google
/// account can't see (a restore signed in as someone else) is made anew.
#[tokio::test]
async fn first_sign_in_makes_folders_and_sheet() {
    use std::sync::Mutex;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, Request as WReq, ResponseTemplate};
    let server = MockServer::start().await;
    let fresh_core = || {
        let mut core = Core::memory(tempfile::tempdir().unwrap().keep()).unwrap();
        core.endpoints.point_at(&server.uri());
        let core = Arc::new(core);
        crate::google::test_sign_in(&core);
        core
    };
    let core = fresh_core();
    let names = [
        ("root", crate::drive_sync::ROOT_NAME),
        ("veh", "Vehicles"),
        ("bak", "Backups"),
        ("arc", "Archived Vehicles"),
        ("sheet", crate::publish::SHEET_NAME),
    ];
    // What this Google account's Drive holds (the app sees only what it made).
    let made: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let m2 = made.clone();
    Mock::given(method("POST"))
        .and(path("/drive/v3/files"))
        .respond_with(move |r: &WReq| {
            let name = serde_json::from_slice::<Value>(&r.body).unwrap()["name"].as_str().unwrap().to_string();
            let (id, _) = names.iter().find(|(_, n)| *n == name).unwrap();
            m2.lock().unwrap().push(id);
            ResponseTemplate::new(200).set_body_json(json!({"id": id}))
        })
        .mount(&server)
        .await;
    let m3 = made.clone();
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .respond_with(move |r: &WReq| {
            let q = r.url.query_pairs().find(|(k, _)| k == "q").unwrap().1.to_string();
            let name = q.split('\'').nth(1).unwrap().to_string();
            let files: Vec<Value> = names
                .iter()
                .filter(|(id, n)| *n == name && m3.lock().unwrap().contains(id))
                .map(|(id, _)| json!({"id": id, "name": name}))
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({ "files": files }))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/off"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"error": {"code": 403, "message": "Google Drive API has not been used in project 1 before or it is disabled. Enable it by visiting https://console.developers.google.com/apis/api/drive.googleapis.com/overview?project=1 then retry."}})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/gone"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "File not found: gone."}})))
        .with_priority(1)
        .mount(&server)
        .await;
    let m4 = made.clone();
    Mock::given(method("GET"))
        .and(path_regex(r"^/drive/v3/files/[a-z]+$"))
        .respond_with(move |r: &WReq| {
            let id = r.url.path().rsplit('/').next().unwrap().to_string();
            if !m4.lock().unwrap().contains(&id.as_str()) {
                return ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "File not found"}}));
            }
            let (_, name) = names.iter().find(|(i, _)| *i == id).unwrap();
            let mime = if id == "sheet" { crate::google::SHEET_MIME } else { crate::google::FOLDER_MIME };
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": id, "name": name, "mimeType": mime, "capabilities": {"canAddChildren": true}}))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sheets/v4/spreadsheets/sheet"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sheets": [{"properties": {"sheetId": 0, "title": "Inventory"}}]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/sheets/v4/spreadsheets/sheet:batchUpdate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;

    let g = crate::drive_sync::provision(&core).await.unwrap();
    assert_eq!((g.root_folder_id.as_str(), g.vehicles_folder_id.as_str(), g.spreadsheet_id.as_str()), ("root", "veh", "sheet"));
    assert_eq!((g.spreadsheet_name.as_str(), g.sheet_title.as_str()), (crate::publish::SHEET_NAME, "Inventory"));
    let posts = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path() == "/drive/v3/files")
            .count()
    };
    assert_eq!(posts().await, 5, "root, three subfolders, the sheet");
    // The header row is the dealership's sheet columns, and the sheet is made wide enough.
    let reqs = server.received_requests().await.unwrap();
    let batch = reqs.iter().find(|r| r.url.path().ends_with(":batchUpdate")).unwrap();
    let body: Value = serde_json::from_slice(&batch.body).unwrap();
    let headers: Vec<&str> = body["requests"][1]["updateCells"]["rows"][0]["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["userEnteredValue"]["stringValue"].as_str().unwrap())
        .collect();
    assert_eq!(&headers[..3], ["PageSlug", "VIN", "Year"]);
    assert_eq!(headers.len(), 49);
    assert_eq!(body["requests"][0]["updateSheetProperties"]["properties"]["gridProperties"]["columnCount"], 49);
    assert_eq!(headers[25], "ImagePreview", "the first 26 columns are the website's, unchanged");

    // A vehicle with a folder, to see that checking the same tree doesn't re-upload everything.
    let v = core.tx(|c| crate::vehicles::create(c, &crate::audit::Actor::system(), &Default::default())).unwrap();
    core.tx(|c| Ok(c.execute("UPDATE vehicles SET drive_folder_id = 'vf' WHERE id = ?1", [&v.id])?)).unwrap();
    crate::drive_sync::provision(&core).await.unwrap();
    crate::drive_sync::provision(&core).await.unwrap();
    assert_eq!(posts().await, 5, "a reconnect or \"Check folders\" makes nothing new");
    assert_eq!(core.read(|c| crate::vehicles::get(c, &v.id)).unwrap().drive_folder_id.as_deref(), Some("vf"));

    // A fresh start on this computer (or a reinstall): the existing tree and sheet are reused.
    let again = fresh_core();
    let g = crate::drive_sync::provision(&again).await.unwrap();
    assert_eq!((g.root_folder_id.as_str(), g.vehicles_folder_id.as_str(), g.spreadsheet_id.as_str()), ("root", "veh", "sheet"));
    assert_eq!(posts().await, 5, "one tree and one sheet, however often setup runs");

    // A restored copy signed in to a Google account that can't see the old tree: make its own.
    made.lock().unwrap().clear();
    let other = fresh_core();
    other
        .tx(|c| {
            let mut g = crate::settings::google(c)?;
            (g.root_folder_id, g.spreadsheet_id) = ("gone".into(), "gone".into());
            crate::settings::save_google(c, &g)
        })
        .unwrap();
    let g = crate::drive_sync::provision(&other).await.unwrap();
    assert_eq!((g.root_folder_id.as_str(), g.spreadsheet_id.as_str()), ("root", "sheet"));
    assert_eq!(posts().await, 10);

    // "Gone" is only a 404; an outage is an error, so nothing is made twice because of it.
    assert!(!crate::google::usable(&core, "gone").await.unwrap());
    let e = crate::google::file_meta(&core, "off").await.unwrap_err().to_string();
    assert!(e.contains("Turn this API on") && e.contains("console.developers.google.com"), "{e}");
    assert!(crate::google::usable(&core, "off").await.is_err());
}

#[tokio::test]
async fn live_events_without_an_id_still_carry_data() {
    // Browsers drop server-sent events with no data line, so a page never heard "google".
    let t = setup();
    let (tok, _) = t.admin().await;
    let mut req = Request::builder()
        .uri("/api/events")
        .header("host", "127.0.0.1:5000")
        .header("cookie", format!("{COOKIE}={tok}"))
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(SocketAddr::new([127, 0, 0, 1].into(), 50000)));
    let resp = t.app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let mut body = resp.into_body();
    t.core.emit("google", None);
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame()).await.unwrap().unwrap().unwrap();
    let text = String::from_utf8(frame.into_data().unwrap().to_vec()).unwrap();
    assert!(text.contains("event: google\n") && text.contains("data: -\n"), "{text:?}");
}

/// A backup whose Drive folder and website sheet are now in the Drive trash (or out of this
/// account's reach) is restored: the app moves to the usable tree, says so, re-sends everything
/// there, and never writes to the trashed sheet. Sheets would accept those writes silently.
#[tokio::test]
async fn a_restored_copy_never_writes_into_the_drive_trash() {
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, Request as WReq, ResponseTemplate};
    let server = MockServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let mut core = Core::memory(dir.path().to_path_buf()).unwrap();
    core.endpoints.point_at(&server.uri());
    let core = Arc::new(core);
    let t = T { app: router(core.clone(), false), core: core.clone(), _dir: dir };
    let (tok, csrf) = t.admin().await;
    crate::google::test_sign_in(&core);
    core.secrets.set("google:refresh", "refresh").unwrap();

    // The snapshot: its tree "root" and sheet "sheet", and a listed car with folder "vf".
    core.tx(|c| {
        let mut g = crate::settings::google(c)?;
        (g.root_folder_id, g.vehicles_folder_id, g.spreadsheet_id) = ("root".into(), "veh".into(), "sheet".into());
        crate::settings::save_google(c, &g)?;
        let v = crate::vehicles::create(c, &crate::audit::Actor::system(), &Default::default())?;
        c.execute("UPDATE vehicles SET published = 1, status = 'available', drive_folder_id = 'vf' WHERE id = ?1", [&v.id])?;
        // A photo online in the old tree: its website link dies with the trashed folder.
        c.execute(
            "INSERT INTO vehicle_photos (id, vehicle_id, sha256, original_file, web_file, web_sha256, width, height, drive_web_id, uploaded_web_sha256, public_url, url_verified_at, created_at)
             VALUES ('p1', ?1, 'h', 'o.jpg', 'w.jpg', 'ws', 1, 1, 'oldphoto', 'ws', 'https://lh3.googleusercontent.com/d/oldphoto', ?2, ?2)",
            rusqlite::params![v.id, crate::db::now()],
        )?;
        Ok(())
    })
    .unwrap();
    let zip = crate::backup_jobs::create(&core, &crate::audit::Actor::system(), "manual").unwrap();

    // Google Drive now: the snapshot's tree is in the trash; another tree the app made is fine.
    let trashed = ["root", "veh", "sheet", "vf"];
    let usable = [
        ("root2", crate::drive_sync::ROOT_NAME),
        ("veh2", "Vehicles"),
        ("bak2", "Backups"),
        ("arc2", "Archived Vehicles"),
        ("sheet2", crate::publish::SHEET_NAME),
    ];
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .respond_with(move |r: &WReq| {
            let q = r.url.query_pairs().find(|(k, _)| k == "q").unwrap().1.to_string();
            assert!(q.contains("trashed = false"));
            let name = q.split('\'').nth(1).unwrap().to_string();
            let files: Vec<Value> = usable.iter().filter(|(_, n)| *n == name).map(|(id, n)| json!({"id": id, "name": n})).collect();
            ResponseTemplate::new(200).set_body_json(json!({ "files": files }))
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/drive/v3/files/[a-z0-9]+$"))
        .respond_with(move |r: &WReq| {
            let id = r.url.path().rsplit('/').next().unwrap().to_string();
            let mime = if id.starts_with("sheet") { crate::google::SHEET_MIME } else { crate::google::FOLDER_MIME };
            let meta = |gone: bool| {
                ResponseTemplate::new(200).set_body_json(
                    json!({"id": id, "name": id, "mimeType": mime, "trashed": gone, "capabilities": {"canAddChildren": true}}),
                )
            };
            if trashed.contains(&id.as_str()) {
                meta(true)
            } else if usable.iter().any(|(i, _)| *i == id) {
                meta(false)
            } else {
                ResponseTemplate::new(404).set_body_json(json!({"error": {"code": 404, "message": "File not found"}}))
            }
        })
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sheets/v4/spreadsheets/sheet2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sheets": [{"properties": {"sheetId": 0, "title": "Inventory"}}]})))
        .mount(&server)
        .await;

    let r = t.upload("/api/backups/upload-restore", &tok, &csrf, ("backup.zip", &std::fs::read(&zip).unwrap()), &[]).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["connected"], true);
    assert_eq!((r.body["google"]["root_folder_id"].as_str(), r.body["google"]["spreadsheet_id"].as_str()), (Some("root2"), Some("sheet2")));
    let notice = r.body["google"]["notice"].as_str().unwrap();
    assert!(notice.contains("Drive trash") && notice.contains("“sheet2”"), "{notice}");

    // Everything is re-sent to the new tree: the car's folder starts over, its row and the tab are queued.
    let v = core
        .read(|c| {
            Ok(c.query_row("SELECT id, drive_folder_id FROM vehicles", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?)
        })
        .unwrap();
    assert_eq!(v.1, None);
    for kind in [crate::sync::DRIVE_FOLDER, crate::sync::SHEET] {
        assert!(
            core.read(|c| crate::db::exists(
                c,
                "SELECT 1 FROM sync_jobs WHERE kind = ?1 AND target_id = ?2 AND status = 'queued'",
                [kind, &v.0]
            ))
            .unwrap(),
            "{kind}"
        );
    }
    // The photo goes up again into the new tree, so the sheet never points at the trashed copy.
    let photo = core
        .read(|c| {
            Ok(c.query_row("SELECT drive_web_id, public_url, url_verified_at FROM vehicle_photos WHERE id = 'p1'", [], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
            })?)
        })
        .unwrap();
    assert_eq!(photo, (None, None, None));
    assert!(
        core.read(|c| crate::db::exists(
            c,
            "SELECT 1 FROM sync_jobs WHERE kind = ?1 AND target_id = 'p1' AND status = 'queued'",
            [crate::sync::PHOTO]
        ))
        .unwrap()
    );
    let switches = || {
        core.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_history WHERE kind = 'google_check'", [], |r| r.get::<_, i64>(0))?))
            .unwrap()
    };
    assert_eq!(switches(), 1);

    // Sync runs: the target is fine now, so no second switch, and nothing ever reaches the trashed sheet.
    crate::sync::run_due(&core).await.unwrap();
    assert_eq!(switches(), 1);
    assert_eq!(core.read(crate::settings::google).unwrap().spreadsheet_id, "sheet2");
    let reqs = server.received_requests().await.unwrap();
    let old_sheet = reqs.iter().filter(|r| {
        r.url.path().strip_prefix("/sheets/v4/spreadsheets/").is_some_and(|rest| rest.split(['/', ':']).next() == Some("sheet"))
    });
    assert_eq!(old_sheet.count(), 0, "never a write (or read) to the trashed sheet");

    // The notice stays until someone presses OK in Settings → Google.
    let r = t
        .call("POST", "/api/google/notice/dismiss", Some(json!({})), Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() })
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(core.read(crate::settings::google).unwrap().notice, "");
}

impl T {
    /// Create a user with this role and permission exceptions; returns their id.
    async fn user(&self, admin: &(String, String), name: &str, role: &str, extra: Value) -> String {
        let a = || Req { cookie: Some(&admin.0), csrf: Some(&admin.1), ..Default::default() };
        let u = json!({"username": name, "display_name": name, "password": "long enough pw 1", "role": role});
        let r = self.call("POST", "/api/users", Some(u), a()).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        let id = r.body["id"].as_str().unwrap().to_string();
        let r = self.call("PUT", &format!("/api/users/{id}"), Some(json!({"overrides": extra})), a()).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        id
    }
}

/// "Manage users" given to someone who isn't an administrator doesn't give them everything else.
#[tokio::test]
async fn managing_users_never_gives_more_than_you_have() {
    let t = setup();
    let admin = t.admin().await;
    let boss = t.call("GET", "/api/session", None, Req { cookie: Some(&admin.0), ..Default::default() }).await;
    let boss = boss.body["user"]["id"].as_str().unwrap().to_string();
    let lead = t.user(&admin, "lead", "employee", json!({"users.manage": true})).await;
    let emp = t.user(&admin, "emp", "employee", json!({})).await;
    let (tok, csrf) = t.login("lead", "long enough pw 1").await;
    let a = || Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() };
    let new = |role: &str| json!({"username": format!("x{role}"), "display_name": "x", "password": "long enough pw 1", "role": role});
    for (method, path, body) in [
        ("POST", "/api/users".to_string(), new("admin")),
        ("POST", "/api/users".to_string(), new("manager")),
        ("PUT", format!("/api/users/{lead}"), json!({"role": "admin"})),
        ("PUT", format!("/api/users/{lead}"), json!({"overrides": {"users.manage": true, "vehicles.costs": true}})),
        ("PUT", format!("/api/users/{emp}"), json!({"overrides": {"backups.manage": true}})),
        ("PUT", format!("/api/users/{boss}"), json!({"password": "taken over 123"})),
        ("PUT", format!("/api/users/{boss}"), json!({"active": false})),
    ] {
        let r = t.call(method, &path, Some(body.clone()), a()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{method} {body}: {:?}", r.body);
    }
    let open = t.call("GET", "/api/sessions", None, a()).await.body;
    let theirs = open.as_array().unwrap().iter().find(|s| s["username"] == "boss").unwrap()["id"].as_str().unwrap().to_string();
    let r = t.call("DELETE", &format!("/api/sessions/{theirs}"), None, a()).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "signing an administrator out: {:?}", r.body);
    // Nothing was kept from the refused changes, and the everyday part of the job still works.
    let users = t.call("GET", "/api/users", None, a()).await.body["users"].as_array().unwrap().clone();
    assert_eq!(users.len(), 3);
    assert_eq!(users.iter().filter(|u| u["role"] == "admin").count(), 1);
    t.login("boss", "correct horse battery").await;
    assert_eq!(t.call("POST", "/api/users", Some(new("employee")), a()).await.status, StatusCode::OK);
    let r = t.call("PUT", &format!("/api/users/{emp}"), Some(json!({"password": "a new password 1"})), a()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
}

/// Costs, notes, addresses and account events don't travel to people who can't see them, however
/// they'd get there; nobody but managers of settings sees how the network is set up.
#[tokio::test]
async fn dashboard_log_and_settings_keep_private_things_private() {
    let t = setup();
    let admin = t.admin().await;
    let a = || Req { cookie: Some(&admin.0), csrf: Some(&admin.1), ..Default::default() };
    t.user(&admin, "vic", "viewer", json!({})).await;
    t.user(&admin, "aud", "viewer", json!({"audit.view": true})).await;
    // Costs too long to turn up by chance in a time or a random id.
    let v = json!({"make": "Honda", "asking_price": "4995", "purchase_price": "2517731", "notes": "bought at auction"});
    let id = t.call("POST", "/api/vehicles", Some(v), a()).await.body["id"].as_str().unwrap().to_string();
    let r = t.call("PUT", &format!("/api/vehicles/{id}"), Some(json!({"recon_cost": "7312517", "mileage": 90210})), a()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let bad = json!({"username": "=HYPERLINK(\"https://evil.example\")", "password": "x"});
    let phone = Req { ip: "192.168.1.66", host: "192.168.1.10", ..Default::default() };
    assert_eq!(t.call("POST", "/api/login", Some(bad), phone).await.status, StatusCode::UNPROCESSABLE_ENTITY);

    let private = ["2517731", "7312517", "auction"];
    let (vic, _) = t.login("vic", "long enough pw 1").await;
    let c = || Req { cookie: Some(&vic), ..Default::default() };
    let dash = t.call("GET", "/api/dashboard", None, c()).await;
    let text = dash.body["recent"].to_string();
    assert!(text.contains("Honda"), "recent vehicle activity is still there: {text}");
    for s in private.iter().chain(&["192.168.1.66", "127.0.0.1", "HYPERLINK", "Created user"]) {
        assert!(!text.contains(s), "{s} in {text}");
    }
    assert!(t.call("GET", "/api/settings", None, c()).await.body["app"]["server"].is_null());
    assert!(t.call("GET", "/api/settings", None, a()).await.body["app"]["server"]["hostname"].is_string());

    let (aud, _) = t.login("aud", "long enough pw 1").await;
    let c = || Req { cookie: Some(&aud), ..Default::default() };
    let log = t.call("GET", "/api/audit", None, c()).await.body.to_string();
    let csv = t.call("GET", "/api/audit.csv", None, c()).await.body.as_str().unwrap().to_string();
    for text in [&log, &csv] {
        assert!(text.contains("90210"), "other changes are still shown");
        for s in private {
            assert!(!text.contains(s), "{s} in {text}");
        }
    }
    assert!(!csv.contains(",\"=HYPERLINK") && csv.contains("'=HYPERLINK"), "a spreadsheet must not run it: {csv}");
    let all = t.call("GET", "/api/audit", None, a()).await.body.to_string();
    assert!(private.iter().all(|s| all.contains(s)), "administrators see everything");
}

/// Spaces around the name, or many attempts at the same moment, don't get more than five guesses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sign_in_limit_holds() {
    let guesses = |names: Vec<String>, at_once: bool| async move {
        let t = Arc::new(setup());
        t.admin().await;
        let mut checked = 0;
        let mut waiting = vec![];
        for (i, name) in names.into_iter().enumerate() {
            let t = t.clone();
            let guess = tokio::spawn(async move {
                let ip = format!("192.168.1.{}", i + 1);
                let r = Req { ip: &ip, host: "192.168.1.200", ..Default::default() };
                t.call("POST", "/api/login", Some(json!({"username": name, "password": "wrong password!"})), r).await.status
            });
            if at_once {
                waiting.push(guess);
            } else {
                checked += (guess.await.unwrap() == StatusCode::UNPROCESSABLE_ENTITY) as usize;
            }
        }
        for g in waiting {
            checked += (g.await.unwrap() == StatusCode::UNPROCESSABLE_ENTITY) as usize;
        }
        checked
    };
    let padded = (0..12).map(|i| format!("{}boss{}", " ".repeat(i % 4), " ".repeat(i / 4))).collect();
    assert_eq!(guesses(padded, false).await, 5, "padded names");
    assert_eq!(guesses(vec!["boss".into(); 24], true).await, 5, "at the same moment");
}

/// A password someone else set opens nothing until it's replaced, and a new password ends every
/// other session.
#[tokio::test]
async fn given_passwords_are_replaced_and_changes_sign_out_other_devices() {
    let t = setup();
    let admin = t.admin().await;
    let u =
        json!({"username": "sam", "display_name": "Sam", "password": "long enough pw 1", "role": "manager", "must_change_password": true});
    let r = t.call("POST", "/api/users", Some(u), Req { cookie: Some(&admin.0), csrf: Some(&admin.1), ..Default::default() }).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let (other, _) = t.login("sam", "long enough pw 1").await;
    let (tok, csrf) = t.login("sam", "long enough pw 1").await;
    let a = || Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() };
    for path in ["/api/vehicles", "/api/dashboard", "/api/audit", "/api/export?format=csv"] {
        assert_eq!(t.call("GET", path, None, a()).await.status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(t.call("GET", "/api/session", None, a()).await.body["user"]["must_change_password"], true);
    let change = |current: &str, new: &str| json!({"current": current, "new": new});
    let same = t.call("POST", "/api/password", Some(change("long enough pw 1", "long enough pw 1")), a()).await;
    assert_eq!(same.status, StatusCode::UNPROCESSABLE_ENTITY, "keeping the given password isn't choosing one");
    let ok = t.call("POST", "/api/password", Some(change("long enough pw 1", "my own password 2")), a()).await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.body);
    assert_eq!(t.call("GET", "/api/vehicles", None, a()).await.status, StatusCode::OK, "this device stays signed in");
    let gone = t.call("GET", "/api/session", None, Req { cookie: Some(&other), ..Default::default() }).await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED, "the other device is signed out");
    // Guessing the current password from an open session is limited too.
    for _ in 0..5 {
        let r = t.call("POST", "/api/password", Some(change("a wrong guess 1", "my own password 3")), a()).await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let r = t.call("POST", "/api/password", Some(change("my own password 2", "my own password 3")), a()).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
}

/// The whole app answers on the network over plain http and, with this computer's certificate, over
/// https, and signing in to one never gets in the way of the other.
#[tokio::test(flavor = "multi_thread")]
async fn phones_sign_in_over_http_and_https() {
    let t = setup();
    t.admin().await;
    let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (http, https) = (free(), free());
    t.core
        .tx(|c| {
            let mut a = crate::settings::app(c)?;
            a.server.lan_enabled = true;
            a.server.mdns = false;
            a.server.bind_address = "127.0.0.1".into();
            (a.server.port, a.server.https_port) = (http, https);
            crate::settings::save_app(c, &a)
        })
        .unwrap();
    let lan = start_lan(t.core.clone()).await.unwrap();
    let ca = reqwest::Certificate::from_der(&crate::net::ca_der(&t.core.paths.tls()).unwrap()).unwrap();
    let phone = |trusts: bool| {
        let b = reqwest::Client::builder().no_proxy().resolve("sac-car-inventory.local", ([127, 0, 0, 1], 0).into());
        if trusts { b.tls_certs_only([ca.clone()]) } else { b }.build().unwrap()
    };
    let (plain, secure) = (format!("http://sac-car-inventory.local:{http}"), format!("https://sac-car-inventory.local:{https}"));
    let sign_in = json!({"username": "boss", "password": "correct horse battery"});

    // Sign in; returns the whole Set-Cookie and the `name=token` part a browser sends back.
    let login = async |base: &str| {
        let r = phone(true).post(format!("{base}/api/login")).json(&sign_in).send().await.unwrap();
        assert_eq!(r.status(), 200, "{base}");
        let set = r.headers()["set-cookie"].to_str().unwrap().to_string();
        let pair = set.split(';').next().unwrap().to_string();
        (set, pair)
    };
    let session = async |base: &str, cookie: &str| {
        phone(true).get(format!("{base}/api/session")).header("cookie", cookie).send().await.unwrap().status()
    };
    let (set, over_http) = login(&plain).await;
    assert!(over_http.starts_with("sac_session_http=") && !set.contains("Secure"), "{set}");
    let (set, over_https) = login(&secure).await;
    assert!(over_https.starts_with("sac_session=") && set.contains("; Secure"), "{set}");
    assert_eq!(session(&plain, &over_http).await, 200);
    assert_eq!(session(&secure, &over_https).await, 200);
    // Browsers send the http cookie to https too: it must not count there, or hide the real one.
    assert_eq!(session(&secure, &over_http).await, 401, "a cookie from plain http opens nothing over https");
    assert_eq!(session(&secure, &format!("{over_http}; {over_https}")).await, 200);
    assert_eq!(session(&plain, &over_https).await, 200, "a sign-in from before the http cookie had its own name");

    for base in [&plain, &secure] {
        assert_eq!(phone(true).get(format!("{base}/ca.cer")).send().await.unwrap().status(), 200);
        let page = phone(true).get(format!("{base}/phone-setup")).send().await.unwrap().text().await.unwrap();
        assert!(page.contains(&format!("href=\"{secure}/\"")) && page.contains("/ca.cer"), "{page}");
    }
    let r = phone(true).get(format!("https://127.0.0.1:{https}/api/setup")).send().await.unwrap();
    assert_eq!(r.status(), 200, "by address too");
    assert!(phone(false).get(format!("{secure}/api/setup")).send().await.is_err(), "without the certificate, a warning");
    lan.stop();
}

/// Restoring keeps the people signed in now signed in, and never brings back a session that was
/// ended after the backup was made (a lost phone).
#[tokio::test]
async fn a_restore_keeps_open_sessions_and_never_revives_ended_ones() {
    let t = setup();
    let (tok, csrf) = t.admin().await;
    let a = || Req { cookie: Some(&tok), csrf: Some(&csrf), ..Default::default() };
    let (lost, lost_csrf) = t.login("boss", "correct horse battery").await;
    let zip = crate::backup_jobs::create(&t.core, &crate::audit::Actor::system(), "manual").unwrap();
    let end = Req { cookie: Some(&lost), csrf: Some(&lost_csrf), ..Default::default() };
    assert_eq!(t.call("POST", "/api/logout", Some(json!({})), end).await.status, StatusCode::OK);
    let path = format!("/api/backups/{}/restore", zip.file_name().unwrap().to_string_lossy());
    let r = t.call("POST", &path, Some(json!({})), a()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(t.call("GET", "/api/vehicles", None, a()).await.status, StatusCode::OK, "still signed in");
    let r = t.call("GET", "/api/session", None, Req { cookie: Some(&lost), ..Default::default() }).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "the lost phone stays out");
}
