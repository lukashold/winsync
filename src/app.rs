use crate::lan::{self, LanPeer, LanServer};
use crate::model::MachineSnapshot;
use crate::modules;
use crate::profile;
use crate::sync::{self, DiffStatus, SyncAction, SyncCategory, SyncItem};
use crate::util;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Lan,
    Sync,
    Programs,
    Taskbar,
    DefaultApps,
    Edge,
    SharePoint,
    Fonts,
    Users,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgramsSubTab {
    Winget,
    Choco,
    Manual,
}

enum WorkerMsg {
    Log(String),
    ScanDone(Result<MachineSnapshot, String>),
    BackupDone(Result<(MachineSnapshot, PathBuf), String>),
    RemoteLoaded(Result<MachineSnapshot, String>),
    LanPeersFound(Vec<LanPeer>),
    LanFetched(Result<MachineSnapshot, String>),
    ProfileExported(Result<PathBuf, String>),
    ProfileImported(Result<MachineSnapshot, String>),
    SyncDone(Result<MachineSnapshot, String>),
    TaskFinished,
}

pub struct WinSyncApp {
    active_tab: Tab,
    programs_subtab: ProgramsSubTab,
    is_admin: bool,
    busy: bool,
    status_line: String,

    sync_dir: PathBuf,
    local_snapshot: Option<MachineSnapshot>,
    remote_snapshot: Option<MachineSnapshot>,
    diff_items: Vec<SyncItem>,

    // LAN / WLAN Sync state
    local_ips: Vec<String>,
    lan_server: Option<LanServer>,
    lan_shared_snap: Arc<Mutex<Option<MachineSnapshot>>>,
    lan_peers: Vec<LanPeer>,
    lan_target_ip: String,
    lan_target_port: u16,
    lan_target_pin: String,

    // Filters & inputs
    search_query: String,
    sync_filter_cat: Option<SyncCategory>,
    sync_only_diffs: bool,
    new_user_password: String,
    restart_explorer_on_restore: bool,

    logs: Vec<String>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
}

