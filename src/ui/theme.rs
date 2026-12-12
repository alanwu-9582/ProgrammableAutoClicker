//! The design system (`_DOCS/General-EndFieldUI-rule`): paper, ink and one
//! accent; square corners, a cut corner on what can be pressed; a command bar
//! and side rail that stay dark in both themes. Also the few controls egui
//! does not have (switch, segmented control, stepper, toast).

use eframe::egui::{
    self, Button, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Response, RichText, Sense, Stroke, Ui, Vec2,
    class::HasClasses as _,
    theme::{DefaultStyle, StyleProvider},
    widget_style::{ButtonStyle, StyleArgs, TextEditStyle, WidgetState},
};

/// Control height (rule 1).
pub const ROW: f32 = 28.0;
/// No rounded corners anywhere.
pub const R_CONTROL: u8 = 0;
/// The corner a pressable thing loses (bottom right).
pub const CUT: f32 = 7.0;

pub const PRIMARY: &str = "ac::primary";
pub const DANGER: &str = "ac::danger";
pub const DESTRUCTIVE: &str = "ac::destructive";
pub const CHIP: &str = "ac::chip";
pub const NAV: &str = "ac::nav";
pub const ICON: &str = "ac::icon";
/// A block: lit in its category colour (see `tinted`), never the accent.
pub const TINTED: &str = "ac::tinted";
/// On the always-dark command bar or side rail (set on the enclosing `Ui`).
pub const RAIL: &str = "ac::rail";

/// The bold face (Segoe UI Semibold + JhengHei Bold), registered by `load_fonts`.
pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    pub window: Color32,
    pub content: Color32,
    pub sidebar: Color32,
    pub elevated: Color32,
    pub control: Color32,
    pub fill: Color32,
    pub fill_strong: Color32,
    pub label: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub separator_hex: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub red: Color32,
    pub orange: Color32,
    pub green: Color32,
    pub teal: Color32,
    pub blue: Color32,
    pub purple: Color32,
    pub gray: Color32,
    /// the selected segment of a segmented control (ink)
    pub segment: Color32,
    /// a line that means "here": ink on light, the accent on dark
    pub trace: Color32,
    /// command bar / side rail: always dark
    pub rail_hover: Color32,
    pub rail_text: Color32,
    pub rail_ink: Color32,
    pub rail_tool: Color32,
    /// the soft accent on the dark rail
    pub rail_soft: Color32,
}

fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// -- colour maths ---------------------------------------------------------

fn to_hsl(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let f = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(f(r), f(g), f(b))
}

fn luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The light and dark accent from the user's colour: ink text must read on
/// both (7:1); the dark one has a little less colour and light, and must also
/// work as a line on the dark paper.
pub fn accent_pair(color: Color32) -> ((f32, f32, f32), (f32, f32, f32)) {
    let ink = hex(0x161616);
    let (h, s, mut l) = to_hsl(color);
    while contrast(from_hsl(h, s, l), ink) < 7.0 && l < 0.95 {
        l += 0.02;
    }
    let (ds, mut dl) = (s * 0.82, 0.33 * l + 0.49);
    while (contrast(from_hsl(h, ds, dl), ink) < 7.0 || contrast(from_hsl(h, ds, dl), hex(0x191919)) < 4.5) && dl < 0.95 {
        dl += 0.02;
    }
    ((h, s, l), (h, ds, dl))
}

/// `color` mixed `amount` into `base` (opaque).
pub fn mix(base: Color32, color: Color32, amount: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color32::from_rgb(m(base.r(), color.r()), m(base.g(), color.g()), m(base.b(), color.b()))
}

