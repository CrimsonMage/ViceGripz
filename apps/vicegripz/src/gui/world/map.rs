//! The map seen from above: the World view's Map, which zooms from the
//! whole world down to the street (the wheel about the pointer, a drag
//! to move, a double-click to zoom in, Fit), drawn from tiles at the
//! scale shown (`tiles.rs`); and over the 3D view the minimap about the
//! eye and the compass along the top.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke};

use super::tiles::{Grid, Key, Tiles};
use super::{Mode, WorldView, ground};
use crate::gui::theme;

/// The world seen from above onto the screen: the place at the middle,
/// metres a point stands for, and a turn (radians, counter-clockwise:
/// the heading looked in, for a map that turns with the view).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub centre: [f32; 2],
    pub per_point: f32,
    pub angle: f32,
}

impl Plane {
    /// Where the world's `p` appears, `origin` being the middle.
    pub fn to_screen(self, origin: Pos2, p: [f32; 2]) -> Pos2 {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        let (sin, cos) = self.angle.sin_cos();
        let (rx, ry) = (dx * cos - dy * sin, dx * sin + dy * cos);
        origin + egui::vec2(rx, -ry) / self.per_point
    }

    /// The world's place under the screen's `s`.
    pub fn to_world(self, origin: Pos2, s: Pos2) -> [f32; 2] {
        let (rx, ry) = ((s.x - origin.x) * self.per_point, -(s.y - origin.y) * self.per_point);
        let (sin, cos) = self.angle.sin_cos();
        [self.centre[0] + rx * cos + ry * sin, self.centre[1] - rx * sin + ry * cos]
    }

    /// Zooms by `factor` (under 1 nearer) keeping the place under `at`
    /// where it is.
    pub fn zoom_about(&mut self, origin: Pos2, at: Pos2, factor: f32, range: (f32, f32)) {
        let held = self.to_world(origin, at);
        self.per_point = (self.per_point * factor).clamp(range.0, range.1);
        let moved = self.to_world(origin, at);
        self.centre = [self.centre[0] + held[0] - moved[0], self.centre[1] + held[1] - moved[1]];
    }

    /// The box of the world `rect` shows (turned: the box about it).
    pub fn world_box(&self, rect: Rect) -> ([f32; 2], [f32; 2]) {
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].map(|c| self.to_world(rect.center(), c));
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for c in corners {
            for a in 0..2 {
                low[a] = low[a].min(c[a]);
                high[a] = high[a].max(c[a]);
            }
        }
        (low, high)
    }
}

/// The Map's own state: where it looks, a zoom under way, whether it
/// was fitted to the world yet.
pub struct MapView {
    pub plane: Plane,
    goal: Option<Plane>,
    fitted: bool,
    rect: Option<Rect>,
}

impl Default for MapView {
    fn default() -> MapView {
        MapView { plane: Plane { centre: [0.0; 2], per_point: 10.0, angle: 0.0 }, goal: None, fitted: false, rect: None }
    }
}

impl MapView {
    /// The pointer on the Map: the wheel and a pinch zoom about it, a
    /// drag moves, a double-click zooms in; a zoom under way eases
    /// toward its goal.
    fn input(&mut self, ui: &egui::Ui, response: &egui::Response, origin: Pos2, range: (f32, f32)) {
        let view = self;
        // The pointer: wheel and pinch zoom about it, a drag moves, a
        // double-click zooms in twice as near.
        if response.hovered() {
            let (scroll, pinch, pointer) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            if let Some(at) = pointer
                && (scroll != 0.0 || pinch != 1.0)
            {
                view.goal = None;
                view.plane.zoom_about(origin, at, (-scroll * 0.0025).exp() / pinch, range);
            }
        }
        if response.dragged() {
            view.goal = None;
            let d = response.drag_delta();
            let moved = view.plane.to_world(origin, origin - d);
            view.plane.centre = moved;
        }
        if response.double_clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            let mut goal = view.goal.unwrap_or(view.plane);
            goal.zoom_about(origin, at, 0.4, range);
            view.goal = Some(goal);
        }
        // A zoom under way eases toward its goal.
        if let Some(goal) = view.goal {
            let t = 1.0 - (-ui.input(|i| i.stable_dt).min(0.1) * 12.0).exp();
            let p = &mut view.plane;
            p.per_point = (p.per_point.ln() + (goal.per_point.ln() - p.per_point.ln()) * t).exp();
            for a in 0..2 {
                p.centre[a] += (goal.centre[a] - p.centre[a]) * t;
            }
            let close = (p.per_point / goal.per_point - 1.0).abs() < 0.002 && (p.centre[0] - goal.centre[0]).hypot(p.centre[1] - goal.centre[1]) < p.per_point * 0.5;
            if close {
                *p = goal;
                view.goal = None;
            }
            ui.ctx().request_repaint();
        }
    }
}

