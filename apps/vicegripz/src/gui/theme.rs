//! The window's look, after a "Miami sunset" page: a deep purple ground,
//! translucent panels with pink hairlines, a pink-orange-gold gradient
//! for what is chosen and for the main actions, Noto Sans (read from
//! the system at run time; egui's own font otherwise). Three palettes of
//! one structure: Sunset (the default), Neon Night and Ocean Dusk.
//!
//! [`apply`] sets egui's style from the palette; the helpers draw what
//! the views share (a section's title, a caption, tabs, gradient
//! buttons and badges, a status pill, frames) and [`palette`] gives the
//! colours to whatever paints by hand (the map, the overlays, the sky).

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle};

/// The colours of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub name: &'static str,
    /// The page's ground, the panels on it (their translucent fill laid
    /// over the ground), pop-ups.
    pub bg: Color32,
    pub panel: Color32,
    pub popup: Color32,
    /// Hairlines, and the stronger ones of ghost buttons.
    pub line: Color32,
    pub line_strong: Color32,
    /// The gradient's three stops (at 0, 60% and 100%) and the cool
    /// colour of links.
    pub accent: Color32,
    pub accent_2: Color32,
    pub accent_3: Color32,
    pub cool: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub dim: Color32,
    /// Text drawn on the gradient.
    pub on_gradient: Color32,
    /// The sky of a 3D view: high up, and at the horizon.
    pub sky_top: Color32,
    pub sky_horizon: Color32,
}

/// Sunset: the page's own values.
pub const SUNSET: Palette = Palette {
    name: "Sunset",
    bg: Color32::from_rgb(0x14, 0x06, 0x2a),
    // rgba(28, 8, 44, .72) over the ground.
    panel: Color32::from_rgb(26, 7, 43),
    popup: Color32::from_rgb(0x1d, 0x08, 0x30),
    line: Color32::from_rgba_unmultiplied_const(255, 140, 200, 51),
    line_strong: Color32::from_rgba_unmultiplied_const(255, 140, 200, 102),
    accent: Color32::from_rgb(0xff, 0x2d, 0x95),
    accent_2: Color32::from_rgb(0xff, 0x8a, 0x3d),
    accent_3: Color32::from_rgb(0xff, 0xd3, 0x6e),
    cool: Color32::from_rgb(0x2d, 0xe2, 0xe6),
    text: Color32::from_rgb(0xff, 0xf4, 0xf9),
    muted: Color32::from_rgb(0xd9, 0xb6, 0xd0),
    dim: Color32::from_rgb(0xa9, 0x8a, 0xb0),
    on_gradient: Color32::from_rgb(0x2a, 0x06, 0x36),
    sky_top: Color32::from_rgb(30, 9, 58),
    sky_horizon: Color32::from_rgb(206, 104, 118),
};

/// Neon Night: the same structure, cyan first.
pub const NEON_NIGHT: Palette = Palette {
    name: "Neon Night",
    bg: Color32::from_rgb(0x07, 0x0a, 0x1e),
    panel: Color32::from_rgb(11, 15, 38),
    popup: Color32::from_rgb(15, 19, 46),
    line: Color32::from_rgba_unmultiplied_const(120, 200, 255, 51),
    line_strong: Color32::from_rgba_unmultiplied_const(120, 200, 255, 102),
    accent: Color32::from_rgb(0x2d, 0xe2, 0xe6),
    accent_2: Color32::from_rgb(0x7b, 0x5c, 0xff),
    accent_3: Color32::from_rgb(0xff, 0x4f, 0xd8),
    cool: Color32::from_rgb(0xff, 0x4f, 0xd8),
    text: Color32::from_rgb(0xf2, 0xfb, 0xff),
    muted: Color32::from_rgb(0xa8, 0xc4, 0xdc),
    dim: Color32::from_rgb(0x7f, 0x93, 0xb5),
    on_gradient: Color32::from_rgb(0x04, 0x10, 0x1c),
    sky_top: Color32::from_rgb(6, 10, 34),
    sky_horizon: Color32::from_rgb(58, 70, 150),
};

