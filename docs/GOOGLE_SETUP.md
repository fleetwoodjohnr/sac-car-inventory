# Connecting Google

The app puts photos, Buyer's Guides and backups in Google Drive, and writes the website's
inventory to a Google Sheet. It signs in with the dealership's Google account and asks only for
**"See, edit, create and delete only the specific Google Drive files you use with this app"**
(`drive.file`). It can't see any other file in the account — including sheets it didn't create.

You need a Google Cloud "OAuth client" once. It's free.

## 1. Create the client (about 10 minutes)

1. Sign in to <https://console.cloud.google.com> with the dealership's Google account and
   **create a project** (any name, e.g. "Surratt Inventory").
2. **APIs & Services → Library**: enable **Google Drive API** and **Google Sheets API**.
3. **Google Auth Platform → Branding**: app name "Surratt Auto Inventory Manager", your email as
   support and developer contact. Save.
4. **Audience**:
   - Google Workspace account (your own domain): choose **Internal**. Done.
   - Regular Gmail account: choose **External**, then press **Publish app** (status "In
     production"). In "Testing" Google signs the app out every 7 days. Google may show an
     "unverified app" screen at sign-in; choose Advanced → Go to Surratt Auto Inventory Manager.
     Verification isn't needed for an app only the dealership uses.
5. **Clients → Create client**: type **Desktop app**, any name. **Download JSON**.

## 2. Connect the app (on the dealership computer)

Settings → Google (or the setup wizard):

1. **Google Cloud sign-in app**: paste the whole downloaded JSON and Save.
2. **Sign in with Google**: your browser opens Google's page. Approve. The browser says "Google
   connected"; the app updates by itself.
3. **Drive folders**: Create folders. You get `Surratt Auto Inventory/` with `Vehicles/`,
   `Backups/` and `Archive/` inside. Each vehicle gets its own folder with `Photos/Original`
   (private), `Photos/Website` (shared "anyone with the link", so the website can show them),
   `Documents/Buyers Guide` and `VIN Information`.
4. **Website inventory sheet**: Create sheet. It has the website's columns
   (see [BOLT_ON.md](BOLT_ON.md)). **Test** writes and reads it without changing any vehicle row.
5. **Preview next sync** shows exactly what would be written, before anything is.

Both steps 1 and 2 only work on the dealership computer itself (the sign-in answer comes back to
`127.0.0.1`). Google tokens never leave that computer and are never sent to phones.

## Building the client into the app (optional)

A release built with the repository secrets `SAC_GOOGLE_CLIENT_ID` and `SAC_GOOGLE_CLIENT_SECRET`
skips step 1. A desktop client's "secret" isn't secret (Google says so); the protection is the
sign-in itself, PKCE, and the narrow `drive.file` scope.

## Disconnecting

Settings → Google → Disconnect revokes the app's access at Google. Nothing in Drive is deleted;
the website keeps showing the last synced inventory. Sync waits until you sign in again.

## If something goes wrong

| Message | What to do |
| --- | --- |
| "Google isn't connected" | Sign in again (Settings → Google). A revoked or expired sign-in shows this. |
| "access_denied" / "app is blocked" | The consent screen is in Testing and you aren't a test user, or Internal on a Gmail account. Recheck step 1.4. |
| Photos stay "Uploading" | Synchronization shows why. Usually no internet; it retries by itself. |
| Sheet errors after someone edited it | Don't rename the VIN column or the tab. Settings → Google → Columns, then Synchronization → Resync everything. |
