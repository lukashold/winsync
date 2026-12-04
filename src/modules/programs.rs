use crate::model::{ChocoPackage, ManualProgram, ProgramsSnapshot, WingetPackage};
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Deserialize)]
struct WingetExportFile {
    #[serde(rename = "Sources", default)]
    sources: Vec<WingetSource>,
}

#[derive(Deserialize)]
struct WingetSource {
    #[serde(rename = "SourceDetails")]
    details: Option<WingetSourceDetails>,
    #[serde(rename = "Packages", default)]
    packages: Vec<WingetExportPkg>,
}

#[derive(Deserialize)]
struct WingetSourceDetails {
    #[serde(rename = "Name", default)]
    name: String,
}

#[derive(Deserialize)]
struct WingetExportPkg {
    #[serde(rename = "PackageIdentifier")]
    package_identifier: String,
    #[serde(rename = "Version", default)]
    version: String,
}

pub fn collect(log: LogFn<'_>) -> ProgramsSnapshot {
    let mut snap = ProgramsSnapshot::default();

    // 1. Winget
    if let Ok(out) = util::run_hidden("winget", &["--version"]) {
        if out.status.success() {
            snap.winget_available = true;
            match collect_winget() {
                Ok(pkgs) => {
                    log(format!("  winget: {} Pakete erkannt.", pkgs.len()));
                    snap.winget_packages = pkgs;
                }
                Err(e) => log(format!("  winget Warnung: {}", e)),
            }
        }
    }

    // 2. Chocolatey
    if let Ok(out) = util::run_hidden("choco", &["--version"]) {
        if out.status.success() {
            snap.choco_available = true;
            match collect_choco() {
                Ok(pkgs) => {
                    log(format!("  Chocolatey: {} Pakete erkannt.", pkgs.len()));
                    snap.choco_packages = pkgs;
                }
                Err(e) => log(format!("  Chocolatey Warnung: {}", e)),
            }
        }
    }

    // 3. Registry installed programs (filtered against winget & choco)
    let all_reg = collect_registry_programs();
    let known_tokens = build_known_tokens(&snap.winget_packages, &snap.choco_packages);

    let mut manual = Vec::new();
    let mut seen_names = HashSet::new();
    for prog in all_reg {
        let lower = prog.display_name.to_lowercase();
        if seen_names.contains(&lower) {
            continue;
        }
        seen_names.insert(lower.clone());

        let matched = known_tokens.iter().any(|tok| {
            tok.len() >= 4 && (lower.contains(tok) || tok.contains(&lower))
        });

        if !matched {
            manual.push(prog);
        }
    }

    manual.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    log(format!(
        "  Manuelle / nicht über winget/choco erfasste Programme: {}.",
        manual.len()
    ));
    snap.manual_programs = manual;
    snap
}

fn collect_winget() -> Result<Vec<WingetPackage>> {
    let tmp_path = std::env::temp_dir().join("winsync_winget_export.json");
    let _ = std::fs::remove_file(&tmp_path);
    let tmp_str = tmp_path.to_string_lossy().to_string();

    let out = util::run_hidden(
        "winget",
        &[
            "export",
            "-o",
            &tmp_str,
            "--include-versions",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
    )?;

    if !tmp_path.exists() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("winget export hat keine Datei erzeugt ({})", stderr.trim());
    }

    let content = std::fs::read_to_string(&tmp_path)?;
    let _ = std::fs::remove_file(&tmp_path);

    let parsed: WingetExportFile = serde_json::from_str(&content)?;
    let mut packages = Vec::new();
    for src in parsed.sources {
        let src_name = src
            .details
            .map(|d| d.name)
            .unwrap_or_else(|| "winget".to_string());
        for p in src.packages {
            let pretty_name = p
                .package_identifier
                .split('.')
                .last()
                .unwrap_or(&p.package_identifier)
                .to_string();
            packages.push(WingetPackage {
                id: p.package_identifier,
                name: pretty_name,
                version: p.version,
                source: src_name.clone(),
            });
        }
    }
    packages.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    Ok(packages)
}

