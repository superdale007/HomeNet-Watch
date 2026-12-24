//! The web page: open HomeNet Watch from a phone or another computer at home.
//! Mainly for the no-window mode on a Raspberry Pi, but it can be turned on in the
//! desktop app too. A small built-in web server (no extra libraries):
//! - password protected (the browser asks once); only a salted, stretched fingerprint of
//!   the password is stored; repeated wrong passwords lock that address out for a while
//! - answers only addresses inside your home network (private ranges)
//! - buttons send a special header that other websites can't, so a web page elsewhere
//!   can't press them for you

use crate::model::{now, DeviceKind, Severity, Shared, Status};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const INDEX: &str = include_str!("../assets/web/index.html");
const APP_JS: &str = include_str!("../assets/web/app.js");
const STYLE: &str = include_str!("../assets/web/style.css");

static ICON: LazyLock<Vec<u8>> = LazyLock::new(|| crate::shortcut::icon_png(96));
/// Authorization headers already checked (so the slow password check runs once per browser)
static GOOD: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// Wrong passwords per address: (count, first try)
static FAILS: LazyLock<Mutex<HashMap<IpAddr, (u32, Instant)>>> = LazyLock::new(Default::default);
static BUSY: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Default, Debug)]
pub struct WebStatus {
    pub listening: Option<u16>,
    pub error: Option<String>,
}
pub static STATUS: LazyLock<Mutex<WebStatus>> = LazyLock::new(Default::default);

// ───────────────────────────── passwords ─────────────────────────────

/// Stretched, salted fingerprint of a password.
pub fn hash_password(salt: &str, pass: &str) -> String {
    let mut h = crate::sha256::hex(format!("{}:{}", salt, pass).as_bytes());
    for _ in 0..20_000 {
        h = crate::sha256::hex(format!("{}{}", h, salt).as_bytes());
    }
    h
}

/// Set the password (and turn the web page on).
pub fn set_password(s: &mut Shared, pass: &str) -> Result<(), String> {
    if pass.chars().count() < 8 {
        return Err("Use at least 8 characters.".into());
    }
    let salt = crate::homeassistant::new_id() + &crate::homeassistant::new_id();
    s.settings.web_pass_hash = hash_password(&salt, pass);
    s.settings.web_salt = salt;
    s.settings.web_enabled = true;
    s.dirty = true;
    GOOD.lock().unwrap().clear();
    Ok(())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.trim().bytes().filter(|b| *b != b'=').collect();
    let mut out = vec![];
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Inside the home network (private, link-local, this computer, or a VPN-style 100.64/10 address)?
pub fn home_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || (v.octets()[0] == 100 && (v.octets()[1] & 0xC0) == 64),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().map(|m| home_address(IpAddr::V4(m))).unwrap_or(false),
    }
}

// ───────────────────────────── the server ─────────────────────────────

pub fn start(shared: Arc<Mutex<Shared>>, ctx: eframe::egui::Context, update: crate::update::UpdateRef) {
    std::thread::spawn(move || {
        let mut listener: Option<(TcpListener, u16)> = None;
        loop {
            let (want, port) = {
                let s = shared.lock().unwrap();
                (s.persist && s.settings.web_enabled && !s.settings.web_pass_hash.is_empty(), s.settings.web_port)
            };
            if !want || listener.as_ref().map(|l| l.1 != port).unwrap_or(false) {
                if listener.take().is_some() || !want {
                    STATUS.lock().unwrap().listening = None;
                }
            }
            if want && listener.is_none() {
                match TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))) {
                    Ok(l) => {
                        l.set_nonblocking(true).ok();
                        listener = Some((l, port));
                        *STATUS.lock().unwrap() = WebStatus { listening: Some(port), error: None };
                    }
                    Err(e) => {
                        *STATUS.lock().unwrap() = WebStatus { listening: None, error: Some(format!("couldn't use port {}: {}", port, e)) };
                        std::thread::sleep(Duration::from_secs(10));
                        continue;
                    }
                }
            }
            let Some((l, _)) = &listener else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            // take waiting visitors for about two seconds, then look at the settings again
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                match l.accept() {
                    Ok((stream, peer)) => {
                        if BUSY.load(Ordering::Relaxed) >= 16 {
                            continue; // dropped: too many at once
                        }
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        let (shared, ctx, update) = (shared.clone(), ctx.clone(), update.clone());
                        std::thread::spawn(move || {
                            let _ = serve(stream, peer, &shared, &ctx, &update);
                            BUSY.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(80)),
                }
            }
        }
    });
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut buf = vec![];
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 16 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let headers: HashMap<String, String> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0).min(64 * 1024);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(len);
    Some(Request { method, path, headers, body })
}

