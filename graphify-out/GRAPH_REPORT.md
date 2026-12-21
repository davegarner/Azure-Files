# Graph Report - Azure-Files  (2026-12-21)

## Corpus Check
- Corpus is ~37,549 words - fits in a single context window. You may not need a graph.

## Summary
- 1042 nodes · 2125 edges · 49 communities (44 shown, 5 thin omitted)
- Extraction: 93% EXTRACTED · 7% INFERRED · 0% AMBIGUOUS · INFERRED: 139 edges (avg confidence: 0.85)
- Token cost: 64,848 input · 0 output

## Community Hubs (Navigation)
- Open, Cache and Save-Back
- Azure SDK Client Types
- Upload/Download Transfers
- Tauri Commands and App State
- Blob Browser State
- Entra Sign-In (PKCE)
- Frontend Package Deps
- Blob Listing XML
- Account Store
- App Shell and Settings
- CI Workflow
- Shared Key Signing
- Copy, Rename and Properties
- Keychain Secrets
- Workspace Page
- Frontend API Types
- Pane Drag and Drop
- Browser Actions and Menus
- Pane Component
- Bulk Delete and HNS Ops
- Command Bar
- Tauri Config
- Properties Dialog
- ADLS Gen2 DFS API
- Transfer Panel
- Add Account Dialog
- Selection and Keyboard
- Folder Load and Open
- TypeScript Config
- Prompt Dialog
- Save-Back Dialog
- Settings Dialog
- Core Architecture Plan
- Finder-Style UX Features
- Product Scope and Roadmap
- Auth Methods Plan
- Build, Release and Signing
- Gitea Runner Setup
- App Shell Design
- Tauri Capabilities
- Transfer Design
- Clipboard and Drag-Out
- Delete Policy Probe
- Bulk Action Kinds
- Clipboard Store
- SvelteKit Layout
- Workspace Crates

## God Nodes (most connected - your core abstractions)
1. `AccountClient` - 61 edges
2. `AppState` - 37 edges
3. `client_for()` - 30 edges
4. `client_from_conn_string()` - 27 edges
5. `toError()` - 23 edges
6. `CommandError` - 19 edges
7. `TransferManager` - 17 edges
8. `EntraCredential` - 17 edges
9. `TransferError` - 17 edges
10. `OpenedFiles` - 16 edges

