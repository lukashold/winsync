use anyhow::{Context, Result};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

/// Windows flag to avoid flashing console windows when running CLI helpers from GUI.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn run_hidden(program: &str, args: &[&str]) -> Result<Output> {
    Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .with_context(|| format!("Fehler beim Ausführen von '{} {:?}'", program, args))
}

pub fn run_powershell(script: &str) -> Result<String> {
    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .context("PowerShell konnte nicht gestartet werden")?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("PowerShell-Fehler: {}", stderr.trim());
    }
    Ok(stdout)
}

pub fn is_elevated() -> bool {
    let script = "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)";
    match run_powershell(script) {
        Ok(out) => out.trim().eq_ignore_ascii_case("true"),
        Err(_) => false,
    }
}

pub fn get_os_version() -> String {
    let script = "(Get-CimInstance Win32_OperatingSystem | Select-Object -ExpandProperty Caption) + ' (' + [System.Environment]::OSVersion.Version.ToString() + ')'";
    run_powershell(script)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Windows".to_string())
}

pub fn relaunch_as_admin() -> Result<()> {
    let exe = std::env::current_exe().context("Eigener Programmpfad nicht ermittelbar")?;
    let exe_str = exe.to_string_lossy().replace('\'', "''");
    let script = format!("Start-Process -FilePath '{}' -Verb RunAs", exe_str);
    let _ = run_powershell(&script)?;
    Ok(())
}

pub fn copy_file_if_exists(src: &Path, dst: &Path) -> Result<bool> {
    if !src.exists() {
        return Ok(false);
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src, dst)
        .with_context(|| format!("Kopieren fehlgeschlagen: {} -> {}", src.display(), dst.display()))?;
    Ok(true)
}
