//! The Script page: groups and functions, the block tree, the inspector
//! and the block library.

use super::{App, Confirmed, Dialog, SnipPurpose, level_color, theme};
use crate::actions::{self, Block, Kind, Param, Spec, get_spec};
use crate::engine::Level;
use crate::i18n::{fmt, tr};
use crate::model::{Action, Group, as_f64, value_text};
use crate::{targets, win};
use eframe::egui::{self, Color32, RichText, class::HasClasses as _};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Branch {
    Main,
    Init,
    Body,
    Else,
    Elif(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Step {
    pub branch: Branch,
    pub index: usize,
}

pub type Loc = Vec<Step>;

#[derive(Clone, Debug, PartialEq)]
pub enum Sel {
    Block(Loc),
    /// the condition of an else-if branch of the block at `Loc`
    Elif(Loc, usize),
    /// the end of a list: `parent` (empty = top level) and which list
    Slot(Loc, Branch),
}

// ---------------------------------------------------------------------------
// tree addressing
// ---------------------------------------------------------------------------

fn list_mut<'a>(group: &'a mut Group, parent: &[Step], branch: &Branch) -> Option<&'a mut Vec<Action>> {
    if parent.is_empty() {
        return match branch {
            Branch::Main => Some(&mut group.actions),
            Branch::Init => Some(&mut group.init_actions),
            _ => None,
        };
    }
    let action = get_mut(group, parent)?;
    match branch {
        Branch::Body => Some(&mut action.children),
        Branch::Else => Some(&mut action.else_children),
        Branch::Elif(n) => action.elifs.get_mut(*n).map(|e| &mut e.children),
        _ => None,
    }
}

fn get_mut<'a>(group: &'a mut Group, loc: &[Step]) -> Option<&'a mut Action> {
    let (last, parent) = loc.split_last()?;
    list_mut(group, parent, &last.branch)?.get_mut(last.index)
}

fn sel_action_mut<'a>(group: &'a mut Group, sel: &Sel) -> Option<&'a mut Action> {
    match sel {
        Sel::Block(loc) => get_mut(group, loc),
        Sel::Elif(loc, n) => get_mut(group, loc)?.elifs.get_mut(*n),
        Sel::Slot(..) => None,
    }
}

/// The path the engine reports for a location ("1/c/0/e/2", "i/0").
pub fn engine_path(loc: &[Step]) -> String {
    let mut out = String::new();
    for step in loc {
        match &step.branch {
            Branch::Main => {}
            Branch::Init => out.push_str("i/"),
            Branch::Body => out.push_str("/c/"),
            Branch::Else => out.push_str("/e/"),
            Branch::Elif(n) => out.push_str(&format!("/b{n}/")),
        }
        out.push_str(&step.index.to_string());
    }
    out
}

fn with(loc: &[Step], branch: Branch, index: usize) -> Loc {
    let mut out = loc.to_vec();
    out.push(Step { branch, index });
    out
}

/// What is being dragged over the script.
#[derive(Clone, Debug)]
pub enum Drag {
    Blocks(Vec<Loc>),
    /// a block from the library
    New(&'static str),
}

/// Where a drop goes: list `branch` of `parent`, before `index`.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    parent: Loc,
    branch: Branch,
    index: usize,
    /// the insertion line: y, x from, x to
    line: (f32, f32, f32),
}

const MOVED: &str = "\u{0}moved";

fn purge(actions: &mut Vec<Action>) {
    actions.retain(|a| a.key != MOVED);
    for action in actions {
        purge(&mut action.children);
        purge(&mut action.else_children);
        for elif in &mut action.elifs {
            purge(&mut elif.children);
        }
    }
}

/// `locs` in tree order without the ones inside another of them.
fn outermost(mut locs: Vec<Loc>) -> Vec<Loc> {
    locs.sort();
    locs.dedup();
    let all = locs.clone();
    locs.retain(|l| !all.iter().any(|o| o.len() < l.len() && l.starts_with(o)));
    locs
}

/// Take the blocks at `locs` out of the group (in tree order). Placeholders
/// keep every other location valid until `purge`.
fn take_out(group: &mut Group, locs: &[Loc]) -> Vec<Action> {
    locs.iter().filter_map(|l| get_mut(group, l).map(|a| std::mem::replace(a, Action::new(MOVED, vec![])))).collect()
}

/// Where `target` ends up once the blocks at `removed` are gone.
fn shift_target(target: &Loc, removed: &[Loc]) -> Loc {
    let mut out = target.clone();
    for k in 0..target.len() {
        let gone = removed
            .iter()
            .filter(|r| r.len() == k + 1 && r[..k] == target[..k] && r[k].branch == target[k].branch && r[k].index < target[k].index)
            .count();
        out[k].index -= gone;
    }
    out
}

/// Put `actions` at `target`, drop the placeholders of `removed`; returns the new locations.
fn drop_into(group: &mut Group, target: &Target, actions: Vec<Action>, removed: &[Loc]) -> Vec<Loc> {
    if target.parent.is_empty() && target.branch == Branch::Init {
        group.has_init = true;
    }
    let count = actions.len();
    let mut at = target.index;
    if let Some(list) = list_mut(group, &target.parent, &target.branch) {
        at = at.min(list.len());
        list.splice(at..at, actions);
    }
    purge(&mut group.actions);
    purge(&mut group.init_actions);
    let first = shift_target(&with(&target.parent, target.branch.clone(), at), removed);
    let (last, parent) = first.split_last().unwrap();
    (0..count).map(|i| with(parent, last.branch.clone(), last.index + i)).collect()
}

/// The primary selection plus the extra ones, outermost only.
fn selected_locs(app: &App) -> Vec<Loc> {
    let mut locs = app.extra.clone();
    if let Some(Sel::Block(loc)) = &app.selection {
        locs.push(loc.clone());
    }
    outermost(locs)
}

fn select_locs(app: &mut App, mut locs: Vec<Loc>) {
    if locs.is_empty() {
        return;
    }
    let primary = locs.remove(0);
    app.selection = Some(Sel::Block(primary));
    app.extra = locs;
}

// ---------------------------------------------------------------------------
// edits used from elsewhere
// ---------------------------------------------------------------------------

/// Write a screen point into the selected block's n-th point pair.
pub fn set_point(app: &mut App, sel: &Sel, point: usize, x: i32, y: i32) -> bool {
    let current = app.current;
    let Some(group) = app.project.groups.get_mut(current) else { return false };
    let Some(action) = sel_action_mut(group, sel) else { return false };
    let Some(spec) = get_spec(&action.key) else { return false };
    let Some(&(xi, yi)) = spec.points.get(point) else { return false };
    let mut params = spec.normalize(&action.params);
    params[xi] = json!(x);
    params[yi] = json!(y);
    action.params = params;
    true
}

pub fn set_point_at(app: &mut App, sel: &Sel, xi: usize, yi: usize, x: i32, y: i32) {
    let current = app.current;
    let Some(group) = app.project.groups.get_mut(current) else { return };
    let Some(action) = sel_action_mut(group, sel) else { return };
    let Some(spec) = get_spec(&action.key) else { return };
    let mut params = spec.normalize(&action.params);
    if xi < params.len() && yi < params.len() {
        params[xi] = json!(x);
        params[yi] = json!(y);
        action.params = params;
    }
}

pub fn set_param(app: &mut App, group: usize, sel: &Sel, index: usize, value: Value) {
    let Some(group) = app.project.groups.get_mut(group) else { return };
    let Some(action) = sel_action_mut(group, sel) else { return };
    let Some(spec) = get_spec(&action.key) else { return };
    let mut params = spec.normalize(&action.params);
    if index < params.len() {
        params[index] = value;
        action.params = params;
    }
}

