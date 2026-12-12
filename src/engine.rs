//! Running scripts: one thread per group, coordinated by `Engine`.
//!
//! Each runner owns a snapshot of its group, so editing the script while it
//! runs never disturbs a running loop. Stop and pause are flags checked
//! between blocks and inside every wait, so a runner reacts within ~30 ms.

use crate::actions::{Block, Spec, get_spec, render_percent};
use crate::i18n::{fmt, tr};
use crate::model::{Action, Group, ImageObject, as_f64, value_text};
use crate::variables::{self, Store, Val};
use crate::vision::{ChangeDetector, Match, Matcher};
use crate::{paths, targets, win};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Debug,
    Success,
    Warn,
    Error,
    Match,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub time: String,
    pub group: String,
    pub message: String,
    pub level: Level,
}

pub type Logs = Arc<Mutex<Vec<LogLine>>>;

pub fn push_log(logs: &Logs, group: &str, message: impl Into<String>, level: Level) {
    let line =
        LogLine { time: chrono::Local::now().format("%H:%M:%S").to_string(), group: group.into(), message: message.into(), level };
    logs.lock().unwrap().push(line);
}

#[derive(Clone, Debug)]
pub struct RunSettings {
    pub failsafe: bool,
    pub poll_interval: u64,
    pub grayscale: bool,
    pub multi_scale: bool,
    pub stop_on_error: bool,
}

impl Default for RunSettings {
    fn default() -> Self {
        RunSettings { failsafe: true, poll_interval: 250, grayscale: true, multi_scale: false, stop_on_error: false }
    }
}

/// Functions and image objects a run may use (copies taken at start).
#[derive(Clone, Default)]
pub struct Library {
    pub functions: HashMap<String, Group>,
    pub images: HashMap<String, ImageObject>,
}

impl Library {
    pub fn of(project: &crate::model::Project) -> Library {
        Library {
            functions: project.groups.iter().filter(|g| g.is_function).map(|g| (g.name.clone(), g.clone())).collect(),
            images: project.images.iter().cloned().collect(),
        }
    }
}

/// `@name` -> the object's file and search area (the object's area wins
/// when it has one); anything else unchanged.
pub fn resolve_image(path: &str, region: &Value, images: &HashMap<String, ImageObject>) -> (String, Value) {
    let Some(name) = path.strip_prefix('@') else { return (path.to_string(), region.clone()) };
    match images.get(name) {
        None => (String::new(), region.clone()),
        Some(item) => {
            let area = if targets::is_whole(&item.region) { region.clone() } else { item.region.clone() };
            (item.path.clone(), area)
        }
    }
}

// ---------------------------------------------------------------------------
// interpreter
// ---------------------------------------------------------------------------

/// Why a run of blocks stopped early.
enum Signal {
    Break,
    Return,
    StopGroup,
    Abort,
    Failsafe,
    Error(String),
}

impl From<String> for Signal {
    fn from(message: String) -> Self {
        Signal::Error(message)
    }
}

/// What a block's executor returns.
enum Out {
    Unit,
    Bool(bool),
    Count(i64),
    Call(String),
}

type Res = Result<Out, Signal>;

pub struct Control {
    pub stop: AtomicBool,
    pub paused: Arc<AtomicBool>,
}

impl Status {
    /// What is left of the wait in progress, as "3.4 s".
    pub fn wait_left(&self) -> Option<String> {
        let left = self.wait_until?.checked_duration_since(Instant::now())?;
        Some(format!("{:.1} s", left.as_secs_f32()))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub state: &'static str,
    pub iterations: u64,
    pub matches: u64,
    /// path of the running block ("" between passes)
    pub current_path: String,
    pub node_counts: HashMap<String, u64>,
    pub started: Option<Instant>,
    /// when the wait in progress ends (a wait block, a timeout, the pause between passes)
    pub wait_until: Option<Instant>,
    /// the functions being run, outermost first (the flow page follows the last)
    pub calls: Vec<String>,
}

struct Ctx {
    group: String,
    control: Arc<Control>,
    status: Arc<Mutex<Status>>,
    logs: Logs,
    settings: RunSettings,
    variables: Arc<Store>,
    library: Library,
    depth: usize,
    iteration: u64,
    last_match: Option<Match>,
    matchers: HashMap<String, Matcher>,
    /// per-block state, keyed by the block's address in the snapshot
    detectors: HashMap<usize, ChangeDetector>,
    shot_index: HashMap<usize, u64>,
    reported: HashMap<String, String>,
    stop_reason: &'static str,
}

const MAX_DEPTH: usize = 64;

impl Ctx {
    fn stopped(&self) -> bool {
        self.control.stop.load(Ordering::Relaxed)
    }

    fn log(&self, message: impl Into<String>, level: Level) {
        push_log(&self.logs, &self.group, message, level);
    }

