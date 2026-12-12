//! The window: pages, menus, run controls, hotkeys, autosave.

mod editor;
mod flow;
mod icons;
mod overlay;
mod pages;
pub mod theme;

use crate::engine::{Engine, Level, Library, LogLine, RunSettings};
use crate::hotkeys::{Event, Hotkeys};
use crate::i18n::{fmt, tr};
use crate::model::{Group, Project};
use crate::schedule::Scheduler;
use crate::storage::{self, Config};
use crate::{paths, win};
use eframe::egui::{self, class::HasClasses as _};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub use editor::{Loc, Sel};

/// how long the start key must be held before the loadout shows
const HOLD_MS: u64 = 350;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Script,
    Flow,
    Schedule,
    Loadout,
    Images,
    Console,
    Settings,
    Help,
}

/// What a finished region drag is for.
#[derive(Clone, Debug)]
pub enum SnipPurpose {
    /// save the area as a new image object
    Capture,
    /// write the area into a block's region parameter
    Param { group: usize, sel: Sel, index: usize },
    /// an image object's search area
    ImageRegion(String),
    /// click a point: written into params `xi`, `yi` of a block
    Point { group: usize, sel: Sel, xi: usize, yi: usize },
}

impl SnipPurpose {
    /// a click picks a point; everything else is a dragged rectangle
    pub fn is_point(&self) -> bool {
        matches!(self, SnipPurpose::Point { .. })
    }
}

pub struct Snip {
    pub purpose: SnipPurpose,
    /// when the screen is grabbed (after the window got out of the way)
    pub grab_at: Instant,
    pub shot: Option<overlay::Shot>,
    /// the other displays, to switch to when the cursor goes there
    pub others: Vec<overlay::Shot>,
}

pub enum Dialog {
    /// unsaved changes; then do `after`
    Unsaved(After),
    Confirm { text: String, action: Confirmed },
    Message(String),
    /// a finished macro recording: discard, new group, or insert
    Recorded(Vec<crate::model::Action>),
}

#[derive(Clone, Copy)]
pub enum After {
    New,
    Open,
    OpenPath(usize),
    Quit,
}

#[derive(Clone)]
pub enum Confirmed {
    DeleteGroup(usize),
    DeleteImage(String),
}

pub struct App {
    pub config: Config,
    pub project: Project,
    pub dirty: bool,
    session_dirty: bool,
    undo: Vec<Project>,
    redo: Vec<Project>,
    edit_focus: Option<egui::Id>,
    pub engine: Engine,
    hotkeys: Hotkeys,
    pub page: Page,
    pub current: usize,
    pub selection: Option<Sel>,
    /// more selected blocks besides `selection` (Ctrl / Shift + click)
    pub extra: Vec<Loc>,
    /// blocks (or a library block) being dragged
    pub dragging: Option<editor::Drag>,
    /// when the macro recording started
    recording: Option<Instant>,
    pub clipboard: Vec<crate::model::Action>,
    /// blocks were just copied: mirror them to the system clipboard
    pub clipboard_fresh: bool,
    pub logs: Vec<LogLine>,
    pub show_steps: bool,
    status: Option<(String, Level, Instant)>,
    pending_start: Option<(Vec<Group>, bool, Instant)>,
    pub scheduler: Option<Scheduler>,
    hold_since: Option<Instant>,
    pub wheel: Option<overlay::Wheel>,
    pub snip: Option<Snip>,
    pub dialog: Option<Dialog>,
    last_autosave: Instant,
    pub textures: HashMap<String, Option<egui::TextureHandle>>,
    pub library_filter: String,
    pub rename: Option<(usize, String)>,
    pub recording_hotkey: Option<String>,
    pub windows_cache: Vec<win::WindowInfo>,
    quitting: bool,
    /// the root window's HWND, to move it out of a capture
    hwnd: isize,
    shown_title: String,
}

fn load_fonts(ctx: &egui::Context) {
    // Segoe UI for Latin, JhengHei for CJK, symbols for the glyph icons (§2.1)
    let dir = std::path::Path::new(r"C:\Windows\Fonts");
    let read = |files: &[&str]| files.iter().find_map(|f| std::fs::read(dir.join(f)).ok());
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, name: &str, files: &[&str]| -> bool {
        match read(files) {
            Some(bytes) => {
                fonts.font_data.insert(name.into(), egui::FontData::from_owned(bytes).into());
                true
            }
            None => false,
        }
    };
    let regular: Vec<String> = [("latin", &["segoeui.ttf"][..]), ("cjk", &["msjh.ttc", "msyh.ttc", "mingliu.ttc"][..]), ("symbols", &["seguisym.ttf"][..])]
        .iter()
        .filter(|(name, files)| add(&mut fonts, name, files))
        .map(|(name, _)| name.to_string())
        .collect();
    let bold: Vec<String> = [("latin-bold", &["seguisb.ttf", "segoeuib.ttf"][..]), ("cjk-bold", &["msjhbd.ttc", "msyhbd.ttc"][..])]
        .iter()
        .filter(|(name, files)| add(&mut fonts, name, files))
        .map(|(name, _)| name.to_string())
        .collect();
    let mono = add(&mut fonts, "mono", &["consola.ttf"]);
    let defaults = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    let proportional: Vec<String> = regular.iter().cloned().chain(defaults.iter().cloned()).collect();
    fonts.families.insert(egui::FontFamily::Proportional, proportional.clone());
    // bold falls back to the regular faces for whatever it lacks
    fonts.families.insert(theme::bold_family(), bold.into_iter().chain(proportional).collect());
    let monospace = fonts.families.entry(egui::FontFamily::Monospace).or_default();
    if mono {
        monospace.insert(0, "mono".into());
    }
    monospace.extend(regular);
    ctx.set_fonts(fonts);
}

