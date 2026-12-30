//! A region of the world as things to draw: the placements near a
//! point, each with its model's meshes and textures. The command line's
//! software picture and the window's drawing on the GPU both start here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::image;
use crate::mesh::Mesh;
use crate::model::{self, Material};
use crate::pixels::Image;
use crate::raster::{Camera, Canvas, Surface};
use crate::look::srgb_key;
use crate::textures::Library;
use crate::lod::StandIn;
use crate::world::{Archive, ModelEntry, World};

mod grass;
mod point_props;
mod raw;
pub use grass::add_grass;
pub use point_props::{PlacedPointProp, add_point_props};
pub use raw::{RawModel, RawPart, drawable_raw, load_raw, load_with_raw};

/// One mesh of a model with the material it is drawn with.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub mesh: Mesh,
    pub material: usize,
}

/// A model read out of its image: the meshes of its finest level of
/// detail.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Loaded {
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    /// Geometries of the level whose buffers did not read.
    pub unread: usize,
    /// The name it states in its image, if any (shown, never kept).
    pub name: Option<String>,
    /// The archive it was read from, if known: its texture dictionaries
    /// are searched before the shared ones (`sources.rs`).
    pub archive: Option<PathBuf>,
    /// The textures its image holds itself (tint palettes): the library
    /// finds them by id once it has been given them (`part_looks`).
    pub in_image: Vec<crate::dictionary::InImage>,
    /// Its levels of detail when it holds more than one, the finest
    /// first: each level's parts follow the previous level's
    /// ([`drawable_in_view`]). Empty: every part is of one level, drawn
    /// at any distance.
    pub levels: Vec<Level>,
}

/// One level of detail of a [`Loaded`] model: how far from the eye it is
/// drawn (`model::Drawable::level_distances`) and where its parts start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub distance: f32,
    pub first_part: usize,
}

/// Of levels drawn out to `distances` (the finest first), the one drawn
/// at `distance`: the first that reaches that far, else the coarsest.
pub fn level_at(distances: impl Iterator<Item = f32>, distance: f32) -> u8 {
    let mut last = 0;
    for (n, reach) in distances.enumerate() {
        if distance <= reach {
            return n as u8;
        }
        last = n;
    }
    last as u8
}

impl Loaded {
    /// The number of the level (in [`Loaded::levels`]) part `part` is of;
    /// 0 for a model of one level.
    pub fn level_of(&self, part: usize) -> u8 {
        self.levels.iter().rposition(|level| level.first_part <= part).unwrap_or(0) as u8
    }

    /// The archive it was read from, as the texture lookup takes it.
    pub fn own(&self) -> Option<&Path> {
        self.archive.as_deref()
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.triangles.len()).sum()
    }

    /// Bytes the meshes take, roughly.
    pub fn bytes(&self) -> usize {
        self.parts
            .iter()
            .map(|p| p.mesh.points.len() * 32 + p.mesh.triangles.len() * 12)
            .sum()
    }

    /// The lowest and highest corner of the box about a model's meshes;
    /// `None` without a point.
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for part in &self.parts {
            let (l, h) = part.mesh.bounds();
            for a in 0..3 {
                low[a] = low[a].min(l[a]);
                high[a] = high[a].max(h[a]);
            }
        }
        (low[0] <= high[0]).then_some((low, high))
    }

    /// A camera that sees the whole model from the direction given
    /// (radians: turned about the up axis, tilted down).
    pub fn camera(&self, turn: f32, tilt: f32) -> Camera {
        let (low, high) = self.bounds().unwrap_or(([-1.0; 3], [1.0; 3]));
        let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let diagonal = (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt();
        Camera::orbit(middle, diagonal.max(1e-3) * 1.25, turn, tilt)
    }
}

/// The meshes of the drawable at `at` of an image: its finest level.
pub fn drawable(image: &image::Image, at: usize) -> Option<Loaded> {
    drawable_level(image, at, None)
}

/// The meshes of the drawable at `at` of an image at the level of detail
/// `level` (0 the finest; `None` for the finest it has); empty for a
/// level it lacks.
pub fn drawable_level(image: &image::Image, at: usize, level: Option<usize>) -> Option<Loaded> {
    let drawable = model::drawable(&image.system, at)?;
    let level = level.or_else(|| drawable.finest_level()).unwrap_or(0);
    Some(loaded_parts(image, &drawable, level, |_| true))
}

/// The meshes of the drawable at `at` of an image as the world's main
/// view draws it: its finest level without the parts kept for other
/// passes (`model::MAIN_VIEW`; a palm's crossed cards, a road cone's
/// shadow cone, drawn they stood as flat walls and doubled cones).
pub fn drawable_in_view(image: &image::Image, at: usize) -> Option<Loaded> {
    let drawable = model::drawable(&image.system, at)?;
    let level = drawable.finest_level().unwrap_or(0);
    Some(loaded_parts(image, &drawable, level, |g| drawable.in_main_view(level, g.part)))
}

/// What [`drawable_in_view`] gives, with the coarser levels after the
/// finest ([`Loaded::levels`]), for a view that draws each placement at
/// the level its distance takes.
pub fn drawable_levels_in_view(image: &image::Image, at: usize) -> Option<Loaded> {
    let drawable = model::drawable(&image.system, at)?;
    let present: Vec<usize> = (0..model::LEVELS).filter(|&level| !drawable.levels[level].is_empty()).collect();
    let finest = present.first().copied().unwrap_or(0);
    let mut out = loaded_parts(image, &drawable, finest, |g| drawable.in_main_view(finest, g.part));
    if present.len() < 2 {
        return Some(out);
    }
    // The coarser levels, each after the one before: the view draws a
    // placement's parts of the level its distance takes, as the title
    // switches them.
    out.levels.push(Level { distance: drawable.level_distances[finest], first_part: 0 });
    for &level in &present[1..] {
        let coarser = loaded_parts(image, &drawable, level, |g| drawable.in_main_view(level, g.part));
        out.levels.push(Level { distance: drawable.level_distances[level], first_part: out.parts.len() });
        out.unread += coarser.unread;
        out.parts.extend(coarser.parts);
    }
    Some(out)
}

