//! Models drawn on the GPU inside the window: a vertex and an index
//! buffer per model, drawn once per placement in view (instanced), with
//! the textures their materials name. In the flat mode a model is its
//! points alone, each placement has one colour, and the light comes from
//! the face's own normal (taken from the screen-space slopes of its
//! points).
//!
//! The shading (`look.rs`'s families, `gpu/scene.wgsl`): the title's
//! reflectance model (GGX, height-correlated Smith, Schlick, Burley),
//! one sun with cascaded shadows (`gpu/shadow.rs`), the sky as light
//! (`gpu/ibl.wgsl`), ambient occlusion from the depth (`gpu/ssao.wgsl`),
//! tone-mapped onto the window (`gpu/composite.wgsl`); normal maps
//! (in the frame of the meshes' tangents, else of the screen-space
//! slopes of the surface); glass, decals, hair's fringes and
//! lenses blended after the solid parts, the farthest first. [`STUDIO`]
//! off is the plain path.
//!
//! Drawn with wgpu (`device.rs`): each view into its own targets (a
//! colour target of half floats, a reversed 32-bit depth buffer, four
//! samples a pixel) in egui-wgpu's prepare step, and the picture put on
//! the window in its paint step (`draw.rs`). What is to be uploaded
//! waits in [`Gpu`] until then; a frame uploads a bounded amount.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui_wgpu::wgpu;
use vg_content::look::{Look, palette_shape, tint};
use vg_content::pixels::Image;
use vg_content::scene::Loaded;

mod air;
mod atmosphere;
pub mod clouds;
mod cubes;
mod rooms;
pub mod device;
mod draw;
pub mod ground;
mod hair_tables;
mod hair_vis;
mod counted;
mod imposter;
pub mod phases;
mod program_cache;
mod reflect;
/// The sun's shadows traced by rays, where the device can (`Rays`).
pub mod raytrace;
mod sources;
mod light_grid;
mod materials;
/// The particle sprites (`particles.wgsl`) drawn from the CPU
/// simulation's points.
pub mod particles;
mod shadow;
mod stopwatch;
mod stream;
mod temporal;
mod timer;
/// The title-shader reference path (`vicegripz title-render`), offline
/// only: the window never draws through it.
pub mod title;
pub mod upload;
mod uses;
pub mod vehicle_records;
mod windows;

pub use draw::ViewCallback;

/// Floats a vertex takes: position, normal, the texture coordinates of
/// the colour and of the second layer, the second layer's share and the
/// ambient occlusion, the tangent with the bitangent's sign (zero where
/// the mesh has none), the first and second colour streams' four bytes
/// each in the bits of one float, then an interior window's room
/// ([`ROOM_AT`]: its place on the room cell's front and its size, two
/// halves each, and its codes, four bytes; a four-layer part's second
/// tangent frame in the first two, `second_frame_words`; zero for any
/// other part); in the flat mode the position alone.
pub const VERTEX: usize = 21;
/// Where a vertex's room words start (`room_place`, `room_size`,
/// `room_codes` in `gpu/scene.wgsl`, decoded by their attribute formats).
pub const ROOM_AT: usize = 18;
// The room's three words close the vertex.
const _: () = assert!(ROOM_AT + 3 == VERTEX);
pub const FLAT_VERTEX: usize = 3;
/// Floats an instance takes: three rows of four; then its colour (the flat
/// mode's, its rgb bytes in one float, `view3d::packed_colour`), how much of it covers
/// and whether as the complement (`view3d::list_fade`), its palette row;
/// then its tint colour (rgb, how much).
pub const INSTANCE: usize = 20;

/// The shading by families, in every view (on by default); off draws
/// the plain path as it was.
pub static STUDIO: AtomicBool = AtomicBool::new(true);

/// The switch between the families' shading and the plain path, in the
/// row above every 3D view.
pub fn shading_switch(ui: &mut eframe::egui::Ui) {
    let mut studio = STUDIO.load(Ordering::Relaxed);
    if super::kit::toggle(ui, &mut studio, super::kit::glyph::LIGHT, "Studio", "Studio shading by the materials' families (paint, glass, skin, ...); off: the plain path") {
        STUDIO.store(studio, Ordering::Relaxed);
    }
}

/// What the families' shading takes from the view: the tints by number
/// (`look::tint`), whether lamps are lit, how much grime shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Shading {
    pub tints: [[f32; 3]; tint::COUNT],
    pub lights: bool,
    pub dirt: f32,
    /// A vehicle's lights switched on, a bit each
    /// (`look::vehicle::LampGroup`).
    pub lamps: u32,
    /// What a vehicle's paint records are built from besides the tints
    /// and the dirt (`vehicle_records.rs`).
    pub paint: vehicle_records::PaintInputs,
}

impl Default for Shading {
    fn default() -> Shading {
        let mut tints = [[0.72, 0.72, 0.72]; tint::COUNT];
        tints[usize::from(tint::PRIMARY)] = [0.55, 0.05, 0.05];
        tints[usize::from(tint::SECONDARY)] = [0.12, 0.12, 0.13];
        tints[usize::from(tint::SKIN)] = [0.78, 0.57, 0.45];
        tints[usize::from(tint::HAIR)] = [0.18, 0.11, 0.07];
        tints[usize::from(tint::FINISH)] = [0.16, 0.16, 0.17];
        Shading { tints, lights: false, dirt: 0.0, lamps: vg_content::look::vehicle::LampGroup::DEFAULT_ON, paint: vehicle_records::PaintInputs::default() }
    }
}

/// A range of a model's indices and how it is drawn; the middle of its
/// points (to draw blended parts the farthest first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub first: u32,
    pub count: u32,
    pub look: Look,
    pub centre: [f32; 3],
    /// The level of detail it is of (`scene::Loaded::levels`; 0 for a
    /// model of one level): a placement draws the parts of its level.
    pub level: u8,
}

impl Part {
    fn plain(first: u32, count: u32) -> Part {
        Part {
            first,
            count,
            look: Look::default(),
            centre: [0.0; 3],
            level: 0,
        }
    }
}

