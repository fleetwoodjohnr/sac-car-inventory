# Connecting Google

The app puts photos, Buyer's Guides and backups in Google Drive, and writes the website's
inventory to a Google Sheet. It signs in with the dealership's Google account and asks only for
**"See, edit, create and delete only the specific Google Drive files you use with this app"**
(`drive.file`). It can't see any other file in the account — including sheets it didn't create.

You need a Google Cloud "OAuth client" once. It's free. The app's Settings → Google page (and
the setup wizard) has a link for each step below.

## 1. Create the client (about 5 minutes)

Sign in to Google Cloud with the dealership's Google account, then:

1. [Create a project](https://console.cloud.google.com/projectcreate) (e.g. "Surratt Inventory").
2. [Turn on Google Drive and Google Sheets](https://console.cloud.google.com/flows/enableapi?apiid=drive.googleapis.com,sheets.googleapis.com):
   pick the project, Next, Enable. (Or APIs & Services → Library → enable each one.)
3. [Google Auth Platform](https://console.cloud.google.com/auth/overview) → **Get started**: app
   name "Surratt Inventory", your email, Audience **External** (**Internal** if the dealership
   uses Google Workspace with its own domain), contact email, agree, Create. Don't add a logo
   (a logo makes Google ask for brand verification).
4. [Audience](https://console.cloud.google.com/auth/audience) → **Publish app** → Confirm, so the
   status is "In production". **Skipping this is what causes "Access blocked: … has not completed
   the Google verification process" (Error 403: access_denied).** The app only asks for
   non-sensitive permissions (`drive.file`, your email), so publishing needs no Google review.
   (Internal apps don't have this step.)
5. [Create a client](https://console.cloud.google.com/auth/clients/create): type **Desktop app**,
   any name, Create, **Download JSON**.

## 2. Connect the app (on the dealership computer)

Settings → Google (or the setup wizard):

1. **Google Cloud sign-in app**: **Choose the downloaded file** (or paste its contents).
2. **Sign in with Google**: your browser opens Google's page. Approve. Right after, the app makes
   everything it needs, and the browser page says what it made:
   - the Drive folder `Surratt Auto Inventory/` with `Vehicles/`, `Backups/` and
     `Archived Vehicles/` inside. Each vehicle gets its own folder with `Photos/Original`
     (private), `Photos/Website` (shared "anyone with the link", so the website can show them),
     `Documents/Buyers Guide` and `VIN Information`;
   - the website sheet "Surratt Auto Inventory (website)", tab "Inventory", with the website's
     columns (the same as [templates/inventory-template.csv](../templates/inventory-template.csv);
     see [BOLT_ON.md](BOLT_ON.md)), one tab with every detail of each listed car;
   - after the first sync, a private spreadsheet "Surratt Auto Inventory (NHTSA)" in the same
     folder with recalls, safety ratings and VIN decode values for every vehicle (not shared, not
     read by the website).
   Signing in again later doesn't make second copies, and neither does setting the app up again
   (Erase everything, a reinstall, a restore on another computer): it finds the folder and sheet
   it made before and uses them. Google lets the app see only files made through the **same
   Google Cloud project's** sign-in client, so keep using the same client file; a client from a
   different project can't see the old folder and makes a new one. After an Erase, the old sheet
   rows and vehicle folders are still there: delete them in Google if those cars are gone.
   **Don't trash the folder in use** (step 3 links it). If it or its sheet ends up in the Drive
   trash, the app moves to another "Surratt Auto Inventory" folder it made (or makes a new one),
   sends everything there and says so in Settings → Google; the website then needs pointing at
   that sheet.
3. **Test** (Drive folders, sheet) writes and reads without changing any vehicle row. **Create
   folders** / **Check folders** / **Create sheet** are there in case step 2 couldn't finish (for
   example, an API wasn't turned on yet); they too reuse what exists. The folder name in Settings
   → Google opens the folder the app uses.
4. **Preview next sync** shows exactly what would be written, before anything is.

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
| "Access blocked: … has not completed the Google verification process" (Error 403: access_denied) | The sign-in app is still in Testing. [Audience](https://console.cloud.google.com/auth/audience) → **Publish app** (step 1.4), then sign in again. Adding the account under Test users also works, but Testing sign-ins expire every 7 days. |
| "Turn this API on for your Google Cloud project" | Step 1.2 was skipped for Drive or Sheets. Turn it on, wait a minute, then press Create folders / Create sheet in Settings → Google. |
| Photos stay "Uploading" | Synchronization shows why. Usually no internet; it retries by itself. |
| Sheet errors after someone edited it | Don't rename the VIN column or the tab. Settings → Google → Columns, then Synchronization → Resync everything. |