/// The meshes of level `level` of `drawable` whose geometries `keep`
/// takes; empty for a level it lacks.
fn loaded_parts(image: &image::Image, drawable: &model::Drawable, level: usize, keep: impl Fn(&model::Geometry) -> bool) -> Loaded {
    let name = model::drawable_name(&image.system, drawable.at);
    let mut in_image = own_textures(image, drawable);
    let mut materials = drawable.materials.clone();
    if let Some(model) = name.as_deref().map(crate::schema::hash) {
        scope_held(&mut in_image, &mut materials, model);
    }
    let mut out = Loaded { materials, name, in_image, ..Loaded::default() };
    let geometries = drawable.levels.get(level).map_or(&[][..], Vec::as_slice);
    for geometry in geometries.iter().filter(|g| keep(g)) {
        match model::mesh(image, geometry) {
            Some(mesh) => out.parts.push(Part {
                mesh,
                material: geometry.material,
            }),
            None => out.unread += 1,
        }
    }
    out
}

/// Gives the textures a model's image holds, and its materials' references
/// to them, ids of the model's own ([`crate::sources::held_id`]).
pub(crate) fn scope_held(in_image: &mut [crate::dictionary::InImage], materials: &mut [model::Material], model: u32) {
    let held: std::collections::HashSet<u64> = in_image.iter().map(|t| t.id).collect();
    for texture in in_image.iter_mut() {
        texture.id = crate::sources::held_id(texture.id, model);
    }
    for reference in materials.iter_mut().flat_map(|m| m.textures.iter_mut()).filter(|r| held.contains(&r.id)) {
        reference.id = crate::sources::held_id(reference.id, model);
    }
}

/// The textures a drawable's image holds itself that its materials name,
/// copied out, each under the id the material names it by.
pub(crate) fn own_textures(image: &image::Image, drawable: &model::Drawable) -> Vec<crate::dictionary::InImage> {
    let Some(group) = drawable.own_textures else {
        return Vec::new();
    };
    let named: std::collections::HashSet<u64> = drawable.materials.iter().flat_map(|m| &m.textures).map(|r| r.id).collect();
    crate::dictionary::own_textures(&image.system, group)
        .into_iter()
        .filter(|(id, _)| named.contains(id))
        .filter_map(|(id, texture)| crate::dictionary::in_image(&texture, &image.graphics, id))
        .collect()
}

/// The model `entry` names, out of the archive of `archives` it lies in,
/// as the world's main view draws it ([`drawable_in_view`]).
pub fn load(archives: &[Archive], entry: &ModelEntry) -> Result<Loaded, Error> {
    let archive = archives
        .get(usize::from(entry.archive))
        .ok_or_else(|| Error::Unsupported("a model of an archive that is not open".into()))?;
    let image = image::load(archive.file.bytes(), &archive.items, entry.item as usize)?;
    let loaded = drawable_in_view(&image, entry.at as usize)
        .ok_or_else(|| Error::Unsupported("no drawable where the index says".into()))?;
    Ok(Loaded { archive: Some(archive.path.clone()), ..loaded })
}

/// What [`load`] gives, with the drawable's coarser levels after its
/// finest ([`drawable_levels_in_view`]): for the window's world view.
pub fn load_levels(archives: &[Archive], entry: &ModelEntry) -> Result<Loaded, Error> {
    let archive = archives
        .get(usize::from(entry.archive))
        .ok_or_else(|| Error::Unsupported("a model of an archive that is not open".into()))?;
    let image = image::load(archive.file.bytes(), &archive.items, entry.item as usize)?;
    let loaded = drawable_levels_in_view(&image, entry.at as usize)
        .ok_or_else(|| Error::Unsupported("no drawable where the index says".into()))?;
    Ok(Loaded { archive: Some(archive.path.clone()), ..loaded })
}

/// Whether a model is one the title keeps for its lighting, not for the
/// view: a global-illumination proxy (its stated name ends `_gi_proxy`).
/// Measured about the south beach: each is a closed hull of 12 to 136
/// triangles about a structure placed beside it (a container's is the
/// 12-triangle box of the container), with one plain `standard`
/// material in the solid draw bucket; drawn, it would hide the
/// structure it wraps, so the title does not draw it in the main view.
/// Nothing but the name tells it apart (entity flags, level, bucket and
/// part masks are those of ordinary buildings).
pub fn lights_only(model: &Loaded) -> bool {
    named_lights_only(model.name.as_deref())
}

/// [`lights_only`] by the model's stated name.
pub fn named_lights_only(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.to_ascii_lowercase().ends_with("_gi_proxy"))
}

/// Draws one model in software, at the origin of its own space.
pub fn model_picture(
    model: &Loaded,
    library: Option<&Library>,
    camera: &Camera,
    size: (u32, u32),
    wire: bool,
) -> Image {
    let mut canvas = Canvas::new(size.0, size.1);
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mut textures: HashMap<u64, Option<Image>> = HashMap::new();
    for part in &model.parts {
        let id = library.and_then(|l| colour_texture(model.materials.get(part.material)?, l, model.own()));
        let texture = id.and_then(|id| {
            textures
                .entry(id)
                .or_insert_with(|| library?.decode(id, 512).ok())
                .as_ref()
        });
        let surface = Surface {
            texture: texture.filter(|_| !part.mesh.uvs.is_empty()),
            wire,
            ..Surface::GREY
        };
        canvas.draw(camera, &part.mesh, &identity, &surface);
    }
    canvas.into_image()
}

