## Goal
Lightweight macOS + Windows Rust app to view/upload/download Azure Blob Storage across user-configured storage accounts (tray icon opens app window).
## Now
v0.1.0 released on Gitea (Mac dmg + Windows msi/setup.exe). v0.1.4 released on Gitea 2026-12-21 (release id 244, tag v0.1.4, Mac universal dmg only, SHA-256 d9210915…57e9); Windows installers not built for it. v0.1.1 = folder size/count/latest-modified + summary line at top of listing (user confirmed UI 2026-12-11). Remaining: Mac CI runner, optional auto-update, code signing (deferred).
M7a committed d751e9e, user confirmed on Mac "works brilliant" (2026-12-20). M7b committed c3f2108, user confirmed "works great" (2026-12-20). M7c committed b82775b, user confirmed on Mac "works great" (2026-12-20): watch.rs polls opened files every 2s -> "opened-file-changed" -> SaveBackDialog (conflict check vs blob last-modified); Space = Quick Look (mac); drag files out via `drag` 2.2.0 crate (cached files only; others download first).
M8 multi-pane workspace committed 0a83b99 (+ fix 692a5f4); Finder-drop-on-Retina fix 2ff002c, user confirmed (2026-12-21). Top button bar (CommandBar.svelte + commands.ts; panes report commands() with the same rules as the context menu; per-pane action buttons moved into the bar) committed as v0.1.4 / build label M8.004 (app/src/lib/build.ts, shown in footer), awaiting user test. User asked: bump version and build label on each build.
## Next
0. Next ideas agreed (2026-12-20): 1 search/filter, 2 sort/columns, 3 drag onto folders + cross-account paste, 4 edit properties/metadata/tier, 5 SAS share links, 6 versions/snapshots, 7 thumbnails/preview pane, PLUS multi-pane Commander-style workspace (2+ panes, each own account/container, drag between). 8 folder sync PARKED ("we will park 8 for the moment, that might come later"). Proposed order: M8 panes, M9 sort/filter, M10 properties+tiers+versions, M11 SAS + cross-account, M12 thumbnails/preview.
1. User: register Gitea Windows runner per docs/CI-RUNNER.md (label windows-latest:host).
2. v0.1.1: Mac build (on the Mac) + Gitea release if user wants one.
3. Later: Mac CI runner; code signing when a cert exists; optional auto-update.
## Constraints
- Transfer name conflicts: "yes, please ask and give the option to apply to all" (2026-12-11) — prompt Overwrite/Skip per conflict with "Apply to all".
## Decisions
DECISION: Explorer-style app (option A), no folder sync — user choice.
DECISION: Blob containers only, not Azure Files shares — user choice.
DECISION: Auth = Entra ID OR account key / connection string, per account — user choice.
DECISION: Tray icon that opens app window — user choice.
DECISION: Tauri 2.13.x stable + official azure_storage_blob 1.1 / azure_identity 1.0 — stable crates on crates.io 2026-12-10; Tauri 3 is alpha.
DECISION: Secrets in OS keychain via keyring 4.2; JSON config holds no secrets — security.
DECISION: Shared logic in crates/core with no Tauri dependency — reusable for CLI/sync later.
DECISION: Account key auth = custom SharedKeyPolicy in ClientOptions.per_try_policies (HMAC-SHA256, x-ms-date) — azure_storage_blob 1.1 BlobServiceClient::new only accepts Option<Arc<dyn TokenCredential>>; user per-try policies run last before transport (azure_core-1.1.0/src/http/pipeline.rs:30-34).
DECISION: Keychain via keyring-core 1.1 + windows-native-keyring-store 1.1 / apple-native-keyring-store 1.0 (keychain feature) — keyring 4.x split into core + per-platform stores.
DECISION: Secrets chunked (1000 chars/entry, count entry written last) — Windows CRED_MAX_CREDENTIAL_BLOB_SIZE 2560 bytes UTF-16.
DECISION: Accounts saved only after a successful container listing — never persist unusable credentials.
DECISION: Hierarchical listing via own List Blobs REST call (delimiter=/) on an azure_core Pipeline with same auth policies, inside AccountClient (crates/core/src/client.rs) — azure_storage_blob 1.1.0-beta.2 removed list_blobs_hierarchical; flat listing too slow for big containers. x-ms-version pinned to SDK's 2026-04-06.
DECISION: Own transfer loop (stage_block/commit_block_list; SDK download consumed as stream) — SDK upload/download are whole-buffer with no progress callback.
DECISION: Conflicts resolved in UI before queueing (plan_* commands report exists) — per user constraint.
DECISION: Delete = account soft-delete setting + "Show deleted"/Restore view; "Delete permanently" only where Azure allows (AllowPermanentDelete; purges soft-deleted versions/snapshots), otherwise disabled with reason — user chose (2026-12-11) after Azure doc showed base soft-deleted blobs cannot be purged before retention ends.
DECISION: Native HNS (ADLS Gen2) support — detect per account (get_account_info is_hierarchical_namespace_enabled); on HNS use DFS Path API for folder rename (atomic), recursive delete, real directory create; flat accounts keep copy+delete and .keep — user chose (2026-12-11) after folder rename left empty source dir on jupiterfiles (hns=true, dir blobs carry hdi_isfolder=true).
DECISION: Installers unsigned "for the moment" (user, 2026-12-11) — SmartScreen warning expected; revisit when a code-signing cert exists.
DECISION: Frontend = SvelteKit (svelte-ts template, adapter-static) — user approved Svelte.
DECISION: Closing main window hides to tray; Quit only from tray menu — tray-app convention.
DECISION: Open = download to cache then tauri_plugin_opener::open_path in Rust (job flag open_after); cache reused when size matches and file mtime >= blob last-modified. Cache root = app_cache_dir/"Open Files", or <user folder>/"Azure Blob Client" so Clear cache never deletes user files. settings.json in app config dir — user asked for configurable cache folder (2026-12-20).
DECISION: Context menu = native Tauri Menu.popup (JS @tauri-apps/api/menu, core:menu:default already granted); shortcuts handled in BlobBrowser onKeydown, menu accelerators are display hints.
DECISION (M8, user 2026-12-20): plain drag = in-app copy/move (panes, folders, breadcrumbs); Option/Alt-drag = out to Finder/Explorer. Drop action = Finder rule (same container move, different container copy; Option/Alt forces copy, Cmd/Shift forces move; cursor shows). Layout = presets up to 4 (1, 2 side-by-side, 3 columns, 2x2), each pane own account+container, restored on restart.
DECISION: Save-back = poll opened cache files (2s, report when stable across 2 polls), ask before upload, check blob last-modified for remote change; cache freshness = file mtime >= blob last-modified (size ignored so local edits are never downloaded over) — avoids a file-watcher dependency.
DECISION: Drag-out via `drag` 2.2.0 crate (CrabNebula, the lib under tauri-plugin-drag) called from own command on main thread — HTML5 DnD can't hand real files to Finder/Explorer; files must exist, so uncached files download first.
DECISION: Entra auth = own auth-code + PKCE flow — azure_identity 1.0 has no interactive/device-code credential (src/ lists only cli, azd, client secret/cert/assertion, managed identity, workload identity, pipelines).
## Facts
Mac dev machine: repo /Users/david/Repo/Azure-Files; Rust in ~/.cargo (new shells pick it up; else `source ~/.cargo/env`); Node v24.16.0 in ~/.local/node. Dev: cd app && npm run tauri dev. Release: npm run tauri build -- --target universal-apple-darwin -> target/universal-apple-darwin/release/bundle/{macos,dmg}/. macOS config dir: ~/Library/Application Support/com.azureblobclient.desktop/. Unsigned/ad-hoc app: on other Macs, Gatekeeper blocks it on first open (right-click > Open, or `xattr -dr com.apple.quarantine`).
Repo: d:\Repositories\Azure-Files, branch main.
Test account: jupiterfiles (container: jupiter-files). Connection string kept OUTSIDE repo in session scratchpad secrets/conn.txt (temporary; scratchpad may be cleared) — never commit it.
Entra app registration: client ID 99d8f16a-d866-4a02-9243-7e3a3224f9cb, tenant ID 2147b90d-3a6a-4790-a6dc-35668c9eb255 (public client, redirect http://localhost).
Spike code (not in repo): session scratchpad spike/src/main.rs; run with CONN_FILE=<path to conn string file> cargo run.
Svelte 5 gotcha: a prop passed as `x={obj.field}` compiles to a getter over `obj`, so an $effect reading the prop re-runs whenever `obj` is replaced even if `field` is unchanged; read a `$derived(prop)` in effects instead (M8 folder-open bug, proven in scratchpad harness/ jsdom test).
Git Bash gotcha: Windows tools need doubled slashes for switches (cmdkey //list), else MSYS rewrites /list as a path.
jupiterfiles is HNS (ADLS Gen2): is_hierarchical_namespace_enabled=true; directory blobs carry metadata hdi_isfolder=true; recursive DFS delete lists only the dir blob as deleted; blob undelete of it restores the tree.
Azurite tests: tool installed in scratchpad azurite-tool/ (npm i azurite); run azurite-blob --skipApiVersionCheck --blobPort 10000, then cargo test -p azure-blob-core --test azurite -- --ignored --test-threads=1.
Diagnostics examples: list_flat, account_info, hns_probe, delete_probe, roundtrip (all take CONN_FILE).
Real keychain test: cargo test -p azure-blob-core --test real_keychain -- --ignored.
Dev-run gotcha: a previous `npm run tauri dev` can leave Vite on port 1420 + old app (single-instance blocks new one). Before relaunch: netstat -ano | grep ':1420 ' and tasklist | grep azure-blob-client; stop only processes this session started.
Run app (dev): cd app && npm run tauri dev. Core tests: cargo test -p azure-blob-core. Live smoke: CONN_FILE=<file> cargo run -p azure-blob-core --example list_containers.
Product name "Azure Blob Client", identifier com.azureblobclient.desktop, crates: azure-blob-core (crates/core), azure-blob-client (app/src-tauri). Tauri 2.13.0, tauri-plugin-opener 2.7.3.
Crate versions in use: azure_storage_blob 1.1.0, azure_core 1.1.0, azure_identity 1.0.0, hmac 0.13, sha2 0.11, base64 0.23, httpdate 1.0.
Node v26.14.0 / npm 12.2.2 installed. MSVC: VS 2022 Community (C:\Program Files\Microsoft Visual Studio\2022\Community).
Rust: rustc 1.100.1 / cargo 1.100.1 via rustup, in C:\Users\ukdavid\.cargo\bin. Git Bash needs: export PATH="/c/Users/ukdavid/.cargo/bin:$PATH" until shell restart.
## Done
v0.1.1 folder stats — RESULT: core folder_stats (recursive flat list, max 20 pages x 5000, truncated flag) + Tauri folder_stats command; UI fills folder Size/Modified/'Folder · N files' 4 at a time, summary line moved above table; core tests 38 passed; svelte-check 0/0; user confirmed (2026-12-11).
v0.1.0 Gitea release — RESULT: release id 243 assets dmg + x64-setup.exe + x64_en-US.msi, notes updated with SHA-256 (2026-12-11). Gitea API needs a token (basic auth refused: WebAuthn enrolled).
macOS build — RESULT: rustup 1.100.1 + aarch64/x86_64-apple-darwin targets on the Mac (arm64, macOS 27.2.1); core tests 37 passed; real_keychain test passed (apple-native-keyring-store); svelte-check 0 errors; `npm run tauri build -- --target universal-apple-darwin` -> .app 18.56 MiB + universal .dmg 8.34 MiB (lipo: x86_64 arm64, ad-hoc signed); app launched and stayed running. Added RunEvent::Reopen handler so a Dock click shows the hidden window.
docs/PLAN.md written — RESULT: scope, stack, architecture, milestones M0-M6, testing, build. Committed bb37c25.
Rust install — RESULT: `rustc --version` -> rustc 1.100.1 (20ddd0171 2026-11-25).
Shared Key spike — RESULT: list_containers via SharedKeyPolicy -> "SHARED KEY OK: 1 containers listed for account jupiterfiles". Only GET (empty body) tested.
Entra PKCE spike — RESULT: run 07:52:00Z 2026-12-11, redirect params [code, state, session_state], "TOKEN OK: expires_in=4404s refresh_token_present=true", "ENTRA OK: 1 containers listed for account jupiterfiles". Spike: scratchpad spike/src/bin/entra.rs, prompt=login, scope "https://storage.azure.com/user_impersonation offline_access", redirect http://localhost:<ephemeral port>, listener bound 127.0.0.1:0.
Core crate — RESULT: commit 6a08661; `cargo test -p azure-blob-core` -> 15 passed; example list_containers -> "OK: 1 containers".
M0 app shell — RESULT: Tauri 2.13 + SvelteKit (svelte-ts, adapter-static) in app/; svelte-check 0 errors; `cargo build --workspace` clean; user confirmed tray show/hide, conn-string list, Entra sign-in list, tray Quit all work (2026-12-11).
M1 — RESULT: commit 6072a58. Single instance verified (2nd launch exit=0 after 1s, 1 process remains). `npm run tauri build` -> MSI 3.66 MiB + NSIS setup.exe 2.66 MiB in target/release/bundle/.
M2 — RESULT: accounts.json (no secrets) at %APPDATA%\com.azureblobclient.desktop\accounts.json; secrets in Credential Manager targets "<id>:<kind>[#n].AzureBlobClient", chunked at 1000 chars (Entra refresh token needed 2 chunks); core tests 22 passed + real keychain test 1 passed; user confirmed both account types add, persist across restart, Entra lists without re-sign-in (2026-12-11).
M3 — RESULT: hierarchical listing via own REST call (crates/core/src/listing.rs list_folder, quick-xml) through AccountClient's azure_core Pipeline; live: jupiter-files root -> 5 folders; core tests 27 passed; user confirmed browsing works (2026-12-11).
M4 — RESULT: core/transfers.rs (block upload 8 MiB x4, streamed download via .part, path confinement + Windows device-name guard); live roundtrip 20 MB + 12 KB "ROUNDTRIP OK" sha256 match (closes SharedKey PUT open item); app TransferManager (4 concurrent, transfer-update events); conflict prompt Overwrite/Skip/Apply-to-all; user confirmed all 6 checks (2026-12-11).
M5a — RESULT: core/ops.rs (delete_policy, delete/undelete/purge, bulk x8), list include=deleted; live probe on jupiterfiles: soft delete ON 7 days, allow_permanent_delete false; delete->listed deleted (6 days left)->restore->live OK; user confirmed UI (2026-12-11). Probe leaves soft-deleted test blobs in jupiter-files/_selftest/ (auto-purged after 7 days).
M5b — RESULT: rename (flat: copy+wait+delete; HNS: atomic DFS rename), new folder (flat .keep; HNS real dir), container create/delete; fixed path-style endpoint double-slash (Azurite 400); Azurite tests 3 passed; HNS probe (examples/hns_probe.rs) all paths OK incl. delete->restore of whole dir tree; unit tests 37 passed; user confirmed (2026-12-11).
M6 — RESULT: app icon (app/app-icon.png -> `npx tauri icon`), version footer, docs/CI-RUNNER.md; `npm run tauri build` -> MSI 4.62 MiB + NSIS 3.32 MiB, icon verified in exe; user installed and confirmed (2026-12-11).
## Open items
- Entra app registration needed (public client, redirect http://localhost, scope https://storage.azure.com/user_impersonation) — SDK confirmed lacking interactive credential.
- User should rotate jupiterfiles account key after testing (key was pasted into chat).
- Apple Developer ID + Windows code-signing cert for M6.
- PARKED (user decision 2026-12-11): Mac runner. User has a Mac (used as RDP client). Setup steps when resumed: xcode-select --install; rustup + targets aarch64/x86_64-apple-darwin; Node LTS; gitea-runner v6.2.0 (renamed from act_runner; https://gitea.com/gitea/runner/releases) `register --no-interactive --instance https://gitea.uk.local:3001 --token "<repo runner token>" --name mac-runner --labels macos-latest:host` then `daemon`; then uncomment macOS job in .github/workflows/ci.yml. macOS local build verified 2026-12-11; tray template icon still needs a visual check by the user.
- Gitea (28.4.0) needs a Windows act_runner registered with label windows-latest for CI to run.
## Failed attempts
ATTEMPT 1 [L1]: Entra spike, prompt=select_account, code exchanged immediately after redirect (run 22:39:35-22:42:23Z, clocks in sync) -> "invalid_grant AADSTS70008: The provided authorization code or refresh token has expired due to inactivity" (Trace ID b643a79b-e2c1-4120-bede-7f2e9fba0400). Next: prompt=login + timestamp instrumentation.
ATTEMPT 2 [L1]: prompt=login (run 07:49:42-07:50:46Z 2026-12-11) -> redirect carried "error=access_denied" with empty error_description; no code issued. Different failure from ATTEMPT 1. Next: log all redirect params (error_subcode) + ask user what the browser showed.
RESOLVED: ATTEMPT 3 (same code + error-param logging, user completed sign-in) succeeded. ATTEMPT 2 = sign-in interrupted in browser (user report). ATTEMPT 1 root cause unconfirmed; keep prompt=login and surface Entra error text in UI.
