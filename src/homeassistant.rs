//! Home Assistant connection over MQTT, using Home Assistant's automatic discovery:
//! every watched device appears in Home Assistant with an Online sensor (phones and
//! tablets also as home / away trackers), its response time, and NAS stats; plus a
//! "HomeNet Watch" hub with internet status, counts, speed test results, an Alert
//! event for automations, a Monitoring switch and Scan / Check buttons.

use crate::model::{now, DeviceKind, Severity, Shared, Status};
use crate::mqtt::{Client, Will};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default, Debug)]
pub struct HaStatus {
    pub connected: bool,
    pub error: Option<String>,
    pub since: i64,
    pub devices: usize,
    pub sent: u64,
    pub last_command: Option<String>,
}

pub static STATUS: LazyLock<Mutex<HaStatus>> = LazyLock::new(Default::default);

pub fn status() -> HaStatus {
    STATUS.lock().unwrap().clone()
}

fn set_status(f: impl FnOnce(&mut HaStatus)) {
    f(&mut STATUS.lock().unwrap());
}

/// What a session needs from the settings (a change means reconnect).
#[derive(Clone, PartialEq, Debug)]
struct Conn {
    host: String,
    port: u16,
    user: String,
    pass: String,
    prefix: String,
    id: String,
}

fn conn_of(s: &Shared) -> Option<Conn> {
    let st = &s.settings;
    (st.ha_enabled && !st.ha_host.trim().is_empty()).then(|| Conn {
        host: st.ha_host.trim().to_string(),
        port: st.ha_port,
        user: st.ha_user.trim().to_string(),
        pass: st.ha_pass.clone(),
        prefix: if st.ha_prefix.trim().is_empty() { "homeassistant".into() } else { st.ha_prefix.trim().trim_end_matches('/').to_string() },
        id: st.ha_id.clone(),
    })
}

/// A short id for this copy, so two computers running HomeNet Watch don't collide.
pub fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) ^ (std::process::id() as u128) << 64;
    format!("{:08x}", (n as u64 ^ (n >> 64) as u64) as u32)
}

pub fn start(shared: Arc<Mutex<Shared>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let mut last_alert = shared.lock().unwrap().events.iter().map(|e| e.id).max().unwrap_or(0);
        loop {
            let conn = {
                let mut s = shared.lock().unwrap();
                if !s.persist {
                    None // test pictures never connect
                } else {
                    if s.settings.ha_id.is_empty() {
                        s.settings.ha_id = new_id();
                        s.dirty = true;
                    }
                    conn_of(&s)
                }
            };
            let Some(conn) = conn else {
                set_status(|st| {
                    st.connected = false;
                    st.error = None;
                });
                std::thread::sleep(Duration::from_secs(3));
                continue;
            };
            match session(&shared, &ctx, &conn, &mut last_alert) {
                Ok(()) => {}
                Err(e) => {
                    set_status(|st| {
                        st.connected = false;
                        st.error = Some(e);
                    });
                    ctx.request_repaint();
                    // try again in a little while (sooner if the settings change)
                    for _ in 0..30 {
                        std::thread::sleep(Duration::from_secs(1));
                        if conn_of(&shared.lock().unwrap()).as_ref() != Some(&conn) {
                            break;
                        }
                    }
                }
            }
        }
    });
}

/// Check the broker answers with these settings (for the Test button).
pub fn test(host: &str, port: u16, user: &str, pass: &str) -> Result<String, String> {
    let c = Client::connect(host, port, &format!("homenet-watch-test-{}", new_id()), user, pass, None)?;
    c.disconnect();
    Ok(format!("Connected to the MQTT broker at {}:{}. Home Assistant will show HomeNet Watch under Settings, Devices & services, MQTT.", host.trim(), port))
}

struct Topics {
    base: String,
    avail: String,
    hub: String,
    alert: String,
    cmd: String,
}

fn topics(c: &Conn) -> Topics {
    let base = format!("homenet/{}", c.id);
    Topics { avail: format!("{}/status", base), hub: format!("{}/hub", base), alert: format!("{}/alert", base), cmd: format!("{}/cmd", base), base }
}