/// Ocean Dusk: teal and blue.
pub const OCEAN_DUSK: Palette = Palette {
    name: "Ocean Dusk",
    bg: Color32::from_rgb(0x06, 0x18, 0x24),
    panel: Color32::from_rgb(9, 30, 44),
    popup: Color32::from_rgb(11, 36, 52),
    line: Color32::from_rgba_unmultiplied_const(120, 220, 230, 51),
    line_strong: Color32::from_rgba_unmultiplied_const(120, 220, 230, 102),
    accent: Color32::from_rgb(0x1f, 0xc8, 0xb4),
    accent_2: Color32::from_rgb(0x3a, 0x96, 0xff),
    accent_3: Color32::from_rgb(0x9a, 0xe6, 0xf8),
    cool: Color32::from_rgb(0xff, 0xb8, 0x6b),
    text: Color32::from_rgb(0xee, 0xfc, 0xff),
    muted: Color32::from_rgb(0xa9, 0xcf, 0xd8),
    dim: Color32::from_rgb(0x7f, 0xa3, 0xb0),
    on_gradient: Color32::from_rgb(0x03, 0x1c, 0x26),
    sky_top: Color32::from_rgb(8, 30, 48),
    sky_horizon: Color32::from_rgb(70, 140, 160),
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

    /// The gradient at `t` from 0 to 1 (its middle stop at 60%).
    pub fn gradient(&self, t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        if t < 0.6 { mix(self.accent, self.accent_2, t / 0.6) } else { mix(self.accent_2, self.accent_3, (t - 0.6) / 0.4) }
    }

    /// Ghost buttons: a faint white over the panel; under the pointer
    /// the accent at a sixth.
    fn ghost(&self) -> Color32 {
        mix(self.panel, Color32::WHITE, 0.06)
    }

    fn ghost_hover(&self) -> Color32 {
        mix(self.panel, self.accent, 0.16)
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
const SMALL: f32 = 11.5;
const BODY: f32 = 13.5;
const MONO: f32 = 12.5;
const HEADING: f32 = 20.0;

/// The heavy face of buttons and labels that stand out, the medium face
/// of tabs, and the heavy italic of titles.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

pub fn title() -> FontFamily {
    FontFamily::Name("title".into())
}

/// Sets the fonts and the theme numbered `n` in [`THEMES`].
pub fn apply(ctx: &egui::Context, n: usize) {
    ctx.set_fonts(fonts(&|path| std::fs::read(path).ok()));
    set(ctx, n);
}

/// Changes the theme.
pub fn set(ctx: &egui::Context, n: usize) {
    CURRENT.store(n.min(THEMES.len() - 1) as u8, Ordering::Relaxed);
    ctx.set_theme(egui::Theme::Dark);
    let p = *palette();
    ctx.all_styles_mut(|s| style(s, &p));
}

/// The faces, read from the system's fonts at run time (none is
/// shipped): Noto Sans in four weights, DejaVu Sans Mono; DejaVu Sans
/// behind them for signs Noto lacks.
const BODY_FACE: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const MEDIUM_FACE: &str = "/usr/share/fonts/noto/NotoSans-Medium.ttf";
const BOLD_FACES: [&str; 2] = ["/usr/share/fonts/noto/NotoSans-Bold.ttf", "/usr/share/fonts/noto/NotoSans-Black.ttf"];
const TITLE_FACES: [&str; 3] = [
    "/usr/share/fonts/noto/NotoSans-BlackItalic.ttf",
    "/usr/share/fonts/noto/NotoSans-BoldItalic.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
];
const MONO_FACE: &str = "/usr/share/fonts/TTF/DejaVuSansMono.ttf";
const SIGNS_FACE: &str = "/usr/share/fonts/TTF/DejaVuSans.ttf";
/// The system's symbol faces behind those, for the window's glyphs.
const SYMBOL_FACES: [&str; 2] = ["/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf", "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf"];

/// egui's fonts with the system's faces put before them (egui's stay
/// behind as the fallback). `read` reads a font file, `None` where
/// there is none; a family whose face is missing takes the body's.
pub fn fonts(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let mut first = |faces: &[&str], name: &str| -> Option<String> {
        let bytes = faces.iter().find_map(|f| read(f))?;
        fonts.font_data.insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        Some(name.to_owned())
    };
    let body = first(&[BODY_FACE], "noto");
    let medium_face = first(&[MEDIUM_FACE], "noto-medium");
    let bold_face = first(&BOLD_FACES, "noto-bold");
    let title_face = first(&TITLE_FACES, "noto-title");
    let mono = first(&[MONO_FACE], "dejavu-mono");
    let mut signs: Vec<String> = first(&[SIGNS_FACE], "dejavu").into_iter().collect();
    signs.extend(first(&SYMBOL_FACES[..1], "noto-symbols-2"));
    signs.extend(first(&SYMBOL_FACES[1..], "noto-symbols"));
    let proportional = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let monospace = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let list = |faces: &[&Option<String>], rest: &[String]| -> Vec<String> {
        let mut out: Vec<String> = faces.iter().filter_map(|f| (*f).clone()).collect();
        out.extend(signs.iter().cloned());
        out.extend(rest.iter().cloned());
        out
    };
    fonts.families.insert(medium(), list(&[&medium_face, &body], &proportional));
    fonts.families.insert(bold(), list(&[&bold_face, &body], &proportional));
    fonts.families.insert(title(), list(&[&title_face, &bold_face, &body], &proportional));
    fonts.families.insert(FontFamily::Monospace, list(&[&mono], &monospace));
    fonts.families.insert(FontFamily::Proportional, list(&[&body], &proportional));
    fonts
}

/// The style of a palette: sizes, spacing, rounding, every widget.
pub fn style(style: &mut egui::Style, p: &Palette) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(SMALL)),
        (TextStyle::Body, FontId::proportional(BODY)),
        (TextStyle::Button, FontId::new(BODY, bold())),
        (TextStyle::Monospace, FontId::monospace(MONO)),
        (TextStyle::Heading, FontId::new(HEADING, title())),
    ]
    .into();
    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(8.0, 6.0);
    spacing.button_padding = egui::vec2(12.0, 4.0);
    spacing.interact_size = egui::vec2(36.0, 24.0);
    spacing.window_margin = Margin::same(14);
    spacing.menu_margin = Margin::same(8);
    spacing.indent = 16.0;
    spacing.slider_width = 140.0;
    spacing.icon_width = 15.0;
    spacing.icon_width_inner = 9.0;
    spacing.icon_spacing = 6.0;
    spacing.scroll.bar_width = 8.0;
    spacing.scroll.floating = true;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.override_text_color = None;
    v.weak_text_color = Some(p.dim);
    v.hyperlink_color = p.cool;
    v.faint_bg_color = mix(p.panel, p.accent, 0.04);
    v.extreme_bg_color = mix(p.bg, Color32::BLACK, 0.3);
    v.text_edit_bg_color = Some(mix(p.bg, Color32::BLACK, 0.3));
    v.code.bg_color = mix(p.bg, Color32::BLACK, 0.3);
    v.warn_fg_color = p.accent_2;
    v.error_fg_color = p.accent;
    v.panel_fill = p.bg;
    v.window_fill = p.popup;
    v.window_stroke = Stroke::new(1.0, p.line_strong);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = egui::Shadow { offset: [0, 14], blur: 50, spread: 0, color: Color32::from_rgba_unmultiplied(10, 0, 25, 102) };
    v.popup_shadow = egui::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_rgba_unmultiplied(10, 0, 25, 110) };
    v.selection.bg_fill = mix(p.panel, p.accent, 0.32);
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    v.grid.striped = true;
    v.table.striped = true;
    v.slider_trailing_fill = true;
    v.indent_has_left_vline = true;
    v.collapsing_header_frame = false;

    let rounding = CornerRadius::same(11);
    let w = &mut v.widgets;
    // Labels, separators (the hairline), frames of what does not react.
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = rounding;
    // Ghost buttons and fields: at rest, under the pointer (the accent's
    // border, a pink wash), held, open.
    let states = [
        (&mut w.inactive, p.ghost(), Stroke::new(1.0, p.line_strong), p.text),
        (&mut w.hovered, p.ghost_hover(), Stroke::new(1.0, p.accent), Color32::WHITE),
        (&mut w.active, mix(p.panel, p.accent, 0.28), Stroke::new(1.5, p.accent), Color32::WHITE),
        (&mut w.open, p.ghost_hover(), Stroke::new(1.0, p.line_strong), p.text),
    ];
    for (state, fill, stroke, text) in states {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = stroke;
        state.fg_stroke = Stroke::new(1.5, text);
        state.corner_radius = rounding;
        state.expansion = 0.0;
    }
    // A checkbox's box and a slider's rail at rest: darker than a button.
    w.inactive.bg_fill = mix(p.bg, Color32::BLACK, 0.3);
}

