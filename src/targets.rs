//! Capture targets: what part of the screen a block looks at, stored as one
//! JSON value:
//!
//! `[]` whole desktop · `[x, y, w, h]` · `{"monitor": 2, "device": "..."}`
//! · `{"window": "title", "process": "game.exe", "client": true}`
//!
//! `resolve` turns one into a rectangle right now; a window that is gone or
//! minimised is an error message for the console.

use crate::i18n::{fmt, tr};
use crate::model::{as_f64, value_text};
use crate::win::{self, Rect};
use serde_json::{Map, Value, json};

/// Coerce a stored value into one of the documented shapes.
pub fn normalize(value: &Value) -> Value {
    match value {
        Value::Object(map) if map.contains_key("window") => {
            let mut target = Map::new();
            target.insert("window".into(), json!(map.get("window").map(value_text).unwrap_or_default()));
            if let Some(process) = map.get("process").map(value_text).filter(|p| !p.is_empty()) {
                target.insert("process".into(), json!(process));
            }
            if map.get("client").is_some_and(|c| c.as_bool().unwrap_or(false)) {
                target.insert("client".into(), json!(true));
            }
            Value::Object(target)
        }
        Value::Object(map) if map.contains_key("monitor") => {
            let mut target = Map::new();
            let index = map.get("monitor").and_then(as_f64).unwrap_or(1.0) as i64;
            target.insert("monitor".into(), json!(index.max(1)));
            if let Some(device) = map.get("device").map(value_text).filter(|d| !d.is_empty()) {
                target.insert("device".into(), json!(device));
            }
            Value::Object(target)
        }
        Value::Array(items) if items.len() == 4 => {
            json!(items.iter().map(|v| as_f64(v).unwrap_or(0.0).round() as i64).collect::<Vec<_>>())
        }
        _ => json!([]),
    }
}

pub fn is_whole(target: &Value) -> bool {
    normalize(target).as_array().is_some_and(Vec::is_empty)
}

pub fn rect_value(rect: Rect) -> Value {
    json!([rect.0, rect.1, rect.2, rect.3])
}

/// Short label: "whole screen", "display 2", window "Notepad", coordinates.
pub fn describe(target: &Value) -> String {
    let target = normalize(target);
    match &target {
        Value::Array(items) if items.is_empty() => tr("whole screen"),
        Value::Array(items) => {
            let v: Vec<i64> = items.iter().map(|i| i.as_i64().unwrap_or(0)).collect();
            format!("{}, {}  {}×{}", v[0], v[1], v[2], v[3])
        }
        Value::Object(map) if map.contains_key("monitor") => {
            fmt("display %d", &[&map["monitor"].as_i64().unwrap_or(1)])
        }
        Value::Object(map) => {
            let mut title = value_text(&map["window"]);
            if title.chars().count() > 32 {
                title = title.chars().take(31).collect::<String>() + "…";
            }
            let text = fmt("window “%s”", &[&title]);
            if map.contains_key("client") { format!("{text} · {}", tr("content")) } else { text }
        }
        _ => tr("whole screen"),
    }
}

/// The target's rectangle now; `Ok(None)` is the whole desktop.
pub fn resolve(target: &Value) -> Result<Option<Rect>, String> {
    let target = normalize(target);
    let rect = match &target {
        Value::Array(items) if items.is_empty() => return Ok(None),
        Value::Array(items) => {
            let v: Vec<i32> = items.iter().map(|i| i.as_i64().unwrap_or(0) as i32).collect();
            (v[0], v[1], v[2], v[3])
        }
        Value::Object(map) if map.contains_key("monitor") => {
            let index = map["monitor"].as_i64().unwrap_or(1) as usize;
            let device = map.get("device").map(value_text).unwrap_or_default();
            let displays = win::monitors();
            displays
                .iter()
                .find(|m| !device.is_empty() && m.device == device)
                .or_else(|| displays.iter().find(|m| m.index == index))
                .map(|m| m.rect)
                .ok_or_else(|| fmt("Display %d is not connected.", &[&index]))?
        }
        Value::Object(map) => {
            let title = value_text(&map["window"]);
            let process = map.get("process").map(value_text).unwrap_or_default();
            let info = win::find_window(&title, &process).ok_or_else(|| fmt("Window “%s” was not found.", &[&title]))?;
            if info.minimized {
                return Err(fmt("Window “%s” is minimised.", &[&title]));
            }
            win::window_rect(info.hwnd, map.contains_key("client"))
        }
        _ => return Ok(None),
    };
    win::clip(rect).map(Some).ok_or_else(|| tr("The capture area is off screen."))
}

/// Capture a target: the picture and its top-left corner on the desktop.
pub fn capture(target: &Value) -> Result<(image::RgbImage, i32, i32), String> {
    let rect = resolve(target)?.unwrap_or_else(win::virtual_rect);
    let image = win::grab(rect).ok_or_else(|| tr("The capture area is off screen."))?;
    Ok((image, rect.0, rect.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        assert_eq!(normalize(&json!([1.4, 2, 3, 4])), json!([1, 2, 3, 4]));
        assert_eq!(normalize(&json!([1, 2])), json!([]));
        assert_eq!(normalize(&json!({"monitor": 0})), json!({"monitor": 1}));
        assert_eq!(normalize(&json!({"window": "x", "client": false})), json!({"window": "x"}));
        assert!(resolve(&json!([])).unwrap().is_none());
        assert_eq!(resolve(&json!([0, 0, 10, 10])).unwrap(), Some((0, 0, 10, 10)));
        assert!(resolve(&json!({"window": "no such window 9f3e"})).is_err());
    }
}
