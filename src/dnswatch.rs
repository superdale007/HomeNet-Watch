//! Which web addresses this computer looked up, and spotting data hidden in
//! those lookups ("DNS tunnelling").
//!
//! Windows keeps a short-lived list of recent lookups (the DNS client cache).
//! Windows 11 shows it only to administrators, and newer builds may return nothing
//! through the direct call, so Windows' own report of the list is the fallback. Matching each looked-up name's
//! addresses with the connections programs open tells us which program used
//! which name. Programs that use encrypted DNS (DNS over HTTPS) bypass this
//! list, so their lookups don't appear.

use std::net::Ipv4Addr;

#[derive(Clone, Debug)]
pub struct CacheEntry {
    pub name: String,
    pub ips: Vec<Ipv4Addr>,
}

/// Names (and their IPv4 addresses) in the system's lookup list.
/// None = this system doesn't offer such a list.
#[cfg(windows)]
pub fn read_cache() -> Option<Vec<CacheEntry>> {
    // Newer Windows builds may hand back nothing through the direct call, even to an
    // administrator; Windows' own report of the list (ipconfig /displaydns) still works.
    let direct = read_cache_direct();
    if direct.as_ref().map(|v| !v.is_empty()).unwrap_or(false) {
        return direct;
    }
    let report = read_cache_report();
    if !report.is_empty() {
        return Some(report);
    }
    Some(direct.unwrap_or_default())
}

/// The lookup list as Windows reports it with `ipconfig /displaydns` (run hidden).
#[cfg(windows)]
fn read_cache_report() -> Vec<CacheEntry> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("ipconfig").arg("/displaydns").creation_flags(0x0800_0000).output();
    match out {
        Ok(o) => parse_displaydns(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => vec![],
    }
}

/// Is this copy running with administrator rights?
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, &mut e as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Read `ipconfig /displaydns` output. Field labels are translated on non-English Windows,
/// so this goes by position: each record is six "label . . : value" lines
/// (name, type number, time to live, length, section, data).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_displaydns(text: &str) -> Vec<CacheEntry> {
    let values: Vec<&str> = text
        .lines()
        .filter_map(|l| l.find(" : ").map(|i| l[i + 3..].trim()))
        .collect();
    let mut ips: std::collections::BTreeMap<String, Vec<Ipv4Addr>> = Default::default();
    let mut cname: std::collections::HashMap<String, String> = Default::default();
    let mut i = 0;
    while i + 6 <= values.len() {
        let name = values[i].trim_end_matches('.').to_lowercase();
        let Ok(kind) = values[i + 1].parse::<u16>() else {
            i += 1; // out of step: move along until a record lines up again
            continue;
        };
        if name.is_empty() || values[i + 2].parse::<u64>().is_err() {
            i += 1;
            continue;
        }
        let data = values[i + 5];
        match kind {
            1 => {
                let e = ips.entry(name).or_default();
                if let Ok(ip) = data.parse::<Ipv4Addr>() {
                    if !e.contains(&ip) {
                        e.push(ip);
                    }
                }
            }
            5 => {
                let target = data.trim_end_matches('.').to_lowercase();
                ips.entry(name.clone()).or_default();
                cname.insert(name, target);
            }
            28 => {
                ips.entry(name).or_default();
            }
            _ => {}
        }
        i += 6;
    }
    // A name that's an alias gets the addresses its final name points to.
    let resolved: Vec<(String, Vec<Ipv4Addr>)> = ips
        .iter()
        .map(|(n, v)| {
            let mut v = v.clone();
            let mut cur = n.clone();
            for _ in 0..6 {
                match cname.get(&cur) {
                    Some(t) => {
                        cur = t.clone();
                        for ip in ips.get(&cur).into_iter().flatten() {
                            if !v.contains(ip) {
                                v.push(*ip);
                            }
                        }
                    }
                    None => break,
                }
            }
            (n.clone(), v)
        })
        .collect();
    resolved.into_iter().map(|(name, ips)| CacheEntry { name, ips }).collect()
}