fn respond(stream: &mut TcpStream, code: u16, kind: &str, body: &[u8], extra: &str) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; frame-ancestors 'none'\r\nConnection: close\r\n{}\r\n",
        code,
        reason,
        kind,
        body.len(),
        extra
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn json_reply(stream: &mut TcpStream, v: &Value) -> std::io::Result<()> {
    respond(stream, 200, "application/json; charset=utf-8", v.to_string().as_bytes(), "")
}

/// Check the browser's password. Ok(()) or the reply to send.
fn check_auth(req: &Request, peer: IpAddr, shared: &Arc<Mutex<Shared>>) -> Result<(), (u16, &'static str)> {
    {
        let mut f = FAILS.lock().unwrap();
        if let Some((n, first)) = f.get(&peer).cloned() {
            if first.elapsed() > Duration::from_secs(600) {
                f.remove(&peer);
            } else if n >= 10 {
                return Err((429, "Too many wrong passwords from this device. Try again in 10 minutes."));
            }
        }
    }
    let header = req.headers.get("authorization").cloned().unwrap_or_default();
    if header.is_empty() {
        return Err((401, "Password needed."));
    }
    let key = crate::sha256::hex(header.as_bytes());
    if GOOD.lock().unwrap().contains(&key) {
        return Ok(());
    }
    let pass = header
        .strip_prefix("Basic ")
        .and_then(b64_decode)
        .map(|b| String::from_utf8_lossy(&b).to_string())
        .and_then(|up| up.split_once(':').map(|(_, p)| p.to_string()))
        .unwrap_or_default();
    let (salt, want) = {
        let s = shared.lock().unwrap();
        (s.settings.web_salt.clone(), s.settings.web_pass_hash.clone())
    };
    if !want.is_empty() && same(&hash_password(&salt, &pass), &want) {
        let mut g = GOOD.lock().unwrap();
        if g.len() > 50 {
            g.clear();
        }
        g.insert(key);
        FAILS.lock().unwrap().remove(&peer);
        Ok(())
    } else {
        let mut f = FAILS.lock().unwrap();
        let e = f.entry(peer).or_insert((0, Instant::now()));
        e.0 += 1;
        drop(f);
        std::thread::sleep(Duration::from_millis(800));
        Err((401, "Wrong password."))
    }
}

fn serve(mut stream: TcpStream, peer: SocketAddr, shared: &Arc<Mutex<Shared>>, ctx: &eframe::egui::Context, update: &crate::update::UpdateRef) -> std::io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    if !home_address(peer.ip()) {
        return respond(&mut stream, 403, "text/plain", b"HomeNet Watch only answers devices inside your home network.", "");
    }
    let Some(req) = read_request(&mut stream) else { return Ok(()) };
    if let Err((code, msg)) = check_auth(&req, peer.ip(), shared) {
        let extra = if code == 401 { "WWW-Authenticate: Basic realm=\"HomeNet Watch\", charset=\"UTF-8\"\r\n" } else { "" };
        return respond(&mut stream, code, "text/plain; charset=utf-8", msg.as_bytes(), extra);
    }
    let path = req.path.split('?').next().unwrap_or("/").to_string();
    if req.method == "GET" {
        return match path.as_str() {
            "/" | "/index.html" => respond(&mut stream, 200, "text/html; charset=utf-8", INDEX.as_bytes(), ""),
            "/app.js" => respond(&mut stream, 200, "text/javascript; charset=utf-8", APP_JS.as_bytes(), ""),
            "/style.css" => respond(&mut stream, 200, "text/css; charset=utf-8", STYLE.as_bytes(), ""),
            "/icon.png" => respond(&mut stream, 200, "image/png", &ICON, ""),
            "/api/state" => {
                let v = state(&shared.lock().unwrap(), update);
                json_reply(&mut stream, &v)
            }
            _ => respond(&mut stream, 404, "text/plain", b"Not found", ""),
        };
    }
    if req.method != "POST" {
        return respond(&mut stream, 400, "text/plain", b"Not supported", "");
    }
    // Buttons: only from HomeNet Watch's own page (other sites can't add this header)
    if req.headers.get("x-homenet").map(|v| v.as_str()) != Some("1") {
        return respond(&mut stream, 403, "text/plain", b"Not allowed", "");
    }
    let body = String::from_utf8_lossy(&req.body).to_string();
    let reply = action(&path, &body, shared, ctx, update);
    match reply {
        Ok(msg) => json_reply(&mut stream, &json!({"ok": true, "message": msg})),
        Err(msg) => json_reply(&mut stream, &json!({"ok": false, "message": msg})),
    }
}

