use crate::model::{SharePointLibrary, SharePointSnapshot};
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use std::collections::HashMap;
use std::path::Path;
use winreg::enums::*;
use winreg::RegKey;

const SYNC_ENGINES_PATH: &str = r"Software\SyncEngines\Providers\OneDrive";
const ONEDRIVE_ACCOUNTS_PATH: &str = r"Software\Microsoft\OneDrive\Accounts";

#[derive(Debug, Clone)]
struct IniScopeInfo {
    site_title: String,
    library_title: String,
    web_url: String,
    site_id: String,
    web_id: String,
    list_id: String,
    mount_point: String,
    user_email: String,
}

pub fn collect(log: LogFn<'_>) -> SharePointSnapshot {
    let mut snap = SharePointSnapshot::default();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    // 1. Read OneDrive account emails (Business1 -> email, etc.)
    let mut account_emails: HashMap<String, String> = HashMap::new();
    if let Ok(accs) = hkcu.open_subkey(ONEDRIVE_ACCOUNTS_PATH) {
        for acc_name in accs.enum_keys().flatten() {
            if let Ok(sub) = accs.open_subkey(&acc_name) {
                if let Ok(email) = sub.get_value::<String, _>("UserEmail") {
                    if !email.is_empty() {
                        account_emails.insert(acc_name, email);
                    }
                }
            }
        }
    }

    // 2. Parse OneDrive UTF-16LE Business*\*.ini `libraryScope` lines for siteId/webId/listId
    let ini_scopes = read_onedrive_ini_scopes(&account_emails);

    // 3. Read HKCU\Software\SyncEngines\Providers\OneDrive
    let mut seen_urls = std::collections::HashSet::new();
    if let Ok(root) = hkcu.open_subkey(SYNC_ENGINES_PATH) {
        for sub_name in root.enum_keys().flatten() {
            let Ok(sub) = root.open_subkey(&sub_name) else {
                continue;
            };
            let url_namespace: String = sub.get_value("UrlNamespace").unwrap_or_default();
            let mount_point: String = sub.get_value("MountPoint").unwrap_or_default();
            if url_namespace.is_empty() && mount_point.is_empty() {
                continue;
            }
            let web_url: String = sub.get_value("WebUrl").unwrap_or_default();
            let raw_type: String = sub.get_value("LibraryType").unwrap_or_default();
            let library_type = if !raw_type.is_empty() {
                raw_type
            } else if url_namespace.contains("d.docs.live.net") {
                "onedrive".to_string()
            } else if url_namespace.contains("-my.sharepoint.com") {
                "personal".to_string()
            } else {
                "teamsite".to_string()
            };

            let dedup_key = format!("{}|{}", url_namespace.to_lowercase(), mount_point.to_lowercase());
            if !seen_urls.insert(dedup_key) {
                continue;
            }

            // Try to enrich from INI scope info (matching by MountPoint or WebUrl)
            let matched = ini_scopes.iter().find(|s| {
                (!mount_point.is_empty() && s.mount_point.eq_ignore_ascii_case(&mount_point))
                    || (!web_url.is_empty() && s.web_url.eq_ignore_ascii_case(&web_url))
            });

            let (site_title, library_title, user_email, site_id, web_id, list_id, final_web_url) =
                if let Some(m) = matched {
                    (
                        m.site_title.clone(),
                        m.library_title.clone(),
                        m.user_email.clone(),
                        m.site_id.clone(),
                        m.web_id.clone(),
                        m.list_id.clone(),
                        if web_url.is_empty() {
                            m.web_url.clone()
                        } else {
                            web_url
                        },
                    )
                } else {
                    let fallback_title = Path::new(&mount_point)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&url_namespace)
                        .to_string();
                    let default_email = account_emails.values().next().cloned().unwrap_or_default();
                    (
                        fallback_title,
                        String::new(),
                        default_email,
                        String::new(),
                        String::new(),
                        String::new(),
                        web_url,
                    )
                };

            let odopen_uri = build_odopen_uri(
                &site_id,
                &web_id,
                &list_id,
                &user_email,
                &final_web_url,
                &site_title,
                &library_title,
            );

            snap.libraries.push(SharePointLibrary {
                site_title,
                library_title,
                library_type,
                url_namespace,
                web_url: final_web_url,
                mount_point,
                user_email,
                site_id,
                web_id,
                list_id,
                odopen_uri,
            });
        }
    }

    snap.libraries
        .sort_by(|a, b| a.site_title.to_lowercase().cmp(&b.site_title.to_lowercase()));

    let sp_count = snap
        .libraries
        .iter()
        .filter(|l| l.library_type.eq_ignore_ascii_case("teamsite"))
        .count();
    log(format!(
        "  SharePoint / OneDrive: {} synchronisierte Bibliotheken erkannt ({} SharePoint-Teamsites).",
        snap.libraries.len(),
        sp_count
    ));
    snap
}