pub fn accent(config: &Config) -> egui::Color32 {
    let text = config.text("accent");
    // the old default (before the EndField restyle) means "never chosen": use the new one
    let text = if text.eq_ignore_ascii_case("#29647f") { "#fffa00".to_string() } else { text };
    let hex = text.trim_start_matches('#');
    if hex.len() == 6 {
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            return egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    egui::Color32::from_rgb(0x29, 0x64, 0x7f)
}

/// Message colours: the system palette (§1.1).
pub fn level_color(level: Level, dark: bool) -> egui::Color32 {
    let t = theme::tokens(dark, egui::Color32::GRAY);
    match level {
        Level::Error => t.red,
        Level::Warn => t.orange,
        Level::Success => t.green,
        Level::Match => t.blue,
        Level::Debug => t.tertiary,
        Level::Info => t.label,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        paths::ensure_dirs();
        let mut config = Config::load();
        crate::i18n::set_language(&config.text("language"));
        load_fonts(&cc.egui_ctx);
        let wake = cc.egui_ctx.clone();
        let hotkeys = Hotkeys::start(move || wake.request_repaint_of(egui::ViewportId::ROOT));
        let mut logs = vec![];
        let mut project = None;
        if config.bool("restore_last_session") {
            if let Some(restored) = storage::load_session(&config) {
                logs.push(line(fmt("Restored your last session (%d groups).", &[&restored.groups.len()]), Level::Info));
                project = Some(restored);
            }
        }
        let project = project.unwrap_or_default();
        let _ = config.recent_files();
        let mut app = App {
            config,
            project,
            dirty: false,
            session_dirty: false,
            undo: vec![],
            redo: vec![],
            edit_focus: None,
            engine: Engine::new(),
            hotkeys,
            page: Page::Script,
            current: 0,
            selection: None,
            extra: vec![],
            dragging: None,
            recording: None,
            clipboard: vec![],
            clipboard_fresh: false,
            logs,
            show_steps: false,
            status: None,
            pending_start: None,
            scheduler: None,
            hold_since: None,
            wheel: None,
            snip: None,
            dialog: None,
            last_autosave: Instant::now(),
            textures: HashMap::new(),
            library_filter: String::new(),
            rename: None,
            recording_hotkey: None,
            windows_cache: vec![],
            quitting: false,
            hwnd: root_hwnd(cc),
            shown_title: String::new(),
        };
        app.apply_hotkeys();
        app.apply_theme(&cc.egui_ctx);
        if app.config.bool("always_on_top") {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        }
        app
    }

    pub fn apply_theme(&self, ctx: &egui::Context) {
        let theme = self.config.text("theme");
        ctx.set_theme(match theme.as_str() {
            "light" => egui::ThemePreference::Light,
            "dark" => egui::ThemePreference::Dark,
            _ => egui::ThemePreference::System,
        });
        theme::apply(ctx, accent(&self.config));
    }

    pub fn apply_hotkeys(&mut self) {
        let names = ["start", "pause", "stop", "pick_point", "capture_region"];
        let mapping: Vec<(String, String)> = names.iter().map(|n| (n.to_string(), self.config.hotkey(n))).collect();
        for bad in self.hotkeys.apply(&mapping) {
            self.log(fmt("Hotkey for %s is not understood.", &[&tr(&bad)]), Level::Warn);
        }
    }

    pub fn set_hotkeys_suspended(&self, suspended: bool) {
        self.hotkeys.set_suspended(suspended);
    }

    // -- messages -------------------------------------------------------
    pub fn log(&mut self, message: impl Into<String>, level: Level) {
        let message = message.into();
        if matches!(level, Level::Warn | Level::Error | Level::Success | Level::Match) {
            self.status = Some((message.clone(), level, Instant::now()));
        }
        self.logs.push(line(message, level));
        self.trim_logs();
    }

    pub fn toast(&mut self, message: impl Into<String>, level: Level) {
        self.status = Some((message.into(), level, Instant::now()));
    }

    fn trim_logs(&mut self) {
        let limit = self.config.int("log_limit").max(50) as usize;
        if self.logs.len() > limit {
            // trim a fifth at once, not one line per message
            let cut = self.logs.len() - limit + limit / 5;
            self.logs.drain(..cut.min(self.logs.len()));
        }
    }

    // -- editing ----------------------------------------------------------
    pub fn group(&self) -> Option<&Group> {
        self.project.groups.get(self.current)
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, previous));
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, next));
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        self.current = self.current.min(self.project.groups.len().saturating_sub(1));
        self.selection = None;
        self.extra.clear();
        self.dirty = true;
        self.session_dirty = true;
    }

    // -- files ------------------------------------------------------------
    pub fn title(&self) -> String {
        let name = self
            .project
            .path
            .as_deref()
            .map(|p| std::path::Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())
            .unwrap_or_else(|| tr("Untitled"));
        format!("{}{} - AutoClicker", if self.dirty { "• " } else { "" }, name)
    }

    pub fn request(&mut self, after: After) {
        if self.dirty && self.project.action_count() > 0 {
            self.dialog = Some(Dialog::Unsaved(after));
        } else {
            self.run_after(after);
        }
    }

    fn run_after(&mut self, after: After) {
        match after {
            After::New => self.new_project(),
            After::Open => self.open_dialog(),
            After::OpenPath(index) => {
                if let Some(path) = self.config.recent_files().get(index).cloned() {
                    self.open_path(&path);
                }
            }
            After::Quit => self.quitting = true,
        }
    }

    fn reset_view(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.current = 0;
        self.selection = None;
        self.extra.clear();
        self.textures.clear();
        self.dirty = false;
        self.session_dirty = true;
    }

    pub fn new_project(&mut self) {
        self.project = Project::default();
        self.reset_view();
        self.toast(tr("Started a new script."), Level::Success);
    }

    pub fn open_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title(tr("Open script"))
            .add_filter("AutoClicker Script", &["atc", "zip", "json"])
            .add_filter("All Files", &["*"])
            .pick_file();
        if let Some(path) = picked {
            self.open_path(&path.to_string_lossy());
        }
    }

    pub fn open_path(&mut self, path: &str) {
        match storage::load_project(path) {
            Ok(project) => {
                let opened = project.path.clone().unwrap_or_default();
                if path.to_lowercase().ends_with(".zip") {
                    self.log(fmt("Unpacked %s into %s", &[&path, &opened]), Level::Info);
                }
                self.project = project;
                self.reset_view();
                self.config.push_recent(&opened);
                self.config.save();
                self.log(fmt("Opened %s", &[&opened]), Level::Success);
            }
            Err(error) => {
                self.dialog = Some(Dialog::Message(format!("{}\n\n{error}", tr("Could not open the script"))));
            }
        }
    }

    pub fn save(&mut self) -> bool {
        match self.project.path.clone() {
            Some(path) => self.save_to(&path),
            None => self.save_as(),
        }
    }

    pub fn save_as(&mut self) -> bool {
        let picked = rfd::FileDialog::new()
            .set_title(tr("Save script"))
            .add_filter("AutoClicker Script", &["atc"])
            .set_file_name("script.atc")
            .save_file();
        match picked {
            Some(path) => {
                let mut path = path.to_string_lossy().to_string();
                if !path.to_lowercase().ends_with(".atc") {
                    path += ".atc";
                }
                self.save_to(&path)
            }
            None => false,
        }
    }

    fn save_to(&mut self, path: &str) -> bool {
        match storage::save_project(&self.project, path, true) {
            Ok(saved) => {
                self.project.path = Some(saved.clone());
                self.dirty = false;
                self.config.push_recent(&saved);
                storage::save_session(&self.project, &mut self.config);
                self.config.save();
                self.log(fmt("Saved %s", &[&saved]), Level::Success);
                true
            }
            Err(error) => {
                self.dialog = Some(Dialog::Message(format!("{}\n\n{error}", tr("Could not save the script"))));
                false
            }
        }
    }

    pub fn export_zip(&mut self) {
        let stem = self
            .project
            .path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().to_string()))
            .unwrap_or_else(|| "script".into());
        let Some(path) = rfd::FileDialog::new()
            .set_title(tr("Export with images"))
            .add_filter("Script bundle", &["zip"])
            .set_file_name(format!("{stem}.zip"))
            .save_file()
        else {
            return;
        };
        match storage::export_zip(&self.project, &path.to_string_lossy(), &format!("{stem}.atc")) {
            Ok(missing) if missing.is_empty() => self.log(fmt("Exported %s", &[&path.display()]), Level::Success),
            Ok(missing) => {
                self.dialog = Some(Dialog::Message(format!("{}\n\n{}", tr("Exported, but some images are missing"), missing.join("\n"))))
            }
            Err(error) => self.dialog = Some(Dialog::Message(format!("{}\n\n{error}", tr("Could not export the script")))),
        }
    }

    // -- running ----------------------------------------------------------
    pub fn run_settings(&self) -> RunSettings {
        // every start comes through here, so the input method is set before a run
        win::set_game_input(self.config.text("input_mode") != "standard");
        RunSettings {
            failsafe: self.config.bool("failsafe"),
            poll_interval: self.config.int("poll_interval").max(30) as u64,
            grayscale: self.config.bool("grayscale"),
            multi_scale: self.config.bool("multi_scale"),
            stop_on_error: self.config.bool("stop_on_error"),
        }
    }

    pub fn busy(&self) -> bool {
        self.engine.running() || self.pending_start.is_some() || self.scheduler.is_some()
    }

    pub fn start_all(&mut self) {
        let groups: Vec<Group> = self.project.groups.iter().filter(|g| g.enabled && !g.is_function).cloned().collect();
        if groups.is_empty() {
            self.toast(tr("Every group is turned off"), Level::Warn);
            return;
        }
        self.begin_run(groups, false);
    }

    pub fn start_selected(&mut self) {
        if let Some(group) = self.group().filter(|g| !g.is_function).cloned() {
            self.begin_run(vec![group], true);
        }
    }

    pub fn start_names(&mut self, names: &[String]) {
        let groups: Vec<Group> = self.project.groups.iter().filter(|g| names.contains(&g.name) && !g.is_function).cloned().collect();
        self.begin_run(groups, true);
    }

    fn begin_run(&mut self, groups: Vec<Group>, force: bool) {
        if self.engine.running() || self.pending_start.is_some() {
            return;
        }
        for group in groups.iter().filter(|g| !g.runnable()) {
            self.log(fmt("Skipping %s - it has no enabled blocks.", &[&group.name]), Level::Warn);
        }
        let groups: Vec<Group> = groups.into_iter().filter(Group::runnable).collect();
        if groups.is_empty() {
            self.toast(tr("Nothing to run"), Level::Warn);
            return;
        }
        let countdown = self.config.int("start_countdown").max(0) as u64;
        self.pending_start = Some((groups, force, Instant::now() + Duration::from_secs(countdown)));
    }

    fn launch(&mut self, groups: Vec<Group>, force: bool) {
        let started = self.engine.start(&groups, force, &Library::of(&self.project), &self.run_settings());
        if started > 0 {
            self.log(fmt("Running %d group(s).", &[&started]), Level::Info);
            self.show_page_on_run();
        }
    }

    /// Preferences › "When a run starts, show": the console, the flow, or stay put.
    fn show_page_on_run(&mut self) {
        match self.config.text("page_on_run").as_str() {
            "console" => self.page = Page::Console,
            "flow" => self.page = Page::Flow,
            _ => {}
        }
    }

    pub fn stop_all(&mut self) {
        if self.scheduler.take().is_some() {
            self.log(tr("Schedule stopped."), Level::Warn);
        }
        if self.pending_start.take().is_some() {
            self.toast(tr("Start cancelled"), Level::Warn);
            return;
        }
        if self.engine.running() {
            self.engine.stop_all();
            self.log(tr("Stopping everything..."), Level::Warn);
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.engine.running() {
            self.engine.toggle_pause();
        }
    }

    pub fn start_schedule(&mut self) {
        if self.project.schedule.iter().all(|s| s.groups.is_empty()) {
            self.toast(tr("Add a time slot with groups first"), Level::Warn);
            return;
        }
        if self.engine.running() || self.pending_start.is_some() {
            return;
        }
        self.scheduler = Some(Scheduler::default());
        self.log(tr("Schedule started."), Level::Success);
    }

    fn tick_schedule(&mut self) {
        let Some(scheduler) = self.scheduler.as_mut() else { return };
        let now = chrono::Local::now();
        use chrono::Timelike;
        let minute = (now.hour() * 60 + now.minute()) as i64;
        let running = self.engine.runner_names().into_iter().collect();
        let (start, stop) = scheduler.tick(&self.project.schedule, minute, &running, self.project.schedule_cycle);
        for name in &stop {
            self.engine.stop(name);
        }
        if !stop.is_empty() {
            self.log(fmt("Schedule: time is up for %s.", &[&stop.join(", ")]), Level::Info);
        }
        let groups: Vec<Group> = self.project.groups.iter().filter(|g| start.contains(&g.name) && g.runnable()).cloned().collect();
        if !groups.is_empty() {
            let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
            self.log(fmt("Schedule: started %s.", &[&names.join(", ")]), Level::Success);
            if self.engine.start(&groups, true, &Library::of(&self.project), &self.run_settings()) > 0 {
                self.show_page_on_run();
            }
        }
    }

    // -- hotkeys ----------------------------------------------------------
    fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        for event in self.hotkeys.take() {
            match event {
                Event::Pressed(name) => match name.as_str() {
                    "start" => self.hold_since = Some(Instant::now()),
                    "pause" => self.toggle_pause(),
                    "stop" => self.stop_all(),
                    "pick_point" => self.pick_point_now(ctx),
                    "capture_region" => self.begin_snip(SnipPurpose::Capture, ctx),
                    _ => {}
                },
                Event::Released(name, _) if name == "start" => {
                    self.hold_since = None;
                    match self.wheel.take() {
                        Some(wheel) => {
                            if let Some(slot) = wheel.chosen.and_then(|i| self.project.loadout.get(i)).cloned() {
                                self.log(fmt("Loadout: %s", &[&slot.label()]), Level::Info);
                                self.start_names(&slot.groups);
                            }
                        }
                        None => self.start_all(), // a tap
                    }
                }
                Event::Released(..) => {}
            }
        }
        if let Some(since) = self.hold_since {
            if self.wheel.is_none() && since.elapsed() >= Duration::from_millis(HOLD_MS) && !self.project.loadout.is_empty() {
                self.wheel = Some(overlay::Wheel::new(win::cursor()));
            }
        }
    }

    /// F9: the cursor position into the selected block's point, else the clipboard.
    fn pick_point_now(&mut self, ctx: &egui::Context) {
        let (x, y) = win::cursor();
        if let Some(sel) = self.selection.clone() {
            if self.page == Page::Script && editor::set_point(self, &sel, 0, x, y) {
                self.toast(fmt("Copied %d, %d", &[&x, &y]), Level::Success);
                return;
            }
        }
        ctx.copy_text(format!("{x}, {y}"));
        self.toast(fmt("Copied %d, %d", &[&x, &y]), Level::Success);
    }

    pub fn begin_snip(&mut self, purpose: SnipPurpose, ctx: &egui::Context) {
        if self.snip.is_some() {
            return;
        }
        // get the window out of the picture first
        let _ = ctx;
        win::set_ghost(self.hwnd, true);
        self.snip = Some(Snip { purpose, grab_at: Instant::now() + Duration::from_millis(250), shot: None, others: vec![] });
    }

    pub fn end_snip(&mut self, ctx: &egui::Context, rect: Option<win::Rect>) {
        let Some(snip) = self.snip.take() else { return };
        win::set_ghost(self.hwnd, false);
        // called from the overlay's viewport: wake the main window, not the overlay
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        let Some(rect) = rect else { return };
        let shot = snip.shot.as_ref();
        match snip.purpose {
            SnipPurpose::Capture => {
                let Some(shot) = shot else { return };
                let (ox, oy) = (rect.0 - shot.origin.0, rect.1 - shot.origin.1);
                let image = image::imageops::crop_imm(&shot.image, ox as u32, oy as u32, rect.2 as u32, rect.3 as u32).to_image();
                let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
                let _ = std::fs::create_dir_all(paths::captures());
                let path = paths::captures().join(format!("capture-{stamp}.png"));
                if let Err(error) = image.save(&path) {
                    self.log(error.to_string(), Level::Error);
                    return;
                }
                let path = storage::plain(&std::fs::canonicalize(&path).unwrap_or(path));
                let name = self.project.unique_image_name("capture");
                self.project.images.push((
                    name.clone(),
                    crate::model::ImageObject { path, region: serde_json::json!([]), auto: false },
                ));
                self.log(fmt("Added image object “%s”", &[&name]), Level::Success);
                self.page = Page::Images;
            }
            SnipPurpose::Param { group, sel, index } => {
                editor::set_param(self, group, &sel, index, crate::targets::rect_value(rect));
            }
            SnipPurpose::ImageRegion(name) => {
                if let Some(item) = self.project.image_mut(&name) {
                    item.region = crate::targets::rect_value(rect);
                }
            }
            SnipPurpose::Point { group, sel, xi, yi } => {
                let previous = self.current;
                self.current = group;
                editor::set_point_at(self, &sel, xi, yi, rect.0, rect.1);
                self.current = previous;
                self.toast(fmt("Picked %d, %d", &[&rect.0, &rect.1]), Level::Success);
            }
        }
    }

    // -- macro recording --------------------------------------------------
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn toggle_recording(&mut self) {
        if self.recording.is_some() {
            self.finish_recording();
            return;
        }
        if self.busy() {
            self.toast(tr("Stop the run first"), Level::Warn);
            return;
        }
        win::record_start();
        self.recording = Some(Instant::now());
        // out of the way, like a capture; Esc ends the recording
        win::set_ghost(self.hwnd, true);
        self.log(tr("Recording... press Esc to stop."), Level::Warn);
    }

    fn finish_recording(&mut self) {
        let Some(started) = self.recording.take() else { return };
        let events = win::record_stop();
        win::set_ghost(self.hwnd, false);
        let actions = crate::recorder::convert(started, &events);
        if actions.is_empty() {
            self.toast(tr("Nothing was recorded"), Level::Warn);
        } else {
            self.dialog = Some(Dialog::Recorded(actions));
        }
    }

    // -- per-frame work ---------------------------------------------------
    fn tick(&mut self, ctx: &egui::Context) {
        self.handle_hotkeys(ctx);
        let fresh: Vec<LogLine> = std::mem::take(&mut *self.engine.logs.lock().unwrap());
        for entry in fresh {
            if matches!(entry.level, Level::Warn | Level::Error | Level::Success | Level::Match) {
                self.status = Some((format!("{}: {}", entry.group, entry.message), entry.level, Instant::now()));
            }
            self.logs.push(entry);
        }
        self.trim_logs();
        let was_running = self.engine.running();
        self.engine.poll();
        if was_running && !self.engine.running() && self.scheduler.is_none() {
            self.log(tr("All groups stopped."), Level::Info);
        }
        if let Some((_, _, at)) = &self.pending_start {
            if Instant::now() >= *at {
                let (groups, force, _) = self.pending_start.take().unwrap();
                self.launch(groups, force);
            }
        }
        if self.scheduler.is_some() {
            self.tick_schedule();
        }
        if self.recording.is_some() && crate::recorder::stop_requested() {
            self.finish_recording();
        }
        if self.session_dirty
            && self.config.bool("autosave")
            && self.last_autosave.elapsed() >= Duration::from_secs(self.config.int("autosave_interval").max(5) as u64)
        {
            storage::save_session(&self.project, &mut self.config);
            self.config.save();
            self.session_dirty = false;
            self.last_autosave = Instant::now();
        }
        if self.busy() || self.recording.is_some() || self.hold_since.is_some() || self.snip.is_some() || self.status.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(snip) = &mut self.snip {
            if snip.shot.is_none() && Instant::now() >= snip.grab_at {
                let mut shots = overlay::Shot::take_all();
                snip.shot = (!shots.is_empty()).then(|| shots.remove(0));
                snip.others = shots;
                if snip.shot.is_none() {
                    self.end_snip(ctx, None);
                }
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let typing = ctx.memory(|m| m.focused().is_some());
        let pressed = |mods: Modifiers, key: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(mods, key)));
        if pressed(Modifiers::COMMAND, Key::S) {
            self.save();
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::S) {
            self.save_as();
        }
        if pressed(Modifiers::COMMAND, Key::O) {
            self.request(After::Open);
        }
        if pressed(Modifiers::COMMAND, Key::N) {
            self.request(After::New);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::K) {
            self.begin_snip(SnipPurpose::Capture, ctx);
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::M) {
            self.toggle_recording();
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            self.page = Page::Settings;
        }
        if pressed(Modifiers::NONE, Key::F1) {
            self.page = Page::Help;
        }
        // Ctrl + number: the pages in sidebar order
        let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
        for (key, (page, ..)) in keys.iter().zip(NAV_PAGES) {
            if pressed(Modifiers::COMMAND, *key) {
                self.page = page;
            }
        }
        if std::mem::take(&mut self.clipboard_fresh) {
            // put the copied blocks on the system clipboard too, so Ctrl+V sends a paste event
            let text: Vec<String> = self.clipboard.iter().map(|a| crate::actions::describe(&a.key, &a.params)).collect();
            ctx.copy_text(text.join("\n"));
        }
        if !typing {
            if pressed(Modifiers::COMMAND, Key::Z) {
                self.undo();
            }
            if pressed(Modifiers::COMMAND, Key::Y) || pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) {
                self.redo();
            }
            if self.page == Page::Script {
                editor::shortcuts(self, ctx);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        // menus are plain words on the dark bar
        ui.visuals_mut().button_frame = false;
        egui::MenuBar::new().ui(ui, |ui| {
            // every word on the bar is the same width, the page words too
            let labels = [tr("&File").replace('&', ""), tr("Edit"), tr("Run"), tr("Preferences"), tr("Help")];
            let width = labels.iter().map(|l| theme::text_width(ui, l)).fold(0.0, f32::max) + 8.0;
            let menu = |text: &str| egui::containers::menu::MenuButton::from_button(egui::Button::new(text.to_string()).min_size(egui::vec2(width, 0.0)));
            menu(&labels[0]).ui(ui, |ui| {
                if ui.add(egui::Button::new(tr("New")).shortcut_text("Ctrl+N")).clicked() {
                    self.request(After::New);
                    ui.close();
                }
                if ui.add(egui::Button::new(tr("Open...")).shortcut_text("Ctrl+O")).clicked() {
                    self.request(After::Open);
                    ui.close();
                }
                let recent = self.config.recent_files();
                ui.menu_button(tr("Open &recent").replace('&', ""), |ui| {
                    if recent.is_empty() {
                        ui.label(egui::RichText::new(tr("Nothing yet")).weak());
                    }
                    for (index, path) in recent.iter().enumerate() {
                        if ui.button(path).clicked() {
                            self.request(After::OpenPath(index));
                            ui.close();
                        }
                    }
                    if !recent.is_empty() {
                        ui.separator();
                        if ui.button(tr("Clear list")).clicked() {
                            self.config.clear_recent();
                            self.config.save();
                            ui.close();
                        }
                    }
                });
                ui.separator();
                if ui.add(egui::Button::new(tr("Save")).shortcut_text("Ctrl+S")).clicked() {
                    self.save();
                    ui.close();
                }
                if ui.add(egui::Button::new(tr("Save as...")).shortcut_text("Ctrl+Shift+S")).clicked() {
                    self.save_as();
                    ui.close();
                }
                if ui.button(tr("Export with images…")).clicked() {
                    self.export_zip();
                    ui.close();
                }
                ui.separator();
                if ui.button(tr("Exit")).clicked() {
                    self.request(After::Quit);
                    ui.close();
                }
            });
            menu(&labels[1]).ui(ui, |ui| {
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr("Undo")).shortcut_text("Ctrl+Z")).clicked() {
                    self.undo();
                    ui.close();
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new(tr("Redo")).shortcut_text("Ctrl+Y")).clicked() {
                    self.redo();
                    ui.close();
                }
                ui.separator();
                if ui.add(egui::Button::new(tr("Capture image")).shortcut_text("Ctrl+Shift+K")).clicked() {
                    self.begin_snip(SnipPurpose::Capture, ui.ctx());
                    ui.close();
                }
                let record = if self.recording() { tr("Stop recording") } else { tr("Record macro…") };
                if ui.add(egui::Button::new(record).shortcut_text("Ctrl+Shift+M")).clicked() {
                    self.toggle_recording();
                    ui.close();
                }
            });
            menu(&labels[2]).ui(ui, |ui| {
                let [start, pause, stop] = ["start", "pause", "stop"].map(|n| self.config.hotkey(n).to_uppercase());
                if ui.add_enabled(!self.busy(), egui::Button::new(tr("Run all")).shortcut_text(start)).clicked() {
                    self.start_all();
                    ui.close();
                }
                if ui.add_enabled(!self.busy(), egui::Button::new(tr("Run selected group"))).clicked() {
                    self.start_selected();
                    ui.close();
                }
                if ui.add_enabled(self.engine.running(), egui::Button::new(tr("Pause")).shortcut_text(pause)).clicked() {
                    self.toggle_pause();
                    ui.close();
                }
                if ui.add_enabled(self.busy(), egui::Button::new(tr("Stop")).shortcut_text(stop)).clicked() {
                    self.stop_all();
                    ui.close();
                }
            });
            // pages that are not part of the work: next to the menus, not in the sidebar
            for (page, label, key) in [(Page::Settings, "Preferences", "Ctrl+,"), (Page::Help, "Help", "F1")] {
                let button = egui::Button::new(tr(label)).selected(self.page == page).frame(false).min_size(egui::vec2(width, 0.0));
                if ui.add(button).on_hover_text(key).clicked() {
                    self.page = page;
                }
            }
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let t = theme::t(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().button_padding = egui::vec2(16.0, 4.0);
            let idle = !self.busy() && !self.recording();
            let keys: HashMap<&str, String> = ["start", "pause", "stop", "capture_region"].map(|n| (n, self.config.hotkey(n).to_uppercase())).into();
            let key = |name: &str| keys[name].clone();
            let room = |text: String| theme::with_icon_room(&text);
            // buttons side by side in one group are equally wide (long labels set the width)
            let widest = |labels: &[String]| labels.iter().map(|l| theme::text_width(ui, &room(l.clone()))).fold(0.0, f32::max);
            let run_w = egui::vec2(widest(&[tr("Run all"), tr("Run selected group"), tr("Pause"), tr("Resume"), tr("Stop")]), 0.0);
            let tool_w = egui::vec2(widest(&[tr("Stop recording"), tr("Record macro…"), tr("Capture image")]), 0.0);
            let run_all = theme::primary(room(tr("Run all"))).min_size(run_w);
            if theme::icon_button(ui, idle, run_all, "▶", true).on_hover_text(fmt("%s runs every enabled group; hold it to open the loadout.", &[&key("start")])).clicked() {
                self.start_all();
            }
            if theme::icon_button(ui, idle, egui::Button::new(room(tr("Run selected group"))).min_size(run_w), "▷", false).clicked() {
                self.start_selected();
            }
            let pause = if self.engine.paused() { tr("Resume") } else { tr("Pause") };
            if theme::icon_button(ui, self.engine.running(), egui::Button::new(room(pause)).min_size(run_w), "⏸", false).on_hover_text(key("pause")).clicked() {
                self.toggle_pause();
            }
            if theme::icon_button(ui, !idle && !self.recording(), egui::Button::new(room(tr("Stop"))).min_size(run_w), "⏹", false).on_hover_text(key("stop")).clicked() {
                self.stop_all();
            }
            divider(ui);
            let recording = self.recording();
            let record = if recording { room(tr("Stop recording")) } else { room(tr("Record macro…")) };
            let record = egui::Button::selectable(recording, record).min_size(tool_w);
            if theme::icon_button(ui, recording || !self.busy(), record, "⏺", false).on_hover_text(tr("Record a macro: do it once, press Esc to stop (Ctrl+Shift+M)")).clicked() {
                self.toggle_recording();
            }
            if theme::icon_button(ui, true, egui::Button::new(room(tr("Capture image"))).min_size(tool_w), "⬚", false).on_hover_text(fmt("%s / Ctrl+Shift+K", &[&key("capture_region")])).clicked() {
                self.begin_snip(SnipPurpose::Capture, ui.ctx());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (text, color) = if let Some((_, _, at)) = &self.pending_start {
                    let left = at.saturating_duration_since(Instant::now()).as_secs() + 1;
                    (fmt("Starting in %d s", &[&left]), t.orange)
                } else if self.recording() {
                    (tr("Recording"), t.red)
                } else if self.engine.paused() {
                    (tr("Paused"), t.orange)
                } else if self.engine.running() {
                    (tr("Running"), t.green)
                } else if self.scheduler.is_some() {
                    (tr("Schedule running"), t.blue)
                } else {
                    (tr("Idle"), t.tertiary)
                };
                ui.label(egui::RichText::new(text).color(t.rail_text));
                // state: a small square in the state colour, always with its word
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0, color);
            });
        });
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        let collapsed = self.config.bool("nav_collapsed");
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, (page, icon, label)) in NAV_PAGES.into_iter().enumerate() {
            let label = tr(label);
            let response = nav_item(ui, icon, &label, self.page == page, collapsed);
            let tip = if collapsed { format!("{label}  Ctrl+{}", index + 1) } else { format!("Ctrl+{}", index + 1) };
            if response.on_hover_text(tip).clicked() {
                self.page = page;
            }
        }
        // the toggle sits at the foot, in the icon column, so it stays put when the bar folds
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(6.0);
            let (glyph, tip) = if collapsed { ("»", tr("Expand the sidebar")) } else { ("«", tr("Collapse the sidebar")) };
            if nav_item(ui, glyph, "", false, true).on_hover_text(tip).clicked() {
                self.config.set("nav_collapsed", serde_json::json!(!collapsed));
                self.config.save();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let t = theme::t(ui);
        ui.horizontal_centered(|ui| {
            let name = self.project.path.as_deref().map(crate::actions::file_name).unwrap_or_else(|| tr("Untitled"));
            let parts = [
                name,
                fmt("%d group(s)", &[&self.project.groups.len()]),
                fmt("%s block(s)", &[&self.project.action_count()]),
                fmt("%s start", &[&self.config.hotkey("start").to_uppercase()]),
                fmt("%s stop", &[&self.config.hotkey("stop").to_uppercase()]),
            ];
            ui.label(egui::RichText::new(parts.join(" · ")).color(t.secondary));
        });
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((message, level, at)) = &self.status else { return };
        let age = at.elapsed().as_secs_f32();
        if age > theme::TOAST_LIFE {
            self.status = None;
            return;
        }
        let t = theme::tokens(ctx.global_style().visuals.dark_mode, accent(&self.config));
        let dot = match level {
            Level::Error => t.red,
            Level::Warn => t.orange,
            Level::Success | Level::Match => t.green,
            _ => t.accent,
        };
        theme::toast(ctx, message, dot, age);
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else { return };
        let mut keep = true;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin { left: 28, right: 28, top: 24, bottom: 22 });
        let modal = egui::Modal::new(egui::Id::NULL.with("dialog")).frame(frame).show(ctx, |ui| {
            let t = theme::t(ui);
            ui.set_width(420.0);
            let title = |ui: &mut egui::Ui, text: &str| {
                ui.label(egui::RichText::new(text).size(18.0).family(theme::bold_family()));
            };
            ui.spacing_mut().item_spacing.y = 10.0;
            let buttons = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| add(ui));
            };
            match &dialog {
                Dialog::Unsaved(after) => {
                    title(ui, &tr("Save changes to this script?"));
                    ui.label(egui::RichText::new(tr("Your changes are lost if you don't save them.")).color(t.secondary));
                    buttons(ui, &mut |ui| {
                        if ui.add(theme::primary(tr("Save"))).clicked() {
                            keep = false;
                            if self.save() {
                                self.run_after(*after);
                            }
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            keep = false;
                        }
                        if ui.add(theme::danger(tr("Don't save"))).clicked() {
                            keep = false;
                            self.dirty = false;
                            self.run_after(*after);
                        }
                    });
                }
                Dialog::Confirm { text, action } => {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("⚠").size(30.0).color(t.red));
                        ui.vertical(|ui| {
                            title(ui, text);
                            ui.label(egui::RichText::new(tr("This cannot be undone with the file closed.")).color(t.secondary));
                        });
                    });
                    buttons(ui, &mut |ui| {
                        if ui.add(theme::destructive(tr("Delete"))).clicked() {
                            keep = false;
                            match action {
                                Confirmed::DeleteGroup(index) => editor::delete_group(self, *index),
                                Confirmed::DeleteImage(name) => self.project.images.retain(|(n, _)| n != name),
                            }
                        }
                        // the default for a dangerous question is Cancel: Enter never deletes
                        let cancel = ui.button(tr("Cancel"));
                        if ui.memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Message(text) => {
                    let (head, body) = text.split_once("\n\n").unwrap_or((text.as_str(), ""));
                    title(ui, head);
                    if !body.is_empty() {
                        ui.label(egui::RichText::new(body).color(t.secondary));
                    }
                    buttons(ui, &mut |ui| {
                        if ui.add(theme::primary("OK")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Recorded(actions) => {
                    title(ui, &fmt("Recorded %d block(s)", &[&actions.len()]));
                    ui.label(egui::RichText::new(tr("Insert them into this group, or keep them in a new one.")).color(t.secondary));
                    buttons(ui, &mut |ui| {
                        if ui.add(theme::primary(tr("Insert here"))).clicked() {
                            keep = false;
                            editor::insert_actions(self, actions.clone());
                        }
                        if ui.button(tr("New group")).clicked() {
                            keep = false;
                            let mut group = Group::new(&self.project.unique_name(&tr("Recorded")));
                            group.repeat = 1;
                            group.interval = 1000;
                            group.actions = actions.clone();
                            self.current = self.project.add_group(group, None);
                            self.selection = None;
                            self.page = Page::Script;
                        }
                        if ui.add(theme::danger(tr("Discard"))).clicked() {
                            keep = false;
                        }
                    });
                }
            }
        });
        if modal.should_close() {
            keep = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }
}

/// The sidebar pages, in order (Ctrl + 1…6).
const NAV_PAGES: [(Page, &str, &str); 6] = [
    (Page::Script, "✎", "Script"),
    (Page::Flow, "⤵", "Flow"),
    (Page::Schedule, "🕒", "Schedule"),
    (Page::Loadout, "◎", "Loadout"),
    (Page::Images, "🖼", "Images"),
    (Page::Console, "☰", "Console"),
];

/// Sidebar row: icons centred in one column, labels starting at one x; the
/// current page is a whole accent block with ink on it and a cut corner.
fn nav_item(ui: &mut egui::Ui, icon: &str, label: &str, selected: bool, collapsed: bool) -> egui::Response {
    const ICON_COL: f32 = 36.0;
    let t = theme::t(ui);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect(rect, 0, t.rail_soft, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        theme::cut_corner(ui, rect, Some(t.sidebar));
    } else if response.hovered() {
        painter.rect_filled(rect, 0, t.rail_hover);
    }
    let ink = if selected || response.hovered() { t.rail_ink } else { t.rail_text };
    let center = egui::pos2(rect.left() + ICON_COL / 2.0, rect.center().y);
    if let Some(name) = icons::for_glyph(icon) {
        icons::paint(ui.painter(), egui::Rect::from_center_size(center, egui::vec2(20.0, 20.0)), name, ink);
    }
    if !collapsed && !label.is_empty() {
        let font = if selected { egui::FontId::new(14.0, theme::bold_family()) } else { egui::FontId::proportional(14.0) };
        let at = egui::pos2(rect.left() + ICON_COL + 6.0, rect.center().y);
        ui.painter().with_clip_rect(rect).text(at, egui::Align2::LEFT_CENTER, label, font, ink);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    response
}

/// A 1-pixel vertical line between toolbar groups.
pub fn divider(ui: &mut egui::Ui) {
    let t = theme::t(ui);
    let color = if ui.stack().has_class(theme::RAIL) { t.rail_tool } else { t.separator_hex };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(13.0, 18.0), egui::Sense::hover());
    ui.painter().line_segment([rect.center_top(), rect.center_bottom()], egui::Stroke::new(1.0, color));
}

fn line(message: String, level: Level) -> LogLine {
    LogLine { time: chrono::Local::now().format("%H:%M:%S").to_string(), group: String::new(), message, level }
}

fn root_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(w)) => w.hwnd.get(),
        _ => 0,
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.dirty && self.project.action_count() > 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::Unsaved(After::Quit));
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            }
        }
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // only on change: setting the title wakes the window, which would repaint forever
        let title = self.title();
        if title != self.shown_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.shown_title = title;
        }
        let before = self.project.clone();
        self.shortcuts(&ctx);

        let t = theme::t(ui);
        let bar = |fill: egui::Color32| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 4));
        // the screen starts with the three-colour strip
        egui::Panel::top("strip").exact_size(3.0).frame(egui::Frame::new()).show(ui, |ui| {
            let rect = ui.max_rect();
            let third = rect.width() / 3.0;
            for (i, color) in [egui::Color32::from_rgb(0xff, 0x00, 0xf0), t.accent, egui::Color32::from_rgb(0x00, 0xff, 0xa2)].into_iter().enumerate() {
                let x = rect.left() + third * i as f32;
                ui.painter().rect_filled(egui::Rect::from_x_y_ranges(x..=x + third + 1.0, rect.y_range()), 0, color);
            }
        });
        let rail = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.scope_builder(egui::UiBuilder::new().with_class(theme::RAIL), |ui| {
                ui.visuals_mut().widgets.hovered.weak_bg_fill = t.rail_hover;
                ui.visuals_mut().widgets.open.weak_bg_fill = t.rail_hover;
                ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;
                ui.visuals_mut().widgets.open.bg_stroke = egui::Stroke::NONE;
                add(ui)
            });
        };
        egui::Panel::top("menu").frame(bar(t.sidebar).inner_margin(egui::Margin { left: 8, right: 12, top: 2, bottom: 0 })).show(ui, |ui| {
            rail(ui, &mut |ui| self.menu_bar(ui));
        });
        egui::Panel::top("toolbar").frame(bar(t.sidebar).inner_margin(egui::Margin::symmetric(12, 5))).show(ui, |ui| rail(ui, &mut |ui| self.toolbar(ui)));
        egui::Panel::bottom("status").exact_size(theme::ROW).frame(bar(t.window)).show(ui, |ui| self.status_bar(ui));
        let nav_width = if self.config.bool("nav_collapsed") { 52.0 } else { 160.0 };
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(nav_width)
            .frame(egui::Frame::new().fill(t.sidebar).inner_margin(egui::Margin::symmetric(8, 4)))
            .show(ui, |ui| rail(ui, &mut |ui| self.nav(ui)));
        // the script page splits itself into panels edge to edge; the others get a margin
        let margin = if self.page == Page::Script { egui::Margin::ZERO } else { egui::Margin { left: 20, right: 20, top: 12, bottom: 8 } };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.content).inner_margin(margin)).show(ui, |ui| match self.page {
            Page::Script => editor::page(self, ui),
            Page::Flow => flow::page(self, ui),
            Page::Schedule => pages::schedule(self, ui),
            Page::Loadout => pages::loadout(self, ui),
            Page::Images => pages::images(self, ui),
            Page::Console => pages::console(self, ui),
            Page::Settings => pages::settings(self, ui),
            Page::Help => pages::help(self, ui),
        });
        self.show_toast(&ctx);
        self.dialogs(&ctx);
        overlay::show(self, &ctx);

        // one undo step per change; typing in one field counts as one change
        if self.project != before {
            let focus = ctx.memory(|m| m.focused());
            if focus.is_none() || focus != self.edit_focus {
                self.undo.push(before);
                if self.undo.len() > 100 {
                    self.undo.remove(0);
                }
                self.redo.clear();
            }
            self.edit_focus = focus;
            self.dirty = true;
            self.session_dirty = true;
        } else if ctx.memory(|m| m.focused()).is_none() {
            self.edit_focus = None;
        }
    }

    fn on_exit(&mut self) {
        self.engine.shutdown(Duration::from_secs(4));
        storage::save_session(&self.project, &mut self.config);
        self.config.save();
    }
}