/// Put blocks at the insertion point (after the selection) and select them.
pub fn insert_actions(app: &mut App, actions: Vec<Action>) {
    let count = actions.len();
    insert(app, actions);
    if let Some(Sel::Block(last)) = app.selection.clone() {
        let (end, parent) = last.split_last().unwrap();
        let start = (end.index + 1).saturating_sub(count);
        select_locs(app, (start..=end.index).map(|i| with(parent, end.branch.clone(), i)).collect());
    }
}

pub fn delete_group(app: &mut App, index: usize) {
    if index >= app.project.groups.len() {
        return;
    }
    let removed = app.project.remove_group(index);
    if app.project.groups.is_empty() {
        app.project.groups.push(Group::new("Main"));
    }
    app.current = app.current.min(app.project.groups.len() - 1);
    app.selection = None;
    let _ = removed;
    app.toast(tr("Group deleted"), Level::Info);
}

// ---------------------------------------------------------------------------
// block operations
// ---------------------------------------------------------------------------

enum Op {
    Select(Sel),
    /// a click with Ctrl (add / remove) or Shift (range)
    Extend(Loc, bool),
    StartDrag(Loc),
    Toggle(Sel),
    Delete,
    Duplicate,
    Up,
    Down,
    Indent,
    Outdent,
    Copy,
    Cut,
    Paste,
    AddElif(Loc),
    ToggleElse(Loc),
    Insert(&'static str),
}

/// Where a new block goes: after the selected block, or at a slot.
fn insert_point(app: &App) -> (Loc, Branch, Option<usize>) {
    match &app.selection {
        Some(Sel::Block(loc)) => {
            let (last, parent) = loc.split_last().unwrap();
            (parent.to_vec(), last.branch.clone(), Some(last.index + 1))
        }
        Some(Sel::Elif(loc, n)) => (loc.clone(), Branch::Elif(*n), None),
        Some(Sel::Slot(parent, branch)) => (parent.clone(), branch.clone(), None),
        None => (vec![], Branch::Main, None),
    }
}

fn insert(app: &mut App, actions: Vec<Action>) {
    let (parent, branch, index) = insert_point(app);
    let current = app.current;
    let Some(group) = app.project.groups.get_mut(current) else { return };
    if branch == Branch::Init {
        group.has_init = true;
    }
    let Some(list) = list_mut(group, &parent, &branch) else { return };
    let mut at = index.unwrap_or(list.len()).min(list.len());
    let count = actions.len();
    for action in actions {
        list.insert(at, action);
        at += 1;
    }
    if count > 0 {
        app.selection = Some(Sel::Block(with(&parent, branch, at - 1)));
    }
}

fn new_action(key: &str, app: &App) -> Action {
    let spec = get_spec(key).unwrap();
    let mut params = spec.defaults();
    // new image blocks start from the preferred match level
    for (i, p) in spec.params.iter().enumerate() {
        if p.name == "Match" {
            params[i] = json!(app.config.float("default_threshold").clamp(0.3, 1.0));
        }
    }
    Action::new(key, params)
}

fn apply(app: &mut App, op: Op) {
    let current = app.current;
    let many = selected_locs(app);
    match op {
        Op::Select(sel) => {
            app.selection = Some(sel);
            app.extra.clear();
        }
        Op::Extend(loc, range) => extend(app, loc, range),
        Op::StartDrag(loc) => {
            let locs = if many.contains(&loc) { many } else { vec![loc] };
            app.dragging = Some(Drag::Blocks(locs));
        }
        Op::Toggle(Sel::Block(loc)) if many.len() > 1 && many.contains(&loc) => {
            let group = &mut app.project.groups[current];
            let on = !get_mut(group, &loc).is_some_and(|a| a.enabled);
            for loc in &many {
                if let Some(action) = get_mut(group, loc) {
                    action.enabled = on;
                }
            }
        }
        Op::Toggle(sel) => {
            if let Some(action) = app.project.groups.get_mut(current).and_then(|g| sel_action_mut(g, &sel)) {
                action.enabled = !action.enabled;
            }
        }
        Op::Copy if many.len() > 1 => {
            let group = &mut app.project.groups[current];
            app.clipboard = many.iter().filter_map(|l| get_mut(group, l).map(|a| a.clone())).collect();
            app.clipboard_fresh = true;
            app.toast(fmt("Copied %d block(s)", &[&many.len()]), Level::Info);
        }
        Op::Cut => {
            apply(app, Op::Copy);
            apply(app, Op::Delete);
        }
        Op::Delete if many.len() > 1 => {
            let group = &mut app.project.groups[current];
            take_out(group, &many);
            purge(&mut group.actions);
            purge(&mut group.init_actions);
            app.extra.clear();
            app.selection = None;
            app.toast(fmt("Deleted %d block(s)", &[&many.len()]), Level::Info);
        }
        Op::Insert(key) => {
            let action = new_action(key, app);
            insert(app, vec![action]);
        }
        Op::AddElif(loc) => {
            if let Some(action) = app.project.groups.get_mut(current).and_then(|g| get_mut(g, &loc)) {
                let key = if actions::CONDITION_KEYS.contains(&action.key.as_str()) { action.key.clone() } else { "if_var".into() };
                let spec = get_spec(&key).unwrap();
                action.elifs.push(Action::new(&key, spec.defaults()));
                let n = action.elifs.len() - 1;
                app.selection = Some(Sel::Elif(loc, n));
            }
        }
        Op::ToggleElse(loc) => {
            if let Some(action) = app.project.groups.get_mut(current).and_then(|g| get_mut(g, &loc)) {
                action.has_else = !action.has_else;
            }
        }
        Op::Paste => {
            let blocks = app.clipboard.clone();
            insert_actions(app, blocks);
        }
        _ => {
            // moves and indents work on the primary block alone
            app.extra.clear();
            block_op(app, op);
        }
    }
}

fn extend(app: &mut App, loc: Loc, range: bool) {
    let Some(Sel::Block(anchor)) = app.selection.clone() else {
        app.selection = Some(Sel::Block(loc));
        app.extra.clear();
        return;
    };
    if !range {
        if anchor == loc {
            // the primary leaves: the next one leads
            if !app.extra.is_empty() {
                let next = app.extra.remove(0);
                app.selection = Some(Sel::Block(next));
            }
        } else if let Some(at) = app.extra.iter().position(|l| *l == loc) {
            app.extra.remove(at);
        } else {
            app.extra.push(loc);
        }
        return;
    }
    // a range runs along one list
    let (a, a_parent) = anchor.split_last().unwrap();
    let (b, b_parent) = loc.split_last().unwrap();
    if a_parent != b_parent || a.branch != b.branch {
        app.selection = Some(Sel::Block(loc));
        app.extra.clear();
        return;
    }
    let (from, to) = (a.index.min(b.index), a.index.max(b.index));
    app.extra = (from..=to).filter(|i| *i != a.index).map(|i| with(a_parent, a.branch.clone(), i)).collect();
}

/// Finish a drag: move the dragged blocks, or add the library block, at `target`.
fn finish_drag(app: &mut App, drag: Drag, target: Option<Target>) {
    let Some(target) = target else { return };
    let current = app.current;
    match drag {
        Drag::New(key) => {
            let action = new_action(key, app);
            let group = &mut app.project.groups[current];
            let locs = drop_into(group, &target, vec![action], &[]);
            select_locs(app, locs);
        }
        Drag::Blocks(locs) => {
            let locs = outermost(locs);
            let into = with(&target.parent, target.branch.clone(), target.index);
            // never into itself
            if locs.iter().any(|l| into.len() > l.len() && into.starts_with(l)) {
                return;
            }
            let group = &mut app.project.groups[current];
            let moved = take_out(group, &locs);
            let new = drop_into(group, &target, moved, &locs);
            select_locs(app, new);
        }
    }
}

fn block_op(app: &mut App, op: Op) {
    let current = app.current;
    let selection = app.selection.clone();
    if let (Op::Delete, Some(Sel::Elif(loc, n))) = (&op, &selection) {
        if let Some(action) = app.project.groups.get_mut(current).and_then(|g| get_mut(g, loc)) {
            if *n < action.elifs.len() {
                action.elifs.remove(*n);
            }
            app.selection = Some(Sel::Block(loc.clone()));
        }
        return;
    }
    let Some(Sel::Block(loc)) = selection else { return };
    let (last, parent) = loc.split_last().unwrap();
    let (index, branch) = (last.index, last.branch.clone());
    let Some(group) = app.project.groups.get_mut(current) else { return };
    let Some(list) = list_mut(group, parent, &branch) else { return };
    if index >= list.len() {
        return;
    }
    match op {
        Op::Copy => {
            app.clipboard = vec![list[index].clone()];
            app.clipboard_fresh = true;
            app.toast(fmt("Copied %d block(s)", &[&1]), Level::Info);
        }
        Op::Delete => {
            list.remove(index);
            app.selection = if list.is_empty() {
                Some(Sel::Slot(parent.to_vec(), branch))
            } else {
                Some(Sel::Block(with(parent, branch, index.min(list.len() - 1))))
            };
        }
        Op::Duplicate => {
            let copy = list[index].clone();
            list.insert(index + 1, copy);
            app.selection = Some(Sel::Block(with(parent, branch, index + 1)));
        }
        Op::Up if index > 0 => {
            list.swap(index, index - 1);
            app.selection = Some(Sel::Block(with(parent, branch, index - 1)));
        }
        Op::Down if index + 1 < list.len() => {
            list.swap(index, index + 1);
            app.selection = Some(Sel::Block(with(parent, branch, index + 1)));
        }
        Op::Indent if index > 0 && get_spec(&list[index - 1].key).is_some_and(Spec::is_block) => {
            let action = list.remove(index);
            let target = &mut list[index - 1].children;
            target.push(action);
            let at = target.len() - 1;
            let mut new = with(parent, branch, index - 1);
            new.push(Step { branch: Branch::Body, index: at });
            app.selection = Some(Sel::Block(new));
        }
        Op::Outdent if !parent.is_empty() => {
            let action = list.remove(index);
            let (owner, grand) = parent.split_last().unwrap();
            if let Some(outer) = list_mut(group, grand, &owner.branch) {
                outer.insert(owner.index + 1, action);
                app.selection = Some(Sel::Block(with(grand, owner.branch.clone(), owner.index + 1)));
            }
        }
        _ => {}
    }
}

pub fn shortcuts(app: &mut App, ctx: &egui::Context) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    let pressed = |mods: Modifiers, key: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(mods, key)));
    let ops = [
        (Modifiers::NONE, Key::Delete, 0),
        (Modifiers::COMMAND, Key::D, 1),
        (Modifiers::ALT, Key::ArrowUp, 2),
        (Modifiers::ALT, Key::ArrowDown, 3),
        (Modifiers::NONE, Key::Tab, 4),
        (Modifiers::SHIFT, Key::Tab, 5),
    ];
    for (mods, key, which) in ops {
        if pressed(mods, key) {
            let op = match which {
                0 => Op::Delete,
                1 => Op::Duplicate,
                2 => Op::Up,
                3 => Op::Down,
                4 => Op::Indent,
                _ => Op::Outdent,
            };
            apply(app, op);
        }
    }
    // Ctrl+C / X / V come as clipboard events (the text fields have the focus check above)
    let events = ctx.input(|i| i.events.clone());
    for event in events {
        match event {
            egui::Event::Copy => apply(app, Op::Copy),
            egui::Event::Cut => apply(app, Op::Cut),
            egui::Event::Paste(_) if !app.clipboard.is_empty() => apply(app, Op::Paste),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// page
// ---------------------------------------------------------------------------

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let t = theme::t(ui);
    let pad = egui::Frame::new().fill(t.content).inner_margin(egui::Margin::symmetric(16, 12));
    egui::Panel::left("groups").resizable(true).default_size(200.0).frame(pad).show(ui, |ui| groups(app, ui));
    egui::Panel::right("side").resizable(true).default_size(340.0).frame(egui::Frame::new().fill(t.content)).show(ui, |ui| {
        // the inspector keeps its own share below the library: however many fields
        // a block has, it scrolls inside and never pushes the library around
        let half = (ui.available_height() * 0.5).max(160.0);
        egui::Panel::bottom("inspector")
            .resizable(true)
            .default_size(half)
            .min_size(120.0)
            .frame(egui::Frame::new().fill(t.content))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("inspector-scroll").auto_shrink([false, false]).show(ui, |ui| {
                    theme::group_box(ui, |ui| inspector(app, ui));
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.content)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("library-scroll").auto_shrink([false, false]).show(ui, |ui| {
                theme::group_box(ui, |ui| library(app, ui));
            });
        });
    });
    egui::CentralPanel::default().frame(pad).show(ui, |ui| script(app, ui));
}

