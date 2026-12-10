//! The window's building blocks on top of the theme (`theme.rs`):
//! toolbars of one height (and a strip that floats over a 3D view, with
//! an overflow menu for what is used less), segmented choices, buttons
//! with a glyph, toggles that stay on, collapsible sections with a
//! chevron, property grids, list headers with sortable columns and
//! striped rows, cards for what floats over a view, the app's mark, and
//! the signature: every hash, offset and entry id as a small monospaced
//! [`tag`], every figure in one number format ([`thousands`]).
//!
//! Chosen and lit states are a surface step and a hairline, the accent
//! only as text or a thin indicator. Everything sits on a 4 point grid
//! (an 8 point rhythm): controls are [`ROW`] high, groups are [`GAP`]
//! apart. Icons are one set of line drawings (`icons.rs`), painted at
//! one size and stroke in the colour of the text beside them; a control
//! names its icon by a sign of [`glyph`].

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Stroke};

pub use super::icons::Icon;
use super::icons::{self, SIZE as ICON};
use super::theme::{self, RADIUS_CONTROL, RADIUS_PANEL, RADIUS_TAG, faded, palette};

/// The height of a control.
pub const ROW: f32 = 24.0;
/// The space between groups of controls.
pub const GAP: f32 = 8.0;
/// The height of a list's row.
pub const LIST_ROW: f32 = 24.0;

/// The signs that name the window's icons: a control given one draws
/// its [`Icon`] (see `Icon::for_glyph`), never the sign as text.
pub mod glyph {
    pub const EXPORT: &str = "\u{2b07}";
    pub const RANDOM: &str = "\u{2684}";
    pub const FRAME: &str = "\u{26f6}";
    pub const WORLD: &str = "\u{1f30d}";
    pub const GO: &str = "\u{279c}";
    pub const EYE: &str = "\u{1f441}";
    pub const PLAY: &str = "\u{25b6}";
    pub const STOP: &str = "\u{23f9}";
    pub const PAUSE: &str = "\u{23f8}";
    pub const UNDO: &str = "\u{21b6}";
    pub const REDO: &str = "\u{21b7}";
    pub const SAVE: &str = "\u{1f5ab}";
    pub const OPEN: &str = "\u{1f5c1}";
    pub const DELETE: &str = "\u{1f5d1}";
    pub const BOOKMARK: &str = "\u{2691}";
    pub const SCAN: &str = "\u{27f3}";
    pub const SETTINGS: &str = "\u{2699}";
    pub const HELP: &str = "?";
    pub const INFO: &str = "\u{2139}";
    pub const PREV: &str = "\u{23f4}";
    pub const NEXT: &str = "\u{23f5}";
    pub const BOX: &str = "\u{2b1a}";
    pub const BONES: &str = "\u{2720}";
    pub const TURN: &str = "\u{27f2}";
    pub const LIGHT: &str = "\u{2600}";
    pub const MOON: &str = "\u{263d}";
    pub const WIND: &str = "\u{2652}";
    pub const CLOSE: &str = "\u{2715}";
    pub const MORE: &str = "\u{22ef}";
}

/// `n` with thousands separators: `185,078`. Every count in the window
/// takes this one format.
pub fn thousands(n: impl Into<u64>) -> String {
    let digits = n.into().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (k, c) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The command key's name where the window runs: Cmd on macOS, Ctrl
/// elsewhere (egui's `COMMAND` modifier is one or the other).
pub fn command_key(ctx: &egui::Context) -> &'static str {
    if ctx.os() == egui::os::OperatingSystem::Mac { "Cmd" } else { "Ctrl" }
}

/// A shortcut of the command key: `Ctrl+B` or `Cmd+B`, with Shift
/// before the key when `shift`.
pub fn shortcut(ctx: &egui::Context, shift: bool, key: &str) -> String {
    let shift = if shift { "Shift+" } else { "" };
    format!("{}+{shift}{key}", command_key(ctx))
}

/// The signature: a hash, an offset or an entry id as a small
/// monospaced tag (the well, a hairline, the secondary text).
pub fn tag(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::monospace(11.5), p.muted);
    let (rect, response) = ui.allocate_exact_size(galley.size() + egui::vec2(10.0, 4.0), egui::Sense::hover());
    ui.painter().rect(rect, f32::from(RADIUS_TAG), p.well(), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, p.muted);
    response
}

