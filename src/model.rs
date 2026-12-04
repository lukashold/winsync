use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineSnapshot {
    pub schema_version: u32,
    pub machine_name: String,
    pub username: String,
    pub os_version: String,
    pub timestamp: DateTime<Utc>,
    pub programs: ProgramsSnapshot,
    pub taskbar: TaskbarSnapshot,
    pub default_apps: DefaultAppsSnapshot,
    pub edge_profiles: EdgeProfilesSnapshot,
    pub fonts: FontsSnapshot,
    pub users: UsersSnapshot,
    #[serde(default)]
    pub sharepoint: SharePointSnapshot,
}

impl Default for MachineSnapshot {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            machine_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "UNKNOWN-PC".into()),
            username: std::env::var("USERNAME").unwrap_or_else(|_| "UNKNOWN".into()),
            os_version: String::new(),
            timestamp: Utc::now(),
            programs: ProgramsSnapshot::default(),
            taskbar: TaskbarSnapshot::default(),
            default_apps: DefaultAppsSnapshot::default(),
            edge_profiles: EdgeProfilesSnapshot::default(),
            fonts: FontsSnapshot::default(),
            users: UsersSnapshot::default(),
            sharepoint: SharePointSnapshot::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProgramsSnapshot {
    pub winget_available: bool,
    pub choco_available: bool,
    pub winget_packages: Vec<WingetPackage>,
    pub choco_packages: Vec<ChocoPackage>,
    pub manual_programs: Vec<ManualProgram>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WingetPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChocoPackage {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualProgram {
    pub display_name: String,
    pub publisher: String,
    pub version: String,
    pub install_location: String,
    pub scope: String, // "Machine" or "User"
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskbarSnapshot {
    /// Key-value registry settings from Explorer\Advanced & Search
    pub registry_dwords: BTreeMap<String, u32>,
    /// Pinned shortcut filenames (stored in assets/taskbar/)
    pub pinned_shortcuts: Vec<String>,
    /// Base64-encoded Taskband Favorites binary blob
    pub taskband_favorites_b64: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DefaultAppsSnapshot {
    /// File extension -> ProgId (e.g. ".pdf" -> "MSEdgePDF")
    pub file_associations: BTreeMap<String, String>,
    /// URL protocol -> ProgId (e.g. "https" -> "MSEdgeHTM")
    pub url_associations: BTreeMap<String, String>,
    /// Whether assets/default_apps.xml was exported via DISM
    pub has_dism_xml: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EdgeProfilesSnapshot {
    pub edge_found: bool,
    pub profiles: Vec<EdgeProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeProfile {
    pub directory: String, // e.g. "Default", "Profile 1"
    pub display_name: String,
    pub account_email: String,
    pub bookmarks_count: usize,
    pub extensions: Vec<EdgeExtension>,
    pub has_bookmarks_file: bool,
    pub has_preferences_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeExtension {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FontsSnapshot {
    pub user_fonts: Vec<FontEntry>,
    pub system_custom_fonts: Vec<FontEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontEntry {
    pub display_name: String,
    pub file_name: String,
    pub is_user_font: bool,
    pub backed_up: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsersSnapshot {
    pub accounts: Vec<WindowsUserAccount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowsUserAccount {
    pub name: String,
    pub full_name: String,
    pub description: String,
    pub enabled: bool,
    pub is_builtin: bool,
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SharePointSnapshot {
    pub libraries: Vec<SharePointLibrary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharePointLibrary {
    pub site_title: String,
    pub library_title: String,
    pub library_type: String, // "teamsite", "personal", "onedrive"
    pub url_namespace: String,
    pub web_url: String,
    pub mount_point: String,
    pub user_email: String,
    pub site_id: String,
    pub web_id: String,
    pub list_id: String,
    /// Ready-to-use `odopen://sync/?...` URI if IDs were found
    pub odopen_uri: Option<String>,
}
