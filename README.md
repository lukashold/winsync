# WinSync – Windows Backup, Migration & Two-Way Sync (Rust + GUI)

*Read this in other languages: [Deutsch](README.de.md)*

**WinSync** is a native Windows desktop application written in **Rust** (using `eframe` / `egui`) that backs up your installed apps, taskbar & Explorer settings, default app associations, Microsoft Edge profiles, custom fonts, and local Windows user accounts — and restores or two-way syncs them across multiple Windows PCs.

Instead of manually reinstalling dozens of apps and re-configuring Windows every time you switch machines or keep a desktop and laptop in sync, WinSync captures your machine state, installs open-source/available software automatically via **winget** and **Chocolatey**, exports a clean checklist for everything else, and lets you resolve differences between computers with a visual diff UI.

---

## Key Features

### 1. Installed Programs (`winget`, `Chocolatey` & Manual Checklist)
- Exports installed packages via **`winget export`** and **`choco list`**.
- Scans the Windows Registry (`HKLM`/`HKCU` Uninstall keys) and automatically filters out programs already managed by `winget` or `Chocolatey`.
- Remaining/proprietary apps are collected into a **Manual List** and exported as a readable Markdown table (`manuelle_programme.md`).
- Automatically installs missing packages via `winget install` and `choco install` during restore or sync.

### 2. Taskbar & Windows Explorer
- Backs up and restores registry preferences under `Explorer\Advanced` and `Search` (taskbar alignment, widgets, chat, task view button, file extensions, hidden files, etc.).
- Copies pinned taskbar shortcuts (`.lnk` from `User Pinned\TaskBar`) and the `Taskband` layout binary, with an option to restart `explorer.exe` after restoring.

### 3. Default Apps (File & URL Associations)
- Captures file extension associations (`.pdf`, `.txt`, `.jpg`, `.mp4`, `.zip`, Office, code files, etc.) and URL protocols (`http`, `https`, `mailto`, …) from `HKCU`.
- Exports and imports `default_apps.xml` via **DISM** when running with Administrator privileges.

### 4. Microsoft Edge Profiles
- Detects all profiles from `Local State` (`Default`, `Profile 1`, …), counts bookmarks, lists installed extensions, and backs up/restores `Bookmarks` and `Preferences`.
- *Note:* Encrypted passwords and cookies are bound to Windows DPAPI keys per machine/user; continue using Edge Sync or a password manager for credentials.

### 5. Fonts
- Backs up user-installed fonts (`HKCU`) and custom system fonts (`HKLM`, filtering out built-in Windows fonts) and installs missing `.ttf`/`.otf`/`.ttc` files on the target PC.

### 6. Local Windows User Accounts
- Reads local user accounts and their group memberships (`Administrators`, `Users`, etc.) via PowerShell (`Get-LocalUser` / `Get-LocalGroupMember`).
- Recreates missing accounts on the target machine with a configurable initial password and matching group memberships (requires Administrator mode).

### 7. Synced SharePoint & OneDrive Document Libraries
- Detects all synced SharePoint Team Sites and OneDrive libraries from Windows Registry (`HKCU\Software\SyncEngines\Providers\OneDrive`) enriched with `siteId`, `webId`, `listId`, and titles from OneDrive's configuration files.
- Builds direct **1-click `odopen://sync/?...` links** so missing SharePoint libraries can be re-synced directly in the OneDrive client on a new PC without hunting through SharePoint in the browser.
- Exports a readable `sharepoint_bibliotheken.md` overview inside the Sync folder and `.winsync.zip` profile archives.

---

## Three Ways to Back Up & Sync

1. **Two-Way Sync Folder** *(OneDrive, Nextcloud, NAS, or USB drive)*
   - Compares **This PC (Local)** against the shared sync folder.
   - Displays every item's status (**Only Local**, **Only in Sync Folder**, **Different**, **In Sync**) with one-click presets (*Two-Way Merge*, *Pull All*, *Push All*) or per-item selection.
2. **Direct Wi-Fi / LAN Sync (PC-to-PC on the same network)**
   - Automatic peer discovery on the local network via UDP broadcast (port `47890`) or manual IP entry.
   - 6-digit PIN-authenticated direct TCP transfer (port `47891`): start sharing on PC A, enter the PIN on PC B, and pull/compare directly without cloud storage or a USB stick.
3. **Portable Profile Archives (`.winsync.zip`)**
   - **Save Profile (`.zip`)** bundles `snapshot.json`, `manuelle_programme.md`, and all assets into a single portable archive.
   - **Import Profile (`.zip`)** extracts any saved profile on another PC and jumps straight to the Sync & Diff view.

---

## Project Structure

```text
src/
├── main.rs            # Entry point, GUI bootstrap & CLI `--scan-test`
├── app.rs             # Native egui/eframe desktop UI & background workers
├── model.rs           # Serde data model for MachineSnapshot
├── sync.rs            # Two-way diff, conflict resolution & sync execution
├── lan.rs             # Wi-Fi/LAN UDP discovery & PIN-secured TCP transfer
├── profile.rs         # Portable .winsync.zip export & import
├── util.rs            # Windows helpers (admin check, hidden CLI, PowerShell)
└── modules/
    ├── programs.rs    # winget, Chocolatey & Registry program scanner/installer
    ├── taskbar.rs     # Taskbar, Explorer settings & pinned shortcuts
    ├── default_apps.rs# File/URL associations & DISM XML export/import
    ├── edge.rs        # Microsoft Edge profiles, bookmarks & extensions
    ├── fonts.rs       # User & custom system fonts
    └── users.rs       # Local Windows user accounts & groups
```

---

## Build & Run

Requirements: Windows 10/11, Rust toolchain (`winget` / optional `choco`).

```powershell
# Run unit tests
cargo test

# Launch the desktop GUI
cargo run

# Build an optimized standalone executable (target\release\winsync.exe)
cargo build --release

# Quick headless system scan check
cargo run -- --scan-test
```

For full functionality (Chocolatey installs, DISM default apps, creating local Windows users), use the built-in **"Als Admin neu starten"** button in the top bar to relaunch with Administrator privileges.
