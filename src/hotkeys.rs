//! Global hotkeys such as "ctrl+e" or "f8", seen even when the app is in
//! the background. A combo is down when all its keys are down and up when
//! any is released; keys the app injects itself never count (see the
//! keyboard hook in `win`). The window tells a tap from a hold itself.

use crate::win;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Pressed(String),
    Released(String, Duration),
}

#[derive(Default)]
struct Shared {
    combos: Vec<(String, Vec<u16>)>,
    events: Vec<Event>,
}

pub struct Hotkeys {
    shared: Arc<Mutex<Shared>>,
    suspended: Arc<AtomicBool>,
}

/// "ctrl+e" -> virtual-key codes; `None` if a key is unknown.
pub fn parse(combo: &str) -> Option<Vec<u16>> {
    let keys = win::split_hotkey(combo);
    if keys.is_empty() {
        return None;
    }
    keys.iter().map(|k| win::vk(k)).collect()
}

impl Hotkeys {
    /// Start watching; `wake` is called whenever an event is queued.
    pub fn start(wake: impl Fn() + Send + 'static) -> Hotkeys {
        win::start_keyboard_hook();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let suspended = Arc::new(AtomicBool::new(false));
        let (state, paused) = (shared.clone(), suspended.clone());
        std::thread::spawn(move || {
            let mut down: Vec<(String, Instant)> = vec![];
            loop {
                std::thread::sleep(Duration::from_millis(15));
                let combos = state.lock().unwrap().combos.clone();
                let mut fired = vec![];
                for (name, keys) in &combos {
                    let held = !paused.load(Ordering::Relaxed) && keys.iter().all(|k| win::is_held(*k));
                    let was = down.iter().position(|(n, _)| n == name);
                    match (held, was) {
                        (true, None) => {
                            down.push((name.clone(), Instant::now()));
                            fired.push(Event::Pressed(name.clone()));
                        }
                        (false, Some(index)) => {
                            let (_, since) = down.remove(index);
                            fired.push(Event::Released(name.clone(), since.elapsed()));
                        }
                        _ => {}
                    }
                }
                down.retain(|(n, _)| combos.iter().any(|(c, _)| c == n));
                if !fired.is_empty() {
                    state.lock().unwrap().events.extend(fired);
                    wake();
                }
            }
        });
        Hotkeys { shared, suspended }
    }

    /// Replace the watched combos (name -> "ctrl+e"); returns names whose
    /// combo could not be understood.
    pub fn apply(&self, mapping: &[(String, String)]) -> Vec<String> {
        let mut bad = vec![];
        let mut combos = vec![];
        for (name, combo) in mapping {
            if combo.trim().is_empty() {
                continue;
            }
            match parse(combo) {
                Some(keys) => combos.push((name.clone(), keys)),
                None => bad.push(name.clone()),
            }
        }
        self.shared.lock().unwrap().combos = combos;
        bad
    }

    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut self.shared.lock().unwrap().events)
    }

    /// While recording a new combo in the settings.
    pub fn set_suspended(&self, suspended: bool) {
        self.suspended.store(suspended, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        assert_eq!(super::parse("ctrl+e"), Some(vec![0x11, 0x45]));
        assert_eq!(super::parse("f8"), Some(vec![0x77]));
        assert_eq!(super::parse("hyper+q"), None);
    }
}
