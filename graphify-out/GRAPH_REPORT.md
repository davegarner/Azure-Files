# Graph Report - Azure-Files  (2026-12-24)

## Corpus Check
- 52 files · ~41,537 words
- Verdict: corpus is large enough that graph structure adds value.

## Summary
- 1223 nodes · 2444 edges · 56 communities (49 shown, 7 thin omitted)
- Extraction: 95% EXTRACTED · 5% INFERRED · 0% AMBIGUOUS · INFERRED: 116 edges (avg confidence: 0.84)
- Token cost: 111,363 input · 0 output

## Community Hubs (Navigation)
- Transfer Queue and Open Cache
- Tauri Commands and App State
- Entra Sign-In (PKCE)
- Blob Browser Component
- Connection Strings and Shared Key
- Frontend Package Dependencies
- Project State and Decisions
- Azure List Blobs XML
- Gitea Runner Setup
- Account Store
- App Shell and Settings
- CI Workflow
- Workspace Page
- Keychain Secrets
- Frontend API Types
- Transfer Helpers and Local Paths
- Azure Account Client
- Azure Blob Operations
- Storage Errors and Core Exports
- Storage Trait
- Azure Blob Primitives
- Pane Component
- Browser Selection and Menus
- Browser Commands and Clipboard
- Command Bar
- Azure Storage Trait Impl
- Neutral Listing and Existence Checks
- App Icon Set
- Tauri Config
- Rename, Paste and Folder Ops
- Workspace Drag and Drop
- Transfer Panel
- Bulk Results
- Properties Dialog
- Upload and Cancellation
- Diagnostic Examples
- ADLS Gen2 DFS API
- Operation Errors and Planning Tests
- Add Account Dialog
- TypeScript Config
- Settings Dialog
- Save-Back Dialog
- Browser Actions and Conflicts
- Azurite Integration Tests
- Prompt Dialog
- Roundtrip Example
- Browser Refresh and Stats
- Folder Stats Loader
- Tauri Capabilities
- Bulk Action Kinds
- Clipboard Store
- Layout Config
- Workspace Crates
- Web Favicon

## God Nodes (most connected - your core abstractions)
1. `Storage` - 55 edges
2. `AccountClient` - 46 edges
3. `AppState` - 41 edges
4. `StorageError` - 25 edges
5. `CommandError` - 23 edges
6. `Result` - 23 edges
7. `client_from_conn_string()` - 22 edges
8. `TransferError` - 21 edges
9. `AccountClient` - 20 edges
10. `toError()` - 19 edges

## Surprising Connections (you probably didn't know these)
- `entra_client()` --calls--> `client_from_entra()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/azure/client.rs
- `build_azure_client()` --calls--> `client_from_conn_string()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/azure/client.rs
- `add_connection_string_account()` --calls--> `new_account_id()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/accounts.rs
- `add_connection_string_account()` --calls--> `client_from_conn_string()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/azure/client.rs
- `add_entra_account()` --calls--> `new_account_id()`  [INFERRED]
  app/src-tauri/src/state.rs → crates/core/src/accounts.rs

## Import Cycles
- 2-file cycle: `crates/core/src/lib.rs -> crates/core/src/listing.rs -> crates/core/src/lib.rs`
- 2-file cycle: `crates/core/src/ops.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs`
- 2-file cycle: `crates/core/src/accounts.rs -> crates/core/src/lib.rs -> crates/core/src/accounts.rs`
- 2-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/azure/client.rs`
- 2-file cycle: `crates/core/src/storage.rs -> crates/core/src/transfers.rs -> crates/core/src/storage.rs`
- 3-file cycle: `crates/core/src/lib.rs -> crates/core/src/storage.rs -> crates/core/src/transfers.rs -> crates/core/src/lib.rs`
- 3-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/ops.rs -> crates/core/src/azure/client.rs`
- 3-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/azure/client.rs`
- 3-file cycle: `crates/core/src/lib.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/lib.rs`
- 3-file cycle: `crates/core/src/listing.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/listing.rs`
- 3-file cycle: `crates/core/src/accounts.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs -> crates/core/src/accounts.rs`
- 4-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/transfers.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs`
- 4-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/storage.rs -> crates/core/src/transfers.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs`
- 4-file cycle: `crates/core/src/lib.rs -> crates/core/src/listing.rs -> crates/core/src/storage.rs -> crates/core/src/transfers.rs -> crates/core/src/lib.rs`
- 4-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/azure/client.rs`
- 4-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/ops.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs`
- 4-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs`
- 4-file cycle: `crates/core/src/lib.rs -> crates/core/src/listing.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/lib.rs`
- 4-file cycle: `crates/core/src/lib.rs -> crates/core/src/storage.rs -> crates/core/src/ops.rs -> crates/core/src/listing.rs -> crates/core/src/lib.rs`
- 5-file cycle: `crates/core/src/azure/client.rs -> crates/core/src/azure/mod.rs -> crates/core/src/storage.rs -> crates/core/src/transfers.rs -> crates/core/src/lib.rs -> crates/core/src/azure/client.rs`

