//! The window's building blocks on top of the theme (`theme.rs`):
//! toolbars of one height, segmented choices, ghost buttons with a
//! glyph, toggles that stay lit, collapsible sections with a chevron,
//! property grids, list headers with sortable columns and striped rows,
//! glassy cards for what floats over a view, and the app's mark.
//!
//! Everything sits on an 8 point grid: controls are [`ROW`] high,
//! groups are [`GAP`] apart. Glyphs are Unicode signs that egui's own
//! fonts carry (nothing is downloaded).

use eframe::egui::{self, Color32, CornerRadius, FontId, Margin, Stroke};

use super::theme::{self, faded, mix, palette};

/// The height of a control.
pub const ROW: f32 = 24.0;
/// The space between groups of controls.
pub const GAP: f32 = 8.0;
/// The height of a list's row.
pub const LIST_ROW: f32 = 22.0;

/// Glyphs used across the window.
pub mod glyph {
    pub const SEARCH: &str = "\u{1f50d}";
    pub const EXPORT: &str = "\u{2b07}";
    pub const FOLDER: &str = "\u{1f5c0}";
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
    pub const THEME: &str = "\u{25d0}";
    pub const PREV: &str = "\u{23f4}";
    pub const NEXT: &str = "\u{23f5}";
    pub const BOX: &str = "\u{2b1a}";
    pub const BONES: &str = "\u{2720}";
    pub const TURN: &str = "\u{27f2}";
    pub const LIGHT: &str = "\u{2600}";
    pub const MOON: &str = "\u{263D}";
    pub const WIND: &str = "\u{2652}";
    pub const CLOSE: &str = "\u{2715}";
}

/// A toolbar: a rounded strip a shade over the ground, its controls in
/// a row at one height (wrapping when the room is short).
pub fn toolbar<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = palette();
    egui::Frame::new()
        .fill(faded(mix(p.panel, Color32::WHITE, 0.035), 0.95))
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                ui.spacing_mut().interact_size.y = ROW;
                add(ui)
            })
            .inner
        })
        .inner
}

/// A thin upright line between groups of a toolbar.
pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(GAP, ROW), egui::Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range().shrink(3.0), Stroke::new(1.0, palette().line));
}

/// A label in a toolbar: small muted text before the control it names.
pub fn label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).color(palette().muted).size(12.5))
}

/// A segmented choice: one rounded well, a segment per option, the
/// chosen one a pill of the gradient. Each option is (value, label,
/// tooltip). Whether the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    let enabled: Vec<bool> = vec![true; options.len()];
    segmented_enabled(ui, value, options, &enabled)
}

/// [`segmented`] with some options greyed out.
pub fn segmented_enabled<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str, &str)], enabled: &[bool]) -> bool {
    let p = palette();
    let pad = 12.0;
    let galleys: Vec<_> = options
        .iter()
        .map(|(v, text, _)| {
            let font = FontId::new(13.0, if *v == *value { theme::bold() } else { theme::medium() });
            ui.painter().layout_no_wrap((*text).to_owned(), font, Color32::WHITE)
        })
        .collect();
    let width: f32 = galleys.iter().map(|g| g.size().x + 2.0 * pad).sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, ROW), egui::Sense::hover());
    let radius = ROW * 0.5;
    ui.painter().rect(rect, radius, mix(p.bg, Color32::BLACK, 0.3), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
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

/// One segment of [`segmented`]: the gradient when chosen, a wash under
/// the pointer, its text.
fn paint_segment(ui: &egui::Ui, seg: egui::Rect, galley: std::sync::Arc<egui::Galley>, chosen: bool, on: bool, response: &egui::Response) {
    let p = palette();
    let colour = match (chosen, on, response.hovered()) {
        (true, _, _) => p.on_gradient,
        (_, false, _) => faded(p.dim, 0.5),
        (_, _, true) => Color32::WHITE,
        _ => p.muted,
    };
    if chosen {
        theme::gradient_rect(ui.painter(), seg, seg.height() * 0.5);
    } else if on && response.hovered() {
        ui.painter().rect_filled(seg, seg.height() * 0.5, faded(p.accent, if response.is_pointer_button_down_on() { 0.24 } else { 0.14 }));
    }
    ui.painter().galley(seg.center() - galley.size() * 0.5, galley, colour);
}

fn glyph_text(glyph: &str, text: &str) -> String {
    match (glyph.is_empty(), text.is_empty()) {
        (true, _) => text.to_owned(),
        (_, true) => glyph.to_owned(),
        _ => format!("{glyph}  {text}"),
    }
}

/// A ghost button with a glyph and a label, and its tooltip.
pub fn button(ui: &mut egui::Ui, glyph: &str, text: &str, tip: &str) -> egui::Response {
    let button = egui::Button::new(egui::RichText::new(glyph_text(glyph, text)).size(13.0)).min_size(egui::vec2(ROW, ROW));
    let response = ui.add(button).on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() { response } else { response.on_hover_text(tip) }
}

/// [`button`] that may be greyed out.
pub fn button_enabled(ui: &mut egui::Ui, enabled: bool, glyph: &str, text: &str, tip: &str) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| button(ui, glyph, text, tip)).inner
}