pub fn tokens(dark: bool, accent: Color32) -> Tokens {
    let (light_hsl, dark_hsl) = accent_pair(accent);
    let (h, s, l) = if dark { dark_hsl } else { light_hsl };
    let accent = from_hsl(h, s, l);
    let rail = (hex(0x161616), hex(0x232323), hex(0xb8b8b8), hex(0xededed), hex(0x2e2e2e));
    if dark {
        let panel = hex(0x222222);
        Tokens {
            dark,
            window: hex(0x191919),
            content: panel,
            sidebar: rail.0,
            elevated: panel,
            control: panel,
            fill: hex(0x2e2e2e),
            fill_strong: hex(0x3a3a3a),
            label: hex(0xededed),
            secondary: hex(0xa3a3a3),
            tertiary: hex(0x6a6a6a),
            separator_hex: hex(0x353535),
            accent,
            accent_soft: mix(panel, accent, 0.26),
            on_accent: hex(0x161616),
            red: hex(0xff8a7a),
            orange: hex(0xf0b43c),
            green: hex(0x3ddc84),
            teal: hex(0x40c8e0),
            blue: hex(0x7aa7ff),
            purple: hex(0xbf9bff),
            gray: hex(0xa3a3a3),
            segment: hex(0xededed),
            trace: accent,
            rail_hover: rail.1,
            rail_text: rail.2,
            rail_ink: rail.3,
            rail_tool: rail.4,
            rail_soft: mix(rail.0, accent, 0.26),
        }
    } else {
        let panel = Color32::WHITE;
        Tokens {
            dark,
            window: hex(0xf4f4f2),
            content: panel,
            sidebar: rail.0,
            elevated: panel,
            control: panel,
            fill: hex(0xe4e4e0),
            fill_strong: hex(0xd9d9d6),
            label: hex(0x161616),
            secondary: hex(0x5c5c5c),
            tertiary: hex(0x9a9a96),
            separator_hex: hex(0xd9d9d6),
            accent,
            accent_soft: mix(panel, accent, 0.26),
            on_accent: hex(0x161616),
            red: hex(0xb3261e),
            orange: hex(0xb26a00),
            green: hex(0x1e8e3e),
            teal: hex(0x0e7f8d),
            blue: hex(0x1f5fbf),
            purple: hex(0x7a4fc4),
            gray: hex(0x6e6e6e),
            segment: hex(0x161616),
            trace: hex(0x161616),
            rail_hover: rail.1,
            rail_text: rail.2,
            rail_ink: rail.3,
            rail_tool: rail.4,
            rail_soft: mix(rail.0, accent, 0.26),
        }
    }
}

/// The tokens of the theme `ui` is drawn in.
pub fn t(ui: &Ui) -> Tokens {
    let dark = ui.visuals().dark_mode;
    ui.ctx().data(|d| d.get_temp::<Tokens>(egui::Id::unique(("ac-tokens", dark)))).unwrap_or_else(|| tokens(dark, hex(0xfffa00)))
}

/// Install the tokens and widget looks for both themes.
pub fn apply(ctx: &egui::Context, accent: Color32) {
    let light = tokens(false, accent);
    let dark = tokens(true, accent);
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::unique(("ac-tokens", false)), light);
        d.insert_temp(egui::Id::unique(("ac-tokens", true)), dark);
    });
    for (theme, tk) in [(egui::Theme::Light, light), (egui::Theme::Dark, dark)] {
        ctx.style_mut_of(theme, |style| style_from(style, &tk));
    }
    ctx.add_widget_theme::<ButtonStyle>(Look { light, dark });
    ctx.add_widget_theme::<TextEditStyle>(Look { light, dark });
}