fn running_dot(app: &App, name: &str, t: &theme::Tokens) -> Option<Color32> {
    let status = app.engine.status(name)?;
    Some(match status.state {
        "paused" | "stopping" => t.orange,
        "waiting" => t.blue,
        _ => t.green,
    })
}

fn groups(app: &mut App, ui: &mut egui::Ui) {
    // many groups: the list scrolls, and each section folds away
    egui::ScrollArea::vertical().id_salt("group-list").auto_shrink([false, false]).show(ui, |ui| group_sections(app, ui));
}

fn group_sections(app: &mut App, ui: &mut egui::Ui) {
    for functions in [false, true] {
        let key = if functions { "functions_folded" } else { "groups_folded" };
        let folded = app.config.bool(key);
        ui.horizontal(|ui| {
            let (glyph, tip) = if folded { ("▸", tr("Expand")) } else { ("▾", tr("Collapse")) };
            let title = if functions { tr("Functions") } else { tr("Groups") };
            let toggle = theme::icon(ui, glyph, &tip, true);
            let header = ui.add(egui::Label::new(theme::headline(&title)).sense(egui::Sense::click()));
            if toggle.clicked() || header.clicked() {
                app.config.set(key, serde_json::json!(!folded));
                app.config.save();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon(ui, "＋", &if functions { tr("New function") } else { tr("New group") }, true).clicked() {
                    let group = if functions { Group::function(&tr("Function")) } else { Group::new(&tr("Group")) };
                    let index = app.project.add_group(group, None);
                    app.current = index;
                    app.selection = None;
                    let name = app.project.groups[index].name.clone();
                    app.rename = Some((index, name));
                }
            });
        });
        if folded {
            ui.add_space(8.0);
            continue;
        }
        let mut index = 0;
        while index < app.project.groups.len() {
            if app.project.groups[index].is_function != functions {
                index += 1;
                continue;
            }
            group_row(app, ui, index);
            index += 1;
        }
        ui.add_space(8.0);
    }
}

