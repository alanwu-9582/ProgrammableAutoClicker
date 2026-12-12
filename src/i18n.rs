//! English source strings with a Traditional Chinese table (the same table
//! the Python version used). `tr("Run all")` returns the active language.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static CHINESE: AtomicBool = AtomicBool::new(false);

fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(include_str!("zh_tw.json")).unwrap_or_default())
}

/// The translation of `text`, or `text` itself (English, or not translated).
pub fn tr(text: &str) -> String {
    if CHINESE.load(Ordering::Relaxed) {
        if let Some(found) = table().get(text) {
            return found.clone();
        }
    }
    text.to_string()
}

/// `"auto"`, `"en"` or `"zh_TW"`; returns the language now in use.
pub fn set_language(code: &str) -> &'static str {
    let chinese = match code {
        "zh_TW" => true,
        "en" => false,
        _ => system_is_chinese(),
    };
    CHINESE.store(chinese, Ordering::Relaxed);
    if chinese { "zh_TW" } else { "en" }
}

/// The regional format (e.g. zh-TW) rather than the display language: a
/// Taiwanese user on an English Windows still wants Chinese.
fn system_is_chinese() -> bool {
    let mut buffer = [0u16; 85];
    let length = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buffer) };
    let name = String::from_utf16_lossy(&buffer[..(length.max(1) - 1) as usize]);
    name.to_lowercase().starts_with("zh")
}

/// `fmt("Started %s.", &[name])`: fills `%s` / `%d` placeholders in order
/// (the Python strings use printf style, so the table stays shared).
pub fn fmt(template: &str, values: &[&dyn std::fmt::Display]) -> String {
    let text = tr(template);
    let mut out = String::with_capacity(text.len() + 16);
    let mut values = values.iter();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek() {
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(_) => {
                    // skip flags / width like %02d, %.1f
                    let mut spec = String::new();
                    while let Some(&next) = chars.peek() {
                        chars.next();
                        if next.is_ascii_alphabetic() {
                            spec.push(next);
                            break;
                        }
                        spec.push(next);
                    }
                    match values.next() {
                        Some(value) => {
                            let rendered = value.to_string();
                            if let Some(width) = spec.strip_prefix('0').and_then(|w| {
                                w.trim_end_matches(|ch: char| ch.is_ascii_alphabetic()).parse::<usize>().ok()
                            }) {
                                out.push_str(&format!("{rendered:0>width$}"));
                            } else {
                                out.push_str(&rendered);
                            }
                        }
                        None => out.push('%'),
                    }
                }
                None => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_placeholders() {
        CHINESE.store(false, Ordering::Relaxed);
        assert_eq!(fmt("%d of %s", &[&3, &"x"]), "3 of x");
        assert_eq!(fmt("%02d:%02d", &[&5, &7]), "05:07");
        assert_eq!(fmt("100%% done", &[]), "100% done");
    }
}