/// A window point's room as a vertex's three room words: the place and
/// the size as two halves each, the codes as four bytes, in the bits of
/// a float each (the attributes `Float16x2`, `Float16x2`, `Unorm8x4`).
fn room_words(point: &vg_content::look::room::WindowPoint) -> [f32; 3] {
    let halves = |[a, b]: [f32; 2]| f32::from_bits(u32::from(half_bits(a)) | u32::from(half_bits(b)) << 16);
    [halves(point.place), halves(point.size), f32::from_bits(u32::from_le_bytes(point.codes))]
}

/// The tangent frame point `i` of a set of coordinates is lit in, as the
/// title's layered programs light it: the mesh's tangent for the first
/// set, its second tangent (`Mesh::tangents2`, slot 11) for the second
/// where it has one (else the first's).
fn set_frame(mesh: &vg_content::mesh::Mesh, set: u8, i: usize) -> [f32; 4] {
    let second = mesh.tangents2.get(i).filter(|_| set == 1);
    second.or(mesh.tangents.get(i)).copied().unwrap_or([0.0; 4])
}

/// A second tangent frame in the room words, which no room takes on such
/// a part: x and y, then z and the bitangent's sign, as two halves each.
/// A four-layer part's is its second set's (`families/world.wgsl`'s
/// `uber_sample` lights a second-set layer's normal map in it), and its
/// third word its third colour stream's four bytes (`room_codes`: its
/// green takes the wide normal map away, `uber_wide_normal`); a
/// two-layer part's with a second normal map its second layer's set's
/// (`layer_normal`). Zeros for any other part, or a point without one.
fn second_frame_words(look: &Look, mesh: &vg_content::mesh::Mesh, i: usize) -> [f32; 3] {
    let halves = |a: f32, b: f32| f32::from_bits(u32::from(half_bits(a)) | u32::from(half_bits(b)) << 16);
    let (frame, third) = if look.uber.is_some() {
        (mesh.tangents2.get(i).copied(), mesh.colours3.get(i).map_or(0.0, |c| f32::from_bits(u32::from_le_bytes(*c))))
    } else {
        (look.layer_normal.map(|_| set_frame(mesh, look.layer_set, i)), 0.0)
    };
    match frame {
        Some(t) => [halves(t[0], t[1]), halves(t[2], t[3]), third],
        None => [0.0, 0.0, third],
    }
}

/// The IEEE half nearest `value` (ties to even), saturating to the
/// largest half and flushing values below the smallest normal to zero.
fn half_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    if value.is_nan() {
        return sign | 0x7e00;
    }
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    if exponent >= 31 {
        return sign | 0x7bff;
    }
    if exponent <= 0 {
        return sign;
    }
    let mantissa = bits & 0x7f_ffff;
    let mut half = (exponent as u32) << 10 | mantissa >> 13;
    let rest = mantissa & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && half & 1 == 1) {
        half += 1;
    }
    sign | half.min(0x7bff) as u16
}

/// The middle of the box about `points`.
/// `look` on `mesh`: an interior's room is kept where the mesh has its
/// room's streams, else the part draws without it.
fn with_room(look: Look, mesh: &vg_content::mesh::Mesh) -> Look {
    let points = mesh.points.len();
    let fits = mesh.uvs_extra.len() == points && mesh.colours3.len() == points;
    match look.room {
        Some(_) if !fits => Look { room: None, cubes: [None; 2], ..look },
        _ => look,
    }
}

fn centre(points: &[[f32; 3]]) -> [f32; 3] {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in points {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    if points.is_empty() { [0.0; 3] } else { std::array::from_fn(|a| (low[a] + high[a]) * 0.5) }
}

/// A model as the GPU takes it: vertices of all its meshes in one
/// buffer, indices in another, and the range of each mesh with the
/// textures it is drawn with.
pub struct CpuModel {
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
    pub parts: Vec<Part>,
    /// Floats per vertex: [`VERTEX`], or [`FLAT_VERTEX`] for the flat mode.
    pub stride: usize,
    /// How far from the eye each of its levels of detail is drawn, the
    /// finest first (`scene::Loaded::levels`); empty for one level.
    pub level_distances: Vec<f32>,
}

/// With `VG_ONLY_SHADERS=<names>` (comma-separated material shader
/// names) only parts whose material names one of them are drawn: the
/// same draw set as `title-render --only`, to compare the two renderers.
fn only_shaders() -> Option<&'static std::collections::HashSet<u32>> {
    static ONLY: std::sync::OnceLock<Option<std::collections::HashSet<u32>>> = std::sync::OnceLock::new();
    ONLY.get_or_init(|| std::env::var("VG_ONLY_SHADERS").ok().map(|names| names.split(',').map(|n| vg_content::schema::hash(&n.trim().to_lowercase())).collect())).as_ref()
}

