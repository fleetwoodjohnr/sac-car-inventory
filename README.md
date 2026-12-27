# Surratt Auto Inventory Manager

A desktop app for Windows 10/11 and Fedora that keeps the dealership's used-vehicle inventory and
serves the same app to phones on the dealership Wi-Fi. Staff add a vehicle by scanning or typing
its VIN, take photos, set the price, make the FTC Buyer's Guide, and publish. The app writes the
public listing to the Google Sheet the website (PitStop / BOLT ON) reads, and puts photos in
Google Drive, so the website keeps working when the computer is off.

The local database is the source of truth. Google is a copy for the website; everything waits in
a queue and retries when the internet or Google is unavailable. Saving a vehicle sends it to Google
straight away (the website sheet's one tab holds every detail of each listed car; NHTSA recalls
and safety data for every vehicle go in a separate private sheet), and a full
sync and backups run on schedules you choose. Inventory → Import brings in many vehicles at once
from a spreadsheet, a folder or zip of photos, or a dealer or auction web page.

![Dashboard](docs/screenshots/dashboard.png)

| | |
| --- | --- |
| ![Inventory list](docs/screenshots/inventory.png) | ![A vehicle](docs/screenshots/vehicle.png) |
| **Inventory**: search, filter, export to CSV or Excel. | **A vehicle**: photos, details, price, website listing, Buyer's Guide. |
| ![First-run setup](docs/screenshots/setup.png) | ![Google setup](docs/screenshots/settings-google.png) |
| **First run**: create the administrator, then dealership, phones and Google. | **Google**: a link for every step; signing in makes the Drive folder and website sheet. |

<img src="docs/screenshots/phone-add-vehicle.png" alt="Adding a vehicle on a phone" width="300" align="right">

**On a phone** on the dealership Wi-Fi, scan the QR code in Settings → Phones & network or open
`http://sac-car-inventory.local`, sign in, and add a vehicle by photographing or typing its VIN.
`https://sac-car-inventory.local` is the same app encrypted, with live camera scanning; each phone
installs the computer's certificate for it once.

<br clear="right">

## Install

1. Download the file for your computer from the
   [latest release](https://github.com/fleetwoodjohnr/sac-car-inventory/releases/latest):

   | Computer | File |
   | --- | --- |
   | Windows 10/11 | `…_x64-setup.exe` (for everyone on the PC: `…_x64_en-US.msi`) |
   | Fedora | `…x86_64.rpm` |
   | Other Linux | `…amd64.AppImage` |

2. Install it:
   - **Windows:** run the `setup.exe`. Windows says "Windows protected your PC" because the
     installer isn't code-signed: choose **More info → Run anyway**.
   - **Fedora:** `sudo dnf install ./linux-x86_64-Surratt.Auto.Inventory.Manager-*.x86_64.rpm`,
     then open **Surratt Auto Inventory Manager** from Activities.
   - **Other Linux:** `chmod +x` the AppImage, then run it.
3. Follow the setup screens on the dealership computer: create the administrator account, enter
   the dealership details, turn on phones, and sign in to Google. Everything after the
   administrator can be skipped and finished later in Settings.
4. Add employees in Settings → Users, and have them open the address shown in Settings → Phones &
   network on their phones.

Updates install from inside the app (Settings → Updates) and keep all data; on Fedora it asks for
the administrator password. Updating by hand: install the newer RPM over the installed one
(`sudo dnf install ./…x86_64.rpm`) without removing it first (a remove and reinstall starts
empty, with the earlier data kept as a backup in Backups). To start over, use
Settings → Application → **Erase everything…**; uninstalling on Windows also deletes the data
unless you untick the box. More in [docs/INSTALL.md](docs/INSTALL.md): firewall, where the data
is, moving to a new computer, uninstalling.

## Documentation

| Read | For |
| --- | --- |
| [docs/how-it-works.html](docs/how-it-works.html) | **Start here**: workflow diagram and plain-language user guide (open in a browser) |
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
cargo test --workspace        # 91 backend tests
npm test                      # UI logic tests
npm run e2e                   # walks through the real UI (needs: npx playwright install chromium)
npx tauri dev                 # the desktop app
SAC_DATA_DIR=/tmp/sac SAC_PORT=7700 cargo run -p sac-inventory -- --headless   # server only
npm run dev                   # Vite on :1450, proxying /api to SAC_API (default :7700)
```

`crates/core` is the whole backend (database, API server, Google, PDFs, sync) with no Tauri
dependency; `src-tauri` is a thin shell (window, tray, autostart, updater); `src` is the React app.
