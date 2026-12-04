use crate::model::{UsersSnapshot, WindowsUserAccount};
use crate::modules::LogFn;
use crate::util;
use anyhow::Result;
use serde::Deserialize;

const BUILTIN_USERS: &[&str] = &[
    "administrator",
    "guest",
    "gast",
    "defaultaccount",
    "wdagutilityaccount",
];

#[derive(Deserialize)]
struct PsUserRow {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "FullName", default)]
    full_name: Option<String>,
    #[serde(rename = "Description", default)]
    description: Option<String>,
    #[serde(rename = "Enabled", default)]
    enabled: bool,
    #[serde(rename = "Groups", default)]
    groups: Option<Vec<Option<String>>>,
}

pub fn collect(log: LogFn<'_>) -> UsersSnapshot {
    let mut snap = UsersSnapshot::default();

    let script = r#"
$groups = Get-LocalGroup -ErrorAction SilentlyContinue
$groupMap = @{}
foreach ($g in $groups) {
    $members = Get-LocalGroupMember -Group $g.Name -ErrorAction SilentlyContinue
    foreach ($m in $members) {
        $short = ($m.Name -split '\\')[-1]
        if (-not $groupMap.ContainsKey($short)) { $groupMap[$short] = @() }
        $groupMap[$short] += $g.Name
    }
}
$users = Get-LocalUser -ErrorAction SilentlyContinue | ForEach-Object {
    $gList = @()
    if ($groupMap.ContainsKey($_.Name)) {
        $gList = @($groupMap[$_.Name] | Where-Object { $_ })
    }
    [PSCustomObject]@{
        Name = $_.Name
        FullName = $_.FullName
        Description = $_.Description
        Enabled = [bool]$_.Enabled
        Groups = $gList
    }
}
@($users) | ConvertTo-Json -Depth 4
"#;

    match util::run_powershell(script) {
        Ok(json) => {
            let trimmed = json.trim();
            if !trimmed.is_empty() {
                let rows: Vec<PsUserRow> = if trimmed.starts_with('[') {
                    serde_json::from_str(trimmed).unwrap_or_default()
                } else {
                    serde_json::from_str::<PsUserRow>(trimmed)
                        .map(|r| vec![r])
                        .unwrap_or_default()
                };

                for r in rows {
                    let is_builtin = BUILTIN_USERS
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(&r.name));
                    let mut groups: Vec<String> = r
                        .groups
                        .unwrap_or_default()
                        .into_iter()
                        .flatten()
                        .collect();
                    groups.sort();
                    groups.dedup();

                    snap.accounts.push(WindowsUserAccount {
                        name: r.name,
                        full_name: r.full_name.unwrap_or_default(),
                        description: r.description.unwrap_or_default(),
                        enabled: r.enabled,
                        is_builtin,
                        groups,
                    });
                }
            }
        }
        Err(e) => {
            log(format!("  Benutzer-Scan Warnung: {}", e));
        }
    }

    snap.accounts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    log(format!(
        "  Windows-Benutzer: {} lokale Konten erkannt.",
        snap.accounts.len()
    ));
    snap
}

pub fn create_local_user(
    account: &WindowsUserAccount,
    temp_password: &str,
    log: LogFn<'_>,
) -> Result<()> {
    if account.is_builtin {
        log(format!("  [ÜBERSPRUNGEN] Systemkonto '{}' wird nicht neu angelegt.", account.name));
        return Ok(());
    }
    let name_esc = account.name.replace('\'', "''");
    let full_esc = account.full_name.replace('\'', "''");
    let desc_esc = account.description.replace('\'', "''");
    let pwd_esc = temp_password.replace('\'', "''");

    let mut script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$existing = Get-LocalUser -Name '{name}' -ErrorAction SilentlyContinue
if (-not $existing) {{
    $sec = ConvertTo-SecureString '{pwd}' -AsPlainText -Force
    New-LocalUser -Name '{name}' -FullName '{full}' -Description '{desc}' -Password $sec
}}
"#,
        name = name_esc,
        full = full_esc,
        desc = desc_esc,
        pwd = pwd_esc
    );

    for g in &account.groups {
        let g_esc = g.replace('\'', "''");
        script.push_str(&format!(
            "Add-LocalGroupMember -Group '{}' -Member '{}' -ErrorAction SilentlyContinue\n",
            g_esc, name_esc
        ));
    }

    util::run_powershell(&script)?;
    log(format!(
        "  [OK] Benutzerkonto '{}' angelegt/aktualisiert (Gruppen: {}).",
        account.name,
        account.groups.join(", ")
    ));
    Ok(())
}
