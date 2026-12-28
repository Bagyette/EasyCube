//! Public address, router port opening and the resource pack file server.
use crate::core::*;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, Arc},
    time::Duration,
};

const API: &str = "https://cube.yt/easycube/api/address";

/// Claims, renames or refreshes the address pointing at this connection. Returns (address, token).
pub fn claim(port: u16, token: &str, name: &str, suffix: &str) -> Res<(String, String)> {
    let body = json!({ "port": port, "token": (!token.is_empty()).then_some(token), "name": name, "suffix": suffix });
    let res: Value = match agent().post(API).send_json(body) {
        Ok(res) => res.into_json().map_err(e)?,
        Err(ureq::Error::Status(_, res)) => {
            let body: Value = res.into_json().unwrap_or_default();
            return Err(body["error"].as_str().unwrap_or("unavailable").into());
        }
        Err(err) => return Err(e(err)),
    };
    match (res["name"].as_str(), res["token"].as_str()) {
        (Some(name), Some(token)) => Ok((name.into(), token.into())),
        _ => Err("unavailable".into()),
    }
}

/// Gives the name up: it is only held while the server is online.
pub fn release(token: &str) -> Res<()> {
    agent().delete(API).send_json(json!({ "token": token })).map_err(e)?;
    Ok(())
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct Stats {
    pub servers: u64,
    pub players: u64,
    pub hours: u64,
}

pub fn stats() -> Res<Stats> {
    get_json("https://cube.yt/easycube/api/stats", &[])
}

/// Counts a running server: a random id and how many are playing, nothing else.
pub fn ping(id: &str, players: usize, stop: bool) {
    let _ = agent().post("https://cube.yt/easycube/api/ping").send_json(json!({ "id": id, "players": players, "stop": stop }));
}

pub fn lan_ip() -> Option<Ipv4Addr> {
    // Connecting a UDP socket sends nothing, it only picks the outgoing interface.
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ports {
    Opened,
    /// The router answers but the provider puts another NAT in front (CGNAT).
    Shared,
    Failed,
}

fn behind_carrier(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private() || (a == 100 && (64..128).contains(&b))
        }
        _ => false,
    }
}

/// Lets friends through the Windows firewall (game port and the next one, for the resource pack).
/// Asks for administrator rights once per port. macOS asks by itself; Linux desktops rarely block.
pub fn allow_firewall(_port: u16) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const HIDDEN: u32 = 0x0800_0000;
        let rule = format!("name=EasyCube-{_port}");
        let exists = std::process::Command::new("netsh")
            .args(["advfirewall", "firewall", "show", "rule", &rule])
            .creation_flags(HIDDEN).output().is_ok_and(|o| o.status.success());
        if !exists {
            // Only numbers go into this line.
            let add = format!("Start-Process netsh -Verb RunAs -WindowStyle Hidden -ArgumentList \
                'advfirewall firewall add rule {rule} dir=in action=allow protocol=TCP localport={_port}-{}'", _port + 1);
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", &add]).creation_flags(HIDDEN).status();
        }
    }
}

pub fn open_port(port: u16) -> Ports {
    let Some(lan) = lan_ip() else { return Ports::Failed };
    let options = igd_next::SearchOptions { timeout: Some(Duration::from_secs(4)), ..Default::default() };
    let Ok(gateway) = igd_next::search_gateway(options) else { return Ports::Failed };
    let local = SocketAddr::new(lan.into(), port);
    if gateway.add_port(igd_next::PortMappingProtocol::TCP, port, local, 0, "EasyCube").is_err() {
        return Ports::Failed;
    }
    match gateway.get_external_ip() {
        Ok(ip) if behind_carrier(ip) => Ports::Shared,
        _ => Ports::Opened,
    }
}

pub fn close_port(port: u16) {
    let options = igd_next::SearchOptions { timeout: Some(Duration::from_secs(2)), ..Default::default() };
    if let Ok(gateway) = igd_next::search_gateway(options) {
        let _ = gateway.remove_port(igd_next::PortMappingProtocol::TCP, port);
    }
}

/// Serves one file over HTTP so players can download a local resource pack.
pub struct FileServer(Arc<AtomicBool>);

impl FileServer {
    pub fn start(port: u16, file: PathBuf) -> Res<FileServer> {
        let listener = TcpListener::bind(("0.0.0.0", port)).map_err(e)?;
        listener.set_nonblocking(true).map_err(e)?;
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        let busy = Arc::new(());
        std::thread::spawn(move || {
            while flag.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                // At most 16 downloads at once: the port is open to the internet.
                if Arc::strong_count(&busy) > 16 {
                    continue;
                }
                let (file, slot) = (file.clone(), busy.clone());
                std::thread::spawn(move || {
                    let _slot = slot;
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                    let mut request = [0; 2048];
                    if stream.read(&mut request).is_err() {
                        return;
                    }
                    // The request path is ignored: there is only ever this one file.
                    let Ok(mut f) = std::fs::File::open(&file) else { return };
                    let Ok(size) = f.metadata().map(|m| m.len()) else { return };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n");
                    if stream.write_all(head.as_bytes()).is_ok() && !request.starts_with(b"HEAD") {
                        let _ = std::io::copy(&mut f, &mut stream);
                    }
                });
            }
        });
        Ok(FileServer(alive))
    }
}

impl Drop for FileServer {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}
