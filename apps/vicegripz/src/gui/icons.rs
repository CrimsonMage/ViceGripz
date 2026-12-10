//! The window's one set of line icons, drawn with egui's painter: small
//! vector paths on a 16 point grid, one stroke (1.5 points) in the
//! colour of the text they stand for. Nothing is read from a font, so
//! they look the same on every platform.
//!
//! [`Icon`] names them, [`Icon::for_glyph`] finds the icon a control's
//! glyph names (the controls take the glyphs of `kit::glyph` and a few
//! signs of their own as names), and [`draw`] paints one into a rect.

use std::f32::consts::{PI, TAU};

use eframe::egui::{self, Color32, Pos2, Shape, Stroke};

/// The icons' side, in points, and their stroke.
pub const SIZE: f32 = 16.0;
pub const STROKE: f32 = 1.5;

/// An icon of the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Search,
    Export,
    Folder,
    Open,
    Random,
    Frame,
    World,
    Go,
    Eye,
    EyeOff,
    Play,
    Stop,
    Pause,
    Undo,
    Redo,
    Save,
    Delete,
    Bookmark,
    Scan,
    Turn,
    Settings,
    Help,
    Info,
    Theme,
    Prev,
    Next,
    Box,
    Bones,
    Light,
    Moon,
    Wind,
    Close,
    More,
    Map,
    Target,
    Freeze,
    Walk,
    Solid,
    Shove,
    Break,
    Fly,
    Clock,
    Door,
    Car,
    Portals,
    Road,
    Cloud,
    Plus,
    Minus,
}

impl Icon {
    /// The icon a glyph names: the signs of `kit::glyph` and those the
    /// views pass of their own. `None` for text that is no icon (a
    /// letter is drawn as text).
    // A flat table from sign to icon: one arm per sign is its honest shape.
    pub fn for_glyph(glyph: &str) -> Option<Icon> {
        let icon = match glyph {
            "\u{1f50d}" => Icon::Search,
            "\u{2b07}" => Icon::Export,
            "\u{1f5c0}" => Icon::Folder,
            "\u{1f5c1}" => Icon::Open,
            "\u{2684}" => Icon::Random,
            "\u{26f6}" => Icon::Frame,
            "\u{1f30d}" => Icon::World,
            "\u{279c}" | "\u{2192}" | "\u{27a4}" => Icon::Go,
            "\u{1f441}" => Icon::Eye,
            "\u{2014}" => Icon::EyeOff,
            "\u{25b6}" => Icon::Play,
            "\u{23f9}" => Icon::Stop,
            "\u{23f8}" => Icon::Pause,
            "\u{21b6}" => Icon::Undo,
            "\u{21b7}" => Icon::Redo,
            "\u{1f5ab}" => Icon::Save,
            "\u{1f5d1}" => Icon::Delete,
            "\u{2691}" => Icon::Bookmark,
            "\u{27f3}" => Icon::Scan,
            "\u{27f2}" => Icon::Turn,
            "\u{2699}" => Icon::Settings,
            "?" => Icon::Help,
            "\u{2139}" => Icon::Info,
            "\u{25d0}" => Icon::Theme,
            "\u{23f4}" | "\u{2039}" => Icon::Prev,
            "\u{23f5}" | "\u{203a}" => Icon::Next,
            "\u{2b1a}" => Icon::Box,
            "\u{2720}" => Icon::Bones,
            "\u{2600}" => Icon::Light,
            "\u{263d}" => Icon::Moon,
            "\u{2652}" => Icon::Wind,
            "\u{2715}" | "\u{d7}" => Icon::Close,
            "\u{22ef}" => Icon::More,
            "\u{1f5fa}" => Icon::Map,
            "\u{2316}" => Icon::Target,
            "\u{2744}" => Icon::Freeze,
            "\u{1f6b6}" => Icon::Walk,
            "\u{25a6}" => Icon::Solid,
            "\u{270b}" => Icon::Shove,
            "\u{1f4a5}" => Icon::Break,
            "\u{2708}" => Icon::Fly,
            "\u{1f552}" => Icon::Clock,
            "\u{1f6aa}" => Icon::Door,
            "\u{1f697}" | "\u{1f3ce}" => Icon::Car,
            "\u{25a3}" => Icon::Portals,
            "\u{2504}" => Icon::Road,
            "\u{2601}" => Icon::Cloud,
            "+" => Icon::Plus,
            "\u{2212}" | "-" => Icon::Minus,
            _ => return None,
        };
        Some(icon)
    }
}

