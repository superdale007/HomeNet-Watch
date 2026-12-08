//! Sending alerts out of the app: desktop notifications (when the window isn't
//! in front) and phone push through ntfy.

use crate::model::{alert_info, Event, Settings, Severity, Shared};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub fn severity_rank(s: Severity) -> u8 {
    match s {
        Severity::Info => 0,
        Severity::Warning => 1,
        Severity::Critical => 2,
    }
}

/// Watch for new alerts and pass them on. Runs on its own thread.
pub fn start(shared: Arc<Mutex<Shared>>) {
    std::thread::spawn(move || {
        // Don't resend anything that happened before this start.
        let mut last_id = shared.lock().unwrap().events.iter().map(|e| e.id).max().unwrap_or(0);
        let mut sent_times: Vec<Instant> = vec![];
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let (new, settings, window_active) = {
                let s = shared.lock().unwrap();
                if !s.persist {
                    continue; // test/screenshot runs never send anything
                }
                let new: Vec<Event> = s.events.iter().filter(|e| e.id > last_id && !e.muted && e.kind != "scan").cloned().collect();
                (new, s.settings.clone(), s.window_active)
            };
            if let Some(m) = new.iter().map(|e| e.id).max() {
                last_id = m;
            }
            if new.is_empty() {
                continue;
            }
            let quiet = settings.quiet_now();
            // Desktop: warnings and critical alerts, when the window isn't in front
            let desk: Vec<&Event> = new.iter().filter(|e| e.severity != Severity::Info).collect();
            if settings.notify_desktop && !window_active && !quiet && !desk.is_empty() {
                let (title, body) = summary(&desk);
                crate::background::desktop_notify(&title, &body);
            }
            // Phone: alerts at or above the chosen level (held back in quiet hours if asked),
            // plus your own rules that asked to reach the phone (always).
            let hold = quiet && settings.quiet_remote;
            let min = settings.remote_min;
            let remote: Vec<&Event> = new.iter().filter(|e| e.to_phone || (!hold && severity_rank(e.severity) >= min)).collect();
            if remote.is_empty() || !settings.ntfy_enabled {
                continue;
            }
            // at most 20 messages an hour, so a bad night can't flood your phone
            sent_times.retain(|t| t.elapsed() < Duration::from_secs(3600));
            if sent_times.len() >= 20 {
                continue;
            }
            sent_times.push(Instant::now());
            let (title, body) = summary(&remote);
            let worst = remote.iter().map(|e| e.severity).max_by_key(|s| severity_rank(*s)).unwrap_or(Severity::Warning);
            let _ = send_ntfy(&settings, &title, &body, worst);
        }
    });
}

/// Title and text for one or more alerts.
fn summary(events: &[&Event]) -> (String, String) {
    if events.len() == 1 {
        let e = events[0];
        let info = alert_info(&e.kind);
        let title = if e.device_name == "System" { info.title.to_string() } else { format!("{}: {}", e.device_name, info.title) };
        let body = format!("{}\n{}", e.message, info.action);
        (title, body)
    } else {
        let title = format!("{} alerts from HomeNet Watch", events.len());
        let body = events.iter().take(10).map(|e| format!("• {} — {}", e.device_name, e.message)).collect::<Vec<_>>().join("\n");
        (title, body)
    }
}

/// Phone push via ntfy (free app for Android and iPhone, ntfy.sh).
pub fn send_ntfy(s: &Settings, title: &str, body: &str, sev: Severity) -> Result<(), String> {
    let topic = s.ntfy_topic.trim();
    if topic.is_empty() {
        return Err("Choose a topic name first.".into());
    }
    let server = s.ntfy_server.trim().trim_end_matches('/');
    let server = if server.is_empty() { "https://ntfy.sh" } else { server };
    let msg = serde_json::json!({
        "topic": topic,
        "title": title,
        "message": body,
        "priority": match sev { Severity::Critical => 5, Severity::Warning => 4, Severity::Info => 3 },
        "tags": [match sev { Severity::Critical => "rotating_light", Severity::Warning => "warning", Severity::Info => "information_source" }],
    });
    let bytes = serde_json::to_vec(&msg).unwrap_or_default();
    let r = crate::web::request(
        &format!("{}/", server),
        crate::web::Opts { method: "POST", body: Some(&bytes), content_type: Some("application/json"), timeout_ms: 15000, ..Default::default() },
    )?;
    if (200..300).contains(&r.status) {
        Ok(())
    } else {
        Err(format!("ntfy answered with status {}: {}", r.status, String::from_utf8_lossy(&r.body).chars().take(200).collect::<String>()))
    }
}

