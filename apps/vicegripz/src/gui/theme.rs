//! The window's look: quiet chrome so the rendered asset carries the
//! colour. Each theme is a ramp of tinted near-neutrals (the ground, the
//! panels on it, a raised step, pop-ups; hairlines at a few percent of
//! the text; three text roles) and one accent taken from the theme's
//! gradient. The gradient itself stays for content (the map's tiles),
//! never for the chrome. Three themes of one structure: Sunset (the
//! default, plum and coral), Neon Night (ink and cyan) and Ocean Dusk
//! (slate and teal). Noto Sans in two weights and Noto Sans Mono,
//! shipped with the window (`assets/fonts/`), on every platform.
//!
//! [`apply`] sets egui's style from the palette; the helpers draw what
//! the views share (a section's title, a caption, a primary button, a
//! quiet tag, the status dot, frames) and [`palette`] gives the colours
//! to whatever paints by hand (the map, the overlays, the backdrop).

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle};

/// The colours of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub name: &'static str,
    /// The page's ground, the panels on it, a raised step (a chosen
    /// segment, a lit toggle, an active row), pop-ups.
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub popup: Color32,
    /// Hairlines: the text at about 8%, and at about 14% for the edge of
    /// a control under the pointer or a card over a view.
    pub line: Color32,
    pub line_strong: Color32,
    /// The one accent of the chrome (the primary action, the selection,
    /// focus), and the gradient's other two stops, for content only.
    pub accent: Color32,
    pub accent_2: Color32,
    pub accent_3: Color32,
    /// A second hue for marks on the map (bookmarks), not the chrome.
    pub cool: Color32,
    /// The three text roles: primary, secondary, muted.
    pub text: Color32,
    pub muted: Color32,
    pub dim: Color32,
    /// Text drawn on the accent.
    pub on_gradient: Color32,
    /// The backdrop of a 3D view before the title's sky is read: high
    /// up, and at the horizon (quiet tones of the ground).
    pub sky_top: Color32,
    pub sky_horizon: Color32,
}

/// Hairlines from the primary text at a share of its strength.
const fn hairline(text: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied_const(text.r(), text.g(), text.b(), alpha)
}

/// The share of the text a hairline takes (8%), and a stronger one (14%).
const LINE: u8 = 20;
const LINE_STRONG: u8 = 36;

const SUNSET_TEXT: Color32 = Color32::from_rgb(0xf3, 0xed, 0xf0);
/// Sunset: plum near-neutrals, a coral accent from the pink-orange-gold
/// gradient.
pub const SUNSET: Palette = Palette {
    name: "Sunset",
    bg: Color32::from_rgb(0x15, 0x12, 0x17),
    panel: Color32::from_rgb(0x1a, 0x16, 0x1c),
    raised: Color32::from_rgb(0x26, 0x20, 0x28),
    popup: Color32::from_rgb(0x1f, 0x1a, 0x21),
    line: hairline(SUNSET_TEXT, LINE),
    line_strong: hairline(SUNSET_TEXT, LINE_STRONG),
    accent: Color32::from_rgb(0xf2, 0x72, 0x7e),
    accent_2: Color32::from_rgb(0xf0, 0x95, 0x5a),
    accent_3: Color32::from_rgb(0xee, 0xc2, 0x7a),
    cool: Color32::from_rgb(0x5c, 0xc8, 0xc8),
    text: SUNSET_TEXT,
    muted: Color32::from_rgb(0xb4, 0xa9, 0xb1),
    dim: Color32::from_rgb(0x8c, 0x81, 0x89),
    on_gradient: Color32::from_rgb(0x1c, 0x0f, 0x14),
    sky_top: Color32::from_rgb(0x1b, 0x17, 0x1d),
    sky_horizon: Color32::from_rgb(0x30, 0x27, 0x2f),
};