fn style_from(style: &mut egui::Style, t: &Tokens) {
    let radius = CornerRadius::same(R_CONTROL);
    let v = &mut style.visuals;
    v.dark_mode = t.dark;
    v.override_text_color = None;
    v.weak_text_color = Some(t.secondary);
    v.panel_fill = t.window;
    v.window_fill = t.elevated;
    // popups and dialogs: panel colour, a 1px ink frame, square, no shadow
    v.window_stroke = Stroke::new(1.0, t.label);
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    v.faint_bg_color = t.content;
    v.extreme_bg_color = t.control;
    v.text_edit_bg_color = Some(t.control);
    v.hyperlink_color = t.trace;
    v.warn_fg_color = t.orange;
    v.error_fg_color = t.red;
    v.selection.bg_fill = t.accent;
    v.selection.stroke = Stroke::new(1.0, t.on_accent);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.45 };
    let same = Stroke::new(1.0, t.separator_hex);
    let hover_line = Stroke::new(1.0, t.secondary);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.content;
    w.noninteractive.weak_bg_fill = t.content;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.separator_hex);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.label);
    w.noninteractive.corner_radius = radius;
    for (state, bg, line) in [
        (&mut w.inactive, t.fill, same),
        (&mut w.hovered, t.fill, hover_line),
        (&mut w.active, t.fill_strong, Stroke::new(1.0, t.trace)),
        (&mut w.open, t.fill, Stroke::new(1.0, t.trace)),
    ] {
        state.weak_bg_fill = bg;
        state.bg_fill = t.fill_strong;
        // one stroke width in every state, so nothing changes size
        state.bg_stroke = line;
        state.fg_stroke = Stroke::new(1.5, t.label);
        state.corner_radius = radius;
        state.expansion = 0.0;
    }
    let s = &mut style.spacing;
    s.interact_size.y = ROW;
    s.button_padding = egui::vec2(14.0, 4.0);
    s.item_spacing = egui::vec2(8.0, 5.0);
    s.menu_margin = Margin::same(6);
    s.window_margin = Margin { left: 20, right: 20, top: 18, bottom: 16 };
    s.icon_width = 16.0;
    s.icon_width_inner = 9.0;
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 6.0;
    scroll.bar_inner_margin = 2.0;
    scroll.handle_min_length = 36.0;
    s.scroll = scroll;
}

/// Button and text field looks that plain visuals cannot express.
#[derive(Clone, Copy)]
struct Look {
    light: Tokens,
    dark: Tokens,
}

impl Look {
    fn of(&self, args: &StyleArgs<'_>) -> Tokens {
        if args.style.visuals.dark_mode { self.dark } else { self.light }
    }
}

impl StyleProvider<ButtonStyle> for Look {
    fn style(&mut self, args: &StyleArgs<'_>) -> ButtonStyle {
        let mut out: ButtonStyle = DefaultStyle.style(args);
        let t = self.of(args);
        let c = args.classes;
        let hover = matches!(args.state, WidgetState::Hovered | WidgetState::Active);
        let disabled = args.state == WidgetState::Noninteractive;
        let selected = c.has_class(&Button::CLASS_SELECTED);
        let rail = args.has_class(RAIL);
        // popup and context menus (the menu bar itself sits on the dark rail)
        let in_menu = !rail && args.stack.iter().any(|n| matches!(n.kind(), Some(egui::UiKind::Menu | egui::UiKind::Popup)));
        let layout = &mut out.atom_layout;
        let has_frame = c.has_class(&Button::CLASS_FRAME) || (!c.has_class(&Button::CLASS_NO_FRAME) && args.style.visuals.button_frame);
        let size = layout.text_style.font_id.size;
        let bold = FontId::new(size, bold_family());
        let soft = if rail { t.rail_soft } else { t.accent_soft };
        let (idle_fill, idle_text) = if rail { (t.rail_tool, t.rail_ink) } else { (t.fill, t.label) };
        let lit = (hover || selected) && !c.has_class(TINTED);

        if in_menu {
            // menus: rows of words, compact, no fill until pointed at
            layout.min_size.y = 22.0;
            layout.frame = Frame::new().inner_margin(Margin::symmetric(12, 2)).stroke(Stroke::new(1.0, Color32::TRANSPARENT));
            if lit && !disabled {
                layout.frame = layout.frame.fill(soft).stroke(Stroke::new(1.0, t.accent));
            }
            layout.text_style.color = if disabled { t.tertiary } else { t.label };
            if selected {
                layout.text_style.font_id = bold;
            }
            return out;
        }
        if !has_frame {
            let text = if rail { if lit { t.rail_ink } else { t.rail_text } } else if selected { t.trace } else { t.label };
            if selected {
                layout.text_style.font_id = bold;
            }
            if rail {
                layout.frame.inner_margin = Margin::symmetric(10, 3);
                if hover {
                    layout.frame.fill = t.rail_hover;
                }
            }
            layout.frame.corner_radius = CornerRadius::ZERO;
            layout.text_style.color = text;
            return out;
        }
        let (mut fill, mut text, mut line) = (idle_fill, idle_text, None);
        if lit {
            (fill, text, line) = (soft, if rail || t.dark { idle_text } else { t.on_accent }, Some(t.accent));
        }
        if c.has_class(PRIMARY) {
            // desktop: ink; on the dark bar the accent (ink would vanish there)
            (fill, text) = if rail { (t.accent, t.on_accent) } else { (t.segment, t.content) };
            line = None;
            if hover {
                (fill, text, line) = (soft, if rail || t.dark { idle_text } else { t.on_accent }, Some(t.accent));
            }
            if disabled {
                (fill, text) = (idle_fill, t.tertiary);
            }
            layout.text_style.font_id = bold.clone();
        } else if c.has_class(DESTRUCTIVE) {
            (fill, text, line) = (t.red, Color32::WHITE, None);
            layout.text_style.font_id = bold.clone();
        } else if c.has_class(DANGER) {
            (fill, text, line) = if hover { (t.red, Color32::WHITE, None) } else { (idle_fill, t.red, None) };
        } else if c.has_class(NAV) && !lit {
            // list rows that say where you are: no fill until pointed at or current
            fill = Color32::TRANSPARENT;
            text = if rail { t.rail_text } else { t.label };
        }
        if selected && !c.has_class(PRIMARY) {
            layout.text_style.font_id = bold.clone();
        }
        if disabled && !c.has_class(PRIMARY) {
            fill = if fill == Color32::TRANSPARENT { fill } else { idle_fill };
            text = t.tertiary;
            line = None;
        }
        if rail && c.has_class(NAV) {
            // page words on the dark menu bar: the same room as the menus beside them
            layout.frame.inner_margin = Margin::symmetric(10, 3);
        }
        // the same stroke width in every state, so lighting up never changes the size
        layout.frame = layout.frame.apply_stroke_and_expansion_without_layout_shift(Stroke::new(1.5, line.unwrap_or(fill)), 0.0);
        layout.frame.fill = fill;
        layout.frame.corner_radius = CornerRadius::ZERO;
        layout.text_style.color = text;
        out
    }
}

