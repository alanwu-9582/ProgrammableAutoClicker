//! Time windows: which groups should run right now.
//!
//! A window whose end is earlier than its start runs over midnight
//! (22:00-02:00); equal times mean all day. `schedule_cycle` (minutes, a
//! divisor of a day) repeats the windows: with 60, 08:00-08:30 also means
//! 09:00-09:30 ... - times are taken modulo the cycle, counted from midnight.

use crate::model::TimeSlot;
use serde_json::Value;
use std::collections::HashSet;

pub const DAY: i64 = 24 * 60;
/// the repeat choices offered (minutes); each divides a day evenly
pub const CYCLES: [i64; 8] = [60, 120, 180, 240, 360, 480, 720, DAY];

pub fn load_cycle(raw: Option<&Value>) -> i64 {
    let value = raw.and_then(crate::model::as_f64).map(|v| v as i64).unwrap_or(DAY);
    if CYCLES.contains(&value) { value } else { DAY }
}

/// `"08:30"` -> 510; anything unreadable counts as midnight.
pub fn minutes(text: &str) -> i64 {
    let mut parts = text.split(':');
    let (Some(h), Some(m)) = (parts.next(), parts.next()) else { return 0 };
    match (h.trim().parse::<i64>(), m.trim().parse::<i64>()) {
        (Ok(h), Ok(m)) => h.clamp(0, 23) * 60 + m.clamp(0, 59),
        _ => 0,
    }
}

/// Minutes -> the `"HH:MM"` a slot stores (24:00 is stored as 00:00).
pub fn clock(offset: i64) -> String {
    let offset = offset.rem_euclid(DAY);
    format!("{:02}:{:02}", offset / 60, offset % 60)
}

pub fn is_active(slot: &TimeSlot, now: i64, cycle: i64) -> bool {
    let start = minutes(&slot.start) % cycle;
    let end = minutes(&slot.end) % cycle;
    let now = now.rem_euclid(cycle);
    if start == end {
        return true;
    }
    if start < end { start <= now && now < end } else { now >= start || now < end }
}

/// `(start, end)` minutes into the cycle, `start < end <= start + cycle`.
pub fn span(slot: &TimeSlot, cycle: i64) -> (i64, i64) {
    let start = minutes(&slot.start) % cycle;
    let end = minutes(&slot.end) % cycle;
    (start, if end <= start { end + cycle } else { end })
}

fn key(index: usize, slot: &TimeSlot) -> (usize, String, String, Vec<String>) {
    (index, slot.start.clone(), slot.end.clone(), slot.groups.clone())
}

/// Decides, once per tick, which groups to start and which to stop.
///
/// A window starts its groups when it opens - once. When it closes, the
/// groups it started stop unless another open window also lists them.
#[derive(Default)]
pub struct Scheduler {
    opened: HashSet<(usize, String, String, Vec<String>)>,
    pub started: HashSet<String>,
}

impl Scheduler {
    pub fn tick(&mut self, slots: &[TimeSlot], now: i64, running: &HashSet<String>, cycle: i64) -> (Vec<String>, Vec<String>) {
        let mut wanted = HashSet::new();
        let mut start: Vec<String> = vec![];
        let mut live = HashSet::new();
        for (index, slot) in slots.iter().enumerate() {
            if !is_active(slot, now, cycle) {
                continue;
            }
            let k = key(index, slot);
            wanted.extend(slot.groups.iter().cloned());
            if !self.opened.contains(&k) {
                for name in &slot.groups {
                    if !running.contains(name) && !start.contains(name) {
                        start.push(name.clone());
                    }
                }
            }
            live.insert(k);
        }
        self.opened = live; // a closed window may open again later
        let mut stop: Vec<String> =
            self.started.iter().filter(|n| running.contains(*n) && !wanted.contains(*n)).cloned().collect();
        stop.sort();
        for name in &stop {
            self.started.remove(name);
        }
        self.started.extend(start.iter().cloned());
        (start, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(start: &str, end: &str, groups: &[&str]) -> TimeSlot {
        TimeSlot { start: start.into(), end: end.into(), groups: groups.iter().map(|s| s.to_string()).collect() }
    }

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn windows_and_cycles() {
        assert!(is_active(&slot("09:00", "12:00", &[]), 9 * 60, DAY));
        assert!(!is_active(&slot("09:00", "12:00", &[]), 12 * 60, DAY));
        assert!(is_active(&slot("22:00", "02:00", &[]), 60, DAY));
        let plan = vec![slot("09:00", "10:00", &["A", "B"]), slot("09:30", "11:00", &["B"])];
        let mut s = Scheduler::default();
        assert_eq!(s.tick(&plan, 8 * 60, &set(&[]), DAY), (vec![], vec![]));
        assert_eq!(s.tick(&plan, 9 * 60, &set(&[]), DAY), (vec!["A".into(), "B".into()], vec![]));
        assert_eq!(s.tick(&plan, 9 * 60 + 1, &set(&["B"]), DAY), (vec![], vec![]));
        assert_eq!(s.tick(&plan, 10 * 60, &set(&["A", "B"]), DAY), (vec![], vec!["A".into()]));
        assert_eq!(s.tick(&plan, 11 * 60, &set(&["B"]), DAY), (vec![], vec!["B".into()]));

        let hourly = vec![slot("08:00", "08:30", &["A"]), slot("08:30", "09:00", &["B"])];
        assert!(is_active(&hourly[0], 13 * 60 + 10, 60));
        assert!(is_active(&hourly[1], 13 * 60 + 59, 60));
        let mut s = Scheduler::default();
        assert_eq!(s.tick(&hourly, 9 * 60, &set(&[]), 60), (vec!["A".into()], vec![]));
        assert_eq!(s.tick(&hourly, 9 * 60 + 30, &set(&["A"]), 60), (vec!["B".into()], vec!["A".into()]));
        assert_eq!(s.tick(&hourly, 10 * 60, &set(&["B"]), 60), (vec!["A".into()], vec!["B".into()]));
        assert_eq!(span(&slot("00:50", "00:05", &[]), 60), (50, 65));
        assert_eq!(clock(DAY), "00:00");
        assert_eq!(minutes("7:5"), 425);
    }
}