/// The model as Wavefront OBJ text: an object per mesh with its normals
/// and texture coordinates, and as a comment the id of its colour
/// texture where one is known.
pub fn obj(model: &Loaded, library: Option<&Library>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let mut base = 1usize;
    for (n, part) in model.parts.iter().enumerate() {
        let mesh = &part.mesh;
        let _ = writeln!(out, "o mesh{n}");
        let colour = library.and_then(|l| colour_texture(model.materials.get(part.material)?, l, model.own()));
        if let Some(id) = colour {
            let _ = writeln!(out, "# material {}, colour texture {id:016x}", part.material);
        }
        for p in &mesh.points {
            let _ = writeln!(out, "v {} {} {}", p[0], p[1], p[2]);
        }
        for n in &mesh.normals {
            let _ = writeln!(out, "vn {} {} {}", n[0], n[1], n[2]);
        }
        // OBJ's v grows upward.
        for uv in &mesh.uvs {
            let _ = writeln!(out, "vt {} {}", uv[0], 1.0 - uv[1]);
        }
        let textured = !mesh.uvs.is_empty();
        for t in &mesh.triangles {
            let corner = |i: usize| {
                let v = t[i] as usize + base;
                if textured {
                    format!("{v}/{v}/{v}")
                } else {
                    format!("{v}//{v}")
                }
            };
            let _ = writeln!(out, "f {} {} {}", corner(0), corner(1), corner(2));
        }
        base += mesh.points.len();
    }
    out
}

/// The colour texture of a material: the one its parameters name the
/// colour (`diffusetex`, else the first layer's `lyr0diffusetex`;
/// `look.rs`) where it is found (`sources.rs`, for a model of the
/// archive at `own`) in an sRGB format; for a material that names
/// neither, the first of its textures, in parameter order, found in an
/// sRGB format (normals and masks are stored plain). Its key. A named
/// colour that is only a dictionary's placeholder ([`is_placeholder`])
/// is not taken.
pub fn colour_texture(material: &Material, library: &Library, own: Option<&Path>) -> Option<u64> {
    let srgb = |t: &crate::model::TextureRef| srgb_key(t, library, own).map(|(key, _)| key);
    let named = |role: crate::look::Role| {
        let found = material.textures.iter().filter(|t| crate::look::Role::of(t.parameter) == role).find_map(srgb);
        found.filter(|&key| !is_placeholder(key, library.info(key)))
    };
    // A material that names its colour has no other: where that texture
    // is in no database (a vehicle's paint, a placeholder of 4 by 4) the
    // part is drawn in its plain tint rather than with whatever sRGB
    // texture comes first (a decal, a dirt map).
    let names = material.textures.iter().any(|t| matches!(crate::look::Role::of(t.parameter), crate::look::Role::Colour | crate::look::Role::Layer(0)));
    if names {
        return named(crate::look::Role::Colour).or_else(|| named(crate::look::Role::Layer(0)));
    }
    material.textures.iter().find_map(srgb)
}

/// Whether the texture of `key` (what it is: `info`) is a placeholder a
/// material names for its colour: found only in a dictionary
/// (`sources::DICTIONARY_KEY`) and 4 by 4 texels. The batched props'
/// coarser levels (`prop_batch_lod`, measured on the dump) name such a
/// colour, one flat value (0, 0, 128) in a shared dictionary, that their
/// pixel program multiplies by the tint palette's colour (read in its
/// translation); the title does not draw it as their colour. Before the
/// dictionaries were searched (0f5444c) the lookup found it nowhere and
/// the part drew in its tint, which is what this keeps.
pub fn is_placeholder(key: u64, info: Option<crate::sources::TextureInfo>) -> bool {
    key & crate::sources::DICTIONARY_KEY != 0 && info.is_some_and(|i| i.width <= 4 && i.height <= 4)
}

/// Whether a mesh is a terrain's by its texture coordinates: the first
/// set within the tile (0 to 1), the second repeating over many units.
pub fn covers_its_tile(mesh: &Mesh) -> bool {
    let within = |uv: &[f32; 2]| uv.iter().all(|t| (-0.01..=1.01).contains(t));
    let span = |axis: usize| {
        let values = mesh.uvs2.iter().map(|uv| uv[axis]);
        values.clone().fold(f32::MIN, f32::max) - values.fold(f32::MAX, f32::min)
    };
    !mesh.uvs.is_empty() && mesh.uvs.iter().all(within) && mesh.uvs2.len() == mesh.uvs.len() && span(0).max(span(1)) > 2.0
}

/// The texture a part is drawn with. A terrain's material (four or more
/// sRGB textures: three or four tiling colour layers, and last a colour
/// map of the whole tile at less detail than the layers) on a mesh that
/// covers its tile ([`covers_its_tile`]) is drawn with that colour map,
/// by the first texture coordinates; how the title blends the layers is
/// not read. Any other part with its material's colour texture. Its key,
/// for a model of the archive at `own`.
pub fn part_texture(material: &Material, mesh: &Mesh, library: &Library, own: Option<&Path>) -> Option<u64> {
    let srgb: Vec<(u64, u32)> = material.textures.iter().filter_map(|t| srgb_key(t, library, own)).collect();
    let (first, last) = (srgb.first()?, srgb.last()?);
    let terrain = srgb.len() >= 4 && last.1 < first.1 && covers_its_tile(mesh);
    if terrain && !white_under(library, last.0, mesh) {
        return Some(last.0);
    }
    if terrain {
        return Some(first.0);
    }
    colour_texture(material, library, own)
}

