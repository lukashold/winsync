# WinSync – Windows Backup, Migration & Sync (Rust + GUI)

*In anderen Sprachen lesen: [English](README.md)*

**WinSync** ist ein natives Windows-Desktop-Programm in **Rust** (mit `eframe` / `egui`-Oberfläche), das Programme, Windows-Einstellungen, Taskleiste, Standardprogramme, Microsoft Edge-Profile, Schriftarten und lokale Windows-Benutzerkonten sichert, auf einem anderen Computer automatisch wieder einrichtet und unterschiedliche Stände zwischen mehreren PCs synchronisiert.

---

## Funktionsumfang

### 1. Programme (`winget`, `Chocolatey` & Manuelle Liste)
- Erkennt installierte Pakete über **`winget export`** und **`choco list`**.
- Liest zusätzlich alle installierten Programme aus der Windows-Registry (`Uninstall`-Schlüssel) aus und filtert alles heraus, was bereits über `winget` oder `Chocolatey` abgedeckt ist.
- Übrige / proprietäre Programme landen in einer **Manuellen Liste** und werden automatisch als lesbare Markdown-Tabelle (`manuelle_programme.md`) mitgespeichert.
- Beim Einrichten oder Synchronisieren werden fehlende Pakete automatisch per `winget install` bzw. `choco install` installiert.

### 2. Taskleiste & Windows-Explorer
- Sichert und überträgt Registry-Einstellungen aus `Explorer\Advanced` und `Search` (z. B. Taskleisten-Ausrichtung, Widgets, Chat, Taskansicht, Dateierweiterungen, versteckte Dateien).
- Sichert angepinnte Verknüpfungen (`.lnk`) aus `User Pinned\TaskBar` sowie das `Taskband`-Layout und kann den Windows-Explorer nach der Wiederherstellung direkt neu starten.

### 3. Standardprogramme (Dateizuordnungen & Protokolle)
- Erfasst Dateiendungen (`.pdf`, `.txt`, `.jpg`, `.mp4`, `.zip`, Office, Code-Dateien usw.) und URL-Protokolle (`http`, `https`, `mailto`, …) aus `HKCU`.
- Exportiert und importiert zusätzlich `default_apps.xml` über **DISM** (im Administrator-Modus).

### 4. Microsoft Edge-Profile
- Erkennt alle Profile aus `Local State` (`Default`, `Profile 1`, …), zählt Lesezeichen, listet installierte Erweiterungen und sichert/restauriert `Bookmarks` und `Preferences`.
- *Hinweis:* Verschlüsselte Passwörter und Cookies sind unter Windows per DPAPI geräte-/benutzergebunden – dafür sollte weiterhin Edge Sync oder ein Passwortmanager verwendet werden.

### 5. Schriftarten (Fonts)
- Sichert Benutzer-Schriftarten (`HKCU`) sowie benutzerdefinierte System-Schriftarten (`HKLM`, Standard-Windows-Fonts werden herausgefiltert) und installiert fehlende `.ttf`/`.otf`/`.ttc`-Dateien auf dem Ziel-PC.

### 6. Lokale Windows-Benutzerkonten
- Erfasst lokale Windows-Konten inklusive Gruppenzugehörigkeiten (`Administrators`, `Users`, …) über PowerShell (`Get-LocalUser` / `Get-LocalGroupMember`).
- Legt fehlende Benutzerkonten auf dem Ziel-PC im Administrator-Modus mit einem frei wählbaren Start-Passwort und den passenden Gruppen wieder an.

### 7. Synchronisierte SharePoint- & OneDrive-Bibliotheken
- Erkennt alle synchronisierten SharePoint-Teamsites und OneDrive-Bibliotheken aus der Windows-Registry (`HKCU\Software\SyncEngines\Providers\OneDrive`) inklusive `siteId`, `webId` und `listId` aus den OneDrive-Konfigurationsdateien.
- Erzeugt direkte **1-Klick-`odopen://sync/?...`-Links**, um fehlende SharePoint-Bibliotheken auf einem neuen PC direkt im OneDrive-Client zu synchronisieren, und exportiert zusätzlich `sharepoint_bibliotheken.md`.

---

## Drei Wege zum Sichern & Synchronisieren

1. **Zwei-Wege-Sync über einen Sync-Ordner** *(z. B. OneDrive, Nextcloud, NAS, USB-Stick)*
2. **WLAN / LAN Direkt-Sync (PC zu PC im selben Netzwerk)** mit automatischer Suche (UDP `47890`) und PIN-gesicherter Direktübertragung (TCP `47891`)
3. **Tragbare Profil-Archive (`.winsync.zip`)** zum einfachen Exportieren und Importieren auf anderen Computern

---

## Build & Start

```powershell
cargo test
cargo run
cargo build --release
```
