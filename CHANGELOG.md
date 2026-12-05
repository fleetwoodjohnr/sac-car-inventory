# Changelog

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