/// Whether the tile's colour map is near white over the part of the
/// tile the mesh covers (a road painted into the terrain): there it
/// tints nothing, the colour is the layers', and the part is drawn as
/// before, with its first colour layer.
fn white_under(library: &Library, id: u64, mesh: &Mesh) -> bool {
    let Ok(map) = library.decode(id, 64) else {
        return false;
    };
    let (mut lo, mut hi) = ([1f32; 2], [0f32; 2]);
    for uv in &mesh.uvs {
        for a in 0..2 {
            lo[a] = lo[a].min(uv[a]);
            hi[a] = hi[a].max(uv[a]);
        }
    }
    let span = |a: usize, size: u32| {
        let at = |t: f32| ((t.clamp(0.0, 1.0) * size as f32) as u32).min(size - 1);
        at(lo[a])..=at(hi[a])
    };
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    for y in span(1, map.height) {
        for x in span(0, map.width) {
            let at = ((y * map.width + x) * 4) as usize;
            for (c, total) in sum.iter_mut().enumerate() {
                *total += u64::from(map.rgba[at + c]);
            }
            n += 1;
        }
    }
    n > 0 && sum.iter().all(|&c| c > n * 200)
}

/// How each part of a model is drawn (`look.rs`).
pub fn part_looks(model: &Loaded, library: Option<&Library>) -> Vec<crate::look::Look> {
    if let Some(library) = library {
        library.adopt(&model.in_image);
    }
    model
        .parts
        .iter()
        .map(|p| {
            let (Some(material), Some(library)) = (model.materials.get(p.material), library) else {
                return crate::look::Look::default();
            };
            let own = model.own();
            crate::look::look(material, &p.mesh, library, own, part_texture(material, &p.mesh, library, own))
        })
        .collect()
}

/// The texture of each part of a model.
pub fn part_textures(model: &Loaded, library: Option<&Library>) -> Vec<Option<u64>> {
    model
        .parts
        .iter()
        .map(|p| part_texture(model.materials.get(p.material)?, &p.mesh, library?, model.own()))
        .collect()
}

/// What stands in a region: models and where each is placed.
#[derive(Debug, Clone, Default)]
pub struct Region {
    /// The distinct models, nearest surface first (a placement's
    /// distance less its model's reach).
    pub models: Vec<ModelEntry>,
    /// (model's number in `models`, placement's number in the index),
    /// nearest surface first.
    pub instances: Vec<(u32, u32)>,
    /// Placements in range whose model no image names.
    pub unresolved: usize,
    /// Placements in range of other levels of detail, left out.
    pub other_levels: usize,
    /// Placements in range of optional sets their interiors do not show.
    pub hidden_sets: usize,
    /// Models not drawn yet but wanted soon (where the eye is going,
    /// [`ahead`]), nearest that place first: loaded after `models`.
    pub prefetch: Vec<ModelEntry>,
    /// Props of the instance lists (`instanced.rs`), nearest list first.
    pub props: Vec<ListedProp>,
    /// Placements drawn as the ground's underlay ([`add_underlay`]).
    pub underlay: Vec<u32>,
    /// The props of the scenario points about the eye
    /// ([`add_point_props`]).
    pub point_props: Vec<PlacedPointProp>,
}

/// The models a region about `ahead` (where the eye will be) draws that
/// `now` does not, nearest that place's surface first: what to load
/// before the eye is there, so that its finer models are ready when the
/// plan made there wants them.
pub fn ahead(world: &World, now: &Region, ahead: [f32; 3], radius: f32) -> Vec<ModelEntry> {
    let have: std::collections::HashSet<(u8, u32, u32)> = now.models.iter().map(|m| (m.archive, m.item, m.at)).collect();
    region(world, ahead, radius, Rule::Distance).models.into_iter().filter(|m| !have.contains(&(m.archive, m.item, m.at))).collect()
}