fn session(shared: &Arc<Mutex<Shared>>, ctx: &eframe::egui::Context, conn: &Conn, last_alert: &mut u64) -> Result<(), String> {
    let t = topics(conn);
    let mut c = Client::connect(&conn.host, conn.port, &format!("homenet-watch-{}", conn.id), &conn.user, &conn.pass, Some(&Will { topic: &t.avail, payload: "offline", retain: true }))?;
    c.publish(&t.avail, "online", true)?;
    c.subscribe(&[&format!("{}/#", t.cmd), &format!("{}/status", conn.prefix)])?;
    set_status(|st| {
        st.connected = true;
        st.error = None;
        st.since = now();
    });
    ctx.request_repaint();
    let mut announced: HashSet<String> = HashSet::new(); // config topics sent this session
    let mut last_discovery = Instant::now() - Duration::from_secs(3600);
    let mut last_state = Instant::now() - Duration::from_secs(3600);
    let mut last_ping = Instant::now();
    let mut rediscover = true;
    loop {
        // settings changed: start again with the new ones
        if conn_of(&shared.lock().unwrap()).as_ref() != Some(conn) {
            let _ = c.publish(&t.avail, "offline", true);
            if !shared.lock().unwrap().settings.ha_enabled {
                remove_all(&mut c, &announced);
            }
            c.disconnect();
            return Ok(());
        }
        // discovery (every 10 minutes, and whenever Home Assistant restarts)
        if rediscover || last_discovery.elapsed() > Duration::from_secs(600) {
            let configs = {
                let s = shared.lock().unwrap();
                discovery(&s, conn, &t)
            };
            let now_topics: HashSet<String> = configs.iter().map(|(k, _)| k.clone()).collect();
            for (topic, payload) in &configs {
                c.publish(topic, &payload.to_string(), true)?;
            }
            // devices that were removed: take them out of Home Assistant too
            for gone in announced.difference(&now_topics) {
                c.publish(gone, "", true)?;
            }
            set_status(|st| st.sent += configs.len() as u64);
            announced = now_topics;
            last_discovery = Instant::now();
            rediscover = false;
            last_state = Instant::now() - Duration::from_secs(3600);
        }
        // states every 15 seconds
        if last_state.elapsed() > Duration::from_secs(15) {
            let (states, n) = {
                let s = shared.lock().unwrap();
                (states(&s, &t), s.devices.iter().filter(|d| !d.paused).count())
            };
            for (topic, payload) in &states {
                c.publish(topic, &payload.to_string(), true)?;
            }
            set_status(|st| {
                st.sent += states.len() as u64;
                st.devices = n;
            });
            last_state = Instant::now();
        }
        // new alerts become Home Assistant events
        let fresh: Vec<Value> = {
            let s = shared.lock().unwrap();
            let v: Vec<Value> = s
                .events
                .iter()
                .filter(|e| e.id > *last_alert && !e.muted && e.kind != "scan")
                .map(|e| {
                    let info = crate::model::alert_info(e.kind_or_guess());
                    json!({
                        "event_type": match e.severity { Severity::Info => "info", Severity::Warning => "warning", Severity::Critical => "critical" },
                        "kind": e.kind_or_guess(),
                        "title": info.title,
                        "device": e.device_name,
                        "device_id": e.device_id,
                        "message": e.message,
                        "time": chrono::DateTime::from_timestamp(e.t, 0).map(|d| d.to_rfc3339()).unwrap_or_default(),
                    })
                })
                .collect();
            if let Some(m) = s.events.iter().map(|e| e.id).max() {
                *last_alert = (*last_alert).max(m);
            }
            v
        };
        for ev in fresh.iter().rev() {
            c.publish(&t.alert, &ev.to_string(), false)?;
        }
        // commands from Home Assistant
        if let Some((topic, payload)) = c.poll(Duration::from_millis(500))? {
            if topic == format!("{}/status", conn.prefix) {
                if payload.eq_ignore_ascii_case("online") {
                    rediscover = true; // Home Assistant restarted: announce again
                }
            } else if let Some(what) = topic.strip_prefix(&format!("{}/", t.cmd)) {
                let mut s = shared.lock().unwrap();
                let done = match what {
                    "check" => {
                        s.check_now = true;
                        Some("Check all now")
                    }
                    "scan" => {
                        drop(s);
                        crate::monitor::start_scan(shared.clone(), ctx.clone());
                        s = shared.lock().unwrap();
                        Some("Scan network")
                    }
                    "monitoring" => {
                        s.settings.monitoring = payload.trim().eq_ignore_ascii_case("ON");
                        s.check_now = true;
                        s.dirty = true;
                        Some(if s.settings.monitoring { "Monitoring on" } else { "Monitoring paused" })
                    }
                    _ => None,
                };
                drop(s);
                if let Some(d) = done {
                    set_status(|st| st.last_command = Some(format!("{} (from Home Assistant)", d)));
                    last_state = Instant::now() - Duration::from_secs(3600);
                    ctx.request_repaint();
                }
            }
        }
        if last_ping.elapsed() > Duration::from_secs(30) {
            c.ping()?;
            last_ping = Instant::now();
        }
    }
}

