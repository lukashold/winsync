#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod lan;
mod model;
mod modules;
mod profile;
mod sync;
mod util;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Allow quick headless self-test via CLI flag `--scan-test`
    if std::env::args().any(|a| a == "--scan-test") {
        let mut log = |m: String| println!("{}", m);
        match modules::scan_system(None, &mut log) {
            Ok(snap) => {
                println!(
                    "OK: PC={}, winget={}, choco={}, manual={}, taskbar_keys={}, default_apps={}, edge_profiles={}, user_fonts={}, custom_sys_fonts={}, users={}, sharepoint={}",
                    snap.machine_name,
                    snap.programs.winget_packages.len(),
                    snap.programs.choco_packages.len(),
                    snap.programs.manual_programs.len(),
                    snap.taskbar.registry_dwords.len(),
                    snap.default_apps.file_associations.len(),
                    snap.edge_profiles.profiles.len(),
                    snap.fonts.user_fonts.len(),
                    snap.fonts.system_custom_fonts.len(),
                    snap.users.accounts.len(),
                    snap.sharepoint.libraries.len()
                );
                return Ok(());
            }
            Err(e) => {
                eprintln!("Scan-Fehler: {}", e);
                std::process::exit(1);
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([860.0, 560.0])
            .with_title("WinSync – Windows Backup, Migration & Sync"),
        ..Default::default()
    };

    eframe::run_native(
        "WinSync",
        options,
        Box::new(|cc| Ok(Box::new(app::WinSyncApp::new(cc)))),
    )
}
