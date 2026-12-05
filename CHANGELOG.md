# Changelog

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
