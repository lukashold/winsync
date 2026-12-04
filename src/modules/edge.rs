use crate::model::{EdgeExtension, EdgeProfile, EdgeProfilesSnapshot};
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn edge_user_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("Microsoft").join("Edge").join("User Data"))
}

pub fn collect(assets_dir: Option<&Path>, log: LogFn<'_>) -> EdgeProfilesSnapshot {
    let mut snap = EdgeProfilesSnapshot::default();
    let Some(user_data) = edge_user_data_dir() else {
        return snap;
    };
    if !user_data.exists() {
        log("  Microsoft Edge User Data nicht gefunden.".into());
        return snap;
    }
    snap.edge_found = true;

    let local_state_path = user_data.join("Local State");
    let local_state: Option<Value> = std::fs::read_to_string(&local_state_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());

    if let Some(assets) = assets_dir {
        let _ = util::copy_file_if_exists(
            &local_state_path,
            &assets.join("edge").join("Local State"),
        );
    }

    // Collect profile directories from Local State info_cache, or fallback to scanning Default / Profile *
    let mut profile_dirs: Vec<(String, String, String)> = Vec::new();
    if let Some(info_cache) = local_state
        .as_ref()
        .and_then(|v| v.get("profile"))
        .and_then(|v| v.get("info_cache"))
        .and_then(|v| v.as_object())
    {
        for (dir_name, meta) in info_cache {
            let name = meta
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(dir_name)
                .to_string();
            let email = meta
                .get("user_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            profile_dirs.push((dir_name.clone(), name, email));
        }
    } else if user_data.join("Default").exists() {
        profile_dirs.push(("Default".into(), "Default".into(), String::new()));
    }

    profile_dirs.sort_by(|a, b| a.0.cmp(&b.0));

    for (dir_name, display_name, account_email) in profile_dirs {
        let pdir = user_data.join(&dir_name);
        if !pdir.is_dir() {
            continue;
        }

        let bookmarks_path = pdir.join("Bookmarks");
        let prefs_path = pdir.join("Preferences");

        let bookmarks_count = count_bookmarks(&bookmarks_path);
        let extensions = read_extensions(&prefs_path);

        let has_bookmarks_file = bookmarks_path.exists();
        let has_preferences_file = prefs_path.exists();

        if let Some(assets) = assets_dir {
            let dst_dir = assets.join("edge").join(&dir_name);
            let _ = util::copy_file_if_exists(&bookmarks_path, &dst_dir.join("Bookmarks"));
            let _ = util::copy_file_if_exists(&prefs_path, &dst_dir.join("Preferences"));
        }

        snap.profiles.push(EdgeProfile {
            directory: dir_name,
            display_name,
            account_email,
            bookmarks_count,
            extensions,
            has_bookmarks_file,
            has_preferences_file,
        });
    }

    log(format!("  Edge-Profile: {} Profil(e) erkannt.", snap.profiles.len()));
    snap
}

fn count_bookmarks(path: &Path) -> usize {
    let Ok(text) = std::fs::read_to_string(path) else {
        return 0;
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    fn walk(v: &Value) -> usize {
        let mut count = 0;
        if let Some(obj) = v.as_object() {
            if obj.get("type").and_then(|t| t.as_str()) == Some("url") {
                count += 1;
            }
            for child in obj.values() {
                count += walk(child);
            }
        } else if let Some(arr) = v.as_array() {
            for item in arr {
                count += walk(item);
            }
        }
        count
    }
    walk(&val)
}

fn read_extensions(prefs_path: &Path) -> Vec<EdgeExtension> {
    let Ok(text) = std::fs::read_to_string(prefs_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(settings) = val
        .get("extensions")
        .and_then(|e| e.get("settings"))
        .and_then(|s| s.as_object())
    else {
        return Vec::new();
    };

    let mut list = Vec::new();
    for (id, entry) in settings {
        // Filter out built-in component extensions (location == 5 or 10)
        let loc = entry.get("location").and_then(|l| l.as_i64()).unwrap_or(0);
        if loc == 5 || loc == 10 {
            continue;
        }
        let manifest = entry.get("manifest");
        let name = manifest
            .and_then(|m| m.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or(id)
            .to_string();
        if name.starts_with("__MSG_") {
            continue;
        }
        let version = manifest
            .and_then(|m| m.get("version"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        list.push(EdgeExtension {
            id: id.clone(),
            name,
            version,
        });
    }
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

pub fn restore_profile(profile_dir: &str, assets_dir: &Path, log: LogFn<'_>) -> Result<()> {
    let Some(user_data) = edge_user_data_dir() else {
        anyhow::bail!("Edge User Data Pfad nicht verfügbar");
    };
    let src_dir = assets_dir.join("edge").join(profile_dir);
    if !src_dir.exists() {
        anyhow::bail!("Backup für Edge-Profil '{}' nicht im Assets-Ordner gefunden", profile_dir);
    }

    let dst_dir = user_data.join(profile_dir);
    std::fs::create_dir_all(&dst_dir)?;

    let bm = util::copy_file_if_exists(&src_dir.join("Bookmarks"), &dst_dir.join("Bookmarks"))?;
    let pr = util::copy_file_if_exists(&src_dir.join("Preferences"), &dst_dir.join("Preferences"))?;

    log(format!(
        "  [OK] Edge-Profil '{}' wiederhergestellt (Lesezeichen: {}, Einstellungen: {}). Hinweis: Bitte Edge schließen/neu starten.",
        profile_dir,
        if bm { "Ja" } else { "Nein" },
        if pr { "Ja" } else { "Nein" }
    ));
    Ok(())
}