/// Metres a point at the nearest.
const NEAREST: f32 = 0.03;

/// The minimap's state: shown, north up or turned with the view, its
/// side in points and the metres it spans.
pub struct Minimap {
    pub shown: bool,
    pub rotate: bool,
    pub size: f32,
    pub span: f32,
}

impl Default for Minimap {
    fn default() -> Minimap {
        Minimap { shown: true, rotate: false, size: 230.0, span: 700.0 }
    }
}

/// Tiles drawn at once at most; past it a coarser level is drawn.
const MOST_TILES: usize = 96;

/// Draws the tiles that cover `rect` for `plane`, clipped to it.
fn draw_tiles(painter: &egui::Painter, tiles: &mut Tiles, grid: &Grid, plane: &Plane, rect: Rect, pixels_per_point: f32) {
    let (low, high) = plane.world_box(rect);
    let mut z = grid.level(plane.per_point / pixels_per_point);
    let (mut columns, mut rows) = grid.covering(z, low, high);
    while z > 0 && columns.clone().count() * rows.clone().count() > MOST_TILES {
        z -= 1;
        (columns, rows) = grid.covering(z, low, high);
    }
    let origin = rect.center();
    let middle = plane.centre;
    // The whole world underneath, so nothing is ever blank.
    let mut quads: Vec<(Key, f32)> = vec![(Key { z: 0, x: 0, y: 0 }, -1.0)];
    for x in columns {
        for y in rows.clone() {
            let key = Key { z, x, y };
            let [w, n, e, s] = grid.bounds(key);
            let near = ((w + e) * 0.5 - middle[0]).hypot((n + s) * 0.5 - middle[1]);
            quads.push((key, near));
        }
    }
    let mut meshes: Vec<egui::Mesh> = Vec::new();
    for (key, near) in quads {
        let Some(piece) = tiles.get(key, near) else {
            continue;
        };
        let [w, n, e, s] = grid.bounds(key);
        let corners = [[w, n], [e, n], [e, s], [w, s]].map(|c| plane.to_screen(origin, c));
        let uv = piece.uv;
        let uvs = [uv.left_top(), uv.right_top(), uv.right_bottom(), uv.left_bottom()];
        let mesh = match meshes.iter_mut().find(|m| m.texture_id == piece.texture) {
            Some(mesh) => mesh,
            None => {
                meshes.push(egui::Mesh::with_texture(piece.texture));
                meshes.last_mut().expect("just pushed")
            }
        };
        let first = mesh.vertices.len() as u32;
        for (pos, uv) in corners.into_iter().zip(uvs) {
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: Color32::WHITE });
        }
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first, first + 2, first + 3);
    }
    // The coarsest first, so the finer cover it.
    for mesh in meshes {
        painter.add(mesh);
    }
}

