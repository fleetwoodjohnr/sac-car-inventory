//! Typed settings, stored as JSON in the three settings tables. Missing fields take defaults,
//! so adding a setting never needs a migration.

use crate::db::{self, Store};
use crate::error::{AppError, AppResult};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Dealership {
    pub name: String,
    pub street: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub phone: String,
    pub email: String,
    pub website: String,
    pub license_number: String,
    pub contact_person: String,
    /// Who buyers contact with complaints after the sale (Buyer's Guide back page).
    pub complaints_contact: String,
    pub complaints_phone: String,
    pub complaints_email: String,
    /// data: URL of the logo (PNG/JPEG/SVG, at most 512 KB).
    pub logo: String,
    pub stock_prefix: String,
    /// Default warranty choice offered on new Buyer's Guides. Never applied without the
    /// employee confirming it for the vehicle.
    pub default_warranty: String,
    pub default_language: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct App {
    pub theme: String,
    pub inventory_view: String,
    pub date_format: String,
    pub notifications: bool,
    pub launch_at_login: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub confirm_quit: bool,
    pub auto_server: bool,
    pub auto_sync: bool,
    pub sync_interval_minutes: u32,
    pub sync_max_attempts: u32,
    pub backup_auto: bool,
    pub backup_interval_hours: u32,
    pub backup_keep: u32,
    pub backup_to_drive: bool,
    pub update_repo: String,
    pub update_channel: String,
    pub update_auto_check: bool,
    pub setup_complete: bool,
    pub server: Server,
}

impl Default for App {
    fn default() -> Self {
        App {
            theme: "system".into(),
            inventory_view: "table".into(),
            date_format: "MM/DD/YYYY".into(),
            notifications: true,
            launch_at_login: true,
            start_minimized: false,
            close_to_tray: true,
            confirm_quit: true,
            auto_server: true,
            auto_sync: true,
            sync_interval_minutes: 5,
            sync_max_attempts: 12,
            backup_auto: true,
            backup_interval_hours: 24,
            backup_keep: 14,
            backup_to_drive: false,
            update_repo: "fleetwoodjohnr/sac-car-inventory".into(),
            update_channel: "stable".into(),
            update_auto_check: true,
            setup_complete: false,
            server: Server::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Server {
    /// Serve phones and other computers on the network (the desktop window always works).
    pub lan_enabled: bool,
    pub hostname: String,
    pub port: u16,
    pub https: bool,
    pub https_port: u16,
    /// "" = every network interface, else one interface's IP address.
    pub bind_address: String,
    pub mdns: bool,
    /// Extra host names (a DNS name a router hands out) accepted in the Host header.
    pub extra_hosts: Vec<String>,
    /// Allowed client networks, CIDR (empty = private networks only).
    pub allowed_networks: Vec<String>,
}

impl Default for Server {
    fn default() -> Self {
        Server {
            lan_enabled: false,
            hostname: "sac-car-inventory".into(),
            port: 8080,
            https: true,
            https_port: 8443,
            bind_address: String::new(),
            mdns: true,
            extra_hosts: vec![],
            allowed_networks: vec![],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Website {
    pub site_url: String,
    pub inventory_url: String,
    /// Optional per-vehicle page, e.g. https://www.surrattauto.com/inventory/{slug}. When set,
    /// the app checks the page for the VIN before calling a listing "Verified Live".
    pub detail_url_pattern: String,
    /// Publish only when at least this many photos are online.
    pub min_photos: u32,
    pub require_price: bool,
    /// Status text written for listed vehicles (the website widget shows "available" rows).
    pub available_status: String,
    pub image_provider: String,
}

impl Default for Website {
    fn default() -> Self {
        Website {
            site_url: String::new(),
            inventory_url: String::new(),
            detail_url_pattern: String::new(),
            min_photos: 1,
            require_price: true,
            available_status: "Available".into(),
            image_provider: "google_drive".into(),
        }
    }
}

/// Non-secret Google connection details (tokens live in the keyring).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Google {
    pub account_email: String,
    pub connected_at: String,
    pub scopes: Vec<String>,
    pub root_folder_id: String,
    pub root_folder_name: String,
    pub vehicles_folder_id: String,
    pub backups_folder_id: String,
    pub archive_folder_id: String,
    pub spreadsheet_id: String,
    pub spreadsheet_name: String,
    pub sheet_title: String,
    pub sheet_id: Option<i64>,
    pub last_sync_at: String,
    pub last_error: String,
}

pub fn dealership(conn: &Connection) -> AppResult<Dealership> {
    Ok(db::get_setting(conn, Store::Dealership, "profile")?.unwrap_or_default())
}
pub fn app(conn: &Connection) -> AppResult<App> {
    Ok(db::get_setting(conn, Store::Application, "app")?.unwrap_or_default())
}
pub fn website(conn: &Connection) -> AppResult<Website> {
    Ok(db::get_setting(conn, Store::Integration, "website")?.unwrap_or_default())
}
pub fn google(conn: &Connection) -> AppResult<Google> {
    Ok(db::get_setting(conn, Store::Integration, "google")?.unwrap_or_default())
}

fn valid_url(field: &str, s: &str) -> AppResult<()> {
    if !s.is_empty() && !(s.starts_with("https://") || s.starts_with("http://")) {
        return Err(AppError::invalid(field, "Enter a full web address starting with https://"));
    }
    Ok(())
}

pub fn save_dealership(conn: &Connection, d: &Dealership) -> AppResult<()> {
    valid_url("website", &d.website)?;
    if !d.logo.is_empty() && (!d.logo.starts_with("data:image/") || d.logo.len() > 700_000) {
        return Err(AppError::invalid("logo", "Use a PNG, JPEG or SVG logo under 512 KB."));
    }
    db::set_setting(conn, Store::Dealership, "profile", d)
}

pub fn save_app(conn: &Connection, a: &App) -> AppResult<()> {
    if a.server.port == 0 || a.server.https_port == 0 || a.server.port == a.server.https_port {
        return Err(AppError::invalid("port", "Choose two different ports between 1 and 65535."));
    }
    let h = &a.server.hostname;
    if h.is_empty() || h.len() > 63 || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || h.starts_with('-') {
        return Err(AppError::invalid("hostname", "Use letters, numbers and dashes only (for example sac-car-inventory)."));
    }
    if !a.server.bind_address.is_empty() && a.server.bind_address.parse::<std::net::IpAddr>().is_err() {
        return Err(AppError::invalid("bind_address", "Choose a network interface from the list."));
    }
    for n in &a.server.allowed_networks {
        crate::net::parse_cidr(n)
            .ok_or_else(|| AppError::invalid("allowed_networks", format!("“{n}” isn't a network like 192.168.1.0/24.")))?;
    }
    if !a.update_repo.is_empty()
        && !regex::Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$").map(|r| r.is_match(&a.update_repo)).unwrap_or(false)
    {
        return Err(AppError::invalid("update_repo", "Enter the GitHub repository as owner/name."));
    }
    if a.sync_interval_minutes == 0 || a.backup_interval_hours == 0 {
        return Err(AppError::msg("Intervals must be at least 1."));
    }
    db::set_setting(conn, Store::Application, "app", a)
}

pub fn save_website(conn: &Connection, w: &Website) -> AppResult<()> {
    valid_url("site_url", &w.site_url)?;
    valid_url("inventory_url", &w.inventory_url)?;
    valid_url("detail_url_pattern", &w.detail_url_pattern)?;
    if !w.detail_url_pattern.is_empty() && !w.detail_url_pattern.contains("{slug}") && !w.detail_url_pattern.contains("{vin}") {
        return Err(AppError::invalid("detail_url_pattern", "Include {slug} or {vin} where the vehicle's part of the address goes."));
    }
    if w.image_provider != "google_drive" {
        return Err(AppError::invalid("image_provider", "Google Drive is the only image host in this version."));
    }
    db::set_setting(conn, Store::Integration, "website", w)
}

pub fn save_google(conn: &Connection, g: &Google) -> AppResult<()> {
    db::set_setting(conn, Store::Integration, "google", g)
}