## Surprising Connections (you probably didn't know these)
- `entra_client()` --calls--> `client_from_entra()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/client.rs
- `client_for()` --calls--> `client_from_conn_string()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/client.rs
- `add_connection_string_account()` --calls--> `new_account_id()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/accounts.rs
- `add_connection_string_account()` --calls--> `client_from_conn_string()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/client.rs
- `add_entra_account()` --calls--> `new_account_id()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/accounts.rs

## Import Cycles
- 2-file cycle: `crates/core/src/client.rs -> crates/core/src/lib.rs -> crates/core/src/client.rs`
- 2-file cycle: `crates/core/src/lib.rs -> crates/core/src/listing.rs -> crates/core/src/lib.rs`
- 3-file cycle: `crates/core/src/client.rs -> crates/core/src/lib.rs -> crates/core/src/listing.rs -> crates/core/src/client.rs`

## Hyperedges (group relationships)
- **Per-account auth options and their implementations** — docs_plan_entra_id_auth, docs_plan_account_key_auth, docs_plan_connection_string_auth, docs_state_shared_key_policy, docs_state_entra_pkce_flow, docs_plan_os_keychain_secrets [INFERRED 0.85]
- **Open, edit and save-back flow via local cache** — docs_state_open_file_cache, docs_state_save_back_polling, docs_state_quick_look, docs_state_drag_out [INFERRED 0.85]
- **Gitea CI build and release pipeline** — docs_ci_runner_gitea_actions_ci, docs_ci_runner_gitea_runner, docs_ci_runner_windows_runner, docs_ci_runner_macos_runner, docs_state_gitea_release [INFERRED 0.85]

## Communities (49 total, 5 thin omitted)

### Community 0 - "Open, Cache and Save-Back"
Cohesion: 0.06
Nodes (54): active_download(), After, Open, QuickLook, cache_is_fresh(), cache_path(), cancel_transfer(), clear_finished() (+46 more)

### Community 1 - "Azure SDK Client Types"
Cohesion: 0.05
Nodes (25): main(), main(), main(), ConnectionString, ConnStringError, Empty, InvalidEndpoint, MalformedSegment (+17 more)

### Community 2 - "Upload/Download Transfers"
Cohesion: 0.06
Nodes (39): main(), hex(), main(), new_account_id(), blob_exists(), block_id(), block_ids_fixed_width(), BLOCK_SIZE (+31 more)

### Community 3 - "Tauri Commands and App State"
Cohesion: 0.11
Nodes (35): Action, Delete, Purge, Restore, bulk_action(), create_container(), create_folder(), delete_container() (+27 more)

### Community 4 - "Blob Browser State"
Cohesion: 0.04
Nodes (52): {
    accountId,
    container,
    paneKey,
    order = 0,
    active = true,
    initialPrefix = "",
    onback,
    onerror,
    onnavigate,
  }, accountKey, allSelected, anchor, blobs, busy, canClip, canOpen (+44 more)

### Community 5 - "Entra Sign-In (PKCE)"
Cohesion: 0.07
Nodes (30): AUTHORITY, authorize_url(), authorize_url_has_required_params(), EntraConfig, EntraCredential, EntraError, Authorize, Browser (+22 more)

### Community 6 - "Frontend Package Deps"
Cohesion: 0.06
Nodes (36): dependencies, @tauri-apps/api@^2, @tauri-apps/plugin-dialog@^2.9.0, @tauri-apps/plugin-opener@^2, description, devDependencies, svelte-check@^4.6.0, @sveltejs/adapter-static@^3.0.10 (+28 more)

### Community 7 - "Blob Listing XML"
Cohesion: 0.12
Nodes (28): BlobEntry, BlobsXml, BlobXml, bom_is_tolerated(), empty_container_and_empty_marker(), EnumerationResults, flat_page(), folder_stats() (+20 more)

### Community 8 - "Account Store"
Cohesion: 0.12
Nodes (20): Account, AccountStore, AccountStoreError, DuplicateName, Io, NotFound, Parse, Version (+12 more)

### Community 9 - "App Shell and Settings"
Cohesion: 0.12
Nodes (12): MAIN_WINDOW, run(), show_main_window(), clear_cache(), CUSTOM_SUBDIR, dir_size(), get_settings(), set_cache_dir() (+4 more)

### Community 10 - "CI Workflow"
Cohesion: 0.07
Nodes (29): runs-on, steps, strategy, os, rust_targets, tauri_args, jobs, build (+21 more)

### Community 11 - "Shared Key Signing"
Cohesion: 0.11
Nodes (6): debug_redacts_key(), list_containers_string_to_sign(), policy(), put_with_body_includes_length_type_and_sorted_query(), SharedKeyPolicy, signature_matches_independent_hmac()

### Community 12 - "Copy, Rename and Properties"
Cohesion: 0.10
Nodes (23): list_flat(), blob_properties(), BlobProperties, BULK_PARALLEL, container_names(), copy_name(), copy_names(), COPY_POLL (+15 more)

### Community 13 - "Keychain Secrets"
Cohesion: 0.14
Nodes (21): CHUNK_CHARS, delete(), delete_all(), delete_all_removes_everything(), delete_if_present(), entry(), get(), init_platform_store() (+13 more)

### Community 14 - "Workspace Page"
Cohesion: 0.09
Nodes (23): BUILD_LABEL, accounts, accountsLoaded, active, added(), appVersion, closePane(), emptyPane() (+15 more)

### Community 15 - "Frontend API Types"
Cohesion: 0.09
Nodes (21): AuthType, BlobEntry, BulkActionKind, BulkResult, ConflictChoice, DeletePolicy, DragOutResult, ErrorCode (+13 more)

### Community 16 - "Pane Drag and Drop"
Cohesion: 0.11
Nodes (21): PasteMode, toPane(), onPointerUp(), sendToNextPane(), trackDrag(), drag, DragSource, dropVerdict() (+13 more)

### Community 17 - "Browser Actions and Menus"
Cohesion: 0.15
Nodes (22): backgroundMenu(), changed(), commands(), doNewFolder(), doRename(), downloadSelected(), duplicate(), failWith() (+14 more)

### Community 18 - "Pane Component"
Cohesion: 0.13
Nodes (19): CommandError, toError(), account, accountKey, browser, commands(), confirmRemove, containerNotice (+11 more)

### Community 19 - "Bulk Delete and HNS Ops"
Cohesion: 0.18
Nodes (17): AccountClient, delete_path(), bulk(), BulkFailure, BulkResult, copy_blob(), copy_blob_between(), create_container() (+9 more)

### Community 20 - "Command Bar"
Cohesion: 0.14
Nodes (14): Button, { commands, multiPane }, DELETE, DELETED, EDIT, groups, isMac, ITEM (+6 more)

### Community 21 - "Tauri Config"
Cohesion: 0.11
Nodes (17): app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl, frontendDist (+9 more)

### Community 22 - "Properties Dialog"
Cohesion: 0.15
Nodes (14): BlobProperties, FolderStats, formatSize(), {
    accountId,
    container,
    target,
    onclose,
  }, closeBtn, dateFmt, error, fmtDate() (+6 more)

### Community 23 - "ADLS Gen2 DFS API"
Cohesion: 0.23
Nodes (10): CONTINUATION, create_directory(), dfs_endpoint(), dfs_endpoint_from_blob_endpoint(), path_url(), rename(), rename_source(), send() (+2 more)

### Community 24 - "Transfer Panel"
Cohesion: 0.14
Nodes (8): TransferInfo, active, expanded, finished, list, { oncompleted }, samples, transfers

### Community 25 - "Add Account Dialog"
Cohesion: 0.15
Nodes (12): accountName, busy, canSubmit, clientId, connectionString, displayName, error, mode (+4 more)

### Community 26 - "Selection and Keyboard"
Cohesion: 0.27
Nodes (13): backgroundContextMenu(), clearSelection(), moveCursor(), onKeydown(), popup(), rangeTo(), rowClick(), rowContextMenu() (+5 more)

### Community 27 - "Folder Load and Open"
Cohesion: 0.20
Nodes (11): fetchStats(), leaf(), load(), openFiles(), openSelection(), openWith(), refresh(), rowDblClick() (+3 more)

### Community 28 - "TypeScript Config"
Cohesion: 0.17
Nodes (11): compilerOptions, allowJs, checkJs, esModuleInterop, forceConsistentCasingInFileNames, moduleResolution, resolveJsonModule, skipLibCheck (+3 more)

### Community 29 - "Prompt Dialog"
Cohesion: 0.18
Nodes (8): svelte@^5.56.3, busy, error, input, ok, {
    title,
    label,
    initial = "",
    placeholder = "",
    confirmText = "OK",
    danger = false,
    mustEqual = null,
    hint = "",
    onsubmit,
    oncancel,
  }, value, svelte

### Community 30 - "Save-Back Dialog"
Cohesion: 0.18
Nodes (10): api, ChangedFile, busy, dateFmt, error, {
    file,
    remaining,
    ondone,
  }, name, primary (+2 more)

### Community 31 - "Settings Dialog"
Cohesion: 0.20
Nodes (9): Settings, act(), busy, choose(), closeBtn, error, notice, { onclose } (+1 more)

### Community 32 - "Core Architecture Plan"
Cohesion: 0.25
Nodes (6): accounts.json config (id, display_name, account_name, endpoint, auth_type), azure_storage_blob 1.1 (official Blob SDK), One cached BlobServiceClient per account, crates/core (azure-blob-core, pure Rust, no Tauri dependency), keyring 4.2 (keyring-core + per-platform stores), folder_stats (size/count/latest-modified, v0.1.1)

### Community 33 - "Finder-Style UX Features"
Cohesion: 0.22
Nodes (8): Recommended IDE setup (VS Code + Svelte + Tauri + rust-analyzer), Tauri + SvelteKit + TypeScript template (Vite), SvelteKit app.html shell (%sveltekit.head%/%sveltekit.body%, preload-data=hover), M8 multi-pane Commander-style workspace (up to 4 panes, Finder drop rules), Open = download to cache then open_path (cache folder configurable), Quick Look on Space (macOS), Svelte 5 prop getter gotcha ($effect re-runs; use $derived), SvelteKit frontend (svelte-ts, adapter-static)

### Community 34 - "Product Scope and Roadmap"
Cohesion: 0.22
Nodes (7): Tauri updater plugin auto-update (v1.1), Azure Blob Desktop Client (Azure Blob Client), Azurite storage emulator integration tests, Out of scope v1 (sync, Azure Files shares, SAS links, versions UI), Flat-namespace rename (copy+delete) and .keep folders, Roadmap M9-M12 (sort/filter, properties/tiers/versions, SAS + cross-account, thumbnails), Test storage account (HNS-enabled)

### Community 35 - "Auth Methods Plan"
Cohesion: 0.28
Nodes (8): Account key (Shared Key) auth, azure_identity 1.0 + azure_core 1.1, Connection string auth (account+key or endpoint+SAS), Microsoft Entra ID auth (RBAC Storage Blob Data roles), M0 open risks: Shared Key support, interactive Entra credential, v1 scope (browse, upload, download, file ops, transfer queue), Entra app registration (public client, localhost redirect), Entra spike failed attempts (AADSTS70008, access_denied) resolved with prompt=login

### Community 36 - "Build, Release and Signing"
Cohesion: 0.29
Nodes (7): Gitea Actions CI workflow (.github/workflows/ci.yml), Unsigned .msi and -setup.exe CI artifacts, Code signing (Authenticode, Apple Developer ID + notarization), Build matrix windows-latest / macos-latest (universal binary), Milestones M0-M6, Gitea releases (v0.1.0 dmg/msi/setup.exe), macOS universal build (universal-apple-darwin, ad-hoc signed dmg)

### Community 37 - "Gitea Runner Setup"
Cohesion: 0.32
Nodes (7): gitea-runner v6.2.0 (renamed from act_runner), Internal CA certificate trust for Gitea server, macOS runner (label macos-latest:host, later), Windows build prerequisites (VS 2022 C++ Build Tools, rustup, Node LTS, Git, WebView2), Windows runner (label windows-latest:host), Runner as Windows service (sc.exe), Mac CI runner (parked)

### Community 38 - "App Shell Design"
Cohesion: 0.25
Nodes (8): Tauri invoke commands + events (transfer://progress), Tauri 2.13.x (tray-icon feature), app/src-tauri shell (azure-blob-client: tray, window, commands -> core), Tray / menu-bar app with hide-on-close, app/src web UI (TypeScript), Build label (app/src/lib/build.ts, e.g. M8.004) bumped each build, Top command bar (CommandBar.svelte + commands.ts) acting on active pane, Native Tauri Menu.popup context menu

### Community 39 - "Tauri Capabilities"
Cohesion: 0.33
Nodes (5): description, identifier, permissions, $schema, windows

### Community 40 - "Transfer Design"
Cohesion: 0.47
Nodes (5): Chunked block upload (8 MiB blocks, 4 parallel, Put Block List), Ranged parallel download to .part then rename, Transfer queue (concurrency cap 4, cancel, retry with backoff, MD5 verify), Conflict prompt Overwrite/Skip with Apply to all (resolved before queueing), App TransferManager (4 concurrent, transfer-update events)

### Community 41 - "Clipboard and Drag-Out"
Cohesion: 0.40
Nodes (5): copySelection(), isSel(), onPointerMove(), plural(), startDragOut()

### Community 42 - "Delete Policy Probe"
Cohesion: 0.40
Nodes (5): main(), list_folder(), delete_policy(), DeletePolicy, name_taken()

### Community 43 - "Bulk Action Kinds"
Cohesion: 0.50
Nodes (4): BulkAction, Delete, Purge, Restore

## Ambiguous Edges - Review These
- `Ranged parallel download to .part then rename` → `Own transfer loop (stage_block/commit_block_list, streamed download)`  [AMBIGUOUS]
  docs/STATE.md · relation: implements

## Knowledge Gaps
- **55 isolated node(s):** `azure-blob-client`, `Delete`, `Restore`, `Purge`, `Upload` (+50 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 394 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **5 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `AccountClient` connect `Bulk Delete and HNS Ops` to `Azure SDK Client Types`, `Upload/Download Transfers`, `Tauri Commands and App State`, `Blob Listing XML`, `Copy, Rename and Properties`, `ADLS Gen2 DFS API`, `Delete Policy Probe`?**
  _High betweenness centrality (0.044) - this node is a cross-community bridge._
- **Are the 15 inferred relationships involving `client_for()` (e.g. with `bulk_action()` and `create_container()`) actually correct?**
  _`client_for()` has 15 INFERRED edges - model-reasoned connections that need verification._
- **What connects `azure-blob-client`, `Delete`, `Restore` to the rest of the system?**
  _55 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Open, Cache and Save-Back` be split into smaller, more focused modules?**
  _Cohesion score 0.05593803786574871 - nodes in this community are weakly interconnected._
- **Why does `AppState` connect `Tauri Commands and App State` to `Open, Cache and Save-Back`, `Account Store`, `App Shell and Settings`, `Bulk Delete and HNS Ops`?**
  _High betweenness centrality (0.032) - this node is a cross-community bridge._
- **Are the 10 inferred relationships involving `client_from_conn_string()` (e.g. with `add_connection_string_account()` and `client_for()`) actually correct?**
  _`client_from_conn_string()` has 10 INFERRED edges - model-reasoned connections that need verification._

### Low-confidence Hints
_AMBIGUOUS edges — the extractor was unsure. Verify before acting on these._

- **What is the exact relationship between `Ranged parallel download to .part then rename` and `Own transfer loop (stage_block/commit_block_list, streamed download)`?**
  _Edge tagged AMBIGUOUS (relation: implements) - confidence is low._