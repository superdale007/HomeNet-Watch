//! What's open to the internet through your router (port forwards), checked from inside:
//! 1. UPnP: asks the router for the forwards that programs and consoles opened by
//!    themselves (exact: port, device and description). Many routers have UPnP off.
//! 2. Loopback: knocks on your outside address from inside the home. Routers that support
//!    "loopback" (hairpin NAT, on by default on most, including UniFi) treat it like a
//!    visitor from the internet and pass it to the forwarded device. TCP only: forwards
//!    that are UDP only (some games, WireGuard) can't be confirmed this way.
//! Nothing is sent to any outside service.

use crate::model::{now, port_name, DeviceKind, Severity, Shared};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Ports worth trying in the quick check (services people forward most).
pub const COMMON: &[u16] = &[
    20, 21, 22, 23, 25, 53, 80, 81, 88, 110, 111, 135, 139, 143, 389, 443, 445, 465, 500, 587, 631, 873, 993, 995, 1025, 1080, 1194, 1433, 1521, 1723, 1883, 1900, 2000, 2049, 2082, 2083, 2086, 2087,
    2222, 2375, 2376, 3000, 3001, 3074, 3128, 3306, 3389, 3478, 3479, 3724, 4000, 4443, 4444, 4567, 5000, 5001, 5060, 5222, 5432, 5500, 5555, 5800, 5900, 5901, 6000, 6443, 6667, 6881, 7000, 7001,
    7080, 7443, 7777, 7778, 8000, 8001, 8008, 8009, 8010, 8060, 8069, 8080, 8081, 8082, 8083, 8084, 8085, 8086, 8087, 8088, 8089, 8090, 8096, 8123, 8181, 8200, 8211, 8222, 8291, 8443, 8444, 8448,
    8500, 8800, 8843, 8880, 8888, 8920, 8999, 9000, 9001, 9080, 9090, 9091, 9100, 9200, 9443, 9999, 10000, 10001, 11753, 12345, 16261, 19132, 19133, 25565, 25575, 26900, 27015, 27016, 27017,
    27036, 28015, 28016, 30120, 32400, 34197, 49152, 50000, 51413, 51820, 51866, 60000,
];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Forward {
    pub ext_port: u16,
    pub proto: String,
    pub client: String,
    pub int_port: u16,
    pub desc: String,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Exposed {
    pub port: u16,
    pub first_seen: i64,
    pub last_seen: i64,
    /// The router also answers this port on its home side (its own service, or a forward)
    pub router_too: bool,
    /// It's the router's own service (the same service answers at home), not a forward
    pub router_own: bool,
    /// Where it seems to go (a device name and address), if known or guessed
    pub goes_to: String,
    /// What answers there, as identified ("Plex Media Server", "Web page: title")
    pub service: String,
    /// From the router's UPnP list (exact) rather than a guess
    pub exact: bool,
    /// You said you know about it
    pub expected: bool,
    /// Not answering in the latest check
    pub gone: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub ports: Vec<Exposed>,
    pub upnp: Vec<Forward>,
    /// None = never asked; Some(false) = the router didn't answer (UPnP off)
    pub upnp_on: Option<bool>,
    pub public_ip: String,
    pub last_check: i64,
    pub last_full: i64,
    pub checked_once: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub running: bool,
    pub full: bool,
    pub done: usize,
    pub total: usize,
    pub message: String,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(load()));
pub static LIVE: LazyLock<Mutex<Live>> = LazyLock::new(Default::default);

fn file() -> std::path::PathBuf {
    crate::model::data_dir().join("port-forwards.json")
}
fn load() -> State {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn save(st: &State) {
    let _ = std::fs::create_dir_all(crate::model::data_dir());
    let _ = std::fs::write(file(), serde_json::to_vec_pretty(st).unwrap_or_default());
}
pub fn state() -> State {
    STATE.lock().unwrap().clone()
}
pub fn set_expected(port: u16, yes: bool) {
    let mut st = STATE.lock().unwrap();
    if let Some(e) = st.ports.iter_mut().find(|e| e.port == port) {
        e.expected = yes;
    }
    save(&st);
}

// ───────────────────────────── tiny HTTP for the router ─────────────────────────────

fn split(url: &str) -> Option<(String, u16, String)> {
    let rest = url.strip_prefix("http://")?;
    let (hp, path) = rest.split_once('/').map(|(a, b)| (a, format!("/{}", b))).unwrap_or((rest, "/".into()));
    let (h, p) = hp.rsplit_once(':').map(|(h, p)| (h.to_string(), p.parse().unwrap_or(80))).unwrap_or((hp.to_string(), 80));
    Some((h, p, path))
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let Some(nl) = b[i..].windows(2).position(|w| w == b"\r\n") else { break };
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[i..i + nl]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        i += nl + 2;
        if size == 0 || i + size > b.len() {
            break;
        }
        out.extend_from_slice(&b[i..i + size]);
        i += size + 2;
    }
    out
}

/// A plain HTTP request on the home network. (status, body)
pub fn http(method: &str, url: &str, headers: &[(&str, &str)], body: &str) -> Result<(u16, String), String> {
    let (host, port, path) = split(url).ok_or("not an http address")?;
    let ip: Ipv4Addr = host.parse().map_err(|_| "not a home address".to_string())?;
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, host, port, body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = vec![];
    let _ = s.take(2 * 1024 * 1024).read_to_end(&mut buf);
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
    let head = String::from_utf8_lossy(&buf[..end]).to_lowercase();
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let raw = &buf[end + 4..];
    let body = if head.contains("transfer-encoding: chunked") { dechunk(raw) } else { raw.to_vec() };
    Ok((status, String::from_utf8_lossy(&body).to_string()))
}

fn tag(xml: &str, name: &str) -> Option<String> {
    // matches <name> and <x:name>
    let mut from = 0;
    while let Some(i) = xml[from..].find(name) {
        let at = from + i;
        let before = xml[..at].rfind('<')?;
        let between = &xml[before + 1..at];
        let after = xml[at + name.len()..].chars().next();
        if !between.starts_with('/') && !between.contains(' ') && !between.contains('>') && after == Some('>') {
            let start = at + name.len() + 1;
            let end = xml[start..].find("</")? + start;
            return Some(xml[start..end].trim().to_string());
        }
        from = at + name.len();
    }
    None
}

/// The router's UPnP port forwarding service: (control address, service type).
fn find_upnp() -> Option<(String, String)> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.set_read_timeout(Some(Duration::from_millis(400))).ok();
    for st in ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", "urn:schemas-upnp-org:service:WANIPConnection:1", "urn:schemas-upnp-org:service:WANPPPConnection:1"] {
        let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {}\r\n\r\n", st);
        let _ = sock.send_to(msg.as_bytes(), "239.255.255.250:1900");
    }
    let mut locations: Vec<String> = vec![];
    let until = Instant::now() + Duration::from_millis(2500);
    let mut buf = [0u8; 2048];
    while Instant::now() < until {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            for l in text.lines() {
                if let Some((k, v)) = l.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("location") {
                        let v = v.trim().to_string();
                        if !locations.contains(&v) {
                            locations.push(v);
                        }
                    }
                }
            }
        }
    }
    for loc in locations {
        let Ok((200, xml)) = http("GET", &loc, &[], "") else { continue };
        for service in ["WANIPConnection", "WANPPPConnection"] {
            let mut from = 0;
            while let Some(i) = xml[from..].find("<service>").map(|i| i + from) {
                let end = xml[i..].find("</service>").map(|e| e + i).unwrap_or(xml.len());
                let block = &xml[i..end];
                if let (Some(st), Some(ctrl)) = (tag(block, "serviceType"), tag(block, "controlURL")) {
                    if st.contains(service) {
                        let base = tag(&xml, "URLBase").unwrap_or_else(|| {
                            let (h, p, _) = split(&loc).unwrap_or_default();
                            format!("http://{}:{}", h, p)
                        });
                        let url = if ctrl.starts_with("http") { ctrl } else { format!("{}/{}", base.trim_end_matches('/'), ctrl.trim_start_matches('/')) };
                        return Some((url, st));
                    }
                }
                from = end;
            }
        }
    }
    None
}