const NEON_TEXT: Color32 = Color32::from_rgb(0xed, 0xf1, 0xf8);
/// Neon Night: ink near-neutrals, a cyan accent from the cyan-violet-
/// magenta gradient.
pub const NEON_NIGHT: Palette = Palette {
    name: "Neon Night",
    bg: Color32::from_rgb(0x0f, 0x11, 0x17),
    panel: Color32::from_rgb(0x14, 0x17, 0x20),
    raised: Color32::from_rgb(0x1e, 0x22, 0x30),
    popup: Color32::from_rgb(0x18, 0x1b, 0x26),
    line: hairline(NEON_TEXT, LINE),
    line_strong: hairline(NEON_TEXT, LINE_STRONG),
    accent: Color32::from_rgb(0x4c, 0xd4, 0xdc),
    accent_2: Color32::from_rgb(0x8a, 0x76, 0xf0),
    accent_3: Color32::from_rgb(0xe4, 0x6c, 0xcc),
    cool: Color32::from_rgb(0xe4, 0x6c, 0xcc),
    text: NEON_TEXT,
    muted: Color32::from_rgb(0xa4, 0xac, 0xbd),
    dim: Color32::from_rgb(0x7b, 0x84, 0x98),
    on_gradient: Color32::from_rgb(0x06, 0x14, 0x18),
    sky_top: Color32::from_rgb(0x15, 0x19, 0x25),
    sky_horizon: Color32::from_rgb(0x24, 0x29, 0x37),
};

const OCEAN_TEXT: Color32 = Color32::from_rgb(0xeb, 0xf3, 0xf4);
/// Ocean Dusk: slate near-neutrals, a teal accent from the teal-blue-
/// ice gradient.
pub const OCEAN_DUSK: Palette = Palette {
    name: "Ocean Dusk",
    bg: Color32::from_rgb(0x0e, 0x14, 0x16),
    panel: Color32::from_rgb(0x12, 0x19, 0x1c),
    raised: Color32::from_rgb(0x1b, 0x25, 0x29),
    popup: Color32::from_rgb(0x16, 0x1e, 0x22),
    line: hairline(OCEAN_TEXT, LINE),
    line_strong: hairline(OCEAN_TEXT, LINE_STRONG),
    accent: Color32::from_rgb(0x3c, 0xc6, 0xb4),
    accent_2: Color32::from_rgb(0x4d, 0x9b, 0xea),
    accent_3: Color32::from_rgb(0xa3, 0xdc, 0xea),
    cool: Color32::from_rgb(0xf0, 0xb0, 0x70),
    text: OCEAN_TEXT,
    muted: Color32::from_rgb(0xa1, 0xb1, 0xb5),
    dim: Color32::from_rgb(0x79, 0x89, 0x8e),
    on_gradient: Color32::from_rgb(0x04, 0x20, 0x1c),
    sky_top: Color32::from_rgb(0x14, 0x1c, 0x1f),
    sky_horizon: Color32::from_rgb(0x22, 0x2f, 0x34),
};

pub const THEMES: [Palette; 3] = [SUNSET, NEON_NIGHT, OCEAN_DUSK];

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The palette in use.
pub fn palette() -> &'static Palette {
    &THEMES[usize::from(CURRENT.load(Ordering::Relaxed)).min(THEMES.len() - 1)]
}

/// The number of the palette in use in [`THEMES`].
pub fn current() -> usize {
    usize::from(CURRENT.load(Ordering::Relaxed))
}

impl Palette {
    /// The ground of the map: a shade under the page's.
    pub fn map_bg(&self) -> Color32 {
        mix(self.bg, Color32::BLACK, 0.25)
    }

    /// The gradient at `t` from 0 to 1 (its middle stop at 60%): for
    /// content such as the map's tiles, never for the chrome.
    pub fn gradient(&self, t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        if t < 0.6 { mix(self.accent, self.accent_2, t / 0.6) } else { mix(self.accent_2, self.accent_3, (t - 0.6) / 0.4) }
    }

    /// A control under the pointer: the raised step lifted toward the
    /// text.
    pub fn hover(&self) -> Color32 {
        mix(self.raised, self.text, 0.06)
    }

    /// A well under controls (a segmented choice, a field): a shade
    /// under the panel.
    pub fn well(&self) -> Color32 {
        mix(self.bg, Color32::BLACK, 0.18)
    }
}

/// `a` toward `b` by `t` (opaque).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let (a, b) = (a.to_array(), b.to_array());
    let c = |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(c(0), c(1), c(2))
}