/// A key of a shortcut as a small keycap (the raised step, a hairline,
/// the primary text).
pub fn keycap(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(theme::SMALL), p.text);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + 12.0, 20.0), egui::Sense::hover());
    ui.painter().rect(rect, f32::from(RADIUS_TAG), p.raised, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, p.text);
    response
}

/// A figure (a count, a time) in mono, muted: for section headers,
/// lists and the status bar.
pub fn figure(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).monospace().color(palette().dim))
}

/// A toolbar: a rounded strip of the panel's surface, its controls in a
/// row at one height (wrapping when the room is short).
pub fn toolbar<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = palette();
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                ui.spacing_mut().interact_size.y = ROW;
                add(ui)
            })
            .inner
        })
        .inner
}

/// A compact strip that floats over a corner of a 3D view (`rect`, the
/// view's; `corner`, which one), so the view keeps the whole height: a
/// card of the panel nearly opaque, its controls in one row (wrapping
/// when the view is narrow), on a layer of its own above the view so it
/// takes the pointer first. `id` names it.
pub fn floating_toolbar<R>(ui: &mut egui::Ui, id: &str, rect: egui::Rect, corner: egui::Align2, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let room = rect.shrink(8.0);
    let at = corner.pos_in_rect(&room);
    egui::Area::new(ui.make_persistent_id(("floating-toolbar", id)))
        .order(egui::Order::Middle)
        .fixed_pos(at)
        .pivot(corner)
        .constrain_to(room)
        .show(ui.ctx(), |ui| {
            card_frame()
                .inner_margin(Margin::same(4))
                .show(ui, |ui| {
                    ui.set_max_width(room.width() - 8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                        ui.spacing_mut().interact_size.y = ROW;
                        add(ui)
                    })
                    .inner
                })
                .inner
        })
        .inner
}

/// The overflow menu of a toolbar: a square button with the more glyph
/// and, while open, a pop-up holding what is used less (`add`).
pub fn overflow(ui: &mut egui::Ui, tip: &str, add: impl FnOnce(&mut egui::Ui)) {
    let button = icon_button(ui, glyph::MORE, tip);
    egui::Popup::from_toggle_button_response(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(220.0);
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        add(ui);
    });
}

/// A thin upright line between groups of a toolbar.
pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(GAP, ROW), egui::Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range().shrink(4.0), Stroke::new(1.0, palette().line));
}

/// A label in a toolbar: small muted text before the control it names.
pub fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).color(palette().muted).size(theme::SMALL))
}

/// A segmented choice: one rounded well, a segment per option, the
/// chosen one a raised step with a hairline and the primary text. Each
/// option is (value, label, tooltip). Whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    let enabled: Vec<bool> = vec![true; options.len()];
    segmented_enabled(ui, value, options, &enabled)
}

/// [`segmented`] with some options greyed out.
pub fn segmented_enabled<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str, &str)], enabled: &[bool]) -> bool {
    let p = palette();
    let pad = 10.0;
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, text, _)| ui.painter().layout_no_wrap((*text).to_owned(), FontId::new(13.0, theme::medium()), Color32::WHITE))
        .collect();
    let width: f32 = galleys.iter().map(|g| g.size().x + 2.0 * pad).sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, ROW), egui::Sense::hover());
    ui.painter().rect(rect, f32::from(RADIUS_CONTROL), p.well(), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let mut x = rect.left() + 2.0;
    let mut changed = false;
    for (n, ((v, _, tip), galley)) in options.iter().zip(galleys).enumerate() {
        let seg = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), egui::vec2(galley.size().x + 2.0 * pad, ROW - 4.0));
        x = seg.right();
        let on = enabled.get(n).copied().unwrap_or(true);
        let sense = if on { egui::Sense::click() } else { egui::Sense::hover() };
        let mut response = ui.interact(seg, ui.scope_id().with(("segment", options[0].1, n)), sense);
        if !tip.is_empty() {
            response = response.on_hover_text(*tip);
        }
        let chosen = *v == *value;
        paint_segment(ui, seg, galley, chosen, on, &response);
        if response.clicked() && !chosen {
            *value = *v;
            changed = true;
        }
        if on {
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
    }
    changed
}