/// Every forward listed by the router's UPnP. None = UPnP isn't answering.
pub fn upnp_forwards() -> Option<Vec<Forward>> {
    let (ctrl, st) = find_upnp()?;
    let mut out = vec![];
    for i in 0..256 {
        let body = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:GetGenericPortMappingEntry xmlns:u=\"{}\"><NewPortMappingIndex>{}</NewPortMappingIndex></u:GetGenericPortMappingEntry></s:Body></s:Envelope>",
            st, i
        );
        let action = format!("\"{}#GetGenericPortMappingEntry\"", st);
        let Ok((code, xml)) = http("POST", &ctrl, &[("Content-Type", "text/xml; charset=\"utf-8\""), ("SOAPAction", &action)], &body) else { break };
        if code != 200 {
            break;
        }
        out.push(Forward {
            ext_port: tag(&xml, "NewExternalPort").and_then(|x| x.parse().ok()).unwrap_or(0),
            proto: tag(&xml, "NewProtocol").unwrap_or_default(),
            client: tag(&xml, "NewInternalClient").unwrap_or_default(),
            int_port: tag(&xml, "NewInternalPort").and_then(|x| x.parse().ok()).unwrap_or(0),
            desc: tag(&xml, "NewPortMappingDescription").unwrap_or_default(),
            enabled: tag(&xml, "NewEnabled").map(|x| x != "0").unwrap_or(true),
        });
    }
    Some(out)
}