/// A colour with its alpha scaled.
pub fn faded(colour: Color32, alpha: f32) -> Color32 {
    let [r, g, b, a] = colour.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * alpha.clamp(0.0, 1.0)) as u8)
}

/// The font sizes, in points.
pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 13.5;
pub const MONO: f32 = 12.0;
pub const HEADING: f32 = 16.0;

/// The corner radii, by size: a tag or keycap, a control, a panel or
/// card. A control inside a well of [`RADIUS_CONTROL`] with 2 points of
/// padding takes `RADIUS_CONTROL - 2`.
pub const RADIUS_TAG: u8 = 4;
pub const RADIUS_CONTROL: u8 = 6;
pub const RADIUS_PANEL: u8 = 10;

/// The medium face (500): buttons, titles, the chosen and the named.
/// The body face is the regular one (400); there is nothing heavier.
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// Sets the fonts and the theme numbered `n` in [`THEMES`].
pub fn apply(ctx: &egui::Context, n: usize) {
    ctx.set_fonts(fonts());
    set(ctx, n);
}

/// Changes the theme.
pub fn set(ctx: &egui::Context, n: usize) {
    CURRENT.store(n.min(THEMES.len() - 1) as u8, Ordering::Relaxed);
    ctx.set_theme(egui::Theme::Dark);
    let p = *palette();
    ctx.all_styles_mut(|s| style(s, &p));
}

/// The faces shipped with the window, so it looks the same on every
/// platform: Noto Sans regular and medium and Noto Sans Mono (SIL Open
/// Font License 1.1, `assets/fonts/OFL.txt`), subset to Latin and
/// punctuation.
const BODY_FACE: &[u8] = include_bytes!("../../assets/fonts/NotoSans-Regular.ttf");
const MEDIUM_FACE: &[u8] = include_bytes!("../../assets/fonts/NotoSans-Medium.ttf");
const MONO_FACE: &[u8] = include_bytes!("../../assets/fonts/NotoSansMono-Regular.ttf");

/// egui's fonts with the bundled faces put before them; egui's stay
/// behind for the signs and glyphs the subsets leave out.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [("noto", BODY_FACE), ("noto-medium", MEDIUM_FACE), ("noto-mono", MONO_FACE)] {
        fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_static(bytes)));
    }
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let monospace = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let before = |faces: &[&str], rest: &[String]| -> Vec<String> { faces.iter().map(|f| (*f).to_owned()).chain(rest.iter().cloned()).collect() };
    fonts.families.insert(medium(), before(&["noto-medium", "noto"], &proportional));
    fonts.families.insert(FontFamily::Monospace, before(&["noto-mono"], &monospace));
    fonts.families.insert(FontFamily::Proportional, before(&["noto"], &proportional));
    fonts
}

/// The style of a palette: sizes, spacing, rounding, every widget.
pub fn style(style: &mut egui::Style, p: &Palette) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(SMALL)),
        (TextStyle::Body, FontId::proportional(BODY)),
        (TextStyle::Button, FontId::new(BODY, medium())),
        (TextStyle::Monospace, FontId::monospace(MONO)),
        (TextStyle::Heading, FontId::new(HEADING, medium())),
    ]
    .into();
    spacing(&mut style.spacing);
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.override_text_color = None;
    v.weak_text_color = Some(p.dim);
    v.hyperlink_color = p.accent;
    v.faint_bg_color = mix(p.panel, p.text, 0.02);
    v.extreme_bg_color = p.well();
    v.text_edit_bg_color = Some(p.well());
    v.code.bg_color = p.well();
    v.warn_fg_color = Color32::from_rgb(0xe0, 0xb0, 0x5c);
    v.error_fg_color = Color32::from_rgb(0xe5, 0x6a, 0x6e);
    v.panel_fill = p.bg;
    v.window_fill = p.popup;
    v.window_stroke = Stroke::new(1.0, p.line_strong);
    v.window_corner_radius = CornerRadius::same(RADIUS_PANEL);
    v.menu_corner_radius = CornerRadius::same(RADIUS_PANEL - 2);
    // Neutral, soft shadows for what floats; depth otherwise from the
    // surface steps.
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(90) };
    v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(80) };
    v.selection.bg_fill = mix(p.raised, p.accent, 0.22);
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    v.grid.striped = true;
    v.table.striped = true;
    v.slider_trailing_fill = true;
    v.indent_has_left_vline = true;
    v.collapsing_header_frame = false;
    widgets(&mut v.widgets, p);
}

