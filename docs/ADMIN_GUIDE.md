# Administrator guide

## Users and roles

Settings → Users. Everyone has their own account; sessions last 12 hours of inactivity, or 30 days
with "Keep me signed in". Five wrong passwords in 15 minutes pause sign-in for that username (20 for one
device); failed attempts are in the Activity log.

| Role | Can |
| --- | --- |
| Administrator | Everything |
| Inventory manager | Everything except users, settings, backups, updates and permanent deletion |
| Employee | View, add and edit vehicles (photos, status, sold), make Buyer's Guides |
| Viewer | View inventory |

Costs, profit and internal notes are visible only with "See purchase prices…" (administrators and
managers by default). Per-person exceptions: Edit user → Permission exceptions. Turning a user
off, changing their role, permissions or password signs them out everywhere. Settings → Users
also lists every signed-in device, with a Sign out button.

## Publishing and sync

- A vehicle goes on the website when it's **published**, **available**, has a VIN and price,
  and has at least the set number of photos online (Settings → Website).
- **Synchronization** shows everything waiting for Google, with the reason for anything that
  failed. Work is kept across restarts and retried with increasing waits; **Retry** / **Retry all
  failed** try again now. **Resync everything** rewrites every listed vehicle (use it after
  someone edits the sheet by hand).
- Sync never republishes a sold vehicle from an old job: each job reads the vehicle's state when
  it runs.
- Saving a vehicle sends it to Google straight away (Settings → Application → "Send each change
  to Google as soon as it's saved"): its Drive folder and photos, its website row if it's listed,
  and the NHTSA sheet.
- The **website sheet** has one tab, "Inventory": a row for each car on the website with every
  detail (the website's columns, 20 photos, then doors, condition, vehicle type, features, short
  description, promo text, photo count, date added and page link). Costs, sold price, profit and
  notes are never written there.
- The **NHTSA sheet** ("Surratt Auto Inventory (NHTSA)", private, in the same Drive folder; link in
  Settings → Google) lists every vehicle that isn't deleted (drafts, sold and archived too): recall
  count, campaign numbers, one line per recall, overall/front/side/rollover ratings, when it was
  checked, then one **NHTSA …** column for every value the VIN decode returned. The website doesn't
  read it. Don't edit either sheet by hand: the next change overwrites the app's cells.
- **Full sync** (Settings → Application, daily at 3:00 AM by default) sends everything again,
  in case something was changed in Google by hand. Rows that are already right aren't rewritten,
  so "Verified live" stays. If the computer is off at that time, it runs when the app next starts.
  With "Send each change…" turned off, the full sync is the only time changes are sent.

## Recalls and safety ratings

Each vehicle page has a **Recalls and safety ratings (NHTSA)** card: NHTSA's crash-test stars
for each version of the year, make and model, and every recall for it (campaign number, date,
part, summary, risk and remedy; "Do not drive" and "Park outside" recalls are marked). The app
looks them up by itself when a vehicle is added or decoded, when its year, make or model change,
and again weekly; **Check again** looks now. Recalls are listed per model, not per VIN: whether
this car's were repaired needs its VIN at nhtsa.gov/recalls.

Vehicle folders in Google Drive are named stock number, year, make and model
(`SA1001 2019 Nissan Sentra`) and are renamed when those change.

## Buyer's Guides

The app bundles the FTC Used Car Buyers Guide (English and Spanish, November 2016 form). The
warranty terms are chosen and confirmed by a person for every guide; the app never infers them.

Virginia: the Motor Vehicle Dealer Board's forms page lists the Buyer's Order checklist
(MVDB-44), the Rebuilt Vehicle Disclosure (VSA 59) and the advertising regulations. It has no
state version of the Buyer's Guide — but that page also doesn't say the FTC guide is the only
disclosure required. The app does not make the dealership compliant with Virginia or federal
rules; check with the MVDB (mvdb.virginia.gov) for what each sale needs.

Buyer's Guides → **Check ftc.gov for a new version** downloads the forms and compares them. A
changed form is stored as *pending* and is used only after an administrator approves it.

## Backups

- Automatic every 24 hours by default, keeping 14; optionally copied to Google Drive. Settings →
  Application → Automatic backup sets the schedule: every few hours, every day at a time, or one
  day a week at a time (a time missed while the computer was off runs when the app next starts),
  or Off. A backup is also made before every restore and every update.
- Backups → Back up now / Download. Restore only on the dealership computer: type RESTORE to
  confirm. The data from before the restore is kept beside it. Backups aren't encrypted: keep copies
  where only managers can get at them.
- **Moving to another computer** (or setting one up with your data): Backups → Download on the
  old one; on the new one install the app, finish setup, then Backups → **Restore from a file…**.
  Everything is replaced: vehicles, photos, documents, users and their passwords, settings and
  history. Then load the Google client file and sign in to Google (sign-ins aren't in backups).
  With the same Google account it carries on with the same Drive folder and sheet; with a
  different account it makes its own and uploads everything there. A restored copy is a copy,
  not a live link: two computers writing the same sheet overwrite each other's rows, so other
  staff should use the main computer from their phone or browser (Settings → Phones & network).
- Each backup holds the database, photos, documents and a checksum list; a damaged backup is
  refused before anything is replaced.

## Updates

Settings → Updates → Check. Installing makes a backup first, then installs and restarts. Updates
come from this repository's GitHub Releases and are installed only if signed with the app's update
key. On Fedora (from 0.3.2) the update asks for the computer's administrator password and installs
the new RPM over the old one, keeping all data. Updating by hand works too: install the newer RPM
over the installed one (`sudo dnf install ./…x86_64.rpm`), **without removing the old one first**.

Removing the app and installing it again starts fresh (empty inventory, no Google sign-in), but
nothing is lost: the earlier data is kept as a `before-reinstall-….zip` in Backups. Restore it there
to get everything back. If that backup couldn't be made, the earlier data folder is left as it was
beside the new one (`~/.local/share/com.surrattauto.inventory.removed-…`) and the log says so.

## The Drive folder or sheet goes missing

Don't trash the "Surratt Auto Inventory" folder the app uses (Settings → Google → step 3 links
it), and before deleting any copy, check which sheet the website's collection reads. If the folder
or sheet in use is in the Drive trash or can't be reached with this Google account (for example
after restoring a backup from another account), the app notices before its next sync, moves to
another "Surratt Auto Inventory" folder it made (or makes one), sends every photo and website row
there, and shows a notice in Settings → Google with links. If the website read the old sheet,
point it at the new one. Restoring a backup also shows which sheet and folder it now writes to.

