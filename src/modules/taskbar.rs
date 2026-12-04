use crate::model::TaskbarSnapshot;
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const ADVANCED_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const SEARCH_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const TASKBAND_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband";

const TRACKED_ADVANCED_DWORDS: &[&str] = &[
    "TaskbarAl",           // 0 = Links, 1 = Zentriert (Win 11)
    "TaskbarDa",           // Widgets-Button (0/1)
    "TaskbarMn",           // Chat-Button (0/1)
    "ShowTaskViewButton",  // Aktive Anwendungen Button
    "TaskbarSi",           // Taskleistengröße
    "TaskbarGlomLevel",    // Schaltflächen gruppieren
    "MMTaskbarEnabled",    // Taskleiste auf mehreren Bildschirmen
    "MMTaskbarMode",       // Anzeige auf mehreren Bildschirmen
    "HideFileExt",         // Dateierweiterungen ausblenden
    "Hidden",              // Versteckte Dateien anzeigen (1=ja, 2=nein)
    "LaunchTo",            // Explorer starten in (1=Dieser PC, 2=Start)
    "TaskbarAutoHideInTabletMode",
];

fn pinned_taskbar_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|appdata| {
        appdata
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar")
    })
}

pub fn collect(assets_dir: Option<&Path>, log: LogFn<'_>) -> TaskbarSnapshot {
    let mut snap = TaskbarSnapshot::default();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    // 1. Explorer\Advanced DWORDs
    if let Ok(adv) = hkcu.open_subkey(ADVANCED_PATH) {
        for &name in TRACKED_ADVANCED_DWORDS {
            if let Ok(val) = adv.get_value::<u32, _>(name) {
                snap.registry_dwords
                    .insert(format!("Advanced\\{}", name), val);
            }
        }
    }

    // 2. SearchboxTaskbarMode
    if let Ok(search) = hkcu.open_subkey(SEARCH_PATH) {
        if let Ok(val) = search.get_value::<u32, _>("SearchboxTaskbarMode") {
            snap.registry_dwords
                .insert("Search\\SearchboxTaskbarMode".into(), val);
        }
    }

    // 3. Taskband Favorites binary
    if let Ok(tb) = hkcu.open_subkey(TASKBAND_PATH) {
        if let Ok(raw) = tb.get_raw_value("Favorites") {
            snap.taskband_favorites_b64 = Some(BASE64.encode(&raw.bytes));
        }
    }

    // 4. Pinned .lnk shortcuts
    if let Some(dir) = pinned_taskbar_dir() {
        if dir.exists() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file() {
                        if let Some(fname) = path.file_name().and_then(|n| n.to_str()) {
                            snap.pinned_shortcuts.push(fname.to_string());
                            if let Some(assets) = assets_dir {
                                let dst = assets.join("taskbar").join(fname);
                                let _ = util::copy_file_if_exists(&path, &dst);
                            }
                        }
                    }
                }
            }
        }
    }
    snap.pinned_shortcuts.sort();

    log(format!(
        "  Taskleiste: {} Registry-Werte, {} angepinnte Verknüpfungen.",
        snap.registry_dwords.len(),
        snap.pinned_shortcuts.len()
    ));
    snap
}

pub fn restore(
    snap: &TaskbarSnapshot,
    assets_dir: Option<&Path>,
    restart_explorer: bool,
    log: LogFn<'_>,
) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (adv, _) = hkcu.create_subkey(ADVANCED_PATH)?;
    let (search, _) = hkcu.create_subkey(SEARCH_PATH)?;

    for (key, &val) in &snap.registry_dwords {
        if let Some(name) = key.strip_prefix("Advanced\\") {
            adv.set_value(name, &val)?;
        } else if let Some(name) = key.strip_prefix("Search\\") {
            search.set_value(name, &val)?;
        }
    }
    log(format!(
        "  [OK] {} Taskleisten-/Explorer-Einstellungen angewendet.",
        snap.registry_dwords.len()
    ));

    // Restore pinned shortcuts
    if let (Some(assets), Some(target_dir)) = (assets_dir, pinned_taskbar_dir()) {
        let src_dir = assets.join("taskbar");
        if src_dir.exists() {
            std::fs::create_dir_all(&target_dir)?;
            let mut copied = 0usize;
            for fname in &snap.pinned_shortcuts {
                let src = src_dir.join(fname);
                let dst = target_dir.join(fname);
                if util::copy_file_if_exists(&src, &dst).unwrap_or(false) {
                    copied += 1;
                }
            }
            log(format!("  [OK] {} angepinnte Verknüpfungen kopiert.", copied));
        }
    }

    // Restore Taskband Favorites binary if present
    if let Some(b64) = &snap.taskband_favorites_b64 {
        if let Ok(bytes) = BASE64.decode(b64) {
            if let Ok((tb, _)) = hkcu.create_subkey(TASKBAND_PATH) {
                let reg_val = RegValue {
                    bytes,
                    vtype: REG_BINARY,
                };
                let _ = tb.set_raw_value("Favorites", &reg_val);
                log("  [OK] Taskband-Layout wiederhergestellt.".into());
            }
        }
    }

    if restart_explorer {
        log("  Starte Windows Explorer neu, um Taskleisten-Änderungen zu übernehmen...".into());
        let _ = util::run_powershell("Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue; Start-Process explorer");
    }

    Ok(())
}

pub fn restore_single_dword(key: &str, val: u32) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Some(name) = key.strip_prefix("Advanced\\") {
        let (adv, _) = hkcu.create_subkey(ADVANCED_PATH)?;
        adv.set_value(name, &val)?;
    } else if let Some(name) = key.strip_prefix("Search\\") {
        let (search, _) = hkcu.create_subkey(SEARCH_PATH)?;
        search.set_value(name, &val)?;
    }
    Ok(())
}
