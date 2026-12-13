//! The 3D view: a camera that orbits a point or flies, what of the
//! instances given lies in view, and the paint callback that has the GPU
//! draw it (`gpu.rs`).

use std::sync::{Arc, Mutex};

use eframe::egui;
use vg_content::raster::Camera;

use super::theme::Backdrop;

use super::gpu::{Frame, Gpu, INSTANCE, Run};

/// A model placed: its matrix (a point of the model to the world) and
/// the box of the model in its own space; the category it is coloured
/// and shown by, and the hours of the day it exists at (bit n for hour
/// n; all bits for always).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    pub model: u64,
    pub matrix: [[f32; 4]; 3],
    pub low: [f32; 3],
    pub high: [f32; 3],
    pub category: u8,
    pub hours: u32,
    /// A scenario point's type (the hash of its name); 0 for a model.
    pub kind: u32,
    /// The row of its models' tint palettes (a placement's `tintValue`).
    pub tint: u8,
    /// The colour a scattered prop's leaves are tinted toward and how much
    /// (`instanced::tint_colour`; zero for none).
    pub tint_colour: [u8; 4],
    /// It stands inside an interior (lit less by the sky).
    pub indoors: bool,
    /// Its room among the view's `rooms`, from 1 (0: none known).
    pub room: u16,
    /// From and to how far from the eye its list draws it, for a prop of
    /// an instance list (`scene::ListedProp::range`): it dithers in and
    /// out at the ends ([`list_fade`]). 0 to infinity for any other.
    pub range: [f32; 2],
}

/// Added to an instance's palette row for the GPU when it stands indoors
/// (`scene.wgsl`'s `INDOORS`).
const INDOORS_ROW: f32 = 256.0;

/// The fourth of an instance's colour for the GPU: its palette row, and
/// whether it stands indoors and in which room (indoors: the row plus
/// [`INDOORS_ROW`] times one more than the room's number from 0, or than
/// [`NO_ROOM`]).
fn palette_row(instance: &Instance) -> f32 {
    if !instance.indoors {
        return f32::from(instance.tint);
    }
    let room = if instance.room > 0 { f32::from(instance.room - 1) } else { NO_ROOM };
    f32::from(instance.tint) + INDOORS_ROW * (1.0 + room)
}

/// The room number of an indoor instance whose room is not known (above
/// every room's: `room_light::MOST_ROOMS`).
const NO_ROOM: f32 = 60_001.0;

/// How far from the eye water quads are drawn, seen from above (metres).
const WATER_REACH: f32 = 8000.0;

/// The height of the sea's surface in the world's space, in metres: the
/// water quads' sea (`vg_content::water`).
pub const SEA_LEVEL: f32 = 0.3;

/// Every hour of the day.
pub const ALWAYS: u32 = (1 << 24) - 1;

impl Instance {
    /// A model placed, of category 0, always there.
    pub fn plain(model: u64, matrix: [[f32; 4]; 3], low: [f32; 3], high: [f32; 3]) -> Instance {
        Instance {
            model,
            matrix,
            low,
            high,
            category: 0,
            hours: ALWAYS,
            kind: 0,
            tint: 0,
            tint_colour: [0; 4],
            indoors: false,
            room: 0,
            range: [0.0, f32::INFINITY],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Turn about a point; the wheel moves nearer and farther.
    Orbit,
    /// Move with W A S D (Q down, E up), look by dragging.
    Fly,
}

/// The turn and tilt (radians) a view looks at what it is shown from
/// ([`View3d::look_at`]); `title-render --view world` frames the same.
pub const LOOK_AT_TURN_TILT: (f32, f32) = (0.52, 0.61);
/// A region's view distance per metre of its radius (`world/loading.rs`).
pub const REGION_DISTANCE_PER_RADIUS: f32 = 1.3;

pub struct View3d {
    pub gpu: Arc<Mutex<Gpu>>,
    pub mode: Mode,
    /// What an orbit turns about and how far from it the eye is.
    pub target: [f32; 3],
    pub distance: f32,
    /// The direction looked in: turned about the up axis (0 north) and
    /// tilted down, in radians.
    pub turn: f32,
    pub tilt: f32,
    /// Where a flight is.
    pub eye: [f32; 3],
    pub wire: bool,
    pub textured: bool,
    /// Instances in view at the last frame, and all given.
    pub seen: (usize, usize),
    /// The pointer moves something else (the gizmo): the camera stays.
    pub frozen: bool,
    /// One colour per instance by its category, lit by the face.
    pub flat: bool,
    /// The colour of each category (others grey).
    pub palette: Vec<[f32; 4]>,
    /// Categories not shown (bit n for category n).
    pub hidden: u64,
    /// Only what exists at this hour is shown.
    pub hour: Option<u32>,
    /// Of the scenario points, only those of this type are shown.
    pub only_kind: Option<u32>,
    /// Models not shown, by key (the self-test's `hidename`).
    pub hidden_models: std::collections::HashSet<u64>,
    /// Each layer's runs of a model, kept while its key stands.
    pub kept_runs: Vec<KeptRuns>,
    /// Instances in view at the last frame by category.
    pub seen_by: Vec<usize>,
    /// Metres a second a flight moves; 0 follows the orbit's distance.
    pub speed: f32,
    /// What is painted behind the models.
    pub backdrop: Backdrop,
    /// Reads the larger mips of the textures as the GPU asks for them
    /// (`streamer.rs`); without one textures come whole.
    pub streamer: Option<super::streamer::Streamer>,
    /// Night: a moon for a sun, the lamps and signs lit.
    pub night: bool,
    /// The sea is drawn at sea level (the world's views).
    pub sea: bool,
    /// The world's lights about what is shown, drawn at night
    /// (`lamps.rs`).
    pub lights: Vec<vg_content::lights::Light>,
    /// The windows lit at night about what is shown (`lamps.rs`).
    pub windows: Vec<vg_content::windows::Window>,
    /// The lights and windows chosen for the last frame.
    pub chosen: super::lamps::Chosen,
    /// The timecycle's hour and weather the view is lit by, once read
    /// (`daylight.rs`).
    pub daylight: super::daylight::Daylight,
    /// Frames drawn since the light last changed: the exposure adapts
    /// over some frames after (`steady`).
    pub steadiness: Steadiness,
    /// The sun set by hand: its azimuth about the view (0 behind the eye,
    /// lighting what is seen from the front; 180 facing the eye, lighting
    /// it from behind) and its elevation, in degrees; `None` the
    /// timecycle's or the fixed sun.
    pub sun: Option<[f32; 2]>,
    /// The level's visible water quads (`vg_content::water`), shaded under
    /// the timecycle in place of the flat sea.
    pub water: Vec<vg_content::water::Quad>,
    /// The wind's switch and clock (`wind.rs`).
    pub wind: super::wind::Wind,
    /// The rooms of the indoor instances (`Instance::room`), lit through
    /// their openings.
    pub rooms: Arc<Vec<super::gpu::RoomLight>>,
    /// Which of `rooms` (from 1) each interior's room is, by its interior
    /// instance and room: the room a light stands in (`Light::room`).
    pub room_numbers: Arc<std::collections::HashMap<(u32, u16), u16>>,
    /// The eye stands in an interior: its rooms' lights are lit by day
    /// too (the outside's only at night).
    pub indoors: bool,
    /// From inside an interior: the part of the screen the world about it
    /// is seen through, and the first of the layers drawn that is of that
    /// world (`Frame::outside_clip`); `None` draws every layer whole.
    pub outside_cut: Option<([f32; 4], usize)>,
    /// The particles to draw this frame (`crate::ptx`), set by the view's
    /// owner; the view draws again every frame while there are any.
    pub particles: Option<Arc<crate::ptx::DrawList>>,
}

/// How the models are drawn: textured, in their materials' plain
/// colours, one flat colour per category or material, or as lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Textured,
    Plain,
    Flat,
    Wire,
}

/// A part of the gizmo the pointer can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The arrow along the world's x, y or z axis.
    Axis(usize),
    /// The ring about the up axis.
    Turn,
}

