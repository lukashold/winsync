use crate::model::*;
use crate::modules::{self, LogFn};
use anyhow::{Context, Result};
use chrono::Utc;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncCategory {
    Winget,
    Chocolatey,
    ManualProgram,
    Taskbar,
    DefaultApps,
    EdgeProfile,
    Fonts,
    Users,
    SharePoint,
}

impl SyncCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Winget => "winget",
            Self::Chocolatey => "Chocolatey",
            Self::ManualProgram => "Manuelle Liste",
            Self::Taskbar => "Taskleiste",
            Self::DefaultApps => "Standardprogramme",
            Self::EdgeProfile => "Edge-Profile",
            Self::Fonts => "Schriftarten",
            Self::Users => "Windows-Benutzer",
            Self::SharePoint => "SharePoint / OneDrive",
        }
    }

    pub const ALL: &'static [SyncCategory] = &[
        Self::Winget,
        Self::Chocolatey,
        Self::ManualProgram,
        Self::Taskbar,
        Self::DefaultApps,
        Self::EdgeProfile,
        Self::Fonts,
        Self::Users,
        Self::SharePoint,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffStatus {
    OnlyLocal,
    OnlyRemote,
    Different,
    InSync,
}

impl DiffStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::OnlyLocal => "Nur Lokal",
            Self::OnlyRemote => "Nur im Sync-Ordner",
            Self::Different => "Unterschiedlich",
            Self::InSync => "Synchron",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAction {
    PushToSync,
    PullToLocal,
    Skip,
}

impl SyncAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::PushToSync => "Push -> Sync",
            Self::PullToLocal => "<- Pull auf PC",
            Self::Skip => "Überspringen",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SyncItem {
    pub key: String,
    pub category: SyncCategory,
    pub label: String,
    pub local_value: Option<String>,
    pub remote_value: Option<String>,
    pub status: DiffStatus,
    pub action: SyncAction,
}

pub fn save_snapshot_to_dir(snap: &MachineSnapshot, sync_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(sync_dir)?;
    let machines_dir = sync_dir.join("machines");
    std::fs::create_dir_all(&machines_dir)?;

    let json = serde_json::to_string_pretty(snap)?;
    let main_path = sync_dir.join("snapshot.json");
    std::fs::write(&main_path, &json)
        .with_context(|| format!("Konnte {} nicht schreiben", main_path.display()))?;

    let machine_file = machines_dir.join(format!("{}.json", sanitize_filename(&snap.machine_name)));
    let _ = std::fs::write(&machine_file, &json);

    let manual_md = sync_dir.join("manuelle_programme.md");
    let _ = modules::programs::export_manual_list_markdown(&snap.programs.manual_programs, &manual_md);

    let sp_md = sync_dir.join("sharepoint_bibliotheken.md");
    let _ = modules::sharepoint::export_markdown(&snap.sharepoint.libraries, &sp_md);

    Ok(main_path)
}