// ───────────────────────────── the check ─────────────────────────────

/// Knock on `ports` at `ip` (TCP), many at once. Returns the ones that answered.
fn knock(ip: Ipv4Addr, ports: &[u16], timeout_ms: u32) -> Vec<u16> {
    let next = AtomicUsize::new(0);
    let open = Mutex::new(vec![]);
    let threads = if ports.len() > 1000 { 256 } else { 64 };
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= ports.len() {
                    break;
                }
                if crate::net::tcp_open(ip, ports[i], timeout_ms).is_some() {
                    open.lock().unwrap().push(ports[i]);
                }
                if i % 256 == 0 {
                    LIVE.lock().unwrap().done = i;
                }
            });
        }
    });
    let mut v = open.into_inner().unwrap();
    v.sort();
    v
}

/// Run a check (quick: common ports plus ones found before; full: every port).
pub fn check(shared: &Arc<Mutex<Shared>>, full: bool) -> Result<String, String> {
    {
        let mut l = LIVE.lock().unwrap();
        if l.running {
            return Err("A check is already running.".into());
        }
        *l = Live { running: true, full, done: 0, total: 0, message: "Asking the router for its UPnP list\u{2026}".into() };
    }
    let r = run_check(shared, full);
    let mut l = LIVE.lock().unwrap();
    l.running = false;
    l.message = match &r {
        Ok(m) | Err(m) => m.clone(),
    };
    r
}

