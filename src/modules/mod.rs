pub mod default_apps;
pub mod edge;
pub mod fonts;
pub mod programs;
pub mod sharepoint;
pub mod taskbar;
pub mod users;

use crate::model::MachineSnapshot;
use crate::util;
use anyhow::Result;
use chrono::Utc;
use std::path::Path;

pub type LogFn<'a> = &'a mut dyn FnMut(String);

pub fn scan_system(assets_dir: Option<&Path>, log: LogFn<'_>) -> Result<MachineSnapshot> {
    let mut snap = MachineSnapshot::default();
    snap.timestamp = Utc::now();
    snap.os_version = util::get_os_version();

    log("Scanne Programme (winget, Chocolatey, Windows-Registry)...".into());
    snap.programs = programs::collect(log);

    log("Scanne Taskleiste & Explorer-Einstellungen...".into());
    snap.taskbar = taskbar::collect(assets_dir, log);

    log("Scanne Standardprogramme (Dateizuordnungen & Protokolle)...".into());
    snap.default_apps = default_apps::collect(assets_dir, log);

    log("Scanne Microsoft Edge-Profile...".into());
    snap.edge_profiles = edge::collect(assets_dir, log);

    log("Scanne installierte Schriftarten...".into());
    snap.fonts = fonts::collect(assets_dir, log);

    log("Scanne lokale Windows-Benutzerkonten...".into());
    snap.users = users::collect(log);

    log("Scanne synchronisierte SharePoint- & OneDrive-Bibliotheken...".into());
    snap.sharepoint = sharepoint::collect(log);

    log("System-Scan abgeschlossen.".into());
    Ok(snap)
}