impl StyleProvider<TextEditStyle> for Look {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        let mut out: TextEditStyle = DefaultStyle.style(args);
        let t = self.of(args);
        let read_only = args.classes.has_class(&egui::TextEdit::CLASS_READ_ONLY);
        let frame = &mut out.atom_layout.frame;
        frame.inner_margin = Margin::symmetric(8, 4);
        if frame.fill != Color32::TRANSPARENT || !read_only {
            frame.fill = if read_only { t.fill } else { t.control };
        }
        let hover = matches!(args.state, WidgetState::Hovered | WidgetState::Active);
        frame.stroke = Stroke::new(1.0, if read_only { frame.fill } else if hover { t.secondary } else { t.separator_hex });
        frame.corner_radius = CornerRadius::ZERO;
        out.hint_text_color = t.tertiary;
        out
    }
}

// ---------------------------------------------------------------------------
// buttons
// ---------------------------------------------------------------------------

pub fn primary<'a>(text: impl Into<egui::WidgetText>) -> Button<'a> {
    Button::new(text.into()).with_class(PRIMARY)
}

pub fn danger<'a>(text: impl Into<egui::WidgetText>) -> Button<'a> {
    Button::new(text.into()).with_class(DANGER)
}

pub fn destructive<'a>(text: impl Into<egui::WidgetText>) -> Button<'a> {
    Button::new(text.into()).with_class(DESTRUCTIVE)
}

/// A square icon button (chip fill, accent on hover) with a cut corner.
pub fn icon(ui: &mut Ui, glyph: &str, tip: &str, enabled: bool) -> Response {
    icon_toggle(ui, glyph, tip, enabled, false)
}

pub fn icon_toggle(ui: &mut Ui, glyph: &str, tip: &str, enabled: bool, on: bool) -> Response {
    let vector = super::icons::for_glyph(glyph);
    let text = if vector.is_some() { RichText::new("") } else { RichText::new(glyph).size(15.0) };
    let button = Button::selectable(on, text).with_class(ICON).min_size(Vec2::splat(ROW));
    let response = ui.add_enabled(enabled, button);
    decorate(ui, &response, glyph, None);
    response.on_hover_text(tip)
}