/// A pen over a rect: points given on the icon's 16 point grid, drawn
/// at the rect's scale in one stroke and colour.
struct Pen<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    scale: f32,
    colour: Color32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.origin + egui::vec2(x, y) * self.scale
    }

    fn stroke(&self) -> Stroke {
        Stroke::new(STROKE, self.colour)
    }

    fn line(&self, from: (f32, f32), to: (f32, f32)) {
        self.painter.line_segment([self.at(from.0, from.1), self.at(to.0, to.1)], self.stroke());
    }

    /// An open path through `points`.
    fn path(&self, points: &[(f32, f32)]) {
        let points = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.add(Shape::line(points, self.stroke()));
    }

    /// A closed outline through `points`.
    fn outline(&self, points: &[(f32, f32)]) {
        let points = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.add(Shape::closed_line(points, self.stroke()));
    }

    fn circle(&self, centre: (f32, f32), radius: f32) {
        self.painter.circle_stroke(self.at(centre.0, centre.1), radius * self.scale, self.stroke());
    }

    fn dot(&self, centre: (f32, f32), radius: f32) {
        self.painter.circle_filled(self.at(centre.0, centre.1), radius * self.scale, self.colour);
    }

    fn rect(&self, min: (f32, f32), max: (f32, f32), radius: f32) {
        let rect = egui::Rect::from_two_pos(self.at(min.0, min.1), self.at(max.0, max.1));
        self.painter.rect_stroke(rect, radius * self.scale, self.stroke(), egui::StrokeKind::Middle);
    }

    /// The points of an arc about `centre` from angle `from` to `to`
    /// (radians, y down: positive angles turn clockwise on screen).
    fn arc_points(centre: (f32, f32), radius: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
        let steps = ((to - from).abs() / (PI / 12.0)).ceil().max(2.0) as usize;
        (0..=steps)
            .map(|k| {
                let a = from + (to - from) * k as f32 / steps as f32;
                (centre.0 + radius * a.cos(), centre.1 + radius * a.sin())
            })
            .collect()
    }

    fn arc(&self, centre: (f32, f32), radius: f32, from: f32, to: f32) {
        self.path(&Self::arc_points(centre, radius, from, to));
    }

    /// Short rays about `centre` from `inner` to `outer`, `count` of them.
    fn rays(&self, centre: (f32, f32), inner: f32, outer: f32, count: usize) {
        for k in 0..count {
            let a = TAU * k as f32 / count as f32;
            let (c, s) = (a.cos(), a.sin());
            self.line((centre.0 + inner * c, centre.1 + inner * s), (centre.0 + outer * c, centre.1 + outer * s));
        }
    }
}

/// Paints `icon` centred in `rect` (16 points at a rect 16 high) in
/// `colour`.
pub fn draw(painter: &egui::Painter, rect: egui::Rect, icon: Icon, colour: Color32) {
    let side = rect.width().min(rect.height());
    let scale = side / SIZE;
    let origin = rect.center() - egui::vec2(side, side) * 0.5;
    let pen = Pen { painter, origin, scale, colour };
    match icon {
        Icon::Search | Icon::Export | Icon::Folder | Icon::Open | Icon::Save | Icon::Delete | Icon::Bookmark => files(&pen, icon),
        Icon::Play | Icon::Stop | Icon::Pause | Icon::Undo | Icon::Redo | Icon::Scan | Icon::Turn => media(&pen, icon),
        Icon::Prev | Icon::Next | Icon::Go | Icon::Close | Icon::More | Icon::Plus | Icon::Minus => marks(&pen, icon),
        Icon::Settings | Icon::Help | Icon::Info | Icon::Theme | Icon::Eye | Icon::EyeOff | Icon::Frame => window(&pen, icon),
        Icon::Light | Icon::Moon | Icon::Wind | Icon::Cloud | Icon::Freeze | Icon::Clock | Icon::World => weather(&pen, icon),
        Icon::Box | Icon::Bones | Icon::Random | Icon::Solid | Icon::Break | Icon::Portals | Icon::Door => objects(&pen, icon),
        Icon::Map | Icon::Target | Icon::Walk | Icon::Shove | Icon::Fly | Icon::Car | Icon::Road => moving(&pen, icon),
    }
}

