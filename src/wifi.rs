//! Fake copies of your Wi-Fi ("evil twins").
//!
//! HomeNet Watch learns your own Wi-Fi: its name, its security and the access
//! points (radios) that carry it. Then it watches the networks nearby for:
//! - an open (no password) network using your Wi-Fi's name: a classic trap, Critical;
//! - a new access point using your Wi-Fi's name after the first few days;
//! - this computer connected to an access point it doesn't know;
//! - a look-alike name (for example with a capital I instead of an l).
//!
//! Reading nearby networks: Windows `netsh wlan`, Mac `system_profiler`, Linux `nmcli`.

use crate::model::{now, Severity, Shared};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Days after first joining a network during which its access points are learned automatically.
pub const LEARN_DAYS: i64 = 3;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ap {
    pub ssid: String,
    /// Lowercase "aa:bb:cc:dd:ee:ff" (empty when the system hides it)
    pub bssid: String,
    pub security: String,
    pub open: bool,
    pub channel: u32,
    /// 0-100
    pub signal: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub connected: Option<Ap>,
    pub nearby: Vec<Ap>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum WifiStatus {
    #[default]
    Starting,
    /// This computer has no Wi-Fi (or it's switched off)
    NoWifi,
    /// Windows needs Location turned on before it lists Wi-Fi networks
    #[cfg_attr(not(windows), allow(dead_code))]
    NeedsLocation,
    Unavailable(String),
    Working,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct KnownAp {
    pub bssid: String,
    pub first_seen: i64,
    pub last_seen: i64,
    pub channel: u32,
    /// Yours: learned in the first days, a sibling radio of a trusted one, or confirmed by you
    pub trusted: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HomeNet {
    pub ssid: String,
    pub security: String,
    pub open: bool,
    pub first_seen: i64,
    pub aps: Vec<KnownAp>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct WifiSaved {
    /// Your Wi-Fi networks (the ones this computer joins)
    pub home: Vec<HomeNet>,
    /// Alert key -> when it was last raised
    pub alerted: HashMap<String, i64>,
    /// Networks you said aren't yours (not learned again when this computer joins them)
    pub not_mine: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WifiLive {
    pub status: WifiStatus,
    pub scan: Scan,
    pub last_scan: i64,
}

// ───────────────────────────── reading nearby networks ─────────────────────────────

/// Look at the Wi-Fi networks around this computer.
pub fn scan() -> Result<Scan, WifiStatus> {
    #[cfg(windows)]
    {
        let ifaces = run("netsh", &["wlan", "show", "interfaces"])?;
        if needs_location(&ifaces) {
            return Err(WifiStatus::NeedsLocation);
        }
        let connected = parse_netsh_interface(&ifaces);
        let nets = run("netsh", &["wlan", "show", "networks", "mode=bssid"])?;
        if needs_location(&nets) {
            return Err(WifiStatus::NeedsLocation);
        }
        let nearby = parse_netsh_networks(&nets);
        if connected.is_none() && nearby.is_empty() {
            return Err(WifiStatus::NoWifi);
        }
        Ok(Scan { connected, nearby })
    }
    #[cfg(target_os = "macos")]
    {
        let out = run("system_profiler", &["SPAirPortDataType", "-json"])?;
        parse_system_profiler(&out).ok_or(WifiStatus::NoWifi)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let out = run("nmcli", &["-t", "-e", "yes", "-f", "ACTIVE,SSID,BSSID,SECURITY,CHAN,SIGNAL", "dev", "wifi", "list"])?;
        let (connected, nearby) = parse_nmcli(&out);
        if connected.is_none() && nearby.is_empty() {
            return Err(WifiStatus::NoWifi);
        }
        Ok(Scan { connected, nearby })
    }
}

fn run(cmd: &str, args: &[&str]) -> Result<String, WifiStatus> {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let o = c.output().map_err(|e| WifiStatus::Unavailable(format!("couldn't run {}: {}", cmd, e)))?;
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    if text.trim().is_empty() {
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        return Err(if err.is_empty() { WifiStatus::NoWifi } else { WifiStatus::Unavailable(err) });
    }
    Ok(text)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn needs_location(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("location permission") || t.contains("ms-settings:privacy-location")
}

fn kv(line: &str) -> Option<(&str, &str)> {
    let i = line.find(" : ").or_else(|| line.find(": "))?;
    let key = line[..i].trim();
    let rest = &line[i..];
    let val = rest.trim_start_matches(' ').trim_start_matches(':').trim();
    Some((key, val))
}

fn norm_mac(s: &str) -> Option<String> {
    let m = s.trim().to_lowercase().replace('-', ":");
    let ok = m.len() == 17 && m.split(':').count() == 6 && m.split(':').all(|p| p.len() == 2 && u8::from_str_radix(p, 16).is_ok());
    ok.then_some(m)
}

fn is_open(security: &str) -> bool {
    let s = security.to_lowercase();
    !(s.contains("wpa") || s.contains("wep") || s.contains("802.1x") || s.contains("sae") || s.contains("owe") || s.contains("psk"))
}

/// `netsh wlan show interfaces`: the network this computer is connected to.
/// Goes by the values' shapes where labels are translated (the MAC after the SSID is the access point).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_netsh_interface(text: &str) -> Option<Ap> {
    let mut ap = Ap::default();
    let mut ssid_seen = false;
    let mut auth_next = false;
    for line in text.lines() {
        let Some((key, val)) = kv(line) else { continue };
        let k = key.to_lowercase();
        if k == "ssid" {
            ap.ssid = val.to_string();
            ssid_seen = true;
            continue;
        }
        if ssid_seen && ap.bssid.is_empty() {
            if let Some(m) = norm_mac(val) {
                ap.bssid = m;
                continue;
            }
        }
        if k.starts_with("authenti") || (auth_next && ap.security.is_empty()) {
            ap.security = val.to_string();
        }
        if k.starts_with("channel") || k.starts_with("kanal") || k.starts_with("canal") {
            ap.channel = val.parse().unwrap_or(0);
        }
        if val.ends_with('%') {
            ap.signal = val.trim_end_matches('%').trim().parse().unwrap_or(0);
        }
        auth_next = k.contains("radio");
    }
    if !ssid_seen || ap.ssid.is_empty() {
        return None;
    }
    ap.open = is_open(&ap.security);
    Some(ap)
}

/// `netsh wlan show networks mode=bssid`: every network and access point in range.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_netsh_networks(text: &str) -> Vec<Ap> {
    let mut out = vec![];
    let mut ssid: Option<String> = None;
    let mut fields_after_ssid = 0;
    let mut security = String::new();
    let mut cur: Option<Ap> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let Some((key, val)) = kv(t) else { continue };
        let k = key.to_lowercase();
        if k.starts_with("ssid ") && key[5..].trim().chars().all(|c| c.is_ascii_digit()) {
            if let Some(a) = cur.take() {
                out.push(a);
            }
            ssid = Some(val.to_string());
            fields_after_ssid = 0;
            security.clear();
            continue;
        }
        let Some(name) = &ssid else { continue };
        if k.starts_with("bssid") {
            if let Some(a) = cur.take() {
                out.push(a);
            }
            if let Some(m) = norm_mac(val) {
                cur = Some(Ap { ssid: name.clone(), bssid: m, open: is_open(&security), security: security.clone(), ..Default::default() });
            }
            continue;
        }
        match cur.as_mut() {
            None => {
                // network type, then authentication, then encryption
                fields_after_ssid += 1;
                if fields_after_ssid == 2 {
                    security = val.to_string();
                }
            }
            Some(a) => {
                if val.ends_with('%') && a.signal == 0 {
                    a.signal = val.trim_end_matches('%').trim().parse().unwrap_or(0);
                } else if a.channel == 0 && !val.is_empty() && val.chars().all(|c| c.is_ascii_digit()) {
                    a.channel = val.parse().unwrap_or(0);
                }
            }
        }
    }
    if let Some(a) = cur.take() {
        out.push(a);
    }
    out
}

/// `nmcli -t -e yes -f ACTIVE,SSID,BSSID,SECURITY,CHAN,SIGNAL dev wifi list`
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
pub fn parse_nmcli(text: &str) -> (Option<Ap>, Vec<Ap>) {
    let mut connected = None;
    let mut nearby = vec![];
    for line in text.lines() {
        // split on ':' that isn't escaped with a backslash
        let mut parts: Vec<String> = vec![String::new()];
        let mut esc = false;
        for ch in line.chars() {
            if esc {
                parts.last_mut().unwrap().push(ch);
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == ':' {
                parts.push(String::new());
            } else {
                parts.last_mut().unwrap().push(ch);
            }
        }
        if parts.len() < 6 || parts[1].is_empty() {
            continue;
        }
        let sec = if parts[3].trim().is_empty() || parts[3].trim() == "--" { "Open".to_string() } else { parts[3].clone() };
        let ap = Ap {
            ssid: parts[1].clone(),
            bssid: norm_mac(&parts[2]).unwrap_or_default(),
            open: is_open(&sec),
            security: sec,
            channel: parts[4].parse().unwrap_or(0),
            signal: parts[5].parse().unwrap_or(0),
        };
        if parts[0] == "yes" {
            connected = Some(ap.clone());
        }
        nearby.push(ap);
    }
    (connected, nearby)
}

/// `system_profiler SPAirPortDataType -json` (recent macOS hides access point addresses).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_system_profiler(text: &str) -> Option<Scan> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let ifaces = v.get("SPAirPortDataType")?.as_array()?.first()?.get("spairport_airport_interfaces")?.as_array()?.clone();
    let to_ap = |n: &serde_json::Value| -> Option<Ap> {
        let ssid = n.get("_name")?.as_str()?.to_string();
        let security = n.get("spairport_security_mode").and_then(|x| x.as_str()).unwrap_or("").replace("spairport_security_mode_", "").replace('_', " ");
        let channel = n.get("spairport_network_channel").and_then(|x| x.as_str().map(String::from).or_else(|| x.as_u64().map(|c| c.to_string()))).unwrap_or_default();
        Some(Ap {
            open: is_open(&security) && !security.to_lowercase().contains("enterprise"),
            ssid,
            bssid: n.get("spairport_network_bssid").and_then(|x| x.as_str()).and_then(norm_mac).unwrap_or_default(),
            security,
            channel: channel.split_whitespace().next().and_then(|c| c.parse().ok()).unwrap_or(0),
            signal: 0,
        })
    };
    let mut scan = Scan::default();
    for i in ifaces {
        if let Some(cur) = i.get("spairport_current_network_information") {
            scan.connected = to_ap(cur);
            if let Some(c) = &scan.connected {
                scan.nearby.push(c.clone());
            }
        }
        if let Some(others) = i.get("spairport_airport_other_local_wireless_networks").and_then(|x| x.as_array()) {
            scan.nearby.extend(others.iter().filter_map(to_ap));
        }
    }
    (scan.connected.is_some() || !scan.nearby.is_empty()).then_some(scan)
}

// ───────────────────────────── judging what's nearby ─────────────────────────────

/// Two radios of the same box: same maker part and nearly the same rest
/// (dual-band routers and mesh nodes number their radios next to each other).
pub fn related(a: &str, b: &str) -> bool {
    let pa: Vec<u8> = a.split(':').filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
    let pb: Vec<u8> = b.split(':').filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
    pa.len() == 6 && pb.len() == 6 && pa[1..5] == pb[1..5]
}

/// A name made to look like yours: same letters ignoring case, spaces and dashes,
/// or one look-alike character swapped (l/I/1, O/0, rn/m...).
pub fn lookalike(name: &str, mine: &str) -> bool {
    if name == mine || mine.len() < 4 {
        return false;
    }
    let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    if squash(name) == squash(mine) {
        return true;
    }
    let fold = |s: &str| {
        s.replace("rn", "m")
            .replace("vv", "w")
            .chars()
            .map(|c| match c {
                'I' | 'l' | '1' | '|' | 'i' => 'l',
                'O' | '0' | 'o' => 'o',
                '5' | 'S' | 's' => 's',
                c => c.to_ascii_lowercase(),
            })
            .collect::<String>()
    };
    fold(name) == fold(mine)
}

/// Learn and judge one scan; raises alerts.
pub fn apply(s: &mut Shared, scan: Scan) {
    let t = now();
    let mut alerts: Vec<(&'static str, String, Severity, String)> = vec![]; // (kind, key, severity, message)

    // 1) the network we're connected to is one of yours
    if let Some(c) = &scan.connected {
        if !s.wifi.home.iter().any(|h| h.ssid == c.ssid) && !s.wifi.not_mine.contains(&c.ssid) {
            s.wifi.home.push(HomeNet { ssid: c.ssid.clone(), security: c.security.clone(), open: c.open, first_seen: t, aps: vec![] });
        }
    }
    // 2) access points carrying your networks' names
    for h in s.wifi.home.iter_mut() {
        let learning = t - h.first_seen < LEARN_DAYS * 86400;
        let mut seen: Vec<&Ap> = scan.nearby.iter().filter(|a| a.ssid == h.ssid).collect();
        if let Some(c) = scan.connected.as_ref().filter(|c| c.ssid == h.ssid) {
            if !seen.iter().any(|a| a.bssid == c.bssid) {
                seen.push(c);
            }
        }
        for a in seen {
            if a.open && !h.open {
                let what = if a.bssid.is_empty() { String::new() } else { format!(" (access point {})", a.bssid) };
                alerts.push((
                    "evil-twin",
                    format!("open:{}:{}", h.ssid, a.bssid),
                    Severity::Critical,
                    format!("A network called \"{}\" with no password is nearby{}. Your Wi-Fi has a password, so this is probably a fake copy set up to catch your devices.", h.ssid, what),
                ));
                continue;
            }
            if a.bssid.is_empty() {
                continue;
            }
            match h.aps.iter_mut().find(|k| k.bssid == a.bssid) {
                Some(k) => {
                    k.last_seen = t;
                    k.channel = a.channel;
                }
                None => {
                    let sibling = h.aps.iter().any(|k| k.trusted && related(&k.bssid, &a.bssid));
                    let trusted = learning || sibling;
                    h.aps.push(KnownAp { bssid: a.bssid.clone(), first_seen: t, last_seen: t, channel: a.channel, trusted });
                    if !trusted {
                        alerts.push((
                            "evil-twin",
                            format!("new:{}", a.bssid),
                            Severity::Warning,
                            format!(
                                "A new access point ({}) is using your Wi-Fi name \"{}\". If you didn't add a router or mesh unit, it may be a fake copy. Open the Wi-Fi page to mark it as yours.",
                                a.bssid, h.ssid
                            ),
                        ));
                    }
                }
            }
        }
        // 3) connected to one you don't trust
        if let Some(c) = scan.connected.as_ref().filter(|c| c.ssid == h.ssid && !c.bssid.is_empty()) {
            if h.aps.iter().any(|k| k.bssid == c.bssid && !k.trusted) {
                alerts.push((
                    "evil-twin",
                    format!("conn:{}", c.bssid),
                    Severity::Warning,
                    format!("This computer is connected to \"{}\" through an access point it doesn't know ({}). Avoid typing passwords until you've checked it's yours.", c.ssid, c.bssid),
                ));
            }
        }
    }
    // 4) look-alike names
    let homes: Vec<String> = s.wifi.home.iter().map(|h| h.ssid.clone()).collect();
    for a in &scan.nearby {
        if homes.contains(&a.ssid) {
            continue;
        }
        if let Some(mine) = homes.iter().find(|m| lookalike(&a.ssid, m)) {
            alerts.push((
                "evil-twin",
                format!("like:{}", a.ssid),
                Severity::Warning,
                format!("A nearby network \"{}\" has a name made to look like yours (\"{}\"){}. Don't join it.", a.ssid, mine, if a.open { " and no password" } else { "" }),
            ));
        }
    }
    s.wifi.alerted.retain(|_, when| t - *when < 30 * 86400);
    for (kind, key, sev, msg) in alerts {
        let last = s.wifi.alerted.get(&key).cloned().unwrap_or(0);
        if t - last > 86400 {
            s.wifi.alerted.insert(key, t);
            s.add_alert(kind, sev, None, msg);
        }
    }
    s.wifi_live.status = WifiStatus::Working;
    s.wifi_live.scan = scan;
    s.wifi_live.last_scan = t;
    s.dirty = true;
}

/// Sample networks for test pictures.
pub fn sample_scan() -> Scan {
    let ap = |ssid: &str, bssid: &str, sec: &str, ch: u32, sig: u8| Ap { ssid: ssid.into(), bssid: bssid.into(), security: sec.into(), open: is_open(sec), channel: ch, signal: sig };
    let mine = ap("Maple House", "a4:2b:b0:11:22:31", "WPA3-Personal", 36, 92);
    Scan {
        connected: Some(mine.clone()),
        nearby: vec![
            mine,
            ap("Maple House", "a6:2b:b0:11:22:30", "WPA3-Personal", 6, 88),
            ap("Maple House", "de:ad:be:ef:00:01", "Open", 11, 61),
            ap("Maple-House", "02:11:22:33:44:55", "WPA2-Personal", 1, 40),
            ap("Neighbour 5G", "10:20:30:40:50:60", "WPA2-Personal", 149, 35),
            ap("Coffee Guest", "10:20:30:40:50:61", "Open", 6, 22),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERFACES: &str = "\r\nThere is 1 interface on the system:\r\n\r\n    Name                   : Wi-Fi\r\n    Description            : Intel(R) Wi-Fi 6 AX201 160MHz\r\n    GUID                   : 3b1c0b2c-1111-2222-3333-444455556666\r\n    Physical address       : 8c:c6:81:00:11:22\r\n    Interface type         : Primary\r\n    State                  : connected\r\n    SSID                   : Maple House\r\n    AP BSSID               : A4:2B:B0:11:22:31\r\n    Band                   : 5 GHz\r\n    Channel                : 36\r\n    Network type           : Infrastructure\r\n    Radio type             : 802.11ax\r\n    Authentication         : WPA3-Personal\r\n    Cipher                 : CCMP\r\n    Connection mode        : Auto Connect\r\n    Receive rate (Mbps)    : 1201\r\n    Transmit rate (Mbps)   : 1201\r\n    Signal                 : 92%\r\n    Profile                : Maple House\r\n";

    const NETWORKS: &str = "\r\nInterface name : Wi-Fi\r\nThere are 3 networks currently visible.\r\n\r\nSSID 1 : Maple House\r\n    Network type            : Infrastructure\r\n    Authentication          : WPA3-Personal\r\n    Encryption              : CCMP\r\n    BSSID 1                 : a4:2b:b0:11:22:31\r\n         Signal             : 92%\r\n         Radio type         : 802.11ax\r\n         Band               : 5 GHz\r\n         Channel            : 36\r\n         Basic rates (Mbps) : 6 12 24\r\n         Other rates (Mbps) : 9 18 36 48 54\r\n    BSSID 2                 : a6:2b:b0:11:22:30\r\n         Signal             : 80%\r\n         Radio type         : 802.11ax\r\n         Band               : 2.4 GHz\r\n         Channel            : 6\r\n\r\nSSID 2 : Coffee Guest\r\n    Network type            : Infrastructure\r\n    Authentication          : Open\r\n    Encryption              : None\r\n    BSSID 1                 : 10:20:30:40:50:61\r\n         Signal             : 22%\r\n         Radio type         : 802.11n\r\n         Band               : 2.4 GHz\r\n         Channel            : 6\r\n\r\nSSID 3 : \r\n    Network type            : Infrastructure\r\n    Authentication          : WPA2-Personal\r\n    Encryption              : CCMP\r\n    BSSID 1                 : 10:20:30:40:50:62\r\n         Signal             : 10%\r\n         Channel            : 11\r\n";

    #[test]
    fn reads_windows_reports() {
        let c = parse_netsh_interface(INTERFACES).unwrap();
        assert_eq!(c.ssid, "Maple House");
        assert_eq!(c.bssid, "a4:2b:b0:11:22:31");
        assert_eq!(c.security, "WPA3-Personal");
        assert!(!c.open);
        assert_eq!((c.channel, c.signal), (36, 92));
        let n = parse_netsh_networks(NETWORKS);
        assert_eq!(n.len(), 4);
        assert_eq!(n[1].bssid, "a6:2b:b0:11:22:30");
        assert_eq!((n[1].channel, n[1].signal), (6, 80));
        assert!(n[2].open && n[2].ssid == "Coffee Guest");
        assert_eq!(n[3].ssid, "");
        assert!(parse_netsh_interface("There is no wireless interface on the system.").is_none());
        assert!(needs_location("Network shell commands need location permission to access WLAN information."));
    }

    #[test]
    fn reads_linux_list() {
        let text = "yes:Maple House:A4\\:2B\\:B0\\:11\\:22\\:31:WPA2 WPA3:36:92\nno:Coffee Guest:10\\:20\\:30\\:40\\:50\\:61::6:22\nno::10\\:20\\:30\\:40\\:50\\:62:WPA2:11:10\n";
        let (c, n) = parse_nmcli(text);
        let c = c.unwrap();
        assert_eq!(c.bssid, "a4:2b:b0:11:22:31");
        assert!(!c.open);
        assert_eq!(n.len(), 2);
        assert!(n[1].open);
    }

    #[test]
    fn look_alike_names() {
        assert!(lookalike("Maple-House", "Maple House"));
        assert!(lookalike("MAPLE HOUSE", "Maple House"));
        assert!(lookalike("Wi-Fi Ho1me", "Wi-Fi Holme"));
        assert!(lookalike("HomeNet", "HorneNet"));
        assert!(!lookalike("Maple House 5G", "Maple House"));
        assert!(!lookalike("Neighbour", "Maple House"));
        assert!(related("a4:2b:b0:11:22:31", "a6:2b:b0:11:22:30"));
        assert!(!related("a4:2b:b0:11:22:31", "de:ad:be:ef:00:01"));
    }

    fn empty() -> Shared {
        Shared {
            devices: vec![],
            events: Default::default(),
            settings: Default::default(),
            scan: Default::default(),
            next_id: 1,
            local_ip: None,
            gateway: None,
            dirty: false,
            persist: false,
            check_now: false,
            attention: false,
            external_ip: None,
            window_active: true,
            traffic: Default::default(),
            last_gateway: None,
            gateway_mac: None,
            wifi: Default::default(),
            wifi_live: Default::default(),
        }
    }

    #[test]
    fn learns_then_spots_twins() {
        let mut s = empty();
        let first = Scan { connected: sample_scan().connected, nearby: sample_scan().nearby[..2].to_vec() };
        apply(&mut s, first);
        assert_eq!(s.wifi.home.len(), 1);
        assert_eq!(s.wifi.home[0].aps.len(), 2);
        assert!(s.wifi.home[0].aps.iter().all(|a| a.trusted), "learned in the first days");
        assert!(s.events.is_empty());
        // four days later the full picture: an open twin, a look-alike, and an unknown radio
        s.wifi.home[0].first_seen -= 4 * 86400;
        let mut later = sample_scan();
        later.nearby.push(Ap { ssid: "Maple House".into(), bssid: "66:77:88:99:aa:bb".into(), security: "WPA3-Personal".into(), open: false, channel: 44, signal: 30 });
        later.nearby.push(Ap { ssid: "Maple House".into(), bssid: "a4:2b:b0:11:22:3f".into(), security: "WPA3-Personal".into(), open: false, channel: 149, signal: 70 });
        apply(&mut s, later.clone());
        let msgs: Vec<String> = s.events.iter().map(|e| e.message.clone()).collect();
        assert!(s.events.iter().any(|e| e.severity == Severity::Critical && e.message.contains("no password")), "{:?}", msgs);
        assert!(msgs.iter().any(|m| m.contains("look like yours")), "{:?}", msgs);
        assert!(msgs.iter().any(|m| m.contains("66:77:88:99:aa:bb")), "{:?}", msgs);
        assert!(!msgs.iter().any(|m| m.contains("a4:2b:b0:11:22:3f")), "a sibling radio of the router is trusted");
        let n = s.events.len();
        apply(&mut s, later);
        assert_eq!(s.events.len(), n, "the same finding alerts once a day at most");
        assert!(s.events.iter().all(|e| e.kind == "evil-twin"));
    }
}

/// You picked this network as yours (for a computer on a cable, which never joins it).
/// The access points carrying it right now are taken as yours; an open copy of a
/// network with a password never is.
pub fn mark_home(s: &mut Shared, ssid: &str) {
    let t = now();
    s.wifi.not_mine.retain(|n| n != ssid);
    if ssid.is_empty() || s.wifi.home.iter().any(|h| h.ssid == ssid) {
        return;
    }
    let aps: Vec<Ap> = s.wifi_live.scan.nearby.iter().filter(|a| a.ssid == ssid).cloned().collect();
    let (security, open) = aps.iter().find(|a| !a.open).or(aps.first()).map(|a| (a.security.clone(), a.open)).unwrap_or_default();
    let known: Vec<KnownAp> = aps
        .iter()
        .filter(|a| !a.bssid.is_empty() && (open || !a.open))
        .map(|a| KnownAp { bssid: a.bssid.clone(), first_seen: t, last_seen: t, channel: a.channel, trusted: true })
        .collect();
    s.wifi.home.push(HomeNet { ssid: ssid.to_string(), security, open, first_seen: t, aps: known });
    s.dirty = true;
}

#[cfg(test)]
mod pick_tests {
    use super::*;

    #[test]
    fn picking_your_wifi_from_a_cable() {
        let mut s = tests_empty();
        let mut scan = sample_scan();
        scan.connected = None; // on a cable
        apply(&mut s, scan.clone());
        assert!(s.wifi.home.is_empty(), "nothing learned without a Wi-Fi connection");
        mark_home(&mut s, "Maple House");
        let h = &s.wifi.home[0];
        assert_eq!(h.security, "WPA3-Personal");
        assert_eq!(h.aps.len(), 2, "the open copy isn't taken as yours");
        assert!(h.aps.iter().all(|a| a.trusted));
        // picking again changes nothing; a network said to be "not mine" can be picked
        mark_home(&mut s, "Maple House");
        assert_eq!(s.wifi.home.len(), 1);
    }

    fn tests_empty() -> Shared {
        Shared {
            devices: vec![],
            events: Default::default(),
            settings: Default::default(),
            scan: Default::default(),
            next_id: 1,
            local_ip: None,
            gateway: None,
            dirty: false,
            persist: false,
            check_now: false,
            attention: false,
            external_ip: None,
            window_active: true,
            traffic: Default::default(),
            last_gateway: None,
            gateway_mac: None,
            wifi: Default::default(),
            wifi_live: Default::default(),
        }
    }
}
