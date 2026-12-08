//! Lookup lists that refresh themselves from the internet:
//! - known-bad addresses: malware control servers (abuse.ch Feodo Tracker)
//! - known-bad sites: hosts spreading malware (abuse.ch URLhaus, through the malware-filter project's free copy)
//! - phishing sites: fake log-in pages (malware-filter's phishing list: OpenPhish, PhishTank and others)
//! - device makers: hardware address prefixes and brand names (the Wireshark project's list)
//!
//! Every download is fingerprinted (SHA-256) and checked before it's used: it must read
//! properly, have a sensible number of entries, and not shrink suddenly. The previous
//! version is kept so one click puts it back.

use crate::model::{now, Severity, Shared};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    BadIps,
    BadSites,
    Phishing,
    Makers,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::BadIps, Kind::BadSites, Kind::Phishing, Kind::Makers];
    pub fn file(self) -> &'static str {
        match self {
            Kind::BadIps => "bad-addresses",
            Kind::BadSites => "bad-sites",
            Kind::Phishing => "phishing-sites",
            Kind::Makers => "makers",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Kind::BadIps => "Known-bad addresses",
            Kind::BadSites => "Known-bad sites",
            Kind::Phishing => "Phishing sites",
            Kind::Makers => "Device makers",
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Kind::BadIps => "Internet addresses of malware control servers. A program connecting to one raises a critical alert.",
            Kind::BadSites => "Web addresses spreading malware. A program looking one up raises a critical alert.",
            Kind::Phishing => "Fake log-in pages that steal passwords. A program looking one up raises a warning.",
            Kind::Makers => "Turns a device's hardware address into its maker's name.",
        }
    }
    pub fn source_name(self) -> &'static str {
        match self {
            Kind::BadIps => "abuse.ch Feodo Tracker",
            Kind::BadSites => "abuse.ch URLhaus (malware-filter copy)",
            Kind::Phishing => "malware-filter phishing list",
            Kind::Makers => "Wireshark maker list",
        }
    }
    pub fn url(self) -> &'static str {
        match self {
            Kind::BadIps => "https://feodotracker.abuse.ch/downloads/ipblocklist.txt",
            Kind::BadSites => "https://malware-filter.gitlab.io/malware-filter/urlhaus-filter-hosts.txt",
            Kind::Phishing => "https://malware-filter.gitlab.io/malware-filter/phishing-filter-hosts.txt",
            Kind::Makers => "https://www.wireshark.org/download/automated/data/manuf",
        }
    }
    /// Fewest entries a good download has (fewer means something went wrong).
    fn min_entries(self) -> usize {
        match self {
            Kind::BadIps => 1,
            Kind::BadSites => 100,
            Kind::Phishing => 1_000,
            Kind::Makers => 10_000,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Version {
    pub updated: i64,
    pub sha256: String,
    pub count: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Meta {
    pub current: Option<Version>,
    pub previous: Option<Version>,
    /// When the source was last asked (even if nothing changed)
    pub checked: i64,
    /// What happened last time, in plain words
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub lists: HashMap<Kind, Meta>,
    /// Alert key -> when (so the same find alerts once a day)
    pub alerted: HashMap<String, i64>,
}

#[derive(Default)]
struct Loaded {
    bad_ips: HashSet<Ipv4Addr>,
    bad_sites: HashSet<String>,
    phishing: HashSet<String>,
    makers: HashMap<[u8; 3], String>,
}

static LOADED: LazyLock<RwLock<Loaded>> = LazyLock::new(|| RwLock::new(load_all()));
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(load_state()));
/// Only one update at a time
static UPDATING: Mutex<()> = Mutex::new(());

fn dir() -> PathBuf {
    crate::model::data_dir().join("lists")
}
fn path(kind: Kind, prev: bool) -> PathBuf {
    dir().join(format!("{}{}.txt", kind.file(), if prev { ".previous" } else { "" }))
}

fn load_state() -> State {
    std::fs::read_to_string(dir().join("lists.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn save_state(st: &State) {
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(dir().join("lists.json"), serde_json::to_vec_pretty(st).unwrap_or_default());
}

pub fn state() -> State {
    STATE.lock().unwrap().clone()
}

// ───────────────────────────── reading the lists ─────────────────────────────

/// Plain lines of addresses (Feodo Tracker); comments start with #.
pub fn parse_ips(text: &str) -> HashSet<Ipv4Addr> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split(|c: char| c == ',' || c.is_whitespace()).next())
        .filter_map(|ip| ip.parse::<Ipv4Addr>().ok())
        .filter(|ip| !ip.is_private() && !ip.is_loopback() && !ip.is_unspecified())
        .collect()
}

/// A hosts file ("127.0.0.1  bad.example"), as URLhaus publishes it.
pub fn parse_sites(text: &str) -> HashSet<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.split_whitespace();
            let first = parts.next()?;
            let name = if first.parse::<Ipv4Addr>().is_ok() || first.contains(':') && first.parse::<std::net::Ipv6Addr>().is_ok() { parts.next()? } else { first };
            let n = name.trim_end_matches('.').to_lowercase();
            (n.contains('.') && n != "localhost" && n.parse::<Ipv4Addr>().is_err()).then_some(n)
        })
        .collect()
}