impl WinSyncApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = mpsc::channel();
        let default_sync_dir = dirs::document_dir()
            .unwrap_or_else(|| PathBuf::from(r"C:\"))
            .join("WinSyncBackup");

        let is_admin = util::is_elevated();
        let local_ips = lan::get_local_ipv4_addresses();

        Self {
            active_tab: Tab::Dashboard,
            programs_subtab: ProgramsSubTab::Winget,
            is_admin,
            busy: false,
            status_line: "Bereit. Klicke auf 'System scannen', um diesen PC zu analysieren.".into(),
            sync_dir: default_sync_dir,
            local_snapshot: None,
            remote_snapshot: None,
            diff_items: Vec::new(),
            local_ips,
            lan_server: None,
            lan_shared_snap: Arc::new(Mutex::new(None)),
            lan_peers: Vec::new(),
            lan_target_ip: String::new(),
            lan_target_port: lan::TRANSFER_PORT,
            lan_target_pin: String::new(),
            search_query: String::new(),
            sync_filter_cat: None,
            sync_only_diffs: true,
            new_user_password: "ChangeMe123!".into(),
            restart_explorer_on_restore: true,
            logs: vec![format!(
                "WinSync gestartet (Administrator: {}).",
                if is_admin { "Ja" } else { "Nein" }
            )],
            tx,
            rx,
        }
    }

    fn poll_worker(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::Log(line) => {
                    self.status_line = line.clone();
                    self.logs.push(line);
                }
                WorkerMsg::ScanDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(snap) => {
                            if let Ok(mut g) = self.lan_shared_snap.lock() {
                                *g = Some(snap.clone());
                            }
                            self.local_snapshot = Some(snap);
                            self.recompute_diff();
                            self.status_line = "System-Scan erfolgreich abgeschlossen.".into();
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] Scan: {}", e));
                            self.status_line = format!("Scan fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::BackupDone(res) => {
                    self.busy = false;
                    match res {
                        Ok((snap, path)) => {
                            if let Ok(mut g) = self.lan_shared_snap.lock() {
                                *g = Some(snap.clone());
                            }
                            self.local_snapshot = Some(snap.clone());
                            self.remote_snapshot = Some(snap);
                            self.recompute_diff();
                            let msg = format!("Backup gespeichert unter: {}", path.display());
                            self.logs.push(msg.clone());
                            self.status_line = msg;
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] Backup: {}", e));
                            self.status_line = format!("Backup fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::LanPeersFound(peers) => {
                    self.busy = false;
                    let count = peers.len();
                    self.lan_peers = peers;
                    self.status_line = format!(
                        "WLAN-Suche abgeschlossen: {} WinSync-PC(s) gefunden.",
                        count
                    );
                    self.logs.push(self.status_line.clone());
                }
                WorkerMsg::LanFetched(res) => {
                    self.busy = false;
                    match res {
                        Ok(snap) => {
                            let info = format!(
                                "WLAN-Sync: Stand von '{}' erfolgreich abgerufen!",
                                snap.machine_name
                            );
                            self.remote_snapshot = Some(snap);
                            self.recompute_diff();
                            self.active_tab = Tab::Sync;
                            self.logs.push(info.clone());
                            self.status_line = info;
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] WLAN-Abruf: {}", e));
                            self.status_line = format!("WLAN-Abruf fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::ProfileExported(res) => {
                    self.busy = false;
                    match res {
                        Ok(path) => {
                            let info = format!("Profil erfolgreich gespeichert: {}", path.display());
                            self.logs.push(info.clone());
                            self.status_line = info;
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] Profil-Export: {}", e));
                            self.status_line = format!("Profil-Export fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::ProfileImported(res) => {
                    self.busy = false;
                    match res {
                        Ok(snap) => {
                            let info = format!(
                                "Profil '{}' importiert! Du kannst es jetzt vergleichen & anwenden.",
                                snap.machine_name
                            );
                            self.remote_snapshot = Some(snap);
                            self.recompute_diff();
                            self.active_tab = Tab::Sync;
                            self.logs.push(info.clone());
                            self.status_line = info;
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] Profil-Import: {}", e));
                            self.status_line = format!("Profil-Import fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::RemoteLoaded(res) => {
                    self.busy = false;
                    match res {
                        Ok(snap) => {
                            let info = format!(
                                "Sync-Stand geladen: PC '{}' ({})",
                                snap.machine_name,
                                snap.timestamp.format("%Y-%m-%d %H:%M UTC")
                            );
                            self.remote_snapshot = Some(snap);
                            self.recompute_diff();
                            self.logs.push(info.clone());
                            self.status_line = info;
                        }
                        Err(e) => {
                            self.logs.push(format!("[INFO] {}", e));
                            self.status_line = e;
                        }
                    }
                }
                WorkerMsg::SyncDone(res) => {
                    self.busy = false;
                    match res {
                        Ok(updated_remote) => {
                            self.remote_snapshot = Some(updated_remote);
                            self.status_line =
                                "Synchronisation abgeschlossen. Starte ggf. erneut 'System scannen' zur Prüfung."
                                    .into();
                            self.logs.push(self.status_line.clone());
                        }
                        Err(e) => {
                            self.logs.push(format!("[FEHLER] Sync: {}", e));
                            self.status_line = format!("Sync fehlgeschlagen: {}", e);
                        }
                    }
                }
                WorkerMsg::TaskFinished => {
                    self.busy = false;
                }
            }
        }
    }

    fn recompute_diff(&mut self) {
        if let (Some(local), Some(remote)) = (&self.local_snapshot, &self.remote_snapshot) {
            self.diff_items = sync::compute_diff(local, remote);
        }
    }

    fn start_scan(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_line = "Scanne lokales System...".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |msg: String| {
                let _ = tx_log.send(WorkerMsg::Log(msg));
            };
            let res = modules::scan_system(None, &mut log).map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::ScanDone(res));
        });
    }

    fn start_full_backup(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_line = "Erstelle Voll-Backup in den Sync-Ordner...".into();
        let tx = self.tx.clone();
        let sync_dir = self.sync_dir.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |msg: String| {
                let _ = tx_log.send(WorkerMsg::Log(msg));
            };
            let assets_dir = sync_dir.join("assets");
            let res = modules::scan_system(Some(&assets_dir), &mut log)
                .and_then(|snap| {
                    let path = sync::save_snapshot_to_dir(&snap, &sync_dir)?;
                    Ok((snap, path))
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::BackupDone(res));
        });
    }

    fn start_load_remote(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        let sync_dir = self.sync_dir.clone();
        std::thread::spawn(move || {
            let res = sync::load_snapshot_from_dir(&sync_dir).map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::RemoteLoaded(res));
        });
    }

    fn start_execute_sync(&mut self) {
        if self.busy {
            return;
        }
        let (Some(local), Some(remote)) = (self.local_snapshot.clone(), self.remote_snapshot.clone())
        else {
            return;
        };
        let items = self.diff_items.clone();
        let sync_dir = self.sync_dir.clone();
        let pwd = self.new_user_password.clone();
        self.busy = true;
        self.status_line = "Führe Synchronisation aus...".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |msg: String| {
                let _ = tx_log.send(WorkerMsg::Log(msg));
            };
            let res = sync::execute_sync(&items, &local, &remote, &sync_dir, &pwd, &mut log)
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::SyncDone(res));
        });
    }

    fn start_lan_server(&mut self) {
        if self.lan_server.is_some() {
            return;
        }
        let tx = self.tx.clone();
        let on_log: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |m| {
            let _ = tx.send(WorkerMsg::Log(m));
        });
        match LanServer::start(
            lan::TRANSFER_PORT,
            self.sync_dir.clone(),
            self.lan_shared_snap.clone(),
            on_log,
        ) {
            Ok(srv) => {
                self.status_line = format!(
                    "WLAN-Freigabe aktiv auf Port {} – PIN: {}",
                    srv.port, srv.pin
                );
                self.lan_server = Some(srv);
            }
            Err(e) => {
                self.status_line = format!("WLAN-Server Fehler: {}", e);
                self.logs.push(self.status_line.clone());
            }
        }
    }

    fn stop_lan_server(&mut self) {
        if let Some(srv) = self.lan_server.take() {
            srv.stop();
            self.status_line = "WLAN-Freigabe beendet.".into();
        }
    }

    fn start_lan_discover(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_line = "Suche nach anderen WinSync-PCs im WLAN (3 Sek.)...".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let peers = lan::discover_peers(Duration::from_secs(3));
            let _ = tx.send(WorkerMsg::LanPeersFound(peers));
        });
    }

    fn start_lan_fetch(&mut self) {
        if self.busy {
            return;
        }
        let ip = self.lan_target_ip.clone();
        let port = self.lan_target_port;
        let pin = self.lan_target_pin.clone();
        let sync_dir = self.sync_dir.clone();
        self.busy = true;
        self.status_line = format!("Lade Stand von {}:{} ...", ip, port);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |m: String| {
                let _ = tx_log.send(WorkerMsg::Log(m));
            };
            let res = lan::fetch_from_peer(&ip, port, &pin, &sync_dir, &mut log)
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::LanFetched(res));
        });
    }

    fn start_lan_push(&mut self) {
        if self.busy {
            return;
        }
        let ip = self.lan_target_ip.clone();
        let port = self.lan_target_port;
        let pin = self.lan_target_pin.clone();
        let sync_dir = self.sync_dir.clone();
        let existing_local = self.local_snapshot.clone();
        self.busy = true;
        self.status_line = format!("Sende lokalen Stand an {}:{} ...", ip, port);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |m: String| {
                let _ = tx_log.send(WorkerMsg::Log(m));
            };
            let assets_dir = sync_dir.join("assets");
            let snap_res = match existing_local {
                Some(s) => Ok(s),
                None => modules::scan_system(Some(&assets_dir), &mut log),
            };
            match snap_res {
                Ok(snap) => {
                    if let Err(e) = lan::push_to_peer(&ip, port, &pin, &snap, &sync_dir, &mut log) {
                        let _ = tx.send(WorkerMsg::Log(format!("[FEHLER] WLAN-Push: {}", e)));
                    }
                }
                Err(e) => {
                    let _ = tx.send(WorkerMsg::Log(format!("[FEHLER] Scan vor Push: {}", e)));
                }
            }
            let _ = tx.send(WorkerMsg::TaskFinished);
        });
    }

    fn start_export_profile(&mut self, zip_path: PathBuf) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_line = format!("Exportiere Profil nach {} ...", zip_path.display());
        let tx = self.tx.clone();
        let sync_dir = self.sync_dir.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |m: String| {
                let _ = tx_log.send(WorkerMsg::Log(m));
            };
            let assets_dir = sync_dir.join("assets");
            let res = modules::scan_system(Some(&assets_dir), &mut log)
                .and_then(|snap| {
                    let _ = sync::save_snapshot_to_dir(&snap, &sync_dir);
                    profile::export_profile_zip(&snap, &assets_dir, &zip_path, &mut log)?;
                    Ok(zip_path)
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::ProfileExported(res));
        });
    }

    fn start_import_profile(&mut self, zip_path: PathBuf) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_line = format!("Importiere Profil aus {} ...", zip_path.display());
        let tx = self.tx.clone();
        let sync_dir = self.sync_dir.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |m: String| {
                let _ = tx_log.send(WorkerMsg::Log(m));
            };
            let res = profile::import_profile_zip(&zip_path, &sync_dir, &mut log)
                .map_err(|e| e.to_string());
            let _ = tx.send(WorkerMsg::ProfileImported(res));
        });
    }

    fn start_restore_taskbar(&mut self) {
        if self.busy {
            return;
        }
        let Some(remote) = self.remote_snapshot.clone() else {
            return;
        };
        let assets_dir = self.sync_dir.join("assets");
        let restart = self.restart_explorer_on_restore;
        self.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx_log = tx.clone();
            let mut log = |msg: String| {
                let _ = tx_log.send(WorkerMsg::Log(msg));
            };
            if let Err(e) =
                modules::taskbar::restore(&remote.taskbar, Some(&assets_dir), restart, &mut log)
            {
                let _ = tx.send(WorkerMsg::Log(format!("[FEHLER] Taskleiste: {}", e)));
            }
            let _ = tx.send(WorkerMsg::TaskFinished);
        });
    }
}