#[cfg(windows)]
fn read_cache_direct() -> Option<Vec<CacheEntry>> {
    use windows_sys::Win32::NetworkManagement::Dns::*;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct DnsCacheEntry {
        next: *mut DnsCacheEntry,
        name: *const u16,
        wtype: u16,
        data_len: u16,
        flags: u32,
    }
    type GetCacheTable = unsafe extern "system" fn(*mut *mut DnsCacheEntry) -> i32;

    fn wstr(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        unsafe {
            let mut n = 0;
            while *p.add(n) != 0 && n < 1024 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        }
    }

    unsafe {
        let lib_name: Vec<u16> = "dnsapi.dll".encode_utf16().chain(std::iter::once(0)).collect();
        let lib = LoadLibraryW(lib_name.as_ptr());
        if lib.is_null() {
            return None;
        }
        // Not an official function, so look it up at run time and give up quietly if it's gone.
        let f = GetProcAddress(lib, b"DnsGetCacheDataTable\0".as_ptr())?;
        let get_table: GetCacheTable = std::mem::transmute(f);
        let mut head: *mut DnsCacheEntry = std::ptr::null_mut();
        if get_table(&mut head) == 0 {
            return Some(vec![]);
        }
        let mut names: Vec<String> = vec![];
        let mut p = head;
        let mut guard = 0;
        while !p.is_null() && guard < 20000 {
            guard += 1;
            let e = &*p;
            let next = e.next;
            if matches!(e.wtype, DNS_TYPE_A | DNS_TYPE_AAAA | DNS_TYPE_CNAME) {
                let n = wstr(e.name).trim_end_matches('.').to_lowercase();
                if !n.is_empty() {
                    names.push(n);
                }
            }
            if !e.name.is_null() {
                DnsFree(e.name as *const _, DnsFreeFlat);
            }
            DnsFree(p as *const _, DnsFreeFlat);
            p = next;
        }
        names.sort();
        names.dedup();
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            let wname: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let mut res: *mut DNS_RECORDA = std::ptr::null_mut();
            let mut ips = vec![];
            // Answer from the cache only; never sends a new lookup.
            if DnsQuery_W(wname.as_ptr(), DNS_TYPE_A, DNS_QUERY_NO_WIRE_QUERY, std::ptr::null_mut(), &mut res, std::ptr::null_mut()) == 0 && !res.is_null() {
                let mut r = res as *mut DNS_RECORDW;
                while !r.is_null() {
                    let rec = &*r;
                    if rec.wType == DNS_TYPE_A {
                        ips.push(Ipv4Addr::from(rec.Data.A.IpAddress.to_ne_bytes()));
                    }
                    r = rec.pNext;
                }
                DnsFree(res as *const _, DnsFreeRecordList);
            }
            out.push(CacheEntry { name, ips });
        }
        Some(out)
    }
}

#[cfg(not(windows))]
pub fn read_cache() -> Option<Vec<CacheEntry>> {
    None
}

/// "a.b.example.co.uk" -> "example.co.uk"; "x.y.example.com" -> "example.com".
pub fn base_domain(name: &str) -> String {
    let labels: Vec<&str> = name.trim_end_matches('.').split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 2 {
        return labels.join(".");
    }
    let n = labels.len();
    let second = labels[n - 2];
    let take = if labels[n - 1].len() == 2 && ["co", "com", "net", "org", "gov", "ac", "edu", "ne", "or"].contains(&second) { 3 } else { 2 };
    labels[n - take.min(n)..].join(".")
}

/// Shannon entropy in bits per character (random-looking text scores high).
pub fn entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for b in s.bytes() {
        counts[b as usize] += 1;
    }
    let n = s.len() as f64;
    counts.iter().filter(|c| **c > 0).map(|c| {
        let p = *c as f64 / n;
        -p * p.log2()
    }).sum()
}

/// Does this name carry a long, random-looking part, the way data hidden in lookups does?
pub fn looks_like_hidden_data(name: &str) -> bool {
    let base = base_domain(name);
    if name.len() <= base.len() + 1 {
        return false;
    }
    let sub = &name[..name.len() - base.len() - 1];
    if sub.ends_with("in-addr") || name.ends_with(".arpa") || name.ends_with(".local") {
        return false;
    }
    let longest = sub.split('.').map(|l| l.len()).max().unwrap_or(0);
    let compact: String = sub.chars().filter(|c| *c != '.').collect();
    (longest >= 30 && entropy(&compact) >= 3.5) || (compact.len() >= 60 && entropy(&compact) >= 3.3)
}