/// The text colour a framed button shows in its current state.
fn ink_of(ui: &Ui, response: &Response, primary: bool) -> Color32 {
    let t = t(ui);
    let rail = ui.stack().has_class(RAIL);
    let lit_text = if rail || t.dark { if rail { t.rail_ink } else { t.label } } else { t.on_accent };
    if !response.enabled() {
        t.tertiary
    } else if response.hovered() {
        lit_text
    } else if primary && rail {
        t.on_accent
    } else if primary {
        t.content
    } else if rail {
        t.rail_ink
    } else {
        t.label
    }
}

/// Paint the vector icon for `glyph` at the left of a button (or centred when
/// it has no text), and cut its bottom-right corner. `bg` is what is behind it.
pub fn decorate(ui: &Ui, response: &Response, glyph: &str, bg: Option<Color32>) {
    lead_icon(ui, response, glyph, false);
    cut_corner(ui, response.rect, bg);
}

fn lead_icon(ui: &Ui, response: &Response, glyph: &str, primary: bool) {
    let Some(name) = super::icons::for_glyph(glyph) else { return };
    let rect = response.rect;
    let color = ink_of(ui, response, primary);
    let side = 16.0;
    let center = if rect.width() <= rect.height() + 2.0 { rect.center() } else { egui::pos2(rect.left() + 12.0 + side / 2.0, rect.center().y) };
    super::icons::paint(ui.painter(), egui::Rect::from_center_size(center, Vec2::splat(side)), name, color);
}

/// Cut the bottom-right corner of `rect` (paints the background over it).
pub fn cut_corner(ui: &Ui, rect: egui::Rect, bg: Option<Color32>) {
    let t = t(ui);
    let bg = bg.unwrap_or(if ui.stack().has_class(RAIL) { t.sidebar } else { t.content });
    let (r, b) = (rect.right(), rect.bottom());
    let points = vec![egui::pos2(r + 0.5, b - CUT), egui::pos2(r + 0.5, b + 0.5), egui::pos2(r - CUT, b + 0.5)];
    ui.painter().add(egui::Shape::convex_polygon(points, bg, Stroke::NONE));
}

/// A button with a vector icon before its text: `glyph` as `icons::for_glyph` knows it.
pub fn icon_button(ui: &mut Ui, enabled: bool, button: Button<'_>, glyph: &str, primary: bool) -> Response {
    // an empty right text pushes the words to the left, next to the icon, when the button is widened
    let response = ui.add_enabled(enabled, button.right_text(""));
    lead_icon(ui, &response, glyph, primary);
    cut_corner(ui, response.rect, None);
    response
}

/// Text padded on the left for the icon `icon_button` paints.
pub fn with_icon_room(text: &str) -> String {
    format!("      {text}")
}

// ---------------------------------------------------------------------------
// containers and text
// ---------------------------------------------------------------------------

/// A group box (§4.11): content fill, hairline, radius 10.
pub fn group_box<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    // flat: areas touch, a hairline between them does the separating
    Frame::new()
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .inner
}

/// A section with a two-line title (see `eyebrow`); `key` is the English text.
pub fn titled_box<R>(ui: &mut Ui, key: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    // on a page that already has its margin: no side inset, so controls end where the lines do
    Frame::new()
        .inner_margin(Margin::symmetric(0, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            eyebrow(ui, key);
            ui.label(headline(&crate::i18n::tr(key)));
            add(ui)
        })
        .inner
}

/// Slider track width that leaves room for its value box, ending flush right.
pub fn slider_fill(ui: &mut Ui) {
    // a fixed value box ("100%" fits), so the row never grows past the edge
    const VALUE_BOX: f32 = 60.0;
    ui.spacing_mut().interact_size.x = VALUE_BOX;
    let room = VALUE_BOX + ui.spacing().item_spacing.x + 2.0;
    ui.spacing_mut().slider_width = (ui.available_width() - room).max(60.0);
}

