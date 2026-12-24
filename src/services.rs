//! Identify services: which ports a device answers on, and what's running there.
//! For each open port: read what the service says first (SSH, FTP, mail and others
//! introduce themselves); otherwise ask it like a browser would (web page title and
//! server name), or for secure services, read the certificate's name. Then match
//! against well-known home products (NAS, media servers, routers, cameras...).
//! Only knocks and polite questions: nothing is logged in to or changed.

use crate::model::{now, port_name, DeviceKind, Shared};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Service {
    pub port: u16,
    /// What it is, in plain words ("Plex Media Server", "SSH", "Web page")
    pub name: String,
    /// What it said about itself (title, software and version, certificate name)
    pub detail: String,
    /// Encrypted (TLS)
    pub secure: bool,
    /// A web page you can open
    pub web: bool,
}

/// Ports looked at by "Identify services" (on top of any extra ones in Settings).
pub const MORE_PORTS: &[u16] = &[548, 554, 1400, 1883, 3689, 5000, 5001, 5357, 6690, 7000, 8008, 8009, 8060, 8443, 8883, 9295, 10001, 32469, 49152, 49153, 49154, 62078];

/// Devices being looked at now: id -> (done, total)
pub static RUNNING: LazyLock<Mutex<HashMap<u64, (usize, usize)>>> = LazyLock::new(Default::default);

// ───────────────────────────── naming ─────────────────────────────

const PRODUCTS: &[(&str, &str)] = &[
    ("plex", "Plex Media Server"),
    ("jellyfin", "Jellyfin media server"),
    ("emby", "Emby media server"),
    ("synology", "Synology NAS (DSM)"),
    ("diskstation", "Synology NAS (DSM)"),
    ("qnap", "QNAP NAS"),
    ("qts", "QNAP NAS"),
    ("ugreen", "UGREEN NAS"),
    ("ugos", "UGREEN NAS"),
    ("truenas", "TrueNAS"),
    ("openmediavault", "OpenMediaVault NAS"),
    ("unraid", "Unraid server"),
    ("proxmox", "Proxmox server"),
    ("unifi", "UniFi"),
    ("ubiquiti", "UniFi"),
    ("home assistant", "Home Assistant"),
    ("homebridge", "Homebridge"),
    ("node-red", "Node-RED"),
    ("zigbee2mqtt", "Zigbee2MQTT"),
    ("esphome", "ESPHome device"),
    ("tasmota", "Tasmota smart device"),
    ("shelly", "Shelly smart device"),
    ("pi-hole", "Pi-hole ad blocker"),
    ("adguard", "AdGuard Home"),
    ("octoprint", "OctoPrint (3D printer)"),
    ("portainer", "Portainer"),
    ("nextcloud", "Nextcloud"),
    ("immich", "Immich photos"),
    ("photoprism", "PhotoPrism"),
    ("vaultwarden", "Vaultwarden passwords"),
    ("bitwarden", "Bitwarden passwords"),
    ("grafana", "Grafana"),
    ("nginx proxy manager", "Nginx Proxy Manager"),
    ("traefik", "Traefik"),
    ("cockpit", "Cockpit server admin"),
    ("webmin", "Webmin server admin"),
    ("sonarr", "Sonarr"),
    ("radarr", "Radarr"),
    ("qbittorrent", "qBittorrent"),
    ("transmission", "Transmission"),
    ("sabnzbd", "SABnzbd"),
    ("gitea", "Gitea"),
    ("jenkins", "Jenkins"),
    ("hikvision", "Hikvision camera"),
    ("dahua", "Dahua camera"),
    ("reolink", "Reolink camera"),
    ("amcrest", "Amcrest camera"),
    ("openwrt", "OpenWrt router"),
    ("luci", "OpenWrt router"),
    ("pfsense", "pfSense firewall"),
    ("opnsense", "OPNsense firewall"),
    ("routeros", "MikroTik router"),
    ("mikrotik", "MikroTik router"),
    ("fritz!box", "FRITZ!Box router"),
    ("asuswrt", "ASUS router"),
    ("netgear", "NETGEAR device"),
    ("tp-link", "TP-Link device"),
    ("tplink", "TP-Link device"),
    ("eero", "eero router"),
    ("sonos", "Sonos speaker"),
    ("roku", "Roku"),
    ("kodi", "Kodi"),
    ("hp ", "HP printer"),
    ("hewlett", "HP printer"),
    ("brother", "Brother printer"),
    ("epson", "Epson printer"),
    ("canon", "Canon printer"),
    ("cups", "Printer sharing (CUPS)"),
    ("openssh", "SSH (OpenSSH)"),
    ("dropbear", "SSH (Dropbear)"),
    ("microsoft-iis", "Web server (IIS)"),
    ("minecraft", "Minecraft server"),
];