/// Files and keeping: search, export, folders, save, delete, bookmark.
fn files(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Search => {
            pen.circle((7.0, 7.0), 4.5);
            pen.line((10.3, 10.3), (13.5, 13.5));
        }
        Icon::Export => {
            pen.line((8.0, 2.5), (8.0, 10.0));
            pen.path(&[(4.5, 6.5), (8.0, 10.0), (11.5, 6.5)]);
            pen.path(&[(2.5, 11.0), (2.5, 13.5), (13.5, 13.5), (13.5, 11.0)]);
        }
        Icon::Folder => pen.outline(&[(2.0, 3.5), (6.5, 3.5), (8.0, 5.0), (14.0, 5.0), (14.0, 13.0), (2.0, 13.0)]),
        Icon::Open => {
            pen.path(&[(2.0, 13.0), (2.0, 3.5), (6.5, 3.5), (8.0, 5.0), (12.5, 5.0), (12.5, 7.5)]);
            pen.outline(&[(2.0, 13.0), (4.0, 7.5), (15.0, 7.5), (13.0, 13.0)]);
        }
        Icon::Save => {
            pen.outline(&[(2.5, 2.5), (11.0, 2.5), (13.5, 5.0), (13.5, 13.5), (2.5, 13.5)]);
            pen.path(&[(5.0, 2.5), (5.0, 6.0), (10.0, 6.0), (10.0, 2.5)]);
            pen.rect((5.0, 9.0), (11.0, 13.5), 0.5);
        }
        Icon::Delete => {
            pen.line((2.5, 4.5), (13.5, 4.5));
            pen.path(&[(6.0, 4.5), (6.0, 2.5), (10.0, 2.5), (10.0, 4.5)]);
            pen.path(&[(4.0, 4.5), (4.8, 13.5), (11.2, 13.5), (12.0, 4.5)]);
        }
        _ => {
            pen.line((4.0, 2.0), (4.0, 14.0));
            pen.outline(&[(4.0, 2.5), (12.5, 2.5), (10.5, 5.5), (12.5, 8.5), (4.0, 8.5)]);
        }
    }
}

/// A circular arrow about the middle, turning clockwise or not.
fn circular_arrow(pen: &Pen, clockwise: bool) {
    let flip = |(x, y): (f32, f32)| if clockwise { (x, y) } else { (SIZE - x, y) };
    let (from, to) = (-PI * 0.35, PI * 1.45);
    let points: Vec<(f32, f32)> = Pen::arc_points((8.0, 8.0), 5.0, from, to).into_iter().map(flip).collect();
    pen.path(&points);
    // The head at the arc's end, along the way it turns.
    let end = (8.0 + 5.0 * to.cos(), 8.0 + 5.0 * to.sin());
    let along = (-to.sin(), to.cos());
    let across = (to.cos(), to.sin());
    let wing = |side: f32| (end.0 - 3.0 * along.0 + side * 2.5 * across.0, end.1 - 3.0 * along.1 + side * 2.5 * across.1);
    pen.path(&[flip(wing(1.0)), flip(end), flip(wing(-1.0))]);
}

/// Playing and steps: play, stop, pause, undo, redo, scan, turn.
fn media(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Play => pen.outline(&[(5.0, 3.0), (13.0, 8.0), (5.0, 13.0)]),
        Icon::Stop => pen.rect((4.0, 4.0), (12.0, 12.0), 1.5),
        Icon::Pause => {
            pen.line((6.0, 3.5), (6.0, 12.5));
            pen.line((10.0, 3.5), (10.0, 12.5));
        }
        Icon::Undo | Icon::Redo => {
            let flip = |(x, y): (f32, f32)| if icon == Icon::Undo { (x, y) } else { (SIZE - x, y) };
            let mut arm = vec![flip((3.0, 7.0)), flip((10.0, 7.0))];
            arm.extend(Pen::arc_points((10.0, 10.0), 3.0, -PI * 0.5, PI * 0.5).into_iter().map(flip));
            arm.push(flip((6.0, 13.0)));
            pen.path(&arm);
            pen.path(&[flip((6.0, 4.0)), flip((3.0, 7.0)), flip((6.0, 10.0))]);
        }
        Icon::Scan => circular_arrow(pen, true),
        _ => circular_arrow(pen, false),
    }
}