/// Width of a button showing `text` at its natural size.
pub fn text_width(ui: &Ui, text: &str) -> f32 {
    let size = ui.style().text_styles.get(&egui::TextStyle::Button).map(|f| f.size).unwrap_or(13.0);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::new(size, bold_family()), Color32::WHITE);
    galley.size().x + 2.0 * ui.spacing().button_padding.x
}

/// Lay buttons out in rows that each fill the width exactly: a row takes as
/// many as fit at their natural width, then every button in it grows by the
/// same amount. No row ends in empty space.
/// `make` gives each button and whether it is enabled.
pub fn fill_rows<'a>(ui: &mut Ui, widths: &[f32], gap: f32, mut make: impl FnMut(usize) -> (Button<'a>, bool)) -> Vec<Response> {
    let total = ui.available_width();
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        let w = w.min(total);
        match rows.last_mut() {
            Some(row) if used + gap + w <= total => {
                row.push(i);
                used += gap + w;
            }
            _ => {
                rows.push(vec![i]);
                used = w;
            }
        }
    }
    let mut out = vec![];
    for row in rows {
        let natural: f32 = row.iter().map(|i| widths[*i].min(total)).sum();
        let extra = (total - natural - gap * (row.len() - 1) as f32) / row.len() as f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let mut left = total - gap * (row.len() - 1) as f32;
            for (n, i) in row.iter().enumerate() {
                // whole pixels; the last one takes what rounding left over
                let w = if n + 1 == row.len() { left } else { (widths[*i].min(total) + extra).floor() };
                left -= w;
                let (button, enabled) = make(*i);
                let response = ui.add_enabled(enabled, button.min_size(egui::vec2(w, ROW)));
                cut_corner(ui, response.rect, None);
                out.push(response);
            }
        });
    }
    out
}

/// Buttons in a grid of `columns` cells that spans the width. A short last
/// row stretches its buttons to the full width; within a row they are equal.
/// `make` gets the index and whether the pointer is over that cell.
pub fn grid<'a>(ui: &mut Ui, count: usize, columns: usize, gap: f32, mut make: impl FnMut(usize, bool) -> (Button<'a>, bool)) -> Vec<Response> {
    let columns = columns.max(1);
    let total = ui.available_width();
    let mut out = vec![];
    for start in (0..count).step_by(columns) {
        let end = (start + columns).min(count);
        let n = end - start;
        let cell = ((total - gap * (n - 1) as f32) / n as f32).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in start..end {
                let (button, enabled) = make(i, pointed_at(ui));
                let response = ui.add_enabled(enabled, button.min_size(egui::vec2(cell, ROW)).truncate());
                cut_corner(ui, response.rect, None);
                out.push(response);
            }
        });
    }
    out
}

/// Whether the pointer was over the widget `ui` adds next (as of last frame,
/// with egui's own hit test, so the edges agree with the click).
pub fn pointed_at(ui: &Ui) -> bool {
    ui.ctx().read_response(ui.next_auto_id()).is_some_and(|r| r.hovered())
}

/// A block button in its category colour: always a dark tint inside; an
/// outline in the tint when pointed at (`hovered`) or selected (`lit`).
pub fn tinted<'a>(content: Color32, button: Button<'a>, tint: Color32, lit: bool, hovered: bool) -> Button<'a> {
    let fill = mix(content, tint, if lit { 0.34 } else if hovered { 0.26 } else { 0.18 });
    let edge = if lit || hovered { tint } else { fill };
    button.with_class(TINTED).fill(fill).stroke(Stroke::new(1.5, edge))
}

/// The coloured bar down a block's left edge and its icon, painted over the
/// button `rect` (whose text leaves room for them).
pub fn block_marks(ui: &Ui, rect: egui::Rect, tint: Color32, icon: Option<&str>) {
    let painter = ui.painter();
    painter.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())), 0, tint);
    if let Some(name) = icon {
        let at = egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), egui::vec2(16.0, 16.0));
        super::icons::paint(painter, at, name, tint);
    }
}

/// For a field followed by a "…" button: the field's width and the button,
/// sized so the two fill the row exactly.
pub fn field_and_button<'a>(ui: &Ui) -> (f32, Button<'a>) {
    let w = text_width(ui, "…").max(ROW);
    let field = (ui.available_width() - w - ui.spacing().item_spacing.x).floor();
    (field, Button::new("…").min_size(egui::vec2(w, ROW)))
}