## Hyperedges (group relationships)
- **Per-account auth options and their implementations** — docs_plan_entra_id_auth, docs_plan_account_key_auth, docs_plan_connection_string_auth, docs_state_entra_pkce_flow, docs_plan_os_keychain_secrets [INFERRED 0.85]
- **Account auth and secret storage flow** — docs_state_auth_per_account, docs_state_sharedkeypolicy, docs_state_entra_pkce_flow, docs_state_keychain_secrets, docs_state_chunked_secrets, docs_state_accounts_saved_after_listing [INFERRED 0.85]
- **Open, edit, save-back and drag-out over the local cache** — docs_state_open_via_cache, docs_state_save_back, docs_state_drag_out, docs_state_transfermanager [INFERRED 0.85]
- **Own implementations filling Azure SDK gaps** — docs_state_sharedkeypolicy, docs_state_entra_pkce_flow, docs_state_hierarchical_listing, docs_state_own_transfer_loop, docs_state_hns_support [INFERRED 0.85]
- **Gitea CI build and release pipeline** — docs_ci_runner_gitea_actions_ci, docs_ci_runner_gitea_runner, docs_ci_runner_windows_runner, docs_ci_runner_macos_runner [INFERRED 0.85]
- **Tauri app icon set generated from app-icon.png** — app_app_icon, app_src_tauri_icons_128x128, app_src_tauri_icons_128x128_2x, app_src_tauri_icons_32x32, app_src_tauri_icons_64x64, app_src_tauri_icons_square107x107logo, app_src_tauri_icons_square142x142logo, app_src_tauri_icons_square150x150logo, app_src_tauri_icons_square284x284logo, app_src_tauri_icons_square30x30logo, app_src_tauri_icons_square310x310logo, app_src_tauri_icons_square44x44logo, app_src_tauri_icons_square71x71logo, app_src_tauri_icons_square89x89logo, app_src_tauri_icons_storelogo, app_src_tauri_icons_icon, app_src_tauri_icons_tray, app_src_tauri_icons_tray_template [INFERRED 0.85]

## Communities (56 total, 7 thin omitted)

### Community 0 - "Transfer Queue and Open Cache"
Cohesion: 0.06
Nodes (54): active_download(), After, Open, QuickLook, cache_is_fresh(), cache_path(), cancel_transfer(), clear_finished() (+46 more)

### Community 1 - "Tauri Commands and App State"
Cohesion: 0.09
Nodes (38): Action, Delete, Purge, Restore, bulk_action(), bulk_outcome(), create_container(), create_folder() (+30 more)

### Community 2 - "Entra Sign-In (PKCE)"
Cohesion: 0.06
Nodes (31): AUTHORITY, authorize_url(), authorize_url_has_required_params(), EntraConfig, EntraCredential, EntraError, Authorize, Browser (+23 more)

### Community 3 - "Blob Browser Component"
Cohesion: 0.04
Nodes (51): {
    accountId,
    container,
    paneKey,
    order = 0,
    active = true,
    initialPrefix = "",
    onback,
    onerror,
    onnavigate,
  }, accountKey, allSelected, anchor, blobs, busy, canClip, canOpen (+43 more)

### Community 4 - "Connection Strings and Shared Key"
Cohesion: 0.05
Nodes (22): ConnectionString, ConnStringError, Empty, InvalidEndpoint, MalformedSegment, MissingAccount, MissingCredential, debug_redacts_secrets() (+14 more)

