use crate::model::{FontEntry, FontsSnapshot};
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::RegKey;

const FONTS_REG_PATH: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";

fn user_fonts_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Microsoft").join("Windows").join("Fonts"))
}

fn system_fonts_dir() -> PathBuf {
    PathBuf::from(r"C:\Windows\Fonts")
}

/// Built-in Windows font filename prefixes to avoid bloating backups with standard OS fonts.
fn is_standard_windows_font(file_name: &str) -> bool {
    let lower = file_name.to_lowercase();
    const STANDARD_PREFIXES: &[&str] = &[
        "arial", "bahnschrift", "calibri", "cambria", "candara", "comic", "consola",
        "constan", "corbel", "cour", "ebrima", "framd", "gabriola", "gadugi", "georgia",
        "himalaya", "impact", "inkfree", "javatext", "leela", "lucon", "l_10646",
        "malgun", "marlett", "micross", "mingliu", "mmrtext", "monbaiti", "msgothic",
        "msjh", "msyh", "msyi", "mvboli", "ntailu", "pala", "phagspa", "segmdl2",
        "segoe", "simsun", "sitka", "sylfaen", "symbol", "tahoma", "taile", "times",
        "trebuc", "verdana", "webdings", "wingding", "yu goth", "yugoth", "holomdl2",
        "sanss", "cascadia", "aptos",
    ];
    STANDARD_PREFIXES.iter().any(|p| lower.starts_with(p))
}

pub fn collect(assets_dir: Option<&Path>, log: LogFn<'_>) -> FontsSnapshot {
    let mut snap = FontsSnapshot::default();

    // 1. User-installed fonts (HKCU)
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(FONTS_REG_PATH) {
        for (name, val) in key.enum_values().flatten() {
            let raw_path = val.to_string();
            let path = PathBuf::from(&raw_path);
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw_path)
                .to_string();

            let mut backed_up = false;
            if let Some(assets) = assets_dir {
                let src = if path.is_absolute() {
                    path.clone()
                } else if let Some(ufd) = user_fonts_dir() {
                    ufd.join(&file_name)
                } else {
                    path.clone()
                };
                let dst = assets.join("fonts").join(&file_name);
                backed_up = util::copy_file_if_exists(&src, &dst).unwrap_or(false);
            }

            snap.user_fonts.push(FontEntry {
                display_name: name,
                file_name,
                is_user_font: true,
                backed_up,
            });
        }
    }

    // 2. Custom system fonts (HKLM, excluding standard Windows fonts)
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let sys_dir = system_fonts_dir();
    if let Ok(key) = hklm.open_subkey(FONTS_REG_PATH) {
        for (name, val) in key.enum_values().flatten() {
            let raw = val.to_string();
            let path = PathBuf::from(&raw);
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw)
                .to_string();

            if is_standard_windows_font(&file_name) {
                continue;
            }
            let ext = Path::new(&file_name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                continue;
            }

            let mut backed_up = false;
            if let Some(assets) = assets_dir {
                let src = if path.is_absolute() {
                    path.clone()
                } else {
                    sys_dir.join(&file_name)
                };
                let dst = assets.join("fonts").join(&file_name);
                backed_up = util::copy_file_if_exists(&src, &dst).unwrap_or(false);
            }

            snap.system_custom_fonts.push(FontEntry {
                display_name: name,
                file_name,
                is_user_font: false,
                backed_up,
            });
        }
    }

    snap.user_fonts.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    snap.system_custom_fonts.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));

    log(format!(
        "  Schriftarten: {} Benutzer-Schriftarten, {} benutzerdefinierte System-Schriftarten.",
        snap.user_fonts.len(),
        snap.system_custom_fonts.len()
    ));
    snap
}

pub fn restore_font(entry: &FontEntry, assets_dir: &Path, log: LogFn<'_>) -> Result<()> {
    let src = assets_dir.join("fonts").join(&entry.file_name);
    if !src.exists() {
        anyhow::bail!("Schriftart-Datei '{}' fehlt im Assets-Ordner", entry.file_name);
    }

    let Some(dst_dir) = user_fonts_dir() else {
        anyhow::bail!("Benutzer-Fonts-Ordner nicht ermittelbar");
    };
    std::fs::create_dir_all(&dst_dir)?;
    let dst = dst_dir.join(&entry.file_name);
    std::fs::copy(&src, &dst)?;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(FONTS_REG_PATH)?;
    let dst_str = dst.to_string_lossy().to_string();
    key.set_value(&entry.display_name, &dst_str)?;

    log(format!("  [OK] Schriftart installiert (Benutzer): {}", entry.display_name));
    Ok(())
}
