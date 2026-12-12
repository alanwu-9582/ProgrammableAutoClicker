//! Schedule, loadout, images, console, preferences and help.

use super::{App, Confirmed, Dialog, SnipPurpose, level_color, theme};
use crate::engine::Level;
use crate::i18n::{fmt, tr};
use crate::model::{Slot, TimeSlot};
use crate::schedule::{self, CYCLES, DAY};
use eframe::egui::{self, Color32, RichText, class::HasClasses as _};
use serde_json::json;

/// A small preview of an image file (cached per path).
pub fn thumbnail(app: &mut App, ui: &mut egui::Ui, path: &str, max: f32) {
    let ctx = ui.ctx().clone();
    let texture = app
        .textures
        .entry(path.to_string())
        .or_insert_with(|| {
            let image = image::open(path).ok()?.to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            Some(ctx.load_texture(path, color, egui::TextureOptions::LINEAR))
        })
        .clone();
    match texture {
        Some(texture) => {
            let size = texture.resolution_vec2();
            let scale = (max / size.x.max(size.y)).min(1.0);
            ui.add(egui::Image::new(&texture).fit_to_exact_size(size * scale)).on_hover_text(format!(
                "{path}\n{}×{}",
                size.x, size.y
            ));
        }
        None => {
            ui.colored_label(level_color(Level::Error, ui.visuals().dark_mode), tr("Unreadable image."));
        }
    }
}

// ---------------------------------------------------------------------------
// schedule
// ---------------------------------------------------------------------------

fn cycle_label(cycle: i64) -> String {
    match cycle {
        60 => tr("Every hour"),
        DAY => tr("Every day"),
        c => fmt("Every %d hours", &[&(c / 60)]),
    }
}

/// Minutes into the cycle, in one box as HH:MM (type "1:30" or drag).
fn offset_editor(ui: &mut egui::Ui, offset: &mut i64, cycle: i64, id: impl std::hash::Hash + std::fmt::Debug) {
    ui.push_id(id, |ui| {
        ui.spacing_mut().interact_size.x = 96.0;
        ui.add(
            egui::DragValue::new(offset)
                .range(0..=cycle)
                .custom_formatter(|v, _| format!("{:02}:{:02}", v as i64 / 60, v as i64 % 60))
                .custom_parser(|text| {
                    let mut parts = text.trim().splitn(2, ':');
                    let first: f64 = parts.next()?.trim().parse().ok()?;
                    Some(match parts.next() {
                        Some(m) => first * 60.0 + m.trim().parse::<f64>().ok()?,
                        None => first,
                    })
                }),
        );
    });
}

/// "15 min", "2 h", "1 h 30 min".
fn length_text(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => fmt("%d min", &[&m]),
        (h, 0) => fmt("%d h", &[&h]),
        (h, m) => fmt("%d h %d min", &[&h, &m]),
    }
}

/// One row of a list, in a box with a hairline (the schedule and loadout rows).
fn row_box(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let t = theme::t(ui);
    egui::Frame::new()
        .fill(t.content)
        .stroke(egui::Stroke::new(1.0, t.separator_hex))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(add);
        });
    ui.add_space(6.0);
}

