# Azure Blob Desktop Client — Implementation Plan

Cross-platform (macOS + Windows) tray app for browsing, uploading and downloading
Azure Blob Storage across user-configured storage accounts. Explorer-style
(no background folder sync, no placeholder files).

## 1. Scope

### In scope (v1)
- Tray / menu-bar icon; click opens main window. Closing window hides to tray.
- Configure multiple storage accounts. Per account choose auth:
  - **Microsoft Entra ID** (interactive browser sign-in, RBAC — needs
    `Storage Blob Data Reader/Contributor` role on the account).
  - **Account key** (account name + key).
  - **Connection string** (parsed into account name + key, or endpoint + SAS).
- Browse: accounts -> containers -> virtual folders (`/` delimiter) -> blobs.
  Paged listing, breadcrumb, size / modified / content-type / tier columns.
- Upload: file picker + drag-and-drop of files and folders. Chunked block upload.
- Download: single blob, multi-select, whole virtual folder. Choose destination.
- Delete, rename (copy + delete), create virtual folder, create/delete container.
- Transfer queue: progress, speed, cancel, retry; concurrent transfers with limit.
- Secrets stored in OS keychain only (macOS Keychain / Windows Credential Manager).

### Out of scope (v1)
- Two-way folder sync, Files On-Demand / placeholders.
- Azure Files shares, ADLS Gen2 hierarchical-namespace features, tables, queues.
- SAS generation / sharing links (candidate for v1.1).
- Soft-delete / versions / snapshots UI (v1.1).

## 2. Stack (versions checked on crates.io 2026-12-10)

| Concern | Choice | Version |
|---|---|---|
| App shell, window, tray | `tauri` (built-in `tray-icon` feature) | 2.13.x stable (avoid 3.0 alpha) |
| Blob API | `azure_storage_blob` (official SDK) | 1.1.0 |
| Entra auth | `azure_identity` + `azure_core` | 1.0.0 / 1.1.0 |
| Secret storage | `keyring` | 4.2.0 |
| Async runtime | `tokio` | (via Tauri) |
| Frontend | TypeScript + Svelte or React via Vite | TBD in M0 |
| Config file | `serde` + `serde_json`, `directories` crate for paths | — |

**Open risks to spike in M0 (unverified against SDK docs):**
1. Does `azure_storage_blob` 1.1 support Shared Key (account key) auth?
   Fallback: sign requests ourselves (HMAC-SHA256 Shared Key) via an `azure_core`
   pipeline policy, or derive a short-lived account SAS from the key locally.
2. Does `azure_identity` 1.0 ship an interactive-browser credential?
   Fallback: own OAuth 2.0 auth-code + PKCE flow (system browser + loopback
   redirect on `127.0.0.1`), wrap token in a `TokenCredential` impl, store
   refresh token in keychain. Needs an Entra app registration (public client,
   scope `https://storage.azure.com/user_impersonation`).

## 3. Architecture

```
Azure-Files/
├─ Cargo.toml            (workspace)
├─ crates/
│  └─ core/              pure Rust, no Tauri dependency, unit-testable
│     ├─ accounts.rs     account config model, load/save JSON
│     ├─ secrets.rs      keyring wrapper
│     ├─ auth.rs         Entra / SharedKey / connection-string credentials
│     ├─ blob.rs         list / upload / download / delete / rename
│     └─ transfers.rs    queue, concurrency, progress events, cancel
├─ app/
│  ├─ src-tauri/         Tauri shell: tray, window, commands -> core
│  └─ src/               web UI (TS)
└─ .github/workflows/    build + package for macOS and Windows
```

- UI talks to Rust only via Tauri `invoke` commands; progress pushed back via
  Tauri events (`transfer://progress`).
- `core` owns all Azure calls so a CLI or sync daemon can reuse it later.
- One `BlobServiceClient` per account, cached; rebuilt on credential change.

### Config & secrets
- Config file: `<OS config dir>/AzureBlobClient/accounts.json` — holds
  `id`, `display_name`, `account_name`, `endpoint`, `auth_type` only.
- Secrets in keychain under service `AzureBlobClient`, key = account `id`:
  account key / connection string / Entra refresh token.
- Never log secrets; redact connection strings in errors.

### Transfers
- Upload: split into blocks (default 8 MiB), `Put Block` in parallel
  (default 4 per file), then `Put Block List`. Small files (< 8 MiB) single put.
- Download: ranged GETs in parallel, write to `<name>.part`, rename on success.
- Global concurrency cap (default 4 files). Cancel via cancellation token.
- Retry transient errors (429/5xx/timeouts) with exponential backoff.
- Verify: compare Content-MD5 when present.

## 4. Milestones

| # | Milestone | Exit check |
|---|---|---|
| M0 | Toolchain + spikes: install Rust (rustup), scaffold workspace + Tauri app, resolve risks 1 & 2 above with throwaway code against a test account | `cargo build` passes; spike lists containers via key AND via Entra |
| M1 | Tray + window shell: tray icon, menu (Open / Quit), hide-on-close, single instance | App runs on Windows and macOS; tray opens window |
| M2 | Account management: add/edit/remove, test connection, keychain storage | Account persists across restart; secret absent from JSON file |
| M3 | Browser: containers, virtual folders, paging, breadcrumbs, refresh | Browse container with >5,000 blobs smoothly |
| M4 | Transfers: upload/download queue, drag-and-drop, progress, cancel, retry | 2 GB upload + download round-trip, MD5 match |
| M5 | File ops: delete, rename, new folder, container create/delete, confirmations | Integration tests against Azurite pass |
| M6 | Packaging: icons, signing, installers, GitHub Actions matrix | Signed `.msi`/`.exe` and notarized `.dmg` from CI |

## 5. Testing
- Unit tests in `core` (config, connection-string parsing, block splitting).
- Integration tests against **Azurite** (local storage emulator, supports
  account-key auth) for blob ops and transfers.
- Manual test matrix: Entra auth on a real account (Azurite has no Entra).

## 6. Build & distribution
- CI: GitHub Actions matrix `windows-latest`, `macos-latest` (universal binary:
  `aarch64` + `x86_64`).
- Windows: MSI or NSIS installer via Tauri bundler; Authenticode signing
  (optional, avoids SmartScreen warning).
- macOS: `.dmg`; requires Apple Developer ID cert + notarization to avoid
  Gatekeeper block.
- Auto-update: Tauri updater plugin (v1.1).

## 7. Prerequisites for the developer machine
- Rust via rustup (stable), Node.js (present: v26.14.0).
- Windows: MSVC build tools + WebView2 (bundled with Windows 11 / Server 2025).
- macOS: Xcode command-line tools.
- An Azure storage account for testing + Entra app registration (M0).