/// One segment of [`segmented`]: the raised step and a hairline when
/// chosen, a faint step under the pointer, the accent's ring when
/// focused, its text.
fn paint_segment(ui: &egui::Ui, seg: egui::Rect, galley: std::sync::Arc<egui::Galley>, chosen: bool, on: bool, response: &egui::Response) {
    let p = palette();
    // The well's radius less its padding.
    let radius = f32::from(RADIUS_CONTROL - 2);
    let colour = match (chosen, on, response.hovered()) {
        (true, _, _) | (_, true, true) => p.text,
        (_, false, _) => faded(p.dim, 0.5),
        _ => p.dim,
    };
    if chosen {
        ui.painter().rect(seg, radius, theme::mix(p.raised, p.text, 0.1), Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
    } else if on && response.hovered() {
        ui.painter().rect_filled(seg, radius, faded(p.text, if response.is_pointer_button_down_on() { 0.08 } else { 0.04 }));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(seg, radius, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    }
    ui.painter().galley(seg.center() - galley.size() * 0.5, galley, colour);
}

/// Paints `icon` of the window's one set into `rect` in `colour` (the
/// colour of the text it stands beside).
pub fn icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, colour: Color32) {
    icons::draw(painter, rect, icon, colour);
}

fn glyph_text(glyph: &str, text: &str) -> String {
    match (glyph.is_empty(), text.is_empty()) {
        (true, _) => text.to_owned(),
        (_, true) => glyph.to_owned(),
        _ => format!("{glyph} {text}"),
    }
}

/// How a [`control`] is drawn.
struct Look {
    /// The text's and icon's colour; `None` takes the widget state's.
    colour: Option<Color32>,
    /// Held on: the raised step and the stronger hairline.
    on: bool,
    /// Framed at rest; else framed only while hovered or focused.
    framed: bool,
    /// The smallest size.
    min: egui::Vec2,
}

impl Look {
    const BUTTON: Look = Look { colour: None, on: false, framed: true, min: egui::vec2(ROW, ROW) };
}

/// A button of the window: its icon (when `glyph` names one; else the
/// glyph as text) and its label, framed by the widget state, the focus
/// ring the active state's accent hairline.
fn control(ui: &mut egui::Ui, glyph: &str, text: &str, look: &Look) -> egui::Response {
    let icon = Icon::for_glyph(glyph);
    let label = if icon.is_some() { text.to_owned() } else { glyph_text(glyph, text) };
    let galley = (!label.is_empty()).then(|| ui.painter().layout_no_wrap(label.clone(), FontId::proportional(13.0), Color32::PLACEHOLDER));
    let icon_width = if icon.is_some() { ICON } else { 0.0 };
    let gap = if icon.is_some() && galley.is_some() { 6.0 } else { 0.0 };
    let content = icon_width + gap + galley.as_ref().map_or(0.0, |g| g.size().x);
    let padding = if galley.is_some() { ui.spacing().button_padding.x } else { 4.0 };
    let size = egui::vec2((content + 2.0 * padding).max(look.min.x), look.min.y);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let colour = control_frame(ui, rect, &response, look);
    let painter = ui.painter();
    let mut x = rect.center().x - content * 0.5;
    if let Some(icon) = icon {
        icons::draw(painter, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - ICON * 0.5), egui::vec2(ICON, ICON)), icon, colour);
        x += icon_width + gap;
    }
    if let Some(galley) = galley {
        painter.galley(egui::pos2(x, rect.center().y - galley.size().y * 0.5), galley, colour);
    }
    response
}

/// Paints a [`control`]'s frame for its state; the colour its icon and
/// text take.
fn control_frame(ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, look: &Look) -> Color32 {
    let p = palette();
    let visuals = ui.style().interact(response);
    let lit = response.hovered() || response.has_focus() || response.is_pointer_button_down_on();
    if look.on {
        let stroke = if response.has_focus() { visuals.bg_stroke } else { Stroke::new(1.0, p.line_strong) };
        ui.painter().rect(rect, visuals.corner_radius, theme::mix(p.raised, p.text, 0.1), stroke, egui::StrokeKind::Inside);
    } else if look.framed || lit {
        ui.painter().rect(rect, visuals.corner_radius, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
    }
    look.colour.unwrap_or_else(|| visuals.text_color())
}

/// A ghost button with a glyph and a label, and its tooltip.
pub fn button(ui: &mut egui::Ui, glyph: &str, text: &str, tip: &str) -> egui::Response {
    let response = control(ui, glyph, text, &Look::BUTTON).on_hover_cursor(egui::CursorIcon::PointingHand);
    // A square glyph button keeps its tooltip; a labelled one needs none
    // beyond what it says.
    if tip.is_empty() { response } else { response.on_hover_text(tip) }
}

/// [`button`] that may be greyed out.
pub fn button_enabled(ui: &mut egui::Ui, enabled: bool, glyph: &str, text: &str, tip: &str) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| button(ui, glyph, text, tip)).inner
}

