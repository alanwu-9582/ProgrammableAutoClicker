//! The block registry: every block's parameters, how it reads in the
//! script view, and the families that share one tile in the library.

use crate::i18n::{fmt, tr};
use crate::model::{as_f64, value_text};
use crate::targets;
use serde_json::{Value, json};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Int,
    /// 0..1, edited with a slider, shown as %
    Percent,
    Str,
    Key,
    Choice,
    File,
    Folder,
    /// a capture target (see `targets`)
    Region,
    /// name of a function group
    Function,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    None,
    Loop,
    If,
    While,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub default: Value,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub suffix: &'static str,
    pub choices: &'static [&'static str],
    pub tip: &'static str,
    /// shown instead of the minimum (e.g. -1 -> "Forever")
    pub special: &'static str,
}

impl Param {
    fn new(name: &'static str, kind: Kind, default: Value) -> Param {
        Param { name, kind, default, min: 0.0, max: 9_999_999.0, step: 1.0, suffix: "", choices: &[], tip: "", special: "" }
    }
    fn range(mut self, min: f64, max: f64) -> Param {
        self.min = min;
        self.max = max;
        self
    }
    fn tip(mut self, tip: &'static str) -> Param {
        self.tip = tip;
        self
    }
    fn suffix(mut self, suffix: &'static str) -> Param {
        self.suffix = suffix;
        self
    }
    fn step(mut self, step: f64) -> Param {
        self.step = step;
        self
    }

    pub fn coerce(&self, value: &Value) -> Value {
        match self.kind {
            Kind::Int => as_f64(value).map(|v| json!(v.round() as i64)).unwrap_or_else(|| self.default.clone()),
            Kind::Percent => as_f64(value).map(|v| json!(v)).unwrap_or_else(|| self.default.clone()),
            Kind::Choice => {
                let text = value_text(value);
                if self.choices.contains(&text.as_str()) { json!(text) } else { self.default.clone() }
            }
            Kind::Region => targets::normalize(value),
            _ => json!(value_text(value)),
        }
    }

    pub fn render(&self, value: &Value) -> String {
        match self.kind {
            Kind::Str => {
                let text = value_text(value);
                if text.is_empty() { String::new() } else { format!("\"{text}\"") }
            }
            Kind::File | Kind::Folder => file_name(&value_text(value)),
            Kind::Percent => render_percent(as_f64(value).unwrap_or(0.0)),
            Kind::Region => targets::describe(value),
            Kind::Choice => tr(&value_text(value)),
            _ => {
                if !self.special.is_empty() && as_f64(value) == Some(self.min) {
                    tr(self.special)
                } else {
                    format!("{}{}", value_text(value), tr(self.suffix))
                }
            }
        }
    }
}

pub struct Spec {
    pub key: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub params: Vec<Param>,
    /// index pairs that together make a screen point -> the editor shows a picker
    pub points: &'static [(usize, usize)],
    pub tip: &'static str,
    pub block: Block,
    /// runs a function's body (Call function)
    pub calls: bool,
}

impl Spec {
    pub fn defaults(&self) -> Vec<Value> {
        self.params.iter().map(|p| p.default.clone()).collect()
    }

    /// Pad / trim / coerce a stored parameter list to this spec.
    pub fn normalize(&self, params: &[Value]) -> Vec<Value> {
        self.params.iter().enumerate().map(|(i, p)| p.coerce(params.get(i).unwrap_or(&p.default))).collect()
    }

    pub fn is_block(&self) -> bool {
        self.block != Block::None
    }
}

pub const BUTTONS: &[&str] = &["left", "right", "middle"];
pub const MODES: &[&str] = &["appears", "absent"];
pub const COMPARE: &[&str] = &["==", "!=", ">", ">=", "<", "<="];
pub const OPERATORS: &[&str] = &["+", "-", "×", "÷", "%"];
pub const BOOL_SET: &[&str] = &["true", "false", "toggle"];
pub const BOOL_IS: &[&str] = &["true", "false"];
pub const DEFAULT_SHOT_NAME: &str = "shot-{date}-{time}";
const KEY_TIP: &str = "A single character, or a name such as enter / f5 / space. {name} uses a variable's value.";

