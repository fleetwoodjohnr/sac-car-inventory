# Changelog

## [0.3.0] - 2026-12-05

- **Saving a vehicle syncs it.** Every change already went to Google straight away; now the
  website spreadsheet also has an **All inventory** tab, rewritten after each change, listing
  every vehicle (drafts, sold and archived ones too) with its status, price, mileage, photo count,
  days in stock and Drive folder. Costs and notes are never written there. The website's own
  "Inventory" tab is unchanged.
- **Schedules** (Settings → Application): a **full sync** with Google (daily at 3:00 AM by
  default) and **automatic backups** (every 24 hours by default) can each run every few hours,
  every day at a time, or one day a week at a time, or be off. A time missed while the computer
  was off runs at the next start. The Backups page shows the backup schedule.
  - The backup setting changed shape: an interval other than 24 hours goes back to every 24
    hours, and automatic backups turned off come back on. Check Settings → Application after
    updating.
- **Bulk import** moved to Inventory → **Import**:
  - Drop a CSV or Excel file, or a folder or `.zip` with the spreadsheet and photos. Photos named
    after a vehicle's VIN or stock number (`SA1001-2.jpg`), in a folder named after it, or listed
    in the spreadsheet's photo columns are added to that vehicle.
  - Paste a web page address (a dealer, marketplace or auction listing page) to import the
    vehicles on it, or drop a saved `.html` page. The dealership's own website draws its cars from
    the sheet, so import a CSV download of the sheet for that.
  - **Fill in missing details from the VIN**: vehicles that only have a VIN get their year,
    make, model and the rest from the VIN decoder.
  - Each photo can be turned before importing.
- **Rotate left / Rotate right** on every vehicle photo (Rotate and crop is still there).
- A listing whose website row is already correct isn't rewritten, so saving a private field (cost,
  notes) or a full sync no longer resets "Verified live".
- The desktop window no longer takes dropped files for itself, so they reach the Import page.

## [0.2.2] - 2026-12-05

- After signing in to Google the app now shows it's connected straight away. Live updates that
  weren't about one vehicle (Google connected, an import finished, a restore, network changes)
  never reached the screen, so it only changed after leaving the page or restarting.
- The help under **Sign in with Google** now reads "If Google says “Access blocked…”", so it
  isn't mistaken for the app's own status.
- Fedora: removing the app and installing it again starts fresh, as on Windows. The first start
  deletes the earlier data (vehicles, photos, documents, users, settings and backups) and forgets
  the old Google sign-in. Updating (`sudo dnf install` the newer RPM
  over the installed one) keeps everything. Uninstalling also closes a copy still running in the
  tray.

## [0.2.1] - 2026-12-04

- Links that open a new tab (the Google Cloud steps in setup, the website sheet, a vehicle's
  listing) now open in the browser; in the desktop window they did nothing.
- Light is the default look, including setup and the sign-in page. Dark and "Match the
  computer" are in Settings → Application.
- Fresh start: Settings → Application → **Erase everything…** wipes this computer's data and
  Google sign-in and runs setup again. Uninstalling on Windows now ticks **Delete the application
  data**, so the next install starts fresh (in-app updates never touch data). An empty data
  folder no longer picks up an earlier install's Google sign-in from the keyring.
- Every password field has a show/hide button.
- Setup no longer has a Website step; those optional settings stay in Settings → Website.
- Phones: the "No VIN or a pre-1981 vehicle?" button on Add vehicle no longer runs off the card.

## [0.2.0] - 2026-12-04

- Phones open **http://sac-car-inventory.local** with no port number: the network server now
  uses the standard ports 80 and 443. Existing installs on the old defaults (8080/8443) move
  over automatically. If a standard port isn't available the app falls back to 8080/8443 and says
  how to fix it.
- Fedora: the RPM lets the app use ports 80/443 and opens them and mDNS (5353/udp) in the
  firewall, so `.local` names resolve on phones; uninstalling undoes it. AppImage users press
  **Allow phones to connect** once (Settings → Phones & network).
- Phones & network page: the QR code no longer covers the addresses; the `.local` name comes
  first (and is what the QR code opens), the IP addresses are the fallback, and the port fields
  moved under Advanced. Fixed the certificate download link.
- Google: signing in now makes the Drive folders and the website sheet automatically, with the
  dealership's sheet columns (PageSlug … ImagePreview, as in `inventory-template.csv`, which is
  attached to this release). Setup has a link for every Google Cloud step, a file picker for the
  downloaded client file, and the fix for "Access blocked: … has not completed the Google
  verification process" (publish the sign-in app). A Drive or Sheets API that isn't turned on
  now says so instead of "file not found".
- Surratt Auto Center logos in the sidebar, sign-in page and setup; the "S" mark is the app,
  tray and phone home-screen icon.

## [0.1.0] - 2026-12-03

- First release: inventory, VIN decoding and scanning, photos, FTC Buyer's Guides (English and
  Spanish), Google Drive photos and the website inventory sheet, phones on the dealership
  network, users and roles, activity log, backups and restore, signed automatic updates.