impl CpuModel {
    /// `looks` gives how each of the model's parts is drawn.
    pub fn new(model: &Loaded, looks: &[Look]) -> CpuModel {
        let mut out = CpuModel {
            vertices: Vec::new(),
            indices: Vec::new(),
            parts: Vec::new(),
            stride: VERTEX,
            level_distances: model.levels.iter().map(|level| level.distance).collect(),
        };
        for (n, part) in model.parts.iter().enumerate() {
            // A part left out keeps its place (other lists number the
            // parts) and draws no triangle.
            let left_out = only_shaders().is_some_and(|only| !model.materials.get(part.material).is_some_and(|m| only.contains(&m.shader)));
            let mesh = &part.mesh;
            let look = with_room(looks.get(n).copied().unwrap_or_default(), mesh);
            let base = (out.vertices.len() / VERTEX) as u32;
            let first = out.indices.len() as u32;
            let set = |s: u8| if s == 1 && !mesh.uvs2.is_empty() { &mesh.uvs2 } else { &mesh.uvs };
            let (colour_uvs, layer_uvs) = (set(look.colour_set), set(look.layer_set));
            // The first colour stream's red is the ambient occlusion on the
            // world's meshes (mostly open: 255, down to some 50); a stream
            // whose red is dark on the whole (a vehicle's: 0) means
            // something else and occludes nothing.
            let red: u64 = mesh.colours.iter().map(|c| u64::from(c[0])).sum();
            let occludes = red >= mesh.colours.len() as u64 * 64;
            for (i, p) in mesh.points.iter().enumerate() {
                let n = mesh.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
                let raw = colour_uvs.get(i).copied().unwrap_or([0.0, 0.0]);
                let uv = vg_content::look::uv_transform(raw, look.colour_scale);
                let uv2 = layer_uvs.get(i).copied().map_or(uv, |t| vg_content::look::uv_transform(t, look.layer_scale));
                let share = mesh.blend.get(i).map_or(0.0, |c| f32::from(c[0]) / 255.0);
                let open = mesh.colours.get(i).filter(|_| occludes).map_or(1.0, |c| f32::from(c[0]) / 255.0);
                // A two-layer part's first layer is lit in the frame of its
                // own coordinates' set (`set_frame`).
                let t = if look.layer.is_some() && look.uber.is_none() { set_frame(mesh, look.colour_set, i) } else { mesh.tangents.get(i).copied().unwrap_or([0.0; 4]) };
                let colour = f32::from_bits(u32::from_le_bytes(mesh.colours.get(i).copied().unwrap_or([255; 4])));
                let second = f32::from_bits(u32::from_le_bytes(mesh.blend.get(i).copied().unwrap_or([0; 4])));
                let room = match look.room {
                    Some(room) => room_words(&room.point(mesh.uvs_extra[i], mesh.colours3[i])),
                    None => second_frame_words(&look, mesh, i),
                };
                out.vertices.extend_from_slice(&[
                    p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1], uv2[0], uv2[1], share, open, t[0], t[1], t[2], t[3], colour, second, room[0], room[1], room[2],
                ]);
            }
            out.indices
                .extend(mesh.triangles.iter().flatten().map(|&i| i + base));
            // Without coordinates no texture is read; the family and the
            // tint stay.
            let look = if colour_uvs.is_empty() { look.untextured() } else { look };
            out.parts.push(Part {
                first,
                count: if left_out { 0 } else { mesh.triangles.len() as u32 * 3 },
                look,
                centre: centre(&mesh.points),
                level: model.level_of(n),
            });
        }
        out
    }

    /// The model for the flat mode: points and triangles of all its
    /// meshes as one part, no normals, no texture coordinates.
    pub fn flat(model: &Loaded) -> CpuModel {
        let mut out = CpuModel {
            vertices: Vec::new(),
            indices: Vec::new(),
            parts: Vec::new(),
            stride: FLAT_VERTEX,
            level_distances: Vec::new(),
        };
        for part in &model.parts {
            let base = (out.vertices.len() / FLAT_VERTEX) as u32;
            out.vertices.extend(part.mesh.points.iter().flatten());
            out.indices.extend(part.mesh.triangles.iter().flatten().map(|&i| i + base));
        }
        out.parts.push(Part::plain(0, out.indices.len() as u32));
        out
    }

    /// A marker: a diamond (two four-sided pyramids) one unit high and
    /// half a unit across, standing on its lower tip at the origin.
    pub fn marker() -> CpuModel {
        let vertices = vec![
            0.0, 0.0, 0.0, //
            0.25, 0.0, 0.5, //
            0.0, 0.25, 0.5, //
            -0.25, 0.0, 0.5, //
            0.0, -0.25, 0.5, //
            0.0, 0.0, 1.0,
        ];
        let indices = vec![0, 2, 1, 0, 3, 2, 0, 4, 3, 0, 1, 4, 5, 1, 2, 5, 2, 3, 5, 3, 4, 5, 4, 1];
        CpuModel {
            parts: vec![Part::plain(0, indices.len() as u32)],
            vertices,
            indices,
            stride: FLAT_VERTEX,
            level_distances: Vec::new(),
        }
    }

    pub fn bytes(&self) -> usize {
        self.vertices.len() * 4 + self.indices.len() * 4
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// A model on the GPU: its buffers and parts.
struct GpuModel {
    stride: usize,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    parts: Vec<Part>,
    bytes: usize,
    /// How far each level of detail is drawn (`CpuModel::level_distances`).
    level_distances: Vec<f32>,
}

/// One run of a frame's draws: placements `first..first + count` of
/// model `key` (in `Frame::instances`), drawn with the parts of level of
/// detail `level` (`Part::level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub key: u64,
    pub first: u32,
    pub count: u32,
    pub level: u8,
}

impl Run {
    /// The placements it draws, as numbers into `Frame::instances`.
    pub fn placements(&self) -> std::ops::Range<u32> {
        self.first..self.first + self.count
    }
}

/// A texture on the GPU, read plain and through sRGB, and the bytes it
/// takes; for one made of plain mips, what streaming needs (`stream.rs`).
struct GpuTexture {
    view: wgpu::TextureView,
    srgb: wgpu::TextureView,
    bytes: usize,
    stream: Option<stream::Streamed>,
    /// A cube map (`cubes.rs`): bound only in a material's cube bindings.
    cube: bool,
}