pub fn load_snapshot_from_dir(sync_dir: &Path) -> Result<MachineSnapshot> {
    let main_path = sync_dir.join("snapshot.json");
    let text = std::fs::read_to_string(&main_path)
        .with_context(|| format!("Kein Backup gefunden unter {}", main_path.display()))?;
    let snap: MachineSnapshot = serde_json::from_str(&text)
        .with_context(|| format!("Ungültige Snapshot-Datei: {}", main_path.display()))?;
    Ok(snap)
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

pub fn compute_diff(local: &MachineSnapshot, remote: &MachineSnapshot) -> Vec<SyncItem> {
    let mut items = Vec::new();

    // 1. Winget packages
    let local_wg: BTreeMap<String, &WingetPackage> = local
        .programs
        .winget_packages
        .iter()
        .map(|p| (p.id.to_lowercase(), p))
        .collect();
    let remote_wg: BTreeMap<String, &WingetPackage> = remote
        .programs
        .winget_packages
        .iter()
        .map(|p| (p.id.to_lowercase(), p))
        .collect();
    let wg_keys: BTreeSet<&String> = local_wg.keys().chain(remote_wg.keys()).collect();
    for k in wg_keys {
        match (local_wg.get(k), remote_wg.get(k)) {
            (Some(l), Some(r)) => {
                let status = if l.version == r.version {
                    DiffStatus::InSync
                } else {
                    DiffStatus::Different
                };
                items.push(SyncItem {
                    key: l.id.clone(),
                    category: SyncCategory::Winget,
                    label: l.id.clone(),
                    local_value: Some(l.version.clone()),
                    remote_value: Some(r.version.clone()),
                    status,
                    action: SyncAction::Skip,
                });
            }
            (Some(l), None) => items.push(SyncItem {
                key: l.id.clone(),
                category: SyncCategory::Winget,
                label: l.id.clone(),
                local_value: Some(l.version.clone()),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.id.clone(),
                category: SyncCategory::Winget,
                label: r.id.clone(),
                local_value: None,
                remote_value: Some(r.version.clone()),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    // 2. Chocolatey packages
    let local_ch: BTreeMap<String, &ChocoPackage> = local
        .programs
        .choco_packages
        .iter()
        .map(|p| (p.id.to_lowercase(), p))
        .collect();
    let remote_ch: BTreeMap<String, &ChocoPackage> = remote
        .programs
        .choco_packages
        .iter()
        .map(|p| (p.id.to_lowercase(), p))
        .collect();
    let ch_keys: BTreeSet<&String> = local_ch.keys().chain(remote_ch.keys()).collect();
    for k in ch_keys {
        match (local_ch.get(k), remote_ch.get(k)) {
            (Some(l), Some(r)) => {
                let status = if l.version == r.version {
                    DiffStatus::InSync
                } else {
                    DiffStatus::Different
                };
                items.push(SyncItem {
                    key: l.id.clone(),
                    category: SyncCategory::Chocolatey,
                    label: l.id.clone(),
                    local_value: Some(l.version.clone()),
                    remote_value: Some(r.version.clone()),
                    status,
                    action: SyncAction::Skip,
                });
            }
            (Some(l), None) => items.push(SyncItem {
                key: l.id.clone(),
                category: SyncCategory::Chocolatey,
                label: l.id.clone(),
                local_value: Some(l.version.clone()),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.id.clone(),
                category: SyncCategory::Chocolatey,
                label: r.id.clone(),
                local_value: None,
                remote_value: Some(r.version.clone()),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    // 3. Manual programs (informational + list merge)
    let local_man: BTreeMap<String, &ManualProgram> = local
        .programs
        .manual_programs
        .iter()
        .map(|p| (p.display_name.to_lowercase(), p))
        .collect();
    let remote_man: BTreeMap<String, &ManualProgram> = remote
        .programs
        .manual_programs
        .iter()
        .map(|p| (p.display_name.to_lowercase(), p))
        .collect();
    let man_keys: BTreeSet<&String> = local_man.keys().chain(remote_man.keys()).collect();
    for k in man_keys {
        match (local_man.get(k), remote_man.get(k)) {
            (Some(l), Some(r)) => items.push(SyncItem {
                key: l.display_name.clone(),
                category: SyncCategory::ManualProgram,
                label: l.display_name.clone(),
                local_value: Some(l.version.clone()),
                remote_value: Some(r.version.clone()),
                status: if l.version == r.version {
                    DiffStatus::InSync
                } else {
                    DiffStatus::Different
                },
                action: SyncAction::Skip,
            }),
            (Some(l), None) => items.push(SyncItem {
                key: l.display_name.clone(),
                category: SyncCategory::ManualProgram,
                label: l.display_name.clone(),
                local_value: Some(l.version.clone()),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.display_name.clone(),
                category: SyncCategory::ManualProgram,
                label: r.display_name.clone(),
                local_value: None,
                remote_value: Some(r.version.clone()),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::Skip, // Manual install cannot be automated
            }),
            (None, None) => {}
        }
    }

    // 4. Taskbar registry settings
    let tb_keys: BTreeSet<&String> = local
        .taskbar
        .registry_dwords
        .keys()
        .chain(remote.taskbar.registry_dwords.keys())
        .collect();
    for k in tb_keys {
        let lv = local.taskbar.registry_dwords.get(k);
        let rv = remote.taskbar.registry_dwords.get(k);
        let (status, default_act) = match (lv, rv) {
            (Some(a), Some(b)) if a == b => (DiffStatus::InSync, SyncAction::Skip),
            (Some(_), Some(_)) => (DiffStatus::Different, SyncAction::Skip),
            (Some(_), None) => (DiffStatus::OnlyLocal, SyncAction::PushToSync),
            (None, Some(_)) => (DiffStatus::OnlyRemote, SyncAction::PullToLocal),
            (None, None) => continue,
        };
        items.push(SyncItem {
            key: k.clone(),
            category: SyncCategory::Taskbar,
            label: k.clone(),
            local_value: lv.map(|v| v.to_string()),
            remote_value: rv.map(|v| v.to_string()),
            status,
            action: default_act,
        });
    }

    // 5. Default apps (file & url associations)
    let ext_keys: BTreeSet<&String> = local
        .default_apps
        .file_associations
        .keys()
        .chain(remote.default_apps.file_associations.keys())
        .collect();
    for k in ext_keys {
        let lv = local.default_apps.file_associations.get(k);
        let rv = remote.default_apps.file_associations.get(k);
        let (status, default_act) = match (lv, rv) {
            (Some(a), Some(b)) if a == b => (DiffStatus::InSync, SyncAction::Skip),
            (Some(_), Some(_)) => (DiffStatus::Different, SyncAction::Skip),
            (Some(_), None) => (DiffStatus::OnlyLocal, SyncAction::PushToSync),
            (None, Some(_)) => (DiffStatus::OnlyRemote, SyncAction::PullToLocal),
            (None, None) => continue,
        };
        items.push(SyncItem {
            key: format!("ext:{}", k),
            category: SyncCategory::DefaultApps,
            label: format!("Dateityp {}", k),
            local_value: lv.cloned(),
            remote_value: rv.cloned(),
            status,
            action: default_act,
        });
    }

    // 6. Edge profiles
    let local_edge: BTreeMap<&str, &EdgeProfile> = local
        .edge_profiles
        .profiles
        .iter()
        .map(|p| (p.directory.as_str(), p))
        .collect();
    let remote_edge: BTreeMap<&str, &EdgeProfile> = remote
        .edge_profiles
        .profiles
        .iter()
        .map(|p| (p.directory.as_str(), p))
        .collect();
    let edge_keys: BTreeSet<&str> = local_edge.keys().chain(remote_edge.keys()).copied().collect();
    for k in edge_keys {
        match (local_edge.get(k), remote_edge.get(k)) {
            (Some(l), Some(r)) => {
                let ldesc = format!("{} ({} Lesez., {} Erw.)", l.display_name, l.bookmarks_count, l.extensions.len());
                let rdesc = format!("{} ({} Lesez., {} Erw.)", r.display_name, r.bookmarks_count, r.extensions.len());
                let status = if ldesc == rdesc {
                    DiffStatus::InSync
                } else {
                    DiffStatus::Different
                };
                items.push(SyncItem {
                    key: k.to_string(),
                    category: SyncCategory::EdgeProfile,
                    label: format!("Edge: {} [{}]", l.display_name, k),
                    local_value: Some(ldesc),
                    remote_value: Some(rdesc),
                    status,
                    action: SyncAction::Skip,
                });
            }
            (Some(l), None) => items.push(SyncItem {
                key: k.to_string(),
                category: SyncCategory::EdgeProfile,
                label: format!("Edge: {} [{}]", l.display_name, k),
                local_value: Some(format!("{} Lesezeichen", l.bookmarks_count)),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: k.to_string(),
                category: SyncCategory::EdgeProfile,
                label: format!("Edge: {} [{}]", r.display_name, k),
                local_value: None,
                remote_value: Some(format!("{} Lesezeichen", r.bookmarks_count)),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    // 7. Fonts (user + custom system)
    let local_fonts: BTreeMap<String, &FontEntry> = local
        .fonts
        .user_fonts
        .iter()
        .chain(local.fonts.system_custom_fonts.iter())
        .map(|f| (f.file_name.to_lowercase(), f))
        .collect();
    let remote_fonts: BTreeMap<String, &FontEntry> = remote
        .fonts
        .user_fonts
        .iter()
        .chain(remote.fonts.system_custom_fonts.iter())
        .map(|f| (f.file_name.to_lowercase(), f))
        .collect();
    let font_keys: BTreeSet<&String> = local_fonts.keys().chain(remote_fonts.keys()).collect();
    for k in font_keys {
        match (local_fonts.get(k), remote_fonts.get(k)) {
            (Some(l), Some(_)) => items.push(SyncItem {
                key: l.file_name.clone(),
                category: SyncCategory::Fonts,
                label: l.display_name.clone(),
                local_value: Some(l.file_name.clone()),
                remote_value: Some(l.file_name.clone()),
                status: DiffStatus::InSync,
                action: SyncAction::Skip,
            }),
            (Some(l), None) => items.push(SyncItem {
                key: l.file_name.clone(),
                category: SyncCategory::Fonts,
                label: l.display_name.clone(),
                local_value: Some(l.file_name.clone()),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.file_name.clone(),
                category: SyncCategory::Fonts,
                label: r.display_name.clone(),
                local_value: None,
                remote_value: Some(r.file_name.clone()),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    // 8. Windows Users (non-builtin)
    let local_users: BTreeMap<String, &WindowsUserAccount> = local
        .users
        .accounts
        .iter()
        .filter(|u| !u.is_builtin)
        .map(|u| (u.name.to_lowercase(), u))
        .collect();
    let remote_users: BTreeMap<String, &WindowsUserAccount> = remote
        .users
        .accounts
        .iter()
        .filter(|u| !u.is_builtin)
        .map(|u| (u.name.to_lowercase(), u))
        .collect();
    let user_keys: BTreeSet<&String> = local_users.keys().chain(remote_users.keys()).collect();
    for k in user_keys {
        match (local_users.get(k), remote_users.get(k)) {
            (Some(l), Some(r)) => {
                let lg = l.groups.join(", ");
                let rg = r.groups.join(", ");
                items.push(SyncItem {
                    key: l.name.clone(),
                    category: SyncCategory::Users,
                    label: format!("Benutzer: {}", l.name),
                    local_value: Some(lg.clone()),
                    remote_value: Some(rg.clone()),
                    status: if lg == rg {
                        DiffStatus::InSync
                    } else {
                        DiffStatus::Different
                    },
                    action: SyncAction::Skip,
                });
            }
            (Some(l), None) => items.push(SyncItem {
                key: l.name.clone(),
                category: SyncCategory::Users,
                label: format!("Benutzer: {}", l.name),
                local_value: Some(l.groups.join(", ")),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.name.clone(),
                category: SyncCategory::Users,
                label: format!("Benutzer: {}", r.name),
                local_value: None,
                remote_value: Some(r.groups.join(", ")),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    // 9. SharePoint / OneDrive libraries
    let local_sp: BTreeMap<String, &SharePointLibrary> = local
        .sharepoint
        .libraries
        .iter()
        .map(|l| (l.url_namespace.to_lowercase(), l))
        .collect();
    let remote_sp: BTreeMap<String, &SharePointLibrary> = remote
        .sharepoint
        .libraries
        .iter()
        .map(|l| (l.url_namespace.to_lowercase(), l))
        .collect();
    let sp_keys: BTreeSet<&String> = local_sp.keys().chain(remote_sp.keys()).collect();
    for k in sp_keys {
        match (local_sp.get(k), remote_sp.get(k)) {
            (Some(l), Some(_)) => items.push(SyncItem {
                key: l.url_namespace.clone(),
                category: SyncCategory::SharePoint,
                label: format!("{} ({})", l.site_title, l.library_type),
                local_value: Some("Gesynct".into()),
                remote_value: Some("Gesynct".into()),
                status: DiffStatus::InSync,
                action: SyncAction::Skip,
            }),
            (Some(l), None) => items.push(SyncItem {
                key: l.url_namespace.clone(),
                category: SyncCategory::SharePoint,
                label: format!("{} ({})", l.site_title, l.library_type),
                local_value: Some(l.url_namespace.clone()),
                remote_value: None,
                status: DiffStatus::OnlyLocal,
                action: SyncAction::PushToSync,
            }),
            (None, Some(r)) => items.push(SyncItem {
                key: r.url_namespace.clone(),
                category: SyncCategory::SharePoint,
                label: format!("{} ({})", r.site_title, r.library_type),
                local_value: None,
                remote_value: Some(r.url_namespace.clone()),
                status: DiffStatus::OnlyRemote,
                action: SyncAction::PullToLocal,
            }),
            (None, None) => {}
        }
    }

    items
}

pub fn execute_sync(
    items: &[SyncItem],
    local: &MachineSnapshot,
    remote: &MachineSnapshot,
    sync_dir: &Path,
    new_user_password: &str,
    log: LogFn<'_>,
) -> Result<MachineSnapshot> {
    let assets_dir = sync_dir.join("assets");
    let mut updated_remote = remote.clone();
    let mut pushed_any = false;
    let mut pulled_taskbar = false;
    let mut pulled_default_apps = false;

    for item in items {
        match item.action {
            SyncAction::Skip => continue,
            SyncAction::PullToLocal => match item.category {
                SyncCategory::Winget => {
                    let _ = modules::programs::install_winget_package(&item.key, log);
                }
                SyncCategory::Chocolatey => {
                    let _ = modules::programs::install_choco_package(&item.key, log);
                }
                SyncCategory::ManualProgram => {
                    log(format!(
                        "  [MANUELL] '{}' muss manuell installiert werden.",
                        item.label
                    ));
                }
                SyncCategory::Taskbar => {
                    if let Some(&val) = remote.taskbar.registry_dwords.get(&item.key) {
                        if let Err(e) = modules::taskbar::restore_single_dword(&item.key, val) {
                            log(format!("  [FEHLER] Taskleiste {}: {}", item.key, e));
                        } else {
                            log(format!("  [OK] Taskleiste {} = {}", item.key, val));
                            pulled_taskbar = true;
                        }
                    }
                }
                SyncCategory::DefaultApps => {
                    pulled_default_apps = true;
                }
                SyncCategory::EdgeProfile => {
                    if let Err(e) = modules::edge::restore_profile(&item.key, &assets_dir, log) {
                        log(format!("  [FEHLER] Edge-Profil {}: {}", item.key, e));
                    }
                }
                SyncCategory::Fonts => {
                    if let Some(font) = remote
                        .fonts
                        .user_fonts
                        .iter()
                        .chain(remote.fonts.system_custom_fonts.iter())
                        .find(|f| f.file_name.eq_ignore_ascii_case(&item.key))
                    {
                        if let Err(e) = modules::fonts::restore_font(font, &assets_dir, log) {
                            log(format!("  [FEHLER] Schriftart {}: {}", font.display_name, e));
                        }
                    }
                }
                SyncCategory::Users => {
                    if let Some(acc) = remote
                        .users
                        .accounts
                        .iter()
                        .find(|u| u.name.eq_ignore_ascii_case(&item.key))
                    {
                        if let Err(e) =
                            modules::users::create_local_user(acc, new_user_password, log)
                        {
                            log(format!("  [FEHLER] Benutzer {}: {}", acc.name, e));
                        }
                    }
                }
                SyncCategory::SharePoint => {
                    if let Some(lib) = remote
                        .sharepoint
                        .libraries
                        .iter()
                        .find(|l| l.url_namespace.eq_ignore_ascii_case(&item.key))
                    {
                        if let Err(e) = modules::sharepoint::trigger_sync_library(lib, log) {
                            log(format!("  [FEHLER] SharePoint {}: {}", lib.site_title, e));
                        }
                    }
                }
            },
            SyncAction::PushToSync => {
                pushed_any = true;
                match item.category {
                    SyncCategory::Winget => {
                        if let Some(pkg) = local
                            .programs
                            .winget_packages
                            .iter()
                            .find(|p| p.id.eq_ignore_ascii_case(&item.key))
                        {
                            updated_remote
                                .programs
                                .winget_packages
                                .retain(|p| !p.id.eq_ignore_ascii_case(&item.key));
                            updated_remote.programs.winget_packages.push(pkg.clone());
                            log(format!("  [PUSH] winget Paket hinzugefügt: {}", pkg.id));
                        }
                    }
                    SyncCategory::Chocolatey => {
                        if let Some(pkg) = local
                            .programs
                            .choco_packages
                            .iter()
                            .find(|p| p.id.eq_ignore_ascii_case(&item.key))
                        {
                            updated_remote
                                .programs
                                .choco_packages
                                .retain(|p| !p.id.eq_ignore_ascii_case(&item.key));
                            updated_remote.programs.choco_packages.push(pkg.clone());
                            log(format!("  [PUSH] Chocolatey Paket hinzugefügt: {}", pkg.id));
                        }
                    }
                    SyncCategory::ManualProgram => {
                        if let Some(prog) = local
                            .programs
                            .manual_programs
                            .iter()
                            .find(|p| p.display_name.eq_ignore_ascii_case(&item.key))
                        {
                            updated_remote
                                .programs
                                .manual_programs
                                .retain(|p| !p.display_name.eq_ignore_ascii_case(&item.key));
                            updated_remote.programs.manual_programs.push(prog.clone());
                            log(format!("  [PUSH] Manuelles Programm erfasst: {}", prog.display_name));
                        }
                    }
                    SyncCategory::Taskbar => {
                        if let Some(&val) = local.taskbar.registry_dwords.get(&item.key) {
                            updated_remote
                                .taskbar
                                .registry_dwords
                                .insert(item.key.clone(), val);
                            log(format!("  [PUSH] Taskleiste {} = {}", item.key, val));
                        }
                    }
                    SyncCategory::DefaultApps => {
                        if let Some(ext) = item.key.strip_prefix("ext:") {
                            if let Some(val) = local.default_apps.file_associations.get(ext) {
                                updated_remote
                                    .default_apps
                                    .file_associations
                                    .insert(ext.to_string(), val.clone());
                                log(format!("  [PUSH] Standardprogramm {} -> {}", ext, val));
                            }
                        }
                    }
                    SyncCategory::EdgeProfile => {
                        if let Some(prof) = local
                            .edge_profiles
                            .profiles
                            .iter()
                            .find(|p| p.directory == item.key)
                        {
                            // Refresh edge assets into sync folder
                            let _ = modules::edge::collect(Some(&assets_dir), log);
                            updated_remote
                                .edge_profiles
                                .profiles
                                .retain(|p| p.directory != item.key);
                            updated_remote.edge_profiles.profiles.push(prof.clone());
                            log(format!("  [PUSH] Edge-Profil gesichert: {}", prof.display_name));
                        }
                    }
                    SyncCategory::Fonts => {
                        if let Some(font) = local
                            .fonts
                            .user_fonts
                            .iter()
                            .chain(local.fonts.system_custom_fonts.iter())
                            .find(|f| f.file_name.eq_ignore_ascii_case(&item.key))
                        {
                            let _ = modules::fonts::collect(Some(&assets_dir), log);
                            if font.is_user_font {
                                updated_remote
                                    .fonts
                                    .user_fonts
                                    .retain(|f| !f.file_name.eq_ignore_ascii_case(&item.key));
                                updated_remote.fonts.user_fonts.push(font.clone());
                            } else {
                                updated_remote
                                    .fonts
                                    .system_custom_fonts
                                    .retain(|f| !f.file_name.eq_ignore_ascii_case(&item.key));
                                updated_remote.fonts.system_custom_fonts.push(font.clone());
                            }
                            log(format!("  [PUSH] Schriftart gesichert: {}", font.display_name));
                        }
                    }
                    SyncCategory::Users => {
                        if let Some(acc) = local
                            .users
                            .accounts
                            .iter()
                            .find(|u| u.name.eq_ignore_ascii_case(&item.key))
                        {
                            updated_remote
                                .users
                                .accounts
                                .retain(|u| !u.name.eq_ignore_ascii_case(&item.key));
                            updated_remote.users.accounts.push(acc.clone());
                            log(format!("  [PUSH] Windows-Benutzer gesichert: {}", acc.name));
                        }
                    }
                    SyncCategory::SharePoint => {
                        if let Some(lib) = local
                            .sharepoint
                            .libraries
                            .iter()
                            .find(|l| l.url_namespace.eq_ignore_ascii_case(&item.key))
                        {
                            updated_remote
                                .sharepoint
                                .libraries
                                .retain(|l| !l.url_namespace.eq_ignore_ascii_case(&item.key));
                            updated_remote.sharepoint.libraries.push(lib.clone());
                            log(format!(
                                "  [PUSH] SharePoint-Bibliothek gesichert: {}",
                                lib.site_title
                            ));
                        }
                    }
                }
            }
        }
    }

    if pulled_default_apps {
        let _ = modules::default_apps::restore(Some(&assets_dir), log);
    }

    if pulled_taskbar {
        log("  Hinweis: Starte Windows Explorer neu oder melde dich neu an, damit alle Taskleisten-Änderungen sichtbar werden.".into());
    }

    if pushed_any {
        updated_remote.timestamp = Utc::now();
        save_snapshot_to_dir(&updated_remote, sync_dir)?;
        log("  [OK] Aktualisierter Sync-Stand in snapshot.json gespeichert.".into());
    }

    Ok(updated_remote)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_diff_winget_and_taskbar() {
        let mut local = MachineSnapshot::default();
        local.programs.winget_packages.push(WingetPackage {
            id: "Git.Git".into(),
            name: "Git".into(),
            version: "2.45.0".into(),
            source: "winget".into(),
        });
        local.programs.winget_packages.push(WingetPackage {
            id: "Mozilla.Firefox".into(),
            name: "Firefox".into(),
            version: "130.0".into(),
            source: "winget".into(),
        });
        local.taskbar.registry_dwords.insert("Advanced\\TaskbarAl".into(), 0);

        let mut remote = MachineSnapshot::default();
        remote.programs.winget_packages.push(WingetPackage {
            id: "Git.Git".into(),
            name: "Git".into(),
            version: "2.46.0".into(),
            source: "winget".into(),
        });
        remote.programs.winget_packages.push(WingetPackage {
            id: "7zip.7zip".into(),
            name: "7zip".into(),
            version: "24.08".into(),
            source: "winget".into(),
        });
        remote.taskbar.registry_dwords.insert("Advanced\\TaskbarAl".into(), 1);

        let diff = compute_diff(&local, &remote);

        let git = diff.iter().find(|i| i.key == "Git.Git").unwrap();
        assert_eq!(git.status, DiffStatus::Different);

        let ff = diff.iter().find(|i| i.key == "Mozilla.Firefox").unwrap();
        assert_eq!(ff.status, DiffStatus::OnlyLocal);
        assert_eq!(ff.action, SyncAction::PushToSync);

        let sevenzip = diff.iter().find(|i| i.key == "7zip.7zip").unwrap();
        assert_eq!(sevenzip.status, DiffStatus::OnlyRemote);
        assert_eq!(sevenzip.action, SyncAction::PullToLocal);

        let tb = diff.iter().find(|i| i.key == "Advanced\\TaskbarAl").unwrap();
        assert_eq!(tb.status, DiffStatus::Different);
    }
}