fn collect_choco() -> Result<Vec<ChocoPackage>> {
    // choco v2+ removed --local-only, uses `choco list --limit-output`
    let out = util::run_hidden("choco", &["list", "--limit-output"])?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut packages = Vec::new();

    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() || !line.contains('|') {
            continue;
        }
        let mut parts = line.splitn(2, '|');
        if let (Some(id), Some(ver)) = (parts.next(), parts.next()) {
            let id = id.trim();
            if id.eq_ignore_ascii_case("chocolatey") {
                continue;
            }
            packages.push(ChocoPackage {
                id: id.to_string(),
                version: ver.trim().to_string(),
            });
        }
    }

    packages.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    Ok(packages)
}

fn collect_registry_programs() -> Vec<ManualProgram> {
    let mut list = Vec::new();
    let hives = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", "Machine"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            "Machine",
        ),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", "User"),
    ];

    for (hive, path, scope) in hives {
        let root = RegKey::predef(hive);
        let Ok(uninst) = root.open_subkey(path) else {
            continue;
        };
        for sub_name in uninst.enum_keys().flatten() {
            let Ok(sub) = uninst.open_subkey(&sub_name) else {
                continue;
            };
            let display_name: String = sub.get_value("DisplayName").unwrap_or_default();
            let display_name = display_name.trim().to_string();
            if display_name.is_empty() {
                continue;
            }
            // Skip system components & Windows updates
            let sys_comp: u32 = sub.get_value("SystemComponent").unwrap_or(0);
            if sys_comp == 1 {
                continue;
            }
            let parent_key: String = sub.get_value("ParentKeyName").unwrap_or_default();
            if !parent_key.is_empty() {
                continue;
            }

            let publisher: String = sub.get_value("Publisher").unwrap_or_default();
            let version: String = sub.get_value("DisplayVersion").unwrap_or_default();
            let install_location: String = sub.get_value("InstallLocation").unwrap_or_default();

            list.push(ManualProgram {
                display_name,
                publisher,
                version,
                install_location,
                scope: scope.to_string(),
            });
        }
    }
    list
}

fn build_known_tokens(winget: &[WingetPackage], choco: &[ChocoPackage]) -> Vec<String> {
    let mut tokens = Vec::new();
    for w in winget {
        tokens.push(w.id.to_lowercase());
        for part in w.id.split('.') {
            let p = part.trim().to_lowercase();
            if p.len() >= 4 {
                tokens.push(p);
            }
        }
    }
    for c in choco {
        tokens.push(c.id.to_lowercase());
        let cleaned = c.id.replace('-', " ").to_lowercase();
        if cleaned.len() >= 4 {
            tokens.push(cleaned);
        }
    }
    tokens
}

pub fn install_winget_package(id: &str, log: LogFn<'_>) -> Result<()> {
    log(format!("Installiere via winget: {} ...", id));
    let out = util::run_hidden(
        "winget",
        &[
            "install",
            "--id",
            id,
            "--exact",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ],
    )?;
    if out.status.success() {
        log(format!("  [OK] winget Paket installiert: {}", id));
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.lines().last().unwrap_or("Unbekannter Fehler").to_string()
        };
        log(format!("  [FEHLER] winget {}: {}", id, msg));
        anyhow::bail!("winget install {} fehlgeschlagen: {}", id, msg)
    }
}

pub fn install_choco_package(id: &str, log: LogFn<'_>) -> Result<()> {
    log(format!("Installiere via Chocolatey: {} ...", id));
    let out = util::run_hidden("choco", &["install", id, "-y", "--no-progress"])?;
    if out.status.success() {
        log(format!("  [OK] Chocolatey Paket installiert: {}", id));
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.lines().last().unwrap_or("Unbekannter Fehler").to_string()
        };
        log(format!("  [FEHLER] choco {}: {}", id, msg));
        anyhow::bail!("choco install {} fehlgeschlagen: {}", id, msg)
    }
}

pub fn export_manual_list_markdown(programs: &[ManualProgram], path: &Path) -> Result<()> {
    let mut md = String::from("# Manuell zu installierende Programme\n\n");
    md.push_str("| Programm | Hersteller | Version | Bereich |\n");
    md.push_str("|---|---|---|---|\n");
    for p in programs {
        md.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            p.display_name.replace('|', "/"),
            p.publisher.replace('|', "/"),
            p.version.replace('|', "/"),
            p.scope
        ));
    }
    std::fs::write(path, md)?;
    Ok(())
}