/// The gizmo about a point as it appears on the view: arrows along the
/// world's axes and a ring about the up axis, in the view's points.
#[derive(Debug, Clone, PartialEq)]
pub struct Gizmo {
    pub centre: egui::Pos2,
    pub ends: [Option<egui::Pos2>; 3],
    pub ring: Vec<egui::Pos2>,
    /// The length of an arrow in the world.
    pub length: f32,
}

/// The distance from `p` to the segment from `a` to `b`.
fn to_segment(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

impl Gizmo {
    /// The handle at `p`, an arrow before the ring.
    pub fn hit(&self, p: egui::Pos2) -> Option<Handle> {
        for (axis, end) in self.ends.iter().enumerate() {
            if let Some(end) = end
                && to_segment(p, self.centre + (*end - self.centre) * 0.3, *end) < 7.0
            {
                return Some(Handle::Axis(axis));
            }
        }
        let near_ring = self.ring.windows(2).any(|w| to_segment(p, w[0], w[1]) < 6.0);
        near_ring.then_some(Handle::Turn)
    }

    /// How far a drag of `delta` along the arrow of `axis` moves, in the
    /// world: the drag's share along the arrow as it appears.
    pub fn along(&self, axis: usize, delta: egui::Vec2) -> f32 {
        let Some(end) = self.ends[axis] else {
            return 0.0;
        };
        let arrow = end - self.centre;
        delta.dot(arrow) / arrow.length_sq().max(1.0) * self.length
    }

    pub fn draw(&self, painter: &egui::Painter, active: Option<Handle>) {
        let colours = [
            egui::Color32::from_rgb(230, 70, 60),
            egui::Color32::from_rgb(80, 200, 80),
            egui::Color32::from_rgb(70, 120, 240),
        ];
        let width = |h: Handle| if active == Some(h) { 4.0 } else { 2.5 };
        let ring = egui::Color32::from_rgb(250, 210, 50);
        painter.add(egui::Shape::line(self.ring.clone(), egui::Stroke::new(width(Handle::Turn), ring)));
        for (axis, end) in self.ends.iter().enumerate() {
            if let Some(end) = end {
                let stroke = egui::Stroke::new(width(Handle::Axis(axis)), colours[axis]);
                painter.line_segment([self.centre, *end], stroke);
                painter.circle_filled(*end, 5.0, colours[axis]);
            }
        }
    }
}

/// The frames drawn since the light last changed, and what it was (night,
/// hour, weather, the world's lights).
#[derive(Default)]
pub struct Steadiness {
    frames: u32,
    look: (bool, u32, String, usize, [u32; 2]),
}

/// Frames the timecycle's exposure takes to adapt to a change of light
/// (it moves 8 % of the way a frame: `exposure.wgsl`).
const ADAPT_FRAMES: u32 = 60;

/// The six planes of what a camera sees, each as (a, b, c, d) with
/// a x + b y + c z + d >= 0 inside.
fn planes(clip: &[[f32; 4]; 4]) -> [[f32; 4]; 6] {
    let row = |r: usize| clip[r];
    let add = |a: [f32; 4], b: [f32; 4], sign: f32| -> [f32; 4] {
        std::array::from_fn(|i| a[i] + sign * b[i])
    };
    [
        add(row(3), row(0), 1.0),
        add(row(3), row(0), -1.0),
        add(row(3), row(1), 1.0),
        add(row(3), row(1), -1.0),
        // Depth runs from 0 at the near plane to 1 at the far.
        row(2),
        add(row(3), row(2), -1.0),
    ]
}

/// Whether the box (`low`, `high`) placed by `matrix` reaches into the
/// space the planes bound.
pub fn in_view(planes: &[[f32; 4]; 6], matrix: &[[f32; 4]; 3], low: [f32; 3], high: [f32; 3]) -> bool {
    let middle: [f32; 3] = std::array::from_fn(|i| (low[i] + high[i]) * 0.5);
    let half: [f32; 3] = std::array::from_fn(|i| (high[i] - low[i]) * 0.5);
    let centre: [f32; 3] = std::array::from_fn(|r| {
        matrix[r][0] * middle[0] + matrix[r][1] * middle[1] + matrix[r][2] * middle[2] + matrix[r][3]
    });
    planes.iter().all(|p| {
        // How far the box reaches along the plane's normal.
        let reach: f32 = (0..3)
            .map(|axis| {
                (p[0] * matrix[0][axis] + p[1] * matrix[1][axis] + p[2] * matrix[2][axis]).abs()
                    * half[axis]
            })
            .sum();
        p[0] * centre[0] + p[1] * centre[1] + p[2] * centre[2] + p[3] >= -reach
    })
}

/// The sphere about the box of `instance` in the world: middle, radius.
/// The category of the props of instance lists, which are left out
/// where they would be drawn smaller than [`LEAST_SCATTERED`] of the
/// view's half height (tens of thousands of plants and stones in a wild
/// region, most a few pixels across from where an orbit looks).
const SCATTERED: u8 = vg_content::category::Category::Scattered as u8;
const LEAST_SCATTERED: f32 = 1.0 / 400.0;

/// Whether `instance` is drawn smaller than [`LEAST_SCATTERED`] of the
/// view's half height from `eye` (`tan_half` the tangent of half the
/// view's angle; 0 for a view without perspective, where nothing is).
/// Compared as squares: it runs for every scattered prop each frame (a
/// hundred thousand in a city region), and the square roots of
/// [`sphere`] and of the distance were most of its time.
fn too_small(instance: &Instance, eye: [f32; 3], tan_half: f32) -> bool {
    if tan_half <= 0.0 {
        return false;
    }
    let [x, y, z, radius_squared] = sphere_squared(instance);
    let far_squared = (x - eye[0]).powi(2) + (y - eye[1]).powi(2) + (z - eye[2]).powi(2);
    radius_squared < far_squared * (tan_half * LEAST_SCATTERED).powi(2)
}

/// A number no layer has been kept under before ([`View3d::show_layers_kept`]).
pub fn layer_key() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Where each model's run of a layer starts and ends, kept from frame
/// to frame while the layer's key, place and length stand.
///
/// Most of a city region's placements are of models not yet on the GPU
/// (some 130,000 of 150,000 in a busy view): finding their runs again
/// read all of them (over 16 MB) every frame, more than a millisecond of
/// the window's thread waiting on memory; kept, a run of a model not
/// there is passed over without reading its placements.
#[derive(Default)]
pub struct KeptRuns {
    key: Option<(u64, usize, usize)>,
    runs: Vec<(u32, u32)>,
}

impl KeptRuns {
    /// The runs of `layer` (from and to), found again unless `key` (with
    /// the layer's place and length) is the one they were found under.
    fn of(&mut self, layer: &[Instance], key: Option<u64>) -> &[(u32, u32)] {
        let key = key.map(|k| (k, layer.as_ptr() as usize, layer.len()));
        if key.is_none() || key != self.key {
            self.runs.clear();
            let mut start = 0;
            for run in layer.chunk_by(|a, b| a.model == b.model) {
                self.runs.push((start as u32, (start + run.len()) as u32));
                start += run.len();
            }
            self.key = key;
        }
        &self.runs
    }
}

/// Adds the placements `in_view` of one model to `frame`, one run of
/// draws for each level of detail their distances take (the model's
/// `distances`, the finest first; one run at level 0 where it has none).
/// Gives how many it added.
fn push_by_level(palette: &[[f32; 4]], seen_by: &mut [usize], frame: &mut Frame, in_view: &[&Instance], distances: &[f32]) -> usize {
    let Some(model) = in_view.first().map(|instance| instance.model) else {
        return 0;
    };
    let eye = frame.eye;
    let level_of = |instance: &Instance| {
        let [x, y, z, _] = sphere(instance);
        let far = ((x - eye[0]).powi(2) + (y - eye[1]).powi(2) + (z - eye[2]).powi(2)).sqrt();
        vg_content::scene::level_at(distances.iter().map(|d| d * vg_content::scene::DISTANCE_SCALE), far)
    };
    let chosen: Vec<u8> = in_view.iter().map(|instance| level_of(instance)).collect();
    for level in 0..distances.len().max(1) as u8 {
        let first = (frame.instances.len() / INSTANCE) as u32;
        for (instance, _) in in_view.iter().zip(&chosen).filter(|(_, chosen)| **chosen == level) {
            push_instance(palette, seen_by, frame, instance);
        }
        let count = (frame.instances.len() / INSTANCE) as u32 - first;
        if count > 0 {
            frame.draws.push(Run { key: model, first, count, level });
        }
    }
    in_view.len()
}

/// Adds an instance in view to `frame`: its matrix, its sphere, its
/// category's colour (of `palette`) with its palette row as the fourth
/// (the flat mode takes the colour alone); counted in `seen_by`.
fn push_instance(palette: &[[f32; 4]], seen_by: &mut [usize], frame: &mut Frame, instance: &Instance) {
    const GREY: [f32; 4] = [0.7, 0.7, 0.7, 1.0];
    frame.instances.extend(instance.matrix.iter().flatten());
    frame.spheres.push(sphere(instance));
    let category = usize::from(instance.category);
    let colour = palette.get(category).unwrap_or(&GREY);
    let m = &instance.matrix;
    let distance = (0..3).map(|r| (m[r][3] - frame.eye[r]).powi(2)).sum::<f32>().sqrt();
    let (fade, inverted) = list_fade(instance.range, distance);
    frame.instances.extend([packed_colour(*colour), fade, f32::from(u8::from(inverted)), palette_row(instance)]);
    frame.instances.extend(instance.tint_colour.map(|c| f32::from(c) / 255.0));
    if let Some(n) = seen_by.get_mut(category) {
        *n += 1;
    }
}

/// A colour's red, green and blue as bytes in one float, as the whole
/// number red × 65536 + green × 256 + blue (a float holds every one
/// exactly; its bits would not do, a NaN for some colours). The shader
/// unpacks it (`instance_colour` in `gpu/scene.wgsl`); alpha is left out.
pub fn packed_colour(colour: [f32; 4]) -> f32 {
    let [red, green, blue] = [colour[0], colour[1], colour[2]].map(|c| u32::from((c.clamp(0.0, 1.0) * 255.0).round() as u8));
    (red << 16 | green << 8 | blue) as f32
}

/// How much of a prop of an instance list `distance` metres from the eye
/// covers, its list drawing it from and to `range` (`Instance::range`):
/// (the share, whether it is the complement of that share). Past the far
/// end's band it covers less and less, to nothing at the end; in the band
/// before the near end it covers what its finer list leaves (the finer
/// one's far end, with the same band, is there), so the two cross over
/// the same metres and never both fill or both miss a pixel. The title's
/// culler fades its batches so (a screen door, never blending).
pub fn list_fade([near, far]: [f32; 2], distance: f32) -> (f32, bool) {
    if near > 0.0 && distance < near {
        let band = vg_content::scene::fade_band(near).max(1e-3);
        return (((near - distance) / band).clamp(0.0, 1.0), true);
    }
    if !far.is_finite() {
        return (1.0, false);
    }
    let band = vg_content::scene::fade_band(far).max(1e-3);
    (((far - distance) / band).clamp(0.0, 1.0), false)
}

fn sphere(instance: &Instance) -> [f32; 4] {
    let [x, y, z, radius_squared] = sphere_squared(instance);
    [x, y, z, radius_squared.sqrt()]
}

/// As [`sphere`], the radius squared.
fn sphere_squared(instance: &Instance) -> [f32; 4] {
    let m = &instance.matrix;
    let middle: [f32; 3] = std::array::from_fn(|i| (instance.low[i] + instance.high[i]) * 0.5);
    let centre: [f32; 3] = std::array::from_fn(|r| m[r][0] * middle[0] + m[r][1] * middle[1] + m[r][2] * middle[2] + m[r][3]);
    // Each axis's length in the world squared, times its half extent's.
    let radius_squared = (0..3)
        .map(|axis| (m[0][axis] * m[0][axis] + m[1][axis] * m[1][axis] + m[2][axis] * m[2][axis]) * ((instance.high[axis] - instance.low[axis]) * 0.5).powi(2))
        .sum::<f32>();
    [centre[0], centre[1], centre[2], radius_squared]
}

/// Where the ray from `origin` along `direction` passes through the box
/// of `instance`: how far along the ray it enters, if it does.
pub fn enters(instance: &Instance, origin: [f32; 3], direction: [f32; 3]) -> Option<f32> {
    let m = &instance.matrix;
    let middle: [f32; 3] = std::array::from_fn(|i| (instance.low[i] + instance.high[i]) * 0.5);
    let centre: [f32; 3] = std::array::from_fn(|r| {
        m[r][0] * middle[0] + m[r][1] * middle[1] + m[r][2] * middle[2] + m[r][3]
    });
    let (mut near, mut far) = (0f32, f32::MAX);
    for axis in 0..3 {
        // The box's axis in the world, and the ray in steps of it.
        let a = [m[0][axis], m[1][axis], m[2][axis]];
        let length = a[0] * a[0] + a[1] * a[1] + a[2] * a[2];
        if length < 1e-20 {
            return None;
        }
        let along = |v: [f32; 3]| (a[0] * v[0] + a[1] * v[1] + a[2] * v[2]) / length;
        let start = along(std::array::from_fn(|i| origin[i] - centre[i]));
        let step = along(direction);
        let half = (instance.high[axis] - instance.low[axis]) * 0.5;
        if step.abs() < 1e-12 {
            if start.abs() > half {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((-half - start) / step, (half - start) / step);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    (near <= far).then_some(near)
}

/// The instance a ray picks: of those whose box it passes through and
/// that `shown` keeps, the one with the smallest box (a lamp before the
/// ground it stands on).
pub fn pick(
    instances: &[Instance],
    origin: [f32; 3],
    direction: [f32; 3],
    shown: impl Fn(&Instance) -> bool,
) -> Option<usize> {
    (0..instances.len())
        .filter(|&n| shown(&instances[n]) && enters(&instances[n], origin, direction).is_some())
        .min_by(|&a, &b| box_size(&instances[a]).total_cmp(&box_size(&instances[b])))
}

/// How large an instance's box is in the world (the square of its
/// diagonal), by which picking prefers the smaller.
pub fn box_size(i: &Instance) -> f32 {
    (0..3)
        .map(|axis| {
            let a = [i.matrix[0][axis], i.matrix[1][axis], i.matrix[2][axis]];
            let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            (length * (i.high[axis] - i.low[axis])).powi(2)
        })
        .sum()
}

impl View3d {
    /// Whether an instance is shown: its category and model not hidden,
    /// and there at the hour chosen.
    pub fn shows(&self, instance: &Instance) -> bool {
        let category = self.hidden >> u64::from(instance.category.min(63)) & 1 == 0;
        let kind = instance.kind == 0 || self.only_kind.is_none_or(|k| k == instance.kind);
        let model = self.hidden_models.is_empty() || !self.hidden_models.contains(&instance.model);
        category && kind && model && self.hour.is_none_or(|h| instance.hours >> h & 1 != 0)
    }

    /// The ray from the eye through the point `at` of the view drawn in
    /// `rect`: where it starts and its direction.
    pub fn ray(&self, rect: egui::Rect, at: egui::Pos2) -> ([f32; 3], [f32; 3]) {
        let camera = self.camera();
        let [right, up, forward] = camera.axes();
        let reach = (camera.angle * 0.5).tan();
        let x = ((at.x - rect.left()) / rect.width() * 2.0 - 1.0) * reach * rect.width() / rect.height();
        let y = (1.0 - (at.y - rect.top()) / rect.height() * 2.0) * reach;
        (
            camera.eye,
            std::array::from_fn(|i| forward[i] + right[i] * x + up[i] * y),
        )
    }

    /// Draws lines between points of the world over the view in `rect`.
    pub fn lines(&self, ui: &egui::Ui, rect: egui::Rect, lines: &[([f32; 3], [f32; 3])], stroke: egui::Stroke) {
        let camera = self.camera();
        let aspect = rect.width() / rect.height().max(1.0);
        let to_view = |p: [f32; 3]| {
            let seen = camera.project(p, aspect)?;
            Some(egui::pos2(
                rect.left() + (seen[0] * 0.5 + 0.5) * rect.width(),
                rect.top() + (0.5 - seen[1] * 0.5) * rect.height(),
            ))
        };
        let painter = ui.painter().with_clip_rect(rect);
        for &(a, b) in lines {
            if let (Some(a), Some(b)) = (to_view(a), to_view(b)) {
                painter.line_segment([a, b], stroke);
            }
        }
    }

    /// Draws the edges of the box of `instance` over the view in `rect`.
    pub fn outline(&self, ui: &egui::Ui, rect: egui::Rect, instance: &Instance) {
        let camera = self.camera();
        let aspect = rect.width() / rect.height().max(1.0);
        let corner = |n: usize| {
            let p: [f32; 3] = std::array::from_fn(|axis| {
                if n >> axis & 1 == 0 {
                    instance.low[axis]
                } else {
                    instance.high[axis]
                }
            });
            let m = &instance.matrix;
            let world: [f32; 3] =
                std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]);
            let seen = camera.project(world, aspect)?;
            Some(egui::pos2(
                rect.left() + (seen[0] * 0.5 + 0.5) * rect.width(),
                rect.top() + (0.5 - seen[1] * 0.5) * rect.height(),
            ))
        };
        let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 210, 40));
        let painter = ui.painter().with_clip_rect(rect);
        for from in 0..8usize {
            for axis in 0..3 {
                let to = from | 1 << axis;
                if let (true, Some(a), Some(b)) = (to != from, corner(from), corner(to)) {
                    painter.line_segment([a, b], stroke);
                }
            }
        }
    }

    pub fn new() -> View3d {
        View3d {
            gpu: Arc::default(),
            mode: Mode::Orbit,
            target: [0.0; 3],
            distance: 10.0,
            turn: 0.52,
            tilt: 0.61,
            eye: [0.0; 3],
            wire: false,
            textured: true,
            seen: (0, 0),
            frozen: false,
            flat: false,
            palette: Vec::new(),
            hidden: 0,
            only_kind: None,
            hidden_models: std::collections::HashSet::new(),
            kept_runs: Vec::new(),
            hour: None,
            seen_by: Vec::new(),
            speed: 0.0,
            backdrop: Backdrop::Dusk,
            streamer: None,
            night: false,
            sea: false,
            lights: Vec::new(),
            windows: Vec::new(),
            chosen: super::lamps::Chosen::default(),
            daylight: super::daylight::Daylight::default(),
            steadiness: Steadiness::default(),
            sun: None,
            water: Vec::new(),
            wind: super::wind::Wind::default(),
            rooms: Arc::default(),
            room_numbers: Arc::default(),
            indoors: false,
            outside_cut: None,
            particles: None,
        }
    }

    /// The gizmo about the world's point `at` on the view drawn in
    /// `rect`; `None` if the point is behind the eye.
    pub fn gizmo(&self, rect: egui::Rect, at: [f32; 3]) -> Option<Gizmo> {
        let camera = self.camera();
        let aspect = rect.width() / rect.height().max(1.0);
        let to_view = |p: [f32; 3]| {
            let seen = camera.project(p, aspect)?;
            Some(egui::pos2(
                rect.left() + (seen[0] * 0.5 + 0.5) * rect.width(),
                rect.top() + (0.5 - seen[1] * 0.5) * rect.height(),
            ))
        };
        let away: f32 = (0..3).map(|i| (at[i] - camera.eye[i]).powi(2)).sum::<f32>().sqrt();
        let length = away * 0.18;
        let point = |offset: [f32; 3]| to_view(std::array::from_fn(|i| at[i] + offset[i]));
        let ring = (0..=32)
            .filter_map(|n| {
                let (sin, cos) = (n as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
                point([cos * length * 0.7, sin * length * 0.7, 0.0])
            })
            .collect();
        Some(Gizmo {
            centre: to_view(at)?,
            ends: std::array::from_fn(|axis| {
                let mut offset = [0.0; 3];
                offset[axis] = length;
                point(offset)
            }),
            ring,
            length,
        })
    }

    /// Looks at `target` from `distance` away, from the front right.
    pub fn look_at(&mut self, target: [f32; 3], distance: f32) {
        self.target = target;
        self.distance = distance.max(0.01);
        (self.turn, self.tilt) = LOOK_AT_TURN_TILT;
        // The orbit's eye in either mode: in a flight `camera()` keeps the
        // eye where it was, and a region loaded then was chosen about the
        // old eye, far from the middle picked (nothing in view).
        self.eye = Camera::orbit(self.target, self.distance, self.turn, self.tilt).eye;
    }

    /// The direction looked in.
    fn forward(&self) -> [f32; 3] {
        let (sin_turn, cos_turn) = self.turn.sin_cos();
        let (sin_tilt, cos_tilt) = self.tilt.sin_cos();
        [sin_turn * cos_tilt, cos_turn * cos_tilt, -sin_tilt]
    }

    pub fn camera(&self) -> Camera {
        match self.mode {
            Mode::Orbit => Camera::orbit(self.target, self.distance, self.turn, self.tilt),
            Mode::Fly => {
                let forward = self.forward();
                // The orbit's planes follow its distance, which means
                // nothing to a flight: a near plane of a tenth of a metre
                // and a far past what is streamed (the depth buffer is
                // reversed floats, `gpu.rs`).
                Camera {
                    eye: self.eye,
                    target: std::array::from_fn(|i| self.eye[i] + forward[i]),
                    near: 0.1,
                    far: 20_000.0,
                    ..Camera::orbit(self.target, self.distance, self.turn, self.tilt)
                }
            }
        }
    }

    /// Changes the mode, the eye staying where it is.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        match mode {
            Mode::Fly => self.eye = self.camera().eye,
            Mode::Orbit => {
                let forward = self.forward();
                self.target = std::array::from_fn(|i| self.eye[i] + forward[i] * self.distance);
            }
        }
        self.mode = mode;
    }

    fn orbit(&mut self, ui: &egui::Ui, response: &egui::Response) {
        let drag = response.drag_delta();
        if response.dragged_by(egui::PointerButton::Primary) {
            self.turn += drag.x * 0.008;
            self.tilt = (self.tilt + drag.y * 0.008).clamp(-1.55, 1.55);
        } else if response.dragged() {
            // Any other button moves the point looked at.
            let [right, up, _] = self.camera().axes();
            let step = self.distance * 0.0015;
            for i in 0..3 {
                self.target[i] += (-right[i] * drag.x + up[i] * drag.y) * step;
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            self.distance = (self.distance * (-scroll * 0.003).exp()).clamp(0.01, 50_000.0);
        }
    }

    fn fly(&mut self, ui: &egui::Ui, response: &egui::Response) {
        let drag = response.drag_delta();
        if response.dragged() {
            self.turn += drag.x * 0.005;
            self.tilt = (self.tilt + drag.y * 0.005).clamp(-1.55, 1.55);
        }
        if !response.hovered() && !response.dragged() {
            return;
        }
        // The wheel, + and - set the speed of a flight with a speed.
        let (scroll, faster, slower) = ui.input(|i| {
            (
                i.smooth_scroll_delta.y,
                i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
                i.key_pressed(egui::Key::Minus),
            )
        });
        if self.speed > 0.0 {
            let mut factor = (scroll * 0.003).exp();
            factor *= if faster { 1.5 } else { 1.0 } / if slower { 1.5 } else { 1.0 };
            self.speed = (self.speed * factor).clamp(0.1, 5000.0);
        }
        let [right, _, forward] = self.camera().axes();
        let (seconds, fast, slow, keys) = ui.input(|i| {
            let down = |k: egui::Key| f32::from(u8::from(i.key_down(k)));
            (
                i.stable_dt.min(0.1),
                i.modifiers.shift,
                i.modifiers.ctrl,
                [
                    down(egui::Key::W) - down(egui::Key::S),
                    down(egui::Key::D) - down(egui::Key::A),
                    down(egui::Key::E) - down(egui::Key::Q),
                ],
            )
        });
        if keys == [0.0; 3] {
            return;
        }
        // The speed set, or else the orbit's distance: far out, fast. Shift
        // goes four times as fast, Ctrl a quarter as fast.
        let base = if self.speed > 0.0 { self.speed } else { self.distance.max(2.0) * 0.6 };
        let gear = if fast { 4.0 } else if slow { 0.25 } else { 1.0 };
        let speed = base * gear * seconds;
        for i in 0..3 {
            self.eye[i] += (forward[i] * keys[0] + right[i] * keys[1]) * speed;
        }
        self.eye[2] += keys[2] * speed;
        ui.ctx().request_repaint();
    }

    /// What of `instances` (in the order of their models) is in view:
    /// the frame for the GPU.
    /// Whether `instance` is drawn: its category shown, in view, and not
    /// a scattered prop too small to see ([`too_small`]).
    fn draws(&self, instance: &Instance, planes: &[[f32; 4]; 6], eye: [f32; 3], tan_half: f32) -> bool {
        // The cheap tests first: what is shown, then its size, then the box.
        self.shows(instance) && !(instance.category == SCATTERED && too_small(instance, eye, tan_half)) && in_view(planes, &instance.matrix, instance.low, instance.high)
    }

    /// The timecycle's conditions at the view's hour, if it is there (the
    /// night follows its sun).
    fn daylight(&mut self) -> Option<vg_content::timecycle::Conditions> {
        if self.daylight.ready() {
            self.night = self.daylight.night();
        }
        self.daylight.conditions()
    }

    /// The frame's wind table (`wind.rs`): the weather's wind where the
    /// timecycle is there, about the camera.
    pub fn wind_table(&mut self) -> crate::wind_table::WindTable {
        let weather = self.daylight.conditions().map(|c| c.wind);
        self.wind.table(weather.as_ref(), self.camera().eye)
    }

    /// Whether the light has not changed for long enough that the
    /// exposure has adapted to it (a picture of the view waits for it).
    pub fn steady(&self) -> bool {
        self.steadiness.frames >= ADAPT_FRAMES
    }

    /// Counts the frames since the light last changed.
    fn count_steady(&mut self) {
        let look = (self.night, (self.daylight.hour * 100.0) as u32, self.daylight.weather.clone(), self.lights.len(), self.daylight.applied());
        let steadiness = &mut self.steadiness;
        if look == steadiness.look {
            steadiness.frames = steadiness.frames.saturating_add(1);
        } else {
            steadiness.look = look;
            steadiness.frames = 0;
        }
    }

    fn frame(&mut self, layers: &[&[Instance]], keys: &[Option<u64>], aspect: f32) -> Frame {
        let daylight = self.daylight();
        let wetness = daylight.as_ref().map_or([0.0; 2], |c| [c.wetness, c.soak]);
        let daylight_wind = daylight.as_ref().map(|c| c.wind);
        self.count_steady();
        let camera = self.camera();
        let clip = camera.clip_matrix(aspect);
        let planes = planes(&clip);
        let orbit = self.mode == Mode::Orbit;
        let mut frame = Frame {
            clip,
            wire: self.wire,
            textured: self.textured,
            flat: self.flat,
            eye: camera.eye,
            axes: camera.axes(),
            tan_half: if camera.angle > 0.0 { (camera.angle * 0.5).tan() } else { 0.0 },
            aspect,
            near: camera.near,
            // An orbit's shadows are one cascade over what it turns round
            // (each cascade draws what it holds again); a flight's three,
            // out to 1.5 km.
            shadow_first: if orbit { self.distance * 2.5 } else { 24.0 },
            shadow_range: if orbit { self.distance * 2.5 } else { 1500.0 },
            occlusion_radius: if orbit { (self.distance * 0.04).clamp(0.03, 3.0) } else { 1.2 },
            night: self.night,
            sea: self.sea.then_some(SEA_LEVEL),
            daylight,
            water: self.water_near(camera.eye),
            wind: self.wind.table(daylight_wind.as_ref(), camera.eye),
            particles: self.particles.clone(),
            rooms: Arc::clone(&self.rooms),
            wetness,
            sun: self.sun.map(|turn| sun_toward(turn, camera.axes()[2])),
            ..Frame::default()
        };
        self.seen_by = vec![0; self.palette.len().max(1)];
        let Ok(gpu) = self.gpu.lock() else {
            return frame;
        };
        let mut seen = 0;
        let mut kept = std::mem::take(&mut self.kept_runs);
        kept.resize_with(layers.len(), KeptRuns::default);
        for (layer, (instances, kept)) in layers.iter().zip(kept.iter_mut()).enumerate() {
            for &(start, end) in kept.of(instances, keys.get(layer).copied().flatten()) {
                let run = &instances[start as usize..end as usize];
                self.mark_outside(&mut frame, layer);
                if !gpu.has_model(run[0].model) {
                    continue;
                }
                let (eye, tan_half) = (frame.eye, frame.tan_half);
                let in_view: Vec<&Instance> = run.iter().filter(|instance| self.draws(instance, &planes, eye, tan_half)).collect();
                // An orbit looks at its model up close: the finest level
                // (but grown strands thin with the distance).
                let distances = if orbit && !gpu.levels_in_orbit(run[0].model) { &[][..] } else { gpu.level_distances(run[0].model) };
                seen += push_by_level(&self.palette, &mut self.seen_by, &mut frame, &in_view, distances);
            }
        }
        self.kept_runs = kept;
        self.seen = (seen, layers.iter().map(|layer| layer.len()).sum());
        drop(gpu);
        self.light_frame(&mut frame, &planes);
        frame
    }

    /// Marks where the draws of the world about an interior begin
    /// ([`View3d::outside_cut`]): at the first run of layer `layer` on.
    fn mark_outside(&self, frame: &mut Frame, layer: usize) {
        if let Some((rect, cut_from)) = self.outside_cut
            && layer >= cut_from
            && frame.outside_clip.is_none()
        {
            frame.outside_clip = Some((rect, frame.draws.len()));
        }
    }

    /// The lights near the eye and in view (`lamps.rs`), chosen again
    /// only when the eye, the view or what is chosen from changed: by
    /// day too, as a light effect is lit by its own hours.
    fn light_frame(&mut self, frame: &mut Frame, planes: &[[f32; 4]; 6]) {
        if self.lights.is_empty() {
            return;
        }
        let hour = self.daylight.hour as u32;
        let brightness = frame.daylight.as_ref().map_or(1.0, |c| c.windows);
        let steps = |v: f32, step: f32| (v / step).round() as i64;
        let mut key: Vec<i64> = frame.eye.iter().map(|&v| steps(v, 0.25)).collect();
        key.extend(planes.iter().flatten().map(|&v| steps(v, 1e-3)));
        key.extend([i64::from(hour), self.lights.len() as i64, self.windows.len() as i64, steps(brightness, 1e-3), Arc::as_ptr(&self.room_numbers) as i64, i64::from(self.night)]);
        let (lights, windows, eye, numbers, night) = (&self.lights, &self.windows, frame.eye, &self.room_numbers, self.night);
        frame.lights = self
            .chosen
            .for_key(key, || {
                // A light just out of view still lights what is in it.
                let near_view = |p: [f32; 3]| planes.iter().all(|q| q[0] * p[0] + q[1] * p[1] + q[2] * p[2] + q[3] >= -40.0 * (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt());
                let room_of = |l: &vg_content::lights::Light| match l.room {
                    (0, _) | (_, 0) => super::lamps::OUTSIDE,
                    key => numbers.get(&key).copied().unwrap_or(super::lamps::UNNUMBERED),
                };
                // By day the light effects by their own hours and the
                // rooms' lights; the distant lists' only at night (what
                // gates them in the title by day is not found: they are
                // lit at every hour as read).
                let mut chosen = if night {
                    super::lamps::near(lights, (eye, hour), near_view, room_of)
                } else {
                    let by_day: Vec<vg_content::lights::Light> = lights.iter().filter(|l| !l.distant || room_of(l) != super::lamps::OUTSIDE).copied().collect();
                    super::lamps::near(&by_day, (eye, hour), near_view, room_of)
                };
                if night {
                    chosen.extend(super::lamps::windows_near(windows, (eye, brightness), near_view));
                }
                chosen
            });
        frame.lit_by = super::lamps::LIT_BY;
    }

    /// Draws the view into what is left of `ui` and takes the pointer
    /// and the keys.
    pub fn show(&mut self, ui: &mut egui::Ui, instances: &[Instance]) -> egui::Response {
        self.show_layers(ui, &[instances])
    }

    /// As [`View3d::show`], the instances in layers (each in the order of
    /// its models), drawn together without being copied into one list.
    pub fn show_layers(&mut self, ui: &mut egui::Ui, layers: &[&[Instance]]) -> egui::Response {
        self.show_layers_kept(ui, layers, &[])
    }

    /// As [`View3d::show_layers`], with a key for each layer whose models
    /// stay as they are while its key does ([`layer_key`]; `None` for one
    /// that may change any frame): the runs of such a layer's models are
    /// found once ([`KeptRuns`]), not every frame.
    pub fn show_layers_kept(&mut self, ui: &mut egui::Ui, layers: &[&[Instance]], keys: &[Option<u64>]) -> egui::Response {
        let size = ui.available_size().max(egui::vec2(64.0, 64.0));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        match self.mode {
            _ if self.frozen => {}
            Mode::Orbit => self.orbit(ui, &response),
            Mode::Fly => self.fly(ui, &response),
        }
        let camera = self.camera();
        let [_, _, forward] = camera.axes();
        let tilt = (-forward[2]).clamp(-1.0, 1.0).asin();
        super::theme::backdrop(&ui.painter().with_clip_rect(rect), rect, self.backdrop, tilt, camera.angle.max(0.1) * 0.5);
        if let (Some(streamer), Ok(mut gpu)) = (&self.streamer, self.gpu.lock()) {
            streamer.pump(&mut gpu);
        }
        let built = std::time::Instant::now();
        let frame = self.frame(layers, keys, rect.width() / rect.height().max(1.0));
        super::gpu::phases::frame_built(built);
        if self.wind.live() || self.particles.is_some() {
            ui.ctx().request_repaint();
        }
        let callback = super::gpu::ViewCallback { gpu: Arc::clone(&self.gpu), frame, size: rect.size() };
        ui.painter().add(eframe::egui_wgpu::Callback::new_paint_callback(rect, callback));
        response
    }

    /// How the models are drawn now.
    pub fn look(&self) -> Look {
        match (self.wire, self.flat, self.textured) {
            (true, _, _) => Look::Wire,
            (_, true, _) => Look::Flat,
            (_, _, false) => Look::Plain,
            _ => Look::Textured,
        }
    }

    /// Draws the models as `look` says.
    pub fn set_look(&mut self, look: Look) {
        self.wire = look == Look::Wire;
        self.flat = look == Look::Flat;
        self.textured = look != Look::Plain;
    }

    /// The view's controls used most, for its floating toolbar: orbit or
    /// fly, how the models are drawn, night and wind, and the time and
    /// weather once the timecycle is read; the rest is in
    /// [`View3d::more_controls`]. The look chosen, if it changed
    /// (applied already unless the caller handles flat colours itself).
    pub fn controls(&mut self, ui: &mut egui::Ui) -> Option<Look> {
        use super::kit;
        let mut mode = self.mode;
        kit::segmented(
            ui,
            &mut mode,
            &[
                (Mode::Orbit, "Orbit", "Drag to turn, drag with another button to move, wheel for distance"),
                (Mode::Fly, "Fly", "W A S D to move, Q and E down and up, Shift faster; drag to look"),
            ],
        );
        self.set_mode(mode);
        kit::divider(ui);
        let mut look = self.look();
        let changed = kit::segmented(
            ui,
            &mut look,
            &[
                (Look::Textured, "Textured", "The materials' textures"),
                (Look::Plain, "Plain", "The materials' colours without textures"),
                (Look::Flat, "Flat", "One colour per material or category, lit by the face"),
                (Look::Wire, "Wire", "The triangles' edges"),
            ],
        );
        if changed {
            self.set_look(look);
        }
        kit::divider(ui);
        let mut night = self.night;
        if kit::toggle(ui, &mut night, kit::glyph::MOON, "", "Night: a moon for the sun, the lamps and signs lit") {
            self.set_night(night);
        }
        self.wind.switch(ui);
        self.daylight.controls(ui);
        changed.then_some(look)
    }

    /// The view's controls used less, for its toolbar's overflow menu:
    /// the families' shading, the ray-traced shadows, the sun set by
    /// hand, and the backdrop until the timecycle is read.
    pub fn more_controls(&mut self, ui: &mut egui::Ui) {
        super::kit::label(ui, "Shading");
        ui.horizontal_wrapped(|ui| {
            super::gpu::shading_switch(ui);
            super::gpu::raytrace::switch(ui);
        });
        ui.horizontal(|ui| self.sun_control(ui));
        if !self.daylight.ready() {
            super::kit::label(ui, "Backdrop");
            self.backdrop_choice(ui);
        }
    }

    /// The sun set by hand (`sun`): a switch, and its azimuth about the
    /// view and its elevation while on.
    fn sun_control(&mut self, ui: &mut egui::Ui) {
        let mut by_hand = self.sun.is_some();
        if super::kit::toggle(ui, &mut by_hand, super::kit::glyph::LIGHT, "Sun by hand", "Set the sun by hand: its azimuth about the view (0 behind the eye, 180 facing it: lit from behind) and its elevation") {
            self.sun = by_hand.then_some([180.0, 25.0]);
        }
        if let Some([azimuth, elevation]) = self.sun.as_mut() {
            ui.add(egui::DragValue::new(azimuth).range(0.0..=360.0).suffix("°")).on_hover_text("The sun's azimuth about the view");
            ui.add(egui::DragValue::new(elevation).range(-10.0..=90.0).suffix("°")).on_hover_text("The sun's elevation");
        }
    }

    /// The water quads within [`WATER_REACH`] of `eye`, as the GPU takes
    /// them (the rectangle, the height, the kind), when the sea is drawn.
    fn water_near(&self, eye: [f32; 3]) -> Vec<[f32; 8]> {
        if !self.sea {
            return Vec::new();
        }
        let at = [eye[0], eye[1]];
        self.water
            .iter()
            .filter(|q| q.distance_from(at) < WATER_REACH)
            .map(|q| [q.min[0], q.min[1], q.max[0], q.max[1], q.height, f32::from(q.kind), 0.0, 0.0])
            .collect()
    }

    /// Night or day: under the timecycle its night's or day's hour (set
    /// also before the timecycle is read, so that a night asked for early
    /// is still night once it is there).
    pub fn set_night(&mut self, night: bool) {
        self.daylight.set_night(night);
        self.night = night;
    }

    /// The backdrop as a segmented choice (it sits in a pop-up, where a
    /// drop-down would open a pop-up of its own).
    pub fn backdrop_choice(&mut self, ui: &mut egui::Ui) {
        let options: Vec<(Backdrop, &str, &str)> = Backdrop::ALL.iter().map(|&b| (b, b.name(), "What is behind the models")).collect();
        super::kit::segmented(ui, &mut self.backdrop, &options);
    }
}

/// The direction toward a sun at `[azimuth, elevation]` degrees about a
/// view looking along `forward` (`View3d::sun`): azimuth 0 behind the
/// eye, 90 to the view's right, 180 facing the eye.
pub fn sun_toward([azimuth, elevation]: [f32; 2], forward: [f32; 3]) -> [f32; 3] {
    let flat = [forward[0], forward[1]];
    let length = (flat[0] * flat[0] + flat[1] * flat[1]).sqrt().max(1e-6);
    let ahead = [flat[0] / length, flat[1] / length];
    let right = [ahead[1], -ahead[0]];
    let (a, e) = (azimuth.to_radians(), elevation.to_radians());
    let across = [-ahead[0] * a.cos() + right[0] * a.sin(), -ahead[1] * a.cos() + right[1] * a.sin()];
    [across[0] * e.cos(), across[1] * e.cos(), e.sin()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_and_the_one_after_it_cross_over_the_same_band() {
        // A finer list drawn to 100 m, the coarser one from 100 m: 10 m
        // before, the finer covers its share and the coarser what is left.
        let (finer, finer_inverted) = list_fade([0.0, 100.0], 95.0);
        let (coarser, coarser_inverted) = list_fade([100.0, 400.0], 95.0);
        assert!((finer - 0.5).abs() < 1e-5 && !finer_inverted);
        assert!((coarser - 0.5).abs() < 1e-5 && coarser_inverted);
        assert_eq!(list_fade([0.0, 100.0], 120.0).0, 0.0);
        assert_eq!(list_fade([100.0, 400.0], 200.0), (1.0, false));
        assert_eq!(list_fade([0.0, f32::INFINITY], 1e6), (1.0, false));
    }

    #[test]
    fn a_packed_colour_keeps_its_bytes() {
        let packed = packed_colour([1.0, 0.5, 0.0, 1.0]) as u32;
        assert_eq!([packed >> 16, (packed >> 8) & 255, packed & 255], [255, 128, 0]);
    }

    #[test]
    fn a_sun_at_azimuth_180_faces_the_eye() {
        let forward = [0.0, 1.0, -0.2];
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(close(sun_toward([180.0, 0.0], forward), [0.0, 1.0, 0.0]), "ahead of the eye: lighting what is seen from behind");
        assert!(close(sun_toward([0.0, 0.0], forward), [0.0, -1.0, 0.0]));
        assert!(close(sun_toward([90.0, 0.0], forward), [1.0, 0.0, 0.0]));
        assert!(close(sun_toward([0.0, 90.0], forward), [0.0, 0.0, 1.0]));
    }

    const IDENTITY: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    #[test]
    fn a_box_is_in_view_if_it_reaches_into_what_the_camera_sees() {
        let mut view = View3d::new();
        view.look_at([0.0, 0.0, 0.0], 20.0);
        let planes = planes(&view.camera().clip_matrix(1.0));
        let (low, high) = ([-1.0; 3], [1.0; 3]);
        assert!(in_view(&planes, &IDENTITY, low, high));
        let moved = |x: f32, y: f32, z: f32| {
            let mut m = IDENTITY;
            (m[0][3], m[1][3], m[2][3]) = (x, y, z);
            m
        };
        // Far to the side, behind the eye, beyond the far plane.
        assert!(!in_view(&planes, &moved(500.0, 0.0, 0.0), low, high));
        let eye = view.camera().eye;
        let behind = moved(eye[0] * 2.0, eye[1] * 2.0, eye[2] * 2.0);
        assert!(!in_view(&planes, &behind, low, high));
        let beyond = moved(-eye[0] * 100.0, -eye[1] * 100.0, -eye[2] * 100.0);
        assert!(!in_view(&planes, &beyond, low, high));
        // A box off to the side that is large enough reaches in.
        assert!(in_view(&planes, &moved(500.0, 0.0, 0.0), [-600.0; 3], [600.0; 3]));
        // Scaled by its matrix as well.
        let mut wide = moved(500.0, 0.0, 0.0);
        wide[0][0] = 600.0;
        assert!(in_view(&planes, &wide, low, high));
    }

    #[test]
    fn a_ray_picks_the_smallest_box_it_passes_through() {
        let at = |x: f32, half: f32| {
            let mut matrix = IDENTITY;
            matrix[0][3] = x;
            Instance::plain(0, matrix, [-half; 3], [half; 3])
        };
        // The ground, a lamp on it, something off to the side.
        let instances = [at(0.0, 50.0), at(0.0, 1.0), at(20.0, 1.0)];
        let down = [0.0, 0.0, -1.0];
        let all = |_: &Instance| true;
        assert_eq!(pick(&instances, [0.5, 0.0, 100.0], down, all), Some(1));
        assert_eq!(pick(&instances, [10.0, 0.0, 100.0], down, all), Some(0));
        assert_eq!(pick(&instances, [20.0, 0.5, 100.0], down, all), Some(2));
        assert_eq!(pick(&instances, [80.0, 0.0, 100.0], down, all), None);
        // Behind the ray's start nothing is picked, nor what is hidden.
        assert_eq!(pick(&instances, [80.0, 0.0, 100.0], [0.0, 0.0, 1.0], all), None);
        assert_eq!(pick(&instances, [0.5, 0.0, 100.0], down, |i| i.high[0] > 2.0), Some(0));
        // The middle of the view looks at the target.
        let mut view = View3d::new();
        view.look_at([0.0; 3], 30.0);
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 200.0));
        let (origin, direction) = view.ray(rect, rect.center());
        assert_eq!(pick(&instances, origin, direction, all), Some(1));
        let (_, corner) = view.ray(rect, rect.left_top());
        assert!(corner != direction);
    }

    #[test]
    fn the_gizmo_has_an_arrow_per_axis_and_a_drag_along_one_moves_by_its_share() {
        let mut view = View3d::new();
        view.look_at([0.0, 0.0, 0.0], 10.0);
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let gizmo = view.gizmo(rect, [0.0, 0.0, 0.0]).unwrap();
        assert!((gizmo.centre - rect.center()).length() < 1.0);
        let x = gizmo.ends[0].unwrap();
        assert_eq!(gizmo.hit(x), Some(Handle::Axis(0)));
        assert_eq!(gizmo.hit(gizmo.centre + egui::vec2(300.0, 290.0)), None);
        // Dragged the whole arrow's way: one arrow's length in the world;
        // across it: nothing.
        let arrow = x - gizmo.centre;
        assert!((gizmo.along(0, arrow) - gizmo.length).abs() < 1e-3);
        assert!(gizmo.along(0, egui::vec2(-arrow.y, arrow.x)).abs() < 1e-3);
        // The ring is about the up axis, through its own points.
        let on_ring = gizmo.ring[5];
        assert!(matches!(gizmo.hit(on_ring), Some(Handle::Turn | Handle::Axis(_))));
    }

    #[test]
    fn the_eye_stays_where_it_is_when_the_mode_changes() {
        let mut view = View3d::new();
        view.look_at([10.0, 20.0, 5.0], 40.0);
        let orbit = view.camera();
        view.set_mode(Mode::Fly);
        let fly = view.camera();
        for i in 0..3 {
            assert!((orbit.eye[i] - fly.eye[i]).abs() < 1e-4);
        }
        let (a, b) = (orbit.axes(), fly.axes());
        assert!((0..3).all(|i| (a[2][i] - b[2][i]).abs() < 1e-4), "{a:?} {b:?}");
        view.eye[0] += 3.0;
        view.set_mode(Mode::Orbit);
        assert!((view.target[0] - 13.0).abs() < 1e-3);
        assert!((view.camera().eye[0] - (orbit.eye[0] + 3.0)).abs() < 1e-3);
    }

    #[test]
    fn instances_of_models_not_yet_on_the_gpu_are_left_out() {
        let mut view = View3d::new();
        view.look_at([0.0; 3], 20.0);
        let instance = Instance::plain(4, IDENTITY, [-1.0; 3], [1.0; 3]);
        let frame = view.frame(&[&[instance, instance]], &[], 1.5);
        assert!(frame.draws.is_empty() && frame.instances.is_empty());
        assert_eq!(view.seen, (0, 2));
    }

    #[test]
    fn categories_and_hours_choose_what_is_shown() {
        let mut view = View3d::new();
        let timed = Instance {
            category: 2,
            hours: 0b1111 << 20,
            ..Instance::plain(1, IDENTITY, [-1.0; 3], [1.0; 3])
        };
        let plain = Instance::plain(1, IDENTITY, [-1.0; 3], [1.0; 3]);
        assert!(view.shows(&timed) && view.shows(&plain));
        view.hour = Some(21);
        assert!(view.shows(&timed) && view.shows(&plain));
        view.hour = Some(9);
        assert!(!view.shows(&timed) && view.shows(&plain));
        view.hour = None;
        view.hidden = 1 << 2;
        assert!(!view.shows(&timed) && view.shows(&plain));
        view.hidden = 1;
        assert!(view.shows(&timed) && !view.shows(&plain));
    }

    #[test]
    fn scattered_props_too_small_to_see_are_left_out() {
        let at = |x: f32| Instance { category: SCATTERED, ..Instance::plain(1, [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], [-0.5; 3], [0.5; 3]) };
        let tan_half = 0.577;
        assert!(!too_small(&at(20.0), [0.0; 3], tan_half));
        assert!(too_small(&at(2000.0), [0.0; 3], tan_half));
        assert!(!too_small(&at(2000.0), [0.0; 3], 0.0), "nothing is too small without perspective");
    }

    #[test]
    fn runs_of_a_model_are_kept_while_the_key_stands() {
        let of = |model: u64| Instance::plain(model, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], [-0.5; 3], [0.5; 3]);
        let mut layer = vec![of(1), of(1), of(2), of(3), of(3), of(3)];
        let mut kept = KeptRuns::default();
        let key = layer_key();
        assert_eq!(kept.of(&layer, Some(key)), &[(0, 2), (2, 3), (3, 6)]);
        // Kept: not read again while the key stands.
        layer[1].model = 2;
        assert_eq!(kept.of(&layer, Some(key)), &[(0, 2), (2, 3), (3, 6)]);
        // A new key, or none, finds them again.
        assert_eq!(kept.of(&layer, Some(layer_key())), &[(0, 1), (1, 3), (3, 6)]);
        layer[0].model = 2;
        assert_eq!(kept.of(&layer, None), &[(0, 3), (3, 6)]);
        // So does another layer under the same key.
        let other = vec![of(4)];
        assert_eq!(kept.of(&other, Some(key)), &[(0, 1)]);
    }

}

