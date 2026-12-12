//! Windows shown over everything: the region / point picker (drag a
//! rectangle over, or click, a frozen screenshot) and the loadout wheel or
//! list (while the start key is held).

use super::App;
use crate::i18n::tr;
use crate::win;
use eframe::egui::{self, Color32};
use image::RgbImage;

/// A frozen picture of the display under the cursor.
pub struct Shot {
    pub image: RgbImage,
    /// desktop position of the picture's top-left pixel
    pub origin: (i32, i32),
    os_index: usize,
    texture: Option<egui::TextureHandle>,
    drag_from: Option<egui::Pos2>,
}

impl Shot {
    /// Every display, frozen at once; the one under the cursor first.
    pub fn take_all() -> Vec<Shot> {
        let mut shots: Vec<Shot> = win::monitors()
            .iter()
            .filter_map(|m| {
                let image = win::grab(m.rect)?;
                Some(Shot { image, origin: (m.rect.0, m.rect.1), os_index: m.os_index, texture: None, drag_from: None })
            })
            .collect();
        let (cx, cy) = win::cursor();
        if let Some(i) = shots.iter().position(|s| s.contains(cx, cy)) {
            shots.swap(0, i);
        }
        shots
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        let (w, h) = (self.image.width() as i32, self.image.height() as i32);
        x >= self.origin.0 && y >= self.origin.1 && x < self.origin.0 + w && y < self.origin.1 + h
    }
}

pub struct Wheel {
    /// cursor position when it opened (desktop pixels)
    center: (i32, i32),
    pub chosen: Option<usize>,
}

impl Wheel {
    pub fn new(center: (i32, i32)) -> Wheel {
        Wheel { center, chosen: None }
    }
}

const WHEEL: f32 = 320.0;

pub fn show(app: &mut App, ctx: &egui::Context) {
    snip(app, ctx);
    wheel(app, ctx);
}

