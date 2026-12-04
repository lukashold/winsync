# WinSync – Windows Backup, Migration & Sync (Rust + GUI)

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

---

## Drei Wege zum Sichern & Synchronisieren

1. **Zwei-Wege-Sync über einen Sync-Ordner** *(z. B. OneDrive, Nextcloud, NAS, USB-Stick)*
   - Vergleicht den lokalen PC gegen den gespeicherten Sync-Stand.
   - Zeigt pro Eintrag den Status (**Nur Lokal**, **Nur im Sync-Ordner**, **Unterschiedlich**, **Synchron**) und erlaubt Vorlagen (*Beidseitig zusammenführen*, *Pull*, *Push*) oder Einzelauswahl pro Eintrag.
2. **WLAN / LAN Direkt-Sync (PC zu PC im selben Netzwerk)**
   - Automatische PC-Erkennung im selben WLAN per UDP-Broadcast (Port `47890`) oder manuelle IP-Eingabe.
   - PIN-gesicherte Direktübertragung per TCP (Port `47891`) – einfach auf PC A **„WLAN-Freigabe starten“** klicken, 6-stellige PIN auf PC B eingeben und direkt vergleichen & synchronisieren.
3. **Tragbare Profil-Archive (`.winsync.zip`)**
   - **„Profil speichern (.zip)“** packt Snapshot, `manuelle_programme.md` und alle Assets in eine einzelne `.winsync.zip`-Datei.
   - **„Profil importieren (.zip)“** lädt das Archiv auf einem anderen PC und öffnet direkt den Sync-Vergleich.

---

## Projektstruktur

```text
src/
├── main.rs            # Einstiegspunkt, GUI-Start & CLI `--scan-test`
├── app.rs             # Native egui/eframe Desktop-Oberfläche & Hintergrund-Worker
├── model.rs           # Serde-Datenmodell für MachineSnapshot
├── sync.rs            # Zwei-Wege-Diff, Konflikt-Auswahl & Merge/Ausführung
├── lan.rs             # WLAN/LAN UDP-Discovery & PIN-gesicherter TCP-Transfer
├── profile.rs         # Portabler .winsync.zip Export & Import
├── util.rs            # Windows-Hilfsfunktionen (Admin-Check, Hidden-CLI, PowerShell)
└── modules/
    ├── programs.rs    # winget, Chocolatey & Registry-Programme
    ├── taskbar.rs     # Taskleiste, Explorer-Einstellungen & angepinnte Shortcuts
    ├── default_apps.rs# Dateizuordnungen, Protokolle & DISM XML
    ├── edge.rs        # Microsoft Edge-Profile, Lesezeichen & Erweiterungen
    ├── fonts.rs       # Benutzer- & benutzerdefinierte System-Schriftarten
    └── users.rs       # Lokale Windows-Benutzerkonten & Gruppen
```

---

## Build & Start

Voraussetzungen: Windows 10/11, Rust-Toolchain (inkl. `winget` / optional `choco`).

```powershell
# Tests ausführen
cargo test

# GUI starten
cargo run

# Optimierte Einzel-EXE bauen (target\release\winsync.exe)
cargo build --release

# Schneller Konsolen-Scan-Test ohne GUI
cargo run -- --scan-test
```

Für volle Funktionalität (Chocolatey-Installationen, DISM-Standardprogramme, Anlegen neuer Windows-Benutzer) kann das Programm direkt über den Button **„Als Admin neu starten“** in der Kopfzeile mit Administratorrechten gestartet werden.