### Community 5 - "Frontend Package Dependencies"
Cohesion: 0.06
Nodes (38): dependencies, @tauri-apps/api@^2, @tauri-apps/plugin-dialog@^2.9.0, @tauri-apps/plugin-opener@^2, description, devDependencies, svelte@^5.56.3, svelte-check@^4.6.0 (+30 more)

### Community 6 - "Project State and Decisions"
Cohesion: 0.07
Nodes (19): Recommended IDE setup (VS Code + Svelte + Tauri + rust-analyzer), Tauri + SvelteKit + TypeScript template (Vite), SvelteKit app.html shell (%sveltekit.head%/%sveltekit.body%, preload-data=hover), STATE.md (project state log), AccountClient (azure_core Pipeline with auth policies), Azure Blob Client (macOS + Windows tray app), Azurite integration tests, Gitea CI runners (Windows pending, Mac parked) (+11 more)

### Community 7 - "Azure List Blobs XML"
Cohesion: 0.10
Nodes (24): BlobsXml, BlobXml, bom_is_tolerated(), empty_container_and_empty_marker(), EnumerationResults, flat_page(), ItemXml, Blob (+16 more)

### Community 8 - "Gitea Runner Setup"
Cohesion: 0.06
Nodes (34): Gitea Actions CI workflow (.github/workflows/ci.yml), gitea-runner v6.2.0 (renamed from act_runner), Internal CA certificate trust for Gitea server, macOS runner (label macos-latest:host, later), Unsigned .msi and -setup.exe CI artifacts, Windows build prerequisites (VS 2022 C++ Build Tools, rustup, Node LTS, Git, WebView2), Windows runner (label windows-latest:host), Runner as Windows service (sc.exe) (+26 more)

### Community 9 - "Account Store"
Cohesion: 0.13
Nodes (22): Account, AccountStore, AccountStoreError, DuplicateName, Io, NotFound, Parse, Version (+14 more)

### Community 10 - "App Shell and Settings"
Cohesion: 0.12
Nodes (13): MAIN_WINDOW, run(), show_main_window(), blocking(), clear_cache(), CUSTOM_SUBDIR, dir_size(), get_settings() (+5 more)

### Community 11 - "CI Workflow"
Cohesion: 0.07
Nodes (29): runs-on, steps, strategy, os, rust_targets, tauri_args, jobs, build (+21 more)

### Community 12 - "Workspace Page"
Cohesion: 0.09
Nodes (25): BUILD_LABEL, getPane(), accounts, accountsLoaded, active, added(), appVersion, closePane() (+17 more)

### Community 13 - "Keychain Secrets"
Cohesion: 0.14
Nodes (21): CHUNK_CHARS, delete(), delete_all(), delete_all_removes_everything(), delete_if_present(), entry(), get(), init_platform_store() (+13 more)

### Community 14 - "Frontend API Types"
Cohesion: 0.09
Nodes (22): AuthType, BlobEntry, BulkActionKind, BulkResult, ConflictChoice, DeletePolicy, DragOutResult, ErrorCode (+14 more)

### Community 15 - "Transfer Helpers and Local Paths"
Cohesion: 0.13
Nodes (16): main(), content_types(), expand_uploads(), expand_uploads_walks_folders(), guess_content_type(), list_all_under(), local_path_for(), local_paths_are_confined() (+8 more)

### Community 16 - "Azure Account Client"
Cohesion: 0.13
Nodes (5): AccountClient, client_from_entra(), list_container_names(), SERVICE_VERSION, STORAGE_SCOPE_DEFAULT

### Community 17 - "Azure Blob Operations"
Cohesion: 0.10
Nodes (11): blob_properties(), block_id(), block_ids_fixed_width(), BLOCK_SIZE, container_names(), COPY_POLL, COPY_TIMEOUT, delete_policy() (+3 more)

### Community 18 - "Storage Errors and Core Exports"
Cohesion: 0.11
Nodes (9): all_failed_reports_every_item_with_the_error_kind(), err(), run_each_counts_and_sorts_failures(), ErrorKind, AlreadyExists, Auth, NotFound, Other (+1 more)

