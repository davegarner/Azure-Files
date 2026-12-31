# Architecture

How the code is divided, which way dependencies point, and where a change
belongs. `docs/PLAN.md` is the original plan; this file describes the code.

## Layers

```
UI (Svelte)            app/src
   │  invoke / events, typed in lib/api
Shell (Tauri)          app/src-tauri/src
   │  function calls
Core (no Tauri, no UI) crates/core/src
   │  the Storage trait
Azure Blob · Amazon S3 · Microsoft Graph · this computer
```

Each layer uses only the one below it. The core never knows about Tauri, and
nothing outside `crates/core/src/accounts` and `backends` names a provider,
apart from the `Provider` value shown in the UI.

## Core: `crates/core/src`

```
storage/        the interface every backend implements; depends on nothing here
  mod.rs          Storage trait
  types.rs        BlobEntry, ListPage, BlobProperties, DeletePolicy, CancelToken…
  error.rs        StorageError, TransferError
backends/       implementations of Storage
  azure/  s3.rs  graph.rs
  local.rs        the disks of this computer; read-only
  azure/details.rs  s3/details.rs   headers, metadata and tags of a file
  azure/http.rs   sends large bodies without the SDK's 60 s limit for a whole request
  upload.rs       shared by their uploads: block reads, content types, pacing, and giving
                  up on a connection that stands still
listing.rs      recursive listing, existence checks, folder totals
search.rs       find files by name, a page at a time
rename.rs       rename many at once, in an order that never overwrites
compare.rs      what one folder has that another lacks, by name, size and date
sync.rs         what to transfer for a one-way sync with a local folder: compare.rs plus a walk of
                the disk; plans only, the transfer queue does the work
usage.rs        what takes up the space in a folder; keeps totals, not the listing
speed.rs        the upload and download limits, shared by the whole process
ops.rs          delete, restore, purge, rename, paste, new folder, tiers, details
transfers/
  mod.rs          one-go downloads; start of a file for previews
  resume.rs       uploads and downloads that wait out dropped connections and can go on
                  later from a Checkpoint
  between.rs      copy and move between accounts, through a temporary file; to or from this
                  computer it becomes an ordinary download or upload (`route`)
  plan.rs         what an upload or download will do, and its conflicts
accounts/
  model.rs        Account, Provider, AuthConfig (no secrets)
  store.rs        accounts.json
  connect.rs      account + saved secret -> connected Storage; names the backends
  service.rs      AccountService: add, sign in, remove, one cached client per account
auth/           Shared Key, connection strings, Entra ID sign-in
secrets.rs      the OS credential store
```

`listing`, `search`, `ops` and `transfers` take `&dyn Storage` and branch only on what a
backend can do (`has_real_folders`, `ignores_case`, `delete_policy`), never on which one it is.

