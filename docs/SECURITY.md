# Security

## What is protected

- **Inventory and customer documents** live on the dealership computer (SQLite database, photo
  and document folders). Backups are zip files with a checksum for every file.
- **Private figures** — purchase price, reconditioning, expenses, profit, internal notes — are
  never written to the website sheet. The sync code has a fixed allowlist of public fields, the
  column mapping refuses anything else, and a test checks the outgoing Sheets request never
  contains private values. The API hides them from accounts without the costs permission.
- **Google access** is limited to files the app itself created (`drive.file`). The long-lived
  sign-in token is kept in Windows Credential Manager / the Secret Service keyring, the short-lived
  one only in memory. Neither is ever sent to a browser, a phone, a log or a backup. Only
  `Photos/Website` copies are shared "anyone with the link" (the website must load them); originals,
  documents, VIN reports and backups stay private. Website copies are re-encoded, which removes
  all photo metadata including GPS location.

## Who can connect

- The desktop window talks to a server on `127.0.0.1` only.
- The network server (for phones) is **off until an administrator turns it on**. It accepts
  devices on private networks only (or the networks set in the configuration), and only requests
  addressed to this computer's IP, `localhost`, or its `.local` name — other host names are
  refused, which stops DNS-rebinding attacks from web pages.
- It serves the standard ports (80, 443) so the address needs no port number. On Fedora that
  takes one system setting, made by the RPM or by **Allow phones to connect**:
  `net.ipv4.ip_unprivileged_port_start = 80`, which lets any program on that computer use ports
  80–1023, not only this app. On a computer used only for the inventory that's a small trade; to
  avoid it, set the ports back to 8080/8443 under Settings → Phones & network → Advanced and
  delete `/etc/sysctl.d/60-sac-inventory.conf`. The firewall opens 80/tcp, 443/tcp and 5353/udp
  (mDNS).
- Everyone signs in. Passwords are never stored: only an argon2id hash with a random salt for each
  one, which can't be turned back into the password. Sessions are random tokens kept only as a
  SHA-256 hash, in an HttpOnly, SameSite=Strict cookie (Secure over https, where the plain http
  sign-in cookie isn't accepted). Sessions expire after
  12 hours idle or 30 days with "keep me signed in", and can be ended from Settings → Users.
  Changing your password signs out your other devices.
- Password guesses are limited per username (5 in 15 minutes) and per device (20) and recorded. The
  trade-off: someone on the network can make a username wait 15 minutes by guessing wrong on purpose.
- A password an administrator sets with "they must choose their own" opens nothing until it's replaced.
- Someone who manages users but isn't an administrator can't give, or change an account that has, a
  permission they don't have themselves.
- Every change needs a CSRF token derived from the session, and requests from other websites
  (by `Sec-Fetch-Site` / `Origin`) are refused.
- First-run administrator creation, Google sign-in, restore and opening files are allowed only
  from the dealership computer itself.
- Responses carry a strict Content-Security-Policy, `X-Frame-Options: DENY`, `nosniff`,
  `no-referrer`, and `no-store` caching.

## Phones: http and https

The app makes its own certificate authority (kept in the data folder's `tls/`, key readable only
by the user) and a certificate for this computer. Phones that trust it get https, which the
camera needs. Check the fingerprint shown in Settings → Phones & network when installing it: the
certificate itself is downloaded over plain http, so that comparison is what proves it's the right one.

**Plain http isn't encrypted.** The app also answers the network over http, which needs no setup on a
phone. Anyone who can watch the same network can then read what a phone sends and receives there:
passwords, the sign-in cookie (enough to act as that person until they sign out) and inventory, with costs for
people allowed to see them. They could also alter pages on the way. The Wi-Fi's own password keeps strangers
out, but not others who have it. Use the https address where you can, above all for managers, and keep
customers on a separate guest network. The sign-in page says when the address isn't encrypted.
(Only 0.3.4 was https-only; 0.3.5 brought http back.)

An authority made by 0.3.4 or later can only vouch for `.local` names, `localhost`, configured extra
host names and private addresses, so a stolen key can't imitate other websites. One made earlier has no such limit
and is kept, because phones already trust it. To replace it: close the app, delete the `tls` folder in
the data folder, open the app, then remove the old certificate from each phone and install the new one.

## Addresses people type

Reading a web page or photos by address (Import) and checking the website only connect to https on the
public internet. The address is checked at the moment of connecting and again at every redirect, so
it can't lead to this computer or a device on the dealership network. Answers over 20 MB are cut off.

## Files and backups

- On Linux only your own computer account can open the data folder.
- Backups hold everything needed to start again: costs, notes, users and their password hashes. They
  don't hold Google tokens or who is signed in, so a restore never signs a removed device back in.
  **They aren't encrypted.** Keep copies (a USB stick, a shared drive) where only managers can get at them.

## Updates and packages

- Updates install only if signed with the app's update key (minisign, Ed25519). The private key
  is a GitHub Actions secret and in `.release-keys/` on the build machine, never in the repository.
- The Windows installers are not code-signed (no certificate), so SmartScreen warns on first
  install. Compare the download with `SHA256SUMS` from the release.
- The FTC Buyer's Guide forms are bundled with their SHA-256; a changed form from ftc.gov is used
  only after an administrator approves it.

## The audit trail

Sign-ins, failed sign-ins, every vehicle change (with before/after values), status and price
changes, publishing, documents, imports, exports, settings, users, Google connections, backups,
restores and updates are recorded with the user, time and device address. It can't be edited in
the app.

## Reporting a problem

Open a private security advisory on the GitHub repository.
