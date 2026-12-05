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

- Automatic every 24 hours by default (Settings → Application), keeping 14; optionally copied to
  Google Drive. A backup is also made before every restore and every update.
- Backups → Back up now / Download. Restore only on the dealership computer: type RESTORE to
  confirm. The data from before the restore is kept beside it.
- Each backup holds the database, photos, documents and a checksum list; a damaged backup is
  refused before anything is replaced.

## Updates

Settings → Updates → Check. Installing makes a backup first, then installs and restarts. Updates
come from this repository's GitHub Releases and are installed only if signed with the app's update
key. On Fedora, install the newer RPM over the installed one instead
(`sudo dnf install ./…x86_64.rpm`, no remove first): the in-app update uses `rpm -U`, which current
Fedora refuses for packages without a GPG signature. That keeps all data; removing the app first
starts fresh.

## Import and export

- Settings → Import: CSV or Excel. Map columns, choose whether existing vehicles (same VIN or
  stock number) are skipped or updated, preview, then Import. Photo links in the file are
  downloaded in the background. Imported vehicles start unpublished.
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
| Phone camera won't open | Use the https address and trust the certificate (Settings → Phones & network). |
| Vehicle not on the website | Vehicle page → Website card lists what's missing; Synchronization shows failures; the website refreshes on its own schedule. |
| "This page is out of date" | Reload the page (the security token changed after signing in elsewhere). |
