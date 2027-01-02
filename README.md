<p align="center">
  <img src="app/src-tauri/icons/128x128.png" width="96" alt="Azure Blob Client icon">
</p>

# Azure Blob Client

A small desktop app for macOS and Windows that lets you browse and manage cloud
storage the way you would in Finder or Explorer. It works with:

- **Azure Blob Storage**, including Data Lake Storage Gen2 (hierarchical namespace)
- **Amazon S3** and S3-compatible services such as MinIO or Cloudflare R2
- **OneDrive** and **SharePoint Online**

[**Download the latest release**](https://github.com/davegarner/Azure-Files/releases/latest)

> The repository is called Azure-Files, but the app does not support Azure Files
> (SMB/NFS) shares.

## Contents

- [Features](#features)
- [Install](#install)
- [Add an account](#add-an-account)
- [Use the app](#use-the-app)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Where your data is kept](#where-your-data-is-kept)
- [Known limits](#known-limits)
- [Troubleshooting](#troubleshooting)
- [Build from source](#build-from-source)
- [License](#license)

## Features

### Browse and find

- Browse containers, buckets, drives and libraries as folders and files
- Browse, preview and open the files on your own computer in the same window
- Work in up to four panes at once, each showing its own account and folder
- Filter and sort a folder, or search everything below it by name
- Preview images, PDFs and text beside the file list, or use Quick Look on a Mac
- Show a folder as a list, or as a grid with thumbnails of images
- See folder sizes, file counts and file properties
- See what takes up the space in a folder or container: by subfolder, file type and access
  tier, and the largest files
- Keep favourite folders, and go back to recent ones

### Upload and download

- Upload and download files and whole folders, with progress for each file
- Drag files in from Finder or Explorer, and out again
- Copy between a folder on your computer and one in storage, side by side in two panes
- Pause and resume transfers, even after closing the app
- Carry on by itself after a dropped connection
- Sync a folder one way, up or down: see what is new or changed, then transfer only that
- Choose whether to overwrite or skip when a name is already taken
- Limit the upload and download speed
- Get a notification when longer transfers finish

### Organise

- Create folders, rename, copy, move, duplicate and delete
- Rename many files at once: replace text, add text or number them
- Copy and move between accounts, even of different kinds, such as Azure to S3
- Compare two folders, even in different accounts, and copy over what is missing
- Open a file in its usual app, then upload your changes when you save

### Share, protect and manage

- Share a file with a read-only link that expires
- See, save and restore earlier versions of a file
- Restore deleted files
- Edit content type, other headers, metadata and tags, for one file or many
- Move files between the Hot, Cool, Cold and Archive tiers

### Accounts and the app

- Add as many accounts as you like, and keep their keys in the macOS Keychain or
  Windows Credential Manager
- Sign in with Microsoft Entra ID, or use a connection string or access key
- Install new versions from inside the app

### What works with which storage

Everything not in this table works with all of them.

| Feature | Azure Blob Storage | Amazon S3 | OneDrive and SharePoint |
|---|---|---|---|
| Share links | Yes, unless added with a SAS | Yes | Yes, folders too |
| Earlier versions | If the account keeps them | If the bucket keeps them | Yes |
| Restore deleted files | If soft delete is on | No | On the web, from the recycle bin |
| Edit headers and metadata | Yes | Yes, up to 5 GB | No |
| Edit tags | Yes, without hierarchical namespace | Yes | No |
| Access tiers | Yes | No | No |
| Create and delete containers | Yes | Yes | No |

## Install

### macOS

| Your Mac | Download |
|---|---|
| Apple silicon (M1 or later) | The `.dmg` from the [latest release](https://github.com/davegarner/Azure-Files/releases/latest) |
| Intel | The universal `.dmg` from [v0.1.6](https://github.com/davegarner/Azure-Files/releases/tag/v0.1.6) |

1. Open the `.dmg` and drag **Azure Blob Client** to **Applications**.
2. The app is not notarized by Apple, so macOS may block it the first time. If
   so, run this in Terminal, then open the app again:

   ```sh
   xattr -dr com.apple.quarantine "/Applications/Azure Blob Client.app"
   ```

### Windows (64-bit)

1. Download the file ending in `x64-setup.exe` from
   [v0.11.0](https://github.com/davegarner/Azure-Files/releases/tag/v0.11.0)
   and run it. An `.msi` is there too if you prefer one.
2. The installer is not code-signed, so SmartScreen may warn you. Choose
   **More info**, then **Run anyway**.

### Updates

From version 0.5.0 on a Mac, and 0.8.0 on Windows, the app tells you when there is a new
version: an **Update** button appears at the top of the window. Click it to see what is
new, then **Update and restart**. Nothing is installed until you do. Older versions can't
update themselves, so install the latest one by hand once.

The app looks for updates on GitHub when it starts, and once a day while it runs. To
stop that, or to check now, open **Settings** (the gear button).

### Check your download

The release notes list SHA-256 checksums. To get the checksum of your file:

```sh
shasum -a 256 <file>        # macOS
```

```powershell
Get-FileHash <file>         # Windows PowerShell
```

## Add an account

Click **Add account**, choose a **Storage type**, and give the account a display
name. The app connects before saving, so an account that doesn't work is not
added.

| Storage | What you need |
|---|---|
| Azure Blob Storage, with a key | A connection string |
| Azure Blob Storage, with sign-in | Storage account name, plus an [Entra app registration](#entra-app-registration) |
| Amazon S3 or compatible | Access key ID and secret access key |
| OneDrive | Your Microsoft account |
| SharePoint Online | Your work or school account |

### Azure with a connection string

This is the quickest way to start. In the Azure portal, open your storage
account, go to **Security + networking > Access keys**, and copy a connection
string. In the app, choose **Account key / connection string** and paste it.

An account key gives full access to the storage account. For narrower access,
use a connection string that contains a shared access signature (SAS), or sign
in with Entra ID.

### Azure with Microsoft Entra ID

Choose **Microsoft Entra ID**, then enter the storage account name, tenant ID and
client ID. Your browser opens for you to sign in.

You also need a data role on the storage account. Being its Owner or Contributor
is not enough.

- **Storage Blob Data Contributor** to read and change files
- **Storage Blob Data Reader** to browse and download only

### Amazon S3 and compatible services

- **Region:** your bucket's region. If empty, `us-east-1` is used.
- **Endpoint:** leave empty for Amazon S3. For another service, enter its S3 address.
- **Bucket:** leave empty to list all your buckets. Enter a name if your key isn't
  allowed to list them.

For full use, the key needs `s3:ListAllMyBuckets` (unless you name a bucket),
`s3:ListBucket`, `s3:GetObject`, `s3:PutObject` and `s3:DeleteObject`. Creating
and deleting buckets needs `s3:CreateBucket` and `s3:DeleteBucket`. Earlier versions
need `s3:ListBucketVersions`, `s3:GetObjectVersion` and `s3:GetBucketVersioning`. Tags need
`s3:GetObjectTagging` and `s3:PutObjectTagging`, and removing the last one
`s3:DeleteObjectTagging`. If your bucket uses object permissions (ACLs), editing details
needs `s3:GetObjectAcl` and `s3:PutObjectAcl` to keep them.

### OneDrive and SharePoint Online

Choose **Sign in with Microsoft**; your browser opens for you to sign in. OneDrive
works with work, school and personal Microsoft accounts.

For SharePoint, then choose one of the sites you follow, or search by name or web
address. Each SharePoint account in the app is one site, and its document
libraries appear at the top level. To add another site, you can use the sign-in
of a SharePoint account you already added.

**If Microsoft says approval is needed,** your organization wants an administrator
to approve the app first. Open **Sign-in options for organizations** and send them
the link shown there. They approve once for everyone in the organization.

You can also enter a tenant ID there, to reach another organization you are a
guest in, or the IDs of [your own app registration](#entra-app-registration).

### Entra app registration

Signing in to Azure Blob Storage needs an app registration in your own Microsoft
Entra tenant. For OneDrive and SharePoint it is optional. You, or your
administrator, set it up once:

1. In the [Microsoft Entra admin center](https://entra.microsoft.com), go to
   **App registrations** and choose **New registration**. Give it any name.
2. Add the platform **Mobile and desktop applications** with the redirect URI
   `http://localhost`. Do not create a client secret; the app doesn't use one.
3. Under **API permissions**, add the *delegated* permissions for the storage you
   use:

   | Storage | API | Permissions |
   |---|---|---|
   | Azure Blob Storage | Azure Storage | `user_impersonation` |
   | OneDrive | Microsoft Graph | `Files.ReadWrite.All` |
   | SharePoint Online | Microsoft Graph | `Files.ReadWrite.All`, `Sites.Read.All` |

4. From the **Overview** page, copy the **Application (client) ID** and
   **Directory (tenant) ID** into the app.

Your organization may require an administrator to approve these permissions.

## Use the app

**Browse.** Pick an account at the top of a pane, then a container, bucket, drive
or library. Double-click a folder to open it. Right-click for a menu, or use the
button bar.

**Find files.** Type in **Filter this folder** to narrow the list, and click a
column heading to sort it. Press <kbd>Enter</kbd> or choose **Search subfolders**
to look for the name in every folder below. `*` and `?` stand for any characters,
as in `*.pdf`. Right-click a result and choose **Show in Folder** to go to it.
Searching reads the whole list of names, so it can take a while in a very large
container; you can stop it at any time.

**Preview.** Choose **Preview** at the top of the window to see the selected file
beside the list. Images, PDFs and text files are supported. Files over 20 MB load
only when you ask, except text, where the first 256 KB are shown.

**List or grid.** Choose **Grid** above the files to see them as tiles, with thumbnails of
images. Each pane remembers its own choice. The storage services have no small versions
of your pictures, so the app reads each image in full to make its thumbnail. It does that
only for images you scroll to, and keeps the thumbnails until you close the app. This
uses your connection, and your storage provider may charge for it, more so for images in
tiers such as Cool and Cold. Images over 10 MB and archived ones show an icon instead.

**Storage breakdown.** Choose **Breakdown** to see what takes up the space in the selected
folder, or in the one you are in if none is selected. For a whole container, use the chart
button next to it in the list of containers. Switch between folders, file types, access
tiers (storage classes on S3) and the 50 largest files. Click a folder to look into it, or
a large file to go to the folder it is in. The app reads the full list of files for this,
which can take a while in a very large container. If you stop it, you see what it counted
so far. Earlier versions, snapshots and deleted files that are still kept are not included,
so your bill can show more.

**Favourites and recent folders.** Click the star next to a folder's path to make
it a favourite. **★ Places** at the top of a pane lists your favourites and the
folders you visited last.

**Upload and download.** Use the buttons, or drag files in from Finder or
Explorer. If a name is already taken, the app asks whether to overwrite or skip,
and can apply your answer to all. Up to four transfers run at once.

**Files on this computer.** Choose **This Mac** (or **This PC**) in the account list of a
pane to see your Home, Desktop, Documents and Downloads folders and your drives. Open a
folder in storage in a second pane, then drag, copy and paste, or press <kbd>F5</kbd> to
copy either way. Files open where they are, so there is nothing to upload after you save.
For now you can only look at, open and copy these files: you can't rename, move or delete
them, or copy from one local folder to another. Copying a file from storage over a local
one replaces it, and the app asks first. Hidden files are not shown in a folder, but they
are copied along with it. A file marked **Online only** has its content in a service such as iCloud or
OneDrive, and is downloaded to your computer when you open, preview or copy it. Folder
sizes are counted when you choose **Info**. On a Mac, the system may ask whether the app
can use your Desktop, Documents and Downloads folders and external drives.

**Interrupted transfers.** If the connection drops, the app keeps trying for a couple
of minutes and goes on where it stopped. You can also **Pause** an upload or download
and **Resume** it later, even after closing the app: unfinished transfers come back as
paused the next time you open it. A file that has changed in the meantime starts again
from the beginning. Copies between accounts and downloads of earlier versions also start
again when resumed. Parts of an unfinished upload stay with the storage service until you
resume or cancel it. Azure drops them after a week; on S3 they are kept, and charged for,
until then. While a download is unfinished you will see a file ending in `.part` next to
where it will be saved.

**Work in several panes.** Choose a layout of one to four panes at the top of the
window. Drag items onto a pane, folder or breadcrumb:

| Drag | Result |
|---|---|
| Within the same container | Moves |
| To another container or account | Copies |
| Holding <kbd>Shift</kbd> (or <kbd>⌘</kbd> on a Mac) | Always moves |
| Holding <kbd>Option</kbd> / <kbd>Alt</kbd> after you start dragging | Always copies |
| Holding <kbd>Option</kbd> / <kbd>Alt</kbd> before you start dragging | Drags the files out to Finder or Explorer |

**Copy between accounts.** Drag from one pane to another, or copy and paste.
Storage services can't send files to each other, so each file passes through your
computer: it uses your connection both ways, and needs free disk space while it is
copied. Progress is shown under **Transfers**. When you move files, each original is
deleted only after its copy has been checked. If anything looks wrong, both are kept
and the transfer says why.

**Compare folders.** Open the two folders in two panes and choose **Compare**. The app
lists the files that are missing in the other folder, have a different size there, or
were changed after the copy there was made, subfolders included. Missing files are ticked
for you. Tick any others you want, then choose **Copy**. Copying a file that is already
there replaces it. Files that are only in the other folder are listed and left alone;
**Swap** compares the other way round. The comparison goes by names, sizes and dates and
does not look inside the files, so a change that keeps the size can be missed if the copy
there is newer.

**Sync a folder.** Open the folder in storage and choose **Sync**, then choose a folder on
your computer and the direction: upload changes from this computer, or download changes to
it. **Check** lists what is new or changed, subfolders included, and nothing is transferred
until you confirm. The app remembers the pair, so the next time you only need **Check**.

- A sync goes one way and never deletes anything. Files that are only on the receiving side
  are listed and left alone.
- A file that was changed last on the receiving side, and has another size there, is listed
  separately and not ticked, because syncing would undo that change.
- It goes by names, sizes and dates and does not look inside the files. A change that keeps
  the size can be missed if the copy on the receiving side is newer.
- It runs when you ask for it, not by itself.
- Empty folders, links to other places, and system files such as `.DS_Store` are left out.

**Speed limits and notifications.** Under **Settings** (the gear button) you can limit
how fast the app uploads and downloads, from 0.1 MB/s. A limit counts for all transfers
together and also applies to those already running. The app tells you when transfers
finish if they took more than 10 seconds and you are working in another app. macOS asks
once whether to allow this; you can change it in System Settings under **Notifications**.

**Edit a file.** Double-click it to open it in its usual app. When you save, Azure
Blob Client asks whether to upload the change, and checks whether the stored file
has changed in the meantime.

**Rename many files.** Select them, then choose **Rename**. You can replace text in the
names, add text before or after them, or give them a name with a number, in the order
they are listed. Type `001` as the first number to get 001, 002 and so on. You see the
new names before anything happens, and file extensions stay as they are. If a new name is
already in use, nothing is renamed. Swapping names between the selected files works.

**Edit file details (Azure and S3).** Right-click files or folders and choose **Edit
Details** to change the content type, other headers, metadata and tags. With several
files or a folder, you fill in only what should change, and the rest stays as it is.

- Metadata names end up in lower case.
- Azure accounts with a hierarchical namespace have no tags.
- S3 can only change headers and metadata by writing the file again. That changes the
  file's date and, in a bucket with versioning, keeps the file as it was as a version.

**Share a link.** Select a file and choose **Share**. The link lets people view and
download the file, not change it.

| Storage | Who can use the link | Lasts up to |
|---|---|---|
| Azure, added with an account key | Anyone who has it | 90 days |
| Azure, signed in with Entra ID | Anyone who has it | 7 days |
| Azure, added with a SAS | Links can't be made | – |
| Amazon S3 | Anyone who has it | 7 days |
| OneDrive, SharePoint (folders too) | Anyone who has it, or only your organization | 90 days |

Treat a link like a password: whoever has it can use it until it expires, and the
app keeps no list of the links you made.

**Earlier versions.** Right-click a file and choose **Version History** to save a copy
of an earlier version or restore it. Restoring keeps the current contents as a
version too. The storage must be keeping versions: Azure needs blob versioning or
snapshots, and an S3 bucket needs versioning turned on.

**Access tiers (Azure).** Right-click files or folders and choose **Change Access
Tier**. Files in Archive can't be opened until you move them to another tier, which
can take up to 15 hours. Azure may charge for moving files between tiers.

**Delete and restore.** What happens depends on the storage:

| Storage | Deleted items |
|---|---|
| Azure, soft delete on | Tick **Show deleted** to restore them until the retention period ends |
| Azure, soft delete off | Gone permanently |
| Amazon S3 | Treated as permanent; the app can't bring back a deleted file |
| OneDrive, SharePoint | Go to the recycle bin; restore them on the web |

The app tells you which applies before it deletes anything.

**Close and quit.** Closing the window leaves the app running in the menu bar or
system tray. To stop it, choose **Quit** from that icon's menu.

## Keyboard shortcuts

| Action | macOS | Windows |
|---|---|---|
| Open | <kbd>⌘O</kbd> or <kbd>⌘↓</kbd> | <kbd>Enter</kbd> |
| Quick Look | <kbd>Space</kbd> | – |
| Up one folder | <kbd>⌘↑</kbd> | <kbd>Alt</kbd>+<kbd>↑</kbd> or <kbd>Backspace</kbd> |
| Rename | <kbd>Return</kbd> | <kbd>F2</kbd> |
| Properties | <kbd>⌘I</kbd> | <kbd>Alt</kbd>+<kbd>Enter</kbd> |
| Cut, copy, paste | <kbd>⌘X</kbd>, <kbd>⌘C</kbd>, <kbd>⌘V</kbd> | <kbd>Ctrl</kbd>+<kbd>X</kbd>, <kbd>C</kbd>, <kbd>V</kbd> |
| Paste as a move | <kbd>⌥⌘V</kbd> | – |
| Duplicate | <kbd>⌘D</kbd> | – |
| Copy to next pane | <kbd>F5</kbd> | <kbd>F5</kbd> |
| Move to next pane | <kbd>F6</kbd> | <kbd>F6</kbd> |
| Select all | <kbd>⌘A</kbd> | <kbd>Ctrl</kbd>+<kbd>A</kbd> |
| Filter or search | <kbd>⌘F</kbd> | <kbd>Ctrl</kbd>+<kbd>F</kbd> |
| Move through the grid | Arrow keys | Arrow keys |
| Clear selection | <kbd>Esc</kbd> | <kbd>Esc</kbd> |
| Delete | <kbd>⌘⌫</kbd> | <kbd>Delete</kbd> |

## Where your data is kept

- **Keys and sign-in tokens** are stored in the macOS Keychain or Windows
  Credential Manager, never in a file.
- **Account details without secrets**, such as names and addresses, are in
  `accounts.json` in the app's settings folder. On a Mac that is
  `~/Library/Application Support/com.azureblobclient.desktop/`.
- **Favourites and recent folders** are kept on your computer with the app's
  settings.
- **Thumbnails** are held in memory only, never saved.
- **Files you open** are copied to a cache folder on your computer and stay there
  until you clear it. You can change the folder or clear it under **Settings**
  (the gear button).

The app contacts the storage services you add, their sign-in pages and, to look for
updates, GitHub. The update check sends nothing about you, your accounts or your files,
though GitHub sees your IP address as any website does. You can turn it off in
**Settings**.

## Known limits

- Copying between accounts keeps a file's name and contents, but not its metadata,
  access tier or original date. Empty folders are not copied, and emptied folders
  may stay behind after a move.
- A filter or sort covers the first 10,000 items of a folder by itself. Choose
  **Load more** for the rest. A search shows up to 2,000 files.
- Thumbnails are made for the image types your system can show. HEIC and TIFF images get
  one on a Mac only.
- Restoring an earlier version in Azure puts the file in the account's default tier.
- The headers and metadata of S3 files over 5 GB can't be edited; tags can.
- Drives and document libraries can't be created or deleted from the app.
- OneDrive and SharePoint support has only been tested against a simulated service.
- Amazon S3 support has only been tested against a local S3-compatible server.
- **Sync** goes one way, runs only when you ask, and never deletes or renames anything: a
  file you renamed or moved is transferred again under its new name, and the old one stays.
- SharePoint can change the size of Office files when they are uploaded. A sync then lists
  them as changed there each time; leave them unticked.

If you try one of the less-tested services, please
[report how it went](https://github.com/davegarner/Azure-Files/issues).

## Troubleshooting

| Problem | What to try |
|---|---|
| macOS says the app is damaged or can't be opened | Run the `xattr` command under [Install](#macos) |
| macOS asks for keychain access after an update | Allow it. The app's signature changes with each version |
| Azure sign-in works, but access is refused | Check that you have a **Storage Blob Data** role. New role assignments can take several minutes to apply |
| Sign-in reports a redirect URI mismatch | Add `http://localhost` under **Mobile and desktop applications**, not **Web** |
| Sign-in says admin approval is required | Ask your Entra administrator to approve the permissions |
| Azure won't make a share link with your sign-in | Ask for a **Storage Blob Data** role, or **Storage Blob Delegator**, on the whole storage account |
| S3 can't list buckets | Enter the bucket name when you add the account |
| **Show deleted** shows no deleted files | Check that blob soft delete is turned on for the storage account |
| An update fails to install | Move the app to **Applications** and try again, or install the new version by hand |
| The app seems to be closed but is still running | Look for its icon in the menu bar or system tray |

## Build from source

The app is built with [Tauri 2](https://tauri.app), Rust and Svelte.

**You need:**

- The [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system
- The current stable [Rust](https://rustup.rs)
- [Node.js](https://nodejs.org) 22 or later

**Run it in development:**

```sh
git clone https://github.com/davegarner/Azure-Files.git
cd Azure-Files/app
npm ci
npm run tauri dev
```

**Build an installer**, from the `app` folder:

```sh
# Windows: .msi and setup.exe, in target/release/bundle/
npm run tauri build
```

```sh
# macOS, Apple silicon: .dmg, in target/aarch64-apple-darwin/release/bundle/dmg/
rustup target add aarch64-apple-darwin
npm run tauri build -- --target aarch64-apple-darwin \
  --config '{"bundle":{"macOS":{"signingIdentity":"-"}}}'
```

[RELEASING.md](docs/RELEASING.md) explains how releases and their updates are made.

For a Mac build that also runs on Intel, add the `x86_64-apple-darwin` target as
well and build with `--target universal-apple-darwin`. The `--config` option gives
the app a complete ad-hoc signature.

**Run the checks:**

```sh
cargo test -p azure-blob-core     # from the repository root
cd app && npm run check           # type-check the interface
```

Tests that need a local Azurite or S3 server are skipped by default. The comments
at the top of [azurite.rs](crates/core/tests/azurite.rs) and
[s3.rs](crates/core/tests/s3.rs) explain how to run them.

To find your way around the code, start with
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## License

Copyright (c) 2026 Dave Garner

Azure Blob Client is free software, licensed under the
[GNU General Public License, version 3](LICENSE). You may use, copy, change and
share it, including commercially. If you distribute it or a modified version, you
must pass on the same rights and make the source code available under the same
license.

It comes with **no warranty**, to the extent permitted by law. See the
[license](LICENSE) for details.

The libraries it uses keep their own licenses.