/// Small marks: chevrons, an arrow, a cross, more, plus and minus.
fn marks(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Prev => pen.path(&[(10.0, 3.5), (5.5, 8.0), (10.0, 12.5)]),
        Icon::Next => pen.path(&[(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)]),
        Icon::Go => {
            pen.line((3.0, 8.0), (13.0, 8.0));
            pen.path(&[(9.0, 4.0), (13.0, 8.0), (9.0, 12.0)]);
        }
        Icon::Close => {
            pen.line((4.0, 4.0), (12.0, 12.0));
            pen.line((12.0, 4.0), (4.0, 12.0));
        }
        Icon::More => {
            for x in [3.5, 8.0, 12.5] {
                pen.dot((x, 8.0), 1.2);
            }
        }
        Icon::Plus => {
            pen.line((3.0, 8.0), (13.0, 8.0));
            pen.line((8.0, 3.0), (8.0, 13.0));
        }
        _ => pen.line((3.0, 8.0), (13.0, 8.0)),
    }
}

/// The almond of an eye.
fn eye(pen: &Pen) {
    let curve = |sign: f32| -> Vec<(f32, f32)> { (0..=12).map(|k| k as f32 / 12.0).map(|t| (1.5 + 13.0 * t, 8.0 + sign * 4.5 * (PI * t).sin())).collect() };
    pen.path(&curve(-1.0));
    pen.path(&curve(1.0));
    pen.circle((8.0, 8.0), 2.0);
}

/// The window's own: settings, help, info, theme, eye, frame.
fn window(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Settings => {
            pen.circle((8.0, 8.0), 2.2);
            pen.circle((8.0, 8.0), 4.6);
            pen.rays((8.0, 8.0), 4.6, 6.6, 8);
        }
        Icon::Help => {
            pen.circle((8.0, 8.0), 6.5);
            let mut hook = Pen::arc_points((8.0, 6.3), 2.0, PI, PI * 2.4);
            hook.push((8.0, 9.6));
            pen.path(&hook);
            pen.dot((8.0, 11.6), 0.9);
        }
        Icon::Info => {
            pen.circle((8.0, 8.0), 6.5);
            pen.line((8.0, 7.3), (8.0, 11.5));
            pen.dot((8.0, 5.0), 0.9);
        }
        Icon::Theme => {
            pen.circle((8.0, 8.0), 6.0);
            let half: Vec<Pos2> = Pen::arc_points((8.0, 8.0), 6.0, -PI * 0.5, PI * 0.5).into_iter().map(|(x, y)| pen.at(x, y)).collect();
            pen.painter.add(Shape::convex_polygon(half, pen.colour, Stroke::NONE));
        }
        Icon::Eye => eye(pen),
        Icon::EyeOff => {
            eye(pen);
            pen.line((3.0, 13.0), (13.0, 3.0));
        }
        _ => {
            for (corner, dx, dy) in [((2.0, 2.0), 1.0, 1.0), ((14.0, 2.0), -1.0, 1.0), ((2.0, 14.0), 1.0, -1.0), ((14.0, 14.0), -1.0, -1.0)] {
                pen.path(&[(corner.0, corner.1 + 3.5 * dy), corner, (corner.0 + 3.5 * dx, corner.1)]);
            }
        }
    }
}