pub fn schedule(app: &mut App, ui: &mut egui::Ui) {
    let tip = tr("Run groups in time slots. The slots repeat every cycle, counted from midnight.");
    theme::page_header(ui, "Schedule", &tip, |ui| {
        let running = app.scheduler.is_some();
        let (text, glyph) = if running { (tr("Stop schedule"), "⏹") } else { (tr("Run schedule"), "▶") };
        if theme::icon_button(ui, running || !app.busy(), theme::primary(theme::with_icon_room(&text)), glyph, true).clicked() {
            if running {
                app.stop_all();
            } else {
                app.start_schedule();
            }
        }
        egui::ComboBox::from_id_salt("schedule-cycle").selected_text(cycle_label(app.project.schedule_cycle)).width(140.0).show_ui(ui, |ui| {
            for cycle in CYCLES {
                ui.selectable_value(&mut app.project.schedule_cycle, cycle, cycle_label(cycle));
            }
        });
        ui.label(tr("Schedule repeats"));
    });
    timeline(app, ui);
    ui.separator();

    let names: Vec<String> = app.project.groups.iter().filter(|g| !g.is_function).map(|g| g.name.clone()).collect();
    let cycle = app.project.schedule_cycle;
    let mut remove = None;
    egui::ScrollArea::vertical().id_salt("slots").show(ui, |ui| {
        let full = egui::vec2(ui.available_width(), theme::ROW);
        if ui.add(egui::Button::new(format!("＋  {}", tr("Add time slot"))).min_size(full)).clicked() {
            // continue after the last slot, half an hour (or a sixth of the cycle) long
            let start = app.project.schedule.last().map(|s| schedule::span(s, cycle).1 % cycle).unwrap_or(0);
            let length = if cycle <= 60 { 30 } else { (cycle / 6).max(30) };
            app.project.schedule.push(TimeSlot {
                start: schedule::clock(start),
                end: schedule::clock((start + length) % cycle),
                groups: vec![],
            });
        }
        if app.project.schedule.is_empty() {
            theme::empty_state(ui, "🕒", &tr("No time slots"), &tr("Add a time slot to run groups at set times."));
        }
        for (index, slot) in app.project.schedule.iter_mut().enumerate() {
            row_box(ui, |ui| {
                let t = theme::t(ui);
                let (bar, _) = ui.allocate_exact_size(egui::vec2(4.0, theme::ROW), egui::Sense::hover());
                ui.painter().rect_filled(bar, 0, slot_color(index, t.dark));
                let (clock, _) = ui.allocate_exact_size(egui::vec2(16.0, theme::ROW), egui::Sense::hover());
                super::icons::paint(ui.painter(), egui::Rect::from_center_size(clock.center(), egui::vec2(16.0, 16.0)), "schedule", t.secondary);
                let start = schedule::minutes(&slot.start) % cycle;
                let stored_end = schedule::minutes(&slot.end) % cycle;
                // an end at the cycle's start reads as the cycle's end (:30 - :60)
                let end = if stored_end == 0 && start != 0 { cycle } else { stored_end };
                let (mut new_start, mut new_end) = (start, end);
                ui.label(RichText::new(tr("Slot from")).color(t.secondary));
                offset_editor(ui, &mut new_start, cycle, ("start", index));
                ui.label(RichText::new(tr("Slot to")).color(t.secondary));
                offset_editor(ui, &mut new_end, cycle, ("end", index));
                if new_start != start {
                    slot.start = schedule::clock(new_start % cycle);
                }
                if new_end != end {
                    slot.end = schedule::clock(new_end % cycle);
                }
                let (from, to) = schedule::span(slot, cycle);
                let (length, _) = ui.allocate_exact_size(egui::vec2(110.0, theme::ROW), egui::Sense::hover());
                ui.painter().text(length.left_center() + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, length_text(to - from), egui::FontId::proportional(13.0), t.secondary);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::icon(ui, "🗑", &tr("Remove"), true).clicked() {
                        remove = Some(index);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let label = if slot.groups.is_empty() { tr("No groups") } else { slot.groups.join("、") };
                        group_picker(ui, ("schedule", index), &names, &mut slot.groups, label);
                    });
                });
            });
        }
    });
    if let Some(index) = remove {
        app.project.schedule.remove(index);
    }
}

fn slot_color(index: usize, dark: bool) -> Color32 {
    let t = theme::tokens(dark, Color32::GRAY);
    [t.blue, t.orange, t.green, t.purple, t.teal, t.red][index % 6]
}

/// Which groups a slot runs: one chip per group, on or off.
/// The groups a slot runs: a button that names them (`label`), and a dialog to pick them.
fn group_picker(ui: &mut egui::Ui, salt: (&str, usize), names: &[String], groups: &mut Vec<String>, label: String) {
    let id = ui.make_persistent_id(("pick-groups", salt));
    // the layers icon, then the words; drawn by hand so the icon never covers them
    let t = theme::t(ui);
    let font = egui::FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(label, font, t.label);
    let width = (22.0 + galley.size().x).min(ui.available_width().max(60.0));
    let sense = if names.is_empty() { egui::Sense::hover() } else { egui::Sense::click() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, theme::ROW), sense);
    let ink = if names.is_empty() { t.tertiary } else if response.hovered() { t.trace } else { t.label };
    let icon = egui::Rect::from_center_size(egui::pos2(rect.left() + 8.0, rect.center().y), egui::vec2(16.0, 16.0));
    super::icons::paint(ui.painter(), icon, "layers", ink);
    let text_at = egui::pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect).galley_with_override_text_color(text_at, galley, ink);
    if names.is_empty() {
        response.on_hover_text(tr("Add a group on the Script page first."));
        return;
    }
    if response.clicked() {
        ui.data_mut(|d| d.insert_temp(id, true));
    }
    if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        return;
    }
    let frame = egui::Frame::popup(ui.style()).inner_margin(egui::Margin { left: 28, right: 28, top: 24, bottom: 22 });
    let modal = egui::Modal::new(id.with("modal")).frame(frame).show(ui.ctx(), |ui| {
        ui.set_width(460.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new(tr("Choose groups")).size(18.0).family(theme::bold_family()));
        let chips = theme::grid(ui, names.len(), 3, 6.0, |i, _| {
            (egui::Button::selectable(groups.contains(&names[i]), names[i].clone()).with_class(theme::CHIP), true)
        });
        for (response, name) in chips.into_iter().zip(names) {
            if response.clicked() {
                if groups.contains(name) {
                    groups.retain(|g| g != name);
                } else {
                    groups.push(name.clone());
                }
            }
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(theme::primary(tr("Done"))).clicked()).inner
    });
    if modal.inner || modal.should_close() {
        ui.data_mut(|d| d.remove::<bool>(id));
    }
}