/// A soft glow about `rect`: rings of the colour fading out.
pub fn glow(painter: &egui::Painter, rect: egui::Rect, radius: f32, colour: Color32, strength: f32) {
    for n in 1..=6 {
        let grow = n as f32 * 2.0;
        let alpha = strength * (1.0 - n as f32 / 7.0) * 0.35;
        painter.rect_filled(rect.expand(grow), radius + grow, faded(colour, alpha));
    }
}

/// Fills `rect` with the gradient from left to right, its corners
/// rounded by `radius` (as a mesh with colours at its vertices).
pub fn gradient_rect(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    let p = palette();
    let radius = radius.min(rect.height() * 0.5).min(rect.width() * 0.5);
    // The outline: a rounded rectangle's points, each coloured by where
    // it lies across.
    let mut outline = Vec::new();
    let corners = [
        (egui::pos2(rect.right() - radius, rect.top() + radius), -90.0f32),
        (egui::pos2(rect.right() - radius, rect.bottom() - radius), 0.0),
        (egui::pos2(rect.left() + radius, rect.bottom() - radius), 90.0),
        (egui::pos2(rect.left() + radius, rect.top() + radius), 180.0),
    ];
    for (centre, start) in corners {
        for step in 0..=6 {
            let angle = (start + step as f32 * 15.0).to_radians();
            outline.push(centre + egui::vec2(angle.cos(), angle.sin()) * radius);
        }
    }
    let mut mesh = egui::Mesh::default();
    let colour = |at: egui::Pos2| p.gradient((at.x - rect.left()) / rect.width().max(1.0));
    mesh.colored_vertex(rect.center(), colour(rect.center()));
    for &at in &outline {
        mesh.colored_vertex(at, colour(at));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(mesh);
}

/// A primary button: the gradient, dark heavy text, a pink glow
/// (brighter under the pointer).
pub fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(BODY, bold()), p.on_gradient);
    let size = galley.size() + egui::vec2(32.0, 10.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size.x, size.y.max(26.0)), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let strength = if response.hovered() { 1.0 } else { 0.55 };
        glow(painter, rect.translate(egui::vec2(0.0, 3.0)), 11.0, p.accent, strength);
        gradient_rect(painter, rect, 11.0);
        if response.hovered() {
            painter.rect_filled(rect, 11.0, Color32::from_white_alpha(20));
        }
        painter.galley(rect.center() - galley.size() * 0.5, galley, p.on_gradient);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A badge: a pill of the gradient with small heavy upper-case text.