/// The block library, in order: each category and its blocks.
pub const LIBRARY_LAYOUT: &[(&str, &[&str])] = &[
    (
        "Control",
        &["repeat", "while_image", "while_var", "while_bool", "if_image", "if_changed", "if_var", "if_bool", "break", "stop_group", "noop"],
    ),
    ("Timing", &["wait", "wait_random", "wait_image", "wait_change"]),
    ("Mouse", &["click", "click_here", "click_match", "moveto", "move_rel", "mousedown", "mouseup", "drag", "scroll"]),
    ("Keyboard", &["press", "keydown", "keyup", "hotkey", "type"]),
    ("Variable", &["set_var", "set_bool", "calc"]),
    ("Function", &["call_func", "return"]),
    ("Output", &["log", "screenshot"]),
];

/// keys usable as an else-if condition, in menu order
pub const CONDITION_KEYS: &[&str] = &["if_image", "if_changed", "if_var", "if_bool"];

fn ms(name: &'static str, default: i64) -> Param {
    Param::new(name, Kind::Int, json!(default)).step(100.0).suffix(" ms")
}
fn coord(name: &'static str) -> Param {
    Param::new(name, Kind::Int, json!(0)).range(-32000.0, 32000.0).suffix(" px")
}
fn match_param() -> Param {
    Param::new("Match", Kind::Percent, json!(0.85))
        .range(0.3, 1.0)
        .step(0.01)
        .tip("How similar the screen must be to the image.")
}
fn change_param() -> Param {
    Param::new("Change", Kind::Percent, json!(0.02))
        .range(0.001, 1.0)
        .step(0.001)
        .tip("Share of the region that must change. Lower is more sensitive.")
}
fn choice(name: &'static str, choices: &'static [&'static str], default: &str) -> Param {
    Param { choices, ..Param::new(name, Kind::Choice, json!(default)) }
}
fn region(name: &'static str) -> Param {
    Param::new(name, Kind::Region, json!([])).tip("The whole screen, one display, one window or a region you draw.")
}
fn image() -> Param {
    Param::new("Image", Kind::File, json!(""))
}
fn var_name(default: &str) -> Param {
    Param::new("Variable", Kind::Str, json!(default)).tip("Letters, digits and _ ; shared by every group of the run.")
}
fn var_value(default: &str) -> Param {
    Param::new("Value", Kind::Str, json!(default))
        .tip("A number, \"text\" in quotes, or an expression such as count + 1, a * 2, randint(1, 6).")
}
fn button() -> Param {
    choice("Button", BUTTONS, "left")
}
fn key(default: &str) -> Param {
    Param::new("Key", Kind::Key, json!(default)).tip(KEY_TIP)
}

#[allow(clippy::too_many_arguments)]
fn spec(
    key: &'static str,
    label: &'static str,
    block: Block,
    tip: &'static str,
    params: Vec<Param>,
    points: &'static [(usize, usize)],
) -> Spec {
    let category = LIBRARY_LAYOUT.iter().find(|(_, keys)| keys.contains(&key)).map(|(c, _)| *c).unwrap_or("Control");
    Spec { key, label, category, params, points, tip, block, calls: key == "call_func" }
}

pub fn specs() -> &'static [Spec] {
    static SPECS: OnceLock<Vec<Spec>> = OnceLock::new();
    SPECS.get_or_init(|| {
        use Block::*;
        let all = vec![
            spec(
                "repeat",
                "Repeat N times",
                Loop,
                "Run the blocks inside a number of times.",
                vec![Param { special: "Forever", ..Param::new("Times", Kind::Int, json!(3)).range(-1.0, 999_999.0) }],
                &[],
            ),
            spec(
                "while_image",
                "Repeat while image",
                While,
                "Check before every pass; leave the loop as soon as the check fails.",
                vec![image(), match_param(), choice("While", MODES, "appears"), region("Search in")],
                &[],
            ),
            spec(
                "while_var",
                "Repeat while variable",
                While,
                "Check before every pass; leave the loop when the comparison is false.",
                vec![var_name("count"), choice("Compare", COMPARE, "<"), var_value("10")],
                &[],
            ),
            spec(
                "while_bool",
                "Repeat while true / false",
                While,
                "Check before every pass; leave the loop when the variable no longer matches.",
                vec![var_name("flag"), choice("Is", BOOL_IS, "true")],
                &[],
            ),
            spec(
                "if_image",
                "If image",
                If,
                "Check the screen once: run the first branch if it matches, otherwise the Else branch.",
                vec![image(), match_param(), choice("When", MODES, "appears"), region("Search in")],
                &[],
            ),
            spec(
                "if_changed",
                "If screen changed",
                If,
                "True when the region changed since this block last looked. The first check only remembers the screen.",
                vec![region("Search in"), change_param()],
                &[],
            ),
            spec(
                "if_var",
                "If variable",
                If,
                "Compare a variable with a value and run the matching branch.",
                vec![var_name("count"), choice("Compare", COMPARE, ">="), var_value("5")],
                &[],
            ),
            spec(
                "if_bool",
                "If true / false",
                If,
                "Run the first branch when the variable is true (or false).",
                vec![var_name("flag"), choice("Is", BOOL_IS, "true")],
                &[],
            ),
            spec("break", "Exit loop", None, "Leave the innermost Repeat. Outside a loop it ends this pass.", vec![], &[]),
            spec("stop_group", "Stop this group", None, "End this group immediately.", vec![], &[]),
            spec("noop", "Empty action", None, "Does nothing. Use it as a placeholder or a labelled divider (Note).", vec![], &[]),
            spec("wait", "Wait", None, "Pause for a fixed amount of time.", vec![ms("Duration", 1000)], &[]),
            spec(
                "wait_random",
                "Wait (random)",
                None,
                "Pause for a random duration - useful to look less robotic.",
                vec![ms("Minimum", 500), ms("Maximum", 1500)],
                &[],
            ),
            spec(
                "wait_image",
                "Wait for image",
                None,
                "Wait until an image shows up on screen. Timeout 0 waits forever.",
                vec![image(), ms("Timeout", 0), match_param(), region("Search in")],
                &[],
            ),
            spec(
                "wait_change",
                "Wait for screen change",
                None,
                "Block until the region changes by the set amount. Timeout 0 waits forever.",
                vec![region("Search in"), change_param(), ms("Timeout", 0)],
                &[],
            ),
            spec(
                "click",
                "Click",
                None,
                "Move to a point and click it.",
                vec![coord("X"), coord("Y"), button(), Param::new("Clicks", Kind::Int, json!(1)).range(1.0, 100.0)],
                &[(0, 1)],
            ),
            spec(
                "click_here",
                "Click (cursor)",
                None,
                "Click wherever the cursor already is.",
                vec![button(), Param::new("Clicks", Kind::Int, json!(1)).range(1.0, 100.0)],
                &[],
            ),
            spec(
                "click_match",
                "Click detected image",
                None,
                "Click the centre of whatever was detected last, plus an offset.",
                vec![coord("Offset X"), coord("Offset Y"), button()],
                &[(0, 1)],
            ),
            spec(
                "moveto",
                "Move to",
                None,
                "Move the cursor to an absolute position.",
                vec![coord("X"), coord("Y"), ms("Glide", 0)],
                &[(0, 1)],
            ),
            spec("move_rel", "Move by", None, "Move the cursor relative to where it is now.", vec![coord("dX"), coord("dY")], &[]),
            spec("mousedown", "Mouse down", None, "", vec![button()], &[]),
            spec("mouseup", "Mouse up", None, "", vec![button()], &[]),
            spec(
                "drag",
                "Drag",
                None,
                "Press at the first point, glide to the second, release.",
                vec![coord("From X"), coord("From Y"), coord("To X"), coord("To Y"), ms("Duration", 400), button()],
                &[(0, 1), (2, 3)],
            ),
            spec(
                "scroll",
                "Scroll",
                None,
                "Positive scrolls up, negative scrolls down.",
                vec![Param::new("Amount", Kind::Int, json!(3)).range(-100.0, 100.0).suffix(" notches")],
                &[],
            ),
            spec("press", "Press key", None, "Hold a key down for a while, then release it.", vec![key("a"), ms("Hold", 50)], &[]),
            spec("keydown", "Key down", None, "", vec![key("shift")], &[]),
            spec("keyup", "Key up", None, "", vec![key("shift")], &[]),
            spec(
                "hotkey",
                "Hotkey",
                None,
                "A key combination, e.g. ctrl+shift+s.",
                vec![Param::new("Combo", Kind::Key, json!("ctrl+s")).tip("e.g. ctrl+shift+s. {name} uses a variable's value.")],
                &[],
            ),
            spec("type", "Type text", None, "", vec![Param::new("Text", Kind::Str, json!(""))], &[]),
            spec(
                "set_var",
                "Set variable",
                None,
                "Store a value. Use {name} in texts (Log, Type, file names) to insert it.",
                vec![var_name("count"), var_value("0")],
                &[],
            ),
            spec(
                "set_bool",
                "Set true / false",
                None,
                "Store true or false, or flip the current value with Toggle. A variable that was never set counts as false.",
                vec![var_name("flag"), choice("Value", BOOL_SET, "true")],
                &[],
            ),
            spec(
                "calc",
                "Calculate",
                None,
                "Variable = A (+ - × ÷ %) B. A and B can be numbers, variables or expressions; count = count + 1 counts up.",
                vec![
                    var_name("count"),
                    Param::new("A", Kind::Str, json!("count")).tip("A number, a variable name or an expression."),
                    Param { tip: "+ add (also joins text), - subtract, × multiply, ÷ divide, % remainder.", ..choice("Operator", OPERATORS, "+") },
                    Param::new("B", Kind::Str, json!("1")).tip("A number, a variable name or an expression."),
                ],
                &[],
            ),
            spec(
                "call_func",
                "Call function",
                None,
                "Run a function's blocks here, then carry on. Arguments are set as variables first.",
                vec![
                    Param::new("Function", Kind::Function, json!("")),
                    Param::new("Arguments", Kind::Str, json!(""))
                        .tip("Optional, e.g. target = 3, name = \"boss\". Each one is set as a variable before the function runs."),
                ],
                &[],
            ),
            spec("return", "Return from function", None, "Leave the function right away and continue after its Call block.", vec![], &[]),
            spec(
                "log",
                "Log message",
                None,
                "Write a line into the console - handy for debugging a script.",
                vec![Param::new("Message", Kind::Str, json!(""))],
                &[],
            ),
            spec(
                "screenshot",
                "Save screenshot",
                None,
                "Save the screen (or a region) as a PNG with a time stamp.",
                vec![
                    region("Capture"),
                    Param::new("Folder", Kind::Folder, json!("")).tip("Empty saves into the screenshots folder next to the app."),
                    Param::new("File name", Kind::Str, json!(DEFAULT_SHOT_NAME)).tip(
                        "Placeholders: {date} {time} {datetime} {ms} {index} {pass} {group} {now:%Y-%m-%d}. See Help › Usage guide › Screenshots.",
                    ),
                ],
                &[],
            ),
        ];
        all
    })
}