/// The cycle as a bar: each slot a coloured span, and a "now" marker.
fn timeline(app: &App, ui: &mut egui::Ui) {
    let cycle = app.project.schedule_cycle as f32;
    let width = ui.available_width();
    let lanes = app.project.schedule.len().max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 18.0 * lanes + 22.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let t = theme::t(ui);
    painter.rect_filled(rect, 0, t.fill);
    // inset so the first and last hour labels are not cut off
    let bar = egui::Rect::from_min_max(rect.min + egui::vec2(18.0, 0.0), egui::pos2(rect.max.x - 18.0, rect.max.y - 18.0));
    let x = |minute: f32| bar.min.x + bar.width() * (minute / cycle);
    // ticks
    let step = if cycle <= 60.0 {
        10.0
    } else if cycle <= 360.0 {
        60.0
    } else {
        120.0
    };
    let mut tick = 0.0;
    while tick <= cycle {
        let px = x(tick);
        painter.line_segment([egui::pos2(px, bar.min.y), egui::pos2(px, bar.max.y)], (1.0, t.separator_hex));
        let label = if cycle <= 60.0 { format!(":{:02}", tick as i64) } else { format!("{}:00", tick as i64 / 60) };
        painter.text(egui::pos2(px, rect.max.y - 2.0), egui::Align2::CENTER_BOTTOM, label, egui::FontId::proportional(10.0), t.secondary);
        tick += step;
    }
    for (index, slot) in app.project.schedule.iter().enumerate() {
        let (start, end) = schedule::span(slot, app.project.schedule_cycle);
        let lane_top = bar.min.y + 2.0 + index as f32 * 18.0;
        let color = slot_color(index, t.dark);
        let draw = |a: f32, b: f32| {
            let r = egui::Rect::from_min_max(egui::pos2(x(a), lane_top), egui::pos2(x(b), lane_top + 15.0));
            painter.rect_filled(r, 0.0, color.gamma_multiply(0.85));
            let text = if slot.groups.is_empty() { "—".to_string() } else { slot.groups.join(", ") };
            painter.with_clip_rect(r).text(r.left_center() + egui::vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(11.0), Color32::WHITE);
        };
        if end as f32 > cycle {
            draw(start as f32, cycle);
            draw(0.0, end as f32 - cycle);
        } else {
            draw(start as f32, end as f32);
        }
    }
    use chrono::Timelike;
    let now = chrono::Local::now();
    let minute = ((now.hour() * 60 + now.minute()) as i64 % app.project.schedule_cycle) as f32 + now.second() as f32 / 60.0;
    let px = x(minute);
    painter.line_segment([egui::pos2(px, bar.min.y), egui::pos2(px, bar.max.y)], (2.0, t.red));
}

// ---------------------------------------------------------------------------
// loadout
// ---------------------------------------------------------------------------

