//! Line icons on a 24 grid (EndField rules: stroke 1.75, hard corners), drawn
//! with the painter instead of text glyphs. Paths use M L H V Z (upper case
//! absolute, lower case relative); `C cx cy r` is a circle; a leading `*`
//! fills the shape instead of stroking it.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

const ICONS: &[(&str, &[&str])] = &[
    ("play", &["*M7 4.5L19 12L7 19.5Z"]),
    ("play_outline", &["M7 4.5L19 12L7 19.5Z"]),
    ("pause", &["M8 5v14M16 5v14"]),
    ("stop", &["*M6 6h12v12H6Z"]),
    ("record", &["*C12 12 6"]),
    ("capture", &["M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5"]),
    ("script", &["M4 20h4L19 9l-4-4L4 16Z"]),
    ("flow", &["M4 3.5h7v5H4ZM13 15.5h7v5h-7Z", "M7.5 8.5v4h9v3"]),
    ("schedule", &["C12 12 8.5", "M12 7v5l3.5 2.5"]),
    ("loadout", &["C12 12 8.5", "M12 3.5v5M12 15.5v5M3.5 12h5M15.5 12h5"]),
    ("images", &["M3.5 4.5h17v15h-17Z", "M3.5 16l5-5l4 4l3-3l5 5", "M15 7.5h2v2h-2Z"]),
    ("console", &["M3.5 4.5h17v15h-17Z", "M7 9l3 3l-3 3M12 15h5"]),
    ("collapse", &["M3.5 4.5h17v15h-17ZM9 4.5v15", "M16 9l-3 3l3 3"]),
    ("expand", &["M3.5 4.5h17v15h-17ZM9 4.5v15", "M13 9l3 3l-3 3"]),
    ("up", &["M12 19.5V5M6 11l6-6l6 6"]),
    ("down", &["M12 4.5V19M6 13l6 6l6-6"]),
    ("indent", &["M4.5 12H19M13 6l6 6l-6 6"]),
    ("outdent", &["M19.5 12H5M11 6l-6 6l6 6"]),
    ("duplicate", &["M3.5 3.5h12v12h-12Z", "M9.5 6.5v6M6.5 9.5h6", "M19.5 8.5v11h-11"]),
    ("copy", &["M8.5 8.5h12v12h-12Z", "M15.5 8.5v-5h-12v12h5"]),
    ("paste", &["M5 5h14v16H5Z", "M9 3h6v4H9Z"]),
    ("delete", &["M4 6.5h16M9 6.5V4h6v2.5M6 6.5l1 14h10l1-14"]),
    ("left", &["M15 6l-6 6l6 6"]),
    ("right", &["M9 6l6 6l-6 6"]),
    ("fold", &["M6 9l6 6l6-6"]),
    ("branch", &["M7 4V15H18", "M14 11L18 15L14 19"]),
    ("loop", &["M5 10V7H17", "M14 4L17 7L14 10", "M19 14V17H7", "M10 14L7 17L10 20"]),
    ("mouse", &["M7.5 4H16.5V20H7.5Z", "M12 4V10"]),
    ("keyboard", &["M3 7H21V17H3Z", "M6.5 10.5H8M11.25 10.5H12.75M16 10.5H17.5M8 14H16"]),
    ("variable", &["M9 4.5H7.5V10.5L5.5 12L7.5 13.5V19.5H9", "M15 4.5H16.5V10.5L18.5 12L16.5 13.5V19.5H15", "M10.5 9.5L13.5 14.5M13.5 9.5L10.5 14.5"]),
    ("call", &["M4 12H15", "M11 8L15 12L11 16", "M19 5V19"]),
    ("exit", &["M10 5H5V19H10", "M9 12H20", "M16 8L20 12L16 16"]),
    ("stop_circle", &["C12 12 8", "M8.5 12H15.5"]),
    ("blank", &["M5 5H8.5M11 5H13M15.5 5H19V8.5M19 11V13M19 15.5V19H15.5M13 19H11M8.5 19H5V15.5M5 13V11M5 8.5V5"]),
    ("note", &["M5 5H19V19H5Z", "M8 9H16M8 12H16M8 15H13"]),
    ("layers", &["M12 4L20 8L12 12L4 8Z", "M4 12L12 16L20 12", "M4 16L12 20L20 16"]),
    ("plus", &["M12 5v14M5 12h14"]),
    ("close", &["M6 6l12 12M18 6L6 18"]),
    ("check", &["M5 12.5l4.5 4.5L19 7.5"]),
    ("search", &["M4 4h11v11H4ZM15 15l5.5 5.5"]),
    ("target", &["M12 3v6M12 15v6M3 12h6M15 12h6"]),
];

/// The icon that stands for a glyph the code used to show as text.
pub fn for_glyph(glyph: &str) -> Option<&'static str> {
    Some(match glyph.trim() {
        "↑" => "up",
        "↓" => "down",
        "→" => "indent",
        "←" => "outdent",
        "⧉" => "duplicate",
        "⎘" => "copy",
        "📋" => "paste",
        "🗑" => "delete",
        "✕" => "close",
        "＋" | "+" => "plus",
        "«" => "collapse",
        "»" => "expand",
        "✎" => "script",
        "⤵" => "flow",
        "🕒" => "schedule",
        "◎" => "loadout",
        "🖼" => "images",
        "☰" => "console",
        "▶" => "play",
        "▷" => "play_outline",
        "⏸" => "pause",
        "⏹" => "stop",
        "⏺" => "record",
        "⬚" => "capture",
        "⌖" => "target",
        "▸" => "right",
        "▾" => "fold",
        "≋" => "layers",
        _ => return None,
    })
}