A backend sends large files in pieces and leaves its own `UploadSession` (block tag, upload id
or address) in a `SessionSlot`. `resume.rs` pairs it with the local file's size and time, so a
changed file is never mixed with an old upload. Downloads go on only while the etag is the same.
A session marked `secret` (Microsoft Graph's upload address needs no sign-in) must be saved in
the OS credential store and must not appear in messages.

This computer is a built-in account (`LOCAL_ACCOUNT_ID`, `AccountService::with_local`): it is
not saved and can't be removed. The shell passes in the user's folders. `Storage::local_path`
says where its files are, so transfers read and write them directly and can be paused. Every
method of `LocalDisk` that would change something refuses; the UI goes by `shared/local.ts`.

## Shell: `app/src-tauri/src`

```
lib.rs          window, tray, and creating the shared state
error.rs        CommandError { code, message }; every core error converts to it
commands/       the UI's API, one file per area; no logic of their own
transfers.rs    the queue: concurrency, progress events, pause, cancel, retry
  saved.rs        unfinished transfers on disk (transfers.json)
  notify.rs       says when a longer batch is over; notify_mac.rs shows it on macOS
updates.rs      find, download and install a newer version of the app
files/          blobs as files on this computer
  cache.rs        fetch a copy, or reuse a current one
  watch.rs        notice saves to opened copies
  save_back.rs    upload a saved copy, unless the blob changed meanwhile
  viewer.rs       default app, chosen app, Quick Look
  drag_out.rs     native drag to Finder / Explorer
  settings.rs     cache location, speed limits, notifications, whether to look for updates
```

`speed::UPLOADS` and `DOWNLOADS` are the one piece of global state in the core: a limit is for
everything the process sends or receives, whatever account it belongs to. `settings.rs` sets them.

`commands` call the core, `files` and `transfers`. `cache` and `save_back`
queue work in `transfers`, which uses only `viewer` and `watch`.

Updates are signed; `tauri.conf.json` holds the public key and the address asked. How a
release is made is in `docs/RELEASING.md`.

The UI acts on `CommandError.code`. `sign_in_required` offers Sign in, so any
error type that can carry an auth failure must convert to it (tested in
`error.rs`).

## UI: `app/src`

```
routes/+page.svelte     panes, dialogs, accounts
lib/api/                typed commands and events (index.ts), their data (types.ts)
lib/shared/             used by several features: pane registry and in-app drag,
                        clipboard, favourites and recent folders, synced pairs, native
                        menus, command types, paths, formatting, which files are images,
                        PromptDialog
lib/workspace/          Pane, CommandBar, saved layout
lib/browser/            browsing one container
lib/preview/            the selected file beside the panes
lib/accounts/  lib/transfers/  lib/settings/
```

Features import `api` and `shared`. Only `workspace/Pane.svelte` imports another
feature (`browser`).

### The browser

`BlobBrowser.svelte` is the view. `browser.svelte.ts` builds the parts below and
connects them; each part is given only the parts it uses.

| Part | Holds |
|---|---|
| `status` | error, notice, busy flags; sends sign-in errors to the pane |
| `listing` | folder shown, paging, filter, sort, totals; drops out-of-date responses |
| `search` | search below a folder; its results replace the rows of `listing` |
| `extras` | what only some accounts can do: share links, access tiers, details, earlier versions; which folder the storage breakdown is for; whether the sync dialog is open |
| `selection` | selected rows, ranges, what the selection allows |
| `conflicts` | the Overwrite / Skip question |
| `edit` | rename one or many (`newNames.ts` makes the names), new folder, delete, restore, purge, Properties |
| `copy` | clipboard, paste, duplicate, copy / move to pane or from another account, which folders to compare |
| `transfer` | upload, download |
| `open` | open, open with, Quick Look |
| `rowDrag` | drags inside the app |
| `fileDrag` | files dragged from or to Finder / Explorer |

`FileTable` and `GridView` show the same `listing` and `selection`; `viewMode.svelte.ts`
remembers which one each pane uses. `thumbnails.ts` reads and shrinks images, three at a
time, for the tiles on screen, and keeps up to 50 MB of the results in memory.
`DifferenceList` is the list to tick in `CompareDialog` and `SyncDialog`.
`UsageDialog` is also used by `Pane.svelte`, for a container in its list.

`commands.ts` says what can be done now. The button bar, the menus (`menu.ts`)
and the Rename and Delete keys (`keyboard.ts`) all use it.

## Where a change goes

| To add | Change |
|---|---|
| A storage provider | implement `Storage` in `backends/`; add it to `Provider` and `AuthConfig`, and to `accounts/connect.rs` and `service.rs`; add its command and its Add account form |
| A file operation | `ops.rs`, a command in `commands/items.rs`, a wrapper in `lib/api`, a method on the browser part it belongs to, an entry in `commands.ts` |
| An error the UI must react to | a code in `error.rs` and in `ErrorCode` (`lib/api/types.ts`) |
| Something kept per container view | a part in `lib/browser`, connected in `browser.svelte.ts` |