pub fn badge(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_uppercase(), FontId::new(10.5, bold()), p.on_gradient);
    let (rect, response) = ui.allocate_exact_size(galley.size() + egui::vec2(16.0, 6.0), egui::Sense::hover());
    gradient_rect(ui.painter(), rect, rect.height() * 0.5);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, p.on_gradient);
    response
}

/// A status pill: a glowing dot of the second accent and upper-case
/// spaced text.
pub fn status_pill(ui: &mut egui::Ui, text: &str, busy: bool) -> egui::Response {
    let p = palette();
    let job = spaced(&text.to_uppercase(), FontId::new(11.0, bold()), p.muted, 1.3);
    let galley = ui.painter().layout_job(job);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(galley.size().x + 36.0, 22.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, 11.0, faded(p.panel, 0.9), Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
    let dot = egui::pos2(rect.left() + 13.0, rect.center().y);
    let colour = if busy { p.accent_2 } else { p.cool };
    for n in (1..=4).rev() {
        painter.circle_filled(dot, 4.0 + n as f32 * 1.6, faded(colour, 0.12));
    }
    painter.circle_filled(dot, 4.0, colour);
    painter.galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y * 0.5), galley, p.muted);
    response
}

/// Text with extra space between its letters.
fn spaced(text: &str, font: FontId, colour: Color32, spacing: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, egui::TextFormat { font_id: font, color: colour, extra_letter_spacing: spacing, ..Default::default() });
    job
}

