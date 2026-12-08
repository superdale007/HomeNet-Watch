//! Build-your-own alert rules, made like a sentence:
//! "When [the kids' tablet] [is online] [between 10 p.m. and 7 a.m.] [on school nights], alert me (and my phone)."
//!
//! A rule fires once when its condition becomes true for a device, then waits until
//! it's false again (the device went offline, or the time window ended) before it can
//! fire again. So "online after 10 p.m." alerts once a night, not every 30 seconds.

use crate::model::{Device, DeviceKind, Severity, Shared, Status};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Target {
    AnyDevice,
    Device(u64),
    Kind(DeviceKind),
    Group(String),
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Cond {
    /// Answering right now
    Online,
    /// Not answering for more than `minutes`
    Offline,
    /// Last three answers all slower than `ms`
    Slow,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Days {
    Every,
    /// Monday to Friday
    Weekdays,
    /// Saturday and Sunday
    Weekends,
    /// Sunday to Thursday nights (school or work the next day)
    SchoolNights,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Rule {
    pub id: u64,
    pub enabled: bool,
    pub target: Target,
    pub cond: Cond,
    pub minutes: u32,
    pub ms: u32,
    /// Only between `from` and `to` (hours, 0-23; wraps past midnight when from > to)
    pub window: bool,
    pub from: u32,
    pub to: u32,
    pub days: Days,
    pub severity: Severity,
    /// Also send to the phone, even in quiet hours
    pub phone: bool,
    /// Devices this rule has fired for and that haven't cleared yet
    pub fired: Vec<u64>,
    pub last_fired: i64,
    pub times_fired: u32,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            id: 0,
            enabled: true,
            target: Target::AnyDevice,
            cond: Cond::Online,
            minutes: 5,
            ms: 200,
            window: false,
            from: 22,
            to: 7,
            days: Days::Every,
            severity: Severity::Warning,
            phone: false,
            fired: vec![],
            last_fired: 0,
            times_fired: 0,
        }
    }
}

impl Days {
    pub const ALL: [Days; 4] = [Days::Every, Days::Weekdays, Days::Weekends, Days::SchoolNights];
    pub fn label(self) -> &'static str {
        match self {
            Days::Every => "every day",
            Days::Weekdays => "on weekdays",
            Days::Weekends => "at weekends",
            Days::SchoolNights => "on school nights (Sun to Thu)",
        }
    }
    /// `weekday`: 0 = Monday .. 6 = Sunday. For a window past midnight, `evening_weekday`
    /// is the day the window started (2 a.m. on Saturday belongs to Friday night).
    fn includes(self, weekday: u32) -> bool {
        match self {
            Days::Every => true,
            Days::Weekdays => weekday < 5,
            Days::Weekends => weekday >= 5,
            Days::SchoolNights => weekday == 6 || weekday < 4,
        }
    }
}

pub fn hour_name(h: u32) -> String {
    crate::hours::clock(h as usize)
}

impl Rule {
    /// Does this rule watch this device?
    pub fn covers(&self, d: &Device) -> bool {
        match &self.target {
            Target::AnyDevice => d.kind != DeviceKind::Internet,
            Target::Device(id) => d.id == *id,
            Target::Kind(k) => d.kind == *k,
            Target::Group(g) => d.group.trim().eq_ignore_ascii_case(g.trim()),
        }
    }

    /// Is `hour` on `weekday` (0 = Monday) inside the rule's time and days?
    pub fn in_time(&self, weekday: u32, hour: u32) -> bool {
        if !self.window {
            return self.days.includes(weekday);
        }
        let (f, t) = (self.from % 24, self.to % 24);
        if f == t {
            return self.days.includes(weekday);
        }
        if f < t {
            (f..t).contains(&hour) && self.days.includes(weekday)
        } else if hour >= f {
            self.days.includes(weekday)
        } else if hour < t {
            // after midnight: count it as the night it started
            self.days.includes((weekday + 6) % 7)
        } else {
            false
        }
    }