fn read_onedrive_ini_scopes(account_emails: &HashMap<String, String>) -> Vec<IniScopeInfo> {
    let mut results = Vec::new();
    let Some(local_app) = dirs::data_local_dir() else {
        return results;
    };
    let settings_root = local_app.join("Microsoft").join("OneDrive").join("settings");
    let Ok(dirs_iter) = std::fs::read_dir(&settings_root) else {
        return results;
    };

    for dir_entry in dirs_iter.flatten() {
        let dir_path = dir_entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let acc_name = dir_entry.file_name().to_string_lossy().to_string();
        if !acc_name.starts_with("Business") {
            continue;
        }
        let email = account_emails.get(&acc_name).cloned().unwrap_or_default();

        let Ok(files) = std::fs::read_dir(&dir_path) else {
            continue;
        };
        for fentry in files.flatten() {
            let fpath = fentry.path();
            let fname = fentry.file_name().to_string_lossy().to_string();
            if !fname.ends_with(".ini")
                || fname.starts_with("ClientPolicy_")
                || fname.eq_ignore_ascii_case("global.ini")
            {
                continue;
            }
            if let Some(text) = read_utf16le_or_utf8(&fpath) {
                for line in text.lines() {
                    if let Some(rest) = line.strip_prefix("libraryScope = ") {
                        if let Some(info) = parse_library_scope_line(rest, &email) {
                            results.push(info);
                        }
                    }
                }
            }
        }
    }
    results
}

fn read_utf16le_or_utf8(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    // Check if looks like UTF-16LE without BOM (every second byte is 0 for ASCII)
    if bytes.len() >= 8 && bytes[1] == 0 && bytes[3] == 0 {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    String::from_utf8(bytes).ok()
}

/// Parses OneDrive `libraryScope = ...` tokens (handling quoted strings).
/// Example:
/// `3 <scopeId> 5 "P10 - Prokopp" "Documents" 5 "https://..." "<tenantId>" <siteId> <webId> <listId> <ts> "C:\Users\..." ...`
fn parse_library_scope_line(line: &str, user_email: &str) -> Option<IniScopeInfo> {
    let mut tokens: Vec<String> = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut s = String::new();
            for ch in chars.by_ref() {
                if ch == '"' {
                    break;
                }
                s.push(ch);
            }
            tokens.push(s);
        } else {
            let mut s = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            tokens.push(s);
        }
    }

    // Expected indices:
    // 3: site_title, 4: library_title, 6: web_url, 8: site_id, 9: web_id, 10: list_id, 12: mount_point
    if tokens.len() < 13 {
        return None;
    }

    Some(IniScopeInfo {
        site_title: tokens[3].clone(),
        library_title: tokens[4].clone(),
        web_url: tokens[6].clone(),
        site_id: format_guid_hex(&tokens[8]),
        web_id: format_guid_hex(&tokens[9]),
        list_id: format_guid_hex(&tokens[10]),
        mount_point: tokens[12].clone(),
        user_email: user_email.to_string(),
    })
}