fn remove_all(c: &mut Client, announced: &HashSet<String>) {
    for topic in announced {
        let _ = c.publish(topic, "", true);
    }
}

fn hub_device(conn: &Conn) -> Value {
    json!({
        "identifiers": [format!("hnw_{}", conn.id)],
        "name": "HomeNet Watch",
        "manufacturer": "DDID",
        "model": "HomeNet Watch",
        "sw_version": env!("CARGO_PKG_VERSION"),
    })
}

fn dev_topic(t: &Topics, id: u64) -> String {
    format!("{}/device/{}", t.base, id)
}

/// Every discovery message: (config topic, payload).
fn discovery(s: &Shared, conn: &Conn, t: &Topics) -> Vec<(String, Value)> {
    let mut out = vec![];
    let hub = hub_device(conn);
    let hub_id = format!("hnw_{}", conn.id);
    let cfg = |component: &str, object: &str| format!("{}/{}/{}/{}/config", conn.prefix, component, hub_id, object);
    let mut entity = |component: &str, object: &str, mut v: Value, device: &Value| {
        v["unique_id"] = json!(format!("{}_{}", hub_id, object));
        v["object_id"] = json!(format!("homenet_{}", object));
        v["availability_topic"] = json!(t.avail);
        v["device"] = device.clone();
        out.push((cfg(component, object), v));
    };

    // ── the hub: HomeNet Watch itself ──
    let hs = json!(t.hub);
    entity("binary_sensor", "internet", json!({"name": "Internet", "device_class": "connectivity", "state_topic": hs, "value_template": "{{ value_json.internet }}"}), &hub);
    entity("sensor", "devices_online", json!({"name": "Devices online", "state_topic": hs, "value_template": "{{ value_json.online }}", "state_class": "measurement", "icon": "mdi:lan-connect"}), &hub);
    entity("sensor", "devices_offline", json!({"name": "Devices offline", "state_topic": hs, "value_template": "{{ value_json.offline }}", "state_class": "measurement", "icon": "mdi:lan-disconnect"}), &hub);
    entity("sensor", "alerts_unseen", json!({"name": "Alerts not seen yet", "state_topic": hs, "value_template": "{{ value_json.unseen }}", "icon": "mdi:bell-alert"}), &hub);
    entity("sensor", "last_alert", json!({"name": "Last alert", "state_topic": hs, "value_template": "{{ value_json.last_alert }}", "icon": "mdi:message-alert"}), &hub);
    entity("sensor", "external_ip", json!({"name": "Outside address", "state_topic": hs, "value_template": "{{ value_json.external_ip }}", "icon": "mdi:ip-network", "entity_category": "diagnostic"}), &hub);
    entity("sensor", "speed_down", json!({"name": "Download speed", "state_topic": hs, "value_template": "{{ value_json.speed_down }}", "unit_of_measurement": "Mbit/s", "device_class": "data_rate", "state_class": "measurement"}), &hub);
    entity("sensor", "speed_up", json!({"name": "Upload speed", "state_topic": hs, "value_template": "{{ value_json.speed_up }}", "unit_of_measurement": "Mbit/s", "device_class": "data_rate", "state_class": "measurement"}), &hub);
    entity("sensor", "speed_ping", json!({"name": "Speed test ping", "state_topic": hs, "value_template": "{{ value_json.speed_ping }}", "unit_of_measurement": "ms", "device_class": "duration", "state_class": "measurement"}), &hub);
    entity("event", "alert", json!({"name": "Alert", "state_topic": t.alert, "event_types": ["info", "warning", "critical"], "icon": "mdi:shield-alert"}), &hub);
    entity("switch", "monitoring", json!({"name": "Monitoring", "state_topic": hs, "value_template": "{{ value_json.monitoring }}", "command_topic": format!("{}/monitoring", t.cmd), "icon": "mdi:radar"}), &hub);
    entity("button", "check_now", json!({"name": "Check all now", "command_topic": format!("{}/check", t.cmd), "icon": "mdi:refresh"}), &hub);
    entity("button", "scan", json!({"name": "Scan network", "command_topic": format!("{}/scan", t.cmd), "icon": "mdi:magnify-scan"}), &hub);

    // ── every watched device ──
    for d in s.devices.iter().filter(|d| d.listed() && !d.paused && d.kind != DeviceKind::Internet) {
        let mut dev = json!({
            "identifiers": [format!("{}_{}", hub_id, d.id)],
            "name": d.name,
            "model": d.kind.label(),
            "via_device": hub_id,
        });
        if !d.maker.is_empty() && d.maker != "Private address" {
            dev["manufacturer"] = json!(d.maker);
        }
        if let Some(m) = &d.mac {
            dev["connections"] = json!([["mac", m.to_lowercase()]]);
        }
        let st = json!(dev_topic(t, d.id));
        let o = |what: &str| format!("dev{}_{}", d.id, what);
        entity("binary_sensor", &o("online"), json!({"name": "Online", "device_class": "connectivity", "state_topic": st, "value_template": "{{ value_json.online }}", "json_attributes_topic": st}), &dev);
        entity("sensor", &o("response"), json!({"name": "Response time", "state_topic": st, "value_template": "{{ value_json.response_ms }}", "unit_of_measurement": "ms", "device_class": "duration", "state_class": "measurement", "entity_category": "diagnostic"}), &dev);
        if matches!(d.kind, DeviceKind::Phone | DeviceKind::Tablet | DeviceKind::Laptop) {
            entity("device_tracker", &o("presence"), json!({"name": "Presence", "state_topic": st, "value_template": "{{ 'home' if value_json.online == 'ON' else 'not_home' }}", "payload_home": "home", "payload_not_home": "not_home", "source_type": "router"}), &dev);
        }
        if let Some(p) = &d.perf {
            if p.cpu_pct.is_some() {
                entity("sensor", &o("cpu"), json!({"name": "Processor", "state_topic": st, "value_template": "{{ value_json.cpu }}", "unit_of_measurement": "%", "state_class": "measurement", "icon": "mdi:cpu-64-bit"}), &dev);
            }
            if p.mem_pct.is_some() {
                entity("sensor", &o("memory"), json!({"name": "Memory", "state_topic": st, "value_template": "{{ value_json.memory }}", "unit_of_measurement": "%", "state_class": "measurement", "icon": "mdi:memory"}), &dev);
            }
            if p.temp_c.is_some() {
                entity("sensor", &o("temperature"), json!({"name": "Temperature", "state_topic": st, "value_template": "{{ value_json.temperature }}", "unit_of_measurement": "\u{b0}C", "device_class": "temperature", "state_class": "measurement"}), &dev);
            }
            for (i, v) in p.volumes.iter().filter(|v| !v.is_pool).enumerate() {
                entity(
                    "sensor",
                    &o(&format!("volume{}", i)),
                    json!({"name": format!("{} used", v.name), "state_topic": st, "value_template": format!("{{{{ value_json.volumes[{}] }}}}", i), "unit_of_measurement": "%", "state_class": "measurement", "icon": "mdi:harddisk"}),
                    &dev,
                );
            }
        }
    }
    out
}