fn run_check(shared: &Arc<Mutex<Shared>>, full: bool) -> Result<String, String> {
    let (public, gateway, devices, known_services) = {
        let s = shared.lock().unwrap();
        let devices: Vec<(String, Ipv4Addr)> = s.devices.iter().filter(|d| d.kind != DeviceKind::Internet && Some(d.ip) != s.gateway).map(|d| (d.name.clone(), d.ip)).collect();
        // services already identified at home, to recognise forwards whose inside port differs
        let known_services: Vec<(String, Ipv4Addr, crate::services::Service)> = s
            .devices
            .iter()
            .filter(|d| Some(d.ip) != s.gateway)
            .flat_map(|d| d.services.iter().map(move |sv| (d.name.clone(), d.ip, sv.clone())))
            .collect();
        (s.external_ip.clone(), s.gateway, devices, known_services)
    };
    let name_of = |ip: &str| devices.iter().find(|d| d.1.to_string() == ip).map(|d| format!("{} ({})", d.0, d.1)).unwrap_or_else(|| ip.to_string());

    // 1) UPnP
    let upnp = upnp_forwards();

    // 2) loopback knocks on the outside address
    let public: Ipv4Addr = public.as_deref().and_then(|p| p.parse().ok()).ok_or("Your outside address isn't known yet (HomeNet Watch looks it up when it starts). Try again in a minute.")?;
    let known: Vec<u16> = STATE.lock().unwrap().ports.iter().map(|e| e.port).collect();
    let ports: Vec<u16> = if full {
        (1..=65535).collect()
    } else {
        let mut v: Vec<u16> = COMMON.iter().cloned().chain(known.iter().cloned()).chain(upnp.iter().flatten().map(|f| f.ext_port)).collect();
        v.sort();
        v.dedup();
        v
    };
    {
        let mut l = LIVE.lock().unwrap();
        l.total = ports.len();
        l.message = format!("Knocking on {} port{} of your outside address\u{2026}", ports.len(), if ports.len() == 1 { "" } else { "s" });
    }
    let open = knock(public, &ports, if full { 600 } else { 900 });

    // 3) for each: does the router answer it on its home side, and which device might it go to?
    let mut found: Vec<Exposed> = vec![];
    for p in &open {
        let router_too = gateway.map(|g| crate::net::tcp_open(g, *p, 500).is_some()).unwrap_or(false);
        LIVE.lock().unwrap().message = format!("Finding out what answers on port {}\u{2026}", p);
        let sv = crate::services::identify(public, *p);
        let says = !sv.detail.is_empty() && !sv.detail.starts_with("answers, but");
        let service = if says { format!("{} ({})", sv.name, sv.detail) } else { sv.name.clone() };
        // the same service seen at home (same name and what it says about itself), on any port
        let same: Vec<String> = known_services
            .iter()
            .filter(|(_, _, k)| says && k.name == sv.name && k.detail == sv.detail)
            .map(|(n, ip, k)| format!("{} ({}) port {}", n, ip, k.port))
            .collect();
        let mapped = upnp.iter().flatten().find(|f| f.ext_port == *p && f.proto.eq_ignore_ascii_case("TCP"));
        // Knocking from inside also reaches the router's own services (SSH, DNS, its settings
        // pages), which usually can't be reached from the internet. If the router answers the
        // same port at home with the very same service, it's the router itself, not a forward.
        if router_too && mapped.is_none() {
            if let Some(g) = gateway {
                let home = crate::services::identify(g, *p);
                if home.name == sv.name && home.detail == sv.detail && home.secure == sv.secure {
                    found.push(Exposed { port: *p, router_too, router_own: true, service, ..Default::default() });
                    continue;
                }
            }
        }
        let (goes_to, exact) = match mapped {
            Some(f) => (format!("{} port {}{}", name_of(&f.client), f.int_port, if f.desc.is_empty() { String::new() } else { format!(" \u{201c}{}\u{201d}", f.desc) }), true),
            None if !same.is_empty() => (format!("probably {} (the same service answers there)", same.join(" or ")), false),
            None => {
                // a device answering on the same port at home is a likely destination
                let hit = std::thread::scope(|sc| {
                    let hs: Vec<_> = devices.iter().take(96).map(|d| sc.spawn(move || crate::net::tcp_open(d.1, *p, 400).map(|_| format!("{} ({})", d.0, d.1)))).collect();
                    hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect::<Vec<_>>()
                });
                (if hit.is_empty() { String::new() } else { format!("probably {}", hit.join(" or ")) }, false)
            }
        };
        found.push(Exposed { port: *p, router_too, goes_to, exact, service, ..Default::default() });
    }

    // 4) compare with last time, alert, save
    let t = now();
    let mut alerts: Vec<(Severity, String)> = vec![];
    let mut st = STATE.lock().unwrap();
    let first = !st.checked_once;
    for f in &found {
        match st.ports.iter_mut().find(|e| e.port == f.port) {
            Some(e) => {
                e.last_seen = t;
                e.gone = false;
                e.router_too = f.router_too;
                e.router_own = f.router_own;
                e.service = f.service.clone();
                if !f.goes_to.is_empty() || f.exact {
                    e.goes_to = f.goes_to.clone();
                    e.exact = f.exact;
                }
            }
            None => {
                let mut e = f.clone();
                e.first_seen = t;
                e.last_seen = t;
                if !first && !f.router_own {
                    alerts.push((Severity::Warning, format!("Port {} ({}) is now open to the internet{}.", f.port, if f.service.is_empty() { port_name(f.port).to_string() } else { f.service.clone() }, if f.goes_to.is_empty() { String::new() } else { format!(": it goes to {}", f.goes_to) })));
                }
                st.ports.push(e);
            }
        }
    }
    // only ports actually knocked on can be "gone"
    for e in st.ports.iter_mut() {
        if ports.contains(&e.port) && !open.contains(&e.port) && !e.gone {
            e.gone = true;
            if !first && !e.router_own {
                alerts.push((Severity::Info, format!("Port {} ({}) is no longer open to the internet.", e.port, port_name(e.port))));
            }
        }
    }
    st.ports.sort_by_key(|e| (e.gone, e.port));
    if let Some(list) = &upnp {
        if st.upnp_on.is_some() {
            for f in list.iter().filter(|f| !st.upnp.contains(f)) {
                alerts.push((
                    Severity::Warning,
                    format!(
                        "A program asked your router to open port {} ({}) to the internet (UPnP), forwarding to {} port {}{}.",
                        f.ext_port,
                        f.proto,
                        name_of(&f.client),
                        f.int_port,
                        if f.desc.is_empty() { String::new() } else { format!(" \u{201c}{}\u{201d}", f.desc) }
                    ),
                ));
            }
        }
        st.upnp = list.clone();
    }
    st.upnp_on = Some(upnp.is_some());
    st.public_ip = public.to_string();
    st.last_check = t;
    if full {
        st.last_full = t;
    }
    let open_now: Vec<String> = st.ports.iter().filter(|e| !e.gone && !e.router_own).map(|e| format!("{} ({})", e.port, port_name(e.port))).collect();
    if first && !open_now.is_empty() {
        alerts.push((Severity::Warning, format!("{} port{} open to the internet through your router: {}. See the Port forwards page.", open_now.len(), if open_now.len() == 1 { " is" } else { "s are" }, open_now.join(", "))));
    }
    st.checked_once = true;
    save(&st);
    let summary = format!(
        "Checked {} port{}: {} open to the internet, {} the router's own (home side){}.",
        ports.len(),
        if ports.len() == 1 { "" } else { "s" },
        found.iter().filter(|f| !f.router_own).count(),
        found.iter().filter(|f| f.router_own).count(),
        match &upnp {
            Some(l) => format!(", {} UPnP forward{}", l.len(), if l.len() == 1 { "" } else { "s" }),
            None => String::new(),
        }
    );
    drop(st);
    let mut s = shared.lock().unwrap();
    for (sev, m) in alerts {
        s.add_alert("port-forward", sev, None, m);
    }
    Ok(summary)
}

