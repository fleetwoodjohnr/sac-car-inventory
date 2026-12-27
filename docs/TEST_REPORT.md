# Test report

Last run: 2026-12-26 (0.3.4), locally on Fedora 45 (x86_64), Rust stable, Node 24. The GitHub workflows
(CI on Ubuntu and Windows, Release) first ran on the `v0.1.0` push; see the repository's Actions tab.

## Automated (CI runs these on Ubuntu and Windows once pushed)

| Suite | Result | Covers |
| --- | --- | --- |
| `cargo test -p sac-core` | 107 passed (+1 live NHTSA check, run by hand) | below |
| `npm test` (vitest) | 7 passed | Buyer's Guide term clean-up, permissions helper, query strings, money formatting, matching import photos to vehicles |
| `node --test scripts/release-manifest.test.mjs` | 3 passed | signature verification (tampered bytes, wrong version, bad key), all four packages required, URL/name normalization, release notes |
| `npm run e2e` (Playwright, Linux) | passed | real server + real UI, below |
| `sac-inventory --self-test` | passed | migrations, integrity, both Buyer's Guides fill, web app built in, OCR models found |
| `cargo clippy -D warnings`, `cargo fmt --check`, `tsc` | clean | |

### Backend (107 tests)

- **API and security** (through the real router): setup only from this computer and only once;
  DNS-rebinding Host refused (421); public client IPs refused (403); cross-site writes and writes
  without CSRF refused; `.local` host accepted; sign-in rate limit after 5 failures (429) and
  audited; employees can't see or change costs; viewers can't create; deactivating a user ends
  their sessions; large uploads (3 MB import, restore of a backup with a 3 MB photo); live
  events with no id still carry data, so browsers deliver them; an import returns the saved
  vehicles' ids; reading a web page for import refuses this computer, the local network, plain http and
  non-web addresses.
- **Security review (0.3.4)**: someone who manages users can't give or change permissions they don't
  have, or sign an administrator out; viewers get no costs, notes, addresses or account events from the
  Dashboard, and the activity log hides costs from people who can't see them; padded usernames and
  attempts sent at the same moment still get five guesses; a given password opens nothing until it's
  replaced; a new password signs other devices out; a new certificate authority can't vouch for internet sites;
  typed addresses can't reach private networks directly, by name or by redirect; endless and
  hostile pages don't stop the app; backups hold no sessions and a restore revives none; the data folder is
  private; the update signs phones out and keeps this computer signed in. The first five were also run
  against 0.3.3, where they fail.
- **Website sheet**: against a fake Sheets API, one sync writes updates before deletes, targets
  the right row by VIN, deletes only the app's own row, appends new vehicles, holds back a
  vehicle whose photos aren't online, never sends a private value (costs, notes), and sets
  "Awaiting website refresh" / "Unpublished"; a row that already matches isn't rewritten and
  stays "Verified live"; header matching; preview.
- **NHTSA sheet**: against a fake Drive and Sheets API, the first run makes "Surratt Auto
  Inventory (NHTSA)" in the inventory folder and deletes only the website spreadsheet's old "All
  inventory" tab; it lists every vehicle including drafts with recall count, campaigns, one line
  per recall, overall/front/side/rollover ratings (driver-side scores for older cars), the check
  date and every NHTSA decode value as its own column (main values first); no cost or note is
  ever sent; the next run reuses the same spreadsheet and leaves the website spreadsheet alone.
- **One Inventory tab**: the template is 49 columns (the website's 26 in place, Photo7…Photo20,
  then doors, condition, vehicle type, features, short description, promo text, photo count, date
  added, page link); a 0.3.0-shaped sheet gets the 23 missing columns appended in one batch and
  filled; updating a database with a saved mapping adds the 9 detail columns to it.
- **20 photos**: the template keeps the website's 26 columns in place and adds Photo7…Photo20
  after them; photo 7 lands in Photo7; a new sheet is made 49 columns wide.
- **Updating from 0.3.0** (a version-2 database with a decoded, listed vehicle that has a Drive
  folder and a saved column mapping): the migration re-reads the decode from NHTSA's stored
  answer (adding the values 0.3.0 left out), maps Photo7…Photo20, and queues the folder rename,
  the recall lookup, the website row and the NHTSA sheet, all due at once; specifications
  someone had checked stay checked; a new database queues nothing. Also checked by hand against a
  copy of a real 0.3.0 data folder (4 vehicles, 2 with checked specifications): integrity ok, 24
  NHTSA values added, both stay checked, 13 jobs queued, a pre-update backup made.
