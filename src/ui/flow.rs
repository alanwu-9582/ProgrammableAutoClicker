//! The Flow page: the selected group as a flowchart. The block that is
//! running is highlighted; clicking a node selects that block, double-clicking
//! opens it in the script.

use super::editor::{Branch, Loc, Step, category_color, engine_path};
use super::{App, Page, Sel, theme};
use crate::actions::{self, Block, get_spec};
use crate::i18n::{fmt, tr};
use crate::model::{Action, Group};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Stroke, pos2, vec2};

const NODE_W: f32 = 260.0;
const NODE_H: f32 = 36.0;
const DEC_H: f32 = 44.0;
const GAP: f32 = 22.0;
const BRANCH_GAP: f32 = 28.0;
const LOOP_PAD: f32 = 12.0;
const BACK: f32 = 26.0;
const LABEL_H: f32 = 18.0;
const COLUMN_GAP: f32 = 56.0;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Step,
    Decision,
    Terminal,
}

#[derive(Clone)]
struct Node {
    rect: Rect,
    text: String,
    shape: Shape,
    color: Color32,
    path: String,
    sel: Option<Sel>,
    enabled: bool,
}

#[derive(Clone)]
struct Edge {
    points: Vec<Pos2>,
    label: String,
    arrow: bool,
    dashed: bool,
}

#[derive(Clone)]
struct FrameBox {
    rect: Rect,
    label: String,
}

/// A laid-out part of the chart, with its own origin at (0, 0).
#[derive(Clone, Default)]
struct Piece {
    width: f32,
    height: f32,
    /// where the flow enters and leaves (x)
    cx: f32,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    frames: Vec<FrameBox>,
    dots: Vec<Pos2>,
}

impl Piece {
    fn add(&mut self, other: &Piece, at: egui::Vec2) {
        self.nodes.extend(other.nodes.iter().cloned().map(|mut n| {
            n.rect = n.rect.translate(at);
            n
        }));
        self.edges.extend(other.edges.iter().cloned().map(|mut e| {
            e.points.iter_mut().for_each(|p| *p += at);
            e
        }));
        self.frames.extend(other.frames.iter().cloned().map(|mut f| {
            f.rect = f.rect.translate(at);
            f
        }));
        self.dots.extend(other.dots.iter().map(|p| *p + at));
    }

    fn edge(&mut self, points: Vec<Pos2>, label: impl Into<String>, arrow: bool) {
        self.edges.push(Edge { points, label: label.into(), arrow, dashed: false });
    }
}

/// An empty pass-through (an empty branch).
fn through() -> Piece {
    Piece { width: 60.0, height: 0.0, cx: 30.0, ..Default::default() }
}

fn node(text: String, shape: Shape, color: Color32, path: String, sel: Option<Sel>, enabled: bool) -> Piece {
    let height = if shape == Shape::Decision { DEC_H } else { NODE_H };
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(NODE_W, height));
    Piece { width: NODE_W, height, cx: NODE_W / 2.0, nodes: vec![Node { rect, text, shape, color, path, sel, enabled }], ..Default::default() }
}

/// Pieces one under the other, joined by arrows.
fn stack(pieces: Vec<Piece>) -> Piece {
    if pieces.is_empty() {
        return through();
    }
    let cx = pieces.iter().map(|p| p.cx).fold(0.0, f32::max);
    let mut out = Piece { cx, ..Default::default() };
    let mut y = 0.0;
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 {
            out.edge(vec![pos2(cx, y), pos2(cx, y + GAP)], "", piece.height > 0.0);
            y += GAP;
        }
        let x = cx - piece.cx;
        out.add(piece, vec2(x, y));
        out.width = out.width.max(x + piece.width);
        y += piece.height;
    }
    out.height = y;
    out
}

struct Builder<'a> {
    t: &'a theme::Tokens,
}