fn group_row(app: &mut App, ui: &mut egui::Ui, index: usize) {
    if let Some((rename_index, text)) = &mut app.rename {
        if *rename_index == index {
            let response = ui.add(egui::TextEdit::singleline(text).id_salt(("rename", index)).desired_width(f32::INFINITY));
            // focus once: grabbing it every frame meant Enter or a click elsewhere could never end the edit
            let started = response.id.with("started");
            if !ui.data(|d| d.get_temp::<bool>(started).unwrap_or(false)) {
                response.request_focus();
                ui.data_mut(|d| d.insert_temp(started, true));
            }
            if response.lost_focus() {
                let new = text.clone();
                if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    app.project.rename_group(index, &new);
                }
                app.rename = None;
                ui.data_mut(|d| d.remove::<bool>(started));
            }
            return;
        }
    }
    let selected = index == app.current;
    let group = &app.project.groups[index];
    let name = group.name.clone();
    let mut enabled = group.enabled;
    let is_function = group.is_function;
    let dot = running_dot(app, &name, &theme::t(ui));
    let response = ui
        .horizontal(|ui| {
            if !is_function && enable_mark(ui, &mut enabled).on_hover_text(tr("Included in Run all")).changed() {
                app.project.groups[index].enabled = enabled;
            }
            if let Some(color) = dot {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0, color);
            }
            let text = if is_function { format!("ƒ {name}") } else { name.clone() };
            let width = ui.available_width();
            ui.add(egui::Button::selectable(selected, text).with_class(theme::NAV).right_text("").truncate().min_size(egui::vec2(width, 0.0)))
        })
        .inner;
    if response.clicked() && !selected {
        app.current = index;
        app.selection = None;
    }
    if response.double_clicked() {
        app.rename = Some((index, name.clone()));
    }
    response.on_hover_text(app.project.groups[index].summary()).context_menu(|ui| {
        if ui.button(tr("Rename")).clicked() {
            app.rename = Some((index, name.clone()));
            ui.close();
        }
        if !is_function && ui.add_enabled(!app.busy(), egui::Button::new(tr("Run this group"))).clicked() {
            app.current = index;
            app.start_selected();
            ui.close();
        }
        if ui.button(tr("Duplicate")).clicked() {
            let mut copy = app.project.groups[index].clone();
            copy.name = format!("{} {}", copy.name, tr("copy"));
            app.current = app.project.add_group(copy, Some(index + 1));
            ui.close();
        }
        if ui.add_enabled(index > 0, egui::Button::new(tr("Move up"))).clicked() {
            app.project.groups.swap(index, index - 1);
            app.current = index - 1;
            ui.close();
        }
        if ui.add_enabled(index + 1 < app.project.groups.len(), egui::Button::new(tr("Move down"))).clicked() {
            app.project.groups.swap(index, index + 1);
            app.current = index + 1;
            ui.close();
        }
        ui.separator();
        if ui.button(tr("Delete")).clicked() {
            app.dialog = Some(Dialog::Confirm { text: fmt("Delete “%s”?", &[&name]), action: Confirmed::DeleteGroup(index) });
            ui.close();
        }
    });
}

/// Whether a group is part of Run all: a filled square (in) or an empty one (out).
fn enable_mark(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(theme::ROW, theme::ROW), egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = theme::t(ui);
    let (fill, edge) = if *on {
        (t.accent_soft, t.accent)
    } else {
        (t.window, if response.hovered() { t.secondary } else { t.separator_hex })
    };
    ui.painter().rect(rect, 0, fill, egui::Stroke::new(1.5, edge), egui::StrokeKind::Inside);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, tr("Included in Run all")));
    response
}

fn script(app: &mut App, ui: &mut egui::Ui) {
    let current = app.current.min(app.project.groups.len().saturating_sub(1));
    app.current = current;
    let Some(group) = app.project.groups.get_mut(current) else { return };
    // two rows: the name, then the group's settings (wrapping when narrow)
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&group.name).size(18.0).family(theme::bold_family()));
        if group.is_function {
            ui.label(RichText::new(tr("Function")).color(theme::t(ui).secondary));
        }
    });
    ui.horizontal_wrapped(|ui| {
        if group.is_function {
            return;
        }
        // -1 repeats forever; 0 is skipped over (dragging down from 1 lands on -1)
        ui.label(RichText::new(tr("Repeat")).color(theme::t(ui).secondary)).on_hover_text(tr("-1 repeats forever"));
        let before = group.repeat;
        ui.spacing_mut().interact_size.x = 100.0;
        let forever = tr("Forever");
        let times = tr(" times");
        ui.add(
            egui::DragValue::new(&mut group.repeat)
                .range(-1..=999_999)
                .custom_formatter(move |v, _| if v < 0.0 { forever.clone() } else { format!("{v}{times}") }),
        )
        .on_hover_text(tr("-1 repeats forever"));
        if group.repeat == 0 {
            group.repeat = if before > 0 { -1 } else { 1 };
        }
        ui.add_space(8.0);
        ui.label(RichText::new(tr("Interval")).color(theme::t(ui).secondary));
        ui.spacing_mut().interact_size.x = 110.0;
        ui.add(egui::DragValue::new(&mut group.interval).range(0..=86_400_000).speed(10).suffix(" ms"));
        ui.add_space(8.0);
        ui.label(RichText::new(tr("Initialize")).color(theme::t(ui).secondary)).on_hover_text(tr("Blocks that run once, before the first pass."));
        theme::switch(ui, &mut group.has_init);
    });
    ui.add_space(4.0);
    ui.separator();

    let running = app.engine.status(&app.project.groups[current].name);
    let live = running.as_ref().map(|s| s.current_path.clone()).unwrap_or_default();
    // extra selections go stale after edits elsewhere
    if !matches!(app.selection, Some(Sel::Block(_))) {
        app.extra.clear();
    }
    let group = &mut app.project.groups[current];
    app.extra.retain(|l| get_mut(group, l).is_some());
    let mut ops: Vec<Op> = vec![];
    let tokens = theme::t(ui);
    let pointer = ui.ctx().pointer_latest_pos();
    let target = std::cell::RefCell::new(None);
    let selected = selected_locs(app);
    egui::ScrollArea::vertical().id_salt("tree").auto_shrink([false, false]).show(ui, |ui| {
        let group = &app.project.groups[current];
        let view = TreeView {
            selection: &app.selection,
            selected: &selected,
            live: &live,
            t: tokens,
            dragging: if app.dragging.is_some() { pointer } else { None },
            target: &target,
            can_paste: !app.clipboard.is_empty(),
        };
        if group.has_init && !group.is_function {
            theme::section(ui, &tr("Initialize — runs once"));
            view.list(ui, &group.init_actions, &[], Branch::Init, 0, &mut ops);
            theme::section(ui, &tr("Loop"));
        }
        view.list(ui, &group.actions, &[], Branch::Main, 0, &mut ops);
    });
    for op in ops {
        apply(app, op);
    }
    drag_feedback(app, ui, target.into_inner());
}

fn drag_feedback(app: &mut App, ui: &mut egui::Ui, target: Option<Target>) {
    let Some(drag) = app.dragging.clone() else { return };
    let t = theme::t(ui);
    let (released, cancel) = ui.input(|i| (!i.pointer.primary_down(), i.key_pressed(egui::Key::Escape)));
    if cancel {
        app.dragging = None;
        return;
    }
    if released {
        app.dragging = None;
        finish_drag(app, drag, target);
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag")));
    if let Some(target) = &target {
        let (y, x0, x1) = target.line;
        painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], egui::Stroke::new(2.0, t.accent));
        painter.circle_stroke(egui::pos2(x0, y), 3.5, egui::Stroke::new(2.0, t.accent));
    }
    if let Some(pos) = ui.ctx().pointer_latest_pos() {
        let text = match &drag {
            Drag::New(key) => tr(get_spec(key).map(|s| s.label).unwrap_or(key)),
            Drag::Blocks(locs) => fmt("%d block(s)", &[&locs.len()]),
        };
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(13.0), t.on_accent);
        let rect = egui::Rect::from_min_size(pos + egui::vec2(14.0, 6.0), galley.size() + egui::vec2(20.0, 10.0));
        painter.rect_filled(rect, 0, t.accent);
        painter.galley(rect.min + egui::vec2(10.0, 5.0), galley, t.on_accent);
    }
    ui.ctx().request_repaint();
}

struct TreeView<'a> {
    selection: &'a Option<Sel>,
    /// every selected block (primary and extra)
    selected: &'a [Loc],
    live: &'a str,
    t: theme::Tokens,
    /// the pointer, while something is dragged
    dragging: Option<egui::Pos2>,
    target: &'a std::cell::RefCell<Option<Target>>,
    can_paste: bool,
}