/// One decimal place, as a plain JSON number.
fn r1(x: f32) -> f64 {
    ((x as f64) * 10.0).round() / 10.0
}

fn on_off(b: bool) -> &'static str {
    if b {
        "ON"
    } else {
        "OFF"
    }
}

/// Current states: (topic, payload).
fn states(s: &Shared, t: &Topics) -> Vec<(String, Value)> {
    let t_now = now();
    let mut out = vec![];
    let watched: Vec<_> = s.devices.iter().filter(|d| d.listed() && !d.paused && d.kind != DeviceKind::Internet).collect();
    let internet = s.devices.iter().find(|d| d.kind == DeviceKind::Internet).map(|d| matches!(d.status, Status::Up | Status::Warning)).unwrap_or(false);
    let speed = s.traffic.saved.speed.last();
    let last_alert: String = s.events.iter().find(|e| !e.muted && e.kind != "scan").map(|e| format!("{}: {}", e.device_name, e.message)).unwrap_or_default().chars().take(250).collect();
    out.push((
        t.hub.clone(),
        json!({
            "internet": on_off(internet),
            "online": watched.iter().filter(|d| matches!(d.status, Status::Up | Status::Warning)).count(),
            "offline": watched.iter().filter(|d| d.status == Status::Down).count(),
            "unseen": s.unacked(),
            "last_alert": last_alert,
            "external_ip": s.external_ip.clone().unwrap_or_default(),
            "speed_down": speed.map(|r| r1(r.down_mbps)),
            "speed_up": speed.map(|r| r1(r.up_mbps)),
            "speed_ping": speed.map(|r| (r.ping_ms as f64).round()),
            "monitoring": on_off(s.settings.monitoring),
        }),
    ));
    for d in watched {
        let online = matches!(d.status, Status::Up | Status::Warning) && d.last_seen.map(|l| t_now - l < 600).unwrap_or(false);
        let mut v = json!({
            "online": on_off(online),
            "response_ms": d.latency.map(|l| r1(l)),
            "ip": d.ip.to_string(),
            "mac": d.mac,
            "maker": d.maker,
            "type": d.kind.label(),
            "room": d.group,
            "last_seen": d.last_seen.and_then(|l| chrono::DateTime::from_timestamp(l, 0)).map(|x| x.to_rfc3339()),
            "status": format!("{:?}", d.status).to_lowercase(),
        });
        if let Some(p) = &d.perf {
            v["cpu"] = json!(p.cpu_pct.map(|x| (x as f64).round()));
            v["memory"] = json!(p.mem_pct.map(|x| (x as f64).round()));
            v["temperature"] = json!(p.temp_c.map(r1));
            v["volumes"] = json!(p.volumes.iter().filter(|x| !x.is_pool).map(|x| r1(x.pct())).collect::<Vec<_>>());
        }
        out.push((dev_topic(t, d.id), v));
    }
    out
}