/// Wireshark's maker list: "00:00:0C<TAB>Cisco<TAB>Cisco Systems, Inc". Only whole 3-byte prefixes.
pub fn parse_makers(text: &str) -> HashMap<[u8; 3], String> {
    let mut m = HashMap::new();
    for l in text.lines() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let mut cols = l.split('\t');
        let (Some(prefix), Some(short)) = (cols.next(), cols.next()) else { continue };
        if prefix.contains('/') {
            continue;
        }
        let bytes: Vec<u8> = prefix.split([':', '-']).filter_map(|b| u8::from_str_radix(b.trim(), 16).ok()).collect();
        if bytes.len() != 3 {
            continue;
        }
        let long = cols.next().map(|s| s.trim()).filter(|s| !s.is_empty());
        let name = tidy_maker(long.unwrap_or(short.trim()));
        if !name.is_empty() {
            m.insert([bytes[0], bytes[1], bytes[2]], name);
        }
    }
    m
}

/// "Apple, Inc." -> "Apple", "Synology Incorporated" -> "Synology".
pub fn tidy_maker(s: &str) -> String {
    let mut n = s.trim().trim_end_matches('.').to_string();
    for suffix in [
        ", Inc", " Inc", " Incorporated", ", Ltd", " Ltd", " Co.,Ltd", " Co., Ltd", " Co.,ltd", " Co. Ltd", " Co", " Corporation", " Corp", " LLC", " GmbH", " AG", " S.A", " B.V", " Limited", " Technologies", " Technology", " Electronics", ",",
    ] {
        loop {
            let t = n.trim_end_matches('.').trim_end().to_string();
            if t.len() > suffix.len() + 1 && t.to_lowercase().ends_with(&suffix.to_lowercase()) {
                n = t[..t.len() - suffix.len()].trim_end().to_string();
            } else {
                n = t;
                break;
            }
        }
    }
    n
}

fn count(kind: Kind, text: &str) -> usize {
    match kind {
        Kind::BadIps => parse_ips(text).len(),
        Kind::BadSites | Kind::Phishing => parse_sites(text).len(),
        Kind::Makers => parse_makers(text).len(),
    }
}

fn load_all() -> Loaded {
    let read = |k: Kind| std::fs::read_to_string(path(k, false)).unwrap_or_default();
    Loaded {
        bad_ips: parse_ips(&read(Kind::BadIps)),
        bad_sites: parse_sites(&read(Kind::BadSites)),
        phishing: parse_sites(&read(Kind::Phishing)),
        makers: parse_makers(&read(Kind::Makers)),
    }
}

fn reload(kind: Kind) {
    let text = std::fs::read_to_string(path(kind, false)).unwrap_or_default();
    let mut l = LOADED.write().unwrap();
    match kind {
        Kind::BadIps => l.bad_ips = parse_ips(&text),
        Kind::BadSites => l.bad_sites = parse_sites(&text),
        Kind::Phishing => l.phishing = parse_sites(&text),
        Kind::Makers => l.makers = parse_makers(&text),
    }
}

