//! Tree imposters (`look::flora::Program::Imposter`): the atlases their
//! cards are drawn over. The title renders a forest's far trees as cards
//! over an atlas of each tree that it makes at run time (the imposter
//! models' own textures are 4x4 placeholders); its octahedral billboard
//! program blends the three of 8 x 8 views nearest the direction a tree
//! is seen from. Here each tree's model, read with its imposter
//! (`world/loading.rs`), is drawn on the GPU once into an atlas of the
//! same 8 x 8 views on a hemi-octahedron (`imposter.wgsl`): the colour
//! with the coverage, and the normal in the model's space with how much
//! the leaves take of an instance's tint.
//! The atlases are kept per imposter model within a budget (past it those
//! drawn least lately, the farthest first, go with their imposter models,
//! to be loaded again when wanted); the card's program
//! (`families/flora.wgsl`) picks and blends the views.

use std::collections::HashMap;

use eframe::egui_wgpu::wgpu;
use wgpu::util::DeviceExt;

use super::device::Shared;
use super::{CpuModel, GpuTexture, Part, bytes_of};
use vg_content::look::flora::{Flora, Program};
use vg_content::look::{Family, Look};

/// Views a side of the atlas (the title's billboards take 8 x 8;
/// `IMPOSTER_FRAMES` in `families/flora.wgsl`).
pub const FRAMES: u32 = 8;
/// Texels a side of a view's tile: the most, for a tree of
/// [`LARGEST_TILE_RADIUS`] metres or more, halved for each halving of the
/// radius down to the fewest (a sapling or a stump is a few pixels across
/// where its imposter is drawn).
const LARGEST_TILE: u32 = 64;
const FEWEST_TILE: u32 = 16;
const LARGEST_TILE_RADIUS: f32 = 6.0;
/// The smallest tile the levels go down to.
const LAST_LEVEL_TILE: u32 = 4;
/// Frames a tree waits for colour textures that are neither on the GPU nor
/// queued for it (still being read, or never to come: past the region's
/// budget) before it is drawn into its atlas with what is there.
const MOST_FRAMES_WAITED: u32 = 600;
/// Bytes the atlases may take; past it those not drawn the longest (the
/// farthest of them first) are dropped with their imposter models, which
/// the world view loads again (with their trees) when it wants them.
const ATLAS_BUDGET: usize = 192 << 20;
/// Frames an atlas is kept after it was last drawn, whatever the budget.
const KEPT_FRAMES: u64 = 300;
/// Atlases made in one frame at most.
const BAKES_PER_FRAME: usize = 4;
/// Bytes of the view a tile is drawn from (`BakeView` in `imposter.wgsl`).
const VIEW_BYTES: u32 = 80;
/// The alpha test of a cut-out that is not leaves: the alpha as it is.
const PLAIN_CUT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const COLOUR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// What the atlas's program reads of a model's vertex (`super::VERTEX`):
/// the position, the normal, the colour's coordinates and the second
/// colour stream.
const MODEL_ATTRIBUTES: [wgpu::VertexAttribute; 4] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 2 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 17 * 4, shader_location: 3 },
];

/// The texture ids of the atlas of the imposter model `card` (its colour,
/// its normal and depth): made up from the model's key, out of the way of
/// the title's ids, the normal's the colour's with its lowest bit set.
pub fn atlas_ids(card: u64) -> [u64; 2] {
    // SplitMix64's finaliser: a key's bits spread over the id.
    let mut z = card ^ 0x1a5_7e35_0000_0000;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let colour = (z ^ (z >> 31)) & !1;
    let colour = colour.max(2);
    [colour, colour | 1]
}