### Community 19 - "Storage Trait"
Cohesion: 0.17
Nodes (3): Result, Storage, unsupported()

### Community 20 - "Azure Blob Primitives"
Cohesion: 0.09
Nodes (10): blob_exists(), copy_blob_between(), create_container(), delete_blob(), delete_container(), put_empty(), undelete_blob(), AccountClient (+2 more)

### Community 21 - "Pane Component"
Cohesion: 0.13
Nodes (19): CommandError, toError(), account, accountKey, browser, commands(), confirmRemove, containerNotice (+11 more)

### Community 22 - "Browser Selection and Menus"
Cohesion: 0.13
Nodes (21): backgroundContextMenu(), backgroundMenu(), clearSelection(), entry(), isSel(), moveCursor(), onPointerMove(), popup() (+13 more)

### Community 23 - "Browser Commands and Clipboard"
Cohesion: 0.16
Nodes (20): commands(), toPane(), copySelection(), duplicate(), leaf(), n(), onKeydown(), openFiles() (+12 more)

### Community 24 - "Command Bar"
Cohesion: 0.13
Nodes (14): Button, { commands, multiPane }, DELETE, DELETED, EDIT, groups, ITEM, NAV (+6 more)

### Community 25 - "Azure Storage Trait Impl"
Cohesion: 0.13
Nodes (3): purge_blob(), PurgeOutcome, ByteStream

### Community 26 - "Neutral Listing and Existence Checks"
Cohesion: 0.16
Nodes (15): main(), BlobEntry, common_folder(), common_folder_cuts_at_a_slash(), existing_names(), existing_names_with(), folder_stats(), folder_stats_skips_directories_and_deleted() (+7 more)

### Community 27 - "App Icon Set"
Cohesion: 0.12
Nodes (18): App icon source artwork (white cloud with up/down transfer arrows on blue rounded square), Tauri app icon 128x128 (cloud transfer logo), Tauri app icon 128x128@2x (cloud transfer logo), Tauri app icon 32x32 (cloud transfer logo), Tauri app icon 64x64 (cloud transfer logo), Tauri base app icon (cloud transfer logo), Windows tile app icon 107x107 (cloud transfer logo), Windows tile app icon 142x142 (cloud transfer logo) (+10 more)

### Community 28 - "Tauri Config"
Cohesion: 0.11
Nodes (17): app, security, windows, build, beforeBuildCommand, beforeDevCommand, devUrl, frontendDist (+9 more)

### Community 29 - "Rename, Paste and Folder Ops"
Cohesion: 0.16
Nodes (16): BlobProperties, BULK_PARALLEL, copy_name(), copy_names(), DeletePolicy, FOLDER_PLACEHOLDER, leaf(), leaf_and_parent() (+8 more)

### Community 30 - "Workspace Drag and Drop"
Cohesion: 0.13
Nodes (16): PasteMode, contentChanged(), drag, DragSource, dropVerdict(), endDrag(), Listener, listeners (+8 more)

### Community 31 - "Transfer Panel"
Cohesion: 0.15
Nodes (14): TransferInfo, active, apply(), clearFinished(), expanded, finished, flush(), isLive() (+6 more)

### Community 32 - "Bulk Results"
Cohesion: 0.28
Nodes (10): bulk(), BulkFailure, BulkResult, delete_selection(), merge_keeps_failures_sorted(), move_blob(), RenameItem, run_each() (+2 more)

### Community 33 - "Properties Dialog"
Cohesion: 0.16
Nodes (13): BlobProperties, formatSize(), {
    accountId,
    container,
    target,
    onclose,
  }, closeBtn, dateFmt, error, fmtDate(), info (+5 more)

### Community 34 - "Upload and Cancellation"
Cohesion: 0.23
Nodes (8): upload_file(), TransferError, cancel_token(), CancelToken, check(), download_blob(), part_path(), ProgressFn

### Community 35 - "Diagnostic Examples"
Cohesion: 0.22
Nodes (6): main(), main(), ConnectionString, client_from_conn_string(), container_url_for_azurite_path_style(), container_url_keeps_sas_and_encodes_name()

### Community 36 - "ADLS Gen2 DFS API"
Cohesion: 0.31
Nodes (10): CONTINUATION, create_directory(), delete_path(), dfs_endpoint(), dfs_endpoint_from_blob_endpoint(), path_url(), rename(), rename_source() (+2 more)