/// A square button with a glyph alone; the tooltip says what it does.
pub fn icon(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    let button = egui::Button::new(egui::RichText::new(glyph).size(14.0)).min_size(egui::vec2(ROW, ROW));
    ui.add(button).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small icon button for a list's row (no frame until hovered).
pub fn row_icon(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    let p = palette();
    let button = egui::Button::new(egui::RichText::new(glyph).size(12.5).color(p.accent_2)).frame_when_inactive(false).min_size(egui::vec2(20.0, 18.0));
    ui.add(button).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A toggle: a ghost button that stays lit (the accent's wash and
/// border) while on. Whether it was flipped.
pub fn toggle(ui: &mut egui::Ui, on: &mut bool, glyph: &str, text: &str, tip: &str) -> bool {
    toggle_enabled(ui, true, on, glyph, text, tip)
}

/// [`toggle`] that may be greyed out.
pub fn toggle_enabled(ui: &mut egui::Ui, enabled: bool, on: &mut bool, glyph: &str, text: &str, tip: &str) -> bool {
    let p = palette();
    let colour = if *on { Color32::WHITE } else { p.muted };
    let mut button = egui::Button::new(egui::RichText::new(glyph_text(glyph, text)).size(13.0).color(colour)).min_size(egui::vec2(ROW, ROW));
    if *on {
        button = button.fill(mix(p.panel, p.accent, 0.3)).stroke(Stroke::new(1.0, p.accent));
    }
    let mut response = ui.add_enabled(enabled, button).on_hover_cursor(egui::CursorIcon::PointingHand);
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
    let button = egui::Button::new(egui::RichText::new(glyph).size(12.5).color(colour)).frame_when_inactive(false).min_size(egui::vec2(22.0, 18.0));
    let response = ui.add(button).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *shown = !*shown;
        return true;
    }
    false
}

/// A text field with a placeholder.
pub fn field(ui: &mut egui::Ui, text: &mut String, placeholder: &str, width: f32) -> egui::Response {
    ui.add(egui::TextEdit::singleline(text).hint_text(placeholder).desired_width(width).margin(Margin::symmetric(8, 4)))
}

/// A search field: a field with the search glyph in its placeholder.
pub fn search(ui: &mut egui::Ui, text: &mut String, placeholder: &str, width: f32) -> egui::Response {
    field(ui, text, &format!("{}  {placeholder}", glyph::SEARCH), width)
}

/// A collapsible section: a header row with a chevron, the title in
/// small spaced capitals and, at the right, a note (a count); the body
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
        painter.rect_filled(rect, 6.0, faded(p.accent, 0.08));
    }
    let openness = state.openness(ui.ctx());
    let chevron = egui::pos2(rect.left() + 10.0, rect.center().y);
    let angle = (openness - 1.0) * std::f32::consts::FRAC_PI_2;
    let points: Vec<egui::Pos2> = [egui::vec2(-4.0, -2.0), egui::vec2(4.0, -2.0), egui::vec2(0.0, 3.0)]
        .into_iter()
        .map(|v| chevron + egui::emath::Rot2::from_angle(angle) * v)
        .collect();
    painter.add(egui::Shape::convex_polygon(points, p.accent, Stroke::NONE));
    let job = spaced(&title.to_uppercase(), FontId::new(11.5, theme::bold()), if response.hovered() { p.text } else { p.accent_3 }, 1.6);
    let galley = painter.layout_job(job);
    painter.galley(egui::pos2(rect.left() + 22.0, rect.center().y - galley.size().y * 0.5), galley, p.accent_3);
    if !note.is_empty() {
        painter.text(egui::pos2(rect.right() - 6.0, rect.center().y), egui::Align2::RIGHT_CENTER, note, FontId::proportional(11.5), p.dim);
    }
    painter.hline(rect.x_range().shrink(4.0), rect.bottom() - 0.5, Stroke::new(1.0, faded(p.line, 0.6)));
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

/// Text with extra space between its letters.
pub fn spaced(text: &str, font: FontId, colour: Color32, spacing: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, egui::TextFormat { font_id: font, color: colour, extra_letter_spacing: spacing, ..Default::default() });
    job
}