/// Which placements about a point are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule<'a> {
    /// Those of these levels of detail whose model reaches into the
    /// radius about the point, seen from above.
    Levels(&'a [u8]),
    /// Those the files' own distances show from the point: each from
    /// where its finer stand-ins end out to its draw distance, and no
    /// farther than the radius.
    Distance,
    /// As `Distance`, but a placement among these (one drawn before)
    /// stays drawn until it is this share past either end of its range:
    /// levels of detail that do not flip to and fro on a border while
    /// the eye moves.
    Kept(&'a std::collections::HashSet<u32>, f32),
}

/// Models reach at most this far from where they are placed (the cells
/// looked into beyond the radius).
const REACH: f32 = 512.0;

/// The ground is loaded as if this share as far as it is: before props
/// at a like distance (holes in a flight were mostly ground not there).
const GROUND_SOONER: f32 = 0.3;

/// Whether a model is shaped like ground (a terrain tile, a stand-in of
/// many): wide and flat, at least 30 m across both ways and no taller
/// than a third of its width. Which models cover a terrain tile is only
/// known once they are loaded (`covers_its_tile`); this tells before.
pub fn looks_like_ground(m: &ModelEntry) -> bool {
    let (dx, dy, dz) = (m.high[0] - m.low[0], m.high[1] - m.low[1], m.high[2] - m.low[2]);
    dx.min(dy) >= 30.0 && dz <= dx.max(dy) / 3.0
}

/// How far below its place an underlay of ground is drawn, so the ground
/// drawn at its own level covers it where both are.
pub const UNDERLAY_DROP: f32 = 0.6;

/// The level of detail an underlay of ground is made of: the stand-ins
/// of a few hundred metres to a kilometre (about 400 of them shaped like
/// ground within 3 km of a city's middle; the next finer level has seven
/// times as many, the coarser ones a few kilometres across each).
pub const UNDERLAY_LEVEL: u8 = 3;

/// The coarse ground about `centre`: the stand-ins of
/// [`UNDERLAY_LEVEL`] shaped like ground within `radius`, the `most`
/// nearest, that `region` does not draw already: an underlay drawn a
/// little lower ([`UNDERLAY_DROP`]) under everything, so the ground is
/// never empty while finer tiles load. Added to `region`, its models
/// first (loaded before the rest), its placements in `region.underlay`.
pub fn add_underlay(world: &World, region: &mut Region, centre: [f32; 3], radius: f32, most: usize) {
    let placements = &world.index.placements;
    let drawn: std::collections::HashSet<u32> = region.instances.iter().map(|&(_, p)| p).collect();
    let flat = |i: u32| {
        let p = placements[i as usize].position;
        (p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2)
    };
    let mut near: Vec<u32> = world
        .within([centre[0], centre[1]], radius)
        .into_iter()
        .filter(|&i| {
            let p = &placements[i as usize];
            p.level == UNDERLAY_LEVEL && p.scale != [0.0, 0.0] && !drawn.contains(&i) && world.model(p.model).is_some_and(looks_like_ground)
        })
        .collect();
    near.sort_by(|&a, &b| flat(a).total_cmp(&flat(b)).then(a.cmp(&b)));
    near.truncate(most);
    let mut slots: HashMap<(u8, u32, u32), u32> = HashMap::new();
    let mut models: Vec<ModelEntry> = Vec::new();
    let mut instances = Vec::new();
    for i in near {
        let Some(entry) = world.model(placements[i as usize].model) else {
            continue;
        };
        let slot = *slots.entry((entry.archive, entry.item, entry.at)).or_insert_with(|| {
            models.push(*entry);
            models.len() as u32 - 1
        });
        instances.push((slot, i));
        region.underlay.push(i);
    }
    // The underlay's models first: the rest move up.
    let shift = models.len() as u32;
    for (slot, _) in &mut region.instances {
        *slot += shift;
    }
    for ListedProp { slot, .. } in &mut region.props {
        *slot += shift;
    }
    models.append(&mut region.models);
    region.models = models;
    region.instances.extend(instances);
}

/// The placements drawn about `centre` by `rule`, nearest first, with
/// their models.
pub fn region(world: &World, centre: [f32; 3], radius: f32, rule: Rule) -> Region {
    let placements = &world.index.placements;
    let flat = [centre[0], centre[1]];
    let distance = |i: u32| {
        let p = placements[i as usize].position;
        let height = match rule {
            Rule::Levels(_) => 0.0,
            Rule::Distance | Rule::Kept(..) => p[2] - centre[2],
        };
        ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2) + height.powi(2)).sqrt()
    };
    // How far a placement's model reaches from where it is placed.
    let reach_of = |i: u32| {
        let p = &placements[i as usize];
        world.model(p.model).map_or(0.0, |m| m.sphere[3] * p.scale[0].abs().max(p.scale[1].abs()))
    };
    // Nearest surface first, not nearest placement: a terrain tile or a
    // building is placed by a corner or a middle hundreds of metres from
    // the eye, and ordered by that it came after every prop about the
    // middle, so a region whose budget ran out showed props alone.
    let mut near: Vec<(f32, f32, u32)> = world
        .within(flat, radius + REACH)
        .into_iter()
        .map(|i| {
            let far = distance(i);
            let surface = far - reach_of(i).min(REACH);
            let ground = world.model(placements[i as usize].model).is_some_and(looks_like_ground);
            (if ground { surface * GROUND_SOONER } else { surface }, far, i)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut out = Region::default();
    let mut slots: HashMap<(u8, u32, u32), u32> = HashMap::new();
    for (_, far, i) in near {
        let p = &placements[i as usize];
        // A placement without a scale is a deleted one.
        if p.scale == [0.0, 0.0] {
            continue;
        }
        // An optional set its interior does not show.
        if !world.set_shown(p) {
            out.hidden_sets += usize::from(far <= radius);
            continue;
        }
        let entry = world.model(p.model);
        // A model placed outside the radius may reach into it.
        let reach = entry.map_or(0.0, |m| m.sphere[3] * p.scale[0].abs().max(p.scale[1].abs()));
        let by_stand_in = |slack: f32| shown_for_stand_in(world, i, far, centre, slack);
        let wanted = match rule {
            Rule::Levels(levels) => levels.contains(&p.level) && far - reach.min(REACH) <= radius,
            Rule::Distance => far <= radius && by_stand_in(0.0).unwrap_or_else(|| world.shown(p, far)),
            Rule::Kept(kept, slack) => {
                let slack = if kept.contains(&i) { slack } else { 0.0 };
                far <= radius * (1.0 + slack) && by_stand_in(slack).unwrap_or_else(|| world.shown_with(p, far, slack))
            }
        };
        if !wanted {
            out.other_levels += usize::from(far <= radius);
            continue;
        }
        let Some(entry) = entry else {
            out.unresolved += 1;
            continue;
        };
        let slot = *slots.entry((entry.archive, entry.item, entry.at)).or_insert_with(|| {
            out.models.push(*entry);
            out.models.len() as u32 - 1
        });
        out.instances.push((slot, i));
    }
    add_props(world, &mut out, &mut slots, flat, radius, rule);
    out
}

/// Whether the placement numbered `i`, `far` from the eye at `centre`, is
/// drawn by its coarser stand-in (`lod.rs`), if one is known: while the
/// eye is near enough to the stand-in for its finer pieces, by the
/// stand-in's distance, never with it and with no gap between them; an
/// instance list draws its instances from where it stands in out, each by
/// its distance seen from above (`add_props`), so the placement is drawn
/// nearer than that. One with finer pieces of its own gives way to them
/// inside its child distance, as ever. `slack` widens both ends.
fn shown_for_stand_in(world: &World, i: u32, far: f32, centre: [f32; 3], slack: f32) -> Option<bool> {
    let placements = &world.index.placements;
    let p = &placements[i as usize];
    let own = p.children > 0 && far < p.child_distance * (1.0 - slack);
    let near_enough = match world.stand_in_of(i)? {
        StandIn::Placement(s) => {
            let q = &placements[s as usize];
            let to_stand_in = (0..3).map(|a| (q.position[a] - centre[a]).powi(2)).sum::<f32>().sqrt();
            to_stand_in < q.child_distance * (1.0 + slack)
        }
        StandIn::List { store, list } => {
            let flat_far = (p.position[0] - centre[0]).hypot(p.position[1] - centre[1]);
            flat_far < world.props[store].lists()[list as usize].near * (1.0 + slack)
        }
    };
    Some(near_enough && !own)
}

/// Props of instance lists a region draws at most.
pub const PROPS_MOST: usize = 250_000;

/// The props of the instance lists about `centre` (seen from above) that
/// `region` draws by `rule`: a list of the levels asked for within its own
/// draw distance, its instances within the radius; or, by the distance
/// from the eye, each instance in its list's range of distances (from
/// where its finer lists end to its draw distance, as the title draws an
/// instance), nearest list first, up to [`PROPS_MOST`]. Their models join
/// the region's after its placements'.
///
/// (Taken a list at a time, a flight's 3 km took every instance of the
/// lists whose boxes held the eye, rocks and plants of a draw distance of
/// tens of metres out to the radius, and the cap was spent before the
/// trees about the eye were reached.)
fn add_props(world: &World, region: &mut Region, slots: &mut HashMap<(u8, u32, u32), u32>, centre: [f32; 2], radius: f32, rule: Rule) {
    let mut lists: Vec<(f32, usize, u32)> = Vec::new();
    for (store, props) in world.props.iter().enumerate() {
        for n in props.near(centre, radius) {
            let list = &props.lists()[n as usize];
            let far = list.distance_from(centre);
            // As placements: the finest levels about a middle, or by the
            // distance from the eye each from where its finer lists end.
            let wanted = match rule {
                Rule::Levels(levels) => levels.contains(&list.level) && far <= list.distance,
                Rule::Distance | Rule::Kept(..) => far <= list.distance,
            };
            if wanted {
                lists.push((far, store, n));
            }
        }
    }
    lists.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    for (_, store, n) in lists {
        let props = &world.props[store];
        let list = &props.lists()[n as usize];
        let Some(entry) = world.model(list.archetype) else {
            continue;
        };
        let (start, to) = instance_range(rule, list, radius);
        // Taken from the band before its near end too, where it dithers
        // in as its finer list dithers out.
        let from = (start - fade_band(start)).max(0.0);
        let near = |m: &[[f32; 4]; 3]| {
            let d2 = (m[0][3] - centre[0]).powi(2) + (m[1][3] - centre[1]).powi(2);
            d2 >= from * from && d2 <= to * to
        };
        let mut kept = props.props(n).filter(|p| near(&p.matrix)).peekable();
        if kept.peek().is_none() {
            continue;
        }
        let slot = *slots.entry((entry.archive, entry.item, entry.at)).or_insert_with(|| {
            region.models.push(*entry);
            region.models.len() as u32 - 1
        });
        region.props.extend(kept.map(|p| ListedProp { slot, matrix: p.matrix, tint: p.tint, colour: p.colour, range: [start, to] }));
        if region.props.len() >= PROPS_MOST {
            region.props.truncate(PROPS_MOST);
            break;
        }
    }
}

/// A prop of an instance list in a region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListedProp {
    /// Its model's number in [`Region::models`].
    pub slot: u32,
    pub matrix: [[f32; 4]; 3],
    /// Its tint palette row and tint colour (`instanced::Prop`).
    pub tint: u8,
    pub colour: [u8; 4],
    /// From and to how far from the eye its list is drawn
    /// ([`DISTANCE_SCALE`] applied): it dithers in over the [`fade_band`]
    /// before the first (where the finer list it stands in for dithers
    /// out) and out over the band before the second.
    pub range: [f32; 2],
}