/// What one frame draws: per model the placements in view.
#[derive(Default)]
pub struct Frame {
    /// The camera's matrix to clip space, rows first, depth 0 at the
    /// near plane and 1 at the far (the GPU reverses it).
    pub clip: [[f32; 4]; 4],
    /// (model, first instance, instances).
    pub draws: Vec<Run>,
    /// The instances' matrices and colours, [`INSTANCE`] floats each.
    pub instances: Vec<f32>,
    /// Each instance's sphere in the world (middle, radius): what the
    /// shadow cascades take.
    pub spheres: Vec<[f32; 4]>,
    pub wire: bool,
    pub textured: bool,
    /// One colour per instance, lit by the face's normal.
    pub flat: bool,
    /// Where the eye is (the flat mode turns faces toward it).
    pub eye: [f32; 3],
    /// The camera's right, up and forward; the tangent of half its
    /// vertical angle (0 for a view without perspective), width over
    /// height, near plane.
    pub axes: [[f32; 3]; 3],
    pub tan_half: f32,
    pub aspect: f32,
    pub near: f32,
    /// How far the first shadow cascade reaches and how far shadows go;
    /// the radius of the ambient occlusion, in metres.
    pub shadow_first: f32,
    pub shadow_range: f32,
    pub occlusion_radius: f32,
    /// Night: a moon for the sun, the lamps lit.
    pub night: bool,
    /// The sea's height, where the sea is drawn.
    pub sea: Option<f32>,
    /// The lights near the eye, the nearest first (`PointLight` of
    /// `scene.wgsl`: the place and reach in metres, the colour as linear
    /// light at a metre, the kind, a spot's direction and cone, what its
    /// glow is drawn with: `lamps.rs`), each drawn as a glow; the first
    /// `lit_by` light the surfaces too.
    /// Shared with the view, which keeps them while it does not move (the
    /// same `Arc` is not sent to the GPU again).
    pub lights: std::sync::Arc<Vec<crate::gui::lamps::GpuLight>>,
    pub lit_by: u32,
    /// The timecycle's weather at an hour: the sky, the sun or the moon,
    /// the fog and the exposure are its (`atmosphere.rs`); `None` keeps
    /// the fixed day and night.
    pub daylight: Option<vg_content::timecycle::Conditions>,
    /// The level's water quads near the eye (`atmosphere::WATER_QUAD`
    /// floats each: the rectangle seen from above, the height, the kind),
    /// shaded under the timecycle in place of the flat sea.
    pub water: Vec<[f32; 8]>,
    /// The frame's wind table (`crate::wind_table`; `wind::Wind::table`):
    /// what sways the plants, drifts the particles and raises the sea.
    pub wind: crate::wind_table::WindTable,
    /// The rooms of the indoor instances (an instance's palette row says
    /// which: `view3d.rs`), lit through their openings.
    pub rooms: std::sync::Arc<Vec<RoomLight>>,
    /// How wet the world is, and how soaked (0 to 1; the timecycle's rain).
    pub wetness: [f32; 2],
    /// The direction toward the sun where it is set by hand (the studio's
    /// sun control, `View3d::sun`), in place of the timecycle's or the
    /// fixed one.
    pub sun: Option<[f32; 3]>,
    /// From inside an interior: the part of the screen the world about
    /// it is seen through (from -1 to 1, x from the left, y from the
    /// bottom: lowest x and y, highest), and the first of `draws` that is
    /// of that world; those draws are cut to it (`rooms::seen_from`).
    pub outside_clip: Option<([f32; 4], usize)>,
    /// The particles' points and batches (`crate::ptx`), drawn as sprites
    /// over the timecycle's light (`particles.rs`).
    pub particles: Option<std::sync::Arc<crate::ptx::DrawList>>,
}

/// A room's openings onto the world (their corners in the world and a
/// weight: 1 for its own windows and doors, less for a neighbour's) and
/// the area of its faces, for the light that comes in (`gpu/rooms.rs`),
/// and its gates: its portals (corners in the world) and the room each
/// leads to (`lamps::OUTSIDE`, a room's number from 1, or
/// `lamps::UNNUMBERED`), through which alone a light of another room
/// lights it; and its box in the world (its middle and half axes),
/// where the sun that comes in lands (`gpu/rooms.rs`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomLight {
    pub openings: Vec<([[f32; 3]; 4], f32)>,
    pub surface: f32,
    pub gates: Vec<([[f32; 3]; 4], u16)>,
    pub space: Option<([f32; 3], [[f32; 3]; 3])>,
}

/// Bytes uploaded in one frame at most, and the time spent uploading
/// after which no more is begun, so that a frame stays short (one model
/// or texture is always taken, so a large one still gets there).
const UPLOAD_PER_FRAME: usize = 24 << 20;
const UPLOAD_TIME: std::time::Duration = std::time::Duration::from_millis(3);

/// A map by id: a model's key or a texture's, already hashes, so the
/// cheap word hasher does (`materials.rs`; both are looked up thousands
/// of times a frame).
pub type IdMap<V> = HashMap<u64, V, std::hash::BuildHasherDefault<materials::WordHasher>>;

/// The models and textures of one view on the GPU, those waiting to get
/// there, and the targets the view is drawn into.
#[derive(Default)]
pub struct Gpu {
    models: counted::Counted<GpuModel>,
    textures: counted::Counted<GpuTexture>,
    waiting_models: Vec<(u64, CpuModel)>,
    waiting_textures: Vec<(u64, Image)>,
    /// Cube maps waiting to be uploaded (`cubes.rs`).
    waiting_cubes: Vec<(u64, vg_content::cube::Cube)>,
    /// Textures of plain mips: those waiting, their larger mips asked
    /// for and come back (`stream.rs`).
    streaming: stream::Streaming,
    /// The view's own targets and buffers, made at its first frame.
    view: Option<draw::ViewTargets>,
    /// The textures' bind groups by the ids of the textures bound (0 for
    /// none).
    materials: materials::Materials,
    /// Everything is to be dropped at the next frame.
    clear: bool,
    /// Models to drop at the next frame (with the textures no other
    /// model uses).
    evicted: Vec<u64>,
    /// How many models given use each texture (`uses.rs`).
    uses: uses::Uses,
    /// Bytes on the GPU: models, textures.
    pub model_bytes: usize,
    pub texture_bytes: usize,
    /// Triangles and instances the last frame drew.
    pub drawn: (u64, u64),
    /// The tints, lamps and grime the families' shading takes.
    pub shading: Shading,
    /// The timecycle's atmosphere, made at the first frame with daylight,
    /// and whether the last frame went through it (and its tone curve).
    atmosphere: Option<atmosphere::Atmosphere>,
    graded: bool,
    /// The title's detail atlas on the GPU (bound in every material's
    /// group), and one waiting to get there.
    detail: Option<wgpu::TextureView>,
    waiting_detail: Option<std::sync::Arc<DetailAtlas>>,
    /// The title's stars texture, waiting to get to the atmosphere.
    waiting_stars: Option<std::sync::Arc<SkyTexture>>,
    /// The title's cloud textures, waiting to get to the atmosphere.
    waiting_clouds: Option<std::sync::Arc<clouds::CloudTextures>>,
    /// The standing water's tint maps' texture keys (`view_textures::
    /// weather_map_keys`; 0 none), and their places in the frame's texture
    /// table, given each frame (`FrameUniforms`' `hour.w`, `indoor.y`).
    weather_maps: [u64; 2],
    weather_places: [u32; 2],
    /// The ground tiles about the eye and their table (`ground.rs`).
    ground: ground::Ground,
    /// The tree imposters' atlases (`imposter.rs`), kept for the session.
    imposters: imposter::Imposters,
    /// The models' acceleration structures for the ray-traced shadows
    /// (`raytrace.rs`).
    ray: raytrace::Scene,
    /// The particle sprites' textures and buffers (`particles.rs`).
    particles: particles::Particles,
}

