# Installing

## Which file

From the [latest release](https://github.com/fleetwoodjohnr/sac-car-inventory/releases/latest):

| Computer | File | Notes |
| --- | --- | --- |
| Windows 10/11, one user | `…_x64-setup.exe` | Installs for the signed-in user; no administrator needed |
| Windows 10/11, all users | `…_x64_en-US.msi` | Installs for everyone; asks for an administrator |
| Fedora | `…x86_64.rpm` | `sudo dnf install ./file.rpm` |
| Other Linux | `…amd64.AppImage` | `chmod +x` it, then run it |

Check a download with `SHA256SUMS` from the same release (`sha256sum -c SHA256SUMS --ignore-missing`).

**Windows will warn you.** The installers aren't signed with a code-signing certificate, so
SmartScreen says "Windows protected your PC". Choose **More info → Run anyway**. Updates the app
installs itself are signed with the app's own update key and are checked before installing.

## First run

The first window asks you to create the administrator account (only possible on this computer),
then walks through dealership details, phones and Google. Everything except the administrator can
be skipped and done later in Settings (the website options are in Settings → Website).

## Phones and tablets

1. Settings → Phones & network → turn on **Let phones and other computers … use the app**.
2. Scan the QR code with the phone (on the dealership Wi-Fi), or type
   **`http://sac-car-inventory.local`**, and sign in with your own username and password. Bookmark
   it or add it to the home screen. The computer's IP address is shown too, for the rare phone or
   Wi-Fi network that can't use `.local` names.

The same app is at two addresses:

| | `http://sac-car-inventory.local` | `https://sac-car-inventory.local` |
| --- | --- | --- |
| Set up on each phone | Nothing | Install this computer's certificate once |
| Passwords and inventory on the Wi-Fi | **Not encrypted**: someone else on the same network could read them | Encrypted |
| Scanning a VIN | From a photo | Live camera, or from a photo |

Use https where you can, above all for managers and on Wi-Fi that customers share. Signing in to one
address doesn't sign you in to the other.

**To set up https on a phone:** open `http://sac-car-inventory.local/phone-setup` (linked from the sign-in
page), which has the steps for iPhone, Android and Windows. Check that the certificate's SHA-256
fingerprint on the phone matches the one in Settings → Phones & network on the computer, then use the https
address. Without the certificate, a phone shows a "not private" warning each time. You can continue past
it, but then the phone can't tell this computer from someone imitating it.

Only devices on private networks (192.168.x.x, 10.x.x.x, 172.16–31.x.x) can connect.

### Firewall

- **Windows:** the first time the network server starts, Windows asks whether to allow the app.
  Choose **Private networks**. If you clicked Cancel: Windows Security → Firewall & network
  protection → Allow an app through firewall → tick Surratt Auto Inventory Manager for Private.
  Windows needs nothing else. If another program already uses port 80 (IIS, another web server),
  the app uses 8080 (or 8443 for 443) instead and says so on the Phones & network page.
- **Fedora:** installing the RPM does this for you. It lets programs use the standard web ports
  (a `net.ipv4.ip_unprivileged_port_start = 80` setting in `/etc/sysctl.d/60-sac-inventory.conf`;
  Fedora otherwise keeps ports below 1024 for root) and opens 80/tcp, 443/tcp and mDNS (5353/udp)
  in firewalld. Uninstalling undoes both. With the AppImage, or if phones still can't connect,
  press Settings → Phones & network → **Allow phones to connect** once (asks for your password).
  Until then the app uses ports 8080 and 8443 and the addresses show them.

## Running in the background

Settings → Application: start at sign-in, start minimized, and keep running in the tray when the
window closes. Phones and sync only work while the app runs.

## Where the data is

| | Windows | Fedora |
| --- | --- | --- |
| Database, photos, documents, backups | `%APPDATA%\com.surrattauto.inventory` | `~/.local/share/com.surrattauto.inventory` |

Google sign-in is stored in Windows Credential Manager / the GNOME keyring, not in that folder.
When the app starts with an empty data folder it forgets any Google sign-in left there by an
earlier install.

## Starting over

Settings → Application → **Erase everything…** (administrators, on the dealership computer only)
deletes every vehicle, photo, document, user, setting and backup, forgets the Google sign-in and
restarts into setup. The website sheet and Drive files stay in Google. Download a backup first
(Backups → Back up now → Download) if you might want any of it.

## Moving to a new computer

1. On the old computer: Backups → **Back up now**, then **Download** the newest file.
2. Install the app on the new computer and create a temporary administrator.
3. Backups → **Restore from a file…** and choose the backup. Everything comes back: vehicles,
   photos, documents, users and settings. Sign in with your old account.
4. Settings → Google → sign in again (sign-ins aren't kept in backups).
5. Turn the old computer's app off, so only one copy updates the website.

## Uninstalling

Windows: Settings → Apps. **Delete the application data** is ticked, so the next install starts
fresh; untick it to keep the inventory. Updates installed from inside the app never remove data.

Fedora: `sudo dnf remove surratt-auto-inventory-manager` (it also closes the app if it's still
in the tray). Installing it again starts fresh and forgets the old Google sign-in, but keeps the
earlier data as a `before-reinstall-….zip` in Backups: restore it there to get everything back.
To update instead, use Settings → Updates, or install the newer RPM over the installed one without
removing it (`sudo dnf install ./…x86_64.rpm`): that keeps everything. The AppImage keeps its
data; use **Erase everything…** (above) to start over.
