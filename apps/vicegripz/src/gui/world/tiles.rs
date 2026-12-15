//! The map as tiles: the world's square cut into tiles of 256 pixels at
//! levels that halve the metres a pixel stands for, each drawn on a
//! thread of its own from the placements in it and kept as a texture.
//! Far out a tile is the density of placements; nearer each one is its
//! model's box seen from above (its footprint) in its category's colour,
//! the small ones dots, the higher drawn over the lower.
//!
//! The map and the 3D view's minimap ask for the tiles they show every
//! frame ([`Tiles::get`]); what is missing is drawn on two threads, the
//! nearest to the middle of what is shown first, and meanwhile the
//! nearest coarser tile kept stands in for it, stretched.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use eframe::egui;
use vg_content::category::{self, Category};
use vg_content::world::World;

use super::{Data, named};
use crate::gui::theme;

/// A tile's side in pixels.
pub const TILE: usize = 256;
/// Levels: 0 is the whole world in one tile.
pub const LEVELS: u8 = 12;
/// Metres a pixel stands for at and above which a tile is the density.
const DENSITY: f32 = 6.0;
/// Below this, scenario points are drawn too.
const POINTS: f32 = 1.2;
/// Below this, the entities of interiors are drawn too.
const INSIDE: f32 = 0.3;
/// How far beyond a tile a placement may stand whose footprint reaches
/// into it.
const REACH: f32 = 400.0;
/// Tiles kept as textures at most, and drawn at once.
const KEPT: usize = 420;
const THREADS: usize = 2;
/// Tiles handed to the GPU in a frame at most (a quarter MiB each).
const UPLOADS: usize = 2;

/// A tile: its level and its column and row from the world's north-west
/// corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub z: u8,
    pub x: i32,
    pub y: i32,
}

/// The square of the world the tiles cut up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub west: f32,
    pub north: f32,
    /// The side of the square (the tile of level 0) in metres.
    pub span: f32,
}

impl Grid {
    /// The square about the box from `low` to `high`, a little larger.
    pub fn new(low: [f32; 2], high: [f32; 2]) -> Grid {
        let span = ((high[0] - low[0]).max(high[1] - low[1]) * 1.04).max(64.0);
        let middle = [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5];
        Grid { west: middle[0] - span * 0.5, north: middle[1] + span * 0.5, span }
    }

    /// A tile's side in metres at level `z`.
    pub fn tile_span(&self, z: u8) -> f32 {
        self.span / f32::from(1u16 << z.min(15))
    }

    /// Metres a pixel of a tile stands for at level `z`.
    pub fn per_pixel(&self, z: u8) -> f32 {
        self.tile_span(z) / TILE as f32
    }

    /// The coarsest level whose pixels are no larger than `per_pixel`
    /// metres (a fifth larger allowed), within the levels there are.
    pub fn level(&self, per_pixel: f32) -> u8 {
        let wanted = (self.span / TILE as f32 / (per_pixel * 1.2).max(1e-6)).log2().ceil();
        wanted.clamp(0.0, f32::from(LEVELS - 1)) as u8
    }

    /// The tile's corners: west, north, east, south.
    pub fn bounds(&self, key: Key) -> [f32; 4] {
        let side = self.tile_span(key.z);
        let west = self.west + key.x as f32 * side;
        let north = self.north - key.y as f32 * side;
        [west, north, west + side, north - side]
    }

    /// The tiles of level `z` the box from `low` to `high` reaches into
    /// (columns, then rows), within the square.
    pub fn covering(&self, z: u8, low: [f32; 2], high: [f32; 2]) -> (std::ops::RangeInclusive<i32>, std::ops::RangeInclusive<i32>) {
        let side = self.tile_span(z);
        let last = (1i32 << z) - 1;
        let column = |x: f32| (((x - self.west) / side).floor() as i32).clamp(0, last);
        let row = |y: f32| (((self.north - y) / side).floor() as i32).clamp(0, last);
        (column(low[0])..=column(high[0]), row(high[1])..=row(low[1]))
    }
}

