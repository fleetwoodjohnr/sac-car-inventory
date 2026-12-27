# Changelog

## [0.3.5] - 2026-12-26

**`http://sac-car-inventory.local` opens the app again**, with nothing to install on the phone. The
encrypted `https://sac-car-inventory.local` still works too, so use whichever suits the phone.

- **The http address isn't encrypted**: someone else on the same Wi-Fi could read passwords and
  inventory sent over it. Use https where you can, above all for managers. The sign-in page says when
  the address isn't encrypted and links to the steps for the secure one.
- Live camera scanning still needs the https address. Over http, VINs are read from a photo.
- The QR code in Settings → Phones & network opens the app straight away. The certificate steps moved to
  `http://sac-car-inventory.local/phone-setup`.
- Each address has its own sign-in. Phones already signed in over https stay signed in; the http address
  asks once. The dealership computer stays signed in.
- Nothing else changes when updating: cars, photos, the Google sheet, settings and the certificate stay
  as they are. Everything else from the 0.3.4 security review stays in place.

## [0.3.4] - 2026-12-26

**After updating, every phone signs in again at a new address:** `https://sac-car-inventory.local`. Scan
the QR code in Settings → Phones & network and follow the steps once to install the computer's
certificate. Old bookmarks open those steps. The dealership computer itself stays signed in.

A security review of the whole app. Stored passwords were already safe (salted argon2id hashes).

- **Phones use the app over https only**, so passwords and inventory are encrypted on the Wi-Fi.
- Costs, notes and device addresses are no longer sent to accounts that aren't allowed to see them, on
  the Dashboard and in the activity log. Network settings go only to people who can change them.
- Someone who manages users but isn't an administrator can't give out permissions they don't have, or
  change an administrator's account.
- "They must choose their own password" is now enforced before anything else opens.
- Changing your password signs out your other devices.
- The limit on password guesses can no longer be worked around, and covers changing a password too.
- Importing from a web page or photo addresses only reaches the public internet, and very large or
  malformed pages can't stop the app.
- Backups no longer hold sign-ins, so restoring one can't sign a removed device back in.
- On Linux only your own computer account can open the data folder.
- A file the app can't read no longer stops the whole program.
- New certificates only cover the dealership network. Yours is kept, so phones that already have it
  don't need a new one; SECURITY.md explains how to replace it.

## [0.3.3] - 2026-12-05

- **The website spreadsheet has one tab, Inventory, with every detail of each listed car.** After
  the website's columns and the 20 photos come Doors, Condition, VehicleType, Features,
  ShortDescription, PromoText, PhotoCount, DateAdded and PageLink: 49 columns, well under the 100
  PitStop reads (it reads only the first tab). Updating adds them to your sheet on the first sync.
- **NHTSA data has its own private spreadsheet**, "Surratt Auto Inventory (NHTSA)", in the app's
  Drive folder (link in Settings → Google): every vehicle with its recalls (one line each), overall,
  front, side and rollover ratings, and every VIN decode value. It isn't shared and the website
  doesn't read it. Updating makes it and removes the old "All inventory" tab from the website
  spreadsheet.
- The PitStop inventory widget (v4.3, up to 20 photos) is in the repository:
  `website/pitstop-inventory-widget.html`. After updating, refresh the `sac-car-inventory`
  collection in PitStop so it sees the new columns.
- After updating, each listed car's row is rewritten once (to fill the new columns), so it shows
  **Awaiting website refresh** until the website picks it up or you confirm it again.
- New plain-language guide with a workflow diagram, `docs/how-it-works.html` (open it in a
  browser): how a car goes from the lot to the website, everyday steps for staff, what managers
  do, what is stored where, roles and common problems.

## [0.3.2] - 2026-12-05

- **In-app updates install on Fedora.** Fedora 45 refuses packages without a GPG signature when
  installed the way the updater did it, so every in-app update failed. The app now installs the
  update itself after checking it against its own update key, asking for the administrator
  password. Updating from 0.3.1 to 0.3.2 still has to be done by hand once:
  `sudo dnf install ./…0.3.2…rpm` over the installed copy, without removing it first.
- **Removing and reinstalling no longer loses the inventory.** It still starts empty, but the
  earlier data (database, photos, documents) is kept as a `before-reinstall-….zip` in Backups,
  ready to restore. If that backup can't be made, the old data folder is left beside the new one.
- **A restored backup never syncs into the Drive trash.** Before each sync, and right after a
  restore, the app checks that its Drive folder and website sheet still exist outside the trash
  for this Google account. If not, it moves to another "Surratt Auto Inventory" folder it made
  (or makes one), sends every photo and website row there, and shows a notice in Settings →
  Google with links. Before, a restored copy kept writing into a trashed sheet (Google accepts
  that silently), so the sync looked fine but the sheet people looked at stayed empty.
- Restoring a backup now says which sheet and folder the restored copy writes to, or that Google
  needs signing in first.

## [0.3.1] - 2026-12-05

- **Updating from 0.3.0 updates the inventory you already have**, on the first start, with no
  clicks (a backup is made first): every vehicle's Drive folder is renamed, its VIN decode is read
  again from NHTSA's saved answer, its recalls and safety ratings are looked up, listed vehicles'
  website rows are sent again (with up to 20 photos), and the All inventory tab is rebuilt. Watch
  it finish in Synchronization.
- **20 photos** in the website sheet: Photo7…Photo20 come after ImagePreview, so the website's 26
  columns don't move; an existing sheet gets them added on its next sync. The website shows them
  once its PitStop widget is set up for those columns.
- **All inventory tab has everything**: every vehicle detail, website status, descriptions and
  features, photo links, dates, web page and Drive folder, NHTSA recalls and safety rating, and
  one column for every value NHTSA's VIN decode returned. Still never costs, sold price, profit
  or notes. The VIN decode now keeps every value NHTSA sends (NCSA codes, make/model IDs too).
- **NHTSA recalls and safety ratings** on every vehicle page: crash-test stars for each version
  and every recall for the year, make and model (summary, risk, remedy; "Do not drive" recalls
  marked), looked up automatically and weekly, with **Check again**.
- **One Drive folder and one sheet.** Setting the app up again (Erase everything, a reinstall, a
  restore on another computer) reuses the "Surratt Auto Inventory" folder and website sheet it
  made before instead of making another copy, and **Check folders** no longer makes a new tree.
  A Drive hiccup no longer makes a second folder for a vehicle. Folders the app already made
  twice stay: open the one in use from Settings → Google and delete the others in Drive.
- After **Erase everything**, the old sheet rows and vehicle folders are kept and the sheet is used
  again when you reconnect; delete old rows and folders in Google if those cars are gone.
- **Vehicle folders are named `SA1001 2019 Nissan Sentra`** (stock number, year, make, model),
  and are renamed when a VIN decode fills in the year, make or model.
- A backup restored on a computer signed in to a different Google account makes its own Drive
  folder and sheet instead of failing.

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