fn snip(app: &mut App, ctx: &egui::Context) {
    let point_mode = app.snip.as_ref().is_some_and(|s| s.purpose.is_point());
    let accent = super::accent(&app.config);
    // the picker follows the cursor to whichever display it is on (not mid-drag)
    if let Some(snip) = app.snip.as_mut() {
        let (cx, cy) = win::cursor();
        if let Some(current) = snip.shot.as_mut() {
            if current.drag_from.is_none() && !current.contains(cx, cy) {
                if let Some(other) = snip.others.iter_mut().find(|s| s.contains(cx, cy)) {
                    std::mem::swap(current, other);
                }
            }
        }
    }
    let Some(shot) = app.snip.as_mut().and_then(|s| s.shot.as_mut()) else { return };
    if shot.texture.is_none() {
        let size = [shot.image.width() as usize, shot.image.height() as usize];
        let color = egui::ColorImage::from_rgb(size, shot.image.as_raw());
        shot.texture = Some(ctx.load_texture("snip", color, egui::TextureOptions::LINEAR));
    }
    let texture = shot.texture.clone().unwrap();
    let (width, height) = (shot.image.width() as f32, shot.image.height() as f32);
    let origin = shot.origin;
    let mut drag_from = shot.drag_from;
    let mut result: Option<Option<win::Rect>> = None;
    let builder = egui::ViewportBuilder::default()
        .with_title("AutoClicker capture")
        .with_monitor(shot.os_index)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("snip", shot.os_index)), builder, |ui, _| {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let area = ui.max_rect();
            let response = ui.allocate_rect(area, if point_mode { egui::Sense::click() } else { egui::Sense::drag() });
            let painter = ui.painter();
            painter.image(texture.id(), area, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            painter.rect_filled(area, 0.0, Color32::from_black_alpha(90));
            let scale = egui::vec2(width / area.width(), height / area.height());
            let pointer = ctx.input(|i| i.pointer.interact_pos());
            if point_mode {
                if let Some(at) = ctx.input(|i| i.pointer.hover_pos()) {
                    // crosshair through the whole picture, coordinates beside it
                    let line = egui::Stroke::new(1.0, accent);
                    painter.line_segment([egui::pos2(area.left(), at.y), egui::pos2(area.right(), at.y)], line);
                    painter.line_segment([egui::pos2(at.x, area.top()), egui::pos2(at.x, area.bottom())], line);
                    // the real cursor: exact, whatever the display scaling
                    let (x, y) = win::cursor();
                    let label = format!("{x}, {y}");
                    let galley = painter.layout_no_wrap(label, egui::FontId::proportional(14.0), Color32::WHITE);
                    let rect = egui::Rect::from_min_size(at + egui::vec2(12.0, 12.0), galley.size() + egui::vec2(16.0, 8.0));
                    painter.rect_filled(rect, 0, Color32::from_rgba_unmultiplied(30, 30, 32, 235));
                    painter.galley(rect.min + egui::vec2(8.0, 4.0), galley, Color32::WHITE);
                }
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                painter.text(
                    area.center_top() + egui::vec2(0.0, 40.0),
                    egui::Align2::CENTER_CENTER,
                    tr("Click the point · Esc cancels"),
                    egui::FontId::proportional(20.0),
                    Color32::WHITE,
                );
                if response.clicked() {
                    let (x, y) = win::cursor();
                    result = Some(Some((x, y, 0, 0)));
                }
            } else if response.drag_started() {
                drag_from = pointer;
            }
            if let (Some(from), Some(to)) = (drag_from, pointer) {
                let rect = egui::Rect::from_two_pos(from, to);
                // the picture shows through un-dimmed inside the selection
                let uv = egui::Rect::from_min_max(
                    ((rect.min - area.min) / area.size()).to_pos2(),
                    ((rect.max - area.min) / area.size()).to_pos2(),
                );
                painter.image(texture.id(), rect, uv, Color32::WHITE);
                painter.rect_stroke(rect, 0.0, (2.0, accent), egui::StrokeKind::Outside);
                let size = format!("{} × {}", (rect.width() * scale.x).round(), (rect.height() * scale.y).round());
                painter.text(rect.left_top() - egui::vec2(0.0, 4.0), egui::Align2::LEFT_BOTTOM, size, egui::FontId::proportional(14.0), Color32::WHITE);
                if response.drag_stopped() {
                    let x = ((rect.min.x - area.min.x) * scale.x).round() as i32;
                    let y = ((rect.min.y - area.min.y) * scale.y).round() as i32;
                    let w = (rect.width() * scale.x).round() as i32;
                    let h = (rect.height() * scale.y).round() as i32;
                    result = Some((w >= 4 && h >= 4).then_some((origin.0 + x, origin.1 + y, w, h)));
                }
            } else if !point_mode {
                painter.text(
                    area.center_top() + egui::vec2(0.0, 40.0),
                    egui::Align2::CENTER_CENTER,
                    tr("Drag over the area to capture · Esc cancels"),
                    egui::FontId::proportional(20.0),
                    Color32::WHITE,
                );
            }
        });
        let cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.pointer.secondary_clicked() || i.viewport().close_requested());
        if cancel {
            result = Some(None);
        }
        ctx.request_repaint();
    });
    if let Some(shot) = app.snip.as_mut().and_then(|s| s.shot.as_mut()) {
        shot.drag_from = drag_from;
    }
    if let Some(rect) = result {
        app.end_snip(ctx, rect);
    }
}

const LIST_W: f32 = 260.0;
const ROW_H: f32 = 40.0;
const HEAD_H: f32 = 36.0;

