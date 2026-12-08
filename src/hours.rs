//! Each device's usual hours, learned by watching, and spotting activity at
//! unusual times (for example a tablet online at 3 a.m.).
//!
//! For every hour of the day we count on how many days HomeNet Watch was
//! watching in that hour, and on how many of those the device answered. An
//! hour is only judged once it has been watched on enough days, so a computer
//! that sleeps at night doesn't make every night-time answer look unusual.

use serde::{Deserialize, Serialize};

/// Days an hour must have been watched before it can count as unusual.
pub const LEARN_DAYS: u16 = 5;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HourProfile {
    /// Days HomeNet Watch was checking the device in each hour (0 = midnight to 1 a.m.)
    pub watched: [u16; 24],
    /// Days the device answered in each hour
    pub seen: [u16; 24],
    /// Last day counted for each hour (days since 1 Jan year 1), so each day counts once
    pub watched_day: [i32; 24],
    pub seen_day: [i32; 24],
    /// When the last "unusual hours" alert was raised
    pub alerted_at: i64,
}

impl HourProfile {
    /// Record one check: in `hour` of local day `day`, the device did (or didn't) answer.
    pub fn observe(&mut self, day: i32, hour: usize, answered: bool) {
        let h = hour % 24;
        if self.watched_day[h] != day {
            self.watched_day[h] = day;
            self.watched[h] = self.watched[h].saturating_add(1);
        }
        if answered && self.seen_day[h] != day {
            self.seen_day[h] = day;
            self.seen[h] = self.seen[h].saturating_add(1);
        }
    }

    /// Share of watched days the device was around in this hour (None until it's been watched enough).
    pub fn rate(&self, hour: usize) -> Option<f32> {
        let h = hour % 24;
        (self.watched[h] >= LEARN_DAYS).then(|| self.seen[h] as f32 / self.watched[h] as f32)
    }

    /// Has enough been learned to judge any hour?
    pub fn learned(&self) -> bool {
        self.watched.iter().filter(|w| **w >= LEARN_DAYS).count() >= 12
    }

    /// Days of watching so far (the most-watched hour), for "still learning" messages.
    pub fn days_watched(&self) -> u16 {
        self.watched.iter().cloned().max().unwrap_or(0)
    }

    /// Would an answer in this hour be out of the ordinary? Rare in this hour (at most 1 day in 10)
    /// and in the hours either side (at most 1 in 5), judged only on well-watched hours.
    pub fn unusual(&self, hour: usize) -> bool {
        if !self.learned() {
            return false;
        }
        let Some(here) = self.rate(hour) else { return false };
        let before = self.rate(hour + 23).unwrap_or(0.0);
        let after = self.rate(hour + 1).unwrap_or(0.0);
        here <= 0.1 && before <= 0.2 && after <= 0.2
    }

    /// "around the clock", "7 a.m. to 11 p.m." or "7 a.m. to 9 a.m. and 5 p.m. to 11 p.m.".
    pub fn usual_text(&self) -> String {
        let on: Vec<bool> = (0..24).map(|h| self.rate(h).map(|r| r >= 0.3).unwrap_or(false)).collect();
        if on.iter().all(|x| *x) {
            return "around the clock".into();
        }
        if !on.iter().any(|x| *x) {
            return "rarely".into();
        }
        // runs of usual hours, starting after a quiet hour so a run over midnight stays whole
        let start = (0..24).find(|h| !on[*h]).unwrap_or(0);
        let mut runs: Vec<(usize, usize)> = vec![];
        let mut cur: Option<usize> = None;
        for k in 1..=24 {
            let h = (start + k) % 24;
            match (on[h], cur) {
                (true, None) => cur = Some(h),
                (false, Some(b)) => {
                    runs.push((b, h));
                    cur = None;
                }
                _ => {}
            }
        }
        if let Some(b) = cur {
            runs.push((b, (start + 1) % 24));
        }
        runs.sort_by_key(|r| r.0);
        let parts: Vec<String> = runs.iter().take(3).map(|(a, b)| format!("{} to {}", clock(*a), clock(*b))).collect();
        parts.join(" and ")
    }
}