pub fn canonical(key: &str) -> &str {
    match key {
        "moveTo" => "moveto",
        "typewrite" => "type",
        "waitms" => "wait",
        other => other,
    }
}

pub fn get_spec(key: &str) -> Option<&'static Spec> {
    let key = canonical(key);
    specs().iter().find(|s| s.key == key)
}

// ---------------------------------------------------------------------------
// families
// ---------------------------------------------------------------------------

pub struct Family {
    pub label: &'static str,
    /// (action key, short name of that variant); the first one is added
    pub members: &'static [(&'static str, &'static str)],
    pub tip: &'static str,
}

pub const FAMILIES: &[Family] = &[
    Family {
        label: "If",
        members: &[("if_image", "Image"), ("if_changed", "Screen change"), ("if_var", "Variable"), ("if_bool", "True / false")],
        tip: "Check something once and run the matching branch.",
    },
    Family {
        label: "Repeat while",
        members: &[("while_image", "Image"), ("while_var", "Variable"), ("while_bool", "True / false")],
        tip: "Repeat the blocks inside as long as a check holds.",
    },
    Family {
        label: "Wait",
        members: &[("wait", "Time"), ("wait_random", "Random"), ("wait_image", "Image"), ("wait_change", "Screen change")],
        tip: "Pause for a time, or until something shows up on screen.",
    },
    Family {
        label: "Set variable",
        members: &[("set_var", "Value"), ("set_bool", "True / false")],
        tip: "Store a value, or true / false.",
    },
    Family {
        label: "Click",
        members: &[("click", "At a point"), ("click_here", "At the cursor"), ("click_match", "On the match")],
        tip: "Click somewhere.",
    },
    Family {
        label: "Move mouse",
        members: &[("moveto", "To a point"), ("move_rel", "By an offset")],
        tip: "Move the cursor.",
    },
    Family {
        label: "Mouse button",
        members: &[("mousedown", "Down"), ("mouseup", "Up")],
        tip: "Hold a mouse button down, or let it go.",
    },
    Family {
        label: "Key",
        members: &[("press", "Press"), ("keydown", "Down"), ("keyup", "Up"), ("hotkey", "Combo")],
        tip: "Press, hold or release a key, or a key combination.",
    },
];