/// The icon a block shows before its text.
pub fn block_icon(key: &str) -> &'static str {
    let Some(spec) = get_spec(key) else { return "note" };
    match (spec.block, key, spec.category) {
        (Block::If, ..) => "branch",
        (Block::Loop | Block::While, ..) => "loop",
        (_, "break", _) => "exit",
        (_, "stop_group", _) => "stop_circle",
        (_, "noop", _) => "blank",
        (_, _, "Timing") => "schedule",
        (_, _, "Mouse") => "mouse",
        (_, _, "Keyboard") => "keyboard",
        (_, _, "Variable") => "variable",
        (_, _, "Function") => "call",
        _ => "note",
    }
}

/// Block categories in the system palette (§1.1).
pub fn category_color(category: &str, dark: bool) -> Color32 {
    let t = theme::tokens(dark, Color32::GRAY);
    match category {
        "Control" => t.orange,
        "Timing" => t.purple,
        "Mouse" => t.blue,
        "Keyboard" => t.teal,
        "Variable" => if dark { Color32::from_rgb(0xff, 0x37, 0x5f) } else { Color32::from_rgb(0xff, 0x2d, 0x55) },
        "Function" => t.green,
        _ => t.gray,
    }
}

impl TreeView<'_> {
    fn list(&self, ui: &mut egui::Ui, actions: &[Action], parent: &[Step], branch: Branch, depth: usize, ops: &mut Vec<Op>) {
        if actions.is_empty() {
            let sel = Sel::Slot(parent.to_vec(), branch.clone());
            let selected = self.selection.as_ref() == Some(&sel);
            let row = ui.horizontal(|ui| {
                ui.add_space(depth as f32 * 22.0 + 6.0);
                let text = RichText::new(format!("＋ {}", tr("Insert here"))).color(self.t.tertiary);
                let width = ui.available_width();
                if ui.add(egui::Button::selectable(selected, text).frame(false).min_size(egui::vec2(width, theme::ROW))).clicked() {
                    ops.push(Op::Select(sel));
                }
            });
            self.drop_zone(ui, row.response.rect, parent, &branch, 0, depth, false);
            return;
        }
        for (index, action) in actions.iter().enumerate() {
            let loc = with(parent, branch.clone(), index);
            let rect = self.row(ui, action, Sel::Block(loc.clone()), &engine_path(&loc), depth, None, ops);
            let head = rect;
            let container = get_spec(&action.key).is_some_and(Spec::is_block);
            self.drop_zone(ui, rect, parent, &branch, index, depth, container);
            let Some(spec) = get_spec(&action.key) else { continue };
            if !spec.is_block() {
                continue;
            }
            self.list(ui, &action.children, &loc, Branch::Body, depth + 1, ops);
            if spec.block == Block::If {
                for (n, branch_action) in action.elifs.iter().enumerate() {
                    let path = format!("{}/b{n}", engine_path(&loc));
                    let label = format!("{} {}", tr("Else if"), actions::describe_condition(&branch_action.key, &branch_action.params));
                    self.row(ui, branch_action, Sel::Elif(loc.clone(), n), &path, depth, Some(label), ops);
                    self.list(ui, &branch_action.children, &loc, Branch::Elif(n), depth + 1, ops);
                }
                if action.has_else {
                    self.marker(ui, &tr("Else"), spec.category, depth, &loc, ops);
                    self.list(ui, &action.else_children, &loc, Branch::Else, depth + 1, ops);
                }
            }
            let end = self.marker(ui, &fmt("End · %s", &[&tr(spec.label)]), spec.category, depth, &loc, ops);
            // a guide in the block's colour down the left of everything inside it
            let tint = category_color(spec.category, self.t.dark);
            ui.painter().vline(head.left() + 10.0, head.bottom()..=end.top(), egui::Stroke::new(1.5, tint.gamma_multiply(0.7)));
        }
    }

    /// A row that only marks a place in a container (its Else, its end), in the
    /// container's colour; clicking it selects the container.
    fn marker(&self, ui: &mut egui::Ui, text: &str, category: &str, depth: usize, loc: &Loc, ops: &mut Vec<Op>) -> egui::Rect {
        let tint = category_color(category, self.t.dark);
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 22.0);
            let rich = RichText::new(format!("   {text}")).family(theme::bold_family()).color(tint);
            let width = ui.available_width();
            let hovered = theme::pointed_at(ui);
            let button = egui::Button::new(rich).right_text("").min_size(egui::vec2(width, theme::ROW));
            let response = ui.add(theme::tinted(self.t.content, button, tint, false, hovered));
            theme::block_marks(ui, response.rect, tint, None);
            if response.clicked() {
                ops.push(Op::Select(Sel::Block(loc.clone())));
            }
            response.rect
        })
        .inner
    }

    /// While dragging: is the pointer over this row? The top half drops before
    /// it, the bottom half after it (for a loop / if: as its first child).
    #[allow(clippy::too_many_arguments)]
    fn drop_zone(&self, ui: &egui::Ui, rect: egui::Rect, parent: &[Step], branch: &Branch, index: usize, depth: usize, container: bool) {
        let Some(pointer) = self.dragging else { return };
        let full = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), rect.y_range());
        if !full.expand2(egui::vec2(0.0, ui.spacing().item_spacing.y / 2.0)).contains(pointer) {
            return;
        }
        let x0 = rect.left() + depth as f32 * 22.0;
        let x1 = ui.max_rect().right() - 4.0;
        let target = if pointer.y < rect.center().y {
            Target { parent: parent.to_vec(), branch: branch.clone(), index, line: (rect.top() - 2.0, x0, x1) }
        } else if container {
            Target { parent: with(parent, branch.clone(), index), branch: Branch::Body, index: 0, line: (rect.bottom() + 2.0, x0 + 22.0, x1) }
        } else {
            Target { parent: parent.to_vec(), branch: branch.clone(), index: index + 1, line: (rect.bottom() + 2.0, x0, x1) }
        };
        *self.target.borrow_mut() = Some(target);
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&self, ui: &mut egui::Ui, action: &Action, sel: Sel, path: &str, depth: usize, label: Option<String>, ops: &mut Vec<Op>) -> egui::Rect {
        let spec = get_spec(&action.key);
        let category = spec.map(|s| s.category).unwrap_or("Output");
        let block_loc = match &sel {
            Sel::Block(loc) => Some(loc.clone()),
            _ => None,
        };
        let in_set = block_loc.as_ref().is_some_and(|l| self.selected.contains(l));
        let selected = self.selection.as_ref() == Some(&sel) || in_set;
        let live = !self.live.is_empty() && self.live == path;
        let text = label.unwrap_or_else(|| actions::describe(&action.key, &action.params));
        let t = self.t;
        let tint = category_color(category, t.dark);
        let container = spec.is_some_and(Spec::is_block) || matches!(sel, Sel::Elif(..));
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 22.0);
            let mut rich = RichText::new(theme::with_icon_room(&text));
            if container {
                rich = rich.family(theme::bold_family());
            }
            if !action.enabled {
                rich = rich.strikethrough().color(t.tertiary);
            }
            if spec.is_none() {
                rich = rich.color(t.red);
            }
            // the row runs to the right edge; the note (and the running mark) sit at its end
            let right = match (live, action.note.is_empty()) {
                (true, true) => RichText::new(tr("Running")).color(t.green),
                (true, false) => RichText::new(format!("// {}   {}", action.note, tr("Running"))).color(t.green),
                (false, false) => RichText::new(format!("// {}", action.note)).color(t.secondary).italics(),
                (false, true) => RichText::new(""),
            };
            let width = ui.available_width();
            let mut button = egui::Button::selectable(selected, rich).right_text(right).truncate().min_size(egui::vec2(width, theme::ROW + 4.0));
            let hovered = theme::pointed_at(ui);
            if live {
                // the running block is marked in the script itself
                button = button.with_class(theme::TINTED).fill(t.green.gamma_multiply(0.3)).stroke(egui::Stroke::new(1.5, t.green));
            } else {
                button = theme::tinted(t.content, button, tint, selected, hovered);
            }
            let response = ui.add(button.sense(egui::Sense::click_and_drag()));
            theme::block_marks(ui, response.rect, if live { t.green } else { tint }, Some(block_icon(&action.key)));
            if live {
                response.scroll_to_me(None);
            }
            if response.clicked() {
                let mods = ui.input(|i| i.modifiers);
                match (&block_loc, mods.command, mods.shift) {
                    (Some(loc), true, _) => ops.push(Op::Extend(loc.clone(), false)),
                    (Some(loc), false, true) => ops.push(Op::Extend(loc.clone(), true)),
                    _ => ops.push(Op::Select(sel.clone())),
                }
            }
            if response.double_clicked() {
                ops.push(Op::Toggle(sel.clone()));
            }
            if response.drag_started() {
                if let Some(loc) = &block_loc {
                    ops.push(Op::StartDrag(loc.clone()));
                }
            }
            response.context_menu(|ui| {
                if !in_set {
                    ops.push(Op::Select(sel.clone()));
                }
                let mut item = |ui: &mut egui::Ui, text: &str, op: Op| {
                    if ui.button(tr(text)).clicked() {
                        ops.push(op);
                        ui.close();
                    }
                };
                item(ui, if action.enabled { "Disable" } else { "Enable" }, Op::Toggle(sel.clone()));
                if let Sel::Block(loc) = &sel {
                    if spec.is_some_and(|s| s.block == Block::If) {
                        item(ui, "Add else-if", Op::AddElif(loc.clone()));
                        item(ui, if action.has_else { "Remove Else" } else { "Add Else" }, Op::ToggleElse(loc.clone()));
                    }
                    item(ui, "Duplicate", Op::Duplicate);
                    item(ui, "Cut", Op::Cut);
                    item(ui, "Copy", Op::Copy);
                    if self.can_paste {
                        item(ui, "Paste", Op::Paste);
                    }
                    item(ui, "Move up", Op::Up);
                    item(ui, "Move down", Op::Down);
                    item(ui, "Indent", Op::Indent);
                    item(ui, "Outdent", Op::Outdent);
                }
                ui.separator();
                if ui.add(theme::danger(tr("Delete"))).clicked() {
                    ops.push(Op::Delete);
                    ui.close();
                }
            });
        })
        .response
        .rect
    }
}