impl Builder<'_> {
    fn list(&self, actions: &[Action], parent: &[Step], branch: Branch) -> Piece {
        let pieces = actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let mut loc = parent.to_vec();
                loc.push(Step { branch: branch.clone(), index });
                self.block(action, loc)
            })
            .collect();
        stack(pieces)
    }

    fn block(&self, action: &Action, loc: Loc) -> Piece {
        let path = engine_path(&loc);
        let spec = get_spec(&action.key);
        let text = actions::describe(&action.key, &action.params);
        let color = category_color(spec.map(|s| s.category).unwrap_or(""), self.t.dark);
        let sel = Some(Sel::Block(loc.clone()));
        let Some(spec) = spec else {
            return node(text, Shape::Step, self.t.red, path, sel, action.enabled);
        };
        match spec.block {
            Block::If => self.if_block(action, loc, text, color, path),
            Block::Loop | Block::While => {
                let mark = match (spec.block, action.params.first().and_then(|v| v.as_i64())) {
                    (Block::While, _) => "↺".to_string(),
                    (_, Some(n)) if n < 0 => "∞".to_string(),
                    (_, Some(n)) => format!("×{n}"),
                    _ => "↺".to_string(),
                };
                let head = node(text, Shape::Decision, color, path, sel, action.enabled);
                let body = self.list(&action.children, &loc, Branch::Body);
                framed(stack(vec![head, body]), &mark, 0.0)
            }
            _ => node(text, Shape::Step, color, path, sel, action.enabled),
        }
    }

    fn if_block(&self, action: &Action, loc: Loc, text: String, color: Color32, path: String) -> Piece {
        let head = node(text, Shape::Decision, color, path.clone(), Some(Sel::Block(loc.clone())), action.enabled);
        let mut columns = vec![(tr("Yes"), self.list(&action.children, &loc, Branch::Body))];
        for (n, elif) in action.elifs.iter().enumerate() {
            let condition = actions::describe_condition(&elif.key, &elif.params);
            let decision = node(condition, Shape::Decision, color, format!("{path}/b{n}"), Some(Sel::Elif(loc.clone(), n)), elif.enabled);
            let body = self.list(&elif.children, &loc, Branch::Elif(n));
            columns.push((tr("Else if"), stack(vec![decision, body])));
        }
        if action.has_else {
            columns.push((tr("Else"), self.list(&action.else_children, &loc, Branch::Else)));
        } else {
            columns.push((tr("No"), through()));
        }
        // columns side by side under the decision
        let total: f32 = columns.iter().map(|(_, c)| c.width).sum::<f32>() + BRANCH_GAP * (columns.len() - 1) as f32;
        let width = total.max(NODE_W);
        let cx = width / 2.0;
        let mut out = Piece { width, cx, ..Default::default() };
        out.add(&head, vec2(cx - head.cx, 0.0));
        let split = head.height + GAP / 2.0;
        let top = head.height + GAP + LABEL_H;
        let mut x = (width - total) / 2.0;
        let mut bottoms = vec![];
        let tallest = columns.iter().map(|(_, c)| c.height).fold(0.0, f32::max);
        let merge = top + tallest + GAP;
        for (label, column) in &columns {
            let ccx = x + column.cx;
            out.edge(vec![pos2(cx, head.height), pos2(cx, split), pos2(ccx, split), pos2(ccx, top)], label.clone(), column.height > 0.0);
            out.add(column, vec2(x, top));
            bottoms.push(pos2(ccx, top + column.height));
            x += column.width + BRANCH_GAP;
        }
        for bottom in bottoms {
            out.edge(vec![bottom, pos2(bottom.x, merge), pos2(cx, merge)], "", false);
        }
        out.dots.push(pos2(cx, merge));
        out.height = merge;
        out
    }
}