impl eframe::App for WinSyncApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker();
        if self.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // Top Bar
        egui::TopBottomPanel::top("top_panel").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("WinSync");
                ui.separator();

                ui.label("Sync-Ordner:");
                let mut dir_str = self.sync_dir.to_string_lossy().to_string();
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut dir_str)
                        .desired_width(280.0)
                        .hint_text("Pfad z. B. OneDrive\\WinSyncBackup"),
                );
                if resp.changed() {
                    self.sync_dir = PathBuf::from(dir_str);
                }
                if ui.button("Ordner wählen...").clicked() {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.sync_dir = folder;
                    }
                }

                ui.separator();
                if self.is_admin {
                    ui.colored_label(egui::Color32::from_rgb(80, 200, 120), "Admin: Aktiv");
                } else {
                    ui.colored_label(egui::Color32::from_rgb(230, 170, 50), "Standardbenutzer");
                    if ui
                        .button("Als Admin neu starten")
                        .on_hover_text("Erforderlich für Chocolatey, DISM-Standardprogramme und neue Windows-Benutzer")
                        .clicked()
                    {
                        if util::relaunch_as_admin().is_ok() {
                            std::process::exit(0);
                        }
                    }
                }
            });
            ui.add_space(4.0);
        });

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("bottom_panel").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.busy {
                    ui.spinner();
                }
                ui.label(&self.status_line);
            });
        });

        // Left Navigation Sidebar
        egui::SidePanel::left("nav_panel")
            .resizable(false)
            .default_width(185.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.selectable_value(&mut self.active_tab, Tab::Dashboard, "Uebersicht");
                ui.selectable_value(&mut self.active_tab, Tab::Lan, "WLAN / LAN Direkt-Sync");
                ui.selectable_value(&mut self.active_tab, Tab::Sync, "Sync & Vergleich");
                ui.separator();
                ui.selectable_value(&mut self.active_tab, Tab::Programs, "Programme");
                ui.selectable_value(&mut self.active_tab, Tab::Taskbar, "Taskleiste & Explorer");
                ui.selectable_value(&mut self.active_tab, Tab::DefaultApps, "Standardprogramme");
                ui.selectable_value(&mut self.active_tab, Tab::Edge, "Edge-Profile");
                ui.selectable_value(&mut self.active_tab, Tab::SharePoint, "SharePoint / OneDrive");
                ui.selectable_value(&mut self.active_tab, Tab::Fonts, "Schriftarten");
                ui.selectable_value(&mut self.active_tab, Tab::Users, "Windows-Benutzer");
                ui.separator();
                ui.selectable_value(
                    &mut self.active_tab,
                    Tab::Log,
                    format!("Protokoll ({})", self.logs.len()),
                );

                ui.add_space(16.0);
                ui.separator();
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui
                        .add_sized([165.0, 28.0], egui::Button::new("System scannen"))
                        .clicked()
                    {
                        self.start_scan();
                    }
                    ui.add_space(4.0);
                    if ui
                        .add_sized([165.0, 28.0], egui::Button::new("Backup erstellen"))
                        .clicked()
                    {
                        self.start_full_backup();
                    }
                    ui.add_space(4.0);
                    if ui
                        .add_sized([165.0, 28.0], egui::Button::new("Sync-Stand laden"))
                        .clicked()
                    {
                        self.start_load_remote();
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    if ui
                        .add_sized([165.0, 28.0], egui::Button::new("Profil speichern (.zip)"))
                        .on_hover_text("Speichert alle Einstellungen & Dateien als eine tragbare .winsync.zip Datei")
                        .clicked()
                    {
                        let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("WinSync Profil", &["zip"])
                            .set_file_name(format!("{}_profil.winsync.zip", pc))
                            .save_file()
                        {
                            self.start_export_profile(path);
                        }
                    }
                    ui.add_space(4.0);
                    if ui
                        .add_sized([165.0, 28.0], egui::Button::new("Profil importieren (.zip)"))
                        .on_hover_text("Lädt eine zuvor gespeicherte .winsync.zip Datei und öffnet den Sync-Vergleich")
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("WinSync Profil", &["zip"])
                            .pick_file()
                        {
                            self.start_import_profile(path);
                        }
                    }
                });
            });

        // Main Content Area
        egui::CentralPanel::default().show(ctx, |ui| match self.active_tab {
            Tab::Dashboard => self.ui_dashboard(ui),
            Tab::Lan => self.ui_lan(ui),
            Tab::Sync => self.ui_sync(ui),
            Tab::Programs => self.ui_programs(ui),
            Tab::Taskbar => self.ui_taskbar(ui),
            Tab::DefaultApps => self.ui_default_apps(ui),
            Tab::Edge => self.ui_edge(ui),
            Tab::SharePoint => self.ui_sharepoint(ui),
            Tab::Fonts => self.ui_fonts(ui),
            Tab::Users => self.ui_users(ui),
            Tab::Log => self.ui_log(ui),
        });
    }
}