    /// Is the condition true for this device right now?
    pub fn holds(&self, d: &Device, t: i64) -> bool {
        match self.cond {
            Cond::Online => matches!(d.status, Status::Up | Status::Warning) && d.last_seen.map(|l| t - l < 600).unwrap_or(false),
            Cond::Offline => d.status == Status::Down && d.down_since.map(|s| t - s >= self.minutes as i64 * 60).unwrap_or(false),
            Cond::Slow => {
                let recent: Vec<f32> = d.history.iter().rev().take(3).filter_map(|s| s.ms).collect();
                recent.len() == 3 && recent.iter().all(|ms| *ms > self.ms as f32)
            }
        }
    }

    fn who(&self, s_devices: &[Device]) -> String {
        match &self.target {
            Target::AnyDevice => "any device".into(),
            Target::Device(id) => s_devices.iter().find(|d| d.id == *id).map(|d| d.name.clone()).unwrap_or_else(|| "a removed device".into()),
            Target::Kind(k) => format!("any {}", k.label().to_lowercase()),
            Target::Group(g) => format!("anything in \"{}\"", g),
        }
    }

    pub fn what(&self) -> String {
        match self.cond {
            Cond::Online => "is online".into(),
            Cond::Offline => format!("is offline for more than {} minute{}", self.minutes, if self.minutes == 1 { "" } else { "s" }),
            Cond::Slow => format!("responds slower than {} ms", self.ms),
        }
    }

    pub fn when(&self) -> String {
        let mut w = String::new();
        if self.window && self.from % 24 != self.to % 24 {
            w.push_str(&format!("between {} and {}", hour_name(self.from), hour_name(self.to)));
        }
        if self.days != Days::Every {
            if !w.is_empty() {
                w.push(' ');
            }
            w.push_str(self.days.label());
        }
        w
    }

    /// The whole rule as a sentence.
    pub fn sentence(&self, devices: &[Device]) -> String {
        let when = self.when();
        format!(
            "When {} {}{}{}",
            self.who(devices),
            self.what(),
            if when.is_empty() { String::new() } else { format!(" {}", when) },
            if self.phone { ", tell my phone too" } else { "" }
        )
    }
}

/// Check every rule against every device; raise alerts for newly true conditions.
pub fn evaluate(s: &mut Shared) {
    use chrono::{Datelike, Timelike};
    if s.settings.rules.is_empty() {
        return;
    }
    let t = crate::model::now();
    let local = chrono::Local::now();
    let (weekday, hour) = (local.weekday().num_days_from_monday(), local.hour());
    let mut alerts: Vec<(usize, Device, String)> = vec![];
    let devices = &s.devices;
    for (ri, rule) in s.settings.rules.iter_mut().enumerate() {
        let active = rule.enabled && rule.in_time(weekday, hour);
        let mut still: Vec<u64> = vec![];
        for d in devices.iter().filter(|d| !d.paused && rule.covers(d)) {
            if active && rule.holds(d, t) {
                still.push(d.id);
                if !rule.fired.contains(&d.id) {
                    let when = rule.when();
                    let msg = format!("Your rule: {} {}{}", d.name, rule.what(), if when.is_empty() { String::new() } else { format!(" ({})", when) });
                    alerts.push((ri, d.clone(), msg));
                }
            }
        }
        if rule.fired != still {
            rule.fired = still;
            s.dirty = true;
        }
    }
    for (ri, d, msg) in alerts {
        let (sev, phone) = {
            let r = &mut s.settings.rules[ri];
            r.last_fired = t;
            r.times_fired += 1;
            (r.severity, r.phone)
        };
        s.add_alert("rule", sev, Some(&d), msg);
        if phone {
            if let Some(e) = s.events.front_mut() {
                e.to_phone = true;
            }
        }
    }
}

