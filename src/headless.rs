//! No-window mode (`--headless`): for a Raspberry Pi or any always-on computer.
//! Everything the window version does keeps running (checks, alerts, phone alerts, Home
//! Assistant, Wi-Fi checks, lookup lists, your rules); you look at it through the web page.
//! Saves every 5 minutes, and on shutdown, to spare the memory card.

use crate::model::{save, Shared};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn say(msg: &str) {
    println!("{}  {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), msg);
}

/// Set the web page password from the command line (the Raspberry Pi setup uses this).
pub fn set_password_from_stdin() -> i32 {
    if crate::background::signal_existing() {
        eprintln!("HomeNet Watch is running. Stop it first (on a Raspberry Pi: sudo systemctl stop homenet-watch), then set the password.");
        return 1;
    }
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        eprintln!("Couldn't read the password.");
        return 1;
    }
    let pass = line.trim_end_matches(['\r', '\n']).to_string();
    let (mut s, _) = crate::app::build_shared(true);
    if let Err(e) = crate::webui::set_password(&mut s, &pass) {
        eprintln!("{}", e);
        return 1;
    }
    match save(&s.to_saved()) {
        Ok(()) => {
            println!("Password set. The web page is on (port {}).", s.settings.web_port);
            0
        }
        Err(e) => {
            eprintln!("Couldn't save the settings: {}", e);
            1
        }
    }
}

pub fn run(web_port: Option<u16>) -> i32 {
    if crate::background::signal_existing() {
        eprintln!("HomeNet Watch is already running on this computer.");
        return 1;
    }
    crate::model::LOW_WRITES.store(true, Ordering::Relaxed);
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
    }
    let (mut sh, need_scan) = crate::app::build_shared(true);
    if let Some(p) = web_port {
        sh.settings.web_port = p;
        sh.dirty = true;
    }
    if !sh.settings.web_pass_hash.is_empty() {
        sh.settings.web_enabled = true;
    }
    let shared: Arc<Mutex<Shared>> = Arc::new(Mutex::new(sh));
    let ctx = eframe::egui::Context::default();

    crate::monitor::start_monitor(shared.clone(), ctx.clone());
    crate::traffic::start(shared.clone(), ctx.clone());
    crate::update::clean_up_old();
    crate::notify::start(shared.clone());
    crate::homeassistant::start(shared.clone(), ctx.clone());
    crate::lists::start(shared.clone());
    crate::exposure::start(shared.clone());
    crate::background::listen(|| {}); // so a second start knows this one is running
    if need_scan {
        crate::monitor::start_scan(shared.clone(), ctx.clone());
    }
    let update: crate::update::UpdateRef = Default::default();
    crate::webui::start(shared.clone(), ctx.clone(), update.clone());

    say(&format!("HomeNet Watch {} is watching your network (no window).", env!("CARGO_PKG_VERSION")));
    {
        let s = shared.lock().unwrap();
        if s.settings.web_pass_hash.is_empty() {
            say("The web page is off because no password is set. Set one with:  homenet-watch --set-web-password  (type it, then Enter)");
        } else {
            for a in crate::webui::addresses(&s) {
                say(&format!("Web page: {}", a));
            }
        }
    }

    let mut last_alert = shared.lock().unwrap().events.iter().map(|e| e.id).max().unwrap_or(0);
    let mut last_update_check: Option<Instant> = None;
    let mut web_said = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if STOP.load(Ordering::SeqCst) {
            say("Stopping: saving first.");
            let s = shared.lock().unwrap();
            let _ = save(&s.to_saved());
            crate::traffic::save(&s.traffic.saved);
            return 0;
        }
        // alerts into the log (journalctl -u homenet-watch on a Raspberry Pi)
        {
            let s = shared.lock().unwrap();
            for e in s.events.iter().rev().filter(|e| e.id > last_alert && !e.muted) {
                say(&format!("[{}] {}: {}", e.severity.label(), e.device_name, e.message));
            }
            if let Some(m) = s.events.iter().map(|e| e.id).max() {
                last_alert = last_alert.max(m);
            }
        }
        // the web page's state, when it changes
        let st = crate::webui::STATUS.lock().unwrap().clone();
        let now_said = (st.listening, st.error.clone());
        if web_said.as_ref() != Some(&now_said) {
            if let Some(e) = &st.error {
                say(&format!("Web page: {}", e));
            }
            web_said = Some(now_said);
        }
        // new versions: look twice a day; installing is a button on the web page
        let want = { shared.lock().unwrap().settings.check_updates } && !crate::update::repo().is_empty();
        if want && last_update_check.map(|t| t.elapsed() > Duration::from_secs(12 * 3600)).unwrap_or(true) {
            last_update_check = Some(Instant::now());
            crate::update::check(update.clone(), ctx.clone());
        }
    }
}