// ───────────────────────────── asking the lists ─────────────────────────────

pub fn bad_ip(ip: Ipv4Addr) -> bool {
    LOADED.read().map(|l| l.bad_ips.contains(&ip)).unwrap_or(false)
}

/// The name, or any site it belongs to, is on the malware-sites list.
pub fn bad_site(name: &str) -> bool {
    LOADED.read().map(|l| in_set(&l.bad_sites, name)).unwrap_or(false)
}

/// The name, or any site it belongs to, is on the phishing list.
pub fn phishing_site(name: &str) -> bool {
    LOADED.read().map(|l| in_set(&l.phishing, name)).unwrap_or(false)
}

fn in_set(set: &HashSet<String>, name: &str) -> bool {
    if set.is_empty() {
        return false;
    }
    let n = name.trim_end_matches('.').to_lowercase();
    let mut cur = n.as_str();
    loop {
        if set.contains(cur) {
            return true;
        }
        match cur.find('.') {
            Some(i) if cur[i + 1..].contains('.') => cur = &cur[i + 1..],
            _ => return false,
        }
    }
}

/// Maker from the downloaded list (None if not downloaded or not listed).
pub fn maker(mac: &str) -> Option<String> {
    let b: Vec<u8> = mac.split([':', '-']).take(3).filter_map(|x| u8::from_str_radix(x, 16).ok()).collect();
    if b.len() != 3 {
        return None;
    }
    LOADED.read().ok()?.makers.get(&[b[0], b[1], b[2]]).cloned()
}

/// Has this find already been alerted today? Records it if not.
pub fn first_today(key: &str) -> bool {
    let t = now();
    let mut st = STATE.lock().unwrap();
    if st.alerted.get(key).map(|w| t - *w < 86400).unwrap_or(false) {
        return false;
    }
    st.alerted.retain(|_, w| t - *w < 30 * 86400);
    st.alerted.insert(key.to_string(), t);
    save_state(&st);
    true
}

// ───────────────────────────── updating ─────────────────────────────

pub enum Outcome {
    Updated(usize),
    Unchanged(usize),
    Held(String),
    Failed(String),
}

/// Judge a fresh download against what we have. Ok(count) = safe to use.
pub fn vet(kind: Kind, text: &str, current: Option<&Version>) -> Result<usize, String> {
    let n = count(kind, text);
    if n < kind.min_entries() {
        return Err(format!("the download had only {} usable entries, so it looks broken", n));
    }
    if let Some(c) = current {
        if c.count >= 50 && n * 2 < c.count {
            return Err(format!("the new list has {} entries, less than half of the {} you have, so it was held back", n, c.count));
        }
    }
    Ok(n)
}

/// Download, check and switch to the new version of one list.
pub fn update(kind: Kind) -> Outcome {
    let r = crate::web::request(kind.url(), crate::web::Opts { method: "GET", timeout_ms: 60_000, ..Default::default() });
    let t = now();
    let outcome = match r {
        Err(e) => Outcome::Failed(e),
        Ok(resp) if resp.status != 200 => Outcome::Failed(format!("{} answered with status {}", kind.source_name(), resp.status)),
        Ok(resp) => {
            let text = String::from_utf8_lossy(&resp.body).to_string();
            let sha = crate::sha256::hex(&resp.body);
            let current = STATE.lock().unwrap().lists.get(&kind).and_then(|m| m.current.clone());
            if current.as_ref().map(|c| c.sha256 == sha).unwrap_or(false) {
                Outcome::Unchanged(current.map(|c| c.count).unwrap_or(0))
            } else {
                match vet(kind, &text, current.as_ref()) {
                    Err(why) => Outcome::Held(why),
                    Ok(n) => {
                        let _ = std::fs::create_dir_all(dir());
                        if path(kind, false).exists() {
                            let _ = std::fs::rename(path(kind, false), path(kind, true));
                        }
                        match std::fs::write(path(kind, false), &resp.body) {
                            Err(e) => Outcome::Failed(format!("couldn't save it: {}", e)),
                            Ok(()) => {
                                let mut st = STATE.lock().unwrap();
                                let m = st.lists.entry(kind).or_default();
                                if m.current.is_some() {
                                    m.previous = m.current.take();
                                }
                                m.current = Some(Version { updated: t, sha256: sha, count: n });
                                drop(st);
                                reload(kind);
                                Outcome::Updated(n)
                            }
                        }
                    }
                }
            }
        }
    };
    let mut st = STATE.lock().unwrap();
    let m = st.lists.entry(kind).or_default();
    m.checked = t;
    m.note = match &outcome {
        Outcome::Updated(n) => format!("Updated: {} entries.", n),
        Outcome::Unchanged(n) => format!("Already up to date ({} entries).", n),
        Outcome::Held(why) => format!("Kept the version you have: {}.", why),
        Outcome::Failed(e) => format!("Couldn't update: {}.", e),
    };
    save_state(&st);
    outcome
}