/// The spacing, on a 4 point grid.
fn spacing(spacing: &mut egui::style::Spacing) {
    spacing.item_spacing = egui::vec2(8.0, 4.0);
    spacing.button_padding = egui::vec2(10.0, 4.0);
    spacing.interact_size = egui::vec2(36.0, 24.0);
    spacing.window_margin = Margin::same(12);
    spacing.menu_margin = Margin::same(8);
    spacing.indent = 16.0;
    spacing.slider_width = 140.0;
    spacing.icon_width = 16.0;
    spacing.icon_width_inner = 8.0;
    spacing.icon_spacing = 8.0;
    spacing.scroll.bar_width = 8.0;
    spacing.scroll.floating = true;
}

/// Every widget's states: at rest the raised step and a hairline; under
/// the pointer a step up and a stronger hairline; held or focused the
/// accent's hairline (the focus ring); open as under the pointer.
fn widgets(w: &mut egui::style::Widgets, p: &Palette) {
    let rounding = CornerRadius::same(RADIUS_CONTROL);
    // Labels, separators (the hairline), frames of what does not react.
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = rounding;
    let states = [
        (&mut w.inactive, p.raised, Stroke::new(1.0, p.line), p.text),
        (&mut w.hovered, p.hover(), Stroke::new(1.0, p.line_strong), p.text),
        (&mut w.active, mix(p.raised, p.text, 0.1), Stroke::new(1.0, p.accent), p.text),
        (&mut w.open, p.hover(), Stroke::new(1.0, p.line_strong), p.text),
    ];
    for (state, fill, stroke, text) in states {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = stroke;
        state.fg_stroke = Stroke::new(1.5, text);
        state.corner_radius = rounding;
        state.expansion = 0.0;
    }
    // A checkbox's box and a slider's rail at rest: the well.
    w.inactive.bg_fill = p.well();
}

/// A soft neutral shadow under `rect` (what floats over a view): rings
/// of `colour` fading out.
pub fn glow(painter: &egui::Painter, rect: egui::Rect, radius: f32, colour: Color32, strength: f32) {
    for n in 1..=4 {
        let grow = n as f32 * 2.0;
        let alpha = strength * (1.0 - n as f32 / 5.0) * 0.25;
        painter.rect_filled(rect.expand(grow), radius + grow, faded(colour, alpha));
    }
}

/// A primary button, the one per screen: the accent, flat, with dark
/// medium text (a step lighter under the pointer, the text's ring when
/// focused).
pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(BODY, medium()), p.on_gradient);
    let size = egui::vec2(galley.size().x + 24.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = f32::from(RADIUS_CONTROL);
        let fill = match (response.is_pointer_button_down_on(), response.hovered()) {
            (true, _) => mix(p.accent, Color32::BLACK, 0.1),
            (_, true) => mix(p.accent, Color32::WHITE, 0.1),
            _ => p.accent,
        };
        painter.rect_filled(rect, radius, fill);
        if response.has_focus() {
            painter.rect_stroke(rect.expand(2.0), radius + 2.0, Stroke::new(1.0, p.text), egui::StrokeKind::Inside);
        }
        painter.galley(rect.center() - galley.size() * 0.5, galley, p.on_gradient);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A quiet tag after a title (a mode, a state): small secondary text on
/// the raised step with a hairline.
pub fn badge(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(SMALL), p.muted);
    let (rect, response) = ui.allocate_exact_size(galley.size() + egui::vec2(12.0, 4.0), egui::Sense::hover());
    ui.painter().rect(rect, f32::from(RADIUS_TAG), p.raised, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, p.muted);
    response
}