/// What tiles are drawn from, once per world and dictionary of names:
/// each placement's category, and the scenario points by cell.
pub struct Source {
    pub data: Arc<Data>,
    gathered: Option<Arc<named::Gathered>>,
    theme: usize,
    pub grid: Grid,
    generation: u64,
    index: OnceLock<MapIndex>,
}

struct MapIndex {
    categories: Vec<u8>,
    points: Vec<u32>,
    point_cells: HashMap<(i32, i32), std::ops::Range<u32>>,
}

/// The cell side scenario points are looked up by.
const POINT_CELL: f32 = 256.0;

fn point_cell(p: [f32; 3]) -> (i32, i32) {
    ((p[0] / POINT_CELL).floor() as i32, (p[1] / POINT_CELL).floor() as i32)
}

impl MapIndex {
    fn new(world: &World, uses: Option<&category::Uses>) -> MapIndex {
        let categories = world.index.placements.iter().map(|p| category::of(world, p, false, uses) as u8).collect();
        let all = &world.index.points;
        let mut points: Vec<u32> = (0..all.len() as u32).collect();
        points.sort_by_key(|&n| point_cell(all[n as usize].position));
        let mut point_cells = HashMap::new();
        let mut start = 0;
        while start < points.len() {
            let cell = point_cell(all[points[start] as usize].position);
            let run = points[start..].iter().take_while(|&&n| point_cell(all[n as usize].position) == cell).count();
            point_cells.insert(cell, start as u32..(start + run) as u32);
            start += run;
        }
        MapIndex { categories, points, point_cells }
    }
}

impl Source {
    fn index(&self) -> &MapIndex {
        self.index.get_or_init(|| MapIndex::new(&self.data.world, self.gathered.as_ref().map(|g| &g.uses)))
    }
}

/// A tile's pixels, RGBA.
pub type Pixels = Vec<u8>;

fn rgb(c: [f32; 4]) -> [u8; 3] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)[..3].try_into().unwrap_or([0; 3])
}

/// The density's colours from one placement to many: the map's ground,
/// then the theme's gradient, dim to bright.
fn density_colour(palette: &theme::Palette, count: u32) -> [u8; 3] {
    let ground = palette.map_bg();
    let colour = if count == 0 {
        ground
    } else {
        let t = ((count as f32).ln() / 6.5).clamp(0.0, 1.0);
        if t < 0.35 {
            theme::mix(theme::mix(ground, palette.accent, 0.25), palette.accent, t / 0.35 * 0.7)
        } else {
            palette.gradient((t - 0.35) / 0.65)
        }
    };
    let [r, g, b, _] = colour.to_array();
    [r, g, b]
}

fn ground() -> [u8; 3] {
    let [r, g, b, _] = theme::palette().map_bg().to_array();
    [r, g, b]
}

/// A tile being painted: pixels and the blending of a colour into one.
struct Canvas {
    rgba: Pixels,
}