/// Width of the label column of a form.
pub fn label_width(ui: &Ui, labels: &[String]) -> f32 {
    labels.iter().map(|l| text_width(ui, l) - 2.0 * ui.spacing().button_padding.x).fold(0.0, f32::max) + 16.0
}

/// One form row: the label in a column of `label_w`, the control filling the rest.
pub fn form_row(ui: &mut Ui, label_w: f32, label: &str, tip: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(label_w, ROW), Sense::hover());
        let color = t(ui).label;
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), color);
        if !tip.is_empty() {
            response.on_hover_text(tip);
        }
        let width = ui.available_width();
        ui.allocate_ui_with_layout(egui::vec2(width, ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_size(egui::vec2(width, ROW));
            add(ui)
        });
    });
}

/// A number field as wide as the space it is given.
pub fn drag_fill(ui: &mut Ui, drag: egui::DragValue<'_>) -> Response {
    let width = ui.available_width();
    ui.add_sized(egui::vec2(width, ROW), drag)
}

pub fn headline(text: &str) -> RichText {
    RichText::new(text).family(bold_family())
}

/// Section title: caption, semibold, secondary, 10 above.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    let color = t(ui).secondary;
    ui.label(RichText::new(text).family(bold_family()).color(color));
}

/// The small wide upper-case English line above a title: `// SETTINGS`.
pub fn eyebrow(ui: &mut Ui, key: &str) {
    let text: String = format!("// {}", key.to_uppercase()).chars().flat_map(|c| [c, '\u{2009}']).collect();
    ui.label(RichText::new(text.trim_end()).size(10.5).family(bold_family()).color(t(ui).secondary));
}

/// Page title (English `key`, shown with its eyebrow) on the left; `right`
/// gets the right-to-left space after it.
pub fn page_header(ui: &mut Ui, key: &str, tip: &str, right: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().item_spacing.y = 2.0;
    eyebrow(ui, key);
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.horizontal(|ui| {
        let title = ui.label(RichText::new(crate::i18n::tr(key)).heading().family(bold_family()));
        if !tip.is_empty() {
            title.on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    ui.add_space(6.0);
}

/// One line, centred: what to do next.
pub fn empty_state(ui: &mut Ui, glyph: &str, title: &str, line: &str) {
    let t = t(ui);
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        match super::icons::for_glyph(glyph) {
            Some(name) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                super::icons::paint(ui.painter(), rect, name, t.tertiary);
            }
            None => {
                ui.label(RichText::new(glyph).size(44.0).color(t.tertiary));
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(16.0).family(bold_family()));
        ui.label(RichText::new(line).color(t.secondary));
    });
}

// ---------------------------------------------------------------------------
// switch
// ---------------------------------------------------------------------------

pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(48.0, ROW), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    paint_switch(ui, rect, *on);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *on, ""));
    response
}

/// Square: off = chip track, panel block; on = accent track, ink block.
fn paint_switch(ui: &Ui, rect: egui::Rect, on: bool) {
    let t = t(ui);
    let track = egui::Rect::from_center_size(rect.center(), egui::vec2(48.0, 26.0));
    let painter = ui.painter();
    painter.rect_filled(track, 0, if on { t.accent } else { t.fill });
    let x = if on { track.right() - 13.0 } else { track.left() + 13.0 };
    let knob = egui::Rect::from_center_size(egui::pos2(x, track.center().y), egui::vec2(18.0, 18.0));
    painter.rect_filled(knob, 0, if on { t.on_accent } else { t.content });
}

/// A setting row: label on the left, switch on the right; the whole row toggles.
pub fn switch_row(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let width = ui.available_width();
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, ROW), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = t(ui);
    let galley = ui.painter().layout(label.to_string(), egui::FontId::proportional(13.0), t.label, 252.0);
    ui.painter().galley(egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, t.label);
    let switch_rect = egui::Rect::from_min_size(egui::pos2(rect.left() + 260.0 + ui.spacing().item_spacing.x, rect.top()), egui::vec2(48.0, ROW));
    paint_switch(ui, switch_rect, *on);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, label));
    response.changed()
}