/// The title's microdetail atlas (`view_textures::detail_atlas`): layers
/// of one size, each level's texels of every layer in turn (RGBA, not
/// colour: two normal channels and an amount).
pub struct DetailAtlas {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    /// Per level from the largest: the layers' texels one after another.
    pub levels: Vec<Vec<u8>>,
}

/// One of the title's sky textures (`view_textures::stars`): RGBA texels
/// of each level from the largest.
pub struct SkyTexture {
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

/// The detail atlas as a 2D array texture with its levels.
fn upload_atlas(device: &wgpu::Device, queue: &wgpu::Queue, atlas: &DetailAtlas) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("detail atlas"),
        size: wgpu::Extent3d { width: atlas.width, height: atlas.height, depth_or_array_layers: atlas.layers },
        mip_level_count: atlas.levels.len().max(1) as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, texels) in atlas.levels.iter().enumerate() {
        let (width, height) = ((atlas.width >> level).max(1), (atlas.height >> level).max(1));
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            texels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: atlas.layers },
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(wgpu::TextureViewDimension::D2Array), ..Default::default() })
}

impl Gpu {
    /// Has the model `key` drawn from the next frame on.
    pub fn add_model(&mut self, key: u64, model: CpuModel) {
        self.uses.add(uses::looks(&model.parts));
        self.waiting_models.push((key, model));
    }

    /// Has the imposter model `key` drawn as a card from the next frame
    /// on, over an atlas drawn from `tree` (its tree's model) once the
    /// tree's textures are there (`imposter.rs`).
    pub fn add_imposter(&mut self, key: u64, tree: CpuModel) {
        self.add_model(key, imposter::card(key));
        self.imposters.add(key, tree);
    }

    /// Imposter atlases made, and the bytes they take.
    pub fn imposter_atlases(&self) -> (usize, usize) {
        (self.imposters.made(), self.imposters.bytes)
    }

    /// Has particle texture `id` drawn with from the next frame (`None`:
    /// it could not be read).
    pub fn add_sprite_texture(&mut self, id: u64, image: Option<particles::SpriteImage>) {
        self.particles.add_texture(id, image);
    }

    pub fn add_texture(&mut self, id: u64, image: Image) {
        self.waiting_textures.push((id, image));
    }

    /// Has the detail atlas drawn with from the next frame on (once: a
    /// second is ignored).
    pub fn set_detail(&mut self, atlas: std::sync::Arc<DetailAtlas>) {
        if self.detail.is_none() && self.waiting_detail.is_none() {
            self.waiting_detail = Some(atlas);
        }
    }

    /// Has the sky's stars drawn from the next frame on.
    pub fn set_stars(&mut self, stars: std::sync::Arc<SkyTexture>) {
        self.waiting_stars = Some(stars);
    }

    /// Has the standing water tinted by the title's tint maps (their
    /// textures given as any other, `Decoded::give`) from the next frame.
    pub fn set_weather_maps(&mut self, keys: [u64; 2]) {
        self.weather_maps = keys;
    }

    /// Has the ground under four-layer surfaces drawn from `tiles` (their
    /// maps given as any other texture, `Decoded::give`) from the next
    /// frame; the maps only the tiles given up read, and no model, go.
    pub fn set_ground_tiles(&mut self, tiles: Vec<std::sync::Arc<ground::NearTile>>) {
        let gone: Vec<u64> = self.ground.set(tiles).into_iter().filter(|&id| !self.uses.used(id)).collect();
        self.drop_textures(&gone);
    }

    /// Has the weather's clouds drawn from the next frame on.
    pub fn set_clouds(&mut self, clouds: std::sync::Arc<clouds::CloudTextures>) {
        self.waiting_clouds = Some(clouds);
    }

    /// Drops every model and texture (at the next frame).
    pub fn clear(&mut self) {
        self.uses.clear();
        self.waiting_models.clear();
        self.waiting_textures.clear();
        self.waiting_cubes.clear();
        self.streaming.clear();
        self.clear = true;
    }

    /// A model's parts as drawn, a line each (the self-test's `pickat`):
    /// triangles, family, the textures it names and its switches.
    pub fn describe(&self, key: u64) -> Option<String> {
        let model = self.models.get(&key)?;
        let id = |id: Option<u64>| id.map_or_else(|| "-".to_owned(), |id| format!("{id:016x}"));
        let lines: Vec<String> = model
            .parts
            .iter()
            .enumerate()
            .map(|(n, p)| {
                let l = &p.look;
                format!(
                    "  part {n}: {} triangles, {:?}, colour {} (set {}), layer {}, normal {}, specular {}, packed {}, palette {} (tint {}), cutout {}, strands {}, flora {:?}, uber {}",
                    p.count / 3,
                    l.family,
                    id(l.colour),
                    l.colour_set,
                    id(l.layer),
                    id(l.normal),
                    id(l.specular),
                    id(l.packed),
                    id(l.palette),
                    l.tint,
                    l.cutout,
                    l.strands,
                    l.flora,
                    l.uber.is_some()
                )
            })
            .collect();
        Some(lines.join("\n"))
    }

    /// Whether everything given is on the GPU, and no larger mips are
    /// wanted or on the way.
    pub fn settled(&self) -> bool {
        self.nothing_waiting() && self.streaming.idle()
    }

    /// Whether no model or picture waits to be uploaded.
    fn nothing_waiting(&self) -> bool {
        self.waiting_models.is_empty() && self.waiting_textures.is_empty() && self.waiting_cubes.is_empty()
    }

    /// Whether more can be given without piling up: less than two frames'
    /// uploads ([`UPLOAD_PER_FRAME`]) wait, and no cube map. (Waiting for
    /// an empty queue took one model or picture a frame: a region of
    /// 3,000 models loaded in 52 s whatever the loading threads.)
    pub fn has_room(&self) -> bool {
        let models: usize = self.waiting_models.iter().map(|(_, model)| model.bytes()).sum();
        let textures: usize = self.waiting_textures.iter().map(|(_, image)| image.rgba.len()).sum();
        self.waiting_cubes.is_empty() && models + textures < 2 * UPLOAD_PER_FRAME
    }