/// The card an imposter model is drawn as: one square, -0.5 to 0.5 in x
/// and y, which the card's program turns to the eye and sizes to its
/// tree; its atlas in the colour's and the packed map's slots.
pub fn card(key: u64) -> CpuModel {
    let [colour, normal] = atlas_ids(key);
    let white = f32::from_bits(u32::from_le_bytes([255; 4]));
    let mut vertices = Vec::new();
    for [x, y] in [[-0.5f32, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
        let uv = [x + 0.5, 0.5 - y];
        // Position, normal, both coordinates, the layer's share and the
        // occlusion, no tangent, a white colour stream; the rest (the second
        // stream, an interior's room) zero.
        let mut vertex = [0.0f32; super::VERTEX];
        vertex[..17].copy_from_slice(&[x, y, 0.0, 0.0, 0.0, 1.0, uv[0], uv[1], uv[0], uv[1], 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, white]);
        vertices.extend_from_slice(&vertex);
    }
    let look = Look { colour: Some(colour), packed: Some(normal), family: Family::Foliage, flora: Some(Flora::imposter()), ..Look::default() };
    CpuModel { vertices, indices: vec![0, 1, 2, 2, 3, 0], parts: vec![Part { first: 0, count: 6, look, centre: [0.0; 3], level: 0 }], stride: super::VERTEX, level_distances: Vec::new() }
}

/// The unit direction at `uv` (0 to 1 each way) of the hemi-octahedron
/// (`imposter_decode` in `families/flora.wgsl`).
fn decode(uv: [f32; 2]) -> [f32; 3] {
    let q = [uv[0] * 2.0 - 1.0, uv[1] * 2.0 - 1.0];
    let p = [(q[0] + q[1]) * 0.5, (q[0] - q[1]) * 0.5];
    normalize([p[0], p[1], 1.0 - p[0].abs() - p[1].abs()])
}

/// The direction view `view` is drawn from (its tile: column, row).
pub fn view_direction(view: u32) -> [f32; 3] {
    let last = (FRAMES - 1) as f32;
    decode([(view % FRAMES) as f32 / last, (view / FRAMES) as f32 / last])
}

/// The right and up of a view toward `toward` (`imposter_axes`).
pub fn view_axes(toward: [f32; 3]) -> [[f32; 3]; 2] {
    let mut right = cross([0.0, 0.0, 1.0], toward);
    if dot(right, right) < 1e-8 {
        right = [1.0, 0.0, 0.0];
    }
    let right = normalize(right);
    [right, cross(toward, right)]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt().max(1e-12);
    v.map(|c| c / length)
}

/// The sphere about a model's points: the middle of their box and the
/// half of its diagonal.
fn sphere(model: &CpuModel) -> [f32; 4] {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for point in model.vertices.chunks_exact(model.stride) {
        for a in 0..3 {
            low[a] = low[a].min(point[a]);
            high[a] = high[a].max(point[a]);
        }
    }
    if low[0] > high[0] {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let centre: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
    let half: [f32; 3] = std::array::from_fn(|a| (high[a] - low[a]) * 0.5);
    [centre[0], centre[1], centre[2], dot(half, half).sqrt().max(0.01)]
}

/// How a part's alpha cuts it in the atlas, if it does: the leaves' test
/// (their values' row 0: the threshold's base, the power of the facing,
/// the cap, the alpha's scale), or the alpha as it is for other cut-outs
/// and foliage.
fn cut_of(look: &Look) -> Option<[f32; 4]> {
    if let Some(flora) = look.flora.filter(|f| f.program == Program::Leaves) {
        return Some(flora.floats()[0]);
    }
    (look.cutout || look.family == Family::Foliage).then_some(PLAIN_CUT)
}

/// The leaves' tint scales of a part (their values' row 1: the weight's,
/// the luminance's), none off the leaves.
fn tint_scales(look: &Look) -> Option<[f32; 2]> {
    look.flora.filter(|f| f.program == Program::Leaves).map(|f| [f.floats()[1][1], f.floats()[1][2]])
}

/// The bytes of the view a tile is drawn from (`BakeView`) for a part of
/// `look`.
fn view_bytes(view: u32, sphere: [f32; 4], look: &Look) -> [u8; VIEW_BYTES as usize] {
    let cut = cut_of(look);
    let tint_weight = tint_scales(look).map_or(0.0, |[weight, _]| weight);
    let toward = view_direction(view);
    let [right, up] = view_axes(toward);
    let rows = [
        [right[0], right[1], right[2], 1.0 / sphere[3]],
        [up[0], up[1], up[2], f32::from(u8::from(cut.is_some()))],
        [toward[0], toward[1], toward[2], tint_weight],
        [sphere[0], sphere[1], sphere[2], 0.0],
        cut.unwrap_or(PLAIN_CUT),
    ];
    let mut out = [0u8; VIEW_BYTES as usize];
    for (k, v) in rows.as_flattened().iter().enumerate() {
        out[4 * k..4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// A tree waiting to be drawn into its imposter's atlas.
struct Waiting {
    card: u64,
    ids: [u64; 2],
    tree: CpuModel,
    frames: u32,
}

/// Texels a side of the tiles of the atlas of a tree of radius `radius`.
fn tile_for(radius: f32) -> u32 {
    let mut tile = LARGEST_TILE;
    let mut reach = LARGEST_TILE_RADIUS;
    while tile > FEWEST_TILE && radius < reach {
        tile /= 2;
        reach /= 2.0;
    }
    tile
}

/// Levels of an atlas of tiles of `tile` texels: down to tiles of
/// [`LAST_LEVEL_TILE`].
fn levels_for(tile: u32) -> u32 {
    (tile / LAST_LEVEL_TILE).max(1).ilog2() + 1
}

/// A made atlas: its two textures (all levels) and the tree's sphere;
/// its imposter model, the bytes it takes, and the frame it was last
/// drawn in and how near its nearest card was then.
struct Atlas {
    colour: wgpu::TextureView,
    normal: wgpu::TextureView,
    sphere: [f32; 4],
    /// The tree's leaves' tint luminance scale (1 without leaves).
    luminance: f32,
    card: u64,
    bytes: usize,
    seen: u64,
    distance: f32,
}

/// The atlases, those waiting to be made, and the programs that make
/// them (made at the first atlas).
#[derive(Default)]
pub struct Imposters {
    waiting: Vec<Waiting>,
    /// Trees drawn into their atlases while colour textures were missing,
    /// drawn again once those are on the GPU.
    partial: Vec<Waiting>,
    /// By the colour's id.
    atlases: super::counted::Counted<Atlas>,
    baker: Option<Baker>,
    /// Bytes the atlases take on the GPU.
    pub bytes: usize,
    /// When the atlases made were last told on the standard error.
    told: Option<std::time::Instant>,
    /// Frames drawn (what an atlas's last use is counted in).
    frame: u64,
}

impl Imposters {
    /// How many times the atlases made have changed (`counted.rs`).
    pub fn changes(&self) -> u64 {
        self.atlases.changes()
    }

    /// Has the imposter model `card`'s atlas drawn from `tree` (its tree's
    /// model) once the tree's textures are on the GPU, unless it is made
    /// or waits already.
    pub fn add(&mut self, card: u64, tree: CpuModel) {
        let ids = atlas_ids(card);
        if self.atlases.contains_key(&ids[0]) || self.waiting.iter().chain(&self.partial).any(|w| w.ids == ids) {
            return;
        }
        self.waiting.push(Waiting { card, ids, tree, frames: 0 });
    }

    /// Whether `id` is a made atlas's texture.
    pub fn has(&self, id: u64) -> bool {
        self.atlases.contains_key(&(id & !1))
    }

    /// The texture `id` of a made atlas (its colour or its normal).
    pub fn view(&self, id: u64) -> Option<&wgpu::TextureView> {
        self.atlases.get(&(id & !1)).map(|a| if id & 1 == 0 { &a.colour } else { &a.normal })
    }

    /// A card's values (a part of `look::flora::Program::Imposter`; others
    /// are left as they are) once its atlas is made: row 0 the tree's
    /// sphere, row 1 its leaves' tint luminance scale.
    pub fn values(&self, look: &Look, values: &mut vg_content::look::MaterialValues) {
        if !look.flora.is_some_and(|f| f.program == Program::Imposter) {
            return;
        }
        if let Some(atlas) = look.colour.and_then(|id| self.atlases.get(&id)) {
            values[0] = atlas.sphere.map(f32::to_bits);
            values[1] = [atlas.luminance, 0.0, 0.0, 0.0].map(f32::to_bits);
        }
    }

    /// Notes that the card of the imposter look `look` is drawn this frame,
    /// its nearest instance `distance` metres from the eye.
    pub fn drawn(&mut self, look: &Look, distance: f32) {
        let frame = self.frame;
        if let Some(atlas) = look.colour.filter(|_| look.flora.is_some_and(|f| f.program == Program::Imposter)).and_then(|id| self.atlases.get_mut(&id)) {
            atlas.distance = if atlas.seen == frame { atlas.distance.min(distance) } else { distance };
            atlas.seen = frame;
        }
    }

    /// Ends a frame: past the budget, drops the atlases not drawn for the
    /// longest (and not in the last [`KEPT_FRAMES`]), the farthest first;
    /// their imposter models and atlas ids, for the caller to drop too.
    pub fn trim(&mut self) -> (Vec<u64>, Vec<u64>) {
        self.frame += 1;
        let (mut cards, mut ids) = (Vec::new(), Vec::new());
        if self.bytes <= ATLAS_BUDGET {
            return (cards, ids);
        }
        let uses: Vec<Use> = self.atlases.iter().map(|(&id, a)| Use { id, seen: a.seen, distance: a.distance, bytes: a.bytes }).collect();
        for id in dropped(uses, self.frame, self.bytes, ATLAS_BUDGET) {
            if let Some(atlas) = self.atlases.remove(&id) {
                self.bytes -= atlas.bytes;
                cards.push(atlas.card);
                ids.extend([id, id | 1]);
            }
        }
        self.partial.retain(|w| !ids.contains(&w.ids[0]));
        if !cards.is_empty() {
            eprintln!("imposters: {} atlases dropped past the budget ({} kept, {:.1} MiB)", cards.len(), self.atlases.len(), self.bytes as f64 / (1 << 20) as f64);
        }
        (cards, ids)
    }

    /// Atlases made.
    pub fn made(&self) -> usize {
        self.atlases.len()
    }

    /// Forgets the trees waiting (the view starts again; the atlases are
    /// kept).
    pub fn forget_waiting(&mut self) {
        self.waiting.clear();
    }

    /// Whether trees wait to be drawn into their atlases (or again).
    pub fn waiting(&self) -> bool {
        !self.waiting.is_empty() || !self.partial.is_empty()
    }

    /// The trees drawn without some of their colour textures whose
    /// textures are all on the GPU now: back to waiting, to be drawn again.
    fn complete_partial(&mut self, textures: &super::IdMap<GpuTexture>) {
        let mut k = 0;
        while k < self.partial.len() {
            if self.partial[k].tree.parts.iter().filter_map(|p| p.look.colour).all(|id| textures.contains_key(&id)) {
                let mut again = self.partial.swap_remove(k);
                again.frames = 0;
                self.waiting.push(again);
            } else {
                k += 1;
            }
        }
    }

    /// Makes the atlases of the trees whose colour textures are on the GPU
    /// (or, none of them `queued` to be uploaded, that waited long
    /// enough: drawn again once they come), a few a frame; the ids of the
    /// atlases made again (whose bind groups hold the old ones).
    pub fn make(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, shared: &Shared, textures: &super::IdMap<GpuTexture>, queued: &std::collections::HashSet<u64>) -> Vec<u64> {
        self.complete_partial(textures);
        let mut again = Vec::new();
        let mut made = 0;
        let mut k = 0;
        while k < self.waiting.len() && made < BAKES_PER_FRAME {
            let waiting = &mut self.waiting[k];
            let missing: Vec<u64> = waiting.tree.parts.iter().filter_map(|p| p.look.colour).filter(|id| !textures.contains_key(id)).collect();
            if !missing.iter().any(|id| queued.contains(id)) {
                waiting.frames += 1;
            }
            if !missing.is_empty() && waiting.frames < MOST_FRAMES_WAITED {
                k += 1;
                continue;
            }
            let waiting = self.waiting.swap_remove(k);
            let baker = self.baker.get_or_insert_with(|| {
                let baker = Baker::new(device, &shared.programs);
                shared.programs.persist();
                baker
            });
            let atlas = Atlas { card: waiting.card, seen: self.frame, ..baker.bake(device, encoder, shared, textures, &waiting.tree) };
            self.bytes += atlas.bytes;
            if let Some(old) = self.atlases.insert(waiting.ids[0], atlas) {
                self.bytes -= old.bytes;
                again.extend(waiting.ids);
            }
            if !missing.is_empty() {
                self.partial.push(waiting);
            }
            made += 1;
        }
        let tell = self.told.is_none_or(|t| t.elapsed().as_secs() >= 5);
        if made > 0 && self.waiting.is_empty() && tell {
            self.told = Some(std::time::Instant::now());
            eprintln!("imposters: {} atlases, {:.1} MiB ({} waiting for textures)", self.atlases.len(), self.bytes as f64 / (1 << 20) as f64, self.partial.len());
        }
        again
    }
}

/// An atlas's last use, as [`dropped`] weighs it.
struct Use {
    id: u64,
    seen: u64,
    distance: f32,
    bytes: usize,
}

/// The atlases to drop at frame `frame` to bring `bytes` within `budget`:
/// of those not drawn in the last [`KEPT_FRAMES`], the longest undrawn
/// first, of those drawn last in the same frame the farthest first.
fn dropped(mut uses: Vec<Use>, frame: u64, mut bytes: usize, budget: usize) -> Vec<u64> {
    uses.retain(|u| u.seen + KEPT_FRAMES < frame);
    uses.sort_by(|a, b| a.seen.cmp(&b.seen).then(b.distance.total_cmp(&a.distance)));
    let mut out = Vec::new();
    for u in uses {
        if bytes <= budget {
            break;
        }
        bytes = bytes.saturating_sub(u.bytes);
        out.push(u.id);
    }
    out
}

/// Bytes an atlas of tiles of `tile` texels takes: two textures of four
/// bytes a texel, with their levels.
fn atlas_bytes(tile: u32) -> usize {
    (0..levels_for(tile)).map(|level| 2 * 4 * (((FRAMES * tile) >> level) as usize).pow(2)).sum()
}

/// The programs that draw a tree into an atlas and fill its levels, and
/// the depth buffers they draw against (one per size of atlas).
struct Baker {
    bake: wgpu::RenderPipeline,
    level: wgpu::RenderPipeline,
    texture_layout: wgpu::BindGroupLayout,
    level_layout: wgpu::BindGroupLayout,
    depths: HashMap<u32, wgpu::TextureView>,
}

/// The atlas's two targets as the programs write them.
fn atlas_targets() -> [Option<wgpu::ColorTargetState>; 2] {
    [COLOUR_FORMAT, NORMAL_FORMAT].map(|format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL }))
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

impl Baker {
    fn new(device: &wgpu::Device, programs: &super::program_cache::ProgramCache) -> Baker {
        let module = programs.module(device, "imposter", super::device::IMPOSTER_WGSL);
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("imposter texture"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                texture_entry(4),
            ],
        });
        let level_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("imposter level"), entries: &[texture_entry(2), texture_entry(3)] });
        let bake_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("imposter"), bind_group_layouts: &[Some(&texture_layout)], immediate_size: VIEW_BYTES });
        let level_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("imposter level"), bind_group_layouts: &[Some(&level_layout)], immediate_size: 0 });
        let buffers = [Some(wgpu::VertexBufferLayout { array_stride: (super::VERTEX * 4) as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &MODEL_ATTRIBUTES })];
        let targets = atlas_targets();
        let bake = programs.render(device, &wgpu::RenderPipelineDescriptor {
            label: Some("imposter"),
            layout: Some(&bake_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_bake"), compilation_options: Default::default(), buffers: &buffers },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: super::device::DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_bake"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache: programs.cache(),
        });
        let level = programs.render(device, &wgpu::RenderPipelineDescriptor {
            label: Some("imposter level"),
            layout: Some(&level_pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_level"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_level"), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache: programs.cache(),
        });
        Baker { bake, level, texture_layout, level_layout, depths: HashMap::new() }
    }

    /// The depth buffer for atlases `side` texels a side.
    fn depth(&mut self, device: &wgpu::Device, side: u32) -> wgpu::TextureView {
        let made = self.depths.entry(side).or_insert_with(|| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("imposter depth"),
                    size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: super::device::DEPTH,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        });
        made.clone()
    }

    /// Draws `tree` into a new atlas from every view, then fills its
    /// levels.
    fn bake(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, shared: &Shared, textures: &super::IdMap<GpuTexture>, tree: &CpuModel) -> Atlas {
        let sphere = sphere(tree);
        let tile = tile_for(sphere[3]);
        let side = FRAMES * tile;
        let levels = levels_for(tile);
        let atlas_texture = |label: &str, format: wgpu::TextureFormat| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        };
        let colour = atlas_texture("imposter colour", COLOUR_FORMAT);
        let normal = atlas_texture("imposter normal", NORMAL_FORMAT);
        let depth = self.depth(device, side);
        self.draw_views(device, encoder, (shared, textures), tree, (sphere, tile, &depth), [&colour, &normal]);
        for level in 1..levels {
            self.fill_level(device, encoder, [&colour, &normal], level);
        }
        let whole = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let luminance = tree.parts.iter().find_map(|p| tint_scales(&p.look)).map_or(1.0, |[_, luminance]| luminance);
        Atlas { colour: whole(&colour), normal: whole(&normal), sphere, luminance, card: 0, bytes: atlas_bytes(tile), seen: 0, distance: 0.0 }
    }

    /// The tree drawn into the first level of `targets` from each view,
    /// part by part, each with its colour texture.
    fn draw_views(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        (shared, textures): (&Shared, &super::IdMap<GpuTexture>),
        tree: &CpuModel,
        (sphere, tile, depth): ([f32; 4], u32, &wgpu::TextureView),
        targets: [&wgpu::Texture; 2],
    ) {
        let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("imposter tree"), contents: bytes_of(&tree.vertices), usage: wgpu::BufferUsages::VERTEX });
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("imposter tree"), contents: bytes_of(&tree.indices), usage: wgpu::BufferUsages::INDEX });
        let parts: Vec<(&Part, wgpu::BindGroup)> = tree
            .parts
            .iter()
            .filter(|p| p.count > 0)
            .map(|part| {
                let view = part.look.colour.and_then(|id| textures.get(&id)).filter(|t| !t.cube).map_or(&shared.blank, |t| &t.srgb);
                let specular = part.look.specular.and_then(|id| textures.get(&id)).filter(|t| !t.cube).map_or(&shared.blank, |t| &t.view);
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("imposter texture"),
                    layout: &self.texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&shared.repeat) },
                        wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(specular) },
                    ],
                });
                (part, bind)
            })
            .collect();
        let level = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: 0, mip_level_count: Some(1), ..Default::default() });
        let views = targets.map(level);
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("imposter"),
            color_attachments: &[attachment(&views[0]), attachment(&views[1])],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.bake);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for view in 0..FRAMES * FRAMES {
            let (x, y) = ((view % FRAMES) * tile, (view / FRAMES) * tile);
            pass.set_viewport(x as f32, y as f32, tile as f32, tile as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, tile, tile);
            for (part, bind) in &parts {
                pass.set_bind_group(0, bind, &[]);
                pass.set_immediates(0, &view_bytes(view, sphere, &part.look));
                pass.draw_indexed(part.first..part.first + part.count, 0, 0..1);
            }
        }
    }

    /// Level `level` of both `targets`, each texel the mean of the four of
    /// the level above.
    fn fill_level(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, targets: [&wgpu::Texture; 2], level: u32) {
        let at = |t: &wgpu::Texture, level: u32| t.create_view(&wgpu::TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..Default::default() });
        let above = targets.map(|t| at(t, level - 1));
        let here = targets.map(|t| at(t, level));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("imposter level"),
            layout: &self.level_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&above[0]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&above[1]) },
            ],
        });
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("imposter level"),
            color_attachments: &[attachment(&here[0]), attachment(&here[1])],
            ..Default::default()
        });
        pass.set_pipeline(&self.level);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `imposter_encode` of `families/flora.wgsl`.
    fn encode(d: [f32; 3]) -> [f32; 2] {
        let z = d[2].max(0.0);
        let s = (d[0].abs() + d[1].abs() + z).max(1e-6);
        let p = [d[0] / s, d[1] / s];
        [(p[0] + p[1]) * 0.5 + 0.5, (p[0] - p[1]) * 0.5 + 0.5]
    }

    #[test]
    fn the_views_lie_on_the_upper_half_and_their_places_give_them_back() {
        for view in 0..FRAMES * FRAMES {
            let d = view_direction(view);
            assert!(d[2] >= -1e-6 && (dot(d, d) - 1.0).abs() < 1e-5);
            let uv = encode(d);
            let last = (FRAMES - 1) as f32;
            assert!((uv[0] * last - (view % FRAMES) as f32).abs() < 1e-4 && (uv[1] * last - (view / FRAMES) as f32).abs() < 1e-4, "view {view}: {uv:?}");
        }
        // The corners of the grid are level (the rim), seen from four sides.
        for view in [0, FRAMES - 1, FRAMES * (FRAMES - 1), FRAMES * FRAMES - 1] {
            assert!(view_direction(view)[2].abs() < 1e-6);
        }
    }

    #[test]
    fn a_views_axes_are_square_to_it_and_up_points_up() {
        for view in 0..FRAMES * FRAMES {
            let toward = view_direction(view);
            let [right, up] = view_axes(toward);
            assert!(dot(right, toward).abs() < 1e-5 && dot(up, toward).abs() < 1e-5 && dot(right, up).abs() < 1e-5);
            assert!(up[2] >= -1e-6);
            // Right-handed: right x up is toward the viewer.
            let back = cross(right, up);
            assert!(dot(back, toward) > 0.999);
        }
    }

    #[test]
    fn an_atlas_has_its_own_two_ids_and_a_card_binds_them() {
        let [colour, normal] = atlas_ids(7);
        assert_eq!(normal, colour | 1);
        assert_ne!(colour, 0);
        assert_ne!(atlas_ids(8)[0], colour);
        let card = card(7);
        assert_eq!((card.indices.len(), card.vertices.len()), (6, 4 * super::super::VERTEX));
        let look = card.parts[0].look;
        assert_eq!((look.colour, look.packed), (Some(colour), Some(normal)));
        assert_eq!(look.flora.map(|f| f.program), Some(Program::Imposter));
    }

    #[test]
    fn smaller_trees_take_smaller_tiles_with_fewer_levels() {
        assert_eq!([tile_for(12.0), tile_for(6.0), tile_for(5.0), tile_for(2.0), tile_for(0.1)], [64, 64, 32, 16, 16]);
        assert_eq!([levels_for(64), levels_for(32), levels_for(16)], [5, 4, 3]);
        assert_eq!(atlas_bytes(64), 2 * 4 * (512 * 512 + 256 * 256 + 128 * 128 + 64 * 64 + 32 * 32));
    }

    #[test]
    fn past_the_budget_the_longest_undrawn_and_farthest_atlases_go_first() {
        let at = |id, seen, distance| Use { id, seen, distance, bytes: 10 };
        let frame = 1000;
        let uses = || vec![at(1, 990, 50.0), at(2, 100, 300.0), at(3, 100, 900.0), at(4, 500, 10.0)];
        // Drawn within the last frames kept: never dropped.
        assert_eq!(dropped(uses(), frame, 40, 15), vec![3, 2, 4]);
        assert_eq!(dropped(uses(), frame, 40, 25), vec![3, 2]);
        assert!(dropped(uses(), frame, 40, 40).is_empty());
    }

    #[test]
    fn a_trees_sphere_holds_its_box() {
        let mut tree = card(1);
        tree.vertices[2] = 3.0;
        let s = sphere(&tree);
        assert!((s[2] - 1.5).abs() < 1e-6);
        assert!((s[3] - (0.25f32 + 0.25 + 2.25).sqrt()).abs() < 1e-5);
    }
}