/// A fresh, hard-to-guess ntfy topic name (anyone who knows it can read your alerts).
/// Made of five everyday words (about 40 bits of randomness), so it's easy to type on a phone
/// yet still not something anyone would guess.
pub fn new_topic() -> String {
    const WORDS: &[&str] = &[
        "amber", "apple", "arrow", "aspen", "badge", "baker", "bamboo", "banjo", "basil", "beach", "beacon", "berry", "birch", "bison", "blaze", "bloom",
        "bluff", "bolt", "brave", "brick", "brook", "brush", "cabin", "cactus", "camel", "canal", "candle", "canyon", "cargo", "cedar", "chalk", "charm",
        "chess", "cider", "cliff", "clock", "cloud", "clover", "cobalt", "comet", "coral", "cotton", "crane", "creek", "crown", "cube", "dahlia", "daisy",
        "delta", "denim", "desert", "dingo", "dove", "dragon", "drift", "drum", "dune", "eagle", "ember", "falcon", "fern", "fiddle", "field", "finch",
        "fjord", "flame", "flint", "flute", "forest", "fossil", "fox", "frost", "galaxy", "garden", "garnet", "gecko", "ginger", "glacier", "globe", "goose",
        "granite", "grape", "gravel", "grove", "gull", "harbor", "harp", "hawk", "hazel", "heron", "hickory", "hill", "honey", "hornet", "husky", "igloo",
        "indigo", "iris", "island", "ivory", "jade", "jaguar", "jasper", "jelly", "jungle", "juniper", "kayak", "kelp", "kettle", "kiwi", "koala", "lagoon",
        "lantern", "lark", "lava", "lemon", "lilac", "lily", "linen", "lion", "llama", "lotus", "lunar", "lynx", "magnet", "maple", "marble", "marsh",
        "meadow", "melon", "mesa", "meteor", "mint", "mist", "moose", "moss", "nectar", "nickel", "noodle", "north", "nutmeg", "oak", "oasis", "ocean",
        "olive", "onyx", "opal", "orbit", "orchid", "otter", "owl", "oyster", "paddle", "panda", "papaya", "parrot", "peach", "pebble", "pecan", "pepper",
        "petal", "piano", "pine", "planet", "plum", "polar", "pond", "poppy", "prairie", "prism", "puffin", "quail", "quartz", "quill", "rabbit", "radar",
        "raven", "reef", "ridge", "river", "robin", "rocket", "rose", "ruby", "saffron", "sage", "salmon", "sand", "sapphire", "satin", "shell", "sierra",
        "silver", "slate", "sloth", "snow", "sonnet", "spark", "spruce", "squid", "star", "stone", "storm", "summit", "sun", "swan", "tango", "thistle",
        "thunder", "tiger", "timber", "topaz", "torch", "trail", "tulip", "tundra", "turtle", "valley", "velvet", "violet", "vista", "walnut", "walrus",
        "wave", "willow", "wind", "wolf", "wren", "yak", "yarrow", "zebra", "zephyr", "zinc", "acorn", "alpine", "anchor", "atlas", "aurora", "avocado",
        "bay", "bell", "blossom", "bramble", "breeze", "canopy", "caramel", "cello", "cherry", "cocoa", "copper", "cove", "crystal", "cypress",
    ];
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(7);
    let h = crate::sha256::hex(format!("{}{:?}{}", seed, std::thread::current().id(), std::process::id()).as_bytes());
    let bytes: Vec<u8> = (0..5).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0)).collect();
    let words: Vec<&str> = bytes.iter().map(|b| WORDS[*b as usize % WORDS.len()]).collect();
    format!("homenet-{}", words.join("-"))
}

/// Ask the ntfy server what arrived on the topic in the last `minutes`.
/// Ok(count) means the server holds that many messages for this exact topic.
pub fn check_delivery(s: &Settings, minutes: u32) -> Result<usize, String> {
    let topic = s.ntfy_topic.trim();
    if topic.is_empty() {
        return Err("Choose a topic name first.".into());
    }
    let server = s.ntfy_server.trim().trim_end_matches('/');
    let server = if server.is_empty() { "https://ntfy.sh" } else { server };
    let r = crate::web::get(&format!("{}/{}/json?poll=1&since={}m", server, topic, minutes), 15000)?;
    if r.status != 200 {
        return Err(format!("ntfy answered with status {}", r.status));
    }
    Ok(String::from_utf8_lossy(&r.body).lines().filter(|l| l.contains("\"event\":\"message\"")).count())
}

/// Web page for the topic (scan it with a phone: it shows the messages and lets you copy the topic).
pub fn topic_link(s: &Settings) -> String {
    let server = s.ntfy_server.trim().trim_end_matches('/');
    let server = if server.is_empty() { "https://ntfy.sh" } else { server };
    format!("{}/{}", server, s.ntfy_topic.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Sends one generic test message to a random throwaway topic: cargo test -- --ignored
    #[test]
    #[ignore]
    fn ntfy_accepts_a_message() {
        let mut s = Settings::default();
        s.ntfy_topic = new_topic();
        println!("topic {}", s.ntfy_topic);
        let r = send_ntfy(&s, "HomeNet Watch test", "Test message from the HomeNet Watch build checks.", Severity::Info);
        println!("{:?}", r);
        assert!(r.is_ok());
        // and the delivery check sees it on that exact topic, but not on another
        std::thread::sleep(std::time::Duration::from_secs(2));
        let seen = check_delivery(&s, 5);
        println!("delivered: {:?}", seen);
        assert!(matches!(seen, Ok(n) if n >= 1));
        let mut other = s.clone();
        other.ntfy_topic.push_str("-x");
        assert_eq!(check_delivery(&other, 5), Ok(0));
    }

    #[test]
    fn topic_names_are_five_words() {
        let a = new_topic();
        assert!(a.starts_with("homenet-"), "{}", a);
        assert_eq!(a.split('-').count(), 6, "{}", a);
        assert!(a.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", a);
    }

    #[test]
    fn qr_link_is_the_topic_page() {
        let mut s = Settings::default();
        s.ntfy_topic = "homenet-a-b-c-d-e".into();
        assert_eq!(topic_link(&s), "https://ntfy.sh/homenet-a-b-c-d-e");
    }

}