pub fn family_of(key: &str) -> Option<&'static Family> {
    let key = canonical(key);
    FAMILIES.iter().find(|f| f.members.iter().any(|(k, _)| *k == key))
}

/// Parameters for `new_key` that keep what the two blocks share.
pub fn convert_params(old_key: &str, params: &[Value], new_key: &str) -> Vec<Value> {
    let Some(new_spec) = get_spec(new_key) else { return params.to_vec() };
    let Some(old_spec) = get_spec(old_key) else { return new_spec.defaults() };
    let old_values = old_spec.normalize(params);
    let same_kind = |a: &Param, b: &Param| a.kind == b.kind && (a.kind != Kind::Choice || a.choices == b.choices);
    let result: Vec<Value> = new_spec
        .params
        .iter()
        .map(|param| {
            let mut index = old_spec.params.iter().position(|old| old.name == param.name && same_kind(old, param));
            if index.is_none() && !matches!(param.kind, Kind::Int | Kind::Str | Kind::Percent) {
                let olds: Vec<usize> =
                    old_spec.params.iter().enumerate().filter(|(_, o)| same_kind(o, param)).map(|(i, _)| i).collect();
                let news = new_spec.params.iter().filter(|n| same_kind(n, param)).count();
                if olds.len() == 1 && news == 1 {
                    index = Some(olds[0]);
                }
            }
            index.map(|i| old_values[i].clone()).unwrap_or_else(|| param.default.clone())
        })
        .collect();
    new_spec.normalize(&result)
}