/// Sky and time: sun, moon, wind, cloud, frost, clock, globe.
fn weather(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Light => {
            pen.circle((8.0, 8.0), 3.0);
            pen.rays((8.0, 8.0), 5.0, 6.8, 8);
        }
        Icon::Moon => {
            // The outer edge through the left, the inner edge back.
            let deg = |d: f32| d.to_radians();
            let mut crescent = Pen::arc_points((8.0, 8.0), 6.0, deg(50.0), deg(310.0));
            crescent.extend(Pen::arc_points((14.0, 8.0), 5.07, deg(245.1), deg(114.9)));
            pen.outline(&crescent);
        }
        Icon::Wind => {
            for (y, length) in [(4.5, 10.0), (8.0, 12.0), (11.5, 8.0)] {
                let wave: Vec<(f32, f32)> = (0..=10).map(|k| k as f32 / 10.0).map(|t| (2.0 + length * t, y + 0.8 * (TAU * t).sin())).collect();
                pen.path(&wave);
            }
        }
        Icon::Cloud => {
            pen.arc((5.0, 10.0), 2.5, PI * 0.5, PI * 1.5);
            pen.arc((8.5, 7.5), 3.5, PI * 1.1, PI * 1.95);
            pen.arc((11.5, 10.0), 2.5, -PI * 0.5, PI * 0.5);
            pen.line((5.0, 12.5), (11.5, 12.5));
        }
        Icon::Freeze => {
            for k in 0..3 {
                let a = PI * k as f32 / 3.0;
                pen.line((8.0 - 6.0 * a.cos(), 8.0 - 6.0 * a.sin()), (8.0 + 6.0 * a.cos(), 8.0 + 6.0 * a.sin()));
            }
        }
        Icon::Clock => {
            pen.circle((8.0, 8.0), 6.0);
            pen.path(&[(8.0, 4.5), (8.0, 8.0), (10.5, 9.5)]);
        }
        _ => {
            pen.circle((8.0, 8.0), 6.0);
            pen.line((2.0, 8.0), (14.0, 8.0));
            let meridian: Vec<(f32, f32)> = Pen::arc_points((0.0, 0.0), 1.0, 0.0, TAU).into_iter().map(|(c, s)| (8.0 + 2.6 * c, 8.0 + 6.0 * s)).collect();
            pen.path(&meridian);
        }
    }
}

/// Things: a box, a bone, a die, a grid, a broken block, portals, a door.
fn objects(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Box => {
            pen.outline(&[(8.0, 2.0), (14.0, 5.0), (14.0, 11.0), (8.0, 14.0), (2.0, 11.0), (2.0, 5.0)]);
            pen.path(&[(2.0, 5.0), (8.0, 8.0), (14.0, 5.0)]);
            pen.line((8.0, 8.0), (8.0, 14.0));
        }
        Icon::Bones => {
            pen.line((5.2, 10.8), (10.8, 5.2));
            for centre in [(3.8, 10.6), (5.4, 12.2), (10.6, 3.8), (12.2, 5.4)] {
                pen.circle(centre, 1.5);
            }
        }
        Icon::Random => {
            pen.rect((2.5, 2.5), (13.5, 13.5), 2.5);
            for centre in [(5.5, 5.5), (8.0, 8.0), (10.5, 10.5)] {
                pen.dot(centre, 1.1);
            }
        }
        Icon::Solid => {
            pen.rect((2.5, 2.5), (13.5, 13.5), 1.0);
            for at in [6.2, 9.8] {
                pen.line((at, 2.5), (at, 13.5));
                pen.line((2.5, at), (13.5, at));
            }
        }
        Icon::Break => {
            pen.outline(&[(2.5, 2.5), (7.0, 2.5), (5.5, 6.0), (8.0, 8.5), (6.5, 13.5), (2.5, 13.5)]);
            pen.outline(&[(9.0, 2.5), (13.5, 2.5), (13.5, 13.5), (8.5, 13.5), (10.0, 8.5), (7.5, 6.0)]);
        }
        Icon::Portals => {
            pen.rect((2.5, 2.5), (13.5, 13.5), 1.0);
            pen.rect((5.5, 5.5), (10.5, 10.5), 0.5);
        }
        _ => {
            pen.path(&[(4.0, 14.0), (4.0, 2.0), (12.0, 2.0), (12.0, 14.0)]);
            pen.line((2.5, 14.0), (13.5, 14.0));
            pen.dot((10.0, 8.5), 0.9);
        }
    }
}