impl Canvas {
    fn new(ground: [u8; 3]) -> Canvas {
        let mut rgba = vec![255u8; TILE * TILE * 4];
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[..3].copy_from_slice(&ground);
        }
        Canvas { rgba }
    }

    fn blend(&mut self, x: i32, y: i32, colour: [u8; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= TILE as i32 || y >= TILE as i32 {
            return;
        }
        let at = (y as usize * TILE + x as usize) * 4;
        for (i, c) in colour.iter().enumerate() {
            let old = f32::from(self.rgba[at + i]);
            self.rgba[at + i] = (old + (f32::from(*c) - old) * alpha) as u8;
        }
    }

    /// Fills the convex polygon `points` (pixels), each pixel whose
    /// middle is inside.
    fn fill(&mut self, points: &[[f32; 2]], colour: [u8; 3], alpha: f32) {
        let top = points.iter().map(|p| p[1]).fold(f32::MAX, f32::min).max(0.0);
        let bottom = points.iter().map(|p| p[1]).fold(f32::MIN, f32::max).min(TILE as f32);
        let mut y = top.floor() as i32;
        while (y as f32) < bottom {
            let row = y as f32 + 0.5;
            let (mut from, mut to) = (f32::MAX, f32::MIN);
            for (n, a) in points.iter().enumerate() {
                let b = points[(n + 1) % points.len()];
                if (a[1] <= row) != (b[1] <= row) {
                    let x = a[0] + (row - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    from = from.min(x);
                    to = to.max(x);
                }
            }
            let (left, right) = ((from - 0.5).ceil().max(0.0) as i32, ((to - 0.5).floor()).min(TILE as f32 - 1.0) as i32);
            for x in left..=right {
                self.blend(x, y, colour, alpha);
            }
            y += 1;
        }
    }

    /// A line from `a` to `b`, a pixel wide.
    fn line(&mut self, a: [f32; 2], b: [f32; 2], colour: [u8; 3], alpha: f32) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil().clamp(1.0, 4.0 * TILE as f32) as i32;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            self.blend((a[0] + (b[0] - a[0]) * t).floor() as i32, (a[1] + (b[1] - a[1]) * t).floor() as i32, colour, alpha);
        }
    }

    fn dot(&mut self, at: [f32; 2], size: i32, colour: [u8; 3], alpha: f32) {
        let (x, y) = ((at[0] - size as f32 * 0.5).round() as i32, (at[1] - size as f32 * 0.5).round() as i32);
        for dy in 0..size {
            for dx in 0..size {
                self.blend(x + dx, y + dy, colour, alpha);
            }
        }
    }
}

/// A placement as the tile draws it: its outline in pixels, the height
/// of its top, its category.
struct Footprint {
    corners: [[f32; 2]; 4],
    top: f32,
    category: u8,
    /// A large flat piece (ground, a road): drawn faint, without an
    /// outline.
    flat: bool,
}

/// What a tile shows of a placement: its footprint, or a dot where that
/// is under two pixels.
enum Mark {
    Print(Footprint),
    Dot([f32; 2], u8),
}

/// A tile's place in the world: where its pixels lie.
#[derive(Clone, Copy)]
struct Frame {
    west: f32,
    north: f32,
    per_pixel: f32,
}

impl Frame {
    fn pixel(&self, x: f32, y: f32) -> [f32; 2] {
        [(x - self.west) / self.per_pixel, (self.north - y) / self.per_pixel]
    }
}