/// Match a product name in what the service said.
pub fn product(text: &str) -> Option<&'static str> {
    let t = format!(" {} ", text.to_lowercase());
    PRODUCTS.iter().find(|(k, _)| t.contains(k)).map(|(_, v)| *v)
}

fn clean(s: &str, max: usize) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        format!("{}\u{2026}", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

/// The <title> of a web page.
pub fn title(html: &str) -> Option<String> {
    let low = html.to_lowercase();
    let i = low.find("<title")?;
    let start = low[i..].find('>')? + i + 1;
    let end = low[start..].find("</title")? + start;
    let t = html[start..end].replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">");
    let t = clean(&t, 80);
    (!t.is_empty()).then_some(t)
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| clean(v, 60)))
}

// ───────────────────────────── talking to a port ─────────────────────────────

fn connect(ip: Ipv4Addr, port: u16, ms: u64) -> Option<TcpStream> {
    let s = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_millis(ms)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok();
    s.set_write_timeout(Some(Duration::from_millis(1500))).ok();
    Some(s)
}

fn read_some(s: &mut TcpStream, max: usize) -> Vec<u8> {
    let mut out = vec![];
    let mut buf = [0u8; 4096];
    while out.len() < max {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

/// What a service says by itself right after connecting.
fn banner(ip: Ipv4Addr, port: u16) -> Option<Vec<u8>> {
    let mut s = connect(ip, port, 1200)?;
    s.set_read_timeout(Some(Duration::from_millis(1200))).ok();
    let mut buf = [0u8; 1024];
    match s.read(&mut buf) {
        Ok(n) if n > 0 => Some(buf[..n].to_vec()),
        _ => None,
    }
}

/// A TLS 1.2 hello. Servers answer with their certificate in the clear.
fn client_hello() -> Vec<u8> {
    let mut body = vec![0x03, 0x03];
    let seed = now() as u64 ^ 0x9E37_79B9_7F4A_7C15;
    body.extend((0..32u64).map(|i| (seed.wrapping_mul(i + 1) >> 13) as u8));
    body.push(0);
    let suites: [u16; 10] = [0xc02f, 0xc030, 0xc02b, 0xc02c, 0xcca8, 0xcca9, 0x009c, 0x009d, 0x002f, 0x0035];
    body.extend(((suites.len() * 2) as u16).to_be_bytes());
    for c in suites {
        body.extend(c.to_be_bytes());
    }
    body.extend([1, 0]);
    let ext: Vec<u8> = [
        &[0x00, 0x0a, 0x00, 0x08, 0x00, 0x06, 0x00, 0x1d, 0x00, 0x17, 0x00, 0x18][..],
        &[0x00, 0x0b, 0x00, 0x02, 0x01, 0x00],
        &[0x00, 0x0d, 0x00, 0x0a, 0x00, 0x08, 0x04, 0x01, 0x05, 0x01, 0x04, 0x03, 0x08, 0x04],
        &[0x00, 0x17, 0x00, 0x00],
        &[0xff, 0x01, 0x00, 0x01, 0x00],
    ]
    .concat();
    body.extend((ext.len() as u16).to_be_bytes());
    body.extend(ext);
    let mut hs = vec![0x01];
    hs.extend(&(body.len() as u32).to_be_bytes()[1..]);
    hs.extend(body);
    let mut rec = vec![0x16, 0x03, 0x01];
    rec.extend((hs.len() as u16).to_be_bytes());
    rec.extend(hs);
    rec
}

/// The name on the first certificate in a TLS answer (the last "common name" in it is the subject's).
pub fn cert_name(answer: &[u8]) -> Option<String> {
    // join the handshake records
    let mut hs = vec![];
    let mut i = 0;
    while i + 5 <= answer.len() && answer[i] == 0x16 {
        let len = u16::from_be_bytes([answer[i + 3], answer[i + 4]]) as usize;
        let end = (i + 5 + len).min(answer.len());
        hs.extend_from_slice(&answer[i + 5..end]);
        i += 5 + len;
    }
    let mut j = 0;
    while j + 4 <= hs.len() {
        let typ = hs[j];
        let len = u32::from_be_bytes([0, hs[j + 1], hs[j + 2], hs[j + 3]]) as usize;
        if typ == 11 && j + 10 <= hs.len() {
            let clen = u32::from_be_bytes([0, hs[j + 7], hs[j + 8], hs[j + 9]]) as usize;
            let cert = &hs[j + 10..(j + 10 + clen).min(hs.len())];
            let mut name = None;
            let mut k = 0;
            while k + 7 < cert.len() {
                if cert[k..k + 5] == [0x06, 0x03, 0x55, 0x04, 0x03] && matches!(cert[k + 5], 0x0c | 0x13 | 0x16) {
                    let l = cert[k + 6] as usize;
                    if k + 7 + l <= cert.len() {
                        name = Some(String::from_utf8_lossy(&cert[k + 7..k + 7 + l]).to_string());
                    }
                }
                k += 1;
            }
            return name.map(|n| clean(&n, 60));
        }
        j += 4 + len;
    }
    None
}

/// Does the port speak TLS? Some(certificate name or "")
fn tls(ip: Ipv4Addr, port: u16) -> Option<String> {
    let mut s = connect(ip, port, 1200)?;
    s.write_all(&client_hello()).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok();
    let a = read_some(&mut s, 16 * 1024);
    if a.first().map(|b| *b == 0x16 || *b == 0x15).unwrap_or(false) && a.get(1) == Some(&3) {
        Some(cert_name(&a).unwrap_or_default())
    } else {
        None
    }
}

/// A plain web request: (status line, headers, body)
fn http_get(ip: Ipv4Addr, port: u16, path: &str) -> Option<(String, String)> {
    let mut s = connect(ip, port, 1200)?;
    write!(s, "GET {} HTTP/1.0\r\nHost: {}:{}\r\nUser-Agent: HomeNetWatch\r\nAccept: text/html,*/*\r\nConnection: close\r\n\r\n", path, ip, port).ok()?;
    let a = read_some(&mut s, 96 * 1024);
    let text = String::from_utf8_lossy(&a).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    (head.starts_with("HTTP/") || head.starts_with("RTSP/")).then(|| (head.to_string(), body.to_string()))
}

/// What's running on one port.
pub fn identify(ip: Ipv4Addr, port: u16) -> Service {
    let mut sv = Service { port, ..Default::default() };
    // 1) services that introduce themselves
    if let Some(b) = banner(ip, port) {
        let line = clean(String::from_utf8_lossy(&b).lines().next().unwrap_or(""), 80);
        let low = line.to_lowercase();
        let (name, detail) = if line.starts_with("SSH-") {
            (product(&line).unwrap_or("SSH (remote control)").to_string(), line.trim_start_matches("SSH-2.0-").to_string())
        } else if line.starts_with("220") && (low.contains("smtp") || low.contains("mail")) {
            ("Email server (SMTP)".into(), line)
        } else if line.starts_with("220") {
            ("File transfer (FTP)".into(), line)
        } else if line.starts_with("RFB ") {
            ("Screen sharing (VNC)".into(), line)
        } else if line.starts_with("+OK") {
            ("Email (POP3)".into(), line)
        } else if line.starts_with("* OK") {
            ("Email (IMAP)".into(), line)
        } else if b.len() > 5 && b[4] == 0x0a && b[5].is_ascii_digit() {
            let v: String = b[5..].iter().take_while(|c| **c != 0).map(|c| *c as char).collect();
            ("Database (MySQL / MariaDB)".into(), clean(&v, 40))
        } else if !line.is_empty() && line.chars().all(|c| !c.is_control()) {
            (product(&line).unwrap_or(port_name(port)).to_string(), line)
        } else {
            (port_name(port).to_string(), "binary protocol".into())
        };
        sv.name = name;
        sv.detail = detail;
        return sv;
    }
    // 2) secure (TLS): ask for the web page through Windows' or curl's own TLS; else the certificate name
    if let Some(cert) = tls(ip, port) {
        sv.secure = true;
        let r = crate::web::request(&format!("https://{}:{}/", ip, port), crate::web::Opts { method: "GET", timeout_ms: 5000, insecure: true, ..Default::default() });
        if let Ok(resp) = r {
            let html = String::from_utf8_lossy(&resp.body).to_string();
            let t = title(&html);
            let found = product(&format!("{} {} {}", t.clone().unwrap_or_default(), cert, &html.chars().take(4000).collect::<String>()));
            sv.web = true;
            sv.name = found.unwrap_or("Secure web page").to_string();
            sv.detail = [t, (!cert.is_empty()).then(|| format!("certificate: {}", cert))].into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ");
        } else {
            sv.name = product(&cert).unwrap_or(port_name(port)).to_string();
            sv.detail = if cert.is_empty() { "encrypted".into() } else { format!("encrypted \u{b7} certificate: {}", cert) };
        }
        return sv;
    }
    // 3) plain web page (follow one redirect)
    if let Some((head, mut body)) = http_get(ip, port, "/") {
        let mut h = head.clone();
        if head.starts_with("RTSP/") {
            sv.name = "Video stream (camera)".into();
            sv.detail = header(&head, "Server").unwrap_or_default();
            return sv;
        }
        let code: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        if (300..400).contains(&code) {
            if let Some(loc) = header(&head, "Location") {
                if loc.starts_with("https://") {
                    if let Ok(r) = crate::web::request(&loc, crate::web::Opts { method: "GET", timeout_ms: 5000, insecure: true, ..Default::default() }) {
                        body = String::from_utf8_lossy(&r.body).to_string();
                        sv.secure = loc.contains(&ip.to_string());
                    }
                } else if loc.starts_with('/') {
                    if let Some((h2, b2)) = http_get(ip, port, &loc) {
                        h = h2;
                        body = b2;
                    }
                }
            }
        }
        let t = title(&body);
        let server = header(&h, "Server");
        let found = product(&format!("{} {} {}", t.clone().unwrap_or_default(), server.clone().unwrap_or_default(), body.chars().take(4000).collect::<String>()));
        sv.web = true;
        sv.name = found.unwrap_or("Web page").to_string();
        sv.detail = [t, server.map(|s| format!("server: {}", s))].into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ");
        return sv;
    }
    // 4) quiet: only the usual meaning of the port number
    sv.name = port_name(port).to_string();
    sv.detail = "answers, but doesn't say what it is".into();
    sv
}

// ───────────────────────────── whole devices ─────────────────────────────

/// "8080, 9000-9100" -> ports
pub fn parse_ports(s: &str) -> Vec<u16> {
    let mut v = vec![];
    for part in s.split([',', ' ', ';']).map(|p| p.trim()).filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.trim().parse::<u16>(), b.trim().parse::<u16>()) {
                    if a >= 1 && a <= b && b - a <= 5000 {
                        v.extend(a..=b);
                    }
                }
            }
            None => {
                if let Ok(p) = part.parse::<u16>() {
                    if p >= 1 {
                        v.push(p);
                    }
                }
            }
        }
    }
    v
}

