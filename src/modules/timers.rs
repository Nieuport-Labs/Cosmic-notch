// SPDX-License-Identifier: GPL-3.0-only

//! A stopwatch, a timer and alarms, as a clock app has them.

use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
pub struct Stopwatch {
    /// When it was last started, while it runs.
    started: Option<Instant>,
    /// Time run before `started`.
    before: Duration,
    /// Time at each lap, newest last.
    pub laps: Vec<Duration>,
}

impl Stopwatch {
    pub fn elapsed(&self, now: Instant) -> Duration {
        self.before + self.started.map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
    }

    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    /// Started at some point and not reset since.
    pub fn active(&self) -> bool {
        self.running() || !self.before.is_zero()
    }

    pub fn toggle(&mut self, now: Instant) {
        match self.started.take() {
            Some(started) => self.before += now.saturating_duration_since(started),
            None => self.started = Some(now),
        }
    }

    pub fn lap(&mut self, now: Instant) {
        if self.running() {
            self.laps.push(self.elapsed(now));
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone)]
pub struct Countdown {
    /// What it was set to.
    pub total: Duration,
    /// When it ends, while it runs.
    ends: Option<Instant>,
    /// What is left while paused.
    left: Duration,
}

impl Default for Countdown {
    fn default() -> Self {
        let total = Duration::from_secs(5 * 60);
        Self { total, ends: None, left: total }
    }
}

impl Countdown {
    pub fn remaining(&self, now: Instant) -> Duration {
        match self.ends {
            Some(ends) => ends.saturating_duration_since(now),
            None => self.left,
        }
    }

    pub fn ends(&self) -> Option<Instant> {
        self.ends
    }

    pub fn running(&self) -> bool {
        self.ends.is_some()
    }

    /// Started and not reset: running or paused part way.
    pub fn active(&self) -> bool {
        self.running() || self.left != self.total
    }

    /// Share of the time gone, 0–1.
    pub fn progress(&self, now: Instant) -> f32 {
        if self.total.is_zero() {
            return 0.0;
        }
        1.0 - self.remaining(now).as_secs_f32() / self.total.as_secs_f32()
    }

    /// Sets the time, which stops it.
    pub fn set(&mut self, total: Duration) {
        self.total = total;
        self.ends = None;
        self.left = total;
    }

    pub fn toggle(&mut self, now: Instant) {
        match self.ends.take() {
            Some(ends) => self.left = ends.saturating_duration_since(now),
            None if !self.left.is_zero() => self.ends = Some(now + self.left),
            None => {}
        }
    }

    /// Ran out: stays at zero until reset.
    pub fn finish(&mut self) {
        self.ends = None;
        self.left = Duration::ZERO;
    }

    /// Back to the time it was set to.
    pub fn reset(&mut self) {
        self.ends = None;
        self.left = self.total;
    }

    /// One more minute, also after it ran out.
    pub fn add_minute(&mut self, now: Instant) {
        let minute = Duration::from_secs(60);
        match &mut self.ends {
            Some(ends) => *ends += minute,
            None => self.ends = Some(now + self.left + minute),
        }
        self.total = self.total.max(self.remaining(now));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u64,
    pub hour: u8,
    pub minute: u8,
    pub enabled: bool,
    /// Days it repeats on, 0 = Monday … 6 = Sunday; none rings once.
    pub days: Vec<u8>,
}

impl Alarm {
    pub fn time(&self) -> NaiveTime {
        NaiveTime::from_hms_opt(u32::from(self.hour), u32::from(self.minute), 0).unwrap_or_default()
    }