/// How the placement `p` of `category` shows on the tile, if it does:
/// its model's box seen from above (the corners of its floor).
fn mark(world: &World, p: &vg_content::world::Placement, category: u8, frame: Frame) -> Option<Mark> {
    let model = world.model(p.model)?;
    let m = p.matrix();
    let (low, high) = (model.low, model.high);
    let place = |x: f32, y: f32| {
        let at = [0, 1].map(|r| m[r][0] * x + m[r][1] * y + m[r][2] * low[2] + m[r][3]);
        frame.pixel(at[0], at[1])
    };
    let corners = [place(low[0], low[1]), place(high[0], low[1]), place(high[0], high[1]), place(low[0], high[1])];
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for c in &corners {
        lo = [lo[0].min(c[0]), lo[1].min(c[1])];
        hi = [hi[0].max(c[0]), hi[1].max(c[1])];
    }
    let side = TILE as f32 + 1.0;
    if hi[0] < -1.0 || hi[1] < -1.0 || lo[0] > side || lo[1] > side {
        return None;
    }
    if (hi[0] - lo[0]).max(hi[1] - lo[1]) < 2.0 {
        return Some(Mark::Dot([(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5], category));
    }
    let across = (high[0] - low[0]).max(high[1] - low[1]) * p.scale[0].abs();
    let tall = (high[2] - low[2]) * p.scale[1].abs();
    let top = m[2][3] + (0..3).map(|a| m[2][a] * if m[2][a] > 0.0 { high[a] } else { low[a] }).sum::<f32>();
    // Ground, roads, terrain tiles: wide and low.
    Some(Mark::Print(Footprint { corners, top, category, flat: across > 50.0 && tall < across * 0.35 }))
}

/// The density of a tile: placements of the finest level per pixel.
fn density(world: &World, frame: Frame, bounds: [f32; 4]) -> Pixels {
    let [west, north, east, south] = bounds;
    let mut counts = vec![0u32; TILE * TILE];
    world.in_box([west, south], [east, north], |n| {
        let p = &world.index.placements[n as usize];
        let [x, y] = frame.pixel(p.position[0], p.position[1]);
        let inside = (0.0..TILE as f32).contains(&x) && (0.0..TILE as f32).contains(&y);
        if inside && vg_content::world::FINEST.contains(&p.level) {
            counts[y as usize * TILE + x as usize] += 1;
        }
    });
    let palette = *theme::palette();
    let mut canvas = Canvas::new(ground());
    paint_water(&mut canvas, &world.water, frame, bounds);
    for (pixel, &count) in canvas.rgba.chunks_exact_mut(4).zip(&counts) {
        // Water shows where nothing stands.
        if count > 0 {
            pixel[..3].copy_from_slice(&density_colour(&palette, count));
        }
    }
    canvas.rgba
}

/// The water's colour on the map: the sea dark blue, inland water (lakes,
/// rivers, pools) lighter and greener the higher it lies.
fn water_colour(quad: &vg_content::water::Quad) -> [u8; 3] {
    const SEA: [f32; 3] = [28.0, 62.0, 112.0];
    const HIGH: [f32; 3] = [58.0, 138.0, 160.0];
    let t = if quad.height <= 1.0 { 0.0 } else { (0.4 + quad.height / 100.0).min(1.0) };
    std::array::from_fn(|c| (SEA[c] + (HIGH[c] - SEA[c]) * t) as u8)
}

/// Fills the water quads that reach into the tile, under everything else.
fn paint_water(canvas: &mut Canvas, water: &vg_content::water::Water, frame: Frame, bounds: [f32; 4]) {
    let [west, north, east, south] = bounds;
    let middle = [(west + east) * 0.5, (north + south) * 0.5];
    let reach = ((east - west).powi(2) + (north - south).powi(2)).sqrt() * 0.5;
    for quad in water.near(middle, reach).filter(|q| !q.invisible) {
        let corners = [frame.pixel(quad.min[0], quad.max[1]), frame.pixel(quad.max[0], quad.max[1]), frame.pixel(quad.max[0], quad.min[1]), frame.pixel(quad.min[0], quad.min[1])];
        canvas.fill(&corners, water_colour(quad), 0.9);
    }
}

/// Draws the tile `key`: the density far out, footprints near.
pub fn render(source: &Source, key: Key) -> Pixels {
    let grid = &source.grid;
    let world = &source.data.world;
    let per_pixel = grid.per_pixel(key.z);
    let bounds = grid.bounds(key);
    let [west, north, east, south] = bounds;
    let frame = Frame { west, north, per_pixel };
    if per_pixel >= DENSITY {
        return density(world, frame, bounds);
    }
    let index = source.index();
    let mut marks = Vec::new();
    let reach = REACH.min(per_pixel * TILE as f32 * 4.0).max(60.0);
    world.in_box([west - reach, south - reach], [east + reach, north + reach], |n| {
        let category = index.categories[n as usize];
        let p = &world.index.placements[n as usize];
        // What stands inside buildings only near, else the buildings
        // are hidden under it.
        let hidden = category == Category::StandIn as u8 || (p.inside != 0 && per_pixel > INSIDE);
        if !hidden && let Some(mark) = mark(world, p, category, frame) {
            marks.push(mark);
        }
    });
    let mut canvas = Canvas::new(ground());
    paint_water(&mut canvas, &world.water, frame, bounds);
    paint(&mut canvas, marks, per_pixel);
    if per_pixel < POINTS {
        paint_points(&mut canvas, world, index, frame, bounds);
    }
    canvas.rgba
}

/// The colour of a category on the map.
fn colour_of(category: u8) -> [u8; 3] {
    Category::ALL.get(usize::from(category)).map_or([180; 3], |c| rgb(c.colour()))
}

/// The dot's side in pixels for `per_pixel` metres a pixel.
fn dot_size(per_pixel: f32) -> i32 {
    if per_pixel < 0.25 {
        3
    } else if per_pixel < 1.0 {
        2
    } else {
        1
    }
}

/// Paints footprints, the flat ones first and then from the lowest top
/// to the highest, then the dots.
fn paint(canvas: &mut Canvas, marks: Vec<Mark>, per_pixel: f32) {
    let mut prints = Vec::new();
    let mut dots = Vec::new();
    for mark in marks {
        match mark {
            Mark::Print(print) => prints.push(print),
            Mark::Dot(at, category) => dots.push((at, category)),
        }
    }
    prints.sort_by(|a, b| (!a.flat, a.top).partial_cmp(&(!b.flat, b.top)).unwrap_or(std::cmp::Ordering::Equal));
    for print in &prints {
        let colour = colour_of(print.category);
        if print.flat {
            canvas.fill(&print.corners, colour, 0.07);
            continue;
        }
        canvas.fill(&print.corners, colour.map(|c| (f32::from(c) * 0.62) as u8), 0.78);
        let edge = colour.map(|c| c.saturating_add(30));
        for n in 0..4 {
            canvas.line(print.corners[n], print.corners[(n + 1) % 4], edge, 0.55);
        }
    }
    for (at, category) in dots {
        canvas.dot(at, dot_size(per_pixel), colour_of(category), 0.85);
    }
}

/// Paints the scenario points of the tile.
fn paint_points(canvas: &mut Canvas, world: &World, index: &MapIndex, frame: Frame, bounds: [f32; 4]) {
    let [west, north, east, south] = bounds;
    let colour = colour_of(Category::Point as u8);
    let size = dot_size(frame.per_pixel).max(2);
    let (from, to) = (point_cell([west, south, 0.0]), point_cell([east, north, 0.0]));
    for cx in from.0..=to.0 {
        for cy in from.1..=to.1 {
            let Some(range) = index.point_cells.get(&(cx, cy)) else {
                continue;
            };
            for &n in &index.points[range.start as usize..range.end as usize] {
                let p = world.index.points[n as usize].position;
                canvas.dot(frame.pixel(p[0], p[1]), size, colour, 0.9);
            }
        }
    }
}

/// What the threads share: the tiles wanted, nearest first, those being
/// drawn, and what they are drawn from.
#[derive(Default)]
struct Queue {
    wanted: Vec<Key>,
    busy: HashSet<Key>,
    source: Option<Arc<Source>>,
    quit: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

struct Done {
    key: Key,
    generation: u64,
    /// Made into egui's image on the drawing thread, not the window's.
    image: egui::ColorImage,
}

struct Kept {
    texture: egui::TextureHandle,
    generation: u64,
    used: u64,
}

/// A tile to draw: its texture and the part of it to show.
pub struct Piece {
    pub texture: egui::TextureId,
    pub uv: egui::Rect,
}

/// The tiles kept, and the threads drawing them.
#[derive(Default)]
pub struct Tiles {
    shared: Arc<Shared>,
    done: Option<Receiver<Done>>,
    sender: Option<Sender<Done>>,
    kept: HashMap<Key, Kept>,
    /// Tiles drawn and not yet handed to the GPU (a few a frame): not
    /// asked for again meanwhile. Asking again drew them over and over,
    /// faster than they were handed over, and the queue grew without
    /// end (8 GB in minutes on a map 2560 points wide).
    drawn: HashMap<Key, Done>,
    /// Tiles asked for this frame, with how near the middle they are.
    asked: Vec<(f32, Key)>,
    frame: u64,
    generation: u64,
    source: Option<Arc<Source>>,
}

impl Drop for Tiles {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.quit = true;
        }
        self.shared.wake.notify_all();
    }
}