- **NHTSA recalls and ratings**: against recorded answers, recalls and every rated version are
  stored whole; an unknown model (NHTSA answers 400 with an empty list) is no recalls; models
  NHTSA rates by body ("F-150" → "F-150 SUPER CREW") are found; no year/make/model means no
  lookup. The ignored `live_nhtsa` test ran against api.nhtsa.gov (2019 Sentra: 2 recalls, 4★;
  2003 Accord: 24 recalls; 2018 F-150: 19 recalls, 6 rated versions).
- **Drive folders**: vehicle folders are named `SA1001 2019 Nissan Sentra` (stock number alone
  without a year/make/model).
- **Sync queue**: jobs coalesce to one per vehicle, retry with growing capped waits, and website
  listing jobs can't be cancelled; the scheduled full sync queues the NHTSA sheet and is remembered.
  Schedules (every few hours, daily, weekly) come due at the right time, catch up after the
  computer was off, and reject impossible times; checked in a fixed time zone. (Jobs are database rows, so they outlast a restart; there is no
  separate restart test.)
- **Google**: PKCE sign-in and refresh against a fake Google; only "Desktop app" client files
  accepted; account email read from the ID token; the first sign-in makes the Drive folders and
  the website sheet (header row = the dealership's columns) and a second sign-in, "Check
  folders", or a fresh database (Erase, reinstall) reuses them instead of making another tree;
  checking the same tree doesn't reset vehicles' Drive folders; a restored copy whose folder and
  sheet this Google account can't see (404) makes its own; only a 404 counts as gone, an outage
  is an error; a Drive/Sheets API that isn't turned on is reported as such.
- **Restoring into the Drive trash** (through the real restore endpoint, fake Drive): a backup
  whose folder tree and sheet are in the trash is restored; the app moves to the other usable tree
  and sheet, answers with their names and a notice, starts every vehicle's Drive folder over,
  re-uploads its photos (the old links die with the trashed folder) and queues its row; a sync pass then checks the (now usable) target without switching again, and no
  request ever reaches the trashed sheet. Without the fix the restored copy kept the trashed ids.
- **Network**: addresses leave out the standard ports; the 0.2.0 migration moves only the old
  8080/8443 defaults to 80/443.
- **HTTP**: rate-limit give-up, no retry on 4xx, offline reported as offline, plain http refused
  to remote hosts.
- **VIN**: check digit; NHTSA decoding against recorded answers (only returned values proposed,
  problem decodes flagged); every lookup logged with its raw answer, cached, and usable offline;
  re-decoding never overwrites hand-edited values; barcode/OCR VIN extraction and single-character
  correction.
- **Buyer's Guide**: all four language × version combinations filled and checked page by page
  (`pdftotext`): front page first, back page second, the chosen boxes marked; confirmation
  required; inconsistent terms refused.
- **Vehicles, photos, import/export, backup, database, audit, logging**: CRUD with revisions,
  duplicate VIN/stock detection, status and price history; photo re-encode strips metadata,
  rotate/crop from the original; CSV/XLSX import preview and commit; vehicles from a web page's
  JSON-LD (details, https photos) or, failing that, its VINs with a correct check digit; photo
  cells keep addresses with commas whole and list plain file names;
  formula-injection-safe
  export; backup → restore round trip with photos, damaged backups refused; "Erase everything"
  empties the database, photos and Google sign-in but keeps the logs; a Fedora reinstall (new
  install id) starts empty with the earlier data (database and photos) as a `before-reinstall`
  backup that restores, or, if no backup can be made (a damaged database), the old folder kept
  beside it untouched, while updates keep the data; migrations from
  empty, newer databases refused; secrets redacted from logs.

### End-to-end walk (`e2e/run.mjs`)

Against a throwaway server, in Chromium: first-run wizard (administrator, dealership, network,
Google, website), add a vehicle by hand, make and download a Buyer's Guide (contents checked by
text), upload a photo, import from Inventory → Import a zip holding the template CSV and a
photo named after the VIN (unzipped in the browser), turn that photo before importing and check
it was saved turned, turn it back with Rotate left on the vehicle, see the NHTSA recalls card,
open every page, mark the
vehicle sold, create an employee, sign in as that employee on a phone-sized screen, choose
their own password (nothing opens before that) and confirm no cost figures are shown. Fails on any
browser console or page error. Secrets are kept in memory
(`SAC_SECRET_STORE=memory`), never in the real keyring.

### Phones over http and https (0.3.5)

An API test signs in over both addresses and checks that each works, that only the https cookie is Secure,
that https refuses the http cookie, and that the setup page and certificate open from either.

By hand, in Chromium on a phone-sized screen, with a throwaway copy and the `.local` name pointed at it: signed
in over https, then over http on the same "phone" (browsers don't let an http page replace a Secure
cookie, so the two have different names), reloaded both, added a vehicle over http, and signed out of each
without affecting the other. Not tested: a real iPhone or Android phone on the dealership Wi-Fi.