    /// When it next rings after `now`, if it is on.
    pub fn next(&self, now: DateTime<Local>) -> Option<DateTime<Local>> {
        if !self.enabled {
            return None;
        }
        (0..8).find_map(|ahead| {
            let date = now.date_naive() + chrono::Days::new(ahead);
            let weekday = date.weekday().num_days_from_monday() as u8;
            if !self.days.is_empty() && !self.days.contains(&weekday) {
                return None;
            }
            let at = Local.from_local_datetime(&date.and_time(self.time())).earliest()?;
            (at > now).then_some(at)
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarms {
    pub list: Vec<Alarm>,
    next_id: u64,
}

impl Alarms {
    pub fn add(&mut self, hour: u8, minute: u8) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.list.push(Alarm { id, hour: hour.min(23), minute: minute.min(59), enabled: true, days: Vec::new() });
        self.list.sort_by_key(Alarm::time);
        id
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Alarm> {
        self.list.iter_mut().find(|a| a.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.list.retain(|a| a.id != id);
    }

    /// The alarm that rings next after `now`, and when.
    pub fn next(&self, now: DateTime<Local>) -> Option<(u64, DateTime<Local>)> {
        self.list.iter().filter_map(|a| Some((a.id, a.next(now)?))).min_by_key(|(_, at)| *at)
    }

    /// An alarm that rang: one without days switches off.
    pub fn rang(&mut self, id: u64) {
        if let Some(alarm) = self.get_mut(id)
            && alarm.days.is_empty()
        {
            alarm.enabled = false;
        }
    }
}

/// `12:34`, `1:02:03`; with tenths, `12:34.5`.
pub fn format(d: Duration, tenths: bool) -> String {
    let s = d.as_secs();
    let main = if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    };
    if tenths { format!("{main}.{}", d.subsec_millis() / 100) } else { main }
}

/// A timer counting down shows the second it is in, not the one it finished:
/// 4.2 s left reads as 0:05.
pub fn ceil_seconds(d: Duration) -> Duration {
    Duration::from_secs(d.as_secs() + u64::from(d.subsec_nanos() > 0))
}

/// Parses `5`, `5:30` or `1:05:30` (minutes, minutes:seconds, hours:minutes:seconds).
pub fn parse_duration(text: &str) -> Option<Duration> {
    let parts: Vec<u64> = text.trim().split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let seconds = match parts.as_slice() {
        [m] => m * 60,
        [m, s] if *s < 60 => m * 60 + s,
        [h, m, s] if *m < 60 && *s < 60 => h * 3600 + m * 60 + s,
        _ => return None,
    };
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// Parses `7:30` or `730` as an alarm time.
pub fn parse_time(text: &str) -> Option<(u8, u8)> {
    let text = text.trim();
    let (h, m) = match text.split_once(':') {
        Some((h, m)) => (h.parse().ok()?, m.parse().ok()?),
        None if text.len() >= 3 => {
            let (h, m) = text.split_at(text.len() - 2);
            (h.parse().ok()?, m.parse().ok()?)
        }
        None => (text.parse().ok()?, 0),
    };
    (h < 24 && m < 60).then_some((h, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopwatch_pauses_and_laps() {
        let t = Instant::now();
        let mut s = Stopwatch::default();
        s.toggle(t);
        s.lap(t + Duration::from_secs(2));
        s.toggle(t + Duration::from_secs(3));
        assert_eq!(s.elapsed(t + Duration::from_secs(10)), Duration::from_secs(3));
        assert_eq!(s.laps, vec![Duration::from_secs(2)]);
        assert!(s.active() && !s.running());
    }

    #[test]
    fn countdown_pauses_and_resumes() {
        let t = Instant::now();
        let mut c = Countdown::default();
        c.set(Duration::from_secs(60));
        c.toggle(t);
        c.toggle(t + Duration::from_secs(20));
        assert_eq!(c.remaining(t + Duration::from_secs(100)), Duration::from_secs(40));
        c.toggle(t + Duration::from_secs(100));
        assert_eq!(c.ends(), Some(t + Duration::from_secs(140)));
    }

    #[test]
    fn durations_and_times_parse() {
        assert_eq!(parse_duration("5"), Some(Duration::from_secs(300)));
        assert_eq!(parse_duration("1:30"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("1:00:05"), Some(Duration::from_secs(3605)));
        assert_eq!(parse_duration("0"), None);
        assert_eq!(parse_duration("1:75"), None);
        assert_eq!(parse_time("7:30"), Some((7, 30)));
        assert_eq!(parse_time("0730"), Some((7, 30)));
        assert_eq!(parse_time("7"), Some((7, 0)));
        assert_eq!(parse_time("24:00"), None);
    }

    #[test]
    fn formats() {
        assert_eq!(format(Duration::from_millis(83_400), true), "01:23.4");
        assert_eq!(format(Duration::from_secs(3723), false), "1:02:03");
        assert_eq!(ceil_seconds(Duration::from_millis(4200)), Duration::from_secs(5));
    }

    #[test]
    fn alarm_rings_next_on_its_days() {
        // Monday 2026-10-26, 08:00.
        let now = Local.with_ymd_and_hms(2026, 10, 26, 8, 0, 0).unwrap();
        let mut alarms = Alarms::default();
        let once = alarms.add(7, 0);
        let (id, at) = alarms.next(now).unwrap();
        assert_eq!((id, at.day()), (once, 27));
        let weekly = alarms.add(9, 0);
        alarms.get_mut(weekly).unwrap().days = vec![2];
        // Wednesday's 9:00 is later than tomorrow's 7:00.
        assert_eq!(alarms.next(now).unwrap().0, once);
        alarms.rang(once);
        let (id, at) = alarms.next(now).unwrap();
        assert_eq!((id, at.day()), (weekly, 28));
    }
}