## Import and export

- Inventory → **Import** takes:
  - a CSV or Excel file (the template is on the page), or a folder or `.zip` holding the
    spreadsheet and the photos. Photos go to the vehicle whose VIN or stock number is the photo's
    folder name or starts its file name (`SA1001.jpg`, `SA1001-2.jpg`,
    `1HGCM82633A004352/front.jpg`), or whose photo columns list the file name. Each photo can be
    turned a quarter at a time before importing. Photo web addresses in the file are downloaded
    after importing;
  - a **web page address**: dealer, marketplace and auction listing pages that describe their
    cars for search engines (most do), or that show the VINs. Pages that load their cars as you
    scroll need saving from the browser first (Ctrl+S); drop the saved `.html` file. The
    dealership's own website draws its cars from the sheet, so import a CSV download of the sheet
    instead.
- Map columns, choose whether existing vehicles (same VIN or stock number) are skipped or
  updated, preview, then Import. With **Fill in missing details from the VIN**, vehicles that
  only have a VIN get their year, make, model and the rest from the VIN decoder. Imported vehicles
  start unpublished.
- On a vehicle, each photo has **Rotate left** / **Rotate right** (this clears a crop) besides
  Rotate and crop.
- Inventory → CSV / Excel exports the vehicles shown (or the ticked ones). Costs are included
  only for people allowed to see them.
- Activity log → CSV.

## Troubleshooting

Settings → Diagnostics shows the version, database check, internet, Google, sync and network state
(no passwords or tokens). Logs are in the data folder's `logs/` (see INSTALL.md); tokens and
passwords are removed from them.

| Problem | Check |
| --- | --- |
| Phones can't connect | Same Wi-Fi? Network server on (Settings → Phones & network)? Firewall (INSTALL.md)? Try the IP address instead of `.local`. |
| Phone says the connection isn't private, or the camera won't open | The camera needs the **https** address, and that needs the certificate: open `http://sac-car-inventory.local/phone-setup` on the phone and follow the steps. The http address works without it, but isn't encrypted. |
| Signed in at one address, asked again at the other | Normal: http and https sign-ins are separate. Bookmark one. |
| Vehicle not on the website | Vehicle page → Website card lists what's missing; Synchronization shows failures; the website refreshes on its own schedule. |
| "This page is out of date" | Reload the page (the security token changed after signing in elsewhere). |