// ---------------------------------------------------------------------------
// inspector
// ---------------------------------------------------------------------------

fn inspector(app: &mut App, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let current = app.current;
    let selection = app.selection.clone();
    let action = match &selection {
        Some(sel @ (Sel::Block(_) | Sel::Elif(..))) => {
            app.project.groups.get_mut(current).and_then(|g| sel_action_mut(g, sel)).map(|a| a.clone())
        }
        _ => None,
    };
    let Some(mut action) = action else {
        ui.label(theme::headline(&tr("Inspector")));
        ui.label(RichText::new(tr("Select a block to edit it.")).color(theme::t(ui).secondary));
        return;
    };
    if !app.extra.is_empty() {
        ui.label(theme::headline(&fmt("%d blocks selected", &[&selected_locs(app).len()])));
        return;
    }
    let sel = selection.unwrap();
    let is_elif = matches!(sel, Sel::Elif(..));
    // what the block looks like untouched (padded / coerced params), so
    // merely showing it never counts as an edit
    let mut untouched = action.clone();
    if let Some(spec) = get_spec(&untouched.key) {
        untouched.params = spec.normalize(&untouched.params);
    }
    let Some(spec) = get_spec(&action.key) else {
        ui.colored_label(level_color(Level::Error, ui.visuals().dark_mode), fmt("Unknown action '%s'", &[&action.key]));
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("■").color(category_color(spec.category, ui.visuals().dark_mode)));
        let title = ui.label(theme::headline(&if is_elif { tr("Else if") } else { tr(spec.label) }));
        if !spec.tip.is_empty() {
            title.on_hover_text(tr(spec.tip));
        }
    });

    // variants of the same family (or the condition kinds of an else-if)
    let variants: Vec<(&str, &str)> = if is_elif {
        actions::CONDITION_KEYS.iter().map(|k| (*k, get_spec(k).map(|s| s.label).unwrap_or(k))).collect()
    } else {
        actions::family_of(&action.key).map(|f| f.members.to_vec()).unwrap_or_default()
    };
    if variants.len() > 1 {
        let names: Vec<String> =
            variants.iter().map(|(key, name)| if is_elif { tr(get_spec(key).map(|s| s.label).unwrap_or(key)) } else { tr(name) }).collect();
        // one segmented switch across the panel, every choice equally wide
        let mut index = variants.iter().position(|(key, _)| *key == action.key).unwrap_or(0);
        if theme::segmented(ui, &mut index, &names, true).changed() {
            let key = variants[index].0;
            if action.key != key {
                action.params = actions::convert_params(&action.key, &action.params, key);
                action.key = key.to_string();
            }
        }
    }
    ui.separator();

    let spec = get_spec(&action.key).unwrap();
    let mut params = spec.normalize(&action.params);
    let mut labels: Vec<String> = spec.params.iter().map(|p| tr(p.name)).collect();
    labels.extend([tr("Note"), tr("Enabled")]);
    let mut wide = labels.clone();
    wide.extend(spec.points.iter().map(|(x, y)| format!("{} · {}", labels[*x], labels[*y])));
    let label_w = theme::label_width(ui, &wide);
    let mut index = 0;
    while index < spec.params.len() {
        let param = &spec.params[index];
        // a point's x and y (adjacent params) sit side by side on one row
        if let Some(&(_, yi)) = spec.points.iter().find(|(xi, yi)| *xi == index && *yi == index + 1) {
            let label = format!("{} · {}", labels[index], labels[yi]);
            theme::form_row(ui, label_w, &label, &tr(param.tip), |ui| {
                let gap = ui.spacing().item_spacing.x;
                let half = ((ui.available_width() - gap) / 2.0).floor();
                for i in [index, yi] {
                    ui.allocate_ui_with_layout(egui::vec2(half, theme::ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_max_width(half);
                        param_editor(app, ui, spec, &sel, i, &spec.params[i], &mut params[i], current);
                    });
                }
            });
            index += 2;
            continue;
        }
        theme::form_row(ui, label_w, &labels[index], &tr(param.tip), |ui| {
            ui.vertical(|ui| param_editor(app, ui, spec, &sel, index, param, &mut params[index], current));
        });
        index += 1;
    }
    theme::form_row(ui, label_w, &tr("Note"), "", |ui| {
        ui.add(egui::TextEdit::singleline(&mut action.note).desired_width(f32::INFINITY));
    });
    theme::form_row(ui, label_w, &tr("Enabled"), "", |ui| {
        theme::switch(ui, &mut action.enabled);
    });
    let names: Vec<String> = (0..spec.points.len())
        .map(|n| if spec.points.len() > 1 { theme::with_icon_room(&format!("{} {}…", tr("Pick point"), n + 1)) } else { theme::with_icon_room(&format!("{}…", tr("Pick point"))) })
        .collect();
    let widths: Vec<f32> = names.iter().map(|n| theme::text_width(ui, n)).collect();
    let tip = fmt("Click the spot on a frozen screenshot · %s takes the cursor position", &[&app.config.hotkey("pick_point").to_uppercase()]);
    let picks = theme::fill_rows(ui, &widths, 6.0, |i| (egui::Button::new(names[i].clone()), true));
    for (response, (xi, yi)) in picks.into_iter().zip(spec.points.iter()) {
        theme::decorate(ui, &response, "⌖", None);
        if response.on_hover_text(&tip).clicked() {
            let purpose = SnipPurpose::Point { group: current, sel: sel.clone(), xi: *xi, yi: *yi };
            app.begin_snip(purpose, ui.ctx());
        }
    }
    if spec.params.iter().any(|p| p.kind == Kind::File) {
        test_detection(app, ui, spec, &params);
    }
    action.params = params;
    if action != untouched {
        if let Some(slot) = app.project.groups.get_mut(current).and_then(|g| sel_action_mut(g, &sel)) {
            *slot = action;
        }
        // a picked file becomes an image object; drop the ones no block uses
        app.project.prune_images();
    }
}