/// The eye as an arrow of the gradient with its view cone, at `at`,
/// pointing along `direction` (on the screen), the cone `half` radians
/// to each side and `reach` points long.
fn eye_marker(painter: &egui::Painter, at: Pos2, direction: egui::Vec2, half: f32, reach: f32) {
    let p = theme::palette();
    let turn = |v: egui::Vec2, a: f32| {
        let (sin, cos) = a.sin_cos();
        egui::vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
    };
    let mut cone = vec![at];
    for n in 0..=12 {
        cone.push(at + turn(direction, -half + 2.0 * half * n as f32 / 12.0) * reach);
    }
    painter.add(egui::Shape::convex_polygon(cone.clone(), theme::faded(p.accent_3, 0.16), Stroke::NONE));
    painter.line_segment([at, cone[1]], Stroke::new(1.0, theme::faded(p.accent_3, 0.7)));
    painter.line_segment([at, cone[13]], Stroke::new(1.0, theme::faded(p.accent_3, 0.7)));
    // The arrow: a dart of the gradient, its tip ahead.
    let side = egui::vec2(-direction.y, direction.x);
    let tip = at + direction * 11.0;
    let left = at - direction * 7.0 + side * 7.0;
    let right = at - direction * 7.0 - side * 7.0;
    let notch = at - direction * 3.0;
    painter.circle_filled(at, 12.0, theme::faded(p.accent, 0.22));
    let mut mesh = egui::Mesh::default();
    for (pos, colour) in [(tip, p.accent_3), (left, p.accent), (notch, p.accent_2), (right, p.accent)] {
        mesh.colored_vertex(pos, colour);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    painter.add(egui::Shape::closed_line(vec![tip, left, notch, right], Stroke::new(1.0, p.on_gradient)));
}

/// A length for a scale bar of about `wanted` metres: 1, 2 or 5 times a
/// power of ten.
pub fn nice_length(wanted: f32) -> f32 {
    let power = 10f32.powf(wanted.max(1e-3).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * power).rfind(|&l| l <= wanted).unwrap_or(power)
}

fn length_text(metres: f32) -> String {
    if metres >= 1000.0 { format!("{} km", metres / 1000.0) } else if metres >= 1.0 { format!("{metres} m") } else { format!("{} cm", (metres * 100.0).round()) }
}

/// The compass's name of a heading in degrees.
pub fn heading_name(degrees: f32) -> &'static str {
    const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    NAMES[((degrees.rem_euclid(360.0) + 22.5) / 45.0) as usize % 8]
}

/// Text on an overlay card at `at` (its left top, or anchored as given).
fn card_text(painter: &egui::Painter, at: Pos2, anchor: egui::Align2, text: &str, colour: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), colour);
    let rect = anchor.anchor_size(at, galley.size() + egui::vec2(16.0, 8.0));
    crate::gui::kit::card(painter, rect, 9.0);
    painter.galley(rect.min + egui::vec2(8.0, 4.0), galley, colour);
    rect
}

impl WorldView {
    /// The eye's place and heading on the screen of `plane`, the view's
    /// half angle across.
    fn eye_on(&self, plane: &Plane) -> ([f32; 3], egui::Vec2, f32) {
        let eye = self.view.camera().eye;
        let heading = self.view.turn;
        let a = heading - plane.angle;
        let aspect = self.last_rect.map_or(1.6, |r| r.width() / r.height().max(1.0));
        let half = ((0.45f32).tan() * aspect).atan();
        (eye, egui::vec2(a.sin(), -a.cos()), half)
    }