// ---------------------------------------------------------------------------
// describing blocks
// ---------------------------------------------------------------------------

pub fn file_name(path: &str) -> String {
    path.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string()
}

pub fn render_percent(value: f64) -> String {
    let text = format!("{:.1}", value * 100.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}%")
}

fn image_label(path: &Value) -> String {
    let name = file_name(&value_text(path));
    if name.is_empty() { tr("<image>") } else { name }
}

fn symbol(op: &str) -> &str {
    match op {
        "==" => "=",
        "!=" => "≠",
        ">=" => "≥",
        "<=" => "≤",
        other => other,
    }
}

fn or_quotes(value: &Value) -> String {
    let text = value_text(value);
    if text.is_empty() { "\"\"".into() } else { text }
}

fn or_q(value: &Value) -> String {
    let text = value_text(value);
    if text.is_empty() { "?".into() } else { text }
}

fn condition_text(v: &[Value]) -> String {
    format!("{} {} {}", or_q(&v[0]), symbol(&value_text(&v[1])), or_quotes(&v[2]))
}

fn bool_text(v: &[Value]) -> String {
    let template = if value_text(&v[1]) == "true" { "%s is true" } else { "%s is false" };
    fmt(template, &[&or_q(&v[0])])
}

fn area_suffix(region: &Value) -> String {
    if targets::is_whole(region) { String::new() } else { format!("  · {}", targets::describe(region)) }
}