fn action(path: &str, body: &str, shared: &Arc<Mutex<Shared>>, ctx: &eframe::egui::Context, update: &crate::update::UpdateRef) -> Result<String, String> {
    match path {
        "/api/check" => {
            shared.lock().unwrap().check_now = true;
            Ok("Checking every device now.".into())
        }
        "/api/scan" => {
            if shared.lock().unwrap().scan.running {
                return Ok("A scan is already running.".into());
            }
            crate::monitor::start_scan(shared.clone(), ctx.clone());
            Ok("Scanning the network for devices.".into())
        }
        "/api/monitoring" => {
            let mut s = shared.lock().unwrap();
            s.settings.monitoring = body.trim() == "on";
            s.check_now = true;
            s.dirty = true;
            Ok(if s.settings.monitoring { "Monitoring resumed." } else { "Monitoring paused." }.into())
        }
        "/api/seen" => {
            let mut s = shared.lock().unwrap();
            for e in s.events.iter_mut() {
                e.acknowledged = true;
            }
            s.dirty = true;
            Ok("All alerts marked as seen.".into())
        }
        "/api/update" => {
            crate::update::install(update.clone(), ctx.clone());
            Ok("Downloading the new version\u{2026}".into())
        }
        "/api/restart" => {
            {
                let s = shared.lock().unwrap();
                if s.persist {
                    let _ = crate::model::save(&s.to_saved());
                }
            }
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(500));
                crate::update::restart();
            });
            Ok("Restarting: the page comes back in about 15 seconds.".into())
        }
        "/api/password" => {
            let v: Value = serde_json::from_str(body).map_err(|_| "Couldn't read that.".to_string())?;
            let new = v.get("new").and_then(|x| x.as_str()).unwrap_or("");
            let mut s = shared.lock().unwrap();
            set_password(&mut s, new)?;
            Ok("Password changed. Your browser will ask for the new one.".into())
        }
        _ => Err("Unknown action.".into()),
    }
}

/// Everything the page shows.
pub fn state(s: &Shared, update: &crate::update::UpdateRef) -> Value {
    let t = now();
    let watched: Vec<_> = s.devices.iter().filter(|d| d.listed() && d.kind != DeviceKind::Internet).collect();
    let inet = s.devices.iter().find(|d| d.kind == DeviceKind::Internet);
    let status_word = |st: Status| match st {
        Status::Up => "online",
        Status::Warning => "attention",
        Status::Down => "offline",
        Status::Paused => "paused",
        Status::Unknown => "checking",
    };
    let mut devices: Vec<Value> = watched
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "ip": d.ip.to_string(),
                "kind": d.kind.label(),
                "room": d.group,
                "maker": d.maker,
                "status": status_word(d.status),
                "ms": d.latency.map(|l| ((l as f64) * 10.0).round() / 10.0),
                "last_seen": d.last_seen,
                "uptime": if d.checks > 0 { Some(((d.ok_checks as f64) * 1000.0 / d.checks as f64).round() / 10.0) } else { None },
            })
        })
        .collect();
    let rank = |v: &Value| match v["status"].as_str().unwrap_or("") {
        "offline" => 0,
        "attention" => 1,
        "checking" => 2,
        "online" => 3,
        _ => 4,
    };
    devices.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a["name"].as_str().unwrap_or("").to_lowercase().cmp(&b["name"].as_str().unwrap_or("").to_lowercase())));
    let alerts: Vec<Value> = s
        .events
        .iter()
        .filter(|e| !e.muted)
        .take(60)
        .map(|e| {
            json!({
                "id": e.id,
                "t": e.t,
                "level": match e.severity { Severity::Info => "info", Severity::Warning => "warning", Severity::Critical => "critical" },
                "title": crate::model::alert_info(e.kind_or_guess()).title,
                "device": e.device_name,
                "message": e.message,
                "seen": e.acknowledged,
            })
        })
        .collect();
    let up = update.lock().unwrap().clone();
    let speed = s.traffic.saved.speed.last();
    json!({
        "now": t,
        "version": env!("CARGO_PKG_VERSION"),
        "host": crate::util::hostname(),
        "monitoring": s.settings.monitoring,
        "scanning": s.scan.running,
        "internet": inet.map(|d| status_word(d.status)).unwrap_or("checking"),
        "internet_ms": inet.and_then(|d| d.latency).map(|l| l.round()),
        "external_ip": s.external_ip,
        "local_ip": s.local_ip.map(|i| i.to_string()),
        "counts": {
            "total": watched.len(),
            "online": watched.iter().filter(|d| d.status == Status::Up).count(),
            "attention": watched.iter().filter(|d| d.status == Status::Warning).count(),
            "offline": watched.iter().filter(|d| d.status == Status::Down).count(),
            "unseen": s.unacked(),
        },
        "speed": speed.map(|r| json!({"down": ((r.down_mbps as f64) * 10.0).round() / 10.0, "up": ((r.up_mbps as f64) * 10.0).round() / 10.0, "ping": r.ping_ms.round(), "t": r.t})),
        "devices": devices,
        "alerts": alerts,
        "update": {
            "available": up.newer && !up.installed,
            "latest": up.latest.as_ref().map(|r| r.tag.trim_start_matches('v').to_string()),
            "installing": up.installing,
            "progress": up.progress,
            "installed": up.installed,
            "error": up.error,
        },
    })
}