    /// The Map: tiles at the scale shown, the middle and radius picked,
    /// the eye, readouts; the wheel zooms about the pointer, a drag
    /// moves, a double-click zooms in, a click picks the middle.
    pub(super) fn map(&mut self, ui: &mut egui::Ui) {
        let (Some(data), Some(grid)) = (self.data.clone(), self.tiles.grid()) else {
            return;
        };
        let (low, high) = data.world.extent();
        let mut fit = false;
        let mut zoom_by: Option<f32> = None;
        // The map's own buttons float over its top-left corner.
        let corner = ui.available_rect_before_wrap().left_top() + egui::vec2(12.0, 12.0);
        egui::Area::new(ui.scope_id().with("map-buttons")).fixed_pos(corner).order(egui::Order::Middle).show(ui.ctx(), |ui| {
            crate::gui::kit::card_frame().inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    use crate::gui::kit::{self, glyph};
                    fit = kit::icon(ui, glyph::FRAME, "Fit: the whole world").clicked();
                    if kit::icon(ui, "+", "Zoom in (wheel, pinch)").clicked() {
                        zoom_by = Some(0.5);
                    }
                    if kit::icon(ui, "\u{2212}", "Zoom out (wheel, pinch)").clicked() {
                        zoom_by = Some(2.0);
                    }
                    kit::icon(ui, glyph::INFO, "Wheel to zoom about the pointer, drag to move, double-click to zoom in, click to pick the middle of the region");
                });
            });
        });
        let size = ui.available_size().max(egui::vec2(64.0, 64.0));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        self.map_view.rect = Some(rect);
        let fitted = {
            let span = [(high[0] - low[0]).max(10.0), (high[1] - low[1]).max(10.0)];
            let per_point = (span[0] / rect.width()).max(span[1] / rect.height()) * 1.06;
            Plane { centre: [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5], per_point, angle: 0.0 }
        };
        let range = (NEAREST, fitted.per_point * 2.0);
        let view = &mut self.map_view;
        if !view.fitted {
            view.plane = fitted;
            view.fitted = true;
        }
        if fit {
            view.goal = Some(fitted);
        }
        let origin = rect.center();
        if let Some(factor) = zoom_by {
            let mut goal = view.goal.unwrap_or(view.plane);
            goal.zoom_about(origin, origin, factor, range);
            view.goal = Some(goal);
        }
        view.input(ui, &response, origin, range);
        let plane = view.plane;
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            let picked = plane.to_world(origin, at);
            self.set_centre(picked);
        }
        self.map_smoke(rect);
        let painter = ui.painter_at(rect);
        let p = theme::palette();
        painter.rect_filled(rect, 0.0, p.map_bg());
        draw_tiles(&painter, &mut self.tiles, &grid, &plane, rect, ui.ctx().pixels_per_point());
        // The region to load: its circle (never under 10 points, so it
        // can be found on the whole world's map), its middle.
        let middle = plane.to_screen(origin, self.centre);
        let radius = (self.radius / plane.per_point).max(10.0);
        painter.circle_filled(middle, radius, theme::faded(p.accent, 0.08));
        // A dark ring under the accent's, so it shows on the tiles' own
        // warm colours.
        painter.circle_stroke(middle, radius, Stroke::new(4.0, egui::Color32::from_black_alpha(200)));
        painter.circle_stroke(middle, radius, Stroke::new(1.5, p.accent));
        painter.line_segment([middle - egui::vec2(6.0, 0.0), middle + egui::vec2(6.0, 0.0)], Stroke::new(1.5, p.accent_3));
        painter.line_segment([middle - egui::vec2(0.0, 6.0), middle + egui::vec2(0.0, 6.0)], Stroke::new(1.5, p.accent_3));
        self.marks_on(&painter, &plane, origin, 60.0);
        // Readouts: where the pointer is, the scale.
        if let Some(at) = response.hover_pos() {
            let w = plane.to_world(origin, at);
            card_text(&painter, rect.right_bottom() - egui::vec2(10.0, 10.0), egui::Align2::RIGHT_BOTTOM, &format!("x {:.1}   y {:.1}", w[0], w[1]), p.text);
        }
        let z = grid.level(plane.per_point / ui.ctx().pixels_per_point());
        card_text(
            &painter,
            rect.right_top() + egui::vec2(-10.0, 10.0),
            egui::Align2::RIGHT_TOP,
            &format!("{:.2} m a point, tiles of level {z} ({:.2} m a pixel)", plane.per_point, grid.per_pixel(z)),
            p.muted,
        );
        scale_bar(&painter, rect.left_bottom() + egui::vec2(14.0, -14.0), plane.per_point);
    }

    /// What is marked on a map: the eye with its view cone (with a region
    /// or a flight), the placement picked.
    fn marks_on(&self, painter: &egui::Painter, plane: &Plane, origin: Pos2, reach: f32) {
        if self.shown.is_none() {
            return;
        }
        let p = theme::palette();
        if let (Some(&first), Some(data)) = (self.picked().first(), self.data.as_ref()) {
            let at = self.effective(data, first).position;
            let s = plane.to_screen(origin, [at[0], at[1]]);
            painter.circle_stroke(s, 7.0, Stroke::new(2.0, p.cool));
            painter.circle_filled(s, 2.5, p.cool);
        } else if let Some(n) = self.picked_point() {
            let at = self.data.as_ref().map(|d| d.world.index.points[n].position);
            if let Some(at) = at {
                painter.circle_stroke(plane.to_screen(origin, [at[0], at[1]]), 7.0, Stroke::new(2.0, p.cool));
            }
        }
        let (eye, direction, half) = self.eye_on(plane);
        eye_marker(painter, plane.to_screen(origin, [eye[0], eye[1]]), direction, half, reach);
    }

    /// The minimap over the 3D view drawn in `view`: the map about the
    /// eye, north up or turned with the view; a click goes there, the
    /// wheel zooms, the corner resizes, the buttons turn it, zoom it
    /// and hide it.
    pub(super) fn minimap(&mut self, ui: &mut egui::Ui, view: Rect) {
        let p = theme::palette();
        if !self.minimap.shown {
            let at = Rect::from_min_size(view.right_bottom() - egui::vec2(84.0, 40.0), egui::vec2(72.0, 28.0));
            if ui.put(at, egui::Button::new("Minimap")).on_hover_text("Show the minimap (M)").clicked() {
                self.minimap.shown = true;
            }
            return;
        }
        let (Some(grid), Some(_)) = (self.tiles.grid(), self.data.as_ref()) else {
            return;
        };
        let (rect, plane) = self.minimap_plane(view);
        let size = rect.width();
        let response = ui.interact(rect, ui.scope_id().with("vv-minimap"), egui::Sense::click());
        let eye = self.view.camera().eye;
        let origin = rect.center();
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.minimap.span = (self.minimap.span * (-scroll * 0.003).exp()).clamp(60.0, 30_000.0);
            }
        }
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            let to = plane.to_world(origin, at);
            self.go_from_minimap(ui.ctx(), to);
        }
        // The frame: a glow, the card, the tiles clipped inside it.
        theme::glow(ui.painter(), rect, 12.0, Color32::from_rgb(10, 0, 25), 0.9);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 12.0, p.map_bg());
        painter.rect_stroke(rect.expand(1.0), 13.0, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Outside);
        draw_tiles(&painter, &mut self.tiles, &grid, &plane, rect.shrink(1.0), ui.ctx().pixels_per_point());
        // The loaded region's circle.
        if let Some(shown) = &self.shown {
            let (middle, radius) = shown.circle;
            let s = plane.to_screen(origin, middle);
            painter.circle_stroke(s, radius / plane.per_point, Stroke::new(1.5, theme::faded(p.accent, 0.85)));
        }
        self.marks_on(&painter, &plane, origin, size * 0.32);
        // North on the rim when the map turns.
        if self.minimap.rotate {
            let north = plane.to_screen(origin, [eye[0], eye[1] + plane.per_point * size]) - origin;
            let at = origin + north.normalized() * (size * 0.5 - 13.0);
            painter.circle_filled(at, 9.0, theme::overlay_fill());
            painter.text(at, egui::Align2::CENTER_CENTER, "N", egui::FontId::new(11.0, theme::bold()), p.accent);
        }
        let border = if response.hovered() { p.line_strong } else { p.line };
        ui.painter().rect_stroke(rect, 12.0, Stroke::new(1.0, border), egui::StrokeKind::Outside);
        card_text(&painter, rect.left_bottom() + egui::vec2(6.0, -6.0), egui::Align2::LEFT_BOTTOM, &length_text(nice_length(self.minimap.span * 0.3)), p.muted);
        let bar = nice_length(self.minimap.span * 0.3) / plane.per_point;
        let y = rect.bottom() - 9.0;
        let x = rect.right() - 10.0 - bar;
        painter.line_segment([egui::pos2(x, y), egui::pos2(x + bar, y)], Stroke::new(2.0, p.accent_3));
        // Buttons along the top right: turn, zoom, hide; the top left
        // corner resizes (the minimap stands on the bottom right).
        let mut x = rect.right() - 6.0 - 4.0 * 27.0 + 3.0;
        let mut button = |ui: &mut egui::Ui, text: &str, tip: &str| {
            let r = Rect::from_min_size(egui::pos2(x, rect.top() + 6.0), egui::vec2(24.0, 22.0));
            x += 27.0;
            ui.put(r, egui::Button::new(egui::RichText::new(text).size(12.0)).corner_radius(7)).on_hover_text(tip).clicked()
        };
        if button(ui, if self.minimap.rotate { "\u{27f3}" } else { "N" }, "North up, or turned with the view") {
            self.minimap.rotate = !self.minimap.rotate;
        }
        if button(ui, "+", "Nearer (or the wheel)") {
            self.minimap.span = (self.minimap.span * 0.6).max(60.0);
        }
        if button(ui, "\u{2212}", "Farther") {
            self.minimap.span = (self.minimap.span / 0.6).min(30_000.0);
        }
        if button(ui, "\u{00d7}", "Hide (M)") {
            self.minimap.shown = false;
        }
        let grip = Rect::from_min_size(rect.left_top() + egui::vec2(4.0, 4.0), egui::vec2(16.0, 16.0));
        let drag = ui.interact(grip, ui.scope_id().with("vv-minimap-grip"), egui::Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
        if drag.dragged() {
            let d = drag.drag_delta();
            self.minimap.size = (size - (d.x + d.y) * 0.5).clamp(120.0, 640.0);
        }
        for n in 0..3 {
            let o = 4.0 + n as f32 * 4.0;
            painter.line_segment([grip.left_top() + egui::vec2(o, 0.0), grip.left_top() + egui::vec2(0.0, o)], Stroke::new(1.0, p.muted));
        }
    }

    /// The minimap's square over the 3D view drawn in `view`, and its
    /// plane.
    fn minimap_plane(&self, view: Rect) -> (Rect, Plane) {
        let size = self.minimap.size.clamp(120.0, (view.height() - 80.0).clamp(120.0, 640.0));
        let rect = Rect::from_min_size(view.right_bottom() - egui::vec2(size + 14.0, size + 14.0), egui::vec2(size, size));
        let eye = self.view.camera().eye;
        let plane = Plane {
            centre: [eye[0], eye[1]],
            per_point: self.minimap.span / size,
            angle: if self.minimap.rotate { self.view.turn } else { 0.0 },
        };
        (rect, plane)
    }

    /// A click at the share `at` of the minimap (the self-test's).
    pub(super) fn minimap_click(&mut self, ctx: &egui::Context, view: Rect, at: [f32; 2]) {
        let (rect, plane) = self.minimap_plane(view);
        let to = plane.to_world(rect.center(), rect.min + egui::vec2(rect.width() * at[0], rect.height() * at[1]));
        self.go_from_minimap(ctx, to);
    }

    /// A click on the minimap: a flight teleports there at the same
    /// height; an orbit turns about the place (and loads the region
    /// about it if it lies outside the one loaded).
    fn go_from_minimap(&mut self, ctx: &egui::Context, to: [f32; 2]) {
        match self.view.mode {
            Mode::Fly => {
                let z = self.view.eye[2];
                self.teleport_to(ctx, [to[0], to[1], z]);
            }
            Mode::Orbit => {
                let inside = self.shown.as_ref().is_some_and(|s| (to[0] - s.circle.0[0]).hypot(to[1] - s.circle.0[1]) < s.circle.1 * 0.9);
                if inside {
                    let z = self.data.as_ref().map_or(self.view.target[2], |d| ground(&d.world, to, 40.0));
                    self.view.target = [to[0], to[1], z];
                } else {
                    self.go_to(ctx, [to[0], to[1], f32::NAN], self.radius);
                }
            }
        }
    }

    /// The compass along the top of the 3D view: the heading strip with
    /// the cardinal points and degrees, the heading marked, and under it
    /// the eye's place and height.
    pub(super) fn compass(&mut self, ui: &egui::Ui, view: Rect) {
        let p = theme::palette();
        let width = (view.width() - 40.0).min(560.0);
        if width < 160.0 {
            return;
        }
        let strip = Rect::from_center_size(egui::pos2(view.center().x, view.top() + 26.0), egui::vec2(width, 30.0));
        let painter = ui.painter().with_clip_rect(view);
        crate::gui::kit::card(&painter, strip, 15.0);
        let heading = self.view.turn.to_degrees().rem_euclid(360.0);
        let per_degree = width / 130.0;
        let inner = painter.with_clip_rect(strip.shrink2(egui::vec2(14.0, 0.0)));
        let first = (heading - 66.0).floor() as i32;
        for d in first..=first + 132 {
            if d % 5 != 0 {
                continue;
            }
            let x = strip.center().x + (d as f32 - heading) * per_degree;
            let fade = 1.0 - ((x - strip.center().x).abs() / (width * 0.5)).powi(2);
            let deg = d.rem_euclid(360);
            let (length, colour) = if deg % 45 == 0 { (9.0, p.text) } else if deg % 15 == 0 { (6.0, p.muted) } else { (3.5, p.dim) };
            inner.line_segment([egui::pos2(x, strip.bottom() - 3.0 - length), egui::pos2(x, strip.bottom() - 3.0)], Stroke::new(1.0, theme::faded(colour, fade)));
            if deg % 45 == 0 {
                let name = heading_name(deg as f32);
                let c = if deg == 0 { p.accent } else { p.text };
                inner.text(egui::pos2(x, strip.top() + 9.0), egui::Align2::CENTER_CENTER, name, egui::FontId::new(12.0, theme::bold()), theme::faded(c, fade));
            } else if deg % 15 == 0 {
                inner.text(egui::pos2(x, strip.top() + 9.0), egui::Align2::CENTER_CENTER, deg.to_string(), egui::FontId::proportional(10.0), theme::faded(p.dim, fade));
            }
        }
        // The heading: a marker of the gradient at the middle, and the
        // number under the strip.
        let c = strip.center().x;
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(egui::pos2(c - 7.0, strip.top() - 1.0), p.accent);
        mesh.colored_vertex(egui::pos2(c + 7.0, strip.top() - 1.0), p.accent_3);
        mesh.colored_vertex(egui::pos2(c, strip.top() + 7.0), p.accent_2);
        mesh.add_triangle(0, 1, 2);
        painter.add(mesh);
        painter.line_segment([egui::pos2(c, strip.top() + 7.0), egui::pos2(c, strip.bottom() - 2.0)], Stroke::new(1.0, theme::faded(p.accent_2, 0.6)));
        let label = format!("{:03.0}\u{b0} {}", heading.round() % 360.0, heading_name(heading));
        let galley = painter.layout_no_wrap(label, egui::FontId::new(12.5, theme::bold()), p.on_gradient);
        let pill = Rect::from_center_size(egui::pos2(c, strip.bottom() + 13.0), galley.size() + egui::vec2(18.0, 5.0));
        theme::gradient_rect(&painter, pill, pill.height() * 0.5);
        painter.galley(pill.center() - galley.size() * 0.5, galley, p.on_gradient);
        // The eye: where, how high, how far above what stands below.
        let eye = self.view.camera().eye;
        let above = self.ground_below(eye).map_or_else(String::new, |g| format!("   \u{2248} {:.0} m above ground", eye[2] - g));
        let text = format!("x {:.0}   y {:.0}   height {:.0} m{above}", eye[0], eye[1], eye[2]);
        card_text(&painter, egui::pos2(c, pill.bottom() + 5.0), egui::Align2::CENTER_TOP, &text, p.muted);
    }

    /// The ground's height under the eye (the middle height of what is
    /// placed within 40 m), found again once the eye has moved 10 m.
    fn ground_below(&mut self, eye: [f32; 3]) -> Option<f32> {
        let data = self.data.as_ref()?;
        let fresh = self.ground_at.is_some_and(|(at, _)| (at[0] - eye[0]).hypot(at[1] - eye[1]) < 10.0);
        if !fresh {
            let found = !data.world.within([eye[0], eye[1]], 40.0).is_empty();
            let height = found.then(|| ground(&data.world, [eye[0], eye[1]], 40.0));
            self.ground_at = Some(([eye[0], eye[1]], height));
        }
        self.ground_at.and_then(|g| g.1)
    }

    /// The self-test's steps of the Map (`map...`), done in the Map:
    /// `mapzoom:<metres a point>` about the middle, `mapat:x:y` (the map
    /// looks there), `mappan:dx:dy` (a drag by points), `mapwheel:<n>`
    /// (the wheel at the middle), `mapfit`, `mapclick:fx:fy` (a click at
    /// that share of the map: picks the middle), `snap:<name>` (a
    /// picture of the Map) and `wait:<seconds>` (for its tiles to come).
    fn map_smoke(&mut self, rect: Rect) {
        if self.snap.is_some() || self.timed_wait() {
            return;
        }
        let Some(step) = self.smoke.first().filter(|s| ["map", "tab:", "snap:", "wait:"].iter().any(|p| s.starts_with(p))).cloned() else {
            return;
        };
        self.smoke.remove(0);
        if let Some(name) = crate::gui::snap::name(&step) {
            self.snap = Some(name.to_owned());
            return;
        }
        let (what, value) = step.split_once(':').unwrap_or((&step, ""));
        let v: Vec<f32> = value.split(':').filter_map(|n| n.parse().ok()).collect();
        let origin = rect.center();
        let plane = &mut self.map_view.plane;
        self.map_view.goal = None;
        match (what, &v[..]) {
            ("mapzoom", [m]) => plane.per_point = m.max(NEAREST),
            ("mapat", [x, y]) => plane.centre = [*x, *y],
            ("mappan", [dx, dy]) => plane.centre = plane.to_world(origin, origin - egui::vec2(*dx, *dy)),
            ("mapwheel", [n]) => plane.zoom_about(origin, origin, (-n * 0.0025).exp(), (NEAREST, f32::MAX)),
            ("mapfit", []) => self.map_view.fitted = false,
            ("tab", _) if value == "region" => self.tab = super::Tab::Region,
            ("mapclick", [fx, fy]) => {
                let at = rect.min + egui::vec2(rect.width() * fx, rect.height() * fy);
                let picked = plane.to_world(origin, at);
                self.set_centre(picked);
            }
            _ => {}
        }
    }
}