/// A loop: the body in a frame, with an arrow back to the top on the left.
fn framed(inner: Piece, mark: &str, top: f32) -> Piece {
    let width = inner.width + 2.0 * LOOP_PAD + BACK;
    let height = inner.height + 2.0 * LOOP_PAD + GAP / 2.0 + top;
    let offset = vec2(BACK + LOOP_PAD, LOOP_PAD + top);
    let mut out = Piece { width, height, cx: offset.x + inner.cx, ..Default::default() };
    out.frames.push(FrameBox { rect: Rect::from_min_size(pos2(BACK, 0.0), vec2(width - BACK, height)), label: String::new() });
    out.add(&inner, offset);
    let cx = out.cx;
    let bottom = offset.y + inner.height;
    let back_x = BACK / 2.0;
    let head_y = offset.y + DEC_H / 2.0;
    let head_left = offset.x + inner.cx - NODE_W / 2.0;
    out.edges.push(Edge {
        points: vec![pos2(cx, bottom), pos2(cx, bottom + GAP / 4.0), pos2(back_x, bottom + GAP / 4.0), pos2(back_x, head_y), pos2(head_left, head_y)],
        label: mark.to_string(),
        arrow: true,
        dashed: false,
    });
    out
}

/// Pieces in columns no taller than `max_h` (when one fits), left to right:
/// the flow runs down a column, then over the top into the next one.
fn wrap(pieces: Vec<Piece>, max_h: f32) -> Piece {
    let mut columns: Vec<Vec<Piece>> = vec![vec![]];
    let mut used = 0.0;
    for piece in pieces {
        let column = columns.last_mut().unwrap();
        let extra = if column.is_empty() { piece.height } else { GAP + piece.height };
        if !column.is_empty() && used + extra > max_h {
            used = piece.height;
            columns.push(vec![piece]);
        } else {
            used += extra;
            column.push(piece);
        }
    }
    if columns.len() == 1 {
        return stack(columns.pop().unwrap());
    }
    let columns: Vec<Piece> = columns.into_iter().map(stack).collect();
    // room above the columns for the line that comes over from the previous one
    let top = GAP;
    let mut out = Piece::default();
    let mut x = 0.0;
    let mut last: Option<(f32, f32)> = None;
    for column in &columns {
        let cx = x + column.cx;
        if let Some((px, bottom)) = last {
            let mid = x - COLUMN_GAP / 2.0;
            let points = vec![pos2(px, bottom), pos2(px, bottom + GAP / 2.0), pos2(mid, bottom + GAP / 2.0), pos2(mid, top - GAP / 2.0), pos2(cx, top - GAP / 2.0), pos2(cx, top)];
            out.edges.push(Edge { points, label: String::new(), arrow: true, dashed: false });
        }
        out.add(column, vec2(x, top));
        last = Some((cx, top + column.height));
        out.height = out.height.max(top + column.height + GAP);
        x += column.width + COLUMN_GAP;
    }
    out.width = x - COLUMN_GAP;
    out.cx = columns[0].cx;
    out
}

/// The whole lane of a group: trigger, (initialize), blocks, end, in
/// columns no taller than `max_h`.
fn lane(group: &Group, t: &theme::Tokens, max_h: f32) -> Piece {
    let builder = Builder { t };
    let trigger = if group.is_function { tr("When called") } else { tr("When started") };
    let mut pieces = vec![node(trigger, Shape::Terminal, t.accent, String::new(), None, true)];
    if group.has_init && !group.is_function && !group.init_actions.is_empty() {
        let init = builder.list(&group.init_actions, &[], Branch::Init);
        let mut boxed = framed(init, "", LABEL_H);
        boxed.edges.pop(); // runs once: no way back
        if let Some(frame) = boxed.frames.first_mut() {
            frame.label = tr("Initialize — runs once");
        }
        pieces.push(boxed);
    }
    for (index, action) in group.actions.iter().enumerate() {
        pieces.push(builder.block(action, vec![Step { branch: Branch::Main, index }]));
    }
    let end = if group.is_function {
        tr("back to the caller")
    } else if group.repeat < 0 {
        fmt("repeat forever · every %d ms", &[&group.interval])
    } else {
        fmt("repeat %d time(s) · every %d ms", &[&group.repeat, &group.interval])
    };
    pieces.push(node(end, Shape::Terminal, t.gray, String::new(), None, true));
    wrap(pieces, max_h)
}

