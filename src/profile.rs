use crate::model::MachineSnapshot;
use crate::modules::{self, LogFn};
use crate::sync;
use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub fn export_profile_zip(
    snap: &MachineSnapshot,
    assets_dir: &Path,
    zip_path: &Path,
    log: LogFn<'_>,
) -> Result<()> {
    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = std::fs::File::create(zip_path)
        .with_context(|| format!("Konnte Profil-Archiv '{}' nicht anlegen", zip_path.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 1. Write snapshot.json
    let json = serde_json::to_string_pretty(snap)?;
    zip.start_file("snapshot.json", options)?;
    zip.write_all(json.as_bytes())?;

    // 2. Write human-readable manual programs list & SharePoint libraries list
    let tmp_md = std::env::temp_dir().join("winsync_export_manual.md");
    if modules::programs::export_manual_list_markdown(&snap.programs.manual_programs, &tmp_md)
        .is_ok()
    {
        if let Ok(md_bytes) = std::fs::read(&tmp_md) {
            zip.start_file("manuelle_programme.md", options)?;
            zip.write_all(&md_bytes)?;
        }
        let _ = std::fs::remove_file(&tmp_md);
    }

    let tmp_sp = std::env::temp_dir().join("winsync_export_sharepoint.md");
    if modules::sharepoint::export_markdown(&snap.sharepoint.libraries, &tmp_sp).is_ok() {
        if let Ok(sp_bytes) = std::fs::read(&tmp_sp) {
            zip.start_file("sharepoint_bibliotheken.md", options)?;
            zip.write_all(&sp_bytes)?;
        }
        let _ = std::fs::remove_file(&tmp_sp);
    }

    // 3. Add all assets recursively under assets/
    let mut asset_count = 0usize;
    if assets_dir.exists() {
        add_dir_to_zip(&mut zip, assets_dir, assets_dir, options, &mut asset_count)?;
    }

    zip.finish()?;
    log(format!(
        "[OK] Profil '{}' mit {} Asset-Dateien exportiert nach: {}",
        snap.machine_name,
        asset_count,
        zip_path.display()
    ));
    Ok(())
}

fn add_dir_to_zip<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    root: &Path,
    dir: &Path,
    options: SimpleFileOptions,
    count: &mut usize,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            add_dir_to_zip(zip, root, &path, options, count)?;
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let zip_name = format!("assets/{}", rel.to_string_lossy().replace('\\', "/"));
                zip.start_file(zip_name, options)?;
                let data = std::fs::read(&path)?;
                zip.write_all(&data)?;
                *count += 1;
            }
        }
    }
    Ok(())
}

pub fn import_profile_zip(
    zip_path: &Path,
    target_sync_dir: &Path,
    log: LogFn<'_>,
) -> Result<MachineSnapshot> {
    let file = std::fs::File::open(zip_path)
        .with_context(|| format!("Konnte Profil-Archiv '{}' nicht öffnen", zip_path.display()))?;
    let mut archive = ZipArchive::new(file).context("Ungültiges ZIP-Profil-Archiv")?;

    std::fs::create_dir_all(target_sync_dir)?;
    let mut snapshot_opt: Option<MachineSnapshot> = None;
    let mut extracted_assets = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(safe_rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };

        if entry.is_dir() {
            continue;
        }

        let rel_str = safe_rel.to_string_lossy().replace('\\', "/");
        if rel_str == "snapshot.json" {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            let snap: MachineSnapshot =
                serde_json::from_str(&text).context("snapshot.json im Profil ist ungültig")?;
            snapshot_opt = Some(snap);
        } else if rel_str.starts_with("assets/") || rel_str == "manuelle_programme.md" {
            let dst = target_sync_dir.join(&safe_rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            std::fs::write(&dst, &buf)?;
            if rel_str.starts_with("assets/") {
                extracted_assets += 1;
            }
        }
    }

    let snap = snapshot_opt
        .ok_or_else(|| anyhow::anyhow!("Im Archiv fehlt die Datei 'snapshot.json'"))?;

    sync::save_snapshot_to_dir(&snap, target_sync_dir)?;

    log(format!(
        "[OK] Profil '{}' ({} Asset-Dateien) erfolgreich importiert!",
        snap.machine_name, extracted_assets
    ));
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profile_zip_roundtrip() {
        let tmp = std::env::temp_dir().join("winsync_profile_zip_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src_assets = tmp.join("src_assets");
        let dst_dir = tmp.join("dst_sync");
        let zip_file = tmp.join("demo.winsync.zip");

        std::fs::create_dir_all(src_assets.join("edge").join("Default")).unwrap();
        std::fs::write(src_assets.join("edge").join("Default").join("Bookmarks"), b"{}").unwrap();

        let mut snap = MachineSnapshot::default();
        snap.machine_name = "EXPORT-PC".into();

        let mut log = |_: String| {};
        export_profile_zip(&snap, &src_assets, &zip_file, &mut log).unwrap();
        assert!(zip_file.exists());

        let imported = import_profile_zip(&zip_file, &dst_dir, &mut log).unwrap();
        assert_eq!(imported.machine_name, "EXPORT-PC");
        assert!(dst_dir.join("assets").join("edge").join("Default").join("Bookmarks").exists());
        assert!(dst_dir.join("snapshot.json").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