    /// Interruptible sleep; `false` when a stop was requested.
    fn sleep(&self, ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            if self.stopped() {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(30)));
        }
    }

    fn wait_if_paused(&self) {
        while self.control.paused.load(Ordering::Relaxed) && !self.stopped() {
            self.set_state("paused");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn set_state(&self, state: &'static str) {
        self.status.lock().unwrap().state = state;
    }

    /// Sleep `ms`, telling the status when it ends (for the countdown).
    fn wait_for(&self, ms: u64) -> bool {
        self.status.lock().unwrap().wait_until = Some(Instant::now() + Duration::from_millis(ms));
        let done = self.sleep(ms);
        self.status.lock().unwrap().wait_until = None;
        done
    }

    fn enter(&self, path: &str) {
        let mut status = self.status.lock().unwrap();
        status.wait_until = None;
        status.current_path = path.to_string();
        *status.node_counts.entry(path.to_string()).or_default() += 1;
    }

    fn checkpoint(&self) -> Result<(), Signal> {
        if self.stopped() {
            return Err(Signal::Abort);
        }
        if self.control.paused.load(Ordering::Relaxed) {
            self.wait_if_paused();
            self.set_state("running");
        }
        if self.stopped() { Err(Signal::Abort) } else { Ok(()) }
    }

    /// pyautogui-style fail-safe: the cursor in a corner of the primary display.
    fn failsafe(&self) -> Result<(), Signal> {
        if !self.settings.failsafe {
            return Ok(());
        }
        let (x, y) = win::cursor();
        let monitors = win::monitors();
        let (px, py, pw, ph) = monitors.first().map(|m| m.rect).unwrap_or((0, 0, 1, 1));
        let corner = (x == px || x == px + pw - 1) && (y == py || y == py + ph - 1);
        if corner { Err(Signal::Failsafe) } else { Ok(()) }
    }

    fn expand_key(&self, key: &str) -> Result<String, Signal> {
        let text = variables::expand(key, &self.variables).trim().to_string();
        if text.contains('{') {
            return Err(Signal::Error(fmt("Key “%s” uses a variable that is not set.", &[&key])));
        }
        Ok(text)
    }

    fn matcher(&mut self, path: &str, threshold: f64, region: &Value) -> &mut Matcher {
        let (path, region) = resolve_image(path, region, &self.library.images);
        let key = format!("{path}|{threshold:.4}|{region}");
        let settings = &self.settings;
        self.matchers
            .entry(key)
            .or_insert_with(|| Matcher::new(&path, threshold as f32, &region, settings.grayscale, settings.multi_scale))
    }

    /// Report a message once per key until it changes.
    fn once(&mut self, key: &str, message: &str, level: Level) {
        if self.reported.get(key).map(String::as_str) != Some(message) {
            self.reported.insert(key.to_string(), message.to_string());
            if !message.is_empty() {
                self.log(message, level);
            }
        }
    }

    fn image_visible(&mut self, path: &str, threshold: f64, region: &Value) -> Option<bool> {
        let key = format!("{path}|{threshold}|{region}");
        let matcher = self.matcher(path, threshold, region);
        if !matcher.ready() {
            let error = matcher.error.clone().unwrap_or_else(|| tr("Detect source unavailable."));
            self.once(&format!("ready|{key}"), &error, Level::Error);
            return None;
        }
        let found = matcher.find();
        let area = matcher.area_error.clone();
        self.once(&format!("area|{key}"), &area, Level::Warn);
        if let Some(hit) = found {
            self.last_match = Some(hit);
            return Some(true);
        }
        Some(false)
    }

    fn var_name(&self, name: &Value) -> Result<String, Signal> {
        let name = value_text(name).trim().to_string();
        if !variables::valid_name(&name) {
            return Err(Signal::Error(fmt("“%s” is not a valid variable name.", &[&name])));
        }
        Ok(name)
    }

    fn eval(&self, source: &Value) -> Result<Val, Signal> {
        variables::evaluate(&value_text(source), &self.variables).map_err(|e| Signal::Error(e.0))
    }
}

fn int(v: &Value) -> i64 {
    as_f64(v).unwrap_or(0.0) as i64
}

fn ms(v: &Value) -> u64 {
    int(v).max(0) as u64
}

/// Run one block's own work (not its children).
fn execute(ctx: &mut Ctx, spec: &Spec, action: &Action) -> Res {
    let v = spec.normalize(&action.params);
    let id = action as *const Action as usize;
    let text = |i: usize| value_text(&v[i]);
    match spec.key {
        "wait" => {
            ctx.wait_for(ms(&v[0]));
        }
        "wait_random" => {
            let (a, b) = (ms(&v[0]), ms(&v[1]));
            ctx.wait_for(rand::random_range(a.min(b)..=a.max(b)));
        }
        "click" => {
            ctx.failsafe()?;
            win::move_to(int(&v[0]) as i32, int(&v[1]) as i32);
            std::thread::sleep(Duration::from_millis(20));
            win::click(&text(2), int(&v[3]) as u32, 40);
        }
        "click_here" => {
            ctx.failsafe()?;
            win::click(&text(0), int(&v[1]) as u32, 40);
        }
        "click_match" => {
            ctx.failsafe()?;
            let Some(hit) = ctx.last_match else {
                ctx.log(tr("click_match skipped: nothing was detected yet."), Level::Warn);
                return Ok(Out::Unit);
            };
            let (cx, cy) = hit.center();
            win::move_to(cx + int(&v[0]) as i32, cy + int(&v[1]) as i32);
            std::thread::sleep(Duration::from_millis(20));
            win::click(&text(2), 1, 40);
        }
        "moveto" => {
            ctx.failsafe()?;
            let control = ctx.control.clone();
            win::glide(int(&v[0]) as i32, int(&v[1]) as i32, ms(&v[2]), &|| control.stop.load(Ordering::Relaxed));
        }
        "move_rel" => {
            ctx.failsafe()?;
            let (x, y) = win::cursor();
            win::move_to(x + int(&v[0]) as i32, y + int(&v[1]) as i32);
        }
        "drag" => {
            ctx.failsafe()?;
            let control = ctx.control.clone();
            let stop = || control.stop.load(Ordering::Relaxed);
            win::move_to(int(&v[0]) as i32, int(&v[1]) as i32);
            std::thread::sleep(Duration::from_millis(50));
            win::mouse_down(&text(5));
            std::thread::sleep(Duration::from_millis(50));
            win::glide(int(&v[2]) as i32, int(&v[3]) as i32, ms(&v[4]).max(120), &stop);
            std::thread::sleep(Duration::from_millis(50));
            win::mouse_up(&text(5));
        }
        "mousedown" => {
            ctx.failsafe()?;
            win::mouse_down(&text(0));
        }
        "mouseup" => win::mouse_up(&text(0)),
        "scroll" => {
            ctx.failsafe()?;
            win::scroll(int(&v[0]) as i32);
        }
        "press" => {
            ctx.failsafe()?;
            let key = ctx.expand_key(&text(0))?;
            if !key.is_empty() {
                win::key_down(&key)?;
                ctx.sleep(ms(&v[1]));
                win::key_up(&key)?;
            }
        }
        "keydown" => {
            ctx.failsafe()?;
            let key = ctx.expand_key(&text(0))?;
            if !key.is_empty() {
                win::key_down(&key)?;
            }
        }
        "keyup" => {
            let key = ctx.expand_key(&text(0))?;
            if !key.is_empty() {
                win::key_up(&key)?;
            }
        }
        "hotkey" => {
            ctx.failsafe()?;
            let keys = win::split_hotkey(&ctx.expand_key(&text(0))?);
            for key in &keys {
                if win::vk(key).is_none() {
                    return Err(Signal::Error(fmt("Unknown key: %s", &[key])));
                }
            }
            for key in &keys {
                win::key_down(key)?;
                std::thread::sleep(Duration::from_millis(10));
            }
            for key in keys.iter().rev() {
                win::key_up(key)?;
            }
        }
        "type" => {
            ctx.failsafe()?;
            let message = variables::expand(&text(0), &ctx.variables);
            let control = ctx.control.clone();
            win::type_text(&message, &|| control.stop.load(Ordering::Relaxed));
        }
        "log" => ctx.log(variables::expand(&text(0), &ctx.variables), Level::Info),
        "wait_image" => {
            let (path, timeout, threshold) = (text(0), ms(&v[1]), as_f64(&v[2]).unwrap_or(0.85));
            let poll = ctx.settings.poll_interval.max(30);
            let deadline = (timeout > 0).then(|| Instant::now() + Duration::from_millis(timeout));
            // the countdown shows the timeout; the next block clears it
            ctx.status.lock().unwrap().wait_until = deadline;
            let matcher = ctx.matcher(&path, threshold, &v[3]);
            if !matcher.ready() {
                let error = matcher.error.clone().unwrap_or_else(|| "template unavailable".into());
                ctx.log(format!("wait_image: {error}"), Level::Error);
                return Ok(Out::Unit);
            }
            let mut reported = String::new();
            while !ctx.stopped() {
                let matcher = ctx.matcher(&path, threshold, &v[3]);
                let found = matcher.find();
                let area = matcher.area_error.clone();
                if let Some(hit) = found {
                    ctx.last_match = Some(hit);
                    ctx.status.lock().unwrap().matches += 1;
                    let (cx, cy) = hit.center();
                    ctx.log(
                        fmt("Detected at %d,%d (%.0f%%).", &[&cx, &cy, &format!("{:.0}", hit.confidence * 100.0)]),
                        Level::Match,
                    );
                    return Ok(Out::Unit);
                }
                if !area.is_empty() && area != reported {
                    ctx.log(&area, Level::Warn);
                    reported = area;
                }
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    ctx.log(fmt("wait_image timed out after %d ms.", &[&timeout]), Level::Warn);
                    return Ok(Out::Unit);
                }
                ctx.sleep(poll);
            }
        }
        "wait_change" => {
            let timeout = ms(&v[2]);
            let mut detector = ChangeDetector::new(&v[0], as_f64(&v[1]).unwrap_or(0.02) as f32);
            detector.reset();
            if let Some(problem) = detector.take_error() {
                ctx.log(fmt("wait_change: %s", &[&problem]), Level::Warn);
            }
            let deadline = (timeout > 0).then(|| Instant::now() + Duration::from_millis(timeout));
            ctx.status.lock().unwrap().wait_until = deadline;
            let poll = (ctx.settings.poll_interval / 2).max(50);
            while !ctx.stopped() {
                if detector.changed() {
                    ctx.status.lock().unwrap().matches += 1;
                    ctx.log(fmt("Screen changed by %s.", &[&render_percent(detector.last_amount as f64)]), Level::Match);
                    return Ok(Out::Unit);
                }
                if let Some(problem) = detector.take_error() {
                    ctx.log(problem, Level::Warn);
                }
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    ctx.log(fmt("wait_change timed out after %d ms.", &[&timeout]), Level::Warn);
                    return Ok(Out::Unit);
                }
                ctx.sleep(poll);
            }
        }
        "if_changed" => {
            // the first check only remembers the screen; a hit re-takes it
            let Some(detector) = ctx.detectors.get_mut(&id) else {
                let mut detector = ChangeDetector::new(&v[0], as_f64(&v[1]).unwrap_or(0.02) as f32);
                detector.reset();
                let problem = detector.take_error();
                ctx.detectors.insert(id, detector);
                if let Some(problem) = problem {
                    ctx.log(problem, Level::Warn);
                }
                return Ok(Out::Bool(false));
            };
            let changed = detector.changed();
            let problem = detector.take_error();
            let amount = detector.last_amount;
            if changed {
                detector.reset();
            }
            if let Some(problem) = problem {
                ctx.log(problem, Level::Warn);
            }
            if changed {
                ctx.log(fmt("Screen changed by %s.", &[&render_percent(amount as f64)]), Level::Match);
            }
            return Ok(Out::Bool(changed));
        }
        "if_image" | "while_image" => {
            let visible = ctx.image_visible(&text(0), as_f64(&v[1]).unwrap_or(0.85), &v[3]);
            return Ok(Out::Bool(match visible {
                None => false,
                Some(seen) => seen == (text(2) == "appears"),
            }));
        }
        "repeat" => return Ok(Out::Count(int(&v[0]))),
        "break" => return Err(Signal::Break),
        "stop_group" => return Err(Signal::StopGroup),
        "return" => return Err(Signal::Return),
        "noop" => {}
        "set_var" => {
            let name = ctx.var_name(&v[0])?;
            let value = ctx.eval(&v[1])?;
            ctx.log(format!("{name} = {}", variables::display(&value)), Level::Debug);
            ctx.variables.set(&name, value);
        }
        "calc" => {
            let name = ctx.var_name(&v[0])?;
            let value = {
                let mut values = ctx.variables.lock(); // read and write as one step
                let a = variables::evaluate_in(&text(1), &values).map_err(|e| Signal::Error(e.0))?;
                let b = variables::evaluate_in(&text(3), &values).map_err(|e| Signal::Error(e.0))?;
                let value = variables::calculate(a, &text(2), b).map_err(|e| Signal::Error(e.0))?;
                values.insert(name.clone(), value.clone());
                value
            };
            ctx.log(format!("{name} = {}", variables::display(&value)), Level::Debug);
        }
        "if_var" | "while_var" => {
            let name = ctx.var_name(&v[0])?;
            let current = ctx.variables.get(&name).unwrap_or(Val::Int(0));
            let other = ctx.eval(&v[2])?;
            return Ok(Out::Bool(variables::compare(&current, &text(1), &other)));
        }
        "set_bool" => {
            let name = ctx.var_name(&v[0])?;
            let result = if text(1) == "toggle" {
                ctx.variables.toggle(&name)
            } else {
                let value = text(1) == "true";
                ctx.variables.set(&name, Val::Bool(value));
                value
            };
            ctx.log(format!("{name} = {result}"), Level::Debug);
        }
        "if_bool" | "while_bool" => {
            let name = ctx.var_name(&v[0])?;
            let value = ctx.variables.get(&name).map(|v| variables::truthy(&v)).unwrap_or(false);
            return Ok(Out::Bool(value == (text(1) == "true")));
        }
        "call_func" => {
            let name = text(0).trim().to_string();
            if name.is_empty() {
                return Err(Signal::Error(tr("Choose a function to call.")));
            }
            if !ctx.library.functions.contains_key(&name) {
                return Err(Signal::Error(fmt("There is no function called “%s”.", &[&name])));
            }
            for (variable, value) in variables::assignments(&text(1), &ctx.variables).map_err(|e| Signal::Error(e.0))? {
                ctx.variables.set(&variable, value);
            }
            return Ok(Out::Call(name));
        }
        "screenshot" => {
            let rect = match targets::resolve(&v[0]) {
                Ok(rect) => rect.unwrap_or_else(win::virtual_rect),
                Err(problem) => {
                    ctx.log(fmt("Screenshot skipped: %s", &[&problem]), Level::Warn);
                    return Ok(Out::Unit);
                }
            };
            let folder = text(1);
            let folder = if folder.is_empty() { paths::screenshots() } else { folder.into() };
            std::fs::create_dir_all(&folder).map_err(|e| Signal::Error(e.to_string()))?;
            let image = win::grab(rect).ok_or_else(|| Signal::Error(tr("The capture area is off screen.")))?;
            let index = {
                let slot = ctx.shot_index.entry(id).or_default();
                *slot += 1;
                *slot
            };
            let name = format_filename(&text(2), index, &ctx.group, ctx.iteration, &ctx.variables.snapshot());
            let stem = name.trim_end_matches(".png").to_string();
            let mut path = folder.join(&name);
            let mut counter = 2;
            while path.exists() {
                path = folder.join(format!("{stem}-{counter}.png")); // never overwrite an earlier shot
                counter += 1;
            }
            image.save(&path).map_err(|e| Signal::Error(e.to_string()))?;
            ctx.log(fmt("Screenshot saved: %s", &[&path.display()]), Level::Success);
        }
        other => return Err(Signal::Error(format!("Unknown action '{other}'"))),
    }
    Ok(Out::Unit)
}