fn wheel(app: &mut App, ctx: &egui::Context) {
    if app.wheel.is_none() {
        return;
    }
    let slots: Vec<String> = app.project.loadout.iter().map(|s| s.label()).collect();
    if slots.is_empty() {
        app.wheel = None;
        return;
    }
    if app.config.text("loadout_style") == "list" {
        list(app, ctx, &slots);
        return;
    }
    let Some(state) = app.wheel.as_mut() else { return };
    let (cx, cy) = state.center;
    // the scale of the display the wheel opens on, not the one the app is on
    let scale = win::scale_at(cx, cy);
    let (mx, my) = win::cursor();
    let (dx, dy) = ((mx - cx) as f32, (my - cy) as f32);
    let n = slots.len();
    state.chosen = if (dx * dx + dy * dy).sqrt() < 30.0 * scale {
        None
    } else {
        // slot 0 at the top, clockwise
        let angle = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
        let sector = std::f32::consts::TAU / n as f32;
        Some(((angle.rem_euclid(std::f32::consts::TAU) + sector / 2.0) / sector) as usize % n)
    };
    let chosen = state.chosen;
    let half = (WHEEL * scale / 2.0) as i32;
    win::place_window("AutoClicker loadout", cx - half, cy - half);
    let position = egui::pos2(cx as f32 / scale - WHEEL / 2.0, cy as f32 / scale - WHEEL / 2.0);
    let builder = egui::ViewportBuilder::default()
        .with_title("AutoClicker loadout")
        .with_position(position)
        .with_inner_size([WHEEL, WHEEL])
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("wheel"), builder, |ui, _| {
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
            paint_dial(ui, &slots, chosen);
        });
        ui.ctx().request_repaint();
    });
}

/// The segmented dial: N segments on the outer ring, a gauge ring inside,
/// and a readout in the centre. The segment under the cursor lights up
/// (accent outline, soft accent inside) with a beam from the centre.
fn paint_dial(ui: &egui::Ui, slots: &[String], chosen: Option<usize>) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let t = super::theme::t(ui);
    let bold = |size: f32| egui::FontId::new(size, super::theme::bold_family());
    let center = ui.max_rect().center();
    let painter = ui.painter();
    let (r_out, r_in, r_gauge) = (WHEEL / 2.0 - 10.0, WHEEL / 2.0 - 56.0, WHEEL / 2.0 - 68.0);
    // a square dark panel (the window cannot be see-through), the dial on it
    painter.rect(ui.max_rect(), 0, t.sidebar, egui::Stroke::new(1.0, t.rail_tool), egui::StrokeKind::Inside);
    let n = slots.len();
    let sector = TAU / n as f32;
    let gap = 2.5_f32.to_radians().min(sector * 0.2);
    let at = |angle: f32, r: f32| center + egui::vec2(angle.cos(), angle.sin()) * r;
    for (index, name) in slots.iter().enumerate() {
        // slot 0 at the top, clockwise
        let mid = index as f32 * sector - FRAC_PI_2;
        let (from, to) = (mid - sector / 2.0 + gap / 2.0, mid + sector / 2.0 - gap / 2.0);
        let lit = chosen == Some(index);
        let steps = ((to - from) / 0.05).ceil().max(2.0) as usize;
        let angle = |k: usize| from + (to - from) * k as f32 / steps as f32;
        // a ring segment is not convex: one mesh of thin quads (no seams between them)
        let color = if lit { t.rail_soft } else { t.rail_tool };
        let mut mesh = egui::Mesh::default();
        for k in 0..=steps {
            mesh.colored_vertex(at(angle(k), r_out), color);
            mesh.colored_vertex(at(angle(k), r_in), color);
        }
        for k in 0..steps as u32 {
            let i = 2 * k;
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i + 1, i + 3, i + 2);
        }
        painter.add(egui::Shape::mesh(mesh));
        if lit {
            let mut outline: Vec<egui::Pos2> = (0..=steps).map(|k| at(angle(k), r_out)).collect();
            outline.extend((0..=steps).rev().map(|k| at(angle(k), r_in)));
            painter.add(egui::Shape::closed_line(outline, egui::Stroke::new(1.5, t.accent)));
            // brackets just outside the segment's ends, and a beam from the centre
            for edge in [from, to] {
                painter.line_segment([at(edge, r_out + 3.0), at(edge, r_out + 8.0)], egui::Stroke::new(2.0, t.accent));
            }
            painter.line_segment([at(mid, 36.0), at(mid, r_gauge - 4.0)], egui::Stroke::new(1.5, t.accent));
        }
        let label_at = at(mid, (r_out + r_in) / 2.0);
        let ink = if lit { t.rail_ink } else { t.rail_text };
        painter.text(label_at - egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, format!("{:02}", index + 1), bold(10.0), ink);
        let label: String = name.chars().take(6).collect();
        painter.text(label_at + egui::vec2(0.0, 7.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), ink);
    }
    // the gauge: a thin ring, lit over the chosen segment's span
    painter.circle_stroke(center, r_gauge, egui::Stroke::new(2.0, t.rail_tool));
    if let Some(index) = chosen {
        let start = index as f32 * sector - FRAC_PI_2 - sector / 2.0;
        let points = ((sector / 0.04) as usize).max(8);
        let arc: Vec<egui::Pos2> = (0..=points).map(|k| at(start + sector * k as f32 / points as f32, r_gauge)).collect();
        painter.add(egui::Shape::line(arc, egui::Stroke::new(3.0, t.accent)));
    }
    // the readout in the middle
    match chosen {
        Some(index) => {
            painter.text(center - egui::vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, format!("No.{:02}", index + 1), bold(11.0), t.rail_text);
            let name: String = slots[index].chars().take(8).collect();
            painter.text(center + egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, name, bold(15.0), t.rail_ink);
        }
        None => {
            painter.text(center, egui::Align2::CENTER_CENTER, tr("Let go to run"), egui::FontId::proportional(11.0), t.rail_text);
        }
    }
}