/// A value of a property grid: text, or fixed-width text (numbers,
/// coordinates, ids).
pub enum Value {
    Text(String),
    Mono(String),
}

/// A property grid: names muted at the left, values at the right.
pub fn props(ui: &mut egui::Ui, id: &str, rows: &[(&str, Value)]) {
    let p = palette();
    egui::Grid::new(("props", id)).num_columns(2).striped(false).spacing([12.0, 5.0]).min_col_width(64.0).show(ui, |ui| {
        for (name, value) in rows {
            ui.label(egui::RichText::new(*name).color(p.dim).size(12.0));
            match value {
                Value::Text(t) => ui.add(egui::Label::new(egui::RichText::new(t).color(p.text)).wrap()),
                Value::Mono(t) => ui.add(egui::Label::new(egui::RichText::new(t).monospace().color(p.text)).wrap()),
            };
            ui.end_row();
        }
    });
}

/// A note in small dim text that wraps.
pub fn note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Label::new(egui::RichText::new(text).color(palette().dim).size(12.0)).wrap())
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
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, mix(p.bg, Color32::BLACK, 0.2));
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line_strong));
    let widths = widths(columns, width, lead);
    let mut x = rect.left() + lead;
    let mut clicked = None;
    for (n, (c, w)) in columns.iter().zip(widths).enumerate() {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
        x += w;
        let response = ui.interact(cell, ui.scope_id().with(("header", columns[0].title, n)), egui::Sense::click());
        let on = sorted == Some(n);
        let colour = if on { p.accent_3 } else if response.hovered() { p.text } else { p.muted };
        let title = if on { format!("{} \u{25be}", c.title) } else { c.title.to_owned() };
        let job = spaced(&title.to_uppercase(), FontId::new(10.5, theme::bold()), colour, 1.0);
        let galley = ui.painter().layout_job(job);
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

/// One row of a list: striped by its number, lit when chosen or under
/// the pointer, its cells laid out by `columns`; `lead` paints what
/// comes before the first column (a swatch). Whether it was clicked.
pub fn row(ui: &mut egui::Ui, n: usize, chosen: bool, columns: &[Column], cells: &[&str], lead: Option<Color32>) -> egui::Response {
    let p = palette();
    let width = ui.available_width();
    let lead_w = if lead.is_some() { 20.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, LIST_ROW), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if chosen {
        painter.rect_filled(rect, 5.0, mix(p.panel, p.accent, 0.3));
        painter.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())), 2.0, p.accent);
    } else if response.hovered() {
        painter.rect_filled(rect, 5.0, faded(p.accent, 0.1));
    } else if n % 2 == 1 {
        painter.rect_filled(rect, 0.0, faded(Color32::WHITE, 0.025));
    }
    if let Some(c) = lead {
        painter.rect_filled(egui::Rect::from_center_size(egui::pos2(rect.left() + 11.0, rect.center().y), egui::vec2(10.0, 10.0)), 3.0, c);
    }
    let widths = widths(columns, width, lead_w);
    let mut x = rect.left() + lead_w;
    let colour = if chosen { Color32::WHITE } else { p.text };
    for ((c, w), text) in columns.iter().zip(widths).zip(cells) {
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(w, rect.height()));
        x += w;
        let font = if c.numeric { FontId::monospace(12.0) } else { FontId::proportional(13.0) };
        let shade = if c.numeric || x > rect.left() + lead_w + w + 1.0 { faded(colour, 0.85) } else { colour };
        let galley = painter.layout_no_wrap((*text).to_owned(), font, shade);
        let at = if c.numeric { egui::pos2(cell.right() - 8.0 - galley.size().x, cell.center().y - galley.size().y * 0.5) } else { egui::pos2(cell.left() + 4.0, cell.center().y - galley.size().y * 0.5) };
        painter.with_clip_rect(cell.shrink2(egui::vec2(2.0, 0.0))).galley(at, galley, shade);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A plain selectable row of one text (a name list).