pub fn loadout(app: &mut App, ui: &mut egui::Ui) {
    let tip = fmt(
        "Hold %s to open the loadout, point at a slot and let go to run its groups. A short tap runs every enabled group.",
        &[&app.config.hotkey("start").to_uppercase()],
    );
    theme::page_header(ui, "Loadout", &tip, |ui| {
        let mut style = (app.config.text("loadout_style") == "list") as usize;
        if theme::segmented(ui, &mut style, &[tr("Wheel"), tr("List")], false).on_hover_text(tr("How the loadout looks while the key is held")).changed() {
            app.config.set("loadout_style", json!(if style == 1 { "list" } else { "wheel" }));
            app.config.save();
        }
    });
    let names: Vec<String> = app.project.groups.iter().filter(|g| !g.is_function).map(|g| g.name.clone()).collect();
    let mut remove = None;
    let mut swap = None;
    let count = app.project.loadout.len();
    egui::ScrollArea::vertical().id_salt("loadout").show(ui, |ui| {
        let full = egui::vec2(ui.available_width(), theme::ROW);
        if ui.add_enabled(count < 8, egui::Button::new(format!("＋  {}", tr("Add slot"))).min_size(full)).clicked() {
            app.project.loadout.push(Slot { name: fmt("Slot %d", &[&(count + 1)]), groups: vec![] });
        }
        if count == 0 {
            theme::empty_state(ui, "◎", &tr("No slots"), &tr("Add a slot to pick groups by holding the start key."));
        }
        for (index, slot) in app.project.loadout.iter_mut().enumerate() {
            row_box(ui, |ui| {
                let (number, _) = ui.allocate_exact_size(egui::vec2(24.0, theme::ROW), egui::Sense::hover());
                ui.painter().text(number.center(), egui::Align2::CENTER_CENTER, (index + 1).to_string(), egui::FontId::new(16.0, theme::bold_family()), theme::t(ui).label);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if theme::icon(ui, "🗑", &tr("Remove"), true).clicked() {
                        remove = Some(index);
                    }
                    if theme::icon(ui, "↓", &tr("Move down"), index + 1 < count).clicked() {
                        swap = Some((index, index + 1));
                    }
                    if theme::icon(ui, "↑", &tr("Move up"), index > 0).clicked() {
                        swap = Some((index, index - 1));
                    }
                    ui.add_space(8.0);
                    let label = fmt("%d group(s)", &[&slot.groups.len()]);
                    let tip = if slot.groups.is_empty() { tr("No groups") } else { slot.groups.join("、") };
                    ui.scope(|ui| {
                        // a fixed width, so the names line up from row to row
                        ui.set_width(120.0);
                        group_picker(ui, ("loadout", index), &names, &mut slot.groups, label);
                    })
                    .response
                    .on_hover_text(tip);
                    ui.add_space(8.0);
                    // the name takes the rest of the row
                    // an unnamed slot goes by its groups' names, as on the wheel
                    let hint = if slot.groups.is_empty() { tr("Name") } else { slot.groups.join(", ") };
                    ui.add(egui::TextEdit::singleline(&mut slot.name).hint_text(hint).desired_width(ui.available_width()));
                });
            });
        }
    });
    if let Some(index) = remove {
        app.project.loadout.remove(index);
    }
    if let Some((a, b)) = swap {
        app.project.loadout.swap(a, b);
    }
}

// ---------------------------------------------------------------------------
// images
// ---------------------------------------------------------------------------

pub fn images(app: &mut App, ui: &mut egui::Ui) {
    let tip = tr("Blocks use an image as @name. Its search area, when set, wins over the block's own.");
    theme::page_header(ui, "Images", &tip, |ui| {
        {
            if ui.button(format!("＋  {}", tr("Add from file…"))).clicked() {
                if let Some(file) =
                    rfd::FileDialog::new().set_title(tr("Choose an image")).add_filter("Images", &["png", "jpg", "jpeg", "bmp"]).pick_file()
                {
                    let path = crate::storage::plain(&file);
                    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
                    let name = app.project.unique_image_name(&stem);
                    app.project.images.push((name, crate::model::ImageObject { path, region: json!([]), auto: false }));
                }
            }
            let key = app.config.hotkey("capture_region").to_uppercase();
            if ui.add(theme::primary(format!("⬚  {}", tr("Capture image")))).on_hover_text(format!("{key} / Ctrl+Shift+K")).clicked() {
                app.begin_snip(SnipPurpose::Capture, ui.ctx());
            }
        }
    });
    let usage = app.project.image_usage();
    let mut rename = None;
    let mut delete = None;
    egui::ScrollArea::vertical().id_salt("images").show(ui, |ui| {
        let count = app.project.images.len();
        if count == 0 {
            theme::empty_state(ui, "🖼", &tr("No images yet."), &tr("Capture part of the screen, or add an image file."));
        }
        for index in 0..count {
            let (name, item) = app.project.images[index].clone();
            let t = theme::t(ui);
            if index > 0 {
                ui.separator();
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    thumbnail(app, ui, &item.path, 96.0);
                    ui.vertical(|ui| {
                        let mut edited = name.clone();
                        ui.horizontal(|ui| {
                            ui.label("@");
                            let response = ui.add(egui::TextEdit::singleline(&mut edited).desired_width(200.0));
                            if response.lost_focus() && edited != name {
                                rename = Some((name.clone(), edited.clone()));
                            }
                            let used = usage.iter().find(|(n, _)| *n == name).map(|(_, c)| *c).unwrap_or(0);
                            ui.label(RichText::new(fmt("used by %d block(s)", &[&used])).color(t.secondary));
                            if item.auto {
                                ui.label(RichText::new(tr("(picked in a block)")).small().color(t.secondary));
                            }
                        });
                        ui.label(RichText::new(&item.path).small().color(t.secondary));
                        // the search area, then Replace and Delete on the same row
                        ui.horizontal(|ui| {
                            ui.label(tr("Search in"));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let same = egui::vec2(theme::text_width(ui, &tr("Replace…")).max(theme::text_width(ui, &tr("Delete"))), 0.0);
                                if ui.add(theme::danger(tr("Delete")).min_size(same)).clicked() {
                                    delete = Some((name.clone(), usage.iter().any(|(n, c)| *n == name && *c > 0)));
                                }
                                if ui.add(egui::Button::new(tr("Replace…")).min_size(same)).clicked() {
                                    if let Some(file) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "bmp"]).pick_file() {
                                        if let Some(slot) = app.project.image_mut(&name) {
                                            slot.path = crate::storage::plain(&file);
                                            slot.auto = false;
                                        }
                                    }
                                }
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    let mut region = item.region.clone();
                                    super::editor::target_editor(app, ui, &mut region, ("image-region", index), Some(SnipPurpose::ImageRegion(name.clone())));
                                    if region != item.region {
                                        if let Some(slot) = app.project.image_mut(&name) {
                                            slot.region = region;
                                        }
                                    }
                                });
                            });
                        });
                    });
                });
            });
        }
    });
    if let Some((old, new)) = rename {
        app.project.rename_image(&old, &new);
    }
    if let Some((name, used)) = delete {
        if used {
            app.dialog = Some(Dialog::Confirm {
                text: fmt("“%s” is used by blocks. Delete it anyway?", &[&name]),
                action: Confirmed::DeleteImage(name),
            });
        } else {
            app.project.images.retain(|(n, _)| *n != name);
        }
    }
}