fn open_ports(id: u64, ip: Ipv4Addr, ports: &[u16]) -> Vec<u16> {
    let next = AtomicUsize::new(0);
    let open = Mutex::new(vec![]);
    let threads = if ports.len() > 2000 { 256 } else { 48 };
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= ports.len() {
                    break;
                }
                if crate::net::tcp_open(ip, ports[i], 400).is_some() {
                    open.lock().unwrap().push(ports[i]);
                }
                if i % 64 == 0 {
                    if let Some(e) = RUNNING.lock().unwrap().get_mut(&id) {
                        e.0 = i;
                    }
                }
            });
        }
    });
    let mut v = open.into_inner().unwrap();
    v.sort();
    v
}

/// Look at one device: `all` = every port (a minute or two), otherwise the common ones.
pub fn identify_device(shared: &Arc<Mutex<Shared>>, id: u64, all: bool) {
    let Some((ip, known, extra)) = ({
        let s = shared.lock().unwrap();
        s.device(id).map(|d| (d.ip, d.open_ports_seen.clone(), s.settings.extra_ports.clone()))
    }) else {
        return;
    };
    let ports: Vec<u16> = if all {
        (1..=65535).collect()
    } else {
        let mut v: Vec<u16> = crate::exposure::COMMON.iter().chain(MORE_PORTS).chain(crate::monitor::PROBE_PORTS.iter()).cloned().chain(known).chain(parse_ports(&extra)).collect();
        v.sort();
        v.dedup();
        v
    };
    {
        let mut r = RUNNING.lock().unwrap();
        if r.contains_key(&id) {
            return;
        }
        r.insert(id, (0, ports.len()));
    }
    let open = open_ports(id, ip, &ports);
    let found: Vec<Service> = std::thread::scope(|sc| {
        let hs: Vec<_> = open.iter().map(|p| sc.spawn(move || identify(ip, *p))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    RUNNING.lock().unwrap().remove(&id);
    let mut s = shared.lock().unwrap();
    if let Some(d) = s.device_mut(id) {
        d.services = found;
        d.services_checked = Some(now());
        for p in &open {
            if !d.ports_ever.contains(p) {
                d.ports_ever.push(*p);
            }
        }
        if let Some(k) = guess_kind(&d.services) {
            if d.kind == DeviceKind::Unknown {
                d.kind = k;
            }
        }
    }
    s.dirty = true;
}

/// A device type from what it runs (only used for devices of unknown type).
fn guess_kind(sv: &[Service]) -> Option<DeviceKind> {
    let names: String = sv.iter().map(|x| x.name.to_lowercase()).collect::<Vec<_>>().join(" ");
    if names.contains("nas") || names.contains("truenas") || names.contains("unraid") {
        Some(DeviceKind::Storage)
    } else if names.contains("printer") {
        Some(DeviceKind::Printer)
    } else if names.contains("camera") || names.contains("video stream") {
        Some(DeviceKind::Camera)
    } else if names.contains("router") || names.contains("firewall") {
        Some(DeviceKind::NetworkGear)
    } else if names.contains("home assistant") || names.contains("homebridge") || names.contains("smart device") {
        Some(DeviceKind::SmartHome)
    } else {
        None
    }
}

/// Look at every device (common ports), a few at a time, in the background.
pub fn identify_all(shared: Arc<Mutex<Shared>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let ids: Vec<u64> = {
            let s = shared.lock().unwrap();
            let t = now();
            s.devices.iter().filter(|d| d.kind != DeviceKind::Internet && !d.paused && d.last_seen.map(|l| t - l < 3600).unwrap_or(false)).map(|d| d.id).collect()
        };
        let next = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..4 {
                sc.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= ids.len() {
                        break;
                    }
                    identify_device(&shared, ids[i], false);
                    ctx.request_repaint();
                });
            }
        });
        ctx.request_repaint();
    });
}