/// The width of the band a list's props dither in or out over at a range
/// end `distance` metres from the eye: a tenth of it, at most 20 m. A
/// stand-in until the title's own is read (its culler takes per list a
/// fade start 3 to 30 m before the end; where it is stated is not known).
pub fn fade_band(distance: f32) -> f32 {
    (0.1 * distance).min(20.0)
}

/// What the title multiplies the distances it states by on the Series X
/// profile at its default settings: a drawable's level distances and a
/// list's `lodDist` (measured in its culler's records on a running frame:
/// 9998 kept as 6398.72, levels of 10/20/45 m as 6.4/12.8/28.8, a list of
/// `lodDist` 150 faded out by 96 m). Placements of their own are not
/// measured yet.
pub const DISTANCE_SCALE: f32 = 0.64;

/// The distances from the middle (seen from above) at which `rule` draws
/// an instance of `list`: within the radius for the levels asked for, or
/// by the distance from the eye in the list's own range, from where its
/// finer lists end to its draw distance.
fn instance_range(rule: Rule, list: &crate::instanced::List, radius: f32) -> (f32, f32) {
    match rule {
        Rule::Levels(_) => (0.0, radius),
        Rule::Distance | Rule::Kept(..) => (list.near * DISTANCE_SCALE, (list.distance * DISTANCE_SCALE).min(radius)),
    }
}

/// What a picture of a region was made of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drawn {
    pub placements: usize,
    pub unresolved: usize,
    pub other_levels: usize,
    pub models: usize,
    /// Models that did not load, and placements of models left out by
    /// the budget.
    pub failed: usize,
    pub over_budget: usize,
    pub triangles: u64,
    pub textures: usize,
    pub textured_parts: usize,
    pub parts: usize,
}