### Phones over https (manual, 0.3.4, when http was only the setup page)

A throwaway copy on this computer's Wi-Fi address: the http address showed the setup steps and refused
to sign in; the certificate's fingerprint matched Settings; https worked by name and by address with the
certificate installed, was refused without it, and refused TLS 1.1. A copy of a real 0.3.3 database
opened with its accounts and settings unchanged. Not tested: installing the
certificate on a real iPhone or Android phone.

### Phones and `.local` (manual, 0.2.0)

In an unprivileged network namespace (no firewall, so it may use port 80): with the network
server on and default settings, the app served `http://…/` and `https://…/` with no port, an
mDNS query for `sac-car-inventory.local` (sent the way a phone sends it) was answered with the
server's address, and `GET http://sac-car-inventory.local/api/setup` answered 200. On the
development PC itself (port 80 not yet allowed, 8080 taken by another copy) the page showed the
fallback error; on spare ports the QR code and addresses were checked in screenshots (desktop
dark mode and phone width). Not tested: a real phone on the dealership Wi-Fi.

## Packages

Built locally with `npx tauri build` and the real update key (0.1.0):

| Package | Signature | Install → `--self-test` → uninstall |
| --- | --- | --- |
| `Surratt Auto Inventory Manager-0.1.0-1.x86_64.rpm` (26 MB) | verified against the app's public key | passed in a clean Fedora container (`dnf install`, OCR models found under `/usr/lib/Surratt Auto Inventory Manager/ocr`, `dnf remove`) |
| `Surratt Auto Inventory Manager_0.1.0_amd64.AppImage` (123 MB) | verified | passed (run directly) |
| NSIS `.exe`, MSI | — | not built here (no Windows); the Release workflow builds and smoke-tests them |

`scripts/release-manifest.mjs` accepted the real Linux file names and signatures and, correctly,
refused to publish without the two Windows packages.

## Not tested automatically — needs the real thing

| What | Why | How to check |
| --- | --- | --- |
| Google Drive and Sheets for real | Needs the dealership's Google sign-in | After connecting: Settings → Google → Test (Drive, sheet), Preview next sync, publish one test vehicle, watch the sheet |
| Drive image links on the live website | Google's `lh3` image host is undocumented; the app checks each link without signing in before publishing | Look at the vehicle on the website |
| The PitStop refresh interval | Needs the live site pointed at the app's sheet | Note the time from "Awaiting website refresh" to visible; record it in BOLT_ON.md |
| Live NHTSA decoding | Tests use recorded answers; one live lookup was done by hand through the running server (1HGCM82633A004352 → 2003 Honda Accord EX-V6 coupe, HTTP 200) | Decode a known VIN in VIN Lookups |
| Phone camera scanning | Needs a phone trusting the app's certificate | Settings → Phones & network, then Add vehicle → Scan on the phone |
| Windows build, installers, firewall prompt | Nothing has been compiled for Windows yet: a local cross-compile stopped at `ring`'s C code (no `clang-cl` on this machine). Unix-only calls are behind `#[cfg(unix)]`. The first Windows compile is the CI/Release workflow | Run the Release workflow by hand; install on the dealership PC |
| Updating an installed copy (Fedora) | The in-app update runs `pkexec rpm -U`; until 0.3.1 Fedora 45's rpm 6 refused it ("does not verify: no signature", seen in the dealership PC's journal). From 0.3.2 the app runs `rpm -U --define "_pkgverify_level digest"` itself. Checked in a `fedora:45` container with the real 0.3.0 and 0.3.1 RPMs: plain `rpm -U` refused, the new command updated 0.3.0 → 0.3.1 keeping the install id (data kept), and a package with one changed byte was refused (digest BAD). The password prompt in the desktop app isn't tested | Update 0.3.2 → the next release from Settings → Updates |
| Desktop window: tray, autostart, PDFs in the system viewer, downloads (exports, backups) saved to Downloads | The e2e walk uses Chromium, not the desktop webview (WebKitGTK / WebView2); these paths are code, not driven by a test | Install; close the window (stays in tray); Buyer's Guide → Open to print; Inventory → CSV (lands in Downloads, folder opens) |

## Known limits

- Windows installers aren't code-signed: SmartScreen warns on first install.
- `drive.file` means the app can't open sheets it didn't create; existing inventory comes in by import.
- The http address isn't encrypted and can't use the live camera (VINs can still be read from photos). The
  https address needs the app's certificate installed once per phone; without it the browser warns on
  every visit.
- "Verified live" is a person's confirmation unless the website has per-vehicle pages.
- The sheet carries 20 photos (MainPhoto, Photo2…Photo20); the website shows Photo7 and up only
  once its widget is set up for those columns.
- Recalls come per year, make and model (NHTSA has no public per-VIN recall service).