/// A square button with an icon alone; the tooltip says what it does.
pub fn icon_button(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    control(ui, glyph, "", &Look::BUTTON).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small icon button for a list's row (no frame until hovered).
pub fn row_icon(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    let look = Look { colour: Some(palette().muted), on: false, framed: false, min: egui::vec2(20.0, 20.0) };
    control(ui, glyph, "", &look).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A toggle: a button that stays on (a step over the raised surface, a
/// stronger hairline, its text in the accent) while on. Whether it was
/// flipped.
pub fn toggle(ui: &mut egui::Ui, on: &mut bool, glyph: &str, text: &str, tip: &str) -> bool {
    toggle_enabled(ui, true, on, glyph, text, tip)
}

/// [`toggle`] that may be greyed out.
pub fn toggle_enabled(ui: &mut egui::Ui, enabled: bool, on: &mut bool, glyph: &str, text: &str, tip: &str) -> bool {
    let p = palette();
    let look = Look { colour: Some(if *on { p.accent } else { p.muted }), on: *on, ..Look::BUTTON };
    let mut response = ui.add_enabled_ui(enabled, |ui| control(ui, glyph, text, &look)).inner.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !tip.is_empty() {
        response = response.on_hover_text(tip);
    }
    if response.clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// A small eye toggle (shown or hidden) for a list's row.
pub fn eye(ui: &mut egui::Ui, shown: &mut bool, tip: &str) -> bool {
    let p = palette();
    let colour = if *shown { p.text } else { faded(p.dim, 0.5) };
    let glyph = if *shown { glyph::EYE } else { "\u{2014}" };
    let look = Look { colour: Some(colour), on: false, framed: false, min: egui::vec2(24.0, 20.0) };
    let response = control(ui, glyph, "", &look).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *shown = !*shown;
        return true;
    }
    false
}

/// Export as one button: its pop-up holds the folder (`folder`, kept in
/// the window's state) and the action named `action`. Whether the
/// action was clicked.
pub fn export(ui: &mut egui::Ui, folder: &mut String, action: &str, tip: &str) -> bool {
    let opener = button(ui, glyph::EXPORT, "Export", tip);
    let mut clicked = false;
    egui::Popup::from_toggle_button_response(&opener).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        label(ui, "Export folder");
        field(ui, folder, "Folder outside the repository", 260.0);
        ui.add_space(4.0);
        clicked = button(ui, glyph::EXPORT, action, tip).clicked();
    });
    clicked
}

/// A text field with a placeholder.
pub fn field(ui: &mut egui::Ui, text: &mut String, placeholder: &str, width: f32) -> egui::Response {
    ui.add(egui::TextEdit::singleline(text).hint_text(placeholder).desired_width(width).margin(Margin::symmetric(8, 4)))
}

/// A search field: a field with the search icon at its left.
pub fn search(ui: &mut egui::Ui, text: &mut String, placeholder: &str, width: f32) -> egui::Response {
    let margin = Margin { left: 28, right: 8, top: 4, bottom: 4 };
    let response = ui.add(egui::TextEdit::singleline(text).hint_text(placeholder).desired_width(width).margin(margin));
    let at = egui::Rect::from_center_size(response.rect.left_center() + egui::vec2(16.0, 0.0), egui::vec2(ICON, ICON));
    icons::draw(ui.painter(), at, Icon::Search, palette().dim);
    response
}

/// A collapsible section: a header row with a chevron, the title in
/// sentence case and, at the right, a note (a count, in mono); the body
/// under it while open. `id` keeps its state.
pub fn section<R>(ui: &mut egui::Ui, id: &str, title: &str, note: &str, open: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    section_forced(ui, id, title, note, open, None, body)
}

/// [`section`] that may be opened or closed from outside (`force`).
pub fn section_forced<R>(ui: &mut egui::Ui, id: &str, title: &str, note: &str, open: bool, force: Option<bool>, body: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    let p = palette();
    let id = ui.make_persistent_id(("section", id));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    if let Some(f) = force {
        state.set_open(f);
    }
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
    if response.clicked() {
        state.toggle(ui);
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, f32::from(RADIUS_CONTROL), faded(p.text, 0.04));
    }
    if response.has_focus() {
        painter.rect_stroke(rect, f32::from(RADIUS_CONTROL), Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    }
    let openness = state.openness(ui.ctx());
    let chevron = egui::pos2(rect.left() + 8.0, rect.center().y);
    let angle = (openness - 1.0) * std::f32::consts::FRAC_PI_2;
    let points: Vec<egui::Pos2> = [egui::vec2(-3.5, -2.0), egui::vec2(3.5, -2.0), egui::vec2(0.0, 2.5)]
        .into_iter()
        .map(|v| chevron + egui::emath::Rot2::from_angle(angle) * v)
        .collect();
    painter.add(egui::Shape::convex_polygon(points, p.dim, Stroke::NONE));
    let colour = if response.hovered() || openness > 0.5 { p.text } else { p.muted };
    let galley = painter.layout_no_wrap(title.to_owned(), FontId::new(13.0, theme::medium()), colour);
    painter.galley(egui::pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5), galley, colour);
    if !note.is_empty() {
        painter.text(egui::pos2(rect.right() - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, note, FontId::monospace(11.5), p.dim);
    }
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    state.store(ui.ctx());
    let shown = state.show_body_unindented(ui, |ui| {
        ui.add_space(4.0);
        let r = body(ui);
        ui.add_space(6.0);
        r
    });
    shown.map(|r| r.inner)
}

/// A value of a property grid: text, fixed-width text (numbers,
/// coordinates), or a hash, offset or id as a [`tag`].
pub enum Value {
    Text(String),
    Mono(String),
    Tag(String),
}

/// A property grid: names muted at the left, values at the right.
pub fn props(ui: &mut egui::Ui, id: &str, rows: &[(&str, Value)]) {
    let p = palette();
    egui::Grid::new(("props", id)).num_columns(2).striped(false).spacing([12.0, 4.0]).min_col_width(64.0).show(ui, |ui| {
        for (name, value) in rows {
            ui.label(egui::RichText::new(*name).color(p.dim).size(theme::SMALL));
            match value {
                Value::Text(t) => ui.add(egui::Label::new(egui::RichText::new(t).color(p.text)).wrap()),
                Value::Mono(t) => ui.add(egui::Label::new(egui::RichText::new(t).monospace().color(p.text)).wrap()),
                Value::Tag(t) => tag(ui, t),
            };
            ui.end_row();
        }
    });
}

/// A note: one short, quiet, muted line. A long note shows its first
/// clause (cut where [`super::chrome::short`] cuts a line) and keeps
/// every word in its tooltip.
pub fn note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let line = note_line(text);
    let response = ui.add(egui::Label::new(egui::RichText::new(&line).color(palette().dim).size(theme::SMALL)).truncate());
    let whole = line.trim_end_matches('.') == text.trim().trim_end_matches('.');
    if whole { response } else { response.on_hover_text(text) }
}