/// The state of the window in the status bar: a small dot (the accent
/// while working, a quiet green when ready) and the word.
pub fn status_pill(ui: &mut egui::Ui, text: &str, busy: bool) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(SMALL), p.muted);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + 16.0, 20.0), egui::Sense::hover());
    let painter = ui.painter();
    let dot = egui::pos2(rect.left() + 4.0, rect.center().y);
    let colour = if busy { p.accent } else { Color32::from_rgb(0x4c, 0xc3, 0x8a) };
    painter.circle_filled(dot, 3.0, colour);
    painter.galley(egui::pos2(rect.left() + 16.0, rect.center().y - galley.size().y * 0.5), galley, p.muted);
    response
}

/// A panel's title (the dump's files): medium body text, primary.
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).family(medium()).size(BODY).color(palette().text));
}

/// A caption above a group of rows: small medium text, secondary.
pub fn caption(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text).family(medium()).size(SMALL).color(palette().muted))
}

/// A title: the heading's size, medium, primary.
pub fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.label(egui::RichText::new(text).family(medium()).size(HEADING).color(palette().text))
}

/// The bar across the top: the ground and a hairline under it. Paint it
/// behind what the bar holds.
pub fn bar_background(painter: &egui::Painter, rect: egui::Rect) {
    let p = palette();
    painter.rect_filled(rect, 0.0, p.bg);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
}

/// The frame of the top bar (its ground is painted by
/// [`bar_background`]).
pub fn bar_frame() -> egui::Frame {
    egui::Frame::new().fill(palette().bg).inner_margin(Margin::symmetric(12, 4))
}

/// The frame of the side panels.
pub fn side_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 8)).stroke(Stroke::new(1.0, p.line))
}

/// The frame of the status line.
pub fn status_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.bg).inner_margin(Margin::symmetric(12, 4)).stroke(Stroke::new(1.0, p.line))
}

/// The frame of the middle.
pub fn central_frame() -> egui::Frame {
    egui::Frame::new().fill(palette().bg).inner_margin(Margin::same(8))
}

/// A small chevron button that folds or unfolds a side panel: `text`
/// names its icon (`\u{2039}` back, `\u{203a}` on), framed only while
/// hovered or focused.
pub fn chevron(ui: &mut egui::Ui, text: &str, tip: &str) -> bool {
    let p = palette();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() || response.has_focus() {
        ui.painter().rect(rect, visuals.corner_radius, visuals.weak_bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
    }
    let icon = super::icons::Icon::for_glyph(text).unwrap_or(super::icons::Icon::Next);
    let colour = if response.hovered() { p.text } else { p.muted };
    super::icons::draw(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0)), icon, colour);
    response.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// What a folded side panel shows in its narrow rail: the chevron that
/// unfolds it, and its name written along the rail (`label`, upward).
/// Whether the chevron, or the rail, was clicked.
pub fn folded_strip(ui: &mut egui::Ui, chevron_text: &str, label: &str, tip: &str) -> bool {
    let p = palette();
    let rect = ui.max_rect();
    let strip = ui.interact(rect, ui.scope_id().with("folded-strip"), egui::Sense::click());
    let mut open = strip.clicked();
    ui.vertical_centered(|ui| {
        open |= chevron(ui, chevron_text, tip);
    });
    if strip.hovered() {
        ui.painter().rect_filled(rect, 0.0, faded(p.text, 0.04));
    }
    let galley = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(SMALL), p.muted);
    let at = egui::pos2(rect.center().x - galley.size().y * 0.5, rect.top() + 40.0 + galley.size().x);
    ui.painter().add(egui::epaint::TextShape::new(at, galley, p.muted).with_angle(-std::f32::consts::FRAC_PI_2));
    open
}

/// The frame of a folded side panel's rail.
pub fn strip_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(2, 8)).stroke(Stroke::new(1.0, p.line))
}

/// A card drawn over a view (the map's readouts, the compass, the
/// minimap's frame): the panel nearly opaque.
pub fn overlay_fill() -> Color32 {
    faded(palette().panel, 0.92)
}

/// What is painted behind a 3D view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    /// Quiet tones of the theme's ground, a little lighter toward the
    /// horizon, so the model carries the colour.
    #[default]
    Dusk,
    /// A clear day's sky, tinted by the theme.
    Sky,
    /// A dark studio: the theme's ground lit from above.
    StudioDark,
    /// A light studio: a pale grey sweep.
    StudioLight,
}