/// After a network scan: name what's on the ports already found, for devices not looked at yet.
pub fn identify_new(shared: Arc<Mutex<Shared>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let jobs: Vec<(u64, Ipv4Addr, Vec<u16>)> = {
            let s = shared.lock().unwrap();
            s.devices
                .iter()
                .filter(|d| d.services_checked.is_none() && !d.open_ports_seen.is_empty())
                .map(|d| (d.id, d.ip, d.open_ports_seen.iter().filter(|p| !d.services.iter().any(|x| x.port == **p)).cloned().collect()))
                .collect()
        };
        for (id, ip, ports) in jobs {
            let found: Vec<Service> = std::thread::scope(|sc| {
                let hs: Vec<_> = ports.iter().map(|p| sc.spawn(move || identify(ip, *p))).collect();
                hs.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            let mut s = shared.lock().unwrap();
            if let Some(d) = s.device_mut(id) {
                for f in found {
                    d.services.retain(|x| x.port != f.port);
                    d.services.push(f);
                }
                d.services.sort_by_key(|x| x.port);
            }
            s.dirty = true;
            drop(s);
            ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve_once(reply: &'static [u8], wait_for_request: bool) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming().take(6) {
                let Ok(mut c) = c else { continue };
                std::thread::spawn(move || {
                    if wait_for_request {
                        c.set_read_timeout(Some(Duration::from_millis(3000))).ok();
                        let mut b = [0u8; 2048];
                        let n = c.read(&mut b).unwrap_or(0);
                        if n == 0 || !b.starts_with(b"GET") {
                            return; // the banner try and the TLS try
                        }
                    }
                    let _ = c.write_all(reply);
                });
            }
        });
        port
    }

    #[test]
    fn names_what_it_finds() {
        let ssh = serve_once(b"SSH-2.0-OpenSSH_9.2p1 Debian-2\r\n", false);
        let s = identify(Ipv4Addr::LOCALHOST, ssh);
        assert_eq!(s.name, "SSH (OpenSSH)");
        assert!(s.detail.contains("OpenSSH_9.2p1"));
        let web = serve_once(b"HTTP/1.0 200 OK\r\nServer: nginx\r\nContent-Type: text/html\r\n\r\n<html><head><title>Plex</title></head></html>", true);
        let s = identify(Ipv4Addr::LOCALHOST, web);
        assert_eq!(s.name, "Plex Media Server");
        assert!(s.web);
        assert!(s.detail.contains("Plex") && s.detail.contains("nginx"), "{}", s.detail);
    }

    #[test]
    fn helpers() {
        assert_eq!(title("<HTML><TITLE> Synology&amp;DiskStation </TITLE>").as_deref(), Some("Synology&DiskStation"));
        assert_eq!(product("Welcome to UniFi OS"), Some("UniFi"));
        assert_eq!(parse_ports("8080, 9000-9002;x, 70000"), vec![8080, 9000, 9001, 9002]);
        // a certificate record with issuer CN then subject CN
        let cert: Vec<u8> = [&[0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x02][..], b"CA", &[0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x05], b"unifi", &[0, 0, 0]].concat();
        let mut hs = vec![11u8];
        let inner_len = cert.len() + 3;
        hs.extend(&((inner_len + 3) as u32).to_be_bytes()[1..]);
        hs.extend(&(inner_len as u32).to_be_bytes()[1..]);
        hs.extend(&(cert.len() as u32).to_be_bytes()[1..]);
        hs.extend(&cert);
        let mut rec = vec![0x16, 0x03, 0x03];
        rec.extend((hs.len() as u16).to_be_bytes());
        rec.extend(&hs);
        assert_eq!(cert_name(&rec).as_deref(), Some("unifi"));
        let hello = client_hello();
        assert_eq!(&hello[..3], &[0x16, 0x03, 0x01]);
        assert_eq!(u16::from_be_bytes([hello[3], hello[4]]) as usize, hello.len() - 5);
    }
}

#[cfg(test)]
mod live {
    // Real network, polite questions only, nothing saved:
    //   HNW_IDENTIFY=10.0.0.5 cargo test services::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn identify_here() {
        let mut ips: Vec<std::net::Ipv4Addr> = crate::net::default_gateway().into_iter().collect();
        if let Ok(v) = std::env::var("HNW_IDENTIFY") {
            ips.extend(v.split(',').filter_map(|x| x.trim().parse::<std::net::Ipv4Addr>().ok()));
        }
        for ip in ips {
            let mut ports: Vec<u16> = crate::exposure::COMMON.iter().chain(super::MORE_PORTS).cloned().collect();
            ports.sort();
            ports.dedup();
            let open = super::open_ports(0, ip, &ports);
            println!("{}: open {:?}", ip, open);
            for p in open {
                let s = super::identify(ip, p);
                println!("  {:>5}  {}  [{}]{}", p, s.name, s.detail, if s.secure { " (encrypted)" } else { "" });
            }
        }
    }
}