/// A scale bar at `at` (its left end) for `per_point` metres a point.
fn scale_bar(painter: &egui::Painter, at: Pos2, per_point: f32) {
    let p = theme::palette();
    let metres = nice_length(per_point * 140.0);
    let length = metres / per_point;
    let back = Rect::from_min_max(at + egui::vec2(-8.0, -28.0), at + egui::vec2(length + 8.0, 8.0));
    crate::gui::kit::card(painter, back, 9.0);
    let y = at.y;
    painter.line_segment([egui::pos2(at.x, y), egui::pos2(at.x + length, y)], Stroke::new(2.5, p.accent_3));
    for x in [at.x, at.x + length * 0.5, at.x + length] {
        painter.line_segment([egui::pos2(x, y - 5.0), egui::pos2(x, y + 1.0)], Stroke::new(1.5, p.accent_3));
    }
    painter.text(egui::pos2(at.x, y - 9.0), egui::Align2::LEFT_BOTTOM, length_text(metres), egui::FontId::proportional(12.0), p.text);
}

/// The tile level a plane draws at.
#[cfg(test)]
pub fn level_of(grid: &Grid, plane: &Plane) -> u8 {
    grid.level(plane.per_point)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_goes_to_the_screen_and_back_turned_or_not() {
        let origin = egui::pos2(100.0, 50.0);
        for angle in [0.0f32, 0.7, -2.1] {
            let plane = Plane { centre: [1000.0, -500.0], per_point: 2.0, angle };
            assert_eq!(plane.to_screen(origin, plane.centre), origin);
            let p = [1013.0, -488.0];
            let back = plane.to_world(origin, plane.to_screen(origin, p));
            assert!((back[0] - p[0]).abs() < 1e-2 && (back[1] - p[1]).abs() < 1e-2, "{angle} {back:?}");
        }
        // North up: north is up the screen, east to the right.
        let plane = Plane { centre: [0.0, 0.0], per_point: 1.0, angle: 0.0 };
        assert_eq!(plane.to_screen(origin, [0.0, 10.0]), origin - egui::vec2(0.0, 10.0));
        assert_eq!(plane.to_screen(origin, [10.0, 0.0]), origin + egui::vec2(10.0, 0.0));
        // Turned with a view heading east (90 degrees): east is up.
        let east = Plane { angle: std::f32::consts::FRAC_PI_2, ..plane };
        let up = east.to_screen(origin, [10.0, 0.0]) - origin;
        assert!(up.x.abs() < 1e-4 && (up.y + 10.0).abs() < 1e-4, "{up:?}");
    }

    #[test]
    fn a_zoom_keeps_the_place_under_the_pointer() {
        let origin = egui::pos2(400.0, 300.0);
        let mut plane = Plane { centre: [0.0, 0.0], per_point: 8.0, angle: 0.0 };
        let at = egui::pos2(620.0, 120.0);
        let before = plane.to_world(origin, at);
        plane.zoom_about(origin, at, 0.125, (0.03, 100.0));
        let after = plane.to_world(origin, at);
        assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3);
        assert!((plane.per_point - 1.0).abs() < 1e-6);
        // Held within its range.
        plane.zoom_about(origin, at, 1e-6, (0.03, 100.0));
        assert!((plane.per_point - 0.03).abs() < 1e-6);
        // A click at street level picks the place to a few centimetres.
        let click = plane.to_world(origin, egui::pos2(401.0, 300.0));
        assert!((click[0] - plane.centre[0] - 0.03).abs() < 1e-4);
    }

    #[test]
    fn scale_bars_compass_names_and_levels() {
        assert_eq!(nice_length(140.0), 100.0);
        assert_eq!(nice_length(260.0), 200.0);
        assert_eq!(nice_length(7.0), 5.0);
        assert_eq!(nice_length(0.4), 0.2);
        assert_eq!(length_text(2000.0), "2 km");
        assert_eq!(length_text(0.5), "50 cm");
        assert_eq!(heading_name(0.0), "N");
        assert_eq!(heading_name(359.0), "N");
        assert_eq!(heading_name(91.0), "E");
        assert_eq!(heading_name(-45.0), "NW");
        assert_eq!(heading_name(200.0), "S");
        let grid = Grid::new([0.0, 0.0], [10_000.0, 10_000.0]);
        let far = level_of(&grid, &Plane { centre: [0.0; 2], per_point: 40.0, angle: 0.0 });
        let near = level_of(&grid, &Plane { centre: [0.0; 2], per_point: 0.1, angle: 0.0 });
        assert!(far == 0 && near > 8 && near < super::super::tiles::LEVELS);
    }
}