impl Backdrop {
    pub const ALL: [Backdrop; 4] = [Backdrop::Dusk, Backdrop::Sky, Backdrop::StudioDark, Backdrop::StudioLight];

    pub fn name(self) -> &'static str {
        match self {
            Backdrop::Dusk => "Dusk",
            Backdrop::Sky => "Sky",
            Backdrop::StudioDark => "Studio dark",
            Backdrop::StudioLight => "Studio light",
        }
    }

    /// The backdrop numbered `n` in [`Backdrop::ALL`] (the self-test's
    /// `bg:<n>`).
    pub fn nth(n: usize) -> Backdrop {
        Backdrop::ALL[n.min(Backdrop::ALL.len() - 1)]
    }
}

/// Paints `which` behind a 3D view looking `tilt` up from level (the
/// horizon where the view's tilt puts it), `half_angle` half its
/// height's angle.
pub fn backdrop(painter: &egui::Painter, rect: egui::Rect, which: Backdrop, tilt: f32, half_angle: f32) {
    let p = palette();
    let horizon = rect.center().y - tilt.tan() / half_angle.tan() * rect.height() * 0.5;
    match which {
        Backdrop::Dusk => sky_bands(painter, rect, horizon, p.sky_top, p.sky_horizon, mix(p.bg, p.sky_horizon, 0.16)),
        Backdrop::Sky => {
            let top = mix(Color32::from_rgb(52, 98, 176), p.sky_top, 0.18);
            let low = mix(Color32::from_rgb(196, 214, 236), p.sky_horizon, 0.18);
            sky_bands(painter, rect, horizon, top, low, mix(Color32::from_rgb(92, 96, 104), p.bg, 0.3))
        }
        Backdrop::StudioDark => {
            let top = mix(p.bg, Color32::WHITE, 0.07);
            let middle = p.panel;
            let bottom = mix(p.bg, Color32::BLACK, 0.45);
            sweep(painter, rect, &[(0.0, top), (0.55, middle), (1.0, bottom)]);
        }
        Backdrop::StudioLight => {
            let top = mix(Color32::from_rgb(240, 240, 240), p.text, 0.2);
            let middle = mix(Color32::from_rgb(220, 220, 220), p.text, 0.2);
            let bottom = Color32::from_rgb(176, 176, 178);
            sweep(painter, rect, &[(0.0, top), (0.6, middle), (1.0, bottom)]);
        }
    }
}

/// A vertical gradient through `stops` (a share of the height, a
/// colour) over `rect`.
fn sweep(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, Color32)]) {
    let stops: Vec<(f32, Color32)> = stops.iter().map(|&(t, c)| (rect.top() + t * rect.height(), c)).collect();
    bands(painter, rect, &stops);
}

/// A sky from `top` high up through `horizon` at the horizon's line to
/// `ground` below it.
fn sky_bands(painter: &egui::Painter, rect: egui::Rect, horizon: f32, top: Color32, low: Color32, ground: Color32) {
    let high = horizon - rect.height() * 0.9;
    let stops = [
        (high, top),
        (horizon - rect.height() * 0.18, mix(top, low, 0.55)),
        (horizon, low),
        (horizon + rect.height() * 0.05, mix(low, ground, 0.7)),
        (horizon + rect.height() * 0.6, ground),
    ];
    bands(painter, rect, &stops);
}