/// The list style: a column to the right of the cursor, so nothing is chosen
/// until the cursor moves onto a row.
fn list(app: &mut App, ctx: &egui::Context, slots: &[String]) {
    let accent = super::accent(&app.config);
    let Some(state) = app.wheel.as_mut() else { return };
    let height = HEAD_H + ROW_H * slots.len() as f32 + 8.0;
    let (cx, cy) = state.center;
    let scale = win::scale_at(cx, cy);
    // in desktop pixels, then placed by hand (see win::place_window)
    let (left_px, top_px) = (cx + (14.0 * scale) as i32, cy - ((HEAD_H + ROW_H / 2.0) * scale) as i32);
    win::place_window("AutoClicker loadout", left_px, top_px);
    let (left, top) = (left_px as f32 / scale, top_px as f32 / scale);
    let (mx, my) = win::cursor();
    let (px, py) = ((mx - left_px) as f32 / scale, (my - top_px) as f32 / scale);
    state.chosen = (px >= 0.0 && px < LIST_W && py >= HEAD_H)
        .then(|| ((py - HEAD_H) / ROW_H) as usize)
        .filter(|i| *i < slots.len());
    let chosen = state.chosen;
    let builder = egui::ViewportBuilder::default()
        .with_title("AutoClicker loadout")
        .with_position(egui::pos2(left, top))
        .with_inner_size([LIST_W, height])
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("wheel"), builder, |ui, _| {
        let t = super::theme::tokens(ui.visuals().dark_mode, accent);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.elevated)).show(ui, |ui| {
            let area = ui.max_rect();
            let painter = ui.painter();
            painter.rect_stroke(area, 0, (1.0, t.separator_hex), egui::StrokeKind::Inside);
            let head = egui::Rect::from_min_size(area.min, egui::vec2(LIST_W, HEAD_H));
            painter.text(
                head.left_center() + egui::vec2(14.0, 0.0),
                egui::Align2::LEFT_CENTER,
                tr("Run which?"),
                egui::FontId::new(13.0, super::theme::bold_family()),
                t.secondary,
            );
            for (index, name) in slots.iter().enumerate() {
                let row = egui::Rect::from_min_size(area.min + egui::vec2(4.0, HEAD_H + ROW_H * index as f32), egui::vec2(LIST_W - 8.0, ROW_H));
                let on = chosen == Some(index);
                if on {
                    painter.rect(row, 0, t.accent_soft, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                }
                let (number, text) = if on { (t.label, t.label) } else { (t.tertiary, t.label) };
                painter.text(row.left_center() + egui::vec2(12.0, 0.0), egui::Align2::LEFT_CENTER, (index + 1).to_string(), egui::FontId::proportional(13.0), number);
                painter.text(row.left_center() + egui::vec2(34.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), text);
            }
        });
        ui.ctx().request_repaint();
    });
}