/// Getting about: a map, a target, walking, shoving, flying, a car, a
/// road.
fn moving(pen: &Pen, icon: Icon) {
    match icon {
        Icon::Map => {
            pen.outline(&[(2.0, 4.0), (6.0, 2.5), (10.0, 4.0), (14.0, 2.5), (14.0, 12.0), (10.0, 13.5), (6.0, 12.0), (2.0, 13.5)]);
            pen.line((6.0, 2.5), (6.0, 12.0));
            pen.line((10.0, 4.0), (10.0, 13.5));
        }
        Icon::Target => {
            pen.circle((8.0, 8.0), 4.5);
            for (from, to) in [((8.0, 1.5), (8.0, 4.5)), ((8.0, 11.5), (8.0, 14.5)), ((1.5, 8.0), (4.5, 8.0)), ((11.5, 8.0), (14.5, 8.0))] {
                pen.line(from, to);
            }
        }
        Icon::Walk => {
            pen.circle((9.0, 3.0), 1.5);
            pen.line((8.6, 5.0), (7.6, 9.5));
            pen.path(&[(5.0, 14.0), (7.6, 9.5), (10.0, 14.0)]);
            pen.path(&[(5.0, 8.0), (8.3, 6.0), (11.0, 8.5)]);
        }
        Icon::Shove => {
            pen.line((12.0, 3.0), (12.0, 13.0));
            pen.line((2.5, 8.0), (9.0, 8.0));
            pen.path(&[(6.0, 5.0), (9.0, 8.0), (6.0, 11.0)]);
        }
        Icon::Fly => {
            pen.outline(&[(2.0, 8.0), (14.0, 2.5), (10.5, 13.5), (8.0, 9.5)]);
            pen.line((8.0, 9.5), (14.0, 2.5));
        }
        Icon::Car => {
            pen.outline(&[(2.0, 11.0), (2.0, 8.0), (4.0, 7.5), (5.5, 4.5), (10.5, 4.5), (12.0, 7.5), (14.0, 8.0), (14.0, 11.0)]);
            pen.circle((5.0, 11.5), 1.5);
            pen.circle((11.0, 11.5), 1.5);
        }
        _ => {
            pen.line((2.0, 4.0), (14.0, 4.0));
            pen.line((2.0, 12.0), (14.0, 12.0));
            for x in [2.0, 6.5, 11.0] {
                pen.line((x, 8.0), (x + 3.0, 8.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_of_the_kit_names_an_icon() {
        use crate::gui::kit::glyph;
        let glyphs = [
            glyph::EXPORT, glyph::RANDOM, glyph::FRAME, glyph::WORLD, glyph::GO, glyph::EYE, glyph::PLAY, glyph::STOP,
            glyph::PAUSE, glyph::UNDO, glyph::REDO, glyph::SAVE, glyph::OPEN, glyph::DELETE, glyph::BOOKMARK, glyph::SCAN, glyph::SETTINGS, glyph::HELP,
            glyph::INFO, glyph::PREV, glyph::NEXT, glyph::BOX, glyph::BONES, glyph::TURN, glyph::LIGHT, glyph::MOON, glyph::WIND,
            glyph::CLOSE, glyph::MORE,
        ];
        for g in glyphs {
            assert!(Icon::for_glyph(g).is_some(), "no icon for {g:?}");
        }
        assert_eq!(Icon::for_glyph("N"), None);
        assert_eq!(Icon::for_glyph("\u{2039}"), Some(Icon::Prev));
    }

    #[test]
    fn every_icon_draws_inside_its_box() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(SIZE, SIZE));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for icon in ALL {
                draw(ui.painter(), rect, icon, Color32::WHITE);
            }
        });
        // The font atlas is not uploaded anywhere here.
        output.textures_delta.clear();
        assert!(output.shapes.len() >= ALL.len());
        for clipped in &output.shapes {
            let bounds = clipped.shape.visual_bounding_rect();
            assert!(rect.expand(STROKE).contains_rect(bounds), "{bounds:?} reaches out of {rect:?}");
        }
    }

    /// Every icon, for the tests.
    const ALL: [Icon; 49] = [
        Icon::Search, Icon::Export, Icon::Folder, Icon::Open, Icon::Random, Icon::Frame, Icon::World, Icon::Go, Icon::Eye, Icon::EyeOff,
        Icon::Play, Icon::Stop, Icon::Pause, Icon::Undo, Icon::Redo, Icon::Save, Icon::Delete, Icon::Bookmark, Icon::Scan, Icon::Turn,
        Icon::Settings, Icon::Help, Icon::Info, Icon::Theme, Icon::Prev, Icon::Next, Icon::Box, Icon::Bones, Icon::Light, Icon::Moon,
        Icon::Wind, Icon::Close, Icon::More, Icon::Map, Icon::Target, Icon::Freeze, Icon::Walk, Icon::Solid, Icon::Shove, Icon::Break,
        Icon::Fly, Icon::Clock, Icon::Door, Icon::Car, Icon::Portals, Icon::Road, Icon::Cloud, Icon::Plus, Icon::Minus,
    ];
}
