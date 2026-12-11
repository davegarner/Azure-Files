## Goal
Lightweight macOS + Windows Rust app to view/upload/download Azure Blob Storage across user-configured storage accounts (tray icon opens app window).
## Now
M0 complete. Next milestone M1 (tray + window shell polish).
## Next
1. M1: single-instance plugin (second launch focuses existing window); dedicated monochrome tray icon (macOS template image); remove unused template assets app/static/{svelte,tauri,vite}.svg; verify on macOS.
2. M2: account management UI + keychain (keyring 4.2); persist Entra refresh token via EntraCredential::refresh_token().
3. M3..M6 per docs/PLAN.md section 4.
## Constraints
(none stated yet)
## Decisions
DECISION: Explorer-style app (option A), no folder sync — user choice.
DECISION: Blob containers only, not Azure Files shares — user choice.
DECISION: Auth = Entra ID OR account key / connection string, per account — user choice.
DECISION: Tray icon that opens app window — user choice.
DECISION: Tauri 2.13.x stable + official azure_storage_blob 1.1 / azure_identity 1.0 — stable crates on crates.io 2026-12-10; Tauri 3 is alpha.
DECISION: Secrets in OS keychain via keyring 4.2; JSON config holds no secrets — security.
DECISION: Shared logic in crates/core with no Tauri dependency — reusable for CLI/sync later.
DECISION: Account key auth = custom SharedKeyPolicy in ClientOptions.per_try_policies (HMAC-SHA256, x-ms-date) — azure_storage_blob 1.1 BlobServiceClient::new only accepts Option<Arc<dyn TokenCredential>>; user per-try policies run last before transport (azure_core-1.1.0/src/http/pipeline.rs:30-34).
DECISION: Frontend = SvelteKit (svelte-ts template, adapter-static) — user approved Svelte.
DECISION: Closing main window hides to tray; Quit only from tray menu — tray-app convention.
DECISION: Entra auth = own auth-code + PKCE flow — azure_identity 1.0 has no interactive/device-code credential (src/ lists only cli, azd, client secret/cert/assertion, managed identity, workload identity, pipelines).
## Facts
Repo: d:\Repositories\Azure-Files, branch main.
Test account: jupiterfiles (container: jupiter-files). Connection string kept OUTSIDE repo in session scratchpad secrets/conn.txt (temporary; scratchpad may be cleared) — never commit it.
Entra app registration: client ID 99d8f16a-d866-4a02-9243-7e3a3224f9cb, tenant ID 2147b90d-3a6a-4790-a6dc-35668c9eb255 (public client, redirect http://localhost).
Spike code (not in repo): session scratchpad spike/src/main.rs; run with CONN_FILE=<path to conn string file> cargo run.
Run app (dev): cd app && npm run tauri dev. Core tests: cargo test -p azure-blob-core. Live smoke: CONN_FILE=<file> cargo run -p azure-blob-core --example list_containers.
Product name "Azure Blob Client", identifier com.azureblobclient.desktop, crates: azure-blob-core (crates/core), azure-blob-client (app/src-tauri). Tauri 2.13.0, tauri-plugin-opener 2.7.3.
Crate versions in use: azure_storage_blob 1.1.0, azure_core 1.1.0, azure_identity 1.0.0, hmac 0.13, sha2 0.11, base64 0.23, httpdate 1.0.
Node v26.14.0 / npm 12.2.2 installed. MSVC: VS 2022 Community (C:\Program Files\Microsoft Visual Studio\2022\Community).
Rust: rustc 1.100.1 / cargo 1.100.1 via rustup, in C:\Users\ukdavid\.cargo\bin. Git Bash needs: export PATH="/c/Users/ukdavid/.cargo/bin:$PATH" until shell restart.
## Done
docs/PLAN.md written — RESULT: scope, stack, architecture, milestones M0-M6, testing, build. Committed bb37c25.
Rust install — RESULT: `rustc --version` -> rustc 1.100.1 (20ddd0171 2026-11-25).
Shared Key spike — RESULT: list_containers via SharedKeyPolicy -> "SHARED KEY OK: 1 containers listed for account jupiterfiles". Only GET (empty body) tested.
Entra PKCE spike — RESULT: run 07:52:00Z 2026-12-11, redirect params [code, state, session_state], "TOKEN OK: expires_in=4404s refresh_token_present=true", "ENTRA OK: 1 containers listed for account jupiterfiles". Spike: scratchpad spike/src/bin/entra.rs, prompt=login, scope "https://storage.azure.com/user_impersonation offline_access", redirect http://localhost:<ephemeral port>, listener bound 127.0.0.1:0.
Core crate — RESULT: commit 6a08661; `cargo test -p azure-blob-core` -> 15 passed; example list_containers -> "OK: 1 containers".
M0 app shell — RESULT: Tauri 2.13 + SvelteKit (svelte-ts, adapter-static) in app/; svelte-check 0 errors; `cargo build --workspace` clean; user confirmed tray show/hide, conn-string list, Entra sign-in list, tray Quit all work (2026-12-11).
## Open items
- Entra app registration needed (public client, redirect http://localhost, scope https://storage.azure.com/user_impersonation) — SDK confirmed lacking interactive credential.
- SharedKeyPolicy untested for PUT with body (Content-Length/Content-Type signing) — test in M4 upload.
- User should rotate jupiterfiles account key after testing (key was pasted into chat).
- Apple Developer ID + Windows code-signing cert for M6.
- No macOS CI runner (user has no Mac to register, 2026-12-11): macOS job commented out in .github/workflows/ci.yml; macOS build/tray template icon UNVERIFIED until a Mac is available.
- Gitea (28.4.0) needs a Windows act_runner registered with label windows-latest for CI to run.
## Failed attempts
ATTEMPT 1 [L1]: Entra spike, prompt=select_account, code exchanged immediately after redirect (run 22:39:35-22:42:23Z, clocks in sync) -> "invalid_grant AADSTS70008: The provided authorization code or refresh token has expired due to inactivity" (Trace ID b643a79b-e2c1-4120-bede-7f2e9fba0400). Next: prompt=login + timestamp instrumentation.
ATTEMPT 2 [L1]: prompt=login (run 07:49:42-07:50:46Z 2026-12-11) -> redirect carried "error=access_denied" with empty error_description; no code issued. Different failure from ATTEMPT 1. Next: log all redirect params (error_subcode) + ask user what the browser showed.
RESOLVED: ATTEMPT 3 (same code + error-param logging, user completed sign-in) succeeded. ATTEMPT 2 = sign-in interrupted in browser (user report). ATTEMPT 1 root cause unconfirmed; keep prompt=login and surface Entra error text in UI.