impl WinSyncApp {
    fn ui_dashboard(&mut self, ui: &mut egui::Ui) {
        ui.heading("Windows Backup, Migration & Sync");
        ui.label("Sichert Programme (winget, Chocolatey + manuelle Liste), Taskleiste, Standardprogramme, Edge-Profile, Schriftarten und lokale Windows-Benutzer – und synchronisiert unterschiedliche Stände zwischen Computern.");
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            ui.group(|ui| {
                ui.set_min_width(300.0);
                ui.strong("Dieser Computer (Lokal)");
                ui.separator();
                if let Some(s) = &self.local_snapshot {
                    ui.label(format!("PC: {} ({})", s.machine_name, s.username));
                    ui.label(format!("OS: {}", s.os_version));
                    ui.label(format!(
                        "Programme: {} winget | {} choco | {} manuell",
                        s.programs.winget_packages.len(),
                        s.programs.choco_packages.len(),
                        s.programs.manual_programs.len()
                    ));
                    ui.label(format!(
                        "Taskleiste: {} Werte | {} angepinnt",
                        s.taskbar.registry_dwords.len(),
                        s.taskbar.pinned_shortcuts.len()
                    ));
                    ui.label(format!(
                        "Standardprogramme: {} Dateiendungen",
                        s.default_apps.file_associations.len()
                    ));
                    ui.label(format!("Edge-Profile: {}", s.edge_profiles.profiles.len()));
                    ui.label(format!(
                        "SharePoint / OneDrive: {} Bibliotheken",
                        s.sharepoint.libraries.len()
                    ));
                    ui.label(format!(
                        "Schriftarten: {} Benutzer | {} System (Custom)",
                        s.fonts.user_fonts.len(),
                        s.fonts.system_custom_fonts.len()
                    ));
                    ui.label(format!("Windows-Benutzer: {}", s.users.accounts.len()));
                } else {
                    ui.label("Noch nicht gescannt. Klicke links auf 'System scannen'.");
                }
            });

            ui.group(|ui| {
                ui.set_min_width(300.0);
                ui.strong("Sync-Ordner (Remote / Backup)");
                ui.separator();
                if let Some(r) = &self.remote_snapshot {
                    ui.label(format!("Quelle: {} ({})", r.machine_name, r.username));
                    ui.label(format!("Stand: {}", r.timestamp.format("%Y-%m-%d %H:%M UTC")));
                    ui.label(format!(
                        "Programme: {} winget | {} choco | {} manuell",
                        r.programs.winget_packages.len(),
                        r.programs.choco_packages.len(),
                        r.programs.manual_programs.len()
                    ));
                    ui.label(format!(
                        "Taskleiste: {} Werte | {} angepinnt",
                        r.taskbar.registry_dwords.len(),
                        r.taskbar.pinned_shortcuts.len()
                    ));
                    ui.label(format!("Edge-Profile: {}", r.edge_profiles.profiles.len()));
                    ui.label(format!(
                        "SharePoint / OneDrive: {} Bibliotheken",
                        r.sharepoint.libraries.len()
                    ));
                    ui.label(format!(
                        "Schriftarten: {} Benutzer | {} System (Custom)",
                        r.fonts.user_fonts.len(),
                        r.fonts.system_custom_fonts.len()
                    ));
                    ui.label(format!("Windows-Benutzer: {}", r.users.accounts.len()));
                } else {
                    ui.label("Noch kein Sync-Stand geladen.");
                    ui.label("Tipp: Wähle oben einen OneDrive-, Nextcloud-, NAS- oder USB-Ordner und klicke 'Sync-Stand laden' oder 'Backup erstellen'.");
                }
            });
        });

        ui.add_space(12.0);
        if !self.diff_items.is_empty() {
            let only_local = self.diff_items.iter().filter(|i| i.status == DiffStatus::OnlyLocal).count();
            let only_remote = self.diff_items.iter().filter(|i| i.status == DiffStatus::OnlyRemote).count();
            let different = self.diff_items.iter().filter(|i| i.status == DiffStatus::Different).count();
            let in_sync = self.diff_items.iter().filter(|i| i.status == DiffStatus::InSync).count();

            ui.group(|ui| {
                ui.strong("Sync-Status zwischen diesem PC und Sync-Ordner");
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(100, 180, 255), format!("Nur Lokal: {}", only_local));
                    ui.separator();
                    ui.colored_label(egui::Color32::from_rgb(255, 190, 80), format!("Nur im Sync-Ordner: {}", only_remote));
                    ui.separator();
                    ui.colored_label(egui::Color32::from_rgb(255, 110, 110), format!("Unterschiedlich: {}", different));
                    ui.separator();
                    ui.colored_label(egui::Color32::from_rgb(90, 200, 120), format!("Synchron: {}", in_sync));
                });
                if ui.button("Zur Sync- & Vergleichsansicht wechseln ->").clicked() {
                    self.active_tab = Tab::Sync;
                }
            });
        }
    }

    fn ui_lan(&mut self, ui: &mut egui::Ui) {
        ui.heading("WLAN / LAN Direkt-Sync (PC zu PC im selben Netzwerk)");
        ui.label("Übertrage Programme, Einstellungen, Edge-Profile und Schriftarten direkt zwischen zwei Windows-PCs im selben WLAN – ohne Cloud und ohne USB-Stick.");
        ui.add_space(10.0);

        // Panel 1: Share this PC
        ui.group(|ui| {
            ui.strong("1. Diesen PC im WLAN freigeben (Quelle oder Ziel)");
            ui.separator();
            let ips = if self.local_ips.is_empty() {
                "Keine IPv4 erkannt".to_string()
            } else {
                self.local_ips.join(", ")
            };
            ui.label(format!("Eigene WLAN/LAN IP(s): {}  |  Port: {}", ips, lan::TRANSFER_PORT));

            let active_pin = self.lan_server.as_ref().map(|s| s.pin.clone());
            if let Some(pin) = active_pin {
                ui.add_space(4.0);
                let mut stop_clicked = false;
                ui.horizontal(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(80, 210, 120),
                        format!("FREIGABE AKTIV  –  PIN: {}", pin),
                    );
                    if ui.button("Freigabe stoppen").clicked() {
                        stop_clicked = true;
                    }
                });
                if stop_clicked {
                    self.stop_lan_server();
                }
                ui.label("Gib diese 6-stellige PIN auf dem anderen PC ein. Falls Windows-Firewall fragt, bitte 'Privates Netzwerk' zulassen.");
            } else {
                ui.add_space(4.0);
                if ui.button("WLAN-Freigabe starten").clicked() {
                    self.start_lan_server();
                }
            }
        });

        ui.add_space(12.0);

        // Panel 2: Connect to another PC
        ui.group(|ui| {
            ui.strong("2. Mit einem anderen PC im selben WLAN verbinden");
            ui.separator();

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Im WLAN nach PCs suchen"))
                    .clicked()
                {
                    self.start_lan_discover();
                }
                ui.label(format!("Gefunden: {}", self.lan_peers.len()));
            });

            if !self.lan_peers.is_empty() {
                ui.add_space(4.0);
                let peers_clone = self.lan_peers.clone();
                for peer in peers_clone {
                    if ui
                        .button(format!(
                            "Auswählen: {} ({}:{})",
                            peer.machine_name, peer.ip, peer.port
                        ))
                        .clicked()
                    {
                        self.lan_target_ip = peer.ip;
                        self.lan_target_port = peer.port;
                    }
                }
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Ziel-IP:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.lan_target_ip)
                        .desired_width(140.0)
                        .hint_text("z. B. 192.168.178.42"),
                );
                ui.label("PIN:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.lan_target_pin)
                        .desired_width(90.0)
                        .hint_text("6-stellig"),
                );
            });

            ui.add_space(8.0);
            let can_connect = !self.busy
                && !self.lan_target_ip.trim().is_empty()
                && !self.lan_target_pin.trim().is_empty();

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        can_connect,
                        egui::Button::new("Stand vom anderen PC abrufen & vergleichen"),
                    )
                    .clicked()
                {
                    self.start_lan_fetch();
                }
                if ui
                    .add_enabled(
                        can_connect,
                        egui::Button::new("Meinen Stand an anderen PC senden"),
                    )
                    .clicked()
                {
                    self.start_lan_push();
                }
            });
        });
    }

    fn ui_sync(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sync & Vergleich zwischen Computern");
        if self.local_snapshot.is_none() || self.remote_snapshot.is_none() {
            ui.label("Für den Vergleich werden sowohl ein lokaler System-Scan als auch ein geladener Sync-Stand benötigt.");
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.busy, egui::Button::new("1. System scannen")).clicked() {
                    self.start_scan();
                }
                if ui.add_enabled(!self.busy, egui::Button::new("2. Sync-Stand laden")).clicked() {
                    self.start_load_remote();
                }
            });
            return;
        }

        // Preset buttons
        ui.horizontal_wrapped(|ui| {
            ui.label("Vorlagen:");
            if ui.button("Beidseitig zusammenführen (Merge)").clicked() {
                for item in &mut self.diff_items {
                    item.action = match item.status {
                        DiffStatus::OnlyLocal => SyncAction::PushToSync,
                        DiffStatus::OnlyRemote => {
                            if item.category == SyncCategory::ManualProgram {
                                SyncAction::Skip
                            } else {
                                SyncAction::PullToLocal
                            }
                        }
                        DiffStatus::Different | DiffStatus::InSync => SyncAction::Skip,
                    };
                }
            }
            if ui.button("Alles vom Sync-Ordner übernehmen (Pull)").clicked() {
                for item in &mut self.diff_items {
                    if matches!(item.status, DiffStatus::OnlyRemote | DiffStatus::Different)
                        && item.category != SyncCategory::ManualProgram
                    {
                        item.action = SyncAction::PullToLocal;
                    } else {
                        item.action = SyncAction::Skip;
                    }
                }
            }
            if ui.button("Alles von diesem PC pushen (Push)").clicked() {
                for item in &mut self.diff_items {
                    if matches!(item.status, DiffStatus::OnlyLocal | DiffStatus::Different) {
                        item.action = SyncAction::PushToSync;
                    } else {
                        item.action = SyncAction::Skip;
                    }
                }
            }
            if ui.button("Alles überspringen").clicked() {
                for item in &mut self.diff_items {
                    item.action = SyncAction::Skip;
                }
            }
        });

        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.sync_only_diffs, "Nur Unterschiede anzeigen");
            ui.separator();
            ui.label("Kategorie:");
            egui::ComboBox::from_id_salt("sync_cat_filter")
                .selected_text(
                    self.sync_filter_cat
                        .map(|c| c.label())
                        .unwrap_or("Alle"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.sync_filter_cat, None, "Alle");
                    for &cat in SyncCategory::ALL {
                        ui.selectable_value(&mut self.sync_filter_cat, Some(cat), cat.label());
                    }
                });
            ui.separator();
            ui.label("Start-Passwort für neue Benutzer:");
            ui.add(
                egui::TextEdit::singleline(&mut self.new_user_password)
                    .password(true)
                    .desired_width(130.0),
            );
        });

        ui.add_space(6.0);
        let active_actions = self
            .diff_items
            .iter()
            .filter(|i| i.action != SyncAction::Skip)
            .count();

        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.busy && active_actions > 0,
                    egui::Button::new(format!("Sync jetzt ausführen ({} Aktionen)", active_actions)),
                )
                .clicked()
            {
                self.start_execute_sync();
            }
        });

        ui.separator();

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("sync_diff_grid")
                .striped(true)
                .min_col_width(100.0)
                .show(ui, |ui| {
                    ui.strong("Kategorie");
                    ui.strong("Element");
                    ui.strong("Lokal");
                    ui.strong("Sync-Ordner");
                    ui.strong("Status");
                    ui.strong("Aktion");
                    ui.end_row();

                    for (idx, item) in self.diff_items.iter_mut().enumerate() {
                        if self.sync_only_diffs && item.status == DiffStatus::InSync {
                            continue;
                        }
                        if let Some(fcat) = self.sync_filter_cat {
                            if item.category != fcat {
                                continue;
                            }
                        }

                        ui.label(item.category.label());
                        ui.label(&item.label);
                        ui.label(item.local_value.as_deref().unwrap_or("—"));
                        ui.label(item.remote_value.as_deref().unwrap_or("—"));

                        let color = match item.status {
                            DiffStatus::OnlyLocal => egui::Color32::from_rgb(100, 180, 255),
                            DiffStatus::OnlyRemote => egui::Color32::from_rgb(255, 190, 80),
                            DiffStatus::Different => egui::Color32::from_rgb(255, 110, 110),
                            DiffStatus::InSync => egui::Color32::from_rgb(90, 200, 120),
                        };
                        ui.colored_label(color, item.status.label());

                        egui::ComboBox::from_id_salt(("sync_act", idx))
                            .selected_text(item.action.label())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut item.action, SyncAction::Skip, SyncAction::Skip.label());
                                if item.local_value.is_some() {
                                    ui.selectable_value(
                                        &mut item.action,
                                        SyncAction::PushToSync,
                                        SyncAction::PushToSync.label(),
                                    );
                                }
                                if item.remote_value.is_some()
                                    && item.category != SyncCategory::ManualProgram
                                {
                                    ui.selectable_value(
                                        &mut item.action,
                                        SyncAction::PullToLocal,
                                        SyncAction::PullToLocal.label(),
                                    );
                                }
                            });
                        ui.end_row();
                    }
                });
        });
    }

    fn ui_programs(&mut self, ui: &mut egui::Ui) {
        ui.heading("Programme (winget, Chocolatey & Manuelle Liste)");
        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.programs_subtab,
                ProgramsSubTab::Winget,
                format!("winget ({})", snap.programs.winget_packages.len()),
            );
            ui.selectable_value(
                &mut self.programs_subtab,
                ProgramsSubTab::Choco,
                format!("Chocolatey ({})", snap.programs.choco_packages.len()),
            );
            ui.selectable_value(
                &mut self.programs_subtab,
                ProgramsSubTab::Manual,
                format!("Manuelle Liste ({})", snap.programs.manual_programs.len()),
            );
            ui.separator();
            ui.label("Suche:");
            ui.text_edit_singleline(&mut self.search_query);
            if self.programs_subtab == ProgramsSubTab::Manual {
                if ui.button("Liste als Markdown exportieren").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name("manuelle_programme.md")
                        .save_file()
                    {
                        if let Ok(()) = modules::programs::export_manual_list_markdown(
                            &snap.programs.manual_programs,
                            &path,
                        ) {
                            self.status_line = format!("Exportiert: {}", path.display());
                        }
                    }
                }
            }
        });
        ui.separator();

        let q = self.search_query.to_lowercase();
        egui::ScrollArea::vertical().show(ui, |ui| match self.programs_subtab {
            ProgramsSubTab::Winget => {
                egui::Grid::new("winget_grid").striped(true).show(ui, |ui| {
                    ui.strong("Paket-ID");
                    ui.strong("Version");
                    ui.strong("Quelle");
                    ui.end_row();
                    for p in &snap.programs.winget_packages {
                        if !q.is_empty() && !p.id.to_lowercase().contains(&q) {
                            continue;
                        }
                        ui.label(&p.id);
                        ui.label(&p.version);
                        ui.label(&p.source);
                        ui.end_row();
                    }
                });
            }
            ProgramsSubTab::Choco => {
                egui::Grid::new("choco_grid").striped(true).show(ui, |ui| {
                    ui.strong("Paket-ID");
                    ui.strong("Version");
                    ui.end_row();
                    for p in &snap.programs.choco_packages {
                        if !q.is_empty() && !p.id.to_lowercase().contains(&q) {
                            continue;
                        }
                        ui.label(&p.id);
                        ui.label(&p.version);
                        ui.end_row();
                    }
                });
            }
            ProgramsSubTab::Manual => {
                egui::Grid::new("manual_grid").striped(true).show(ui, |ui| {
                    ui.strong("Programm");
                    ui.strong("Hersteller");
                    ui.strong("Version");
                    ui.strong("Bereich");
                    ui.end_row();
                    for p in &snap.programs.manual_programs {
                        if !q.is_empty()
                            && !p.display_name.to_lowercase().contains(&q)
                            && !p.publisher.to_lowercase().contains(&q)
                        {
                            continue;
                        }
                        ui.label(&p.display_name);
                        ui.label(&p.publisher);
                        ui.label(&p.version);
                        ui.label(&p.scope);
                        ui.end_row();
                    }
                });
            }
        });
    }

    fn ui_taskbar(&mut self, ui: &mut egui::Ui) {
        ui.heading("Taskleiste & Windows-Explorer");
        if self.remote_snapshot.is_some() {
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut self.restart_explorer_on_restore,
                    "Explorer nach Wiederherstellung neu starten",
                );
                if ui
                    .add_enabled(
                        !self.busy,
                        egui::Button::new("Taskleiste komplett aus Sync-Ordner wiederherstellen"),
                    )
                    .clicked()
                {
                    self.start_restore_taskbar();
                }
            });
            ui.separator();
        }

        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        ui.strong("Erkannte Registry-Einstellungen:");
        egui::Grid::new("tb_reg_grid").striped(true).show(ui, |ui| {
            ui.strong("Schlüssel");
            ui.strong("Wert");
            ui.end_row();
            for (k, v) in &snap.taskbar.registry_dwords {
                ui.label(k);
                ui.label(v.to_string());
                ui.end_row();
            }
        });

        ui.add_space(10.0);
        ui.strong(format!(
            "Angepinnte Verknüpfungen ({}):",
            snap.taskbar.pinned_shortcuts.len()
        ));
        egui::ScrollArea::vertical().show(ui, |ui| {
            for s in &snap.taskbar.pinned_shortcuts {
                ui.label(format!("• {}", s));
            }
        });
    }

    fn ui_default_apps(&mut self, ui: &mut egui::Ui) {
        ui.heading("Standardprogramme");
        ui.label("Hinweis: Für den vollständigen DISM-Export/Import von Standardprogrammen wird Administrator-Modus benötigt.");
        ui.separator();
        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.strong("URL-Protokolle:");
            egui::Grid::new("url_assoc_grid").striped(true).show(ui, |ui| {
                ui.strong("Protokoll");
                ui.strong("ProgID");
                ui.end_row();
                for (k, v) in &snap.default_apps.url_associations {
                    ui.label(k);
                    ui.label(v);
                    ui.end_row();
                }
            });
            ui.add_space(10.0);
            ui.strong("Dateiendungen:");
            egui::Grid::new("file_assoc_grid").striped(true).show(ui, |ui| {
                ui.strong("Endung");
                ui.strong("ProgID");
                ui.end_row();
                for (k, v) in &snap.default_apps.file_associations {
                    ui.label(k);
                    ui.label(v);
                    ui.end_row();
                }
            });
        });
    }

    fn ui_edge(&mut self, ui: &mut egui::Ui) {
        ui.heading("Microsoft Edge-Profile");
        ui.label("Gesichert werden Lesezeichen, Profil-Einstellungen und die Liste der Erweiterungen. Hinweis: Verschlüsselte Passwörter/Cookies sind Windows-DPAPI-gebunden – nutze dafür zusätzlich Edge Sync oder einen Passwortmanager.");
        ui.separator();
        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            for p in &snap.edge_profiles.profiles {
                ui.group(|ui| {
                    ui.strong(format!("{} [{}]", p.display_name, p.directory));
                    if !p.account_email.is_empty() {
                        ui.label(format!("Konto: {}", p.account_email));
                    }
                    ui.label(format!(
                        "Lesezeichen: {} | Erweiterungen: {}",
                        p.bookmarks_count,
                        p.extensions.len()
                    ));
                    if !p.extensions.is_empty() {
                        ui.collapsing("Installierte Erweiterungen", |ui| {
                            for ext in &p.extensions {
                                ui.label(format!("• {} ({}) [{}]", ext.name, ext.version, ext.id));
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
    }

    fn ui_sharepoint(&mut self, ui: &mut egui::Ui) {
        ui.heading("Synchronisierte SharePoint- & OneDrive-Bibliotheken");
        ui.label("Zeigt alle über den OneDrive-Client synchronisierten SharePoint-Dokumentbibliotheken inkl. 1-Klick-Sync (odopen://) für die schnelle Einrichtung auf einem neuen PC.");
        ui.add_space(6.0);

        let libs_local = self
            .local_snapshot
            .as_ref()
            .map(|s| s.sharepoint.libraries.clone())
            .unwrap_or_default();
        let libs_remote = self
            .remote_snapshot
            .as_ref()
            .map(|s| s.sharepoint.libraries.clone())
            .unwrap_or_default();

        if libs_local.is_empty() && libs_remote.is_empty() {
            ui.label("Bitte zuerst 'System scannen' ausführen oder ein Profil / einen Sync-Stand laden.");
            return;
        }

        ui.horizontal(|ui| {
            if !libs_local.is_empty() && ui.button("Lokale Liste als Markdown exportieren").clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("sharepoint_bibliotheken.md")
                    .save_file()
                {
                    if let Ok(()) = modules::sharepoint::export_markdown(&libs_local, &path) {
                        self.status_line = format!("Exportiert: {}", path.display());
                    }
                }
            }
        });
        ui.separator();

        let display_libs = if !libs_local.is_empty() {
            &libs_local
        } else {
            &libs_remote
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("sharepoint_grid")
                .striped(true)
                .min_col_width(90.0)
                .show(ui, |ui| {
                    ui.strong("Site / Name");
                    ui.strong("Typ");
                    ui.strong("SharePoint URL");
                    ui.strong("Lokaler Ordner");
                    ui.strong("Aktionen");
                    ui.end_row();

                    for lib in display_libs {
                        let title = if lib.library_title.is_empty() {
                            lib.site_title.clone()
                        } else {
                            format!("{} – {}", lib.site_title, lib.library_title)
                        };
                        ui.label(title);
                        ui.label(&lib.library_type);
                        ui.label(&lib.url_namespace);
                        ui.label(&lib.mount_point);
                        ui.horizontal(|ui| {
                            let sync_label = if lib.odopen_uri.is_some() {
                                "In OneDrive syncen"
                            } else {
                                "Sync / Öffnen"
                            };
                            if ui.button(sync_label).clicked() {
                                let mut log = |m: String| self.logs.push(m);
                                if let Err(e) =
                                    modules::sharepoint::trigger_sync_library(lib, &mut log)
                                {
                                    self.status_line = format!("Fehler: {}", e);
                                } else {
                                    self.status_line =
                                        format!("OneDrive-Sync gestartet für: {}", lib.site_title);
                                }
                            }
                            if ui.button("Browser").clicked() {
                                let _ = modules::sharepoint::open_in_browser(lib);
                            }
                        });
                        ui.end_row();
                    }
                });
        });
    }

    fn ui_fonts(&mut self, ui: &mut egui::Ui) {
        ui.heading("Schriftarten (Fonts)");
        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.strong(format!("Benutzer-Schriftarten ({})", snap.fonts.user_fonts.len()));
            for f in &snap.fonts.user_fonts {
                ui.label(format!("• {} ({})", f.display_name, f.file_name));
            }
            ui.add_space(10.0);
            ui.strong(format!(
                "Benutzerdefinierte System-Schriftarten ({})",
                snap.fonts.system_custom_fonts.len()
            ));
            for f in &snap.fonts.system_custom_fonts {
                ui.label(format!("• {} ({})", f.display_name, f.file_name));
            }
        });
    }

    fn ui_users(&mut self, ui: &mut egui::Ui) {
        ui.heading("Lokale Windows-Benutzerkonten");
        ui.label("Hinweis: Windows-Passwörter können aus Sicherheitsgründen nicht im Klartext ausgelesen werden. Beim Einrichten auf einem neuen PC wird das im Sync-Tab gesetzte Start-Passwort verwendet (benötigt Administratorrechte).");
        ui.separator();
        let Some(snap) = &self.local_snapshot else {
            ui.label("Bitte zuerst 'System scannen' ausführen.");
            return;
        };

        egui::Grid::new("users_grid").striped(true).show(ui, |ui| {
            ui.strong("Benutzername");
            ui.strong("Vollständiger Name");
            ui.strong("Aktiv");
            ui.strong("Typ");
            ui.strong("Gruppen");
            ui.end_row();
            for u in &snap.users.accounts {
                ui.label(&u.name);
                ui.label(&u.full_name);
                ui.label(if u.enabled { "Ja" } else { "Nein" });
                ui.label(if u.is_builtin { "System" } else { "Benutzer" });
                ui.label(u.groups.join(", "));
                ui.end_row();
            }
        });
    }

    fn ui_log(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Aktivitätsprotokoll");
            if ui.button("Leeren").clicked() {
                self.logs.clear();
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &self.logs {
                    ui.monospace(line);
                }
            });
    }
}