// ---------------------------------------------------------------------------
// console
// ---------------------------------------------------------------------------

pub fn console(app: &mut App, ui: &mut egui::Ui) {
    run_table(app, ui);
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("Console")).heading().family(theme::bold_family()));
        ui.label(tr("Show every step"));
        theme::switch(ui, &mut app.show_steps);
        if ui.button(tr("Clear")).clicked() {
            app.logs.clear();
        }
        if ui.button(tr("Variables")).on_hover_text(tr("Write every variable's value to the console")).clicked() {
            let mut values: Vec<_> = app.engine.variables.snapshot().into_iter().collect();
            values.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, value) in values {
                app.log(format!("{name} = {}", crate::variables::display(&value)), Level::Info);
            }
        }
    });
    let dark = ui.visuals().dark_mode;
    let show_steps = app.show_steps;
    let lines: Vec<_> = app.logs.iter().filter(|l| show_steps || l.level != Level::Debug).collect();
    egui::ScrollArea::vertical().id_salt("console").stick_to_bottom(true).auto_shrink([false, false]).show_rows(
        ui,
        18.0,
        lines.len(),
        |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for entry in &lines[range] {
                ui.horizontal(|ui| {
                    ui.set_min_height(18.0);
                    ui.label(RichText::new(&entry.time).monospace().size(13.0).color(theme::t(ui).secondary));
                    if !entry.group.is_empty() {
                        ui.label(RichText::new(format!("[{}]", entry.group)).family(theme::bold_family()));
                    }
                    ui.label(RichText::new(&entry.message).color(level_color(entry.level, dark)));
                });
            }
        },
    );
}