pub fn text_row(ui: &mut egui::Ui, n: usize, chosen: bool, text: &str) -> egui::Response {
    row(ui, n, chosen, &[col("", 0.0)], &[text], None)
}

/// A card's ground under what floats over a view: a soft shadow, the
/// panel's colour let through, a sheen at the top and the theme's
/// border.
pub fn card(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    let p = palette();
    theme::glow(painter, rect.translate(egui::vec2(0.0, 4.0)), radius, Color32::from_rgb(8, 0, 20), 0.6);
    painter.rect_filled(rect, radius, faded(p.panel, 0.78));
    let sheen = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + (rect.height() * 0.5).min(28.0)));
    let mut mesh = egui::Mesh::default();
    let (top, bottom) = (faded(Color32::WHITE, 0.07), faded(Color32::WHITE, 0.0));
    mesh.colored_vertex(sheen.left_top() + egui::vec2(radius * 0.6, 0.5), top);
    mesh.colored_vertex(sheen.right_top() + egui::vec2(-radius * 0.6, 0.5), top);
    mesh.colored_vertex(sheen.right_bottom(), bottom);
    mesh.colored_vertex(sheen.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    painter.rect_stroke(rect, radius, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
}

/// The frame of a card that holds widgets over a view: the panel's
/// colour let through, the theme's border, a soft shadow.
pub fn card_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new()
        .fill(faded(p.panel, 0.86))
        .stroke(Stroke::new(1.0, p.line_strong))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(10))
        .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_rgba_unmultiplied(8, 0, 20, 120) })
}

/// A long message in a toolbar or panel: its first part, dim, the
/// whole of it in the tooltip.
pub fn message(ui: &mut egui::Ui, text: &str) {
    let line = super::chrome::short(text);
    let response = ui.add(egui::Label::new(egui::RichText::new(line).color(palette().muted).size(12.5)).truncate());
    if text.len() > 40 {
        response.on_hover_text(text);
    }
}

/// The frame of an inspector's panel (the side panels of the views).
pub fn panel_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 10)).stroke(Stroke::new(1.0, p.line))
}

/// The app's mark and name: a gradient tile with the initial and the
/// name in the gradient, letter by letter.
pub fn logo(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let p = palette();
    let font = FontId::new(19.0, theme::title());
    let mut job = egui::text::LayoutJob::default();
    let n = name.chars().count().max(2) - 1;
    for (i, ch) in name.chars().enumerate() {
        let colour = p.gradient(i as f32 / n as f32);
        job.append(&ch.to_string(), 0.0, egui::TextFormat { font_id: font.clone(), color: colour, extra_letter_spacing: 0.3, ..Default::default() });
    }
    let galley = ui.painter().layout_job(job);
    let tile = 26.0;
    let size = egui::vec2(tile + 10.0 + galley.size().x, tile.max(galley.size().y));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let tile_rect = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - tile * 0.5), egui::vec2(tile, tile));
    let painter = ui.painter();
    theme::glow(painter, tile_rect, 8.0, p.accent, 0.4);
    theme::gradient_rect(painter, tile_rect, 8.0);
    let initial = name.chars().next().unwrap_or('V').to_string();
    painter.text(tile_rect.center(), egui::Align2::CENTER_CENTER, initial, FontId::new(17.0, theme::title()), p.on_gradient);
    painter.galley(egui::pos2(tile_rect.right() + 10.0, rect.center().y - galley.size().y * 0.5), galley, p.text);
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
        assert_eq!(glyph_text("x", "Go"), "x  Go");
        assert_eq!(glyph_text("", "Go"), "Go");
        assert_eq!(glyph_text("x", ""), "x");
    }
}