/// Group recent hidden-data-looking names by site. Returns (site, how many, an example)
/// for sites with at least `min` such names.
pub fn tunnel_suspects<'a>(names: impl Iterator<Item = &'a str>, min: usize) -> Vec<(String, usize, String)> {
    let mut by_base: std::collections::HashMap<String, (usize, String)> = Default::default();
    for n in names {
        if looks_like_hidden_data(n) {
            let e = by_base.entry(base_domain(n)).or_insert((0, n.to_string()));
            e.0 += 1;
        }
    }
    let mut v: Vec<(String, usize, String)> = by_base.into_iter().filter(|(_, (c, _))| *c >= min).map(|(b, (c, ex))| (b, c, ex)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_domains() {
        assert_eq!(base_domain("www.example.com"), "example.com");
        assert_eq!(base_domain("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(base_domain("example.com"), "example.com");
        assert_eq!(base_domain("localhost"), "localhost");
    }

    #[test]
    fn hidden_data_names() {
        // normal names
        for n in ["www.google.com", "d1a2b3c4d5e6f7.cloudfront.net", "edge-star-mini-shv-01-lhr6.facebook.com", "1.0.0.127.in-addr.arpa", "lhr25s34-in-f14.1e100.net"] {
            assert!(!looks_like_hidden_data(n), "{} wrongly flagged", n);
        }
        // tunnel-style names: long random-looking labels
        for n in ["a9f3k2l1q8z7x6c5v4b3n2m1p0o9i8u7y6t5r4e3w2q1.t.badsite.com", "mzxw6ytboi4dsnzrgaztqobvgu3tcnrzga3dgmrtgy2tgnbv.gm2tsnjsgq.exfil.example"] {
            assert!(looks_like_hidden_data(n), "{} not flagged", n);
        }
    }

    #[test]
    fn reads_windows_report() {
        let text = "\r\nWindows IP Configuration\r\n\r\n    www.example.com\r\n    ----------------------------------------\r\n    Record Name . . . . . : www.example.com\r\n    Record Type . . . . . : 5\r\n    Time To Live  . . . . : 120\r\n    Data Length . . . . . : 8\r\n    Section . . . . . . . : Answer\r\n    CNAME Record  . . . . : edge.example.net\r\n\r\n    Record Name . . . . . : edge.example.net\r\n    Record Type . . . . . : 1\r\n    Time To Live  . . . . : 20\r\n    Data Length . . . . . : 4\r\n    Section . . . . . . . : Answer\r\n    A (Host) Record . . . : 93.184.216.34\r\n\r\n\r\n    ipv6only.example.org\r\n    ----------------------------------------\r\n    No records of type A\r\n\r\n    Nom d'enregistrement. : printer.local\r\n    Type d'enregistrement : 1\r\n    Durée de vie. . . . . : 50\r\n    Longueur des données  : 4\r\n    Section . . . . . . . : Réponse\r\n    Enregistrement A (hôte) : 10.0.0.9\r\n";
        let v = parse_displaydns(text);
        let get = |n: &str| v.iter().find(|e| e.name == n).map(|e| e.ips.clone());
        assert_eq!(get("www.example.com"), Some(vec![Ipv4Addr::new(93, 184, 216, 34)]));
        assert_eq!(get("edge.example.net"), Some(vec![Ipv4Addr::new(93, 184, 216, 34)]));
        assert_eq!(get("printer.local"), Some(vec![Ipv4Addr::new(10, 0, 0, 9)]));
        assert!(parse_displaydns("The requested operation requires elevation.").is_empty());
    }

    #[test]
    fn suspects_need_many_names() {
        let names: Vec<String> = (0..12).map(|i| format!("{}x9q8w7e6r5t4y3u2i1o0p9a8s7d6f5g4.t.bad.example", i)).collect();
        let found = tunnel_suspects(names.iter().map(|s| s.as_str()), 10);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "bad.example");
        assert!(tunnel_suspects(names.iter().take(3).map(|s| s.as_str()), 10).is_empty());
    }
}

#[cfg(test)]
mod live {
    // Reads this computer's lookup list (counts only): cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reads_the_cache() {
        let c = super::read_cache();
        match &c {
            None => println!("no lookup list on this system"),
            Some(v) => println!("{} names in the lookup list, {} with IPv4 addresses", v.len(), v.iter().filter(|e| !e.ips.is_empty()).count()),
        }
        if cfg!(windows) {
            assert!(c.is_some());
        }
    }
}