fn timeout_suffix(timeout: &Value) -> String {
    let t = as_f64(timeout).unwrap_or(0.0) as i64;
    if t > 0 { format!("  · {}", fmt("max %d ms", &[&t])) } else { String::new() }
}

/// Human-readable one-liner for the script view.
pub fn describe(key: &str, params: &[Value]) -> String {
    let Some(spec) = get_spec(key) else { return format!("{key}  {}", Value::Array(params.to_vec())) };
    let v = spec.normalize(params);
    let pct = |i: usize| render_percent(as_f64(&v[i]).unwrap_or(0.0));
    match spec.key {
        "repeat" => {
            let n = v[0].as_i64().unwrap_or(0);
            if n < 0 { tr("Repeat forever") } else { fmt("Repeat %d times", &[&n]) }
        }
        "if_image" => {
            let t = if value_text(&v[2]) == "appears" { "If %s appears" } else { "If %s is not on screen" };
            format!("{}  ≥{}{}", fmt(t, &[&image_label(&v[0])]), pct(1), area_suffix(&v[3]))
        }
        "while_image" => {
            let t = if value_text(&v[2]) == "appears" { "Repeat while %s is on screen" } else { "Repeat until %s appears" };
            format!("{}  ≥{}", fmt(t, &[&image_label(&v[0])]), pct(1))
        }
        "if_changed" => format!("{}  · {}", fmt("If the screen changed ≥%s", &[&pct(1)]), targets::describe(&v[0])),
        "wait_change" => format!(
            "{}  · {}{}",
            fmt("Wait for the screen to change ≥%s", &[&pct(1)]),
            targets::describe(&v[0]),
            timeout_suffix(&v[2])
        ),
        "set_var" => fmt("Set %s = %s", &[&or_q(&v[0]), &or_quotes(&v[1])]),
        "calc" => {
            let or0 = |x: &Value| {
                let t = value_text(x);
                if t.is_empty() { "0".to_string() } else { t }
            };
            format!("{} = {} {} {}", or_q(&v[0]), or0(&v[1]), value_text(&v[2]), or0(&v[3]))
        }
        "if_var" => fmt("If %s", &[&condition_text(&v)]),
        "while_var" => fmt("Repeat while %s", &[&condition_text(&v)]),
        "set_bool" => {
            let value = value_text(&v[1]);
            if value == "toggle" {
                fmt("Toggle %s", &[&or_q(&v[0])])
            } else {
                fmt("Set %s = %s", &[&or_q(&v[0]), &tr(&value)])
            }
        }
        "if_bool" => fmt("If %s", &[&bool_text(&v)]),
        "while_bool" => fmt("Repeat while %s", &[&bool_text(&v)]),
        "call_func" => {
            let name = value_text(&v[0]);
            let mut text = fmt("Call %s", &[&if name.is_empty() { tr("<function>") } else { name }]);
            let args = value_text(&v[1]);
            if !args.trim().is_empty() {
                text += &format!("  ({args})");
            }
            text
        }
        "wait_image" => format!(
            "{}  ≥{}{}{}",
            fmt("Wait for %s", &[&image_label(&v[0])]),
            pct(2),
            area_suffix(&v[3]),
            timeout_suffix(&v[1])
        ),
        "screenshot" => {
            let folder = file_name(&value_text(&v[1]));
            let name = value_text(&v[2]);
            format!(
                "{}  {}  → {}/{}",
                tr("Save screenshot"),
                targets::describe(&v[0]),
                if folder.is_empty() { "screenshots".into() } else { folder },
                if name.is_empty() { DEFAULT_SHOT_NAME.into() } else { name }
            )
        }
        _ => generic(spec, &v),
    }
}