fn test_detection(app: &mut App, ui: &mut egui::Ui, spec: &Spec, params: &[Value]) {
    let file = spec.params.iter().position(|p| p.kind == Kind::File).unwrap();
    let threshold = spec.params.iter().position(|p| p.name == "Match").and_then(|i| as_f64(&params[i])).unwrap_or(0.85);
    let region = spec.params.iter().position(|p| p.kind == Kind::Region).map(|i| params[i].clone()).unwrap_or(json!([]));
    if ui.button(tr("Test detection")).clicked() {
        let images = app.project.images.iter().cloned().collect();
        let (path, area) = crate::engine::resolve_image(&value_text(&params[file]), &region, &images);
        let mut matcher = crate::vision::Matcher::new(
            &path,
            threshold as f32,
            &area,
            app.config.bool("grayscale"),
            app.config.bool("multi_scale"),
        );
        if let Some(error) = &matcher.error {
            app.toast(error.clone(), Level::Error);
            return;
        }
        let best = matcher.probe();
        let needs = actions::render_percent(threshold);
        if !matcher.area_error.is_empty() {
            let error = matcher.area_error.clone();
            app.toast(error, Level::Warn);
        } else if let Some(hit) = best.filter(|h| h.confidence as f64 >= threshold) {
            let (x, y) = hit.center();
            app.log(fmt("Found at %d, %d — %s (needs %s)", &[&x, &y, &actions::render_percent(hit.confidence as f64), &needs]), Level::Match);
        } else {
            let score = best.map(|h| h.confidence as f64).unwrap_or(0.0);
            app.log(fmt("Not found. Best score %s, needs %s.", &[&actions::render_percent(score), &needs]), Level::Warn);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn param_editor(app: &mut App, ui: &mut egui::Ui, spec: &Spec, sel: &Sel, index: usize, param: &Param, value: &mut Value, group: usize) {
    match param.kind {
        Kind::Int => {
            let mut number = value.as_i64().unwrap_or(0);
            if !param.special.is_empty() {
                let mut special = number == param.min as i64;
                if ui.checkbox(&mut special, tr(param.special)).changed() {
                    number = if special { param.min as i64 } else { param.default.as_i64().unwrap_or(1).max(param.min as i64 + 1) };
                }
                if !special {
                    theme::drag_fill(ui, egui::DragValue::new(&mut number).range(param.min as i64 + 1..=param.max as i64));
                }
            } else {
                let speed = if param.step >= 100.0 { 10.0 } else { 1.0 };
                theme::drag_fill(
                    ui,
                    egui::DragValue::new(&mut number)
                        .range(param.min as i64..=param.max as i64)
                        .speed(speed)
                        .suffix(tr(param.suffix)),
                );
            }
            *value = json!(number);
        }
        Kind::Percent => {
            let mut number = as_f64(value).unwrap_or(0.0);
            // the track takes what the value box leaves
            theme::slider_fill(ui);
            let slider = egui::Slider::new(&mut number, param.min..=param.max).step_by(param.step);
            let slider = slider
                .custom_formatter(|v, _| actions::render_percent(v))
                .custom_parser(|t| t.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0));
            if ui.add(slider).changed() {
                // the slider's steps are binary fractions: keep 0.85, not 0.8500000000000001
                *value = json!((number * 10000.0).round() / 10000.0);
            }
        }
        Kind::Str | Kind::Key => {
            let mut text = value_text(value);
            ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY).hint_text(tr(param.tip)));
            *value = json!(text);
        }
        Kind::Choice => {
            let current = value_text(value);
            egui::ComboBox::from_id_salt(("choice", index)).selected_text(tr(&current)).width(ui.available_width()).show_ui(ui, |ui| {
                for choice in param.choices {
                    if ui.selectable_label(current == *choice, tr(choice)).clicked() {
                        *value = json!(choice);
                    }
                }
            });
        }
        Kind::Function => {
            let current = value_text(value);
            let names: Vec<String> = app.project.groups.iter().filter(|g| g.is_function).map(|g| g.name.clone()).collect();
            let shown = if current.is_empty() { tr("<function>") } else { current.clone() };
            egui::ComboBox::from_id_salt(("function", index)).selected_text(shown).width(ui.available_width()).show_ui(ui, |ui| {
                if names.is_empty() {
                    ui.label(tr("Add a function in the list on the left first."));
                }
                for name in names {
                    if ui.selectable_label(current == name, &name).clicked() {
                        *value = json!(name);
                    }
                }
            });
        }
        Kind::File => image_editor(app, ui, value, index),
        Kind::Folder => {
            let mut text = value_text(value);
            ui.horizontal(|ui| {
                let (field, dots) = theme::field_and_button(ui);
                ui.add(egui::TextEdit::singleline(&mut text).desired_width(field).hint_text("screenshots"));
                if ui.add(dots).clicked() {
                    if let Some(folder) = rfd::FileDialog::new().set_title(tr("Choose a folder")).pick_folder() {
                        text = folder.to_string_lossy().to_string();
                    }
                }
            });
            *value = json!(text);
        }
        Kind::Region => {
            let purpose = SnipPurpose::Param { group, sel: sel.clone(), index };
            target_editor(app, ui, value, ("region", index), Some(purpose));
        }
    }
    let _ = spec;
}

fn image_editor(app: &mut App, ui: &mut egui::Ui, value: &mut Value, index: usize) {
    let current = value_text(value);
    let shown = if current.is_empty() {
        tr("<image>")
    } else if let Some(name) = current.strip_prefix('@') {
        format!("🖼 {name}")
    } else {
        actions::file_name(&current)
    };
    ui.horizontal(|ui| {
        let (field, dots) = theme::field_and_button(ui);
        egui::ComboBox::from_id_salt(("image", index)).selected_text(shown).width(field).show_ui(ui, |ui| {
            for (name, item) in &app.project.images {
                if item.auto {
                    continue;
                }
                let key = format!("@{name}");
                if ui.selectable_label(current == key, format!("🖼 {name}")).clicked() {
                    *value = json!(key);
                }
            }
            for (name, item) in &app.project.images {
                if item.auto && ui.selectable_label(current == format!("@{name}"), actions::file_name(&item.path)).clicked() {
                    *value = json!(format!("@{name}"));
                }
            }
        });
        if ui.add(dots).on_hover_text(tr("Choose an image")).clicked() {
            if let Some(file) =
                rfd::FileDialog::new().set_title(tr("Choose an image")).add_filter("Images", &["png", "jpg", "jpeg", "bmp"]).pick_file()
            {
                let name = app.project.adopt_image(&crate::storage::plain(&file));
                *value = json!(format!("@{name}"));
            }
        }
    });
    let images: std::collections::HashMap<_, _> = app.project.images.iter().cloned().collect();
    let (path, _) = crate::engine::resolve_image(&value_text(value), &json!([]), &images);
    if !path.is_empty() {
        super::pages::thumbnail(app, ui, &path, 120.0);
    }
}