/// What is running now: each group's state and counts, and every variable.
fn run_table(app: &mut App, ui: &mut egui::Ui) {
    let t = theme::t(ui);
    let names = app.engine.runner_names();
    let id = ui.make_persistent_id("run-table-pick");
    let picked: Option<String> = ui.data(|d| d.get_temp::<String>(id)).filter(|n| names.contains(n));
    ui.horizontal(|ui| {
        ui.label(theme::headline(&tr("Running")));
        if names.is_empty() {
            ui.label(RichText::new(tr("No group is running")).color(t.secondary));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(picked.is_some(), theme::danger(tr("Stop selected group"))).clicked() {
                if let Some(name) = &picked {
                    app.engine.stop(name);
                }
            }
        });
    });
    const ROW_H: f32 = 26.0;
    let height = 160.0;
    let gap = 12.0;
    let total = ui.available_width();
    let left = ((total - gap) * 0.64).floor();
    // the columns after the name, right-aligned, fixed widths
    let group_cols = [(tr("State"), 140.0), (tr("Runs"), 70.0), (tr("Hits"), 90.0), (tr("Elapsed"), 80.0)];
    let mut values: Vec<_> = app.engine.variables.snapshot().into_iter().collect();
    values.sort_by(|a, b| a.0.cmp(&b.0));
    let paint_row = |ui: &egui::Ui, rect: egui::Rect, first: &str, rest: &[(String, f32)], color: Color32, font: egui::FontId| {
        let painter = ui.painter();
        painter.text(rect.left_center() + egui::vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, first, font.clone(), color);
        let mut x = rect.right() - 10.0;
        for (text, width) in rest.iter().rev() {
            painter.text(egui::pos2(x, rect.center().y), egui::Align2::RIGHT_CENTER, text, font.clone(), color);
            x -= width;
        }
    };
    let mut clicked = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (width, is_groups) in [(left, true), (total - gap - left, false)] {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            ui.painter().rect(rect, 0, t.content, egui::Stroke::new(1.0, t.separator_hex), egui::StrokeKind::Inside);
            let head = egui::Rect::from_min_size(rect.min, egui::vec2(width, 30.0));
            let header: Vec<(String, f32)> = if is_groups { group_cols.iter().map(|(l, w)| (l.clone(), *w)).collect() } else { vec![] };
            let first = if is_groups { tr("Group") } else { tr("Variable") };
            paint_row(ui, head, &first, &header, t.secondary, egui::FontId::proportional(13.0));
            if !is_groups {
                ui.painter().text(head.left_center() + egui::vec2(width * 0.4, 0.0), egui::Align2::LEFT_CENTER, tr("Value"), egui::FontId::proportional(13.0), t.secondary);
            }
            ui.painter().hline(rect.x_range(), head.bottom(), egui::Stroke::new(1.0, t.separator_hex));
            let body = egui::Rect::from_min_max(egui::pos2(rect.left() + 1.0, head.bottom() + 1.0), rect.max - egui::vec2(1.0, 1.0));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("run-table", is_groups)));
            egui::ScrollArea::vertical().id_salt(("run-table-scroll", is_groups)).auto_shrink([false, false]).show(&mut inner, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let font = egui::FontId::proportional(13.0);
                if is_groups {
                    for name in &names {
                        let Some(status) = app.engine.status(name) else { continue };
                        let (row, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), egui::Sense::click());
                        if picked.as_ref() == Some(name) {
                            ui.painter().rect(row, 0, t.accent_soft, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                        } else if response.hovered() {
                            ui.painter().rect_filled(row, 0, t.fill);
                        }
                        let seconds = status.started.map(|s| s.elapsed().as_secs()).unwrap_or(0);
                        let state = match status.wait_left() {
                            Some(left) => format!("{} · {left}", tr(status.state)),
                            None => tr(status.state),
                        };
                        let cells = [
                            state,
                            status.iterations.to_string(),
                            status.matches.to_string(),
                            format!("{}:{:02}", seconds / 60, seconds % 60),
                        ];
                        let rest: Vec<(String, f32)> = cells.into_iter().zip(group_cols.iter().map(|c| c.1)).collect();
                        paint_row(ui, row, name, &rest, t.label, font.clone());
                        if response.clicked() {
                            clicked = Some(name.clone());
                        }
                    }
                } else {
                    for (name, value) in &values {
                        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_H), egui::Sense::hover());
                        paint_row(ui, row, name, &[], t.label, font.clone());
                        let shown = crate::variables::display(value);
                        ui.painter().text(row.left_center() + egui::vec2(width * 0.4, 0.0), egui::Align2::LEFT_CENTER, shown, font.clone(), t.label);
                    }
                }
            });
        }
    });
    if let Some(name) = clicked {
        ui.data_mut(|d| d.insert_temp(id, name));
    }
}

// ---------------------------------------------------------------------------
// preferences
// ---------------------------------------------------------------------------

fn key_name(key: egui::Key) -> String {
    match key {
        egui::Key::ArrowUp => "up".into(),
        egui::Key::ArrowDown => "down".into(),
        egui::Key::ArrowLeft => "left".into(),
        egui::Key::ArrowRight => "right".into(),
        other => other.name().to_lowercase().replace(' ', ""),
    }
}

