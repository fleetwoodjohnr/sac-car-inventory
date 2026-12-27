# Implementation report

Version 0.1.0, 2026-12-03. Repository: `fleetwoodjohnr/sac-car-inventory`, tag `v0.1.0`.

## What was built

One Rust backend (`crates/core`, no Tauri dependency), a thin Tauri v2 shell (`src-tauri`), and one
React app (`src`) that the desktop window and phones both use.

| Area | Delivered |
| --- | --- |
| Data | SQLite (23 tables, one migration, STRICT, UUIDv7 ids, money as decimal text), integrity check, refuses newer databases, backup before migrating |
| Server | axum on 127.0.0.1 for the window; optional LAN server (the same app over HTTP 80 and, with a local CA, HTTPS 443, with separate sign-in cookies; 8080/8443 if the standard ports aren't available), mDNS `sac-car-inventory.local` with no port, QR code, IP fallback; one guard for host names, client networks, cross-site requests, CSRF and security headers; live updates over SSE |
| Accounts | argon2id passwords, revocable hashed sessions, 4 roles plus per-user exceptions, rate-limited sign-in, first administrator only on this computer |
| Inventory | Add (VIN decode or by hand), edit with conflict detection, statuses, price/status history, duplicate VIN/stock checks, archive / soft delete / restore / permanent erase (guarded), bulk actions, table and card views, filters, sort, paging, CSV/Excel export, CSV/Excel import with mapping and preview |
| VIN | Check digit, NHTSA vPIC decoding with retries, every lookup and raw answer kept, cache and offline answers, hand-edited values never overwritten, compare, batch, raw JSON/CSV export, save to Drive; barcode reading in the phone browser (BarcodeDetector) or from a photo on the server (rxing + bundled OCR models) |
| Photos | Originals kept untouched; website copies re-encoded (orientation applied, 1600 px, metadata including GPS removed); de-duplication; reorder, main photo, rotate/crop from the original; iPhone HEIC converted in the browser |
| Google | PKCE desktop sign-in with `drive.file` only; refresh token in the OS keyring, access token in memory; folder tree; sheet created from the template; column mapping with a fixed public allowlist; non-destructive preview; connection tests; photo upload with public-link verification |
| Website sync | Durable queue (one job per vehicle, reads state when it runs), growing retry waits, online check, manual retry/cancel, Sync page; one batch update per sync (update, append, delete only the app's rows), matched by VIN |
| Buyer's Guide | Official FTC forms (English, Spanish) bundled with checksums; filled and flattened so every viewer prints the same; terms chosen and confirmed every time; preview, versioned saves, batch, signed-copy upload, Drive copy; FTC update check with administrator approval |
| Operations | Automatic and manual backups (zip with per-file checksums; optional Drive copy), verified restore that keeps the previous data, restore from an uploaded file, activity log with before/after values and CSV export, dashboard figures, diagnostics, setup wizard, settings |
| Desktop | Tray (Open, Sync now, Quit with confirmation), close to tray, start at sign-in, start minimized, single instance, `--headless` server mode, `--self-test`, signed updates from GitHub Releases (backup first), PDFs opened in the system viewer, downloads saved to the Downloads folder |
| Release | CI on Ubuntu and Windows; Release workflow building NSIS, MSI, RPM and AppImage, installing and self-testing each, verifying signatures, publishing `latest.json` and `SHA256SUMS` |
| Docs | INSTALL, GOOGLE_SETUP, BOLT_ON, EMPLOYEE_QUICKSTART, ADMIN_GUIDE, SECURITY, RELEASING, TEST_REPORT, this report; `templates/inventory-template.csv` |

## Tested vs. not

See [TEST_REPORT.md](TEST_REPORT.md). In short: the backend (107 tests, Google and NHTSA through
fakes and recorded answers), the UI (end-to-end walk in Chromium against a real server), the
release scripts, and the Linux packages are tested here. Real Google, live NHTSA, phones, the
Windows installers and in-place updates are not; each needs an account, a device or a published
release.

## Where this differs from the plan

- **VIN text recognition runs on the server** (bundled OCR models) instead of tesseract.js in the
  browser: smaller pages for phones, one implementation.
- **No firewall rule in the Windows installer.** A per-user NSIS install can't add one; Windows
  asks on first start instead (documented). Fedora has a button in Settings.
- **"Verified live" is a person's confirmation** unless the website gets per-vehicle pages (the
  automatic check exists and runs when Settings → Website has a page pattern).
- **The PitStop refresh interval isn't measured**; it needs the live site on the app's sheet.
- **Analytics** are the dashboard figures (on lot, listed, drafts, sold in 30 days, average and
  over-60 days in stock, asking total, invested and gross for managers), not a separate reports page.
- **macOS and ARM aren't built**; the request was Windows 10/11 and Fedora (x86_64).
- **Desktop end-to-end tests with tauri-driver weren't written**; the e2e walk runs the same UI in
  Chromium against the real server.

## What needs you

1. **OK to set the repository secrets** `TAURI_SIGNING_PRIVATE_KEY` (from `.release-keys/updater.key`)
   and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (empty) — and optionally a built-in Google client.
   Back up `.release-keys/` somewhere safe: without it, installed copies can't be updated.
2. **Create the Google OAuth desktop client** (docs/GOOGLE_SETUP.md, ~10 minutes) and sign in on the
   dealership computer; then run the Google tests in Settings → Google.
3. **Point the PitStop collection at the app's sheet** when it looks right (docs/BOLT_ON.md), and note
   how long the website takes to refresh.
4. Re-run the Release workflow for `v0.1.0` once the secrets are set, to build and smoke-test the Windows installers.