/// Whole screen / a display / a window / a drawn rectangle.
pub fn target_editor(app: &mut App, ui: &mut egui::Ui, value: &mut Value, id: impl std::hash::Hash + std::fmt::Debug, purpose: Option<SnipPurpose>) {
    let target = targets::normalize(value);
    let response = egui::ComboBox::from_id_salt(id).selected_text(targets::describe(&target)).width(ui.available_width()).show_ui(ui, |ui| {
        if ui.selectable_label(targets::is_whole(&target), tr("whole screen")).clicked() {
            *value = json!([]);
        }
        for monitor in win::monitors() {
            let label = format!("{}  ({}×{})", fmt("display %d", &[&monitor.index]), monitor.rect.2, monitor.rect.3);
            if ui.selectable_label(target.get("monitor").and_then(Value::as_u64) == Some(monitor.index as u64), label).clicked() {
                *value = json!({"monitor": monitor.index, "device": monitor.device});
            }
        }
        ui.separator();
        for window in &app.windows_cache {
            let mut title = window.title.clone();
            if title.chars().count() > 40 {
                title = title.chars().take(39).collect::<String>() + "…";
            }
            let label = format!("🗔 {title}  · {}", window.process);
            if ui.selectable_label(target.get("window").and_then(Value::as_str) == Some(window.title.as_str()), label).clicked() {
                *value = json!({"window": window.title, "process": window.process});
            }
        }
        if let Some(purpose) = &purpose {
            ui.separator();
            if ui.button(format!("⬚ {}", tr("Draw a region…"))).clicked() {
                app.begin_snip(purpose.clone(), ui.ctx());
            }
        }
    });
    if response.response.clicked() {
        app.windows_cache = win::windows(); // fresh list each time it opens
    }
    if target.get("window").is_some() {
        let mut client = target.get("client").is_some();
        if ui.checkbox(&mut client, tr("Content only (no title bar)")).changed() {
            let mut object = target.clone();
            if client {
                object["client"] = json!(true);
            } else if let Some(map) = object.as_object_mut() {
                map.remove("client");
            }
            *value = object;
        }
    }
}

// ---------------------------------------------------------------------------
// library
// ---------------------------------------------------------------------------

fn library(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(theme::headline(&tr("Add block"))).on_hover_text(tr("Click to add after the selection, or drag into the script."));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.library_filter).hint_text(format!("// {}", tr("Search"))).desired_width(140.0));
        });
    });
    let filter = app.library_filter.trim().to_lowercase();
    let dark = ui.visuals().dark_mode;
    let mut add = None;
    // the column count comes from the widest block of the whole library, filter or not
    let widest = actions::LIBRARY_LAYOUT
        .iter()
        .flat_map(|(_, keys)| keys.iter())
        .filter_map(|key| get_spec(key).map(|spec| actions::family_of(key).map(|f| f.label).unwrap_or(spec.label)))
        .map(|label| theme::text_width(ui, &tr(label)))
        .fold(0.0, f32::max);
    let gap = 6.0;
    let columns = (((ui.available_width() + gap) / (widest + gap)).floor() as usize).max(1);
    for (category, keys) in actions::LIBRARY_LAYOUT {
        let mut entries = vec![];
        for key in *keys {
            let family = actions::family_of(key);
            if family.is_some_and(|f| f.members[0].0 != *key) {
                continue; // a family shows once, as its first member
            }
            let spec = get_spec(key).unwrap();
            let (label, tip) = family.map(|f| (f.label, f.tip)).unwrap_or((spec.label, spec.tip));
            let mut words = vec![label.to_string(), tr(label), key.to_string()];
            if let Some(f) = family {
                for (member, name) in f.members {
                    words.extend([member.to_string(), name.to_string(), tr(name)]);
                    if let Some(s) = get_spec(member) {
                        words.extend([s.label.to_string(), tr(s.label)]);
                    }
                }
            }
            if filter.is_empty() || words.iter().any(|w| w.to_lowercase().contains(&filter)) {
                entries.push((*key, label, tip));
            }
        }
        if entries.is_empty() {
            continue;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            // the category's colour as a small square before its name
            let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0, category_color(category, dark));
            ui.label(RichText::new(tr(category)).family(theme::bold_family()).color(theme::t(ui).secondary));
        });
        let names: Vec<String> = entries.iter().map(|(_, label, _)| tr(label)).collect();
        // pointed at: lit in the category's own colour
        let tint = category_color(category, dark);
        let content = theme::t(ui).content;
        let responses = theme::grid(ui, names.len(), columns, gap, |i, hovered| {
            let button = egui::Button::new(theme::with_icon_room(&names[i])).right_text("").sense(egui::Sense::click_and_drag());
            (theme::tinted(content, button, tint, false, hovered), true)
        });
        for (response, (key, _, tip)) in responses.into_iter().zip(entries) {
            theme::block_marks(ui, response.rect, tint, Some(block_icon(key)));
            let response = response.on_hover_text(tr(tip));
            if response.clicked() {
                add = Some(key);
            }
            if response.drag_started() {
                app.dragging = Some(Drag::New(key));
            }
        }
    }
    if let Some(key) = add {
        apply(app, Op::Insert(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_paths() {
        let loc = vec![
            Step { branch: Branch::Main, index: 1 },
            Step { branch: Branch::Body, index: 0 },
            Step { branch: Branch::Else, index: 2 },
        ];
        assert_eq!(engine_path(&loc), "1/c/0/e/2");
        let init = vec![Step { branch: Branch::Init, index: 0 }, Step { branch: Branch::Elif(1), index: 3 }];
        assert_eq!(engine_path(&init), "i/0/b1/3");
        let mut group = Group::new("g");
        let mut repeat = Action::new("repeat", vec![json!(2)]);
        repeat.children.push(Action::new("wait", vec![json!(5)]));
        group.actions.push(repeat);
        let inner = vec![Step { branch: Branch::Main, index: 0 }, Step { branch: Branch::Body, index: 0 }];
        assert_eq!(get_mut(&mut group, &inner).unwrap().key, "wait");
    }

    #[test]
    fn moves_blocks() {
        let main = |i| vec![Step { branch: Branch::Main, index: i }];
        let mut group = Group::new("g");
        for n in 0..4 {
            group.actions.push(Action::new("wait", vec![json!(n)]));
        }
        let mut repeat = Action::new("repeat", vec![json!(7)]);
        repeat.children.push(Action::new("wait", vec![json!(9)]));
        group.actions.push(repeat);
        let names = |g: &Group| g.actions.iter().map(|a| a.params[0].to_string()).collect::<Vec<_>>().join(",");
        // blocks 0 and 2 to the end of the top list (before the repeat)
        let locs = vec![main(2), main(0)];
        let moved = take_out(&mut group, &outermost(locs.clone()));
        let target = Target { parent: vec![], branch: Branch::Main, index: 4, line: (0.0, 0.0, 0.0) };
        let new = drop_into(&mut group, &target, moved, &locs);
        assert_eq!(names(&group), "1,3,0,2,7");
        assert_eq!(new, vec![main(2), main(3)]);
        // block 1 ("3") into the repeat, before its child
        let locs = vec![main(1)];
        let moved = take_out(&mut group, &locs);
        let target = Target { parent: main(4), branch: Branch::Body, index: 0, line: (0.0, 0.0, 0.0) };
        let new = drop_into(&mut group, &target, moved, &locs);
        assert_eq!(names(&group), "1,0,2,7");
        assert_eq!(new, vec![with(&main(3), Branch::Body, 0)]);
        assert_eq!(group.actions[3].children[0].params[0], json!(3));
        assert_eq!(outermost(vec![with(&main(3), Branch::Body, 0), main(3), main(0)]), vec![main(0), main(3)]);
        // the lower half of an empty slot says index 1: still the first place
        let mut empty = Action::new("repeat", vec![json!(1)]);
        empty.children.clear();
        group.actions.push(empty);
        let locs = vec![main(0)];
        let moved = take_out(&mut group, &locs);
        let target = Target { parent: main(4), branch: Branch::Body, index: 1, line: (0.0, 0.0, 0.0) };
        let new = drop_into(&mut group, &target, moved, &locs);
        assert_eq!(new, vec![with(&main(3), Branch::Body, 0)]);
    }
}