/// The longest note shown whole.
const NOTE_WHOLE: usize = 64;

/// What [`note`] shows of `text`: all of a short one, the first clause
/// of a long one; a lone closing full stop dropped.
fn note_line(text: &str) -> String {
    let text = text.trim();
    let line = if text.chars().count() <= NOTE_WHOLE { text.to_owned() } else { super::chrome::short(text) };
    match line.strip_suffix('.') {
        Some(head) if !head.contains(". ") && !head.ends_with('.') => head.to_owned(),
        _ => line,
    }
}

/// A column of a list's header: its title, its width (the last takes
/// what is left), and whether its values are numbers (right-aligned).
#[derive(Clone, Copy)]
pub struct Column {
    pub title: &'static str,
    pub width: f32,
    pub numeric: bool,
}

pub const fn col(title: &'static str, width: f32) -> Column {
    Column { title, width, numeric: false }
}

pub const fn num(title: &'static str, width: f32) -> Column {
    Column { title, width, numeric: true }
}

/// The widths of `columns` laid out across `width` (the widest text
/// column, the first, takes what is left).
pub fn widths(columns: &[Column], width: f32, lead: f32) -> Vec<f32> {
    let fixed: f32 = columns.iter().skip(1).map(|c| c.width).sum::<f32>() + lead;
    let mut out: Vec<f32> = columns.iter().map(|c| c.width).collect();
    if let Some(first) = out.first_mut() {
        *first = (width - fixed).max(columns[0].width);
    }
    out
}