fn format_guid_hex(raw: &str) -> String {
    let cleaned = raw.trim().trim_matches(|c| c == '{' || c == '}');
    if cleaned.len() == 32 && cleaned.chars().all(|c| c.is_ascii_hexdigit()) {
        format!(
            "{{{}-{}-{}-{}-{}}}",
            &cleaned[0..8],
            &cleaned[8..12],
            &cleaned[12..16],
            &cleaned[16..20],
            &cleaned[20..32]
        )
    } else if cleaned.len() == 36 && cleaned.contains('-') {
        format!("{{{}}}", cleaned)
    } else {
        String::new()
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn build_odopen_uri(
    site_id: &str,
    web_id: &str,
    list_id: &str,
    user_email: &str,
    web_url: &str,
    web_title: &str,
    list_title: &str,
) -> Option<String> {
    if site_id.is_empty() || web_id.is_empty() || list_id.is_empty() || web_url.is_empty() {
        return None;
    }
    let mut uri = format!(
        "odopen://sync/?siteId={}&webId={}&listId={}&webUrl={}",
        url_encode(site_id),
        url_encode(web_id),
        url_encode(list_id),
        url_encode(web_url),
    );
    if !user_email.is_empty() {
        uri.push_str(&format!("&userEmail={}", url_encode(user_email)));
    }
    if !web_title.is_empty() {
        uri.push_str(&format!("&webTitle={}", url_encode(web_title)));
    }
    if !list_title.is_empty() {
        uri.push_str(&format!("&listTitle={}", url_encode(list_title)));
    }
    Some(uri)
}

pub fn trigger_sync_library(lib: &SharePointLibrary, log: LogFn<'_>) -> Result<()> {
    let target = if let Some(uri) = &lib.odopen_uri {
        log(format!(
            "Starte OneDrive-Sync (odopen) für '{}'...",
            lib.site_title
        ));
        uri.clone()
    } else if !lib.url_namespace.is_empty() {
        log(format!(
            "Öffne SharePoint-Bibliothek '{}' im Browser (kein odopen-ID-Satz vorhanden)...",
            lib.site_title
        ));
        lib.url_namespace.clone()
    } else {
        anyhow::bail!("Keine URL für SharePoint-Bibliothek '{}' vorhanden", lib.site_title);
    };

    let escaped = target.replace('\'', "''");
    let script = format!("Start-Process '{}'", escaped);
    util::run_powershell(&script)?;
    log(format!("  [OK] Sync ausgelöst für: {}", lib.site_title));
    Ok(())
}

pub fn open_in_browser(lib: &SharePointLibrary) -> Result<()> {
    let url = if !lib.url_namespace.is_empty() {
        &lib.url_namespace
    } else {
        &lib.web_url
    };
    if url.is_empty() {
        anyhow::bail!("Keine URL vorhanden");
    }
    let escaped = url.replace('\'', "''");
    util::run_powershell(&format!("Start-Process '{}'", escaped))?;
    Ok(())
}

pub fn export_markdown(libraries: &[SharePointLibrary], path: &Path) -> Result<()> {
    let mut md = String::from("# Synchronisierte SharePoint- & OneDrive-Bibliotheken\n\n");
    md.push_str("| Site / Name | Bibliothek | Typ | URL | Lokaler Ordner |\n");
    md.push_str("|---|---|---|---|---|\n");
    for l in libraries {
        md.push_str(&format!(
            "| {} | {} | {} | {} | `{}` |\n",
            l.site_title.replace('|', "/"),
            l.library_title.replace('|', "/"),
            l.library_type,
            l.url_namespace,
            l.mount_point
        ));
    }
    std::fs::write(path, md)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_library_scope_and_odopen() {
        let line = r#"3 cc7b63273c854207a78a12dc4496da38+3 5 "P10 - Prokopp" "Documents" 5 "https://contoso.sharepoint.com/sites/P10" "11e8cd6a-586c-42b7-a58b-6f62f5879e01" 576a59db6b184eb280f194a9522c7b4a 103f70cc308049b98605e8662fbc4bb0 d8c68e4e59f94775aa5d97a9434f2d05 1787160905 "C:\Users\Demo\P10" 1"#;
        let parsed = parse_library_scope_line(line, "user@contoso.com").unwrap();
        assert_eq!(parsed.site_title, "P10 - Prokopp");
        assert_eq!(parsed.library_title, "Documents");
        assert_eq!(parsed.site_id, "{576a59db-6b18-4eb2-80f1-94a9522c7b4a}");
        let uri = build_odopen_uri(
            &parsed.site_id,
            &parsed.web_id,
            &parsed.list_id,
            &parsed.user_email,
            &parsed.web_url,
            &parsed.site_title,
            &parsed.library_title,
        )
        .unwrap();
        assert!(uri.starts_with("odopen://sync/?siteId=%7B576a59db"));
    }
}