pub fn settings(app: &mut App, ui: &mut egui::Ui) {
    theme::page_header(ui, "Preferences", "", |_| {});
    let before = app.config.data.clone();
    egui::ScrollArea::vertical().id_salt("prefs").auto_shrink([false, false]).show(ui, |ui| {
        // a reading width, not the whole window
        ui.set_max_width(640.0);
        theme::titled_box(ui, "Appearance", |ui| {
            theme::field_row(ui, &tr("Language"), |ui| {
                let language = app.config.text("language");
                let codes = ["auto", "en", "zh_TW"];
                let mut index = codes.iter().position(|c| *c == language).unwrap_or(0);
                if theme::segmented(ui, &mut index, &[tr("Automatic"), "English".into(), "繁體中文".into()], true).changed() {
                    app.config.set("language", json!(codes[index]));
                    crate::i18n::set_language(codes[index]);
                }
            });
            theme::field_row(ui, &tr("Theme"), |ui| {
                let codes = ["auto", "light", "dark"];
                let theme_code = app.config.text("theme");
                let mut index = codes.iter().position(|c| *c == theme_code).unwrap_or(0);
                if theme::segmented(ui, &mut index, &[tr("Automatic"), tr("Light"), tr("Dark")], true).changed() {
                    app.config.set("theme", json!(codes[index]));
                }
            });
            theme::field_row(ui, &tr("Accent colour"), |ui| {
                let mut color = super::accent(&app.config);
                ui.spacing_mut().interact_size = egui::vec2(ui.available_width(), theme::ROW);
                if ui.color_edit_button_srgba(&mut color).changed() {
                    app.config.set("accent", json!(format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())));
                }
            });
            switch(app, ui, "always_on_top", "Keep the window on top");
        });
        ui.separator();
        theme::titled_box(ui, "Running", |ui| {
            int(app, ui, "start_countdown", "Countdown before start", 0..=30, " s");
            theme::field_row(ui, &tr("When a run starts, show"), |ui| {
                let codes = ["none", "console", "flow"];
                let current = app.config.text("page_on_run");
                let mut index = codes.iter().position(|c| *c == current).unwrap_or(0);
                if theme::segmented(ui, &mut index, &[tr("Stay"), tr("Console"), tr("Flow")], true).changed() {
                    app.config.set("page_on_run", json!(codes[index]));
                }
            });
            theme::field_row(ui, &tr("Input method"), |ui| {
                let codes = ["game", "standard"];
                let current = app.config.text("input_mode");
                let mut index = codes.iter().position(|c| *c == current).unwrap_or(0);
                let response = theme::segmented(ui, &mut index, &[tr("Game"), tr("Standard")], true);
                if response.changed() {
                    app.config.set("input_mode", json!(codes[index]));
                }
                response.on_hover_text(tr("Game: works in games such as Roblox. Standard: plain input, for apps that ignore game input."));
            });
            switch(app, ui, "run_as_admin", "Run as administrator (hotkeys also work in apps that run as administrator)");
            if app.config.bool("run_as_admin") && !crate::win::elevated() {
                ui.label(egui::RichText::new(tr("Takes effect the next time AutoClicker starts.")).color(theme::t(ui).secondary));
            }
            switch(app, ui, "failsafe", "Fail-safe: move the mouse into a screen corner to abort");
            switch(app, ui, "stop_on_error", "Stop a group when a block fails");
            theme::field_row(ui, &tr("Default match level"), |ui| {
                let mut threshold = app.config.float("default_threshold");
                theme::slider_fill(ui);
                let slider = egui::Slider::new(&mut threshold, 0.3..=1.0).step_by(0.01).custom_formatter(|v, _| crate::actions::render_percent(v));
                if ui.add(slider).changed() {
                    app.config.set("default_threshold", json!((threshold * 100.0).round() / 100.0));
                }
            });
            int(app, ui, "poll_interval", "Check the screen every", 30..=5000, " ms");
            switch(app, ui, "grayscale", "Match images in grayscale (faster)");
            switch(app, ui, "multi_scale", "Also try images 10% smaller and larger");
        });
        ui.separator();
        theme::titled_box(ui, "Files", |ui| {
            switch(app, ui, "autosave", "Keep a recovery copy of the open script");
            int(app, ui, "autosave_interval", "Recovery copy every", 5..=3600, " s");
            switch(app, ui, "restore_last_session", "Reopen the last script at start");
            int(app, ui, "log_limit", "Console lines kept", 50..=10000, "");
        });
        ui.separator();
        theme::titled_box(ui, "Hotkeys", |ui| {
            for (name, label) in [
                ("start", "Run all (hold: loadout)"),
                ("pause", "Pause / resume"),
                ("stop", "Stop"),
                ("pick_point", "Pick the cursor position"),
                ("capture_region", "Capture an image"),
            ] {
                theme::field_row(ui, &tr(label), |ui| {
                    let recording = app.recording_hotkey.as_deref() == Some(name);
                    let shown = if recording { tr("Press a key…") } else { app.config.hotkey(name).to_uppercase() };
                    let width = ui.available_width() - theme::ROW - ui.spacing().item_spacing.x;
                    let button = egui::Button::selectable(recording, RichText::new(shown).monospace()).min_size(egui::vec2(width, theme::ROW));
                    if ui.add(button).on_hover_text(tr("Click, then press the new key")).clicked() {
                        app.recording_hotkey = if recording { None } else { Some(name.to_string()) };
                    }
                    if theme::icon(ui, "✕", &tr("Clear"), true).clicked() {
                        app.config.set_hotkey(name, "");
                    }
                });
            }
        });
        ui.add_space(12.0);
    });
    // record the next key press (with modifiers) as the hotkey
    if let Some(name) = app.recording_hotkey.clone() {
        app.set_hotkeys_suspended(true);
        let pressed = ui.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        if let Some((key, modifiers)) = pressed {
            if key != egui::Key::Escape {
                let mut parts = vec![];
                if modifiers.ctrl {
                    parts.push("ctrl".to_string());
                }
                if modifiers.shift {
                    parts.push("shift".to_string());
                }
                if modifiers.alt {
                    parts.push("alt".to_string());
                }
                parts.push(key_name(key));
                app.config.set_hotkey(&name, &parts.join("+"));
            }
            app.recording_hotkey = None;
            app.set_hotkeys_suspended(false);
        }
    } else {
        // also when the change was cancelled by clicking the button again
        app.set_hotkeys_suspended(false);
    }
    if app.config.data != before {
        app.config.save();
        app.apply_hotkeys();
        app.apply_theme(ui.ctx());
        let level = if app.config.bool("always_on_top") { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }
}