/// Draw `name` filling the square `rect` (the 24 grid scales to it).
pub fn paint(painter: &Painter, rect: Rect, name: &str, color: Color32) {
    let Some((_, paths)) = ICONS.iter().find(|(n, _)| *n == name) else { return };
    let scale = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - vec2(12.0, 12.0) * scale;
    let at = |x: f32, y: f32| origin + vec2(x, y) * scale;
    let stroke = Stroke::new((1.75 * scale).max(1.2), color);
    for path in *paths {
        let (fill, path) = match path.strip_prefix('*') {
            Some(rest) => (true, rest),
            None => (false, *path),
        };
        if let Some(circle) = path.strip_prefix('C') {
            let n: Vec<f32> = circle.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            let (center, radius) = (at(n[0], n[1]), n[2] * scale);
            if fill {
                painter.circle_filled(center, radius, color);
            } else {
                painter.circle_stroke(center, radius, stroke);
            }
            continue;
        }
        for (points, closed) in parse(path) {
            let points: Vec<Pos2> = points.iter().map(|p| at(p.x, p.y)).collect();
            if fill {
                painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
            } else if closed {
                painter.add(Shape::closed_line(points, stroke));
            } else {
                painter.add(Shape::line(points, stroke));
            }
        }
    }
}

/// Sub-paths of an SVG path that only uses M L H V Z.
fn parse(path: &str) -> Vec<(Vec<Pos2>, bool)> {
    let mut tokens = vec![];
    let mut number = String::new();
    let flush = |number: &mut String, tokens: &mut Vec<Token>| {
        if !number.is_empty() {
            tokens.push(Token::Num(number.parse().unwrap_or(0.0)));
            number.clear();
        }
    };
    for c in path.chars() {
        match c {
            'M' | 'm' | 'L' | 'l' | 'H' | 'h' | 'V' | 'v' | 'Z' | 'z' => {
                flush(&mut number, &mut tokens);
                tokens.push(Token::Cmd(c));
            }
            '-' => {
                flush(&mut number, &mut tokens);
                number.push(c);
            }
            '.' if number.contains('.') => {
                flush(&mut number, &mut tokens);
                number.push(c);
            }
            ' ' | ',' => flush(&mut number, &mut tokens),
            _ => number.push(c),
        }
    }
    flush(&mut number, &mut tokens);

    let mut out: Vec<(Vec<Pos2>, bool)> = vec![];
    let mut current = vec![];
    let (mut pen, mut start) = (pos2(0.0, 0.0), pos2(0.0, 0.0));
    let mut cmd = 'M';
    let mut i = 0;
    let num = |i: &mut usize| -> f32 {
        let v = match tokens.get(*i) {
            Some(Token::Num(v)) => *v,
            _ => 0.0,
        };
        *i += 1;
        v
    };
    while i < tokens.len() {
        if let Token::Cmd(c) = tokens[i] {
            cmd = c;
            i += 1;
            if c == 'Z' || c == 'z' {
                if current.len() > 1 {
                    out.push((std::mem::take(&mut current), true));
                }
                pen = start;
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { pen } else { pos2(0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            'M' => {
                if current.len() > 1 {
                    out.push((std::mem::take(&mut current), false));
                }
                current.clear();
                let (x, y) = (num(&mut i), num(&mut i));
                pen = base + vec2(x, y);
                start = pen;
                current.push(pen);
                // further pairs after a move are lines
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let (x, y) = (num(&mut i), num(&mut i));
                pen = base + vec2(x, y);
                current.push(pen);
            }
            'H' => {
                let x = num(&mut i);
                pen = pos2(if rel { pen.x + x } else { x }, pen.y);
                current.push(pen);
            }
            'V' => {
                let y = num(&mut i);
                pen = pos2(pen.x, if rel { pen.y + y } else { y });
                current.push(pen);
            }
            _ => i += 1,
        }
    }
    if current.len() > 1 {
        out.push((current, false));
    }
    out
}

enum Token {
    Cmd(char),
    Num(f32),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paths() {
        let paths = parse("M4 4h11v11H4ZM15 15l5.5 5.5");
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].0, vec![pos2(4.0, 4.0), pos2(15.0, 4.0), pos2(15.0, 15.0), pos2(4.0, 15.0)]);
        assert!(paths[0].1);
        assert_eq!(paths[1].0, vec![pos2(15.0, 15.0), pos2(20.5, 20.5)]);
        // implicit line after a move, and ".5.5" as two numbers
        assert_eq!(parse("M1 1 2 2")[0].0, vec![pos2(1.0, 1.0), pos2(2.0, 2.0)]);
        assert_eq!(parse("M0 0l.5.5")[0].0[1], pos2(0.5, 0.5));
        assert!(ICONS.iter().all(|(_, p)| !p.is_empty()));
        // every glyph maps to a drawn icon
        for glyph in ["↑", "↓", "→", "←", "⧉", "⎘", "📋", "🗑", "✕", "＋", "«", "»", "✎", "⤵", "🕒", "◎", "🖼", "☰", "▶", "▷", "⏸", "⏹", "⏺", "⬚", "⌖"] {
            let name = for_glyph(glyph).unwrap();
            assert!(ICONS.iter().any(|(n, _)| *n == name), "{name}");
        }
    }
}