fn generic(spec: &Spec, v: &[Value]) -> String {
    let label = tr(spec.label);
    if v.is_empty() {
        return label;
    }
    let mut consumed = vec![false; v.len()];
    let mut rendered: Vec<(String, bool)> = vec![];
    for (i, param) in spec.params.iter().enumerate() {
        if consumed[i] {
            continue;
        }
        if let Some(&(_, other)) = spec.points.iter().find(|(a, _)| *a == i) {
            consumed[i] = true;
            consumed[other] = true;
            let is_default = v[i] == param.default && v[other] == spec.params[other].default;
            rendered.push((format!("({}, {})", value_text(&v[i]), value_text(&v[other])), is_default));
            continue;
        }
        rendered.push((param.render(&v[i]), v[i] == param.default));
    }
    while rendered.len() > 1 && rendered.last().is_some_and(|r| r.1) {
        rendered.pop(); // trailing values still at their default
    }
    let text: Vec<&str> = rendered.iter().map(|r| r.0.as_str()).filter(|t| !t.is_empty()).collect();
    format!("{label}  {}", text.join("  ")).trim_end().to_string()
}

/// The condition of an if-block without the leading "If" (for Else-if rows).
pub fn describe_condition(key: &str, params: &[Value]) -> String {
    let Some(spec) = get_spec(key) else { return key.to_string() };
    let v = spec.normalize(params);
    match spec.key {
        "if_image" => {
            let t = if value_text(&v[2]) == "appears" { "%s appears" } else { "%s is not on screen" };
            let pct = render_percent(as_f64(&v[1]).unwrap_or(0.0));
            format!("{}  ≥{pct}{}", fmt(t, &[&image_label(&v[0])]), area_suffix(&v[3]))
        }
        "if_changed" => format!(
            "{}  · {}",
            fmt("the screen changed ≥%s", &[&render_percent(as_f64(&v[1]).unwrap_or(0.0))]),
            targets::describe(&v[0])
        ),
        "if_var" => condition_text(&v),
        "if_bool" => bool_text(&v),
        _ => describe(key, params),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_and_describe() {
        crate::i18n::set_language("en");
        let keys: Vec<&str> = LIBRARY_LAYOUT.iter().flat_map(|(_, k)| k.iter().copied()).collect();
        for key in &keys {
            assert!(get_spec(key).is_some(), "{key}");
        }
        assert_eq!(specs().len(), keys.len());
        assert_eq!(get_spec("waitms").unwrap().key, "wait");
        assert_eq!(describe("click", &[json!(10), json!(20)]), "Click  (10, 20)");
        assert_eq!(describe("wait", &[json!(1000)]), "Wait  1000 ms");
        assert_eq!(describe("repeat", &[json!(-1)]), "Repeat forever");
        assert_eq!(describe("if_var", &[json!("hp"), json!("<="), json!("3")]), "If hp ≤ 3");
        assert_eq!(describe("wait_image", &[json!("C:/a/coin.png")]), "Wait for coin.png  ≥85%");
        assert_eq!(render_percent(0.025), "2.5%");
        let converted = convert_params("if_image", &[json!("x.png"), json!(0.9), json!("absent"), json!([1, 2, 3, 4])], "while_image");
        assert_eq!(converted, vec![json!("x.png"), json!(0.9), json!("absent"), json!([1, 2, 3, 4])]);
        let wait = convert_params("wait_image", &[json!("@coin"), json!(500)], "if_image");
        assert_eq!(wait[0], json!("@coin"));
    }
}