/// A list's header row (it stays put above the scrolled rows): the
/// columns' titles, the sorted one lit with an arrow. `lead` is room
/// before the first column (a swatch). The column clicked, if any.
pub fn header(ui: &mut egui::Ui, columns: &[Column], sorted: Option<usize>, lead: f32) -> Option<usize> {
    let p = palette();
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::hover());
    let top = CornerRadius { nw: RADIUS_CONTROL, ne: RADIUS_CONTROL, sw: 0, se: 0 };
    ui.painter().rect_filled(rect, top, p.well());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let widths = widths(columns, width, lead);
    let mut x = rect.left() + lead;
    let mut clicked = None;
    for (n, (c, w)) in columns.iter().zip(widths).enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
        x += w;
        let response = ui.interact(cell, ui.scope_id().with(("header", columns[0].title, n)), egui::Sense::click());
        let on = sorted == Some(n);
        let colour = if on || response.hovered() { p.text } else { p.dim };
        let title = if on { format!("{} \u{25be}", c.title) } else { c.title.to_owned() };
        let galley = ui.painter().layout_no_wrap(sentence_case(&title), FontId::new(theme::SMALL, theme::medium()), colour);
        let at = if c.numeric { egui::pos2(cell.right() - 8.0 - galley.size().x, cell.center().y - galley.size().y * 0.5) } else { egui::pos2(cell.left() + 4.0, cell.center().y - galley.size().y * 0.5) };
        ui.painter().with_clip_rect(cell).galley(at, galley, colour);
        if response.clicked() {
            clicked = Some(n);
        }
        if sorted.is_some() {
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
    }
    clicked
}

/// A column title in sentence case: its first letter upper case, the
/// rest as written (titles are written in lower case).
fn sentence_case(title: &str) -> String {
    let mut chars = title.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// One row of a list: striped by its number, a raised step with the
/// accent's thin bar at its left when chosen, a faint step under the
/// pointer, its cells laid out by `columns` (numbers in mono, right
/// aligned); `lead` paints what comes before the first column (a
/// swatch). Whether it was clicked.
pub fn row(ui: &mut egui::Ui, n: usize, chosen: bool, columns: &[Column], cells: &[&str], lead: Option<Color32>) -> egui::Response {
    let p = palette();
    let width = ui.available_width();
    let lead_w = if lead.is_some() { 20.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, LIST_ROW), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let radius = f32::from(RADIUS_TAG);
    if chosen {
        painter.rect(rect, radius, p.raised, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        painter.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 4.0), egui::vec2(2.0, rect.height() - 8.0)), 1.0, p.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, radius, faded(p.text, 0.04));
    } else if n % 2 == 1 {
        painter.rect_filled(rect, 0.0, faded(p.text, 0.02));
    }
    if response.has_focus() {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    }
    if let Some(c) = lead {
        painter.rect_filled(egui::Rect::from_center_size(egui::pos2(rect.left() + 12.0, rect.center().y), egui::vec2(10.0, 10.0)), 2.0, c);
    }
    let widths = widths(columns, width, lead_w);
    let mut x = rect.left() + lead_w;
    let colour = if chosen { p.text } else { mix_text(p) };
    for ((c, w), text) in columns.iter().zip(widths).zip(cells) {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
        x += w;
        let font = if c.numeric { FontId::monospace(theme::MONO) } else { FontId::proportional(13.0) };
        let shade = if c.numeric || x > rect.left() + lead_w + w + 1.0 { p.muted } else { colour };
        let galley = painter.layout_no_wrap((*text).to_owned(), font, shade);
        let at = if c.numeric { egui::pos2(cell.right() - 8.0 - galley.size().x, cell.center().y - galley.size().y * 0.5) } else { egui::pos2(cell.left() + 4.0, cell.center().y - galley.size().y * 0.5) };
        painter.with_clip_rect(cell.shrink2(egui::vec2(2.0, 0.0))).galley(at, galley, shade);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The text of a row at rest: the primary text a step down, so the
/// chosen row reads apart.
fn mix_text(p: &theme::Palette) -> Color32 {
    theme::mix(p.text, p.muted, 0.25)
}

/// A plain selectable row of one text (a name list).
pub fn text_row(ui: &mut egui::Ui, n: usize, chosen: bool, text: &str) -> egui::Response {
    row(ui, n, chosen, &[col("", 0.0)], &[text], None)
}

/// A card's ground under what floats over a view: a soft neutral
/// shadow, the panel nearly opaque, a hairline.
pub fn card(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    let p = palette();
    theme::glow(painter, rect.translate(egui::vec2(0.0, 2.0)), radius, Color32::BLACK, 0.5);
    painter.rect_filled(rect, radius, theme::overlay_fill());
    painter.rect_stroke(rect, radius, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
}

/// The frame of a card that holds widgets over a view: the panel nearly
/// opaque, a hairline, a soft neutral shadow.
pub fn card_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new()
        .fill(theme::overlay_fill())
        .stroke(Stroke::new(1.0, p.line_strong))
        .corner_radius(CornerRadius::same(RADIUS_PANEL))
        .inner_margin(Margin::same(8))
        .shadow(egui::Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(70) })
}