    /// Whether the ray-traced shadows are on and their structures not yet
    /// all built and placed (the self-test's `waitrays`).
    pub fn rays_building(&self) -> bool {
        raytrace::RAYTRACE.load(std::sync::atomic::Ordering::Relaxed) && raytrace::AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) && self.ray.building()
    }

    /// What the ray-traced shadows' structures hold, in a line.
    pub fn rays_report(&self) -> String {
        self.ray.report()
    }

    /// Whether the model `key` is on the GPU (and not about to be
    /// dropped with everything).
    pub fn has_model(&self, key: u64) -> bool {
        !self.clear && self.models.contains_key(&key)
    }

    /// How far each level of detail of model `key` is drawn, the finest
    /// first (`CpuModel::level_distances`); empty for a model of one level
    /// or one not on the GPU.
    pub fn level_distances(&self, key: u64) -> &[f32] {
        self.models.get(&key).map_or(&[], |model| model.level_distances.as_slice())
    }

    /// Whether the model `key` keeps its levels of detail in an orbit too:
    /// grown strands (`Look::grown`), whose levels thin the strands drawn
    /// with the distance, not a mesh the orbit means to look at up close.
    pub fn levels_in_orbit(&self, key: u64) -> bool {
        self.models.get(&key).is_some_and(|model| !model.parts.is_empty() && model.parts.iter().all(|part| part.look.grown))
    }

    /// Whether the model `key` is on the GPU or on the way there.
    pub fn has_or_waits(&self, key: u64) -> bool {
        self.has_model(key) || self.waiting_models.iter().any(|(k, _)| *k == key)
    }

    /// The models on the GPU: their keys and bytes.
    pub fn models(&self) -> impl Iterator<Item = (u64, usize)> + '_ {
        self.models.iter().filter(|_| !self.clear).map(|(k, m)| (*k, m.bytes))
    }

    /// The textures on the GPU or on the way there, but for those only the
    /// models waiting to be evicted use: they go at the next frame, and a
    /// region begun meanwhile that took them as there never read them
    /// again (a grass overlay read for one region, dropped as it went,
    /// left the next region's median on the blank white).
    pub fn texture_ids(&self) -> impl Iterator<Item = u64> + '_ {
        let mut evicted = self.evicted.clone();
        evicted.sort_unstable();
        evicted.dedup();
        let going = self.uses.used_only_by(evicted.iter().filter_map(|key| self.models.get(key)).map(|model| uses::looks(&model.parts)));
        let kept = self.textures.keys().filter(|_| !self.clear);
        let waiting = self.waiting_textures.iter().map(|(id, _)| id).chain(self.waiting_cubes.iter().map(|(id, _)| id));
        kept.chain(waiting).copied().chain(self.streaming.waiting_ids()).filter(move |id| !going.contains(id))
    }

    /// Drops the models `keys` at the next frame, and with them the
    /// textures no model left uses.
    pub fn evict(&mut self, keys: impl IntoIterator<Item = u64>) {
        self.evicted.extend(keys);
    }

    pub fn textures(&self) -> usize {
        self.textures.len()
    }

    fn drop_all(&mut self) {
        self.models.clear();
        self.textures.clear();
        self.materials.clear();
        self.imposters.forget_waiting();
        self.ray.clear();
        self.ground.clear();
        (self.model_bytes, self.texture_bytes) = (0, 0);
        self.clear = false;
    }

    /// Drops the evicted models, and the textures no model given uses
    /// any more (counted as models come and go, `uses.rs`), with the
    /// bind groups that hold them.
    fn drop_evicted(&mut self) {
        if self.evicted.is_empty() {
            return;
        }
        let mut unused = Vec::new();
        for key in std::mem::take(&mut self.evicted) {
            self.ray.forget(key);
            if let Some(model) = self.models.remove(&key) {
                self.model_bytes -= model.bytes;
                unused.extend(self.uses.remove(uses::looks(&model.parts)));
            }
        }
        // A far terrain's maps are its ground tile's sub-tiles' too.
        unused.retain(|&id| !self.ground.reads(id));
        self.drop_textures(&unused);
    }

    /// Drops the textures `ids` (those on the GPU) and the bind groups
    /// that hold any of them.
    fn drop_textures(&mut self, ids: &[u64]) {
        let gone: std::collections::HashSet<u64> = ids.iter().copied().filter(|id| self.textures.contains_key(id)).collect();
        if gone.is_empty() {
            return;
        }
        self.materials.forget(|id| gone.contains(&id));
        for id in gone {
            if let Some(texture) = self.textures.remove(&id) {
                self.texture_bytes -= texture.bytes;
            }
        }
    }
}

/// Alpha under this (of 255) is a hole (the fragment shader's cut).
const CUT: u8 = 48;

/// Whether a picture's alpha cuts holes: a twentieth of its texels or
/// more under the cut and as many solid.
fn cuts_holes(image: &Image) -> bool {
    let alpha = image.rgba.chunks_exact(4).map(|p| p[3]);
    let (holes, solid) = alpha.fold((0usize, 0usize), |(h, s), a| (h + usize::from(a < CUT), s + usize::from(a > 127)));
    let n = image.rgba.len() / 4;
    holes * 20 >= n && solid * 20 >= n
}

/// The picture at half the size, each texel the mean of four.
fn halved(image: &Image) -> Image {
    let (width, height) = ((image.width / 2).max(1), (image.height / 2).max(1));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    let (sx, sy) = ((2 * x + dx).min(image.width - 1), (2 * y + dy).min(image.height - 1));
                    u32::from(image.rgba[((sy * image.width + sx) * 4 + c) as usize])
                };
                rgba.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    Image { width, height, rgba }
}

/// The largest side the viewer asks the device for (`gui::mod`'s
/// limits).
pub const LARGEST_SIDE: u32 = 8192;

/// A tint palette's strip (one texel high, its width telling its rows and
/// their length: [`palette_shape`]) as a grid, a row of entries per texel
/// row, which `palette_tint` reads as it reads the strip: its entries a
/// row and rows. None for any other picture. (One of 128 rows of 64 is
/// 8194 wide, past the device's limit.)
pub fn palette_grid(width: u32, height: u32) -> Option<(u32, u32)> {
    let (rows, entries) = palette_shape(width);
    let whole = height == 1 && rows > 1 && rows * entries + (width & 7) == width;
    whole.then_some((entries, rows)).filter(|&(e, r)| e.max(r) <= LARGEST_SIDE)
}