/// 0 -> "midnight", 7 -> "7 a.m.", 12 -> "noon", 23 -> "11 p.m."
pub fn clock(h: usize) -> String {
    match h % 24 {
        0 => "midnight".into(),
        12 => "noon".into(),
        h if h < 12 => format!("{} a.m.", h),
        h => format!("{} p.m.", h - 12),
    }
}

/// Local day number and hour for a Unix time.
pub fn local_day_hour(t: i64) -> (i32, usize) {
    use chrono::{Datelike, TimeZone, Timelike};
    match chrono::Local.timestamp_opt(t, 0).single() {
        Some(dt) => (dt.date_naive().num_days_from_ce(), dt.hour() as usize),
        None => ((t / 86400) as i32, ((t / 3600) % 24) as usize),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device seen from 7 a.m. to 10 p.m. every day for a week, with HomeNet Watch running all day.
    fn daytime_device() -> HourProfile {
        let mut p = HourProfile::default();
        for day in 1..=7 {
            for h in 0..24 {
                p.observe(day, h, (7..22).contains(&h));
                p.observe(day, h, (7..22).contains(&h)); // many checks per hour count once
            }
        }
        p
    }

    #[test]
    fn learns_daytime_and_flags_night() {
        let p = daytime_device();
        assert!(p.learned());
        assert_eq!(p.watched[3], 7);
        assert_eq!(p.seen[12], 7);
        assert!(p.unusual(3), "3 a.m. is unusual");
        assert!(!p.unusual(12), "noon is normal");
        assert!(!p.unusual(6), "the hour before its usual start is too close to call");
        assert_eq!(p.usual_text(), "7 a.m. to 10 p.m.");
    }

    #[test]
    fn unwatched_nights_are_not_judged() {
        // HomeNet Watch's computer sleeps from midnight to 7 a.m.
        let mut p = HourProfile::default();
        for day in 1..=7 {
            for h in 7..24 {
                p.observe(day, h, h < 22);
            }
        }
        assert!(!p.unusual(3), "never watched at 3 a.m., so no opinion");
        assert!(p.unusual(23), "watched at 11 p.m. and never seen then");
    }

    #[test]
    fn always_on_is_never_unusual_and_new_habits_settle() {
        let mut p = HourProfile::default();
        for day in 1..=7 {
            for h in 0..24 {
                p.observe(day, h, true);
            }
        }
        assert!((0..24).all(|h| !p.unusual(h)));
        assert_eq!(p.usual_text(), "around the clock");
        // a daytime device that starts being on at 3 a.m. every night stops being unusual
        let mut q = daytime_device();
        for day in 8..=12 {
            for h in 0..24 {
                q.observe(day, h, (7..22).contains(&h) || (2..5).contains(&h));
            }
        }
        assert!(!q.unusual(3));
    }

    #[test]
    fn needs_learning_first() {
        let mut p = HourProfile::default();
        for day in 1..=3 {
            for h in 0..24 {
                p.observe(day, h, (9..17).contains(&h));
            }
        }
        assert!(!p.learned());
        assert!(!p.unusual(3));
    }

    #[test]
    fn hour_names() {
        assert_eq!(clock(0), "midnight");
        assert_eq!(clock(7), "7 a.m.");
        assert_eq!(clock(12), "noon");
        assert_eq!(clock(23), "11 p.m.");
        // a usual run over midnight stays whole
        let mut p = HourProfile::default();
        for day in 1..=6 {
            for h in 0..24 {
                p.observe(day, h, h >= 20 || h < 2);
            }
        }
        assert_eq!(p.usual_text(), "8 p.m. to 2 a.m.");
    }
}
