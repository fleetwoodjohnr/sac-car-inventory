//! Vehicle photos. The original is kept byte-for-byte (private: local and Drive "Original").
//! The website copy is re-rendered from it: camera orientation applied, the employee's rotation
//! and crop applied, at most 1600 px on the long side, JPEG. Re-encoding writes no EXIF, so GPS
//! coordinates and camera details never reach the website.

use crate::audit::{self, Actor};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::Paths;
use crate::sync;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Cursor;

const MAX_BYTES: usize = 40 * 1024 * 1024;
const MAX_PIXELS: u64 = 100_000_000;
const WEB_SIDE: u32 = 1600;
const WEB_QUALITY: u8 = 82;
pub const MAX_PER_VEHICLE: i64 = 60;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    /// Fractions of the (rotated) picture, 0..1.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize, Debug, Clone)]
pub struct Photo {
    pub id: String,
    pub vehicle_id: String,
    pub position: i64,
    pub original_name: String,
    pub width: i64,
    pub height: i64,
    pub rotation: i64,
    pub crop: Option<Crop>,
    pub public_url: Option<String>,
    pub url_verified_at: Option<String>,
    pub uploaded: bool,
    pub created_at: String,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Photo> {
    let crop: Option<String> = r.get("crop")?;
    let web: String = r.get("web_sha256")?;
    let up: Option<String> = r.get("uploaded_web_sha256")?;
    Ok(Photo {
        id: r.get("id")?,
        vehicle_id: r.get("vehicle_id")?,
        position: r.get("position")?,
        original_name: r.get("original_name")?,
        width: r.get("width")?,
        height: r.get("height")?,
        rotation: r.get("rotation")?,
        crop: crop.and_then(|c| serde_json::from_str(&c).ok()),
        public_url: r.get("public_url")?,
        url_verified_at: r.get("url_verified_at")?,
        uploaded: up.as_deref() == Some(web.as_str()),
        created_at: r.get("created_at")?,
    })
}

pub fn list(conn: &Connection, vehicle_id: &str) -> AppResult<Vec<Photo>> {
    let mut st = conn.prepare("SELECT * FROM vehicle_photos WHERE vehicle_id = ?1 ORDER BY position, created_at")?;
    let rows = st.query_map([vehicle_id], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(conn: &Connection, id: &str) -> AppResult<Photo> {
    conn.query_row("SELECT * FROM vehicle_photos WHERE id = ?1", [id], row).optional()?.ok_or_else(|| AppError::not_found("That photo"))
}

/// Relative paths (original, web) for a photo.
pub fn files(conn: &Connection, id: &str) -> AppResult<(String, String)> {
    conn.query_row("SELECT original_file, web_file FROM vehicle_photos WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or_else(|| AppError::not_found("That photo"))
}

fn hex(b: &[u8]) -> String {
    crate::auth::hex(b)
}

fn sniff(bytes: &[u8]) -> Option<(&'static str, image::ImageFormat)> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some(("jpg", image::ImageFormat::Jpeg)),
        [0x89, b'P', b'N', b'G', ..] => Some(("png", image::ImageFormat::Png)),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(("webp", image::ImageFormat::WebP)),
        _ => None,
    }
}

fn is_heic(bytes: &[u8]) -> bool {
    bytes.len() > 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"heic" | b"heix" | b"mif1" | b"msf1" | b"hevc" | b"heif")
}

/// Decode with the camera's orientation applied.
pub fn decode(bytes: &[u8]) -> AppResult<DynamicImage> {
    if bytes.len() > MAX_BYTES {
        return Err(AppError::msg("That photo is larger than 40 MB."));
    }
    if is_heic(bytes) {
        return Err(AppError::msg(
            "HEIC photos are converted by the browser before upload. Update the page (or use the phone's camera button) and try again.",
        ));
    }
    let (_, fmt) = sniff(bytes).ok_or_else(|| AppError::msg("Use a JPEG, PNG or WebP photo."))?;
    let reader = ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut decoder = reader.into_decoder().map_err(|_| AppError::msg("That photo couldn't be read. It may be damaged."))?;
    let (w, h) = decoder.dimensions();
    if (w as u64) * (h as u64) > MAX_PIXELS {
        return Err(AppError::msg("That photo has too many pixels (over 100 megapixels)."));
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| AppError::msg("That photo couldn't be read. It may be damaged."))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

/// The website copy: rotate, crop, shrink, JPEG.
pub fn render_web(original: &[u8], rotation: i64, crop: Option<Crop>) -> AppResult<(Vec<u8>, u32, u32)> {
    let mut img = decode(original)?;
    img = match rotation {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    };
    if let Some(c) = crop {
        let (w, h) = img.dimensions();
        let ok = |v: f64| (0.0..=1.0).contains(&v);
        if !(ok(c.x) && ok(c.y) && ok(c.w) && ok(c.h) && c.w > 0.02 && c.h > 0.02 && c.x + c.w <= 1.0001 && c.y + c.h <= 1.0001) {
            return Err(AppError::msg("That crop is outside the photo."));
        }
        let (x, y) = ((c.x * w as f64) as u32, (c.y * h as f64) as u32);
        let (cw, ch) = (((c.w * w as f64) as u32).min(w - x).max(1), ((c.h * h as f64) as u32).min(h - y).max(1));
        img = img.crop_imm(x, y, cw, ch);
    }
    let (w, h) = img.dimensions();
    if w.max(h) > WEB_SIDE {
        img = img.resize(WEB_SIDE, WEB_SIDE, image::imageops::FilterType::Lanczos3);
    }
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, WEB_QUALITY)
        .encode_image(&rgb)
        .map_err(|e| AppError::Other(format!("Couldn't save the website photo: {e}")))?;
    Ok((out, rgb.width(), rgb.height()))
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("partial");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Add a photo whose website copy was already made with [`render_web`] (done before taking the
/// database lock, as it's slow). A byte-identical photo already on the vehicle is returned
/// instead of a copy.
pub fn add(
    conn: &Connection,
    paths: &Paths,
    who: &Actor,
    vehicle_id: &str,
    name: &str,
    bytes: &[u8],
    rendered: (Vec<u8>, u32, u32),
) -> AppResult<Photo> {
    let v = crate::vehicles::get(conn, vehicle_id)?;
    if !v.on_lot() {
        return Err(AppError::Conflict("Restore this vehicle before adding photos.".into()));
    }
    let sha = hex(&Sha256::digest(bytes));
    if let Some(id) = conn
        .query_row("SELECT id FROM vehicle_photos WHERE vehicle_id = ?1 AND sha256 = ?2", params![vehicle_id, sha], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        return get(conn, &id);
    }
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM vehicle_photos WHERE vehicle_id = ?1", [vehicle_id], |r| r.get(0))?;
    if count >= MAX_PER_VEHICLE {
        return Err(AppError::msg(format!("A vehicle can have up to {MAX_PER_VEHICLE} photos.")));
    }
    let (ext, _) = sniff(bytes).ok_or_else(|| {
        if is_heic(bytes) {
            AppError::msg("HEIC photos are converted by the browser before upload. Reload the page and try again.")
        } else {
            AppError::msg("Use a JPEG, PNG or WebP photo.")
        }
    })?;
    let (web, w, h) = rendered;
    let id = db::new_id();
    let orig_rel = format!("photos/{vehicle_id}/original/{sha}.{ext}");
    let web_sha = hex(&Sha256::digest(&web));
    let web_rel = format!("photos/{vehicle_id}/web/{id}-{}.jpg", &web_sha[..12]);
    write_atomic(&paths.inside(&orig_rel)?, bytes)?;
    write_atomic(&paths.inside(&web_rel)?, &web)?;
    let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
    conn.execute(
        "INSERT INTO vehicle_photos (id, vehicle_id, position, sha256, original_name, original_file, web_file, web_sha256, width, height, created_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![id, vehicle_id, count, sha, name, orig_rel, web_rel, web_sha, w, h, who.user_id, db::now()],
    )?;
    conn.execute("UPDATE vehicles SET updated_at = ?1 WHERE id = ?2", params![db::now(), vehicle_id])?;
    audit::record(conn, who, "photo.upload", Some(vehicle_id), &format!("Added photo {} to {}", name, v.stock_number), None, None)?;
    sync::enqueue(conn, sync::PHOTO, &id)?;
    sync::vehicle_changed(conn, vehicle_id)?;
    get(conn, &id)
}

/// Re-render the website copy with a new rotation/crop (from the untouched original).
pub fn edit(conn: &Connection, paths: &Paths, who: &Actor, id: &str, rotation: i64, crop: Option<Crop>) -> AppResult<Photo> {
    if ![0, 90, 180, 270].contains(&rotation) {
        return Err(AppError::msg("Rotate in quarter turns."));
    }
    let p = get(conn, id)?;
    let (orig_rel, old_web) = files(conn, id)?;
    let original = std::fs::read(paths.inside(&orig_rel)?)?;
    let (web, w, h) = render_web(&original, rotation, crop)?;
    let web_sha = hex(&Sha256::digest(&web));
    let web_rel = format!("photos/{}/web/{id}-{}.jpg", p.vehicle_id, &web_sha[..12]);
    write_atomic(&paths.inside(&web_rel)?, &web)?;
    conn.execute(
        "UPDATE vehicle_photos SET rotation = ?1, crop = ?2, web_file = ?3, web_sha256 = ?4, width = ?5, height = ?6 WHERE id = ?7",
        params![rotation, crop.map(|c| serde_json::to_string(&c).unwrap_or_default()), web_rel, web_sha, w, h, id],
    )?;
    if old_web != web_rel {
        let _ = std::fs::remove_file(paths.inside(&old_web)?);
    }
    audit::record(conn, who, "photo.edit", Some(&p.vehicle_id), "Rotated or cropped a photo", None, None)?;
    sync::enqueue(conn, sync::PHOTO, id)?;
    sync::vehicle_changed(conn, &p.vehicle_id)?;
    get(conn, id)
}

/// Put photos in this order; the first is the main photo.
pub fn reorder(conn: &Connection, who: &Actor, vehicle_id: &str, ids: &[String]) -> AppResult<Vec<Photo>> {
    let existing = list(conn, vehicle_id)?;
    if ids.len() != existing.len() || !existing.iter().all(|p| ids.contains(&p.id)) {
        return Err(AppError::Conflict("The photo list changed. Reload and try again.".into()));
    }
    for (n, id) in ids.iter().enumerate() {
        conn.execute("UPDATE vehicle_photos SET position = ?1 WHERE id = ?2 AND vehicle_id = ?3", params![n as i64, id, vehicle_id])?;
    }
    audit::record(conn, who, "photo.reorder", Some(vehicle_id), "Rearranged photos", None, None)?;
    sync::vehicle_changed(conn, vehicle_id)?;
    list(conn, vehicle_id)
}

/// Remove a photo. Its local files are deleted; Drive copies are trashed by the sync job.
pub fn delete(conn: &Connection, paths: &Paths, who: &Actor, id: &str) -> AppResult<Option<(Option<String>, Option<String>)>> {
    let p = get(conn, id)?;
    let (orig, web) = files(conn, id)?;
    let drive: (Option<String>, Option<String>) =
        conn.query_row("SELECT drive_original_id, drive_web_id FROM vehicle_photos WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    conn.execute("DELETE FROM vehicle_photos WHERE id = ?1", [id])?;
    conn.execute("UPDATE sync_jobs SET status = 'cancelled' WHERE target_id = ?1 AND status IN ('queued', 'failed')", [id])?;
    let rest: Vec<String> = list(conn, &p.vehicle_id)?.into_iter().map(|p| p.id).collect();
    for (n, pid) in rest.iter().enumerate() {
        conn.execute("UPDATE vehicle_photos SET position = ?1 WHERE id = ?2", params![n as i64, pid])?;
    }
    for f in [orig, web] {
        let _ = std::fs::remove_file(paths.inside(&f)?);
    }
    audit::record(conn, who, "photo.delete", Some(&p.vehicle_id), &format!("Deleted photo {}", p.original_name), None, None)?;
    sync::vehicle_changed(conn, &p.vehicle_id)?;
    Ok(if drive.0.is_some() || drive.1.is_some() { Some(drive) } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_with_gps() -> Vec<u8> {
        let img = image::RgbImage::from_fn(3000, 2000, |x, y| image::Rgb([(x % 255) as u8, (y % 255) as u8, 90]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&img).unwrap();
        // Splice an APP1 Exif segment carrying a GPS marker right after SOI.
        let exif = b"Exif\0\0MM\0*\0\0\0\x08GPSLatitude=37.1";
        let mut seg = vec![0xFF, 0xE1];
        seg.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        seg.extend_from_slice(exif);
        let mut with = out[..2].to_vec();
        with.extend(seg);
        with.extend_from_slice(&out[2..]);
        with
    }

    #[test]
    fn web_copy_is_small_and_has_no_metadata() {
        let original = jpeg_with_gps();
        assert!(original.windows(11).any(|w| w == b"GPSLatitude"));
        let (web, w, h) = render_web(&original, 0, None).unwrap();
        assert_eq!((w, h), (1600, 1067));
        assert!(!web.windows(11).any(|w| w == b"GPSLatitude"), "GPS stripped");
        assert!(!web.windows(4).any(|w| w == b"Exif"), "no EXIF at all");
        let (_, w, h) = render_web(&original, 90, Some(Crop { x: 0.0, y: 0.0, w: 0.5, h: 1.0 })).unwrap();
        assert_eq!((w, h), (533, 1600), "rotated to portrait, left half kept, shrunk");
    }

    #[test]
    fn add_dedupes_orders_and_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf());
        paths.ensure().unwrap();
        let conn = db::open_memory().unwrap();
        let who = Actor::system();
        let v = crate::vehicles::create(&conn, &who, &Default::default()).unwrap();
        let bytes = jpeg_with_gps();
        let add = |name: &str, b: &[u8]| add(&conn, &paths, &who, &v.id, name, b, render_web(b, 0, None).unwrap_or_default());
        let a = add("a.jpg", &bytes).unwrap();
        let again = add("copy.jpg", &bytes).unwrap();
        assert_eq!(a.id, again.id, "same bytes, same photo");
        let mut img = image::RgbImage::new(10, 10);
        img.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        let mut png = Vec::new();
        DynamicImage::ImageRgb8(img).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let b = add("b.png", &png).unwrap();
        assert_eq!(b.position, 1);
        let order = reorder(&conn, &who, &v.id, &[b.id.clone(), a.id.clone()]).unwrap();
        assert_eq!(order[0].id, b.id);
        assert_eq!(crate::vehicles::get(&conn, &v.id).unwrap().main_photo_id, Some(b.id.clone()));
        delete(&conn, &paths, &who, &b.id).unwrap();
        assert_eq!(list(&conn, &v.id).unwrap()[0].position, 0);
        assert!(render_web(b"GIF89a....", 0, None).is_err());
        let heic = [0, 0, 0, 24, b'f', b't', b'y', b'p', b'h', b'e', b'i', b'c', 0, 0, 0, 0];
        assert!(render_web(&heic, 0, None).unwrap_err().to_string().contains("HEIC"));
    }
}
