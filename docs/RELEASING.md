# Releasing

## One-time setup (repository owner)

1. The update signing key is in `.release-keys/updater.key` (gitignored; back it up somewhere
   safe — without it, installed copies can never be updated again). Its public half is in
   `src-tauri/tauri.conf.json`.
2. Add repository secrets:
   ```sh
   gh secret set TAURI_SIGNING_PRIVATE_KEY < .release-keys/updater.key
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --body ""
   # optional, see GOOGLE_SETUP.md
   gh secret set SAC_GOOGLE_CLIENT_ID --body "…apps.googleusercontent.com"
   gh secret set SAC_GOOGLE_CLIENT_SECRET --body "…"
   ```

## Each release

```sh
node scripts/bump-version.mjs 0.2.0      # package.json, tauri.conf.json, Cargo.toml
cargo check                              # refreshes Cargo.lock
# add a "## [0.2.0] - date" section to CHANGELOG.md (it becomes the release notes)
git commit -am "Release 0.2.0" && git tag v0.2.0 && git push origin main v0.2.0
```

The **Release** workflow then, on Windows and Ubuntu (x86_64):

1. checks the tag matches every version and the updater points at this repository;
2. runs the tests, builds and signs NSIS, MSI, RPM and AppImage;
3. installs every package (the RPM in a Fedora container), runs the installed program's
   `--self-test` (database, both Buyer's Guide forms, the built-in web app, OCR models) and
   uninstalls it (`scripts/package-smoke.py`);
4. verifies every signature, writes `latest.json` (updater targets `windows-x86_64-nsis`,
   `windows-x86_64-msi`, `linux-x86_64-rpm`, `linux-x86_64-appimage`, plus `windows-x86_64` /
   `linux-x86_64` fallbacks) and `SHA256SUMS`, and publishes the GitHub Release.

Run the workflow by hand (Actions → Release → Run workflow) to rehearse without publishing.
Pre-release tags (`v0.2.0-rc.1`) publish as pre-releases; the MSI gets the numeric part as its
version, because Windows Installer only accepts numbers.

## Local package build (Linux)

```sh
TAURI_SIGNING_PRIVATE_KEY="$(cat .release-keys/updater.key)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" npx tauri build
python3 scripts/package-smoke.py target/release/bundle     # needs Docker or Podman for the RPM
```
