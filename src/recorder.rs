//! Macro recorder: turns the real input recorded by `win::record_*` into
//! blocks, with the pauses in between. Esc ends a recording.

use crate::model::Action;
use crate::win::{self, Raw};
use serde_json::json;
use std::collections::HashMap;
use std::time::Instant;

const ESC: u32 = 0x1B;
/// shorter pauses than this are not worth a Wait block
const MIN_GAP_MS: u128 = 60;

/// Has Esc been released since the recording started?
pub fn stop_requested() -> bool {
    win::record_peek().iter().any(|(_, raw)| matches!(raw, Raw::Key { vk: ESC, down: false }))
}

/// The blocks for `events`, which started at `started`. Everything from the
/// Esc that ended the recording on is dropped.
pub fn convert(started: Instant, events: &[(Instant, Raw)]) -> Vec<Action> {
    let mut out = vec![];
    let mut last = started;
    let mut key_down: HashMap<u32, Instant> = HashMap::new();
    let gap = |out: &mut Vec<Action>, at: Instant, last: &mut Instant| {
        let ms = at.saturating_duration_since(*last).as_millis();
        *last = at;
        if ms >= MIN_GAP_MS {
            out.push(Action::new("wait", vec![json!(ms as i64)]));
        }
    };
    for (at, raw) in events {
        match raw {
            Raw::Key { vk: ESC, .. } => break,
            Raw::Key { vk, down: true } => {
                key_down.entry(*vk).or_insert(*at);
            }
            Raw::Key { vk, down: false } => {
                let Some(name) = win::key_name(*vk) else { continue };
                let hold = key_down.remove(vk).map(|t| at.saturating_duration_since(t).as_millis() as i64).unwrap_or(30);
                gap(&mut out, *at, &mut last);
                out.push(Action::new("press", vec![json!(name), json!(hold.clamp(10, 5000))]));
            }
            Raw::Button { down: true, .. } => {}
            Raw::Button { button, down: false, x, y } => {
                gap(&mut out, *at, &mut last);
                out.push(Action::new("click", vec![json!(x), json!(y), json!(button), json!(1)]));
            }
            Raw::Wheel { notches } => {
                gap(&mut out, *at, &mut last);
                out.push(Action::new("scroll", vec![json!(notches)]));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn converts_events() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let events = vec![
            (ms(500), Raw::Button { button: "left", down: true, x: 10, y: 20 }),
            (ms(520), Raw::Button { button: "left", down: false, x: 10, y: 20 }),
            (ms(540), Raw::Key { vk: 0x41, down: true }),
            (ms(640), Raw::Key { vk: 0x41, down: false }),
            (ms(1000), Raw::Wheel { notches: -2 }),
            (ms(1200), Raw::Key { vk: ESC, down: true }),
            (ms(1300), Raw::Key { vk: ESC, down: false }),
            (ms(1400), Raw::Button { button: "left", down: false, x: 0, y: 0 }),
        ];
        let keys: Vec<String> = convert(t0, &events).iter().map(|a| format!("{}{:?}", a.key, a.params)).collect();
        assert_eq!(
            keys,
            vec![
                "wait[Number(520)]",
                r#"click[Number(10), Number(20), String("left"), Number(1)]"#,
                "wait[Number(120)]",
                r#"press[String("a"), Number(100)]"#,
                "wait[Number(360)]",
                "scroll[Number(-2)]",
            ]
        );
    }
}