/// A picture fitted to a device that takes textures up to `largest` a
/// side: a tint palette's strip too wide folded into its grid
/// ([`palette_grid`]), others halved until they fit.
fn fit_to(image: Image, largest: u32) -> Image {
    if image.width <= largest && image.height <= largest {
        return image;
    }
    if let Some((entries, rows)) = palette_grid(image.width, image.height) {
        eprintln!("texture: a tint palette {} wide folded into {rows} rows of {entries}", image.width);
        let rgba = image.rgba[..(rows * entries * 4) as usize].to_vec();
        return Image { width: entries, height: rows, rgba };
    }
    eprintln!("texture: {}x{} halved to fit {largest}", image.width, image.height);
    let mut image = image;
    while image.width > largest || image.height > largest {
        image = halved(&image);
    }
    image
}

/// The share of a picture's texels the cut keeps with alpha scaled by
/// `scale`.
fn kept(image: &Image, scale: f32) -> f32 {
    let n = image.rgba.len() / 4;
    let kept = image.rgba.chunks_exact(4).filter(|p| f32::from(p[3]) * scale >= f32::from(CUT)).count();
    kept as f32 / n.max(1) as f32
}

/// The smaller mips of a picture whose alpha cuts holes, down to one
/// texel. Averaged as they are, a fine mesh's wires and holes become a
/// grey alpha that the cut keeps or drops whole, so a wire fence reads
/// solid from a few metres off; each mip's alpha is scaled instead so
/// that the cut keeps the share of texels it keeps of the picture itself.
fn coverage_mips(image: &Image) -> Vec<Image> {
    let wanted = kept(image, 1.0);
    let mut out = Vec::new();
    let mut last = image.clone();
    while last.width > 1 || last.height > 1 {
        let mut mip = halved(&last);
        last = mip.clone();
        let (mut low, mut high) = (0.0f32, 8.0f32);
        for _ in 0..16 {
            let middle = (low + high) * 0.5;
            if kept(&mip, middle) < wanted { low = middle } else { high = middle }
        }
        for p in mip.rgba.chunks_exact_mut(4) {
            p[3] = (f32::from(p[3]) * high).min(255.0) as u8;
        }
        out.push(mip);
    }
    out
}