/// How a region is drawn by [`picture`].
pub struct Options<'a> {
    pub camera: Camera,
    pub width: u32,
    pub height: u32,
    /// Triangles drawn at most (a model's times its placements).
    pub budget: u64,
    /// The texture databases; `None` draws grey.
    pub library: Option<&'a Library>,
    /// Textures are read at this many texels a side at most.
    pub texture_side: u32,
    pub wire: bool,
    /// Nothing above this height of the world is drawn.
    pub cut: Option<f32>,
}

/// Draws `region` in software.
pub fn picture(
    archives: &[Archive],
    world: &World,
    region: &Region,
    options: &Options,
) -> (Image, Drawn) {
    let mut canvas = Canvas::new(options.width, options.height);
    canvas.cut = options.cut;
    let mut drawn = Drawn {
        unresolved: region.unresolved,
        other_levels: region.other_levels,
        ..Drawn::default()
    };
    let mut loaded: Vec<Option<Loaded>> = Vec::new();
    let mut textures: HashMap<u64, Option<Image>> = HashMap::new();
    let mut slot_of = 0usize;
    for &(slot, placement) in &region.instances {
        // Models are met in the order of their numbers.
        while slot_of <= slot as usize {
            let model = load(archives, &region.models[slot_of]).ok();
            match &model {
                Some(_) => drawn.models += 1,
                None => drawn.failed += 1,
            }
            loaded.push(model);
            slot_of += 1;
        }
        let Some(model) = loaded[slot as usize].as_ref().filter(|m| !lights_only(m)) else {
            continue;
        };
        if drawn.triangles + model.triangles() as u64 > options.budget {
            drawn.over_budget += 1;
            continue;
        }
        let placement = &world.index.placements[placement as usize];
        let matrix = placement.matrix();
        for part in &model.parts {
            let id = options.library.and_then(|library| {
                part_texture(model.materials.get(part.material)?, &part.mesh, library, model.own())
            });
            let texture = id.and_then(|id| {
                textures
                    .entry(id)
                    .or_insert_with(|| options.library?.decode(id, options.texture_side).ok())
                    .as_ref()
            });
            let textured = texture.is_some() && !part.mesh.uvs.is_empty();
            drawn.parts += 1;
            drawn.textured_parts += usize::from(textured);
            let surface = Surface {
                texture: texture.filter(|_| textured),
                wire: options.wire,
                ..Surface::GREY
            };
            canvas.draw(&options.camera, &part.mesh, &matrix, &surface);
        }
        drawn.placements += 1;
        drawn.triangles += model.triangles() as u64;
    }
    drawn.textures = textures.values().filter(|t| t.is_some()).count();
    (canvas.into_image(), drawn)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_flight_draws_a_listed_instance_only_in_its_lists_range() {
        let list = crate::instanced::List { archetype: 1, distance: 60.0, near: 20.0, level: 1, low: [0.0; 3], high: [4000.0; 3], first: 0, count: 0, item: 0, record: 0 };
        // By the eye: from where the finer lists end to the draw distance.
        let scale = super::DISTANCE_SCALE;
        assert_eq!(super::instance_range(super::Rule::Distance, &list, 3000.0), (20.0 * scale, 60.0 * scale));
        // About a middle: anywhere within the radius.
        assert_eq!(super::instance_range(super::Rule::Levels(&[1]), &list, 200.0), (0.0, 200.0));
        let wide = crate::instanced::List { distance: 9000.0, ..list };
        assert_eq!(super::instance_range(super::Rule::Distance, &wide, 3000.0), (20.0 * scale, 3000.0));
    }

    use super::*;
    use crate::model::TextureRef;
    use crate::synthetic;
    use crate::textures::TextureFile;

    #[test]
    fn lighting_proxies_are_told_by_their_stated_name() {
        let named = |name: Option<&str>| Loaded { name: name.map(str::to_owned), ..Loaded::default() };
        assert!(lights_only(&named(Some("sb_07_structure_gi_proxy"))));
        assert!(lights_only(&named(Some("SB_07_STRUCTURE_GI_PROXY"))));
        assert!(!lights_only(&named(Some("gmt_fw_shoe_proxy_01l"))));
        assert!(!lights_only(&named(None)));
    }

    #[test]
    fn ground_is_wide_and_flat() {
        let m = |low: [f32; 3], high: [f32; 3]| ModelEntry { name: 0, item: 0, root: crate::model::Root::Drawable, at: 0, sphere: [0.0; 4], low, high, archive: 0 };
        assert!(looks_like_ground(&m([0.0, 0.0, -5.0], [200.0, 200.0, 20.0])));
        assert!(!looks_like_ground(&m([0.0, 0.0, 0.0], [40.0, 40.0, 90.0])));
        assert!(!looks_like_ground(&m([0.0, 0.0, 0.0], [2.0, 3.0, 0.5])));
    }

    #[test]
    fn what_is_ahead_is_loaded_before_the_eye_is_there() {
        use crate::world::{Index, ModelEntry, Placement, World};
        let model = |name: u32, item: u32| ModelEntry { name, item, root: crate::model::Root::Drawable, at: 0, sphere: [0.0, 0.0, 0.0, 1.0], low: [-1.0; 3], high: [1.0; 3], archive: 0 };
        let placement = |name: u32, x: f32| Placement {
            position: [x, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            model: name,
            flags: 0,
            distance: 0.0,
            level: 0,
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
        };
        let index = Index { placements: vec![placement(1, 0.0), placement(2, 1000.0), placement(1, 1010.0)], models: vec![model(1, 10), model(2, 20)], ..Index::default() };
        let world = World::new(index);
        let now = region(&world, [0.0; 3], 300.0, Rule::Distance);
        assert_eq!(now.models.iter().map(|m| m.item).collect::<Vec<_>>(), vec![10]);
        // Ahead: the model there that is not drawn now, not the one that is.
        let soon = ahead(&world, &now, [1000.0, 0.0, 0.0], 300.0);
        assert_eq!(soon.iter().map(|m| m.item).collect::<Vec<_>>(), vec![20]);
    }

    #[test]
    fn a_placement_draws_the_first_level_reaching_its_distance() {
        // A model of three levels switching at 29.5 and 41.2 m, its last
        // drawn however far.
        let distances = [29.5, 41.2, crate::model::ALWAYS];
        let at = |distance| super::level_at(distances.iter().copied(), distance);
        assert_eq!((at(0.0), at(29.5), at(30.0), at(41.3), at(20_000.0)), (0, 0, 1, 2, 2));
        // No levels stated: the one level there is.
        assert_eq!(super::level_at(std::iter::empty(), 500.0), 0);
        let loaded = super::Loaded { levels: vec![super::Level { distance: 30.0, first_part: 0 }, super::Level { distance: crate::model::ALWAYS, first_part: 2 }], ..super::Loaded::default() };
        assert_eq!((loaded.level_of(0), loaded.level_of(1), loaded.level_of(2), loaded.level_of(5)), (0, 0, 1, 1));
        assert_eq!(super::Loaded::default().level_of(3), 0);
    }

    #[test]
    fn a_dictionary_colour_of_four_by_four_is_a_placeholder() {
        use crate::sources::{DICTIONARY_KEY, TextureInfo};
        let info = |side: u32| Some(TextureInfo { width: side, height: side, format: 72, mips: 1 });
        let in_dictionary = DICTIONARY_KEY | 3 << 32 | 0xb230_7b84;
        assert!(is_placeholder(in_dictionary, info(4)));
        // A real dictionary texture, and a database's small one (by id),
        // stay colours.
        assert!(!is_placeholder(in_dictionary, info(256)));
        assert!(!is_placeholder(0x1234, info(4)));
        assert!(!is_placeholder(in_dictionary, None));
    }

    #[test]
    fn the_colour_texture_is_the_first_stored_in_srgb() {
        // Two textures: one plain (format 28), one sRGB (29).
        let texture = |format: u32, id: u64| synthetic::Texture {
            x: synthetic::record(4, 4, 1, 0, format, 1),
            id,
            parts: vec![(vec![0x80; 4096], false)],
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.ttpf");
        std::fs::write(&path, synthetic::file(&[texture(28, 5), texture(29, 9)])).unwrap();
        let (library, failed) = Library::open(dir.path()).unwrap();
        assert_eq!((library.len(), failed), (2, 0));
        assert!(library.find(9).is_some() && library.find(6).is_none());
        let _: &TextureFile = &library.files()[0];
        let reference = |id: u64| TextureRef { parameter: 1, id, name_hash: None };
        let material = Material {
            shader: 0,
            textures: vec![reference(77), reference(5), reference(9)],
            ..Material::default()
        };
        assert_eq!(colour_texture(&material, &library, None), Some(9));
        let plain = Material {
            shader: 0,
            textures: vec![reference(5)],
            ..Material::default()
        };
        assert_eq!(colour_texture(&plain, &library, None), None);
        // A material that names its colour: that one, even after another
        // sRGB texture; named but plain, none rather than the other.
        let named = |id: u64| TextureRef { parameter: crate::schema::hash("diffusetex"), id, name_hash: None };
        let mut by_role = Material { shader: 0, textures: vec![reference(9), named(9)], ..Material::default() };
        assert_eq!(colour_texture(&by_role, &library, None), Some(9));
        by_role.textures = vec![reference(9), named(5)];
        assert_eq!(colour_texture(&by_role, &library, None), None);
        // A terrain's: four sRGB textures, the last smaller; drawn with
        // the last where the mesh's first coordinates stay in the tile
        // and the second repeat.
        let small = synthetic::Texture {
            x: synthetic::record(2, 2, 1, 0, 29, 1),
            id: 13,
            parts: vec![(vec![0x80; 4096], false)],
        };
        let white = synthetic::Texture {
            x: synthetic::record(2, 2, 1, 0, 29, 1),
            id: 14,
            parts: vec![(vec![0xff; 4096], false)],
        };
        // Closed first: a file mapped cannot be rewritten on Windows.
        drop(library);
        std::fs::write(&path, synthetic::file(&[texture(28, 5), texture(29, 9), texture(29, 10), texture(29, 11), small, white])).unwrap();
        let (library, _) = Library::open(dir.path()).unwrap();
        let terrain = Material {
            shader: 0,
            textures: [9, 10, 11, 13].map(reference).to_vec(),
            ..Material::default()
        };
        let mut mesh = Mesh::plain(vec![[0.0; 3]; 3], vec![[0, 1, 2]]);
        mesh.uvs = vec![[0.5, 0.5], [0.6, 0.5], [0.5, 0.6]];
        mesh.uvs2 = vec![[0.0, 0.0], [40.0, 0.0], [0.0, 40.0]];
        assert!(covers_its_tile(&mesh));
        assert_eq!(part_texture(&terrain, &mesh, &library, None), Some(13));
        // Where the tile's colour map is white it tints nothing: the
        // first layer as before.
        let road = Material {
            shader: 0,
            textures: [9, 10, 11, 14].map(reference).to_vec(),
            ..Material::default()
        };
        assert_eq!(part_texture(&road, &mesh, &library, None), Some(9));
        mesh.uvs[1] = [3.0, 0.5];
        assert_eq!(part_texture(&terrain, &mesh, &library, None), Some(9));
        let picture = library.decode(9, 64).unwrap();
        assert_eq!((picture.width, picture.height), (4, 4));
        assert!(library.decode(77, 64).is_err());
    }
}
