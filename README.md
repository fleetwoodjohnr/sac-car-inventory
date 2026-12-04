# Surratt Auto Inventory Manager

A desktop app for Windows 10/11 and Fedora that keeps the dealership's used-vehicle inventory and
serves the same app to phones on the dealership Wi-Fi. Staff add a vehicle by scanning or typing
its VIN, take photos, set the price, make the FTC Buyer's Guide, and publish. The app writes the
public listing to the Google Sheet the website (PitStop / BOLT ON) reads, and puts photos in
Google Drive, so the website keeps working when the computer is off.

The local database is the source of truth. Google is a copy for the website; everything waits in
a queue and retries when the internet or Google is unavailable.

| Read | For |
| --- | --- |
| [docs/INSTALL.md](docs/INSTALL.md) | Installing, phones, firewall, moving to a new PC |
| [docs/GOOGLE_SETUP.md](docs/GOOGLE_SETUP.md) | Creating the Google sign-in client and connecting |
| [docs/BOLT_ON.md](docs/BOLT_ON.md) | Pointing the website at the app's sheet; the column contract |
| [docs/EMPLOYEE_QUICKSTART.md](docs/EMPLOYEE_QUICKSTART.md) | Day-to-day use on a phone |
| [docs/ADMIN_GUIDE.md](docs/ADMIN_GUIDE.md) | Users, sync, backups, updates, troubleshooting |
| [docs/SECURITY.md](docs/SECURITY.md) | What is protected and how |
| [docs/RELEASING.md](docs/RELEASING.md) | Building and publishing a release |
| [docs/TEST_REPORT.md](docs/TEST_REPORT.md) | What is tested, and what is not |
| [docs/IMPLEMENTATION_REPORT.md](docs/IMPLEMENTATION_REPORT.md) | What was built, departures from the plan, what needs the owner |
| [templates/inventory-template.csv](templates/inventory-template.csv) | The sheet's columns, with one example row |

## Development

Needs Rust (stable), Node 24, and on Linux the WebKitGTK 4.1 development packages.

```sh
npm ci
npm run build                 # the web app (also fetches the OCR models once)
cargo test --workspace        # 71 backend tests
npm test                      # UI logic tests
npm run e2e                   # walks through the real UI (needs: npx playwright install chromium)
npx tauri dev                 # the desktop app
SAC_DATA_DIR=/tmp/sac SAC_PORT=7700 cargo run -p sac-inventory -- --headless   # server only
npm run dev                   # Vite on :1450, proxying /api to SAC_API (default :7700)
```

`crates/core` is the whole backend (database, API server, Google, PDFs, sync) with no Tauri
dependency; `src-tauri` is a thin shell (window, tray, autostart, updater); `src` is the React app.