/// Devices that look like Home Assistant or an MQTT broker (to fill in the address).
pub fn suggestions(s: &Shared) -> Vec<(String, String)> {
    s.devices
        .iter()
        .filter(|d| d.open_ports_seen.contains(&1883) || d.open_ports_seen.contains(&8123))
        .map(|d| (d.ip.to_string(), d.name.clone()))
        .collect()
}

/// A sample state for other modules' tests.
#[cfg(test)]
pub fn tests_shared() -> Shared {
    tests::shared()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Device;

    pub fn shared() -> Shared {
        let mut nas = Device::new(7, "Synology".into(), "10.0.0.9".parse().unwrap(), DeviceKind::Storage);
        nas.status = Status::Up;
        nas.last_seen = Some(now());
        nas.latency = Some(3.4);
        let mut phone = Device::new(8, "Dale's phone".into(), "10.0.0.20".parse().unwrap(), DeviceKind::Phone);
        phone.status = Status::Down;
        let mut net = Device::new(1, "Internet".into(), "1.1.1.1".parse().unwrap(), DeviceKind::Internet);
        net.status = Status::Up;
        let mut s = Shared {
            devices: vec![net, nas, phone],
            events: Default::default(),
            settings: Default::default(),
            scan: Default::default(),
            next_id: 100,
            local_ip: None,
            gateway: None,
            dirty: false,
            persist: true,
            check_now: false,
            attention: false,
            external_ip: Some("203.0.113.5".into()),
            window_active: true,
            traffic: Default::default(),
            last_gateway: None,
            gateway_mac: None,
            wifi: Default::default(),
            wifi_live: Default::default(),
        };
        s.settings.ha_enabled = true;
        s.settings.ha_host = "127.0.0.1".into();
        s.settings.ha_id = "abcd1234".into();
        s
    }

    #[test]
    fn discovery_and_states_make_sense() {
        let s = shared();
        let conn = conn_of(&s).unwrap();
        let t = topics(&conn);
        let d = discovery(&s, &conn, &t);
        let find = |part: &str| d.iter().find(|(k, _)| k.contains(part)).map(|(_, v)| v.clone());
        let online = find("binary_sensor/hnw_abcd1234/dev7_online/config").unwrap();
        assert_eq!(online["device"]["name"], "Synology");
        assert_eq!(online["state_topic"], "homenet/abcd1234/device/7");
        assert!(find("device_tracker/hnw_abcd1234/dev8_presence").is_some(), "phones are trackers");
        assert!(find("dev7_presence").is_none(), "a NAS isn't");
        assert!(find("dev1_").is_none(), "the internet check is a hub sensor, not a device");
        assert!(find("event/hnw_abcd1234/alert").is_some());
        let st = states(&s, &t);
        let hub = &st.iter().find(|(k, _)| k == "homenet/abcd1234/hub").unwrap().1;
        assert_eq!(hub["internet"], "ON");
        assert_eq!((hub["online"].as_u64(), hub["offline"].as_u64()), (Some(1), Some(1)));
        let nas = &st.iter().find(|(k, _)| k.ends_with("/device/7")).unwrap().1;
        assert_eq!(nas["online"], "ON");
        assert_eq!(nas["response_ms"], 3.4);
    }

    #[test]
    fn live_session_with_a_broker() {
        let (port, got) = crate::mqtt::tests::fake_broker(vec![("homenet/abcd1234/cmd/check".into(), "PRESS".into())]);
        let mut s = shared();
        s.settings.ha_port = port;
        s.add_alert("rule", Severity::Warning, None, "Your rule: test".into());
        let shared = Arc::new(Mutex::new(s));
        let conn = conn_of(&shared.lock().unwrap()).unwrap();
        let sh = shared.clone();
        std::thread::spawn(move || {
            let mut last = 0;
            let _ = session(&sh, &eframe::egui::Context::default(), &conn, &mut last);
        });
        // wait for the "check" command to arrive, then stop the session by turning it off
        for _ in 0..50 {
            if shared.lock().unwrap().check_now {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(shared.lock().unwrap().check_now, "the Check all now button worked");
        shared.lock().unwrap().settings.ha_enabled = false;
        std::thread::sleep(Duration::from_millis(1500));
        let got = got.lock().unwrap();
        assert!(got.iter().any(|(t, p, r)| t == "homenet/abcd1234/status" && p == "online" && *r));
        assert!(got.iter().any(|(t, _, r)| t.starts_with("homeassistant/binary_sensor/hnw_abcd1234/dev7_online") && *r));
        assert!(got.iter().any(|(t, p, _)| t == "homenet/abcd1234/alert" && p.contains("\"event_type\":\"warning\"")));
        // turned off: offline, and the entities are removed from Home Assistant
        assert!(got.iter().any(|(t, p, _)| t == "homenet/abcd1234/status" && p == "offline"));
        assert!(got.iter().any(|(t, p, _)| t.ends_with("dev7_online/config") && p.is_empty()));
    }
}