/// Bands of colour between stops at heights on the screen (in order),
/// as one mesh; above the first and below the last the end colours.
fn bands(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, Color32)]) {
    let mut mesh = egui::Mesh::default();
    let colour_at = |y: f32| {
        if y <= stops[0].0 {
            return stops[0].1;
        }
        for w in stops.windows(2) {
            if y <= w[1].0 {
                return mix(w[0].1, w[1].1, (y - w[0].0) / (w[1].0 - w[0].0).max(1e-3));
            }
        }
        stops[stops.len() - 1].1
    };
    let mut ys: Vec<f32> = stops.iter().map(|s| s.0).filter(|y| *y > rect.top() && *y < rect.bottom()).collect();
    ys.insert(0, rect.top());
    ys.push(rect.bottom());
    for (n, &y) in ys.iter().enumerate() {
        let c = colour_at(y);
        mesh.colored_vertex(egui::pos2(rect.left(), y), c);
        mesh.colored_vertex(egui::pos2(rect.right(), y), c);
        if n > 0 {
            let i = (n as u32) * 2;
            mesh.add_triangle(i - 2, i - 1, i + 1);
            mesh.add_triangle(i - 2, i + 1, i);
        }
    }
    painter.add(mesh);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_faces_go_before_eguis_own() {
        let default = egui::FontDefinitions::default();
        let fonts = fonts();
        let body = &fonts.families[&FontFamily::Proportional];
        assert_eq!(body[0], "noto");
        assert_eq!(&body[1..], &default.families[&FontFamily::Proportional][..]);
        assert_eq!(&fonts.families[&medium()][..2], ["noto-medium", "noto"]);
        assert_eq!(fonts.families[&FontFamily::Monospace][0], "noto-mono");
        // Each is a TrueType font.
        for face in [BODY_FACE, MEDIUM_FACE, MONO_FACE] {
            assert_eq!(&face[..4], &[0, 1, 0, 0]);
        }
    }

    /// The relative luminance of an sRGB colour (WCAG).
    fn luminance(c: Color32) -> f32 {
        let channel = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_is_a_quiet_ramp_with_one_readable_accent() {
        for p in THEMES {
            // Surfaces are near-neutral: a tint, never a colour of its own.
            for surface in [p.bg, p.panel, p.raised, p.popup, p.sky_top, p.sky_horizon] {
                let [r, g, b, _] = surface.to_array();
                let spread = r.max(g).max(b) - r.min(g).min(b);
                assert!(spread <= 20, "{}: a surface reads as a colour: {surface:?}", p.name);
            }
            // Each step lifts from the one under it.
            assert!(luminance(p.bg) < luminance(p.panel) && luminance(p.panel) < luminance(p.raised), "{}", p.name);
            // Hairlines are the text at 6 to 10%.
            let share = f32::from(p.line.a()) / 255.0;
            let [r, g, b, _] = p.text.to_array();
            assert!((0.06..=0.10).contains(&share) && p.line == Color32::from_rgba_unmultiplied(r, g, b, p.line.a()), "{}", p.name);
            // The three text roles read on the panel; text on the accent too.
            assert!(contrast(p.text, p.panel) > 12.0, "{}", p.name);
            assert!(contrast(p.muted, p.panel) > 7.0, "{}", p.name);
            assert!(contrast(p.dim, p.panel) >= 4.5, "{}", p.name);
            assert!(contrast(p.on_gradient, p.accent) >= 4.5, "{}", p.name);
        }
    }

    #[test]
    fn the_style_takes_the_palettes_ramp_and_accent() {
        let mut s = egui::Style::default();
        style(&mut s, &SUNSET);
        assert!(s.visuals.dark_mode);
        assert_eq!(s.visuals.panel_fill, SUNSET.bg);
        assert_eq!(s.visuals.hyperlink_color, SUNSET.accent);
        // Held or focused: the accent's hairline; under the pointer, a step.
        assert_eq!(s.visuals.widgets.active.bg_stroke.color, SUNSET.accent);
        assert_eq!(s.visuals.widgets.hovered.bg_stroke.color, SUNSET.line_strong);
        assert_eq!(s.visuals.widgets.inactive.corner_radius, CornerRadius::same(RADIUS_CONTROL));
        assert_eq!(s.text_styles[&TextStyle::Heading].family, medium());
        // The gradient's stops, for content.
        assert_eq!(SUNSET.gradient(0.0), SUNSET.accent);
        assert_eq!(SUNSET.gradient(0.6), SUNSET.accent_2);
        assert_eq!(SUNSET.gradient(1.0), SUNSET.accent_3);
        assert_eq!(faded(Color32::from_rgb(10, 20, 30), 0.5).a(), 127);
        assert_eq!(mix(Color32::BLACK, Color32::WHITE, 0.5), Color32::from_rgb(128, 128, 128));
    }
}