impl Tiles {
    /// Draws from `data` with the names `gathered`: tiles drawn before
    /// are drawn again (and shown until they are).
    pub fn set_source(&mut self, data: &Arc<Data>, gathered: Option<&Arc<named::Gathered>>) {
        let same = self.source.as_ref().is_some_and(|s| {
            Arc::ptr_eq(&s.data, data) && s.gathered.as_ref().map(Arc::as_ptr) == gathered.map(Arc::as_ptr) && s.theme == theme::current()
        });
        if same {
            return;
        }
        let (low, high) = data.world.extent();
        self.generation += 1;
        self.drawn.clear();
        let source = Arc::new(Source {
            data: Arc::clone(data),
            gathered: gathered.cloned(),
            theme: theme::current(),
            grid: Grid::new(low, high),
            generation: self.generation,
            index: OnceLock::new(),
        });
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.source = Some(Arc::clone(&source));
        }
        self.source = Some(source);
    }

    pub fn grid(&self) -> Option<Grid> {
        self.source.as_ref().map(|s| s.grid)
    }

    /// Starts the threads the first time.
    fn start(&mut self, ctx: &egui::Context) {
        if self.sender.is_some() {
            return;
        }
        let (send, done) = channel();
        for _ in 0..THREADS {
            let (shared, send, ctx) = (Arc::clone(&self.shared), send.clone(), ctx.clone());
            std::thread::spawn(move || draw_tiles(&shared, &send, &ctx));
        }
        self.sender = Some(send);
        self.done = Some(done);
    }

    /// At the start of a frame: takes what the threads drew.
    pub fn begin(&mut self, ctx: &egui::Context) {
        self.start(ctx);
        self.frame += 1;
        self.asked.clear();
        let Some(done) = &self.done else {
            return;
        };
        while let Ok(tile) = done.try_recv() {
            if tile.generation == self.generation {
                self.drawn.insert(tile.key, tile);
            }
        }
        let ready: Vec<Key> = self.drawn.keys().take(UPLOADS).copied().collect();
        for key in ready {
            let Some(tile) = self.drawn.remove(&key) else {
                continue;
            };
            let image = tile.image;
            let name = format!("map-{}-{}-{}", tile.key.z, tile.key.x, tile.key.y);
            let texture = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
            self.kept.insert(tile.key, Kept { texture, generation: tile.generation, used: self.frame });
            ctx.request_repaint();
        }
    }

    /// The tile `key` to draw now: itself, else the nearest coarser one
    /// kept (the part of it that covers `key`); it is asked for if it
    /// is not there. `near` orders what is asked (smaller first).
    pub fn get(&mut self, key: Key, near: f32) -> Option<Piece> {
        let frame = self.frame;
        if let Some(kept) = self.kept.get_mut(&key) {
            kept.used = frame;
            if kept.generation != self.generation {
                self.asked.push((near, key));
            }
            return Some(Piece { texture: kept.texture.id(), uv: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)) });
        }
        if !self.drawn.contains_key(&key) {
            self.asked.push((near, key));
        }
        for up in 1..=key.z {
            let parent = Key { z: key.z - up, x: key.x >> up, y: key.y >> up };
            if let Some(kept) = self.kept.get_mut(&parent) {
                kept.used = frame;
                let share = 1.0 / f32::from(1u16 << up);
                let (u, v) = ((key.x - (parent.x << up)) as f32 * share, (key.y - (parent.y << up)) as f32 * share);
                return Some(Piece { texture: kept.texture.id(), uv: egui::Rect::from_min_max(egui::pos2(u, v), egui::pos2(u + share, v + share)) });
            }
        }
        None
    }

    /// At the end of a frame: hands the threads what was asked for and
    /// forgets the tiles not used for longest beyond what is kept.
    pub fn end(&mut self) {
        let mut asked = std::mem::take(&mut self.asked);
        asked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut seen = HashSet::new();
        let wanted: Vec<Key> = asked.into_iter().map(|a| a.1).filter(|k| seen.insert(*k)).collect();
        if let Ok(mut queue) = self.shared.queue.lock() {
            let changed = queue.wanted != wanted;
            queue.wanted = wanted;
            if changed {
                self.shared.wake.notify_all();
            }
        }
        if self.kept.len() > KEPT {
            let mut ages: Vec<(u64, Key)> = self.kept.iter().map(|(k, t)| (t.used, *k)).collect();
            ages.sort_unstable_by_key(|a| a.0);
            for (used, key) in ages.into_iter().take(self.kept.len() - KEPT) {
                if used < self.frame {
                    self.kept.remove(&key);
                }
            }
        }
    }

    /// Tiles are asked for, being drawn or waiting to be handed over.
    pub fn pending(&self) -> bool {
        !self.drawn.is_empty() || self.shared.queue.lock().is_ok_and(|q| !q.wanted.is_empty() || !q.busy.is_empty())
    }
}

