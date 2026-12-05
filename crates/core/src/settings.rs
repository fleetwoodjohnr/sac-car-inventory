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
    /// Send each change to Google as soon as it's saved.
    pub auto_sync: bool,
    /// Send everything again and rewrite the NHTSA sheet.
    pub sync_schedule: Schedule,
    pub sync_max_attempts: u32,
    pub backup_schedule: Schedule,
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
            theme: "light".into(),
            inventory_view: "table".into(),
            date_format: "MM/DD/YYYY".into(),
            notifications: true,
            launch_at_login: true,
            start_minimized: false,
            close_to_tray: true,
            confirm_quit: true,
            auto_server: true,
            auto_sync: true,
            sync_schedule: Schedule { every: "daily".into(), time: "03:00".into(), ..Schedule::default() },
            sync_max_attempts: 12,
            backup_schedule: Schedule::default(),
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

/// When something runs by itself. Times are the computer's local time.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Schedule {
    /// off, hours, daily or weekly.
    pub every: String,
    pub hours: u32,
    /// "HH:MM", for daily and weekly.
    pub time: String,
    /// 0 = Sunday … 6 = Saturday, for weekly.
    pub day: u32,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule { every: "hours".into(), hours: 24, time: "20:00".into(), day: 0 }
    }
}

impl Schedule {
    fn hm(&self) -> Option<chrono::NaiveTime> {
        chrono::NaiveTime::parse_from_str(&self.time, "%H:%M").ok()
    }

    /// Whether a run is due at `now`, given the last run. A time missed while the computer was
    /// off is caught up at the next start.
    pub fn is_due<Tz: chrono::TimeZone>(&self, last: Option<chrono::DateTime<chrono::Utc>>, now: chrono::DateTime<Tz>) -> bool {
        use chrono::{Datelike, Duration};
        let slot_on = |d: chrono::NaiveDate| {
            let t = d.and_time(self.hm().unwrap_or_default());
            // A daylight-saving gap: an hour later is always a real time.
            now.timezone()
                .from_local_datetime(&t)
                .earliest()
                .or_else(|| now.timezone().from_local_datetime(&(t + Duration::hours(1))).earliest())
        };
        let slot = match self.every.as_str() {
            "hours" => return last.is_none_or(|l| now.with_timezone(&chrono::Utc) - l >= Duration::hours(self.hours.max(1) as i64)),
            "daily" | "weekly" => {
                let today = now.date_naive();
                (0..8)
                    .map(|back| today - Duration::days(back))
                    .filter(|d| self.every == "daily" || d.weekday().num_days_from_sunday() == self.day)
                    .filter_map(slot_on)
                    .find(|s| *s <= now)
            }
            _ => return false,
        };
        match (slot, last) {
            (Some(s), Some(l)) => l < s.with_timezone(&chrono::Utc),
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    fn check(&self, what: &str) -> AppResult<()> {
        let ok = match self.every.as_str() {
            "off" => true,
            "hours" => self.hours >= 1,
            "daily" => self.hm().is_some(),
            "weekly" => self.hm().is_some() && self.day <= 6,
            _ => false,
        };
        if ok { Ok(()) } else { Err(AppError::msg(format!("Choose when the {what} runs: every 1 or more hours, or a day and time."))) }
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
            port: 80,
            https: true,
            https_port: 443,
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
    /// Set when the app had to move to another folder or sheet; shown in Settings → Google.
    pub notice: String,
    /// The private NHTSA spreadsheet (recalls, safety ratings, VIN decode for every vehicle).
    pub nhtsa_spreadsheet_id: String,
    pub nhtsa_spreadsheet_name: String,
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
    a.sync_schedule.check("full sync")?;
    a.backup_schedule.check("automatic backup")?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, FixedOffset, TimeZone, Utc};

    fn at(s: &str) -> DateTime<FixedOffset> {
        // Central time, fixed so the test doesn't depend on this computer's zone.
        FixedOffset::west_opt(6 * 3600)
            .unwrap()
            .from_local_datetime(&chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap())
            .unwrap()
    }
    fn utc(s: &str) -> Option<DateTime<Utc>> {
        Some(at(s).with_timezone(&Utc))
    }

    #[test]
    fn schedules_come_due_and_catch_up() {
        let off = Schedule { every: "off".into(), ..Schedule::default() };
        assert!(!off.is_due(None, at("2026-12-07 12:00")));

        let hours = Schedule { every: "hours".into(), hours: 6, ..Schedule::default() };
        assert!(hours.is_due(None, at("2026-12-07 12:00")));
        assert!(!hours.is_due(utc("2026-12-07 07:00"), at("2026-12-07 12:00")));
        assert!(hours.is_due(utc("2026-12-07 06:00"), at("2026-12-07 12:00")));

        let daily = Schedule { every: "daily".into(), time: "20:00".into(), ..Schedule::default() };
        assert!(!daily.is_due(utc("2026-12-06 20:01"), at("2026-12-07 19:59")), "before today's time");
        assert!(daily.is_due(utc("2026-12-06 20:01"), at("2026-12-07 20:00")), "at today's time");
        assert!(!daily.is_due(utc("2026-12-07 20:00"), at("2026-12-07 23:00")), "already ran");
        assert!(daily.is_due(utc("2026-12-05 21:00"), at("2026-12-07 08:00")), "the computer was off: catch up");

        // 2026-12-07 is a Monday.
        let weekly = Schedule { every: "weekly".into(), time: "09:30".into(), day: 1, ..Schedule::default() };
        assert!(!weekly.is_due(utc("2026-11-30 10:00"), at("2026-12-07 09:00")));
        assert!(weekly.is_due(utc("2026-11-30 10:00"), at("2026-12-07 09:30")));
        assert!(!weekly.is_due(utc("2026-12-07 09:31"), at("2026-12-10 09:30")), "Thursday isn't the day");
        assert!(weekly.is_due(utc("2026-11-20 10:00"), at("2026-12-03 12:00")), "missed last Monday");

        assert!(Schedule { every: "daily".into(), time: "25:00".into(), ..Schedule::default() }.check("x").is_err());
        assert!(Schedule { every: "weekly".into(), day: 7, ..Schedule::default() }.check("x").is_err());
        assert!(Schedule { every: "hours".into(), hours: 0, ..Schedule::default() }.check("x").is_err());
    }
}
