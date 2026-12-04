use crate::model::MachineSnapshot;
use crate::modules::LogFn;
use crate::sync;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DISCOVERY_PORT: u16 = 47890;
pub const TRANSFER_PORT: u16 = 47891;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub magic: String,
    pub machine_name: String,
    pub port: u16,
}

#[derive(Debug, Clone)]
pub struct LanPeer {
    pub machine_name: String,
    pub ip: String,
    pub port: u16,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd")]
enum LanRequest {
    #[serde(rename = "get_bundle")]
    GetBundle { pin: String },
    #[serde(rename = "push_bundle")]
    PushBundle {
        pin: String,
        snapshot: MachineSnapshot,
        file_count: usize,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct LanResponse {
    ok: bool,
    error: Option<String>,
    snapshot: Option<MachineSnapshot>,
    file_count: usize,
}

pub fn generate_pin() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(123456);
    let pid = std::process::id();
    let code = (nanos ^ pid.wrapping_mul(2654435761)) % 900_000 + 100_000;
    format!("{:06}", code)
}

pub fn get_local_ipv4_addresses() -> Vec<String> {
    let script = "(Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '127.*' -and $_.IPAddress -notlike '169.254.*' } | Select-Object -ExpandProperty IPAddress) -join ','";
    match crate::util::run_powershell(script) {
        Ok(out) => out
            .trim()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub struct LanServer {
    pub pin: String,
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl LanServer {
    pub fn start(
        port: u16,
        sync_dir: PathBuf,
        shared_snapshot: Arc<Mutex<Option<MachineSnapshot>>>,
        on_log: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Result<Self> {
        let pin = generate_pin();
        let listener = TcpListener::bind(("0.0.0.0", port))
            .with_context(|| format!("Konnte TCP-Port {} nicht öffnen", port))?;
        listener.set_nonblocking(true)?;

        let stop = Arc::new(AtomicBool::new(false));

        // 1. UDP Broadcast beacon thread
        let stop_udp = stop.clone();
        let machine_name =
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WinSync-PC".to_string());
        std::thread::spawn(move || {
            if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
                let _ = sock.set_broadcast(true);
                let beacon = DiscoveryBeacon {
                    magic: "WINSYNC_V1".into(),
                    machine_name,
                    port,
                };
                if let Ok(payload) = serde_json::to_vec(&beacon) {
                    while !stop_udp.load(Ordering::Relaxed) {
                        let _ = sock.send_to(&payload, ("255.255.255.255", DISCOVERY_PORT));
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
        });

        // 2. TCP Transfer server thread
        let stop_tcp = stop.clone();
        let pin_srv = pin.clone();
        let log_srv = on_log.clone();
        std::thread::spawn(move || {
            log_srv(format!(
                "LAN-Server gestartet auf Port {} (PIN: {}).",
                port, pin_srv
            ));
            while !stop_tcp.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let pin_c = pin_srv.clone();
                        let dir_c = sync_dir.clone();
                        let snap_c = shared_snapshot.clone();
                        let log_c = log_srv.clone();
                        std::thread::spawn(move || {
                            log_c(format!("LAN-Verbindung von {}", addr));
                            if let Err(e) = handle_client(stream, &pin_c, &dir_c, &snap_c, &log_c) {
                                log_c(format!("LAN-Client Fehler ({}): {}", addr, e));
                            }
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => {
                        log_srv(format!("LAN-Accept Fehler: {}", e));
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
            }
            log_srv("LAN-Server gestoppt.".into());
        });

        Ok(Self { pin, port, stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for LanServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn write_json_frame<T: Serialize>(stream: &mut TcpStream, val: &T) -> Result<()> {
    let bytes = serde_json::to_vec(val)?;
    let len = bytes.len() as u32;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

fn read_json_frame<T: for<'de> Deserialize<'de>>(stream: &mut TcpStream) -> Result<T> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > 64 * 1024 * 1024 {
        anyhow::bail!("JSON-Frame zu groß ({} Bytes)", len);
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    let val = serde_json::from_slice(&buf)?;
    Ok(val)
}

fn collect_asset_files(assets_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut result = Vec::new();
    if !assets_dir.exists() {
        return result;
    }
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else if p.is_file() {
                    if let Ok(rel) = p.strip_prefix(root) {
                        let rel_str = rel.to_string_lossy().replace('\\', "/");
                        out.push((rel_str, p));
                    }
                }
            }
        }
    }
    walk(assets_dir, assets_dir, &mut result);
    result
}

fn send_files(stream: &mut TcpStream, files: &[(String, PathBuf)]) -> Result<()> {
    for (rel, path) in files {
        let data = std::fs::read(path)?;
        let path_bytes = rel.as_bytes();
        stream.write_all(&(path_bytes.len() as u32).to_le_bytes())?;
        stream.write_all(path_bytes)?;
        stream.write_all(&(data.len() as u64).to_le_bytes())?;
        stream.write_all(&data)?;
    }
    stream.flush()?;
    Ok(())
}

fn recv_files(stream: &mut TcpStream, count: usize, assets_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(assets_dir)?;
    for _ in 0..count {
        let mut plen_buf = [0u8; 4];
        stream.read_exact(&mut plen_buf)?;
        let plen = u32::from_le_bytes(plen_buf) as usize;
        if plen > 4096 {
            anyhow::bail!("Ungültige Pfadlänge");
        }
        let mut pbuf = vec![0u8; plen];
        stream.read_exact(&mut pbuf)?;
        let rel = String::from_utf8(pbuf)?;
        // Prevent path traversal
        if rel.contains("..") || rel.starts_with('/') || rel.contains(':') {
            anyhow::bail!("Unsicherer Dateipfad im Transfer: {}", rel);
        }

        let mut flen_buf = [0u8; 8];
        stream.read_exact(&mut flen_buf)?;
        let flen = u64::from_le_bytes(flen_buf) as usize;
        if flen > 256 * 1024 * 1024 {
            anyhow::bail!("Datei zu groß ({} Bytes)", flen);
        }
        let mut fbuf = vec![0u8; flen];
        stream.read_exact(&mut fbuf)?;

        let dst = assets_dir.join(rel.replace('/', "\\"));
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dst, &fbuf)?;
    }
    Ok(())
}

fn handle_client(
    mut stream: TcpStream,
    expected_pin: &str,
    sync_dir: &Path,
    shared_snapshot: &Arc<Mutex<Option<MachineSnapshot>>>,
    on_log: &Arc<dyn Fn(String) + Send + Sync>,
) -> Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;

    let req: LanRequest = read_json_frame(&mut stream)?;
    match req {
        LanRequest::GetBundle { pin } => {
            if pin != expected_pin {
                let resp = LanResponse {
                    ok: false,
                    error: Some("Ungültige PIN".into()),
                    snapshot: None,
                    file_count: 0,
                };
                write_json_frame(&mut stream, &resp)?;
                return Ok(());
            }

            let assets_dir = sync_dir.join("assets");
            let snap = {
                let guard = shared_snapshot.lock().unwrap();
                guard.clone()
            };

            let snap = match snap {
                Some(s) => s,
                None => {
                    on_log("LAN: Erstelle aktuellen System-Snapshot für anfragenden PC...".into());
                    let mut log_fn = |m: String| on_log(m);
                    let s = crate::modules::scan_system(Some(&assets_dir), &mut log_fn)?;
                    let _ = sync::save_snapshot_to_dir(&s, sync_dir);
                    if let Ok(mut guard) = shared_snapshot.lock() {
                        *guard = Some(s.clone());
                    }
                    s
                }
            };

            let files = collect_asset_files(&assets_dir);
            on_log(format!(
                "LAN: Sende Snapshot '{}' + {} Asset-Dateien...",
                snap.machine_name,
                files.len()
            ));
            let resp = LanResponse {
                ok: true,
                error: None,
                snapshot: Some(snap),
                file_count: files.len(),
            };
            write_json_frame(&mut stream, &resp)?;
            send_files(&mut stream, &files)?;
            on_log("LAN: Übertragung erfolgreich abgeschlossen.".into());
        }
        LanRequest::PushBundle {
            pin,
            snapshot,
            file_count,
        } => {
            if pin != expected_pin {
                let resp = LanResponse {
                    ok: false,
                    error: Some("Ungültige PIN".into()),
                    snapshot: None,
                    file_count: 0,
                };
                write_json_frame(&mut stream, &resp)?;
                return Ok(());
            }

            let assets_dir = sync_dir.join("assets");
            on_log(format!(
                "LAN: Empfange Snapshot von '{}' + {} Asset-Dateien...",
                snapshot.machine_name, file_count
            ));
            recv_files(&mut stream, file_count, &assets_dir)?;
            sync::save_snapshot_to_dir(&snapshot, sync_dir)?;
            let resp = LanResponse {
                ok: true,
                error: None,
                snapshot: None,
                file_count: 0,
            };
            write_json_frame(&mut stream, &resp)?;
            on_log("LAN: Empfangener Stand erfolgreich im Sync-Ordner gespeichert.".into());
        }
    }
    Ok(())
}

pub fn discover_peers(timeout: Duration) -> Vec<LanPeer> {
    let mut found: HashMap<String, LanPeer> = HashMap::new();
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) else {
        return Vec::new();
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));

    let local_ips = get_local_ipv4_addresses();
    let start = Instant::now();
    let mut buf = [0u8; 1024];

    while start.elapsed() < timeout {
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            if let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(&buf[..n]) {
                if beacon.magic == "WINSYNC_V1" {
                    let ip = src.ip().to_string();
                    if local_ips.contains(&ip) {
                        continue;
                    }
                    found.insert(
                        ip.clone(),
                        LanPeer {
                            machine_name: beacon.machine_name,
                            ip,
                            port: beacon.port,
                        },
                    );
                }
            }
        }
    }

    let mut list: Vec<LanPeer> = found.into_values().collect();
    list.sort_by(|a, b| a.machine_name.cmp(&b.machine_name));
    list
}

pub fn fetch_from_peer(
    ip: &str,
    port: u16,
    pin: &str,
    target_sync_dir: &Path,
    log: LogFn<'_>,
) -> Result<MachineSnapshot> {
    let addr = format!("{}:{}", ip.trim(), port);
    log(format!("Verbinde mit {} ...", addr));
    let mut stream = TcpStream::connect(&addr)
        .with_context(|| format!("Verbindung zu {} fehlgeschlagen", addr))?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;

    let req = LanRequest::GetBundle {
        pin: pin.trim().to_string(),
    };
    write_json_frame(&mut stream, &req)?;

    let resp: LanResponse = read_json_frame(&mut stream)?;
    if !resp.ok {
        anyhow::bail!(
            "Remote-PC lehnte Anfrage ab: {}",
            resp.error.unwrap_or_else(|| "Unbekannter Fehler".into())
        );
    }

    let snap = resp
        .snapshot
        .ok_or_else(|| anyhow::anyhow!("Kein Snapshot in der Antwort enthalten"))?;

    log(format!(
        "Empfange {} Asset-Dateien von '{}'...",
        resp.file_count, snap.machine_name
    ));
    let assets_dir = target_sync_dir.join("assets");
    recv_files(&mut stream, resp.file_count, &assets_dir)?;
    sync::save_snapshot_to_dir(&snap, target_sync_dir)?;

    log(format!(
        "[OK] Stand von '{}' erfolgreich über WLAN/LAN abgerufen!",
        snap.machine_name
    ));
    Ok(snap)
}

pub fn push_to_peer(
    ip: &str,
    port: u16,
    pin: &str,
    snapshot: &MachineSnapshot,
    source_sync_dir: &Path,
    log: LogFn<'_>,
) -> Result<()> {
    let addr = format!("{}:{}", ip.trim(), port);
    log(format!("Sende lokalen Stand an {} ...", addr));
    let mut stream = TcpStream::connect(&addr)
        .with_context(|| format!("Verbindung zu {} fehlgeschlagen", addr))?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(120)))?;

    let assets_dir = source_sync_dir.join("assets");
    let files = collect_asset_files(&assets_dir);

    let req = LanRequest::PushBundle {
        pin: pin.trim().to_string(),
        snapshot: snapshot.clone(),
        file_count: files.len(),
    };
    write_json_frame(&mut stream, &req)?;
    send_files(&mut stream, &files)?;

    let resp: LanResponse = read_json_frame(&mut stream)?;
    if !resp.ok {
        anyhow::bail!(
            "Remote-PC lehnte Push ab: {}",
            resp.error.unwrap_or_else(|| "Unbekannter Fehler".into())
        );
    }
    log(format!(
        "[OK] Lokaler Stand ({} Dateien) erfolgreich an {} übertragen!",
        files.len(),
        addr
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lan_fetch_roundtrip() {
        let tmp = std::env::temp_dir().join("winsync_lan_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("src");
        let dst_dir = tmp.join("dst");
        std::fs::create_dir_all(src_dir.join("assets").join("taskbar")).unwrap();
        std::fs::write(src_dir.join("assets").join("taskbar").join("demo.lnk"), b"hello").unwrap();

        let mut snap = MachineSnapshot::default();
        snap.machine_name = "TEST-HOST".into();

        let shared = Arc::new(Mutex::new(Some(snap)));
        let logger: Arc<dyn Fn(String) + Send + Sync> = Arc::new(|_| {});
        let srv = LanServer::start(47991, src_dir, shared, logger).unwrap();

        let mut log = |_: String| {};
        let fetched = fetch_from_peer("127.0.0.1", 47991, &srv.pin, &dst_dir, &mut log).unwrap();
        assert_eq!(fetched.machine_name, "TEST-HOST");
        assert!(dst_dir.join("assets").join("taskbar").join("demo.lnk").exists());

        srv.stop();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