/// Update every list; a plain summary.
pub fn update_all() -> Result<String, String> {
    let _guard = UPDATING.lock().unwrap();
    let mut parts = vec![];
    let mut failed = 0;
    for k in Kind::ALL {
        let o = update(k);
        let word = match &o {
            Outcome::Updated(n) => format!("{}: updated ({} entries)", k.title(), n),
            Outcome::Unchanged(n) => format!("{}: up to date ({} entries)", k.title(), n),
            Outcome::Held(_) => format!("{}: new version held back", k.title()),
            Outcome::Failed(_) => {
                failed += 1;
                format!("{}: couldn't update", k.title())
            }
        };
        parts.push(word);
    }
    let text = parts.join(". ") + ".";
    if failed == Kind::ALL.len() {
        Err(text)
    } else {
        Ok(text)
    }
}

/// Go back to the version before the last update.
pub fn undo(kind: Kind) -> Result<(), String> {
    let prev = path(kind, true);
    if !prev.exists() {
        return Err("there's no earlier version".into());
    }
    let cur = path(kind, false);
    let tmp = dir().join(format!("{}.swap", kind.file()));
    std::fs::rename(&cur, &tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&prev, &cur).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &prev).map_err(|e| e.to_string())?;
    let mut st = STATE.lock().unwrap();
    let m = st.lists.entry(kind).or_default();
    std::mem::swap(&mut m.current, &mut m.previous);
    m.note = "Put back the earlier version (the newer one is kept, so you can switch again).".into();
    save_state(&st);
    drop(st);
    reload(kind);
    Ok(())
}

/// Weekly automatic updates (published copies and normal runs only).
pub fn start(shared: Arc<Mutex<Shared>>) {
    std::thread::spawn(move || {
        LazyLock::force(&LOADED);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(90));
            let (auto, persist) = {
                let s = shared.lock().unwrap();
                (s.settings.lists_auto, s.persist)
            };
            let oldest = Kind::ALL.iter().map(|k| STATE.lock().unwrap().lists.get(k).map(|m| m.checked).unwrap_or(0)).min().unwrap_or(0);
            if auto && persist && now() - oldest > 7 * 86400 {
                let _ = update_all();
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    });
}

/// Raise alerts for programs talking to known-bad places (called by the traffic engine).
pub fn check_connections(s: &mut Shared) {
    if LOADED.read().map(|l| l.bad_ips.is_empty()).unwrap_or(true) {
        return;
    }
    let hits: Vec<(String, Ipv4Addr)> = s.traffic.conns.iter().filter(|c| bad_ip(c.remote)).map(|c| (c.app.clone(), c.remote)).collect();
    for (app, ip) in hits {
        if first_today(&format!("ip:{}:{}", app, ip)) {
            let name = s.traffic.saved.apps.get(&app).map(|a| a.name.clone()).unwrap_or(app);
            s.add_alert(
                "bad-address",
                Severity::Critical,
                None,
                format!("{} connected to {}, an address on the known-malware list ({}). This often means the computer is infected.", name, ip, Kind::BadIps.source_name()),
            );
        }
    }
}