/// A labelled row with any control right-aligned (same alignment as `switch_row`).
pub fn field_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    // the controls of a settings page share one column: they start where the widest label ends
    form_row(ui, 260.0, label, "", add);
}

// ---------------------------------------------------------------------------
// segmented control and stepper
// ---------------------------------------------------------------------------

/// 2–5 exclusive options, equal-width segments (§4.2). `full`: fill the row.
pub fn segmented(ui: &mut Ui, selected: &mut usize, labels: &[String], full: bool) -> Response {
    let t = t(ui);
    let font = FontId::new(13.0, bold_family());
    let widest = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap(l.clone(), font.clone(), t.label).size().x)
        .fold(0.0, f32::max);
    let pad = if full { 26.0 } else { 20.0 };
    let n = labels.len().max(1) as f32;
    let natural = (widest + pad) * n + 4.0;
    let width = if full { ui.available_width().max((widest + 12.0) * n + 4.0) } else { natural };
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, ROW), Sense::click());
    let seg_w = rect.width() / n;
    let index_at = |x: f32| (((x - rect.left()) / seg_w).floor().max(0.0) as usize).min(labels.len() - 1);
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let index = index_at(pos.x);
            if index != *selected {
                *selected = index;
                response.mark_changed();
            }
        }
    }
    if response.has_focus() {
        let (left, right) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if left && *selected > 0 {
            *selected -= 1;
            response.mark_changed();
        }
        if right && *selected + 1 < labels.len() {
            *selected += 1;
            response.mark_changed();
        }
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 0, t.content);
    let hovered = response.hover_pos().map(|p| index_at(p.x));
    for (i, label) in labels.iter().enumerate() {
        let seg = egui::Rect::from_min_size(egui::pos2(rect.left() + seg_w * i as f32, rect.top()), egui::vec2(seg_w, ROW));
        let on = i == *selected;
        if on {
            painter.rect_filled(seg, 0, t.accent_soft);
        } else if hovered == Some(i) {
            painter.rect_filled(seg, 0, t.fill);
        }
        // a hairline between segments, none beside the current one
        if i > 0 && !on && i - 1 != *selected {
            painter.line_segment([seg.left_top(), seg.left_bottom()], Stroke::new(1.0, t.separator_hex));
        }
        let f = if on { font.clone() } else { FontId::proportional(13.0) };
        painter.text(seg.center(), egui::Align2::CENTER_CENTER, label, f, t.label);
    }
    painter.rect_stroke(rect, 0, Stroke::new(1.0, t.separator_hex), egui::StrokeKind::Inside);
    let current = egui::Rect::from_min_size(egui::pos2(rect.left() + seg_w * *selected as f32, rect.top()), egui::vec2(seg_w, ROW));
    painter.rect_stroke(current, 0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    let name = labels.get(*selected).cloned().unwrap_or_default();
    let (pos, count) = (*selected + 1, labels.len());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::RadioGroup, true, format!("{name}, {pos} / {count}")));
    response
}

// ---------------------------------------------------------------------------
// toast
// ---------------------------------------------------------------------------

/// Bottom centre: a dark square bar with a small flag in front. No fading.
pub fn toast(ctx: &egui::Context, text: &str, dot: Color32, _age: f32) {
    let screen = ctx.content_rect();
    let font = FontId::new(14.0, bold_family());
    let galley = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font, Color32::WHITE));
    let size = egui::vec2(galley.size().x + 56.0, 40.0);
    let rect = egui::Rect::from_center_size(egui::pos2(screen.center().x, screen.bottom() - 96.0 - 20.0), size);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("ac-toast")));
    painter.rect_filled(rect, 0, hex(0x161616));
    let flag = egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), egui::vec2(8.0, 12.0));
    painter.rect_filled(flag, 0, dot);
    painter.galley_with_override_text_color(egui::pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0), galley, hex(0xededed));
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
}

/// Lifetime of a toast, in seconds.
pub const TOAST_LIFE: f32 = 2.6;