/// Ready-made rules to start from.
pub fn templates(devices: &[Device]) -> Vec<(&'static str, Rule)> {
    let first = |k: DeviceKind| devices.iter().find(|d| d.kind == k).map(|d| Target::Device(d.id)).unwrap_or(Target::Kind(k));
    vec![
        ("A tablet online late at night", Rule { target: first(DeviceKind::Tablet), cond: Cond::Online, window: true, from: 22, to: 6, days: Days::SchoolNights, phone: true, ..Default::default() }),
        ("Internet down for 5 minutes", Rule { target: first(DeviceKind::Internet), cond: Cond::Offline, minutes: 5, severity: Severity::Critical, ..Default::default() }),
        ("NAS offline for 5 minutes", Rule { target: first(DeviceKind::Storage), cond: Cond::Offline, minutes: 5, severity: Severity::Critical, phone: true, ..Default::default() }),
        ("A phone arrives home", Rule { target: first(DeviceKind::Phone), cond: Cond::Online, severity: Severity::Info, ..Default::default() }),
        ("Router slow (over 100 ms)", Rule { target: first(DeviceKind::Router), cond: Cond::Slow, ms: 100, ..Default::default() }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sample;

    fn shared_with(d: Device) -> Shared {
        Shared {
            devices: vec![d],
            events: Default::default(),
            settings: Default::default(),
            scan: Default::default(),
            next_id: 100,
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
    fn time_windows_wrap_midnight_and_follow_the_evening() {
        let r = Rule { window: true, from: 22, to: 7, days: Days::SchoolNights, ..Default::default() };
        // Sunday 11 p.m. (school night) yes; Friday 11 p.m. no
        assert!(r.in_time(6, 23));
        assert!(!r.in_time(4, 23));
        // Monday 2 a.m. belongs to Sunday night: yes. Saturday 2 a.m. belongs to Friday night: no
        assert!(r.in_time(0, 2));
        assert!(!r.in_time(5, 2));
        // midday never
        assert!(!r.in_time(2, 12));
        let day = Rule { window: true, from: 9, to: 17, ..Default::default() };
        assert!(day.in_time(3, 9) && !day.in_time(3, 17));
    }

    #[test]
    fn fires_once_then_rearms() {
        let mut d = Device::new(1, "Kids tablet".into(), "10.0.0.5".parse().unwrap(), DeviceKind::Tablet);
        d.status = Status::Up;
        d.last_seen = Some(crate::model::now());
        let mut s = shared_with(d);
        s.settings.rules.push(Rule { target: Target::Device(1), cond: Cond::Online, phone: true, ..Default::default() });
        evaluate(&mut s);
        evaluate(&mut s);
        let fired: Vec<_> = s.events.iter().filter(|e| e.kind == "rule").collect();
        assert_eq!(fired.len(), 1, "only once while it stays online");
        assert!(fired[0].to_phone);
        assert!(fired[0].message.contains("Kids tablet is online"));
        // goes offline: re-armed; back online: fires again
        s.devices[0].status = Status::Down;
        evaluate(&mut s);
        s.devices[0].status = Status::Up;
        evaluate(&mut s);
        assert_eq!(s.events.iter().filter(|e| e.kind == "rule").count(), 2);
        assert_eq!(s.settings.rules[0].times_fired, 2);
    }

    #[test]
    fn offline_waits_for_the_minutes() {
        let t = crate::model::now();
        let mut d = Device::new(1, "NAS".into(), "10.0.0.9".parse().unwrap(), DeviceKind::Storage);
        d.status = Status::Down;
        d.down_since = Some(t - 120);
        let r = Rule { target: Target::Kind(DeviceKind::Storage), cond: Cond::Offline, minutes: 5, ..Default::default() };
        assert!(r.covers(&d));
        assert!(!r.holds(&d, t));
        d.down_since = Some(t - 360);
        assert!(r.holds(&d, t));
        // slow
        let mut d2 = d.clone();
        for ms in [250.0, 300.0, 260.0] {
            d2.history.push_back(Sample { t, ms: Some(ms) });
        }
        let slow = Rule { cond: Cond::Slow, ms: 200, ..Default::default() };
        assert!(slow.holds(&d2, t));
        assert_eq!(r.sentence(&[d]), "When any storage is offline for more than 5 minutes".replace("any storage", &format!("any {}", DeviceKind::Storage.label().to_lowercase())));
    }
}