/// Expand a screenshot name template into a safe `.png` file name.
pub fn format_filename(template: &str, index: u64, group: &str, pass: u64, variables: &HashMap<String, Val>) -> String {
    let now = chrono::Local::now();
    let mut template = template.trim().to_string();
    if template.is_empty() {
        template = crate::actions::DEFAULT_SHOT_NAME.into();
    }
    if template.to_lowercase().ends_with(".png") {
        template.truncate(template.len() - 4);
    }
    if !template.contains('{') {
        template += "-{date}-{time}-{ms}";
    }
    let mut out = String::new();
    let mut rest = template.as_str();
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let field = &rest[open + 1..open + close];
        let (name, spec) = field.split_once(':').unwrap_or((field, ""));
        let number = |n: u64| -> String {
            // {index:03} -> zero padded
            match spec.trim_start_matches('0').parse::<usize>() {
                Ok(width) if spec.starts_with('0') => format!("{n:0width$}"),
                Ok(width) => format!("{n:width$}"),
                Err(_) => n.to_string(),
            }
        };
        let value = match name {
            "date" => now.format("%Y%m%d").to_string(),
            "time" => now.format("%H%M%S").to_string(),
            "datetime" => now.format("%Y%m%d-%H%M%S").to_string(),
            "ms" => format!("{:03}", now.timestamp_subsec_millis()),
            "index" => number(index),
            "pass" => number(pass),
            "group" => if group.is_empty() { "group".into() } else { group.to_string() },
            "now" => {
                let mut text = String::new();
                use std::fmt::Write;
                if write!(text, "{}", now.format(if spec.is_empty() { "%Y-%m-%d %H:%M:%S" } else { spec })).is_err() {
                    text = field.to_string();
                }
                text
            }
            _ => match variables.get(name) {
                Some(value) => variables::text(value),
                None => format!("{{{field}}}"),
            },
        };
        out.push_str(&value);
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    let name: String =
        out.chars().map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    let name = name.trim_matches(|c| c == ' ' || c == '.');
    let name: String = name.chars().take(150).collect();
    format!("{}.png", if name.is_empty() { "shot" } else { &name })
}