fn switch(app: &mut App, ui: &mut egui::Ui, key: &str, label: &str) {
    let mut value = app.config.bool(key);
    if theme::switch_row(ui, &tr(label), &mut value) {
        app.config.set(key, json!(value));
    }
}

fn int(app: &mut App, ui: &mut egui::Ui, key: &str, label: &str, range: std::ops::RangeInclusive<i64>, suffix: &str) {
    theme::field_row(ui, &tr(label), |ui| {
        let mut value = app.config.int(key);
        if theme::drag_fill(ui, egui::DragValue::new(&mut value).range(range).suffix(suffix)).changed() {
            app.config.set(key, json!(value));
        }
    });
}

// ---------------------------------------------------------------------------
// help
// ---------------------------------------------------------------------------

pub fn help(app: &mut App, ui: &mut egui::Ui) {
    let key = |name: &str| app.config.hotkey(name).to_uppercase();
    egui::ScrollArea::vertical().id_salt("help").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(680.0);
        theme::page_header(ui, "Usage guide", "", |_| {});
        let sections: [(&str, Vec<String>); 6] = [
            (
                "Scripts and groups",
                vec![
                    tr("A script holds groups. Each group runs on its own, at the same time as the others, repeating its blocks."),
                    tr("Functions are groups that only run when a Call function block calls them."),
                    tr("Initialize runs once before a group's first pass, e.g. to set variables."),
                ],
            ),
            (
                "Blocks",
                vec![
                    tr("Click a block in the library to add it after the selected block, or drag it to where it should go."),
                    tr("Drag blocks to move them. Ctrl+click adds a block to the selection, Shift+click selects a range."),
                    tr("Tab / Shift+Tab move a block into or out of the block above; Alt+↑/↓ reorder; Del deletes; Ctrl+D duplicates."),
                    tr("Right-click an If block to add Else-if branches or an Else."),
                    tr("Texts may use {name} to insert a variable's value."),
                ],
            ),
            (
                "Images",
                vec![
                    fmt("Press %s (or Ctrl+Shift+K) and drag over the screen to capture an image object.", &[&key("capture_region")]),
                    tr("Image blocks find the picture on screen; Test detection shows how well it matches now."),
                ],
            ),
            (
                "Running",
                vec![
                    fmt("%s runs every enabled group; hold it to open the loadout.", &[&key("start")]),
                    fmt("%s pauses or resumes, %s stops everything.", &[&key("pause"), &key("stop")]),
                    fmt("%s puts the cursor position into the selected block (or copies it).", &[&key("pick_point")]),
                    tr("Pick point… freezes the screen: click the spot to use."),
                    tr("Fail-safe: move the mouse into a corner of the main screen to abort a run."),
                ],
            ),
            (
                "Recording and flow",
                vec![
                    tr("Record macro… (Ctrl+Shift+M) turns your clicks, scrolls and keys into blocks; Esc ends the recording."),
                    tr("The Flow page draws the group as a chart and marks the block that is running."),
                    tr("Ctrl+1…6 switch pages, Ctrl+, opens Preferences, F1 this guide."),
                ],
            ),
            (
                "Screenshots",
                vec![tr(
                    "File name placeholders: {date} {time} {datetime} {ms} {index} {pass} {group} {now:%Y-%m-%d}, and any variable as {name}.",
                )],
            ),
        ];
        for (title, lines) in sections {
            theme::titled_box(ui, title, |ui| {
                for line in lines {
                    ui.label(format!("•  {line}"));
                }
            });
            ui.separator();
        }
        ui.label(RichText::new(format!("AutoClicker {} (Rust)", env!("CARGO_PKG_VERSION"))).small().color(theme::t(ui).secondary));
    });
}