/// A section's title: small, upper case, spaced, in the third accent,
/// after a star in the first.
pub fn section(ui: &mut egui::Ui, text: &str) {
    let p = palette();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("✦").color(p.accent).size(13.0));
        ui.label(spaced(&text.to_uppercase(), FontId::new(13.0, bold()), p.accent_3, 2.4));
    });
    ui.add_space(2.0);
}

/// An eyebrow above a group of rows: small, heavy, upper case, widely
/// spaced, in the second accent.
pub fn caption(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    ui.add_space(2.0);
    ui.label(spaced(&text.to_uppercase(), FontId::new(11.0, bold()), p.accent_2, 3.4))
}

/// A title: heavy italic with a pink glow behind.
pub fn heading(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let p = palette();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(HEADING, title()), p.text);
    let (rect, response) = ui.allocate_exact_size(galley.size() + egui::vec2(4.0, 4.0), egui::Sense::hover());
    let at = rect.min + egui::vec2(2.0, 2.0);
    let painter = ui.painter();
    let shadow = painter.layout_no_wrap(text.to_owned(), FontId::new(HEADING, title()), faded(p.accent, 0.12));
    for (dx, dy) in [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0), (-1.5, -1.5), (1.5, 1.5), (-1.5, 1.5), (1.5, -1.5)] {
        painter.galley(at + egui::vec2(dx, dy), shadow.clone(), faded(p.accent, 0.12));
    }
    painter.galley(at, galley, p.text);
    response
}

/// The tab bar across the top of a view: a dark vertical gradient and a
/// hairline under it. Paint it behind what a panel holds.
pub fn bar_background(painter: &egui::Painter, rect: egui::Rect) {
    let p = palette();
    let top = faded(p.bg, 0.85);
    let bottom = faded(mix(p.bg, p.accent, 0.05), 0.55);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
}

/// The frame of a top bar (its gradient is painted by [`bar_background`]).
pub fn bar_frame() -> egui::Frame {
    egui::Frame::new().fill(palette().bg).inner_margin(Margin::symmetric(14, 6))
}

/// The frame of the side panels.
pub fn side_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(14, 10)).stroke(Stroke::new(1.0, p.line))
}

/// The frame of the status line.
pub fn status_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(mix(p.bg, Color32::BLACK, 0.25)).inner_margin(Margin::symmetric(12, 5)).stroke(Stroke::new(1.0, p.line))
}

/// The frame of the middle.
pub fn central_frame() -> egui::Frame {
    egui::Frame::new().fill(palette().bg).inner_margin(Margin::same(10))
}