// ---------------------------------------------------------------------------
// drawing
// ---------------------------------------------------------------------------

fn elide(painter: &egui::Painter, text: &str, font: &FontId, width: f32) -> String {
    let fits = |s: &str| painter.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x <= width;
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&(chars[..mid].iter().collect::<String>() + "…")) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

fn arrow_head(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    let dir = (to - from).normalized();
    let side = vec2(-dir.y, dir.x);
    let points = vec![to, to - dir * 7.0 + side * 4.0, to - dir * 7.0 - side * 4.0];
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

pub fn page(app: &mut App, ui: &mut egui::Ui) {
    let t = theme::t(ui);
    let current = app.current.min(app.project.groups.len().saturating_sub(1));
    theme::page_header(ui, "Flow", "", |ui| {
        let names: Vec<String> = app.project.groups.iter().map(|g| g.name.clone()).collect();
        egui::ComboBox::from_id_salt("flow-group").selected_text(names.get(current).cloned().unwrap_or_default()).width(200.0).show_ui(ui, |ui| {
            for (index, name) in names.iter().enumerate() {
                if ui.selectable_label(index == current, name).clicked() {
                    app.current = index;
                    app.selection = None;
                }
            }
        });
    });
    let Some(group) = app.project.groups.get(app.current) else { return };
    let status = app.engine.status(&group.name);
    // inside a function it called: show that function, lit where it is
    let caller = group.name.clone();
    let following = status
        .as_ref()
        .and_then(|s| s.calls.last().cloned())
        .and_then(|name| app.project.groups.iter().position(|g| g.is_function && g.name == name));
    let shown = following.unwrap_or(app.current);
    let group = &app.project.groups[shown];
    if following.is_some() {
        let note = fmt("In function %s, called by %s", &[&group.name, &caller]);
        ui.label(egui::RichText::new(note).color(t.green));
    }
    // as tall as the view, so the whole script fits on one screen when it can
    let chart = lane(group, &t, (ui.available_height() - 60.0).max(200.0));
    let full_path = status.as_ref().map(|s| s.current_path.clone()).unwrap_or_default();
    // a function's own blocks are numbered after the last "/f/" of the path
    let live = if following.is_some() { full_path.rsplit_once("/f/").map(|(_, inner)| inner.to_string()).unwrap_or_default() } else { full_path };
    // the countdown of a wait in progress: on the waiting block, or on the end between passes
    let wait_left = status.as_ref().and_then(|s| s.wait_left());
    let end_node = chart.nodes.iter().rposition(|n| n.shape == Shape::Terminal);
    let selection = app.selection.clone();
    let mut clicked: Option<(Sel, bool)> = None;
    ui.separator();
    // a canvas: the wheel zooms (around the pointer), dragging moves, a double click fits it all
    let (area, canvas) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
    let margin = 24.0;
    let fit = ((area.width() - 2.0 * margin) / chart.width.max(1.0)).min((area.height() - 2.0 * margin) / chart.height.max(1.0)).clamp(0.2, 1.0);
    let view_id = ui.make_persistent_id(("flow-view", shown));
    let (mut zoom, mut pan) = ui.data(|d| d.get_temp::<(f32, egui::Vec2)>(view_id)).unwrap_or((fit, egui::Vec2::ZERO));
    let base = area.min + vec2(margin, margin);
    if canvas.double_clicked() {
        (zoom, pan) = (fit, egui::Vec2::ZERO);
    }
    if canvas.dragged() {
        pan += canvas.drag_delta();
    }
    if let Some(pointer) = canvas.hover_pos() {
        let (wheel, pinch) = ui.input(|i| (i.smooth_scroll_delta.y + i.smooth_scroll_delta.x, i.zoom_delta()));
        let factor = (wheel / 300.0).exp() * pinch;
        if factor != 1.0 {
            let new_zoom = (zoom * factor).clamp(0.15, 3.0);
            // keep the point under the pointer where it is
            let world = (pointer - (base + pan)) / zoom;
            pan = pointer - base - world * new_zoom;
            zoom = new_zoom;
        }
    }
    let origin = base + pan;
    let at = |p: Pos2| origin + p.to_vec2() * zoom;
    let span = |r: Rect| Rect::from_min_max(at(r.min), at(r.max));
    let size = |px: f32| FontId::proportional(px * zoom);
    let painter = ui.painter_at(area);
    let line = Stroke::new(1.5, t.tertiary);
    let mut follow = None;
    for frame in &chart.frames {
        let rect = span(frame.rect);
        painter.rect(rect, 0, t.fill.gamma_multiply(0.5), Stroke::new(1.0, t.separator_hex), egui::StrokeKind::Inside);
        if !frame.label.is_empty() {
            painter.text(rect.left_top() + vec2(LOOP_PAD, 4.0) * zoom, egui::Align2::LEFT_TOP, &frame.label, size(11.0), t.secondary);
        }
    }
    for edge in &chart.edges {
        let points: Vec<Pos2> = edge.points.iter().map(|p| at(*p)).collect();
        if edge.dashed {
            painter.add(egui::Shape::dashed_line(&points, line, 4.0, 3.0));
        } else {
            painter.add(egui::Shape::line(points.clone(), line));
        }
        if edge.arrow && points.len() >= 2 {
            let n = points.len();
            arrow_head(&painter, points[n - 2], points[n - 1], t.tertiary);
        }
        if !edge.label.is_empty() && points.len() >= 3 {
            // on the vertical drop into the branch / beside the way back
            let place = if points.len() == 4 { points[2] + vec2(4.0, 2.0) * zoom } else { points[2] + vec2(-2.0, -14.0) * zoom };
            painter.text(place, egui::Align2::LEFT_TOP, &edge.label, size(11.0), t.secondary);
        }
    }
    for dot in &chart.dots {
        painter.circle_filled(at(*dot), 3.5 * zoom.max(0.5), t.tertiary);
    }
    let font = size(13.0);
    for (index, node) in chart.nodes.iter().enumerate() {
        let rect = span(node.rect);
        let is_live = !live.is_empty() && node.path == live;
        let selected = node.sel.is_some() && node.sel == selection;
        let (fill, text_color) = match node.shape {
            Shape::Terminal => (node.color.gamma_multiply(0.16), t.label),
            Shape::Decision => (node.color.gamma_multiply(0.14), t.label),
            Shape::Step => (t.content, t.label),
        };
        let fill = if is_live { t.green.gamma_multiply(0.35) } else { fill };
        let stroke = if is_live {
            Stroke::new(2.0, t.green)
        } else if selected {
            Stroke::new(2.0, node.color)
        } else if node.shape == Shape::Terminal {
            // square like everything else: start and end differ by an ink frame
            Stroke::new(1.5, t.label)
        } else {
            Stroke::new(1.0, t.separator_hex)
        };
        painter.rect(rect, 0, fill, stroke, egui::StrokeKind::Inside);
        if node.shape == Shape::Step {
            let stripe = Rect::from_min_size(rect.min + vec2(6.0, 8.0) * zoom, vec2(4.0, NODE_H - 16.0) * zoom);
            painter.rect_filled(stripe, 0, node.color);
        } else if node.shape == Shape::Decision {
            painter.text(rect.left_center() + vec2(12.0 * zoom, 0.0), egui::Align2::LEFT_CENTER, "◆", size(11.0), node.color);
        }
        let color = if node.enabled { text_color } else { t.tertiary };
        let between_passes = status.is_some() && live.is_empty() && end_node == Some(index);
        let countdown = wait_left.as_ref().filter(|_| is_live || between_passes);
        // leave the right end free for the countdown
        let reserve = if countdown.is_some() { 150.0 } else { 44.0 };
        let text = elide(&painter, &node.text, &font, rect.width() - reserve * zoom);
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, font.clone(), color);
        if let Some(left) = countdown {
            painter.text(rect.right_center() - vec2(28.0 * zoom, 0.0), egui::Align2::RIGHT_CENTER, left, size(12.0), t.green);
        }
        if is_live {
            let mark = egui::Rect::from_center_size(rect.right_center() - vec2(14.0 * zoom, 0.0), vec2(12.0, 12.0) * zoom);
            super::icons::paint(&painter, mark, "play", t.green);
            if !area.contains_rect(rect) {
                follow = Some(area.center() - rect.center());
            }
        }
        if let Some(sel) = &node.sel {
            let response = ui.interact(rect.intersect(area), ui.scope_id().with(("flow-node", index)), egui::Sense::click()).on_hover_text(&node.text);
            if response.double_clicked() {
                clicked = Some((sel.clone(), true));
            } else if response.clicked() {
                clicked = Some((sel.clone(), false));
            }
        }
    }
    painter.text(area.left_bottom() + vec2(8.0, -6.0), egui::Align2::LEFT_BOTTOM, tr("Wheel to zoom · drag to move · double-click to fit"), FontId::proportional(11.0), t.tertiary);
    // the running block is kept in view
    if let Some(shift) = follow {
        pan += shift;
    }
    ui.data_mut(|d| d.insert_temp(view_id, (zoom, pan)));
    if let Some((sel, open)) = clicked {
        // a block of the function on show belongs to the function
        app.current = shown;
        app.selection = Some(sel);
        app.extra.clear();
        if open {
            app.page = Page::Script;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lays_out_branches() {
        let t = theme::tokens(false, Color32::GRAY);
        let mut group = Group::new("g");
        let mut cond = Action::new("if_var", vec![json!("n"), json!(">"), json!("1")]);
        cond.children.push(Action::new("wait", vec![json!(5)]));
        cond.has_else = true;
        cond.else_children.push(Action::new("wait", vec![json!(6)]));
        let mut repeat = Action::new("repeat", vec![json!(3)]);
        repeat.children.push(cond);
        group.actions.push(repeat);
        let chart = lane(&group, &t, f32::INFINITY);
        let paths: Vec<&str> = chart.nodes.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(paths, vec!["", "0", "0/c/0", "0/c/0/c/0", "0/c/0/e/0", ""]);
        // the two branches sit side by side, both below the decision
        let (yes, no) = (&chart.nodes[3].rect, &chart.nodes[4].rect);
        assert_eq!(yes.top(), no.top());
        assert!(yes.right() < no.left());
        assert!(yes.top() > chart.nodes[2].rect.bottom());
        assert!(chart.width >= 2.0 * NODE_W);
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    #[test]
    fn wraps_into_columns() {
        let piece = |h: f32| Piece { width: 100.0, height: h, cx: 50.0, ..Default::default() };
        assert_eq!(wrap(vec![piece(50.0), piece(50.0)], 500.0).width, 100.0);
        // 100 + 22 + 100 fits 250, a third does not: columns of 2, 2, 1
        let many = wrap(vec![piece(100.0); 5], 250.0);
        assert_eq!(many.width, 3.0 * 100.0 + 2.0 * COLUMN_GAP);
        assert_eq!(many.nodes.len(), 0);
        assert_eq!(many.edges.len(), 2 + 2); // one arrow in each 2-piece column, two between columns
    }
}