/// A drawing thread: the first tile wanted that nobody draws, until the
/// window closes.
fn draw_tiles(shared: &Shared, send: &Sender<Done>, ctx: &egui::Context) {
    loop {
        let (key, source) = {
            let Ok(mut queue) = shared.queue.lock() else {
                return;
            };
            loop {
                if queue.quit {
                    return;
                }
                let free = queue.wanted.iter().position(|k| !queue.busy.contains(k));
                if let (Some(n), Some(source)) = (free, queue.source.clone()) {
                    let key = queue.wanted.remove(n);
                    queue.busy.insert(key);
                    break (key, source);
                }
                queue = match shared.wake.wait(queue) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
        };
        // Every pixel is opaque: as premultiplied, nothing to convert.
        let image = egui::ColorImage::from_rgba_premultiplied([TILE, TILE], &render(&source, key));
        let sent = send.send(Done { key, generation: source.generation, image }).is_ok();
        if let Ok(mut queue) = shared.queue.lock() {
            queue.busy.remove(&key);
        }
        ctx.request_repaint();
        if !sent {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::model::Root;
    use vg_content::world::{Index, ModelEntry, Placement};

    fn placement(x: f32, y: f32, model: u32, level: u8) -> Placement {
        Placement {
            position: [x, y, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model,
            flags: 0,
            distance: -1.0,
            level,
            item: 0,
            ordinal: 0,
            children: 0,
            child_distance: 0.0,
            parent: -1,
            archive: 0,
            inside: 0,
            marks: 0,
            tint: 0,
            set: 0,
            room: 0,
        }
    }

    fn model(name: u32, half: f32, tall: f32) -> ModelEntry {
        ModelEntry {
            name,
            item: 0,
            root: Root::Drawable,
            at: 0,
            sphere: [0.0, 0.0, 0.0, half * 1.5],
            low: [-half, -half, 0.0],
            high: [half, half, tall],
            archive: 0,
        }
    }

    /// A made-up world 1 km across: a building of 40 m at the middle,
    /// a lamp beside it, a stand-in over both, and a corner post.
    pub(super) fn made_up() -> Arc<Data> {
        let index = Index {
            placements: vec![
                placement(500.0, 500.0, 1, 0),
                placement(530.0, 500.0, 2, 0),
                placement(500.0, 500.0, 3, 1),
                placement(0.0, 0.0, 2, 0),
                placement(1000.0, 1000.0, 2, 0),
            ],
            models: vec![model(1, 20.0, 30.0), model(2, 0.2, 4.0), model(3, 100.0, 50.0)],
            ..Index::default()
        };
        let world = World::new(index);
        Arc::new(Data { archives: Vec::new(), world, library: None, counts: HashMap::new(), wardrobes: std::sync::Mutex::default(), ground: Default::default() })
    }

    fn source(data: &Arc<Data>) -> Source {
        let (low, high) = data.world.extent();
        Source { data: Arc::clone(data), gathered: None, theme: 0, grid: Grid::new(low, high), generation: 1, index: OnceLock::new() }
    }

    #[test]
    fn levels_halve_the_metres_a_pixel_stands_for() {
        let grid = Grid::new([0.0, 0.0], [1000.0, 500.0]);
        assert!((grid.span - 1040.0).abs() < 1e-3);
        assert!((grid.per_pixel(1) * 2.0 - grid.per_pixel(0)).abs() < 1e-5);
        // The level asked for has pixels no larger than asked (a fifth
        // larger allowed), and the next coarser has larger ones.
        for per_pixel in [0.05f32, 0.3, 1.0, 2.5, 4.0] {
            let z = grid.level(per_pixel);
            assert!(grid.per_pixel(z) <= per_pixel * 1.2 + 1e-4 || z == LEVELS - 1, "{per_pixel} {z}");
            assert!(z == 0 || grid.per_pixel(z - 1) > per_pixel * 1.2);
        }
        assert_eq!(grid.level(1000.0), 0);
        // A tile's bounds, and the tiles a box covers.
        let key = Key { z: 2, x: 1, y: 3 };
        let [west, north, east, south] = grid.bounds(key);
        assert!((east - west - 260.0).abs() < 1e-3 && (north - south - 260.0).abs() < 1e-3);
        let (columns, rows) = grid.covering(2, [west + 1.0, south + 1.0], [east - 1.0, north - 1.0]);
        assert_eq!((columns, rows), (1..=1, 3..=3));
        let (columns, rows) = grid.covering(2, [-1e6, -1e6], [1e6, 1e6]);
        assert_eq!((columns, rows), (0..=3, 0..=3));
    }

    #[test]
    fn far_out_a_tile_is_the_density_and_near_the_footprints_in_their_colours() {
        let data = made_up();
        let source = source(&data);
        let grid = source.grid;
        let pixel = |rgba: &Pixels, x: usize, y: usize| [rgba[(y * TILE + x) * 4], rgba[(y * TILE + x) * 4 + 1], rgba[(y * TILE + x) * 4 + 2]];
        let ground = ground();
        // At level 0 (4 m a pixel) and smaller: the whole world in one tile.
        let whole = render(&source, Key { z: 0, x: 0, y: 0 });
        let middle = grid.bounds(Key { z: 0, x: 0, y: 0 });
        let at = |rgba: &Pixels, x: f32, y: f32, z: u8, key: Key| {
            let b = grid.bounds(key);
            let pp = grid.per_pixel(z);
            pixel(rgba, ((x - b[0]) / pp) as usize, ((b[1] - y) / pp) as usize)
        };
        assert_ne!(at(&whole, 500.0, 500.0, 0, Key { z: 0, x: 0, y: 0 }), ground, "{middle:?}");
        // Near: the tile about the building, 0.25 m a pixel or so.
        let z = grid.level(0.25);
        let (columns, rows) = grid.covering(z, [500.0, 500.0], [500.0, 500.0]);
        let key = Key { z, x: *columns.start(), y: *rows.start() };
        let near = render(&source, key);
        let inside = at(&near, 505.0, 505.0, z, key);
        let structure = rgb(Category::Structure.colour());
        assert_ne!(inside, ground);
        // Its fill is the structure's colour darkened, not the stand-in's.
        let expected: [u8; 3] = std::array::from_fn(|i| (f32::from(structure[i]) * 0.62) as u8);
        assert!(inside.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 40), "{inside:?} {expected:?}");
        // Outside the building and the lamp the ground shows.
        assert_eq!(at(&near, 500.0, 470.0, z, key), ground);
    }

    #[test]
    fn a_missing_tile_is_stood_in_for_by_the_part_of_a_coarser_one() {
        let ctx = egui::Context::default();
        let mut tiles = Tiles::default();
        let data = made_up();
        tiles.set_source(&data, None);
        let image = egui::ColorImage::new([4, 4], vec![egui::Color32::BLACK; 16]);
        let texture = ctx.load_texture("t", image, egui::TextureOptions::LINEAR);
        let generation = tiles.generation;
        tiles.kept.insert(Key { z: 1, x: 1, y: 0 }, Kept { texture, generation, used: 0 });
        let piece = tiles.get(Key { z: 3, x: 6, y: 1 }, 0.0).unwrap();
        assert_eq!(piece.uv, egui::Rect::from_min_max(egui::pos2(0.5, 0.25), egui::pos2(0.75, 0.5)));
        assert!(tiles.get(Key { z: 3, x: 1, y: 1 }, 0.0).is_none());
        tiles.end();
        let queue = tiles.shared.queue.lock().unwrap();
        assert_eq!(queue.wanted, vec![Key { z: 3, x: 6, y: 1 }, Key { z: 3, x: 1, y: 1 }]);
    }
}