/// A long message in a toolbar or panel: its first part, dim, the
/// whole of it in the tooltip.
pub fn message(ui: &mut egui::Ui, text: &str) {
    let line = super::chrome::short(text);
    let response = ui.add(egui::Label::new(egui::RichText::new(line).color(palette().muted).size(theme::SMALL)).truncate());
    if text.len() > 40 {
        response.on_hover_text(text);
    }
}

/// The frame of an inspector's panel (the side panels of the views).
pub fn panel_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 8)).stroke(Stroke::new(1.0, p.line))
}

/// The app's mark and name: a flat square of the accent with the
/// initial cut out in the ground's colour, and the name in the primary
/// text, medium.
pub fn logo(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(name.to_owned(), FontId::new(15.0, theme::medium()), p.text);
    let mark = 20.0;
    let size = egui::vec2(mark + 8.0 + galley.size().x, mark.max(galley.size().y));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mark_rect = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - mark * 0.5), egui::vec2(mark, mark));
    let painter = ui.painter();
    painter.rect_filled(mark_rect, f32::from(RADIUS_TAG) + 1.0, p.accent);
    let initial = name.chars().next().unwrap_or('V').to_string();
    painter.text(mark_rect.center(), egui::Align2::CENTER_CENTER, initial, FontId::new(13.0, theme::medium()), p.on_gradient);
    painter.galley(egui::pos2(mark_rect.right() + 8.0, rect.center().y - galley.size().y * 0.5), galley, p.text);
    response
}

/// A colour well with a label after it (a picker of a tint).
pub fn colour(ui: &mut egui::Ui, rgb: &mut [f32; 3], text: &str, tip: &str) -> bool {
    let changed = ui.color_edit_button_rgb(rgb).on_hover_text(tip).changed();
    if !text.is_empty() {
        label(ui, text);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_column_takes_what_is_left() {
        let columns = [col("name", 100.0), num("tris", 60.0), num("size", 50.0)];
        assert_eq!(widths(&columns, 400.0, 20.0), vec![270.0, 60.0, 50.0]);
        // Never narrower than it asks.
        assert_eq!(widths(&columns, 100.0, 0.0)[0], 100.0);
    }

    #[test]
    fn a_glyph_and_a_label_are_spaced_and_either_may_be_missing() {
        assert_eq!(glyph_text("x", "Go"), "x Go");
        assert_eq!(glyph_text("", "Go"), "Go");
        assert_eq!(glyph_text("x", ""), "x");
    }

    #[test]
    fn counts_take_thousands_separators() {
        assert_eq!(thousands(0u32), "0");
        assert_eq!(thousands(999u32), "999");
        assert_eq!(thousands(1000u32), "1,000");
        assert_eq!(thousands(185_078u32), "185,078");
        assert_eq!(thousands(12_345_678u64), "12,345,678");
    }

    #[test]
    fn a_note_shows_its_first_clause_without_a_closing_stop() {
        assert_eq!(note_line("Pick a vehicle from the list."), "Pick a vehicle from the list");
        assert_eq!(note_line("Placed at their slot's bone where one is known by name, else in the body's space: a guess."), "Placed at their slot's bone where one is known by name, else in the body's space \u{2026}");
        assert_eq!(note_line("A body of 358 bones; 71 parts by name."), "A body of 358 bones; 71 parts by name");
        assert_eq!(note_line("Two sentences. Both kept."), "Two sentences. Both kept.");
        assert_eq!(sentence_case("tris"), "Tris");
        assert_eq!(sentence_case(""), "");
    }
}