/// Lookups of known-bad sites (called with the names just looked up and the programs that used them).
pub fn check_lookups(s: &mut Shared, names: &[(String, Vec<String>)]) {
    for (name, apps) in names {
        let who = if apps.is_empty() { "A program on this computer".to_string() } else { apps.join(", ") };
        if bad_site(name) {
            if first_today(&format!("site:{}", name)) {
                s.add_alert("bad-address", Severity::Critical, None, format!("{} looked up {}, a site on the known-malware list ({}).", who, name, Kind::BadSites.source_name()));
            }
        } else if phishing_site(name) && first_today(&format!("phish:{}", name)) {
            s.add_alert(
                "bad-address",
                Severity::Warning,
                None,
                format!("{} looked up {}, a known phishing site (a fake log-in page). Don't type any passwords there; if you did, change them.", who, name),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_three_formats() {
        let ips = parse_ips("# Feodo Tracker\n# comment\n1.2.3.4\n5.6.7.8\n10.0.0.1\nnot an ip\n");
        assert_eq!(ips.len(), 2, "private addresses are never listed");
        let sites = parse_sites("# URLhaus\n127.0.0.1\tbad.example.com\n127.0.0.1 evil.test\n127.0.0.1\tlocalhost\n0.0.0.0 1.2.3.4\n");
        assert_eq!(sites.len(), 2);
        assert!(sites.contains("bad.example.com"));
        let makers = parse_makers("# Wireshark\n00:00:0C\tCisco\tCisco Systems, Inc\n00:11:32\tSynology\tSynology Incorporated\n00:1B:C5:00:00:00/36\tConverging\tConverging Systems Inc.\nB8-27-EB\tRaspberr\tRaspberry Pi Foundation\n");
        assert_eq!(makers.len(), 3);
        assert_eq!(makers[&[0x00, 0x11, 0x32]], "Synology");
        assert_eq!(makers[&[0x00, 0x00, 0x0C]], "Cisco Systems");
        assert_eq!(tidy_maker("Apple, Inc."), "Apple");
        assert_eq!(tidy_maker("TP-LINK TECHNOLOGIES CO.,LTD."), "TP-LINK");
        assert_eq!(tidy_maker("Hon Hai Precision Ind. Co.,Ltd."), "Hon Hai Precision Ind");
    }

    #[test]
    fn vetting_holds_back_bad_downloads() {
        assert!(vet(Kind::Makers, "00:00:0C\tCisco\tCisco\n", None).is_err(), "too few makers");
        let big: String = (0..200).map(|i| format!("127.0.0.1 bad{}.example\n", i)).collect();
        let small: String = (0..120).map(|i| format!("127.0.0.1 bad{}.example\n", i)).collect();
        assert_eq!(vet(Kind::BadSites, &big, None), Ok(200));
        let have = Version { updated: 0, sha256: String::new(), count: 400 };
        assert!(vet(Kind::BadSites, &small, Some(&have)).is_err(), "shrinking to under half is held back");
        assert!(vet(Kind::BadIps, "", None).is_err());
    }

    #[test]
    fn site_matching_covers_subdomains() {
        LOADED.write().unwrap().bad_sites = ["bad.example.com".to_string()].into_iter().collect();
        assert!(bad_site("bad.example.com"));
        assert!(bad_site("cdn.bad.example.com."));
        assert!(!bad_site("example.com"));
        assert!(!bad_site("good.example.com"));
    }
}

#[cfg(test)]
mod live {
    // Downloads the real lists into memory only (nothing saved): cargo test lists::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn sources_answer_and_parse() {
        for k in super::Kind::ALL {
            let r = crate::web::request(k.url(), crate::web::Opts { method: "GET", timeout_ms: 60_000, ..Default::default() }).unwrap();
            let text = String::from_utf8_lossy(&r.body).to_string();
            let n = super::count(k, &text);
            println!("{:?}: status {}, {} bytes, {} entries", k, r.status, r.body.len(), n);
            assert_eq!(r.status, 200);
            assert!(super::vet(k, &text, None).is_ok(), "{:?} failed checks", k);
        }
    }
}