struct Interpreter<'a> {
    ctx: &'a mut Ctx,
}

impl Interpreter<'_> {
    /// Run a list; `false` means the run must end (stop, fail-safe, Stop block).
    fn run(&mut self, actions: &[Action], prefix: &str) -> bool {
        match self.run_list(actions, prefix) {
            Ok(()) | Err(Signal::Break) | Err(Signal::Return) => !self.ctx.stopped(),
            Err(Signal::StopGroup) => {
                self.ctx.stop_reason = "stop_group";
                false
            }
            Err(_) => false,
        }
    }

    fn run_list(&mut self, actions: &[Action], prefix: &str) -> Result<(), Signal> {
        for (index, action) in actions.iter().enumerate() {
            self.ctx.checkpoint()?;
            if action.enabled {
                self.run_one(action, &format!("{prefix}{index}"))?;
            }
        }
        Ok(())
    }

    /// Execute, turning ordinary errors into a console line.
    fn call(&mut self, spec: &Spec, action: &Action) -> Result<Option<Out>, Signal> {
        match execute(self.ctx, spec, action) {
            Ok(out) => {
                if self.ctx.stopped() {
                    return Err(Signal::Abort);
                }
                self.ctx.log(crate::actions::describe(&action.key, &action.params), Level::Debug);
                Ok(Some(out))
            }
            Err(Signal::Failsafe) => {
                self.ctx.stop_reason = "failsafe";
                self.ctx.log(tr("Fail-safe triggered - aborting."), Level::Error);
                Err(Signal::Abort)
            }
            Err(Signal::Error(message)) => {
                self.ctx.log(format!("{}: {message}", action.key), Level::Error);
                if self.ctx.settings.stop_on_error { Err(Signal::Abort) } else { Ok(None) }
            }
            Err(other) => Err(other),
        }
    }

    fn truth(&mut self, spec: &Spec, action: &Action) -> Result<bool, Signal> {
        Ok(matches!(self.call(spec, action)?, Some(Out::Bool(true))))
    }

    fn run_one(&mut self, action: &Action, path: &str) -> Result<(), Signal> {
        self.ctx.enter(path);
        let Some(spec) = get_spec(&action.key) else {
            self.ctx.log(format!("Unknown action '{}'", action.key), Level::Error);
            return if self.ctx.settings.stop_on_error { Err(Signal::Abort) } else { Ok(()) };
        };
        match spec.block {
            Block::If => {
                if self.truth(spec, action)? {
                    return self.run_list(&action.children, &format!("{path}/c/"));
                }
                for (index, branch) in action.elifs.iter().enumerate() {
                    let Some(branch_spec) = get_spec(&branch.key) else { continue };
                    if !branch.enabled {
                        continue;
                    }
                    let branch_path = format!("{path}/b{index}");
                    self.ctx.checkpoint()?;
                    self.ctx.enter(&branch_path);
                    if self.truth(branch_spec, branch)? {
                        return self.run_list(&branch.children, &format!("{branch_path}/"));
                    }
                }
                if action.has_else {
                    self.run_list(&action.else_children, &format!("{path}/e/"))?;
                }
                Ok(())
            }
            Block::Loop => {
                let count = match self.call(spec, action)? {
                    Some(Out::Count(n)) => n,
                    _ => -1,
                };
                self.repeat(action, path, &mut |_, index| Ok(count < 0 || index < count))
            }
            Block::While => self.repeat(action, path, &mut |me, _| me.truth(spec, action)),
            Block::None if spec.calls => self.call_function(spec, action, path),
            Block::None => self.call(spec, action).map(|_| ()),
        }
    }

    fn call_function(&mut self, spec: &Spec, action: &Action, path: &str) -> Result<(), Signal> {
        let Some(Out::Call(name)) = self.call(spec, action)? else { return Ok(()) };
        let Some(function) = self.ctx.library.functions.get(&name).cloned() else { return Ok(()) };
        if self.ctx.depth >= MAX_DEPTH {
            self.ctx.log(fmt("Functions are nested more than %d deep.", &[&MAX_DEPTH]), Level::Error);
            return Err(Signal::Abort);
        }
        self.ctx.depth += 1;
        self.ctx.status.lock().unwrap().calls.push(name.clone());
        // inner paths get their own prefix so they never light up a block of the caller
        let result = self.run_list(&function.actions, &format!("{path}/f/"));
        self.ctx.status.lock().unwrap().calls.pop();
        self.ctx.depth -= 1;
        match result {
            Err(Signal::Return) | Err(Signal::Break) => Ok(()),
            other => other,
        }
    }

    fn repeat(
        &mut self,
        action: &Action,
        path: &str,
        keep_going: &mut dyn FnMut(&mut Self, i64) -> Result<bool, Signal>,
    ) -> Result<(), Signal> {
        let has_body = action.children.iter().any(|c| c.enabled);
        let mut index = 0;
        loop {
            self.ctx.checkpoint()?;
            if !keep_going(self, index)? {
                return Ok(());
            }
            match self.run_list(&action.children, &format!("{path}/c/")) {
                Err(Signal::Break) => return Ok(()),
                other => other?,
            }
            index += 1;
            self.ctx.enter(path); // back at the loop head
            if !has_body && !self.ctx.sleep(30) {
                // an empty loop would spin a CPU core flat out
                return Err(Signal::Abort);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// runners
// ---------------------------------------------------------------------------

struct Runner {
    control: Arc<Control>,
    status: Arc<Mutex<Status>>,
    thread: JoinHandle<()>,
}

fn run_group(mut ctx: Ctx, group: Group) {
    let name = group.name.clone();
    if !group.runnable() {
        ctx.log(tr("Group has no enabled actions."), Level::Error);
        ctx.set_state("done");
        return;
    }
    ctx.set_state("running");
    ctx.log(fmt("Started (%s).", &[&group.summary()]), Level::Success);
    let infinite = group.repeat < 0;
    let interval = group.interval.max(0) as u64;
    let mut iterations = 0u64;
    let mut ended_by_block = false;
    let mut started = true;
    if group.has_init && !group.init_actions.is_empty() {
        // Initialize: once, before the first pass
        started = Interpreter { ctx: &mut ctx }.run(&group.init_actions, "i/");
        ctx.status.lock().unwrap().current_path.clear();
        ended_by_block = !started && ctx.stop_reason == "stop_group";
    }
    while started && !ctx.stopped() && (infinite || iterations < group.repeat as u64) {
        ctx.wait_if_paused();
        if ctx.stopped() {
            break;
        }
        ctx.set_state("running");
        ctx.iteration = iterations + 1;
        let finished = Interpreter { ctx: &mut ctx }.run(&group.actions, "");
        ctx.status.lock().unwrap().current_path.clear();
        if !finished {
            ended_by_block = ctx.stop_reason == "stop_group";
            break;
        }
        iterations += 1;
        ctx.status.lock().unwrap().iterations = iterations;
        if infinite || iterations < group.repeat as u64 {
            ctx.set_state("waiting");
            if !ctx.wait_for(interval) {
                break;
            }
        }
    }
    if ended_by_block {
        iterations += 1;
        ctx.status.lock().unwrap().iterations = iterations;
    }
    let stopped = ctx.stopped();
    ctx.set_state("done");
    if ended_by_block {
        ctx.log(fmt("Stopped by a Stop block after %d iteration(s).", &[&iterations]), Level::Warn);
    } else if stopped {
        ctx.log(fmt("Stopped after %d iteration(s).", &[&iterations]), Level::Warn);
    } else {
        ctx.log(fmt("Finished %d iteration(s).", &[&iterations]), Level::Success);
    }
    let _ = name;
}

/// Owns the running group threads.
pub struct Engine {
    runners: HashMap<String, Runner>,
    paused: Arc<AtomicBool>,
    pub variables: Arc<Store>,
    pub logs: Logs,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            runners: HashMap::new(),
            paused: Arc::new(AtomicBool::new(false)),
            variables: Arc::new(Store::default()),
            logs: Arc::new(Mutex::new(vec![])),
        }
    }

    pub fn running(&self) -> bool {
        !self.runners.is_empty()
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn runner_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.runners.keys().cloned().collect();
        names.sort();
        names
    }

    pub fn status(&self, name: &str) -> Option<Status> {
        self.runners.get(name).map(|r| r.status.lock().unwrap().clone())
    }

    /// Start every group given; returns how many actually started. `force`
    /// runs groups even when their checkbox is off.
    pub fn start(&mut self, groups: &[Group], force: bool, library: &Library, settings: &RunSettings) -> usize {
        let runnable: Vec<&Group> = groups
            .iter()
            .filter(|g| (force || g.enabled) && !g.is_function && !self.runners.contains_key(&g.name))
            .collect();
        if runnable.is_empty() {
            return 0;
        }
        if self.runners.is_empty() {
            self.variables.clear();
        }
        self.paused.store(false, Ordering::Relaxed);
        for group in &runnable {
            let control = Arc::new(Control { stop: AtomicBool::new(false), paused: self.paused.clone() });
            let status = Arc::new(Mutex::new(Status { state: "running", started: Some(Instant::now()), ..Default::default() }));
            let ctx = Ctx {
                group: group.name.clone(),
                control: control.clone(),
                status: status.clone(),
                logs: self.logs.clone(),
                settings: settings.clone(),
                variables: self.variables.clone(),
                library: library.clone(),
                depth: 0,
                iteration: 1,
                last_match: None,
                matchers: HashMap::new(),
                detectors: HashMap::new(),
                shot_index: HashMap::new(),
                reported: HashMap::new(),
                stop_reason: "",
            };
            let snapshot = (*group).clone();
            let thread = std::thread::spawn(move || run_group(ctx, snapshot));
            self.runners.insert(group.name.clone(), Runner { control, status, thread });
        }
        runnable.len()
    }

    pub fn stop(&mut self, name: &str) {
        if let Some(runner) = self.runners.get(name) {
            runner.control.stop.store(true, Ordering::Relaxed);
            runner.status.lock().unwrap().state = "stopping";
        }
    }

    pub fn stop_all(&mut self) {
        let names = self.runner_names();
        for name in names {
            self.stop(&name);
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused.store(paused && self.running(), Ordering::Relaxed);
    }

    pub fn toggle_pause(&mut self) {
        let paused = !self.paused();
        self.set_paused(paused);
    }

    /// Collect finished runners; returns their names.
    pub fn poll(&mut self) -> Vec<String> {
        let done: Vec<String> = self.runners.iter().filter(|(_, r)| r.thread.is_finished()).map(|(n, _)| n.clone()).collect();
        for name in &done {
            if let Some(runner) = self.runners.remove(name) {
                let _ = runner.thread.join();
            }
        }
        if self.runners.is_empty() {
            self.paused.store(false, Ordering::Relaxed);
        }
        done
    }

    /// Stop everything and wait (up to `timeout`) for the threads to end.
    pub fn shutdown(&mut self, timeout: Duration) {
        self.stop_all();
        let deadline = Instant::now() + timeout;
        while self.running() && Instant::now() < deadline {
            self.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;
    use serde_json::json;

    fn run(project: &Project, names: &[&str]) -> (Vec<LogLine>, Arc<Store>) {
        let mut engine = Engine::new();
        let groups: Vec<Group> = project.groups.iter().filter(|g| names.contains(&g.name.as_str())).cloned().collect();
        let settings = RunSettings { failsafe: false, ..Default::default() };
        assert_eq!(engine.start(&groups, false, &Library::of(project), &settings), groups.len());
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.running() && Instant::now() < deadline {
            engine.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!engine.running(), "run did not finish");
        let logs = engine.logs.lock().unwrap().clone();
        (logs, engine.variables.clone())
    }

    fn a(key: &str, params: Value) -> Action {
        Action::new(key, params.as_array().cloned().unwrap_or_default())
    }

    #[test]
    fn interpreter_semantics() {
        crate::i18n::set_language("en");
        let mut main = Group::new("main");
        main.repeat = 2;
        main.interval = 0;
        main.has_init = true;
        main.init_actions = vec![a("set_var", json!(["total", "100"]))];
        let mut loop_block = a("repeat", json!([5]));
        let mut check = a("if_var", json!(["i", ">=", "3"]));
        check.children = vec![a("break", json!([]))];
        let mut second = a("if_bool", json!(["never", "true"]));
        second.children = vec![a("log", json!(["wrong"]))];
        check.elifs = vec![second];
        check.has_else = true;
        check.else_children = vec![a("calc", json!(["i", "i", "+", "1"]))];
        loop_block.children = vec![check];
        main.actions = vec![
            a("set_var", json!(["i", "0"])),
            loop_block,
            a("call_func", json!(["double", "x = i"])),
            a("calc", json!(["total", "total", "+", "y"])),
            a("log", json!(["total={total}"])),
        ];
        let mut double = Group::function("double");
        double.actions = vec![a("calc", json!(["y", "x", "×", "2"])), a("return", json!([])), a("log", json!(["after return"]))];
        let mut project = Project::default();
        project.groups = vec![main, double];
        let (logs, vars) = run(&project, &["main"]);
        let messages: Vec<&str> = logs.iter().filter(|l| l.level == Level::Info).map(|l| l.message.as_str()).collect();
        assert_eq!(messages, vec!["total=106", "total=112"]);
        assert_eq!(vars.get("total"), Some(Val::Int(112)));
        assert!(logs.iter().any(|l| l.message == "Finished 2 iteration(s)."));
        assert!(!logs.iter().any(|l| l.level == Level::Error), "{logs:?}");
    }

    #[test]
    fn stop_block_and_errors() {
        crate::i18n::set_language("en");
        let mut g = Group::new("g");
        g.actions = vec![a("set_var", json!(["2bad", "1"])), a("stop_group", json!([])), a("log", json!(["never"]))];
        let mut project = Project::default();
        project.groups = vec![g];
        let (logs, _) = run(&project, &["g"]);
        assert!(logs.iter().any(|l| l.level == Level::Error && l.message.contains("not a valid variable name")));
        assert!(logs.iter().any(|l| l.message == "Stopped by a Stop block after 1 iteration(s)."));
        assert!(!logs.iter().any(|l| l.message == "never"));
    }

    #[test]
    fn file_names() {
        let mut vars = HashMap::new();
        vars.insert("lvl".to_string(), Val::Int(7));
        assert_eq!(format_filename("boss-{lvl}-{index:03}-{group}", 4, "A/B", 2, &vars), "boss-7-004-A_B.png");
        assert_eq!(format_filename("x-{nope}.png", 1, "", 1, &vars), "x-{nope}.png");
        assert!(format_filename("plain", 1, "", 1, &vars).starts_with("plain-"));
    }
}
