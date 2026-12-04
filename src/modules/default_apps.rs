use crate::model::DefaultAppsSnapshot;
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use std::path::Path;
use winreg::enums::*;
use winreg::RegKey;

const TRACKED_EXTENSIONS: &[&str] = &[
    ".pdf", ".txt", ".md", ".json", ".xml", ".csv", ".html", ".htm",
    ".jpg", ".jpeg", ".png", ".gif", ".webp", ".svg", ".bmp",
    ".mp3", ".wav", ".flac", ".mp4", ".mkv", ".avi", ".mov",
    ".zip", ".7z", ".rar", ".tar",
    ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx",
    ".rs", ".py", ".js", ".ts", ".cs", ".cpp", ".ps1",
];

const TRACKED_PROTOCOLS: &[&str] = &["http", "https", "mailto", "ftp", "tel"];

pub fn collect(assets_dir: Option<&Path>, log: LogFn<'_>) -> DefaultAppsSnapshot {
    let mut snap = DefaultAppsSnapshot::default();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    // 1. Read FileExts UserChoice
    if let Ok(exts) = hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts") {
        for &ext in TRACKED_EXTENSIONS {
            let uc_path = format!(r"{}\UserChoice", ext);
            if let Ok(uc) = exts.open_subkey(&uc_path) {
                if let Ok(prog_id) = uc.get_value::<String, _>("ProgId") {
                    if !prog_id.is_empty() {
                        snap.file_associations.insert(ext.to_string(), prog_id);
                    }
                }
            }
        }
    }

    // 2. Read UrlAssociations UserChoice
    if let Ok(urls) = hkcu.open_subkey(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations") {
        for &proto in TRACKED_PROTOCOLS {
            let uc_path = format!(r"{}\UserChoice", proto);
            if let Ok(uc) = urls.open_subkey(&uc_path) {
                if let Ok(prog_id) = uc.get_value::<String, _>("ProgId") {
                    if !prog_id.is_empty() {
                        snap.url_associations.insert(proto.to_string(), prog_id);
                    }
                }
            }
        }
    }

    // 3. Export DISM XML if assets_dir provided (requires admin; degrades gracefully)
    if let Some(assets) = assets_dir {
        let xml_path = assets.join("default_apps.xml");
        if let Some(parent) = xml_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let arg = format!("/Export-DefaultAppAssociations:{}", xml_path.display());
        if let Ok(out) = util::run_hidden("dism", &["/Online", &arg]) {
            if out.status.success() && xml_path.exists() {
                snap.has_dism_xml = true;
                log("  Standardprogramme: DISM XML erfolgreich exportiert.".into());
            } else {
                log("  Standardprogramme: DISM-Export übersprungen (benötigt Administratorrechte) – Registry-Zuordnungen wurden gesichert.".into());
            }
        }
    }

    log(format!(
        "  Standardprogramme: {} Dateiendungen, {} Protokolle erkannt.",
        snap.file_associations.len(),
        snap.url_associations.len()
    ));
    snap
}

pub fn restore(assets_dir: Option<&Path>, log: LogFn<'_>) -> Result<()> {
    let Some(assets) = assets_dir else {
        anyhow::bail!("Kein Assets-Ordner angegeben.");
    };
    let xml_path = assets.join("default_apps.xml");
    if !xml_path.exists() {
        log("  [INFO] Keine default_apps.xml im Backup gefunden. Windows schützt UserChoice-Hashes pro Benutzer; für automatischen Import bitte Backup als Administrator erstellen.".into());
        return Ok(());
    }

    let arg = format!("/Import-DefaultAppAssociations:{}", xml_path.display());
    let out = util::run_hidden("dism", &["/Online", &arg])?;
    if out.status.success() {
        log("  [OK] Standardprogramme via DISM importiert (gilt für neue/synchronisierte Zuordnungen).".into());
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.lines().last().unwrap_or("DISM-Fehler (Admin erforderlich)").to_string()
        };
        log(format!("  [WARNUNG] DISM-Import fehlgeschlagen: {}", msg));
        anyhow::bail!("DISM Import fehlgeschlagen: {}", msg)
    }
}