/// A small chevron button that folds or unfolds a side panel.
pub fn chevron(ui: &mut egui::Ui, text: &str, tip: &str) -> bool {
    let p = palette();
    let button = egui::Button::new(egui::RichText::new(text).color(p.accent).size(13.0)).corner_radius(8).min_size(egui::vec2(22.0, 22.0));
    ui.add(button).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// What a folded side panel shows in its narrow strip: the chevron that
/// unfolds it, and its name written along the strip (`label`, upward).
/// Whether the chevron, or the strip, was clicked.
pub fn folded_strip(ui: &mut egui::Ui, chevron_text: &str, label: &str, tip: &str) -> bool {
    let p = palette();
    let rect = ui.max_rect();
    let strip = ui.interact(rect, ui.scope_id().with("folded-strip"), egui::Sense::click());
    let mut open = strip.clicked();
    ui.vertical_centered(|ui| {
        open |= chevron(ui, chevron_text, tip);
    });
    if strip.hovered() {
        ui.painter().rect_filled(rect, 0.0, faded(p.accent, 0.08));
    }
    let job = spaced(&label.to_uppercase(), FontId::new(11.0, bold()), p.muted, 2.0);
    let galley = ui.painter().layout_job(job);
    let at = egui::pos2(rect.center().x - galley.size().y * 0.5, rect.top() + 44.0 + galley.size().x);
    ui.painter().add(egui::epaint::TextShape::new(at, galley, p.muted).with_angle(-std::f32::consts::FRAC_PI_2));
    open
}

/// The frame of a folded side panel's strip.
pub fn strip_frame() -> egui::Frame {
    let p = palette();
    egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(3, 8)).stroke(Stroke::new(1.0, p.line))
}

/// A translucent card drawn over a view (the map's readouts, the
/// compass, the minimap's frame).
pub fn overlay_fill() -> Color32 {
    faded(palette().panel, 0.82)
}

/// What is painted behind a 3D view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    /// The theme's dusk, from high up to the horizon.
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
            let middle = mix(p.panel, p.accent, 0.06);
            let bottom = mix(p.bg, Color32::BLACK, 0.45);
            sweep(painter, rect, &[(0.0, top), (0.55, middle), (1.0, bottom)]);
        }
        Backdrop::StudioLight => {
            let top = mix(Color32::from_rgb(242, 238, 244), p.accent_3, 0.04);
            let middle = mix(Color32::from_rgb(222, 216, 226), p.accent, 0.03);
            let bottom = Color32::from_rgb(178, 172, 184);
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
    fn system_faces_go_before_eguis_own_and_none_leaves_them_alone() {
        let default = egui::FontDefinitions::default();
        let none = fonts(&|_| None);
        assert_eq!(none.families[&FontFamily::Proportional], default.families[&FontFamily::Proportional]);
        assert_eq!(none.families[&title()], default.families[&FontFamily::Proportional]);
        // Made-up files for the body and the bold face only.
        let some = fonts(&|path| (path == BODY_FACE || path == BOLD_FACES[1]).then(|| vec![1, 2, 3]));
        let body = &some.families[&FontFamily::Proportional];
        assert_eq!(body[0], "noto");
        assert_eq!(&body[1..], &default.families[&FontFamily::Proportional][..]);
        assert_eq!(some.families[&bold()][0], "noto-bold");
        assert_eq!(some.families[&title()][0], "noto-bold");
        assert_eq!(some.families[&medium()][0], "noto");
        assert_eq!(some.families[&FontFamily::Monospace], default.families[&FontFamily::Monospace]);
    }

    #[test]
    fn the_sunset_style_has_the_pages_colours() {
        let mut s = egui::Style::default();
        style(&mut s, &SUNSET);
        assert!(s.visuals.dark_mode);
        assert_eq!(s.visuals.panel_fill, Color32::from_rgb(0x14, 0x06, 0x2a));
        assert_eq!(s.visuals.hyperlink_color, Color32::from_rgb(0x2d, 0xe2, 0xe6));
        assert_eq!(s.visuals.widgets.hovered.bg_stroke.color, SUNSET.accent);
        assert_eq!(s.text_styles[&TextStyle::Heading].family, title());
        // The gradient's stops.
        assert_eq!(SUNSET.gradient(0.0), SUNSET.accent);
        assert_eq!(SUNSET.gradient(0.6), SUNSET.accent_2);
        assert_eq!(SUNSET.gradient(1.0), SUNSET.accent_3);
        assert_eq!(faded(Color32::from_rgb(10, 20, 30), 0.5).a(), 127);
        assert_eq!(mix(Color32::BLACK, Color32::WHITE, 0.5), Color32::from_rgb(128, 128, 128));
    }
}