/// Addresses the page can be opened at.
pub fn addresses(s: &Shared) -> Vec<String> {
    let port = s.settings.web_port;
    let mut v = vec![];
    if let Some(ip) = s.local_ip {
        v.push(format!("http://{}:{}", ip, port));
    }
    let h = crate::util::hostname();
    if !h.is_empty() {
        v.push(format!("http://{}.local:{}", h.to_lowercase(), port));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_and_addresses() {
        let h = hash_password("salt", "correct horse");
        assert_eq!(h.len(), 64);
        assert_eq!(h, hash_password("salt", "correct horse"));
        assert_ne!(h, hash_password("salt2", "correct horse"));
        assert_eq!(b64_decode("YWRtaW46c2VjcmV0").unwrap(), b"admin:secret");
        assert_eq!(b64_decode("YQ==").unwrap(), b"a");
        assert!(home_address("192.168.1.20".parse().unwrap()));
        assert!(home_address("10.10.10.5".parse().unwrap()));
        assert!(home_address("100.101.2.3".parse().unwrap()));
        assert!(!home_address("8.8.8.8".parse().unwrap()));
        assert!(same("abc", "abc") && !same("abc", "abd"));
    }

    fn get(port: u16, path: &str, auth: Option<&str>, post: bool) -> (u16, String) {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let a = auth.map(|x| format!("Authorization: Basic {}\r\n", x)).unwrap_or_default();
        let (m, extra) = if post { ("POST", "X-HomeNet: 1\r\nContent-Length: 0\r\n") } else { ("GET", "") };
        write!(c, "{} {} HTTP/1.1\r\nHost: x\r\n{}{}\r\n", m, path, a, extra).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        let code = out.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
        (code, out)
    }

    #[test]
    fn serves_the_page_with_a_password() {
        let mut s = crate::homeassistant::tests_shared();
        set_password(&mut s, "secret123").unwrap();
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        s.settings.web_port = port;
        let shared = Arc::new(Mutex::new(s));
        start(shared.clone(), eframe::egui::Context::default(), Default::default());
        std::thread::sleep(Duration::from_millis(400));
        let ok = "YWRtaW46c2VjcmV0MTIz"; // admin:secret123
        assert_eq!(get(port, "/", None, false).0, 401);
        assert_eq!(get(port, "/", Some("YWRtaW46d3Jvbmc="), false).0, 401); // wrong
        let (code, page) = get(port, "/", Some(ok), false);
        assert_eq!(code, 200);
        assert!(page.contains("HomeNet Watch"));
        let (code, st) = get(port, "/api/state", Some(ok), false);
        assert_eq!(code, 200);
        assert!(st.contains("\"devices\""));
        // buttons need the page's own header
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(c, "POST /api/check HTTP/1.1\r\nAuthorization: Basic {}\r\nContent-Length: 0\r\n\r\n", ok).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 403"));
        assert!(!shared.lock().unwrap().check_now);
        let (code, body) = get(port, "/api/check", Some(ok), true);
        assert_eq!(code, 200, "{}", body);
        assert!(shared.lock().unwrap().check_now);
    }
}