/// A quick check once a day (and a few minutes after starting).
pub fn start(shared: Arc<Mutex<Shared>>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(180));
        loop {
            let (auto, persist) = {
                let s = shared.lock().unwrap();
                (s.settings.exposure_auto, s.persist)
            };
            let last = STATE.lock().unwrap().last_check;
            if auto && persist && now() - last > 86400 {
                let _ = check(&shared, false);
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_router_answers() {
        let xml = "<?xml version=\"1.0\"?><root><URLBase>http://192.168.1.1:5000</URLBase><device><serviceList><service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/l3f</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl/IPConn</controlURL></service></serviceList></device></root>";
        assert_eq!(tag(xml, "URLBase").as_deref(), Some("http://192.168.1.1:5000"));
        let soap = "<s:Envelope><s:Body><u:GetGenericPortMappingEntryResponse xmlns:u=\"x\"><NewRemoteHost></NewRemoteHost><NewExternalPort>25565</NewExternalPort><NewProtocol>TCP</NewProtocol><NewInternalPort>25565</NewInternalPort><NewInternalClient>192.168.1.10</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Minecraft</NewPortMappingDescription></u:GetGenericPortMappingEntryResponse></s:Body></s:Envelope>";
        assert_eq!(tag(soap, "NewExternalPort").as_deref(), Some("25565"));
        assert_eq!(tag(soap, "NewInternalClient").as_deref(), Some("192.168.1.10"));
        assert_eq!(tag(soap, "NewRemoteHost").as_deref(), Some(""));
        assert_eq!(split("http://192.168.1.1:5000/rootDesc.xml"), Some(("192.168.1.1".into(), 5000, "/rootDesc.xml".into())));
        assert_eq!(dechunk(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"), b"hello world");
    }

    #[test]
    fn knocks_find_listening_ports() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let open = knock(Ipv4Addr::LOCALHOST, &[port, 1], 300);
        assert_eq!(open, vec![port]);
    }
}

/// Sample results for test pictures (kept in memory only, never saved).
pub fn sample() {
    let t = now();
    let e = |port: u16, service: &str, goes: &str, router_too: bool, expected: bool| Exposed {
        port,
        first_seen: t - 9 * 86400,
        last_seen: t,
        router_too,
        router_own: false,
        goes_to: goes.into(),
        service: service.into(),
        exact: false,
        expected,
        gone: false,
    };
    *STATE.lock().unwrap() = State {
        ports: vec![
            e(80, "Web page (Game portal \u{b7} server: nginx)", "probably game-server (192.168.1.10) port 880 (the same service answers there)", true, true),
            e(443, "Secure web page (Game portal \u{b7} certificate: game.example)", "probably game-server (192.168.1.10) port 4443 (the same service answers there)", true, true),
            e(3724, "Game server", "probably game-server (192.168.1.10)", false, false),
            e(25565, "Minecraft", "probably game-server (192.168.1.10)", false, true),
            e(8085, "", "", false, false),
            Exposed { port: 22, router_too: true, router_own: true, service: "SSH (OpenSSH) (OpenSSH_8.4p1)".into(), first_seen: t, last_seen: t, ..Default::default() },
            Exposed { port: 8443, router_too: true, router_own: true, service: "UniFi (UniFi Network · certificate: unifi)".into(), first_seen: t, last_seen: t, ..Default::default() },
        ],
        upnp: vec![],
        upnp_on: Some(false),
        public_ip: "203.0.113.43".into(),
        last_check: t - 300,
        last_full: t - 2 * 86400,
        checked_once: true,
    };
}

#[cfg(test)]
mod live {
    // Real network, read only, nothing saved: cargo test exposure::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn quick_check_here() {
        match super::upnp_forwards() {
            None => println!("UPnP: router didn't answer"),
            Some(v) => println!("UPnP: {} forwards {:?}", v.len(), v.iter().map(|f| (f.ext_port, f.proto.clone(), f.client.clone())).collect::<Vec<_>>()),
        }
        let ip: std::net::Ipv4Addr = crate::web::external_ip().unwrap().parse().unwrap();
        let t = std::time::Instant::now();
        let open = super::knock(ip, super::COMMON, 900);
        println!("loopback knock on {} common ports: open {:?} in {:.1}s", super::COMMON.len(), open, t.elapsed().as_secs_f32());
    }
}

#[cfg(test)]
mod live_own {
    // Real network, read only: cargo test exposure::live_own -- --ignored --nocapture
    #[test]
    #[ignore]
    fn router_own_or_forward() {
        let ip: std::net::Ipv4Addr = crate::web::external_ip().unwrap().parse().unwrap();
        let gw = crate::net::default_gateway().unwrap();
        for p in super::knock(ip, super::COMMON, 900) {
            let outside = crate::services::identify(ip, p);
            let router_too = crate::net::tcp_open(gw, p, 500).is_some();
            let home = if router_too { Some(crate::services::identify(gw, p)) } else { None };
            let own = home.as_ref().map(|h| h.name == outside.name && h.detail == outside.detail && h.secure == outside.secure).unwrap_or(false);
            println!("{:>5}  {:<28} [{}]  -> {}", p, outside.name, outside.detail, if own { "router's own" } else { "forward" });
        }
    }
}