### Community 37 - "Operation Errors and Planning Tests"
Cohesion: 0.23
Nodes (10): assert_sign_in(), create_folder(), expired_client(), invalid_requests_stay_invalid_with_the_same_text(), OpError, Invalid, Storage, plan_rename() (+2 more)

### Community 38 - "Add Account Dialog"
Cohesion: 0.15
Nodes (12): accountName, busy, canSubmit, clientId, connectionString, displayName, error, mode (+4 more)

### Community 39 - "TypeScript Config"
Cohesion: 0.17
Nodes (11): compilerOptions, allowJs, checkJs, esModuleInterop, forceConsistentCasingInFileNames, moduleResolution, resolveJsonModule, skipLibCheck (+3 more)

### Community 40 - "Settings Dialog"
Cohesion: 0.20
Nodes (9): Settings, act(), busy, choose(), closeBtn, error, notice, { onclose } (+1 more)

### Community 41 - "Save-Back Dialog"
Cohesion: 0.20
Nodes (9): ChangedFile, busy, dateFmt, error, {
    file,
    remaining,
    ondone,
  }, name, primary, remoteChangedMs (+1 more)

### Community 42 - "Browser Actions and Conflicts"
Cohesion: 0.29
Nodes (10): changed(), doNewFolder(), doRename(), downloadSelected(), failureLines(), failWith(), promptError(), resolveConflicts() (+2 more)

### Community 43 - "Azurite Integration Tests"
Cohesion: 0.51
Nodes (9): new_account_id(), client(), container_lifecycle(), existing_names_matches_head_per_name(), folders_rename_and_delete(), fresh_container(), names(), put() (+1 more)

### Community 44 - "Prompt Dialog"
Cohesion: 0.22
Nodes (6): busy, error, input, ok, {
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
  }, value

### Community 46 - "Browser Refresh and Stats"
Cohesion: 0.25
Nodes (8): fetchStats(), worker(), load(), refresh(), rowDblClick(), scheduleRefresh(), toggleDeleted(), transferCompleted()

### Community 47 - "Folder Stats Loader"
Cohesion: 0.33
Nodes (6): api, FolderStats, folderStats(), inFlight, waiting, withSlot()

### Community 48 - "Tauri Capabilities"
Cohesion: 0.33
Nodes (5): description, identifier, permissions, $schema, windows

### Community 49 - "Bulk Action Kinds"
Cohesion: 0.50
Nodes (4): BulkAction, Delete, Purge, Restore

## Knowledge Gaps
- **78 isolated node(s):** `Empty`, `MissingAccount`, `MissingCredential`, `Store`, `Unsupported` (+73 more)
  These have ≤1 connection - possible missing edges or undocumented components. (Counts symbols only; 446 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **7 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `check` connect `Frontend Package Dependencies` to `Azure Blob Operations`?**
  _High betweenness centrality (0.335) - this node is a cross-community bridge._
- **What connects `Empty`, `MissingAccount`, `MissingCredential` to the rest of the system?**
  _78 weakly-connected nodes found - possible documentation gaps or missing edges._
- **Should `Transfer Queue and Open Cache` be split into smaller, more focused modules?**
  _Cohesion score 0.05663474692202462 - nodes in this community are weakly interconnected._
- **Why does `svelte` connect `Frontend Package Dependencies` to `Blob Browser Component`, `Workspace Page`, `Pane Component`, `Transfer Panel`, `Properties Dialog`, `Settings Dialog`, `Save-Back Dialog`, `Prompt Dialog`?**
  _High betweenness centrality (0.139) - this node is a cross-community bridge._
- **Should `Tauri Commands and App State` be split into smaller, more focused modules?**
  _Cohesion score 0.0886128364389234 - nodes in this community are weakly interconnected._
- **Should `Entra Sign-In (PKCE)` be split into smaller, more focused modules?**
  _Cohesion score 0.06110102843315184 - nodes in this community are weakly interconnected._
- **Should `Blob Browser Component` be split into smaller, more focused modules?**
  _Cohesion score 0.03571428571428571 - nodes in this community are weakly interconnected._