/// The bytes of a slice of plain numbers.
fn bytes_of<T: Copy>(values: &[T]) -> &[u8] {
    // SAFETY: `T` is `f32` or `u32` here: no padding, every bit pattern
    // valid as bytes; the length is the slice's size in bytes.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), std::mem::size_of_val(values)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layered_part_carries_the_frame_of_its_second_layers_set_in_the_room_words() {
        let (first, second) = ([0.0, 1.0, 0.0, 1.0], [0.5, -0.25, 1.0, -1.0]);
        let mesh = vg_content::mesh::Mesh { tangents: vec![first], tangents2: vec![second], ..Default::default() };
        let packed = |t: [f32; 4]| [u32::from(half_bits(t[0])) | u32::from(half_bits(t[1])) << 16, u32::from(half_bits(t[2])) | u32::from(half_bits(t[3])) << 16, 0];
        let words = |look: &Look| second_frame_words(look, &mesh, 0).map(f32::to_bits);
        assert_eq!(words(&Look::default()), [0; 3]);
        // A four-layer part: its second set's frame.
        assert_eq!(words(&Look { uber: Some(Default::default()), ..Look::default() }), packed(second));
        // A two-layer part with a second normal map: its layer's set's.
        let two = Look { layer: Some(1), layer_normal: Some(2), ..Look::default() };
        assert_eq!(words(&two), packed(first));
        assert_eq!(words(&Look { layer_set: 1, ..two }), packed(second));
        // A point without a second frame takes the first's.
        let bare = vg_content::mesh::Mesh { tangents: vec![first], ..Default::default() };
        assert_eq!(set_frame(&bare, 1, 0), first);
        assert_eq!(second_frame_words(&Look { uber: Some(Default::default()), ..Look::default() }, &bare, 0), [0.0; 3]);
        // A four-layer part's third colour stream rides in the third word.
        let coloured = vg_content::mesh::Mesh { colours3: vec![[1, 2, 3, 4]], ..bare };
        assert_eq!(second_frame_words(&Look { uber: Some(Default::default()), ..Look::default() }, &coloured, 0)[2].to_bits(), u32::from_le_bytes([1, 2, 3, 4]));
    }

    #[test]
    fn halves_and_room_words() {
        assert_eq!(half_bits(1.0), 0x3c00);
        assert_eq!(half_bits(-2.0), 0xc000);
        assert_eq!(half_bits(0.5), 0x3800);
        assert_eq!(half_bits(65504.0), 0x7bff);
        assert_eq!(half_bits(1e9), 0x7bff);
        assert_eq!(half_bits(1e-9), 0);
        // 1 + 2^-11 lies halfway between two halves: to the even one.
        assert_eq!(half_bits(1.0 + 1.0 / 2048.0), 0x3c00);
        let point = vg_content::look::room::WindowPoint { place: [0.5, 1.0], size: [2.5, 1.0], codes: [1, 2, 3, 4] };
        let words = room_words(&point).map(f32::to_bits);
        assert_eq!(words, [0x3c00_3800, 0x3c00_4100, 0x0403_0201]);
    }
    use vg_content::mesh::Mesh;
    use vg_content::scene::Part;

    #[test]
    fn a_palette_strip_too_wide_is_folded_into_its_rows() {
        // 128 rows of 64 entries: 8194 wide (k = 2).
        let width = 128 * 64 + 2;
        let rgba: Vec<u8> = (0..width).flat_map(|x| [(x % 251) as u8, (x / 251) as u8, 0, 255]).collect();
        assert_eq!(palette_grid(width, 1), Some((64, 128)));
        assert_eq!((palette_grid(width, 2), palette_grid(1000, 1)), (None, None));
        let grid = fit_to(Image { width, height: 1, rgba: rgba.clone() }, 8192);
        assert_eq!((grid.width, grid.height), (64, 128));
        // Row 3's entry 5 is the strip's texel 3 * 64 + 5.
        let at = ((3 * 64 + 5) * 4) as usize;
        assert_eq!(grid.rgba[at..at + 4], rgba[at..at + 4]);
        // Any other picture too big is halved; one that fits is kept.
        let big = fit_to(Image { width: 16_384, height: 2, rgba: vec![9; 16_384 * 2 * 4] }, 8192);
        assert_eq!((big.width, big.height), (8192, 1));
        let small = fit_to(Image { width: 37, height: 1, rgba: vec![0; 37 * 4] }, 8192);
        assert_eq!((small.width, small.height), (37, 1));
    }

    #[test]
    fn a_mesh_of_holes_keeps_its_holes_in_its_mips() {
        // Wires one texel wide every four texels: a quarter solid.
        let side = 64u32;
        let mut rgba = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let wire = x % 4 == 0 || y % 4 == 0;
                rgba.extend_from_slice(&[90, 90, 90, if wire { 255 } else { 0 }]);
            }
        }
        let fence = Image { width: side, height: side, rgba };
        assert!(cuts_holes(&fence));
        let wanted = kept(&fence, 1.0);
        let mips = coverage_mips(&fence);
        assert_eq!(mips.len(), 6);
        assert_eq!((mips[5].width, mips[5].height), (1, 1));
        // Each mip keeps at least the picture's share, and the first still
        // has holes; where the wires are finer than a texel every texel is
        // alike and no scale brings holes back.
        for mip in &mips {
            assert!(kept(mip, 1.0) + 0.01 >= wanted);
        }
        assert!(kept(&mips[0], 1.0) < 1.0);
        // A mip whose alpha averaged under the cut is not dropped whole.
        let faint = Image { width: 2, height: 2, rgba: [[90, 90, 90, 40]; 4].concat() };
        let mut thin = faint.clone();
        thin.rgba[3] = 255;
        assert!(kept(&coverage_mips(&thin)[0], 1.0) > 0.0);
        // A picture without holes is left to the driver's mips.
        let solid = Image { width: 2, height: 2, rgba: vec![255; 16] };
        assert!(!cuts_holes(&solid));
    }

    #[test]
    fn a_window_carries_its_room_where_its_mesh_has_the_streams() {
        let mut mesh = Mesh::plain(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[0, 1, 2]]);
        mesh.uvs = vec![[0.0, 0.0]; 3];
        let room = vg_content::look::room::Room { cubes: [Some(5), None], ..Default::default() };
        let look = Look { colour: Some(7), layer: Some(8), room: Some(room), cubes: room.cubes, ..Look::default() };
        // Without the streams: no room, no cubes, the second layer kept.
        let plain = with_room(look, &mesh);
        assert_eq!((plain.room, plain.cubes, plain.layer), (None, [None; 2], Some(8)));
        mesh.uvs_extra = vec![[0.25, 0.5, 1.0, -3.0]; 3];
        mesh.colours3 = vec![[3, 102, 30, 26]; 3];
        let model = Loaded { parts: vec![Part { mesh, material: 0 }], ..Loaded::default() };
        let cpu = CpuModel::new(&model, &[look]);
        // The room rides in its own words; a two-layer interior keeps its
        // second layer.
        assert_eq!((cpu.parts[0].look.room, cpu.parts[0].look.layer), (Some(room), Some(8)));
        // The place, the height (one less -3) and depth over height, the codes.
        let point = room.point([0.25, 0.5, 1.0, -3.0], [3, 102, 30, 26]);
        assert_eq!(cpu.vertices[ROOM_AT..VERTEX].iter().map(|w| w.to_bits()).collect::<Vec<_>>(), room_words(&point).map(f32::to_bits));
    }

    #[test]
    fn a_model_becomes_one_vertex_and_one_index_buffer() {
        let mut first = Mesh::plain(
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[0, 1, 2]],
        );
        first.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let second = Mesh::plain(
            vec![[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0]],
            vec![[0, 1, 2], [2, 1, 3]],
        );
        let model = Loaded {
            parts: vec![
                Part {
                    mesh: first,
                    material: 1,
                },
                Part {
                    mesh: second,
                    material: 1,
                },
            ],
            ..Loaded::default()
        };
        let textured = Look {
            colour: Some(7),
            dirt: Some(8),
            ..Look::default()
        };
        let cpu = CpuModel::new(&model, &[textured, textured]);
        assert_eq!(cpu.vertices.len(), 7 * VERTEX);
        assert_eq!(cpu.indices, [0, 1, 2, 3, 4, 5, 5, 4, 6]);
        // The second mesh has no texture coordinates: drawn plain.
        assert_eq!(cpu.parts, [
            super::Part { first: 0, count: 3, look: textured, centre: [0.5, 0.5, 0.0], level: 0 },
            super::Part { centre: [0.5, 0.5, 1.0], ..super::Part::plain(3, 6) }
        ]);
        assert_eq!((cpu.triangles(), cpu.bytes()), (3, 7 * VERTEX * 4 + 9 * 4));
        // Position, normal, both sets (the second the first's here), no
        // second layer, open to the sky.
        assert_eq!(
            &cpu.vertices[VERTEX..VERTEX + 16],
            &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]
        );
        // No colour stream: white; no room.
        assert_eq!((cpu.vertices[VERTEX + 16].to_bits(), cpu.vertices[VERTEX + 17].to_bits()), (u32::MAX, 0));
        assert!(cpu.vertices[VERTEX + ROOM_AT..2 * VERTEX].iter().all(|w| w.to_bits() == 0));
        assert_eq!(bytes_of(&[1u32, 2]), [1, 0, 0, 0, 2, 0, 0, 0]);
        // The flat mode's: points only, all meshes as one part.
        let flat = CpuModel::flat(&model);
        assert_eq!((flat.stride, flat.vertices.len()), (FLAT_VERTEX, 7 * FLAT_VERTEX));
        assert_eq!(flat.indices, [0, 1, 2, 3, 4, 5, 5, 4, 6]);
        assert_eq!(flat.parts, [super::Part::plain(0, 9)]);
        assert_eq!(&flat.vertices[3..6], &[1.0, 0.0, 0.0]);
        let marker = CpuModel::marker();
        assert_eq!(marker.triangles(), 8);
        assert!(marker.indices.iter().all(|&i| (i as usize) < marker.vertices.len() / FLAT_VERTEX));

        let mut gpu = Gpu::default();
        assert!(gpu.settled());
        gpu.add_model(1, cpu);
        assert!(!gpu.settled() && !gpu.has_model(1));
        gpu.clear();
        assert!(gpu.settled());
    }
}
