# Releasing

Installed apps (0.5.0 or later) look for updates in `latest.json` on the newest
GitHub release. A release without that file is never offered to them.

## The update key

Every update is signed with a private key. Apps accept only updates signed with
it, and only for the version they are offered.

- The private key is `~/.tauri/azure-blob-client.key` on the release computer. It
  has no password, so whoever has the file can sign updates. Never commit or
  share it.
- Keep a backup, for example in a password manager. If the key is lost, installed
  apps can't update themselves any more, and everyone has to install by hand.
- The matching public key is in `app/src-tauri/tauri.conf.json`. Changing it cuts
  off every app already installed.

This is not Apple or Windows code signing: it does not remove the warnings on a
first install.

## Steps

1. Set the new version in `Cargo.toml`, `app/package.json`, `app/package-lock.json`
   (twice at the top) and `app/src-tauri/tauri.conf.json`, and the build label in
   `app/src/lib/build.ts`. Merge to `main` and push the tag `v<version>`.
2. Build the installers and update packages, from `app`:

   ```sh
   # macOS, Apple silicon
   export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.tauri/azure-blob-client.key)"
   export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
   npm run tauri build -- --target aarch64-apple-darwin --config src-tauri/tauri.release.conf.json
   ```

   ```powershell
   # Windows, with a copy of the key
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$HOME\.tauri\azure-blob-client.key"
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
   npm run tauri build -- --config src-tauri/tauri.release.conf.json
   ```

   Built the Windows installers without the key? Sign them as they are, which keeps
   their checksums. This writes a `.sig` next to each file:

   ```powershell
   $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
   npx tauri signer sign -f "$HOME\.tauri\azure-blob-client.key" --app-version <version> "<installer>"
   ```

3. Write a few lines of plain text about what is new (`notes.txt`; the app shows
   them as they are), then make `latest.json` and the renamed packages:

   ```sh
   node scripts/update-manifest.mjs 0.6.0 notes.txt release \
     "target/aarch64-apple-darwin/release/bundle/macos/Azure Blob Client.app.tar.gz"
   ```

4. Create the GitHub release as a **draft**. Add the `.dmg`, everything in
   `release`, and the Windows installers if there are any. Publish it as the latest
   release only when all files are there.
5. Check that an app with the version before offers the update and installs it.

To add Windows to a release that already has a Mac version, run step 3 with the
Windows installers and `--from` the release's current `latest.json`, then replace
that file on the release. Until then Windows apps simply see no update.
