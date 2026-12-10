//! A character's hair as strands: the styles that fit its head
//! (`vg_content::groom::styles`), the one asked for grown layer by layer
//! (each groom a ribbon model in the hair's tint, or in its style's rows
//! where the title's library names them), and the Characters panel's row
//! that steps through the styles and turns layers on and off.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use eframe::egui;
use vg_content::assembly::{IDENTITY, Matrix, Placed, Role};
use vg_content::groom::atlas::{BANDS, SAMPLES, WidthRow};
use vg_content::groom::library::{StyleLibrary, StyleRows};
use vg_content::groom::{self, Growth, Roots, Style, bands};
use vg_content::look::{Family, Look, tint};
use vg_content::pose::{Rig, Stance};

use super::super::super::gpu::{CpuModel, Part as GpuPart, VERTEX};
use super::super::super::kit;
use super::super::super::theme;
use super::super::super::view_textures::Decoded;
use super::super::super::world::Data;
use super::build::{Built, Piece, Sub, posed_key};
use super::Assembled;

/// Segments a whole style may take (shared by its layers by their
/// strands, `layer_budgets`): about 3.2 million triangles of ribbons.
const STYLE_SEGMENTS: usize = 1_600_000;

/// Which style a character wears as strands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StyleChoice {
    /// The default for the hair drawable worn (`groom::default_style`).
    #[default]
    Default,
    /// No strands: the hair's stand-in shell and its cards.
    None,
    /// The n-th style that fits the head.
    Pick(usize),
}

/// What the strands of a style came to: which style (among those that
/// fit), and per layer its groom's item, its strands and whether it curls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grown {
    pub style: usize,
    pub layers: Vec<(u32, usize, bool)>,
}

/// What is asked of the hair.
#[derive(Debug, Clone, Default)]
pub struct HairRequest {
    pub grooms: Vec<groom::Entry>,
    /// Members by name hash, as (archive, item) (`Catalog::named`).
    pub named: std::sync::Arc<std::collections::HashMap<u64, (u8, u32)>>,
    pub choice: StyleChoice,
    /// Layers (grooms, by item) left out.
    pub hidden: HashSet<u32>,
    /// The groom's curls and turns applied (off: the guides' blend alone).
    pub curls: bool,
    /// The dense counts (some 30,000 strands a head, spread by area, each
    /// thinned by the share of the title's count drawn) instead of the
    /// title's (some 6,000, rooted as its program roots them).
    pub dense: bool,
    /// The title's hair library and its styles' sets (read on the first
    /// assembly that grows a style, `vg_content::groom::library`), and
    /// the cache folder it is kept in.
    pub styles: Arc<OnceLock<StyleLibrary>>,
    pub cache: PathBuf,
    /// The colour set the outfit worn names for the hair (its hair
    /// item's, `super::outfit`), in place of the style's default, and the
    /// asset keys of the drawables the outfit's items name: the set is
    /// its hair item's, so it colours only that hair (another style put
    /// in the hair slot keeps its own default).
    pub worn_colour: Option<(u32, Vec<u64>)>,
}

/// The high bits of a style's rows texture's id ([`rows_texture`]); a
/// hash of its texels below.
const ROWS_TEXTURE: u64 = 0x4a12_u64 << 48;
/// The rows texture: sixteen texels along the strand, eight rows (the
/// colour row's four bands, then the property row's).
const ROWS_HEIGHT: u32 = 2 * BANDS as u32;

/// The height of the head bone of `rig`.
fn head_of(rig: &Rig) -> Option<f32> {
    rig.named("SKEL_Head").map(|i| rig.bind[i][2][3])
}

/// Grows the style asked for on the head of `rig` into `built`: the
/// styles that fit (densest first), and per layer not hidden a piece of
/// ribbons. `hair_name` is the hair drawable worn (for the default).
///
/// The strands are grown in the rest pose and skinned as the title skins
/// its guides (`CS_PreSkinSimGuides`): each strand by the blend of its
/// three guides' eight bones (the groom's palette, bones of the body:
/// the neck's, the head's, the ears'), so a tail hangs with the neck
/// (`posing`: the stance, for the GPU's keys, and each bone's move from
/// the bind pose). The simulation that follows is not done here.
///
/// `scalp`: the worn head's points over the ears and behind the
/// hairline; the default style is the first of the preferred ones whose
/// grooms' roots cover most of it ([`covering_style`]).
#[allow(clippy::too_many_arguments)]
pub fn grow_style(data: &Data, hair: &HairRequest, rig: &Rig, posing: (Stance, &[Matrix]), hair_name: Option<&str>, scalp: &[[f32; 3]], on_gpu: &HashSet<u64>, built: &mut Built) {
    let Some(head) = head_of(rig) else {
        return;
    };
    let mut fitting: Vec<Style> = groom::styles(&hair.grooms).into_iter().filter(|s| s.fits_head(head)).collect();
    fitting.sort_by_key(|s| (std::cmp::Reverse(s.bytes()), s.grooms[0].item));
    // The hair drawable's own grooms, where the archive's names say them,
    // come first and are the default.
    let own = hair_name.map(|name| own_style(hair, name)).filter(|s| !s.grooms.is_empty());
    let has_own = own.is_some();
    if let Some(own) = own {
        fitting.insert(0, own);
    }
    let chosen = match hair.choice {
        StyleChoice::None => None,
        StyleChoice::Pick(k) => (!fitting.is_empty()).then(|| k % fitting.len()),
        StyleChoice::Default if has_own => Some(0),
        StyleChoice::Default => covering_style(data, &fitting, head, hair_name.map(groom::Wanted::of).unwrap_or_default(), scalp),
    };
    if let Some(k) = chosen {
        let rows = hair_name.and_then(|name| style_rows(data, hair, &fitting[k], name));
        // The property row's widths where it resolves (a groom's own page
        // width still comes first, `groom::Groom::page_width`).
        let width = rows.and_then(|r| r.property).map_or_else(WidthRow::fallback, |p| bands::property_width(&p));
        let growth = Growth { styling: hair.curls, width, ..Growth::default() };
        let rows = rows.and_then(|r| rows_texture(&r)).map(|(id, image)| {
            built.textures.push((id, Decoded::Rgba(image)));
            id
        });
        let layers: Vec<(groom::Entry, groom::Groom)> =
            fitting[k].grooms.iter().filter(|g| !hair.hidden.contains(&g.item)).filter_map(|g| Some((*g, read_groom(data, g)?))).collect();
        built.cap_roots = layers.iter().flat_map(|(_, g)| guide_roots(g)).collect();
        let mut grown = Grown {
            style: k,
            layers: Vec::new(),
        };
        for (g, share) in layer_budgets(&layers, &growth, hair.dense) {
            if let Some(layer) = grow_read(
                data,
                &g.0,
                g.1.clone(),
                (&share, rows),
                Some((rig, posing.0, posing.1)),
                on_gpu,
                built,
            ) {
                grown.layers.push(layer);
            }
        }
        built.strands = Some(grown);
    }
    built.styles = fitting;
}

/// The rows of the style `style` whose hair drawable is named `name`,
/// where the title's library resolves either: the colour set the outfit
/// worn names where `name` is its hair (`HairRequest::worn_colour`), else
/// the style's default.
fn style_rows(data: &Data, hair: &HairRequest, style: &Style, name: &str) -> Option<StyleRows> {
    let archive = data.archives.get(usize::from(style.grooms.first()?.archive))?;
    let library = hair.styles.get_or_init(|| StyleLibrary::load(&hair.cache, &archive.path, archive.file.bytes(), &archive.items));
    let rows = library.rows(name, worn_colour_of(hair.worn_colour.as_ref(), name));
    (rows.colour.is_some() || rows.property.is_some()).then_some(rows)
}

/// The colour set `worn` (the set, and the outfit's drawables) gives the
/// hair drawable named `name`: the set where the outfit names that
/// drawable (by its stem's asset key, as the library keys styles).
fn worn_colour_of(worn: Option<&(u32, Vec<u64>)>, name: &str) -> Option<u32> {
    let (set, drawables) = worn?;
    let stem = name.rsplit_once(".#").map_or(name, |(stem, _)| stem);
    drawables.contains(&vg_content::wardrobe::asset_key(stem)).then_some(*set)
}

/// The texture a style's rows ride in to the hair's pixel program (its
/// material's packed slot, `families/hair.wgsl`, `hair_rows`): the colour
/// row's four bands as their sRGB bytes, then the property row's; and
/// its id. Only where both rows resolve.
fn rows_texture(rows: &StyleRows) -> Option<(u64, vg_content::pixels::Image)> {
    let (colour, property) = (rows.colour?, rows.property?);
    let bands = colour.iter().chain(property.iter().map(|p| &p.texels));
    let rgba: Vec<u8> = bands.flat_map(|band| band.iter().flatten().copied()).collect();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    rgba.hash(&mut hasher);
    let id = ROWS_TEXTURE | (hasher.finish() & 0xffff_ffff_ffff);
    Some((id, vg_content::pixels::Image { width: SAMPLES as u32, height: ROWS_HEIGHT, rgba }))
}

/// Grows the face's own hair on the head of `rig`: brows and lashes, as
/// fine strands (the brows' and lashes' drawables are placeholders like
/// the hair's). A brow holds some 250 hairs, a lid's lashes some 100: as
/// many strands, a fifth of a millimetre wide (their rows of the title's
/// width atlas are not known: a constant row, inferred). Where the face moves
/// (`follow`), each strand takes the coarser head's skin at its root
/// (`super::face`) and is kept to move with the face over time.
pub fn grow_face_hair(data: &Data, hair: &HairRequest, rig: &Rig, posing: (Stance, &[Matrix]), follow: Option<&super::face::Setup>, on_gpu: &HashSet<u64>, built: &mut Built) {
    let Some(head) = head_of(rig) else {
        return;
    };
    let [brows, lashes] = groom::face_grooms(&hair.grooms, head);
    for (g, most) in [(brows, 2_500), (lashes, 400)] {
        let Some(g) = g else {
            continue;
        };
        let fine = Growth {
            segments: 40 * most,
            most,
            width: WidthRow::constant(FACE_HAIR_WIDTH),
            styling: hair.curls,
            ..Growth::default()
        };
        match follow {
            Some(setup) => {
                if let Some(groom) = read_groom(data, &g) {
                    grow_following(&g, &groom, &fine, (rig, posing.0, posing.1), setup, on_gpu, built);
                }
            }
            None => {
                grow_layer(data, &g, &fine, rig, posing, on_gpu, built);
            }
        }
    }
}

/// How far a face strand's root looks for the coarser head's surface.
const FACE_HAIR_REACH: f32 = 0.01;
/// A brow's or lash's width, metres (ours).
const FACE_HAIR_WIDTH: f32 = 0.0002;
/// A fur's width, metres: the title's width atlas has rows of a constant
/// 0.5, 0.6 and 1 mm, taken to be whiskers' and fur's (inferred).
const FUR_WIDTH: f32 = 0.0006;

/// A face groom grown to follow the face rig: each strand by the coarser
/// head's skin at its root where that moves, else by its guides' bones;
/// pushed posed as now, and kept (rest strands and bones) for the face's
/// ticks.
fn grow_following(entry: &groom::Entry, groom: &groom::Groom, growth: &Growth, (rig, stance, skins): (&Rig, Stance, &[Matrix]), setup: &super::face::Setup, on_gpu: &HashSet<u64>, built: &mut Built) {
    let rest = groom::strands(groom, growth);
    let source = vg_content::face::SkinSource::of(&setup.coarse.0);
    let coarse_map = vg_content::pose::map_palette(rig, &setup.coarse.1, None, true);
    let groom_map: Vec<Option<usize>> = groom.palette.iter().map(|&h| rig.bone(h)).collect();
    let own = groom::strand_skins(groom, growth);
    let parts: Vec<Vec<(usize, f32)>> = rest
        .iter()
        .enumerate()
        .map(|(k, strand)| {
            let carried = strand.points.first().and_then(|&root| source.shares(root, FACE_HAIR_REACH)).filter(|s| s.iter().any(|&(b, w)| w > 0.0 && setup.coarse.1.get(b).is_some_and(|h| setup.moving.contains(h))));
            match carried {
                Some(shares) => shares.into_iter().filter_map(|(b, w)| Some((coarse_map.get(b).copied().flatten()?, w))).collect(),
                None => own.get(k).into_iter().flatten().filter_map(|&(b, w)| Some((groom_map.get(b).copied().flatten()?, w))).collect(),
            }
        })
        .collect();
    let head = rig.named("SKEL_Head");
    let look = Look {
        family: Family::Hair,
        tint: tint::HAIR,
        strands: true,
        grown: true,
        stack: 1,
        ..Look::default()
    };
    let face = super::face::FaceStrands {
        key: posed_key(0xff00_0000 | entry.item, 0, 0, Some(stance)) | 1 << 23,
        rest,
        parts,
        head,
        look,
    };
    let strands = face.posed(skins);
    let model = facing_ribbons(&strands, look);
    let (low, high) = bounds(&strands);
    let sub = Sub { key: face.key, material: 0, shader: 0, family: Family::Hair, triangles: model.triangles(), low, high };
    if !on_gpu.contains(&face.key) {
        built.gpu.push((face.key, model));
    }
    let placed = Placed { model: u32::MAX, matrix: IDENTITY, role: Role::Part("strands".into()) };
    built.pieces.push(Piece { placed, name: Some(format!("groom (item {}, moves with the face)", entry.item)), subs: vec![sub], skeleton: None, unread: 0, face_parts: Vec::new() });
    built.face_strands.push(face);
}

/// The grooms the archive names for the hair drawable `name` (its stem
/// and a layer word: `groom::named`), as a style.
fn own_style(hair: &HairRequest, name: &str) -> Style {
    let wanted: Vec<(u8, u32)> = groom::named::layer_hashes(name).into_iter().filter_map(|(_, h)| hair.named.get(&h).copied()).collect();
    let grooms = hair.grooms.iter().filter(|g| wanted.contains(&(g.archive, g.item))).copied().collect();
    Style::from_grooms(grooms)
}

/// An animal's fur: the grooms the archive names for each of its fur
/// drawables (`<drawable stem>_head`, `_body`, `_tail`, ...:
/// `groom::named`; the fur drawables are placeholders), skinned by the
/// animal's pose where it has one.
pub fn grow_fur(
    data: &Data,
    hair: &HairRequest,
    drawables: &[String],
    posing: Option<(&Rig, Stance, &[Matrix])>,
    on_gpu: &HashSet<u64>,
    built: &mut Built,
) {
    let fur = Growth {
        segments: 600_000,
        most: 150_000,
        width: WidthRow::constant(FUR_WIDTH),
        roots: Roots::Spread,
        styling: hair.curls,
        ..Growth::default()
    };
    for name in drawables {
        let wanted: Vec<(u8, u32)> = groom::named::layer_hashes(name).into_iter().filter_map(|(_, h)| hair.named.get(&h).copied()).collect();
        for g in hair.grooms.iter().filter(|g| wanted.contains(&(g.archive, g.item))) {
            grow_groom(data, g, &fur, posing, on_gpu, built);
        }
    }
}

/// Styles tried for their coverage of the scalp, and the share of the
/// scalp's points a style must cover to be taken at once.
const COVERAGE_TRIED: usize = 24;
const COVERED: f32 = 0.8;
/// How far from a scalp point a root may be for the point to count as
/// covered (about the spacing of the roots of a dense groom).
const COVER_REACH: f32 = 0.02;

/// The default style: of the styles [`groom::preferred_styles`] ranks
/// first (up to [`COVERAGE_TRIED`]), the first whose grooms' roots cover
/// [`COVERED`] of the scalp, else the one that covers most. Without a
/// scalp, the first preferred. (The preferences alone chose styles
/// whose top left strips of the crown bare.)
fn covering_style(data: &Data, fitting: &[Style], head: f32, wanted: groom::Wanted, scalp: &[[f32; 3]]) -> Option<usize> {
    let preferred = groom::preferred_styles(fitting, head, wanted);
    if scalp.is_empty() {
        return preferred.first().copied();
    }
    let mut best: Option<(f32, usize)> = None;
    for &k in preferred.iter().take(COVERAGE_TRIED) {
        let roots: Vec<[f32; 3]> = fitting[k].grooms.iter().filter_map(|g| read_groom(data, g)).flat_map(|g| guide_roots(&g)).collect();
        let covered = groom::scalp_coverage(&roots, scalp, COVER_REACH);
        if covered >= COVERED {
            return Some(k);
        }
        if best.is_none_or(|(c, _)| covered > c) {
            best = Some((covered, k));
        }
    }
    best.map(|(_, k)| k).or(preferred.first().copied())
}

fn read_groom(data: &Data, entry: &groom::Entry) -> Option<groom::Groom> {
    let archive = data.archives.get(usize::from(entry.archive))?;
    let image = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize).ok()?;
    groom::Groom::read(&image)
}

/// The first point of each of a groom's guides: where its hair grows.
fn guide_roots(groom: &groom::Groom) -> Vec<[f32; 3]> {
    (0..groom.points.len() / groom.points_per_guide.max(1)).filter_map(|k| groom.guide(k).first().map(|p| [p[0], p[1], p[2]])).collect()
}

/// One groom grown and pushed as a piece of ribbons: its item, its
/// strands and whether it curled.
fn grow_layer(data: &Data, entry: &groom::Entry, growth: &Growth, rig: &Rig, (stance, skins): (Stance, &[Matrix]), on_gpu: &HashSet<u64>, built: &mut Built) -> Option<(u32, usize, bool)> {
    grow_groom(data, entry, growth, Some((rig, stance, skins)), on_gpu, built)
}

/// The dense counts: strands a square metre of scalp grows, some 30,000
/// on a head (a tenth of a square metre of scalp in all).
const STRANDS_PER_SQUARE_METRE: f32 = 300_000.0;
/// The fewest strands a layer grows about each of its guides.
const STRANDS_PER_GUIDE: usize = 40;
/// The title's counts where a groom's root holds none (its counts are
/// read, `Groom::strand_counts`): strands tried a square metre of scalp.
/// Its main head groom drew 6,016 strands in a captured frame (the
/// evaluator's feed 56), and the median head groom's scalp is 0.036 m²
/// (of 1,965 grooms that fit a head): some 170,000 a square metre
/// (inferred).
const TITLE_STRANDS_PER_SQUARE_METRE: f32 = 170_000.0;
/// The title's counts: the fewest strands tried about each guide (a tail
/// rooted in its tie's small ring; inferred, the dense counts' rule
/// scaled alike).
const TITLE_STRANDS_PER_GUIDE: usize = 22;
/// The fewest and most strands a layer is given by either count.
const DENSE_LAYER: (f32, f32) = (2_000.0, 120_000.0);
const TITLE_LAYER: (f32, f32) = (200.0, 12_000.0);

/// A layer's strands at `per_area` a square metre of its scalp, or
/// `per_guide` about each guide where that is more (a layer rooted on a
/// small scalp but of many guides: a ponytail's tail, rooted in the tie),
/// within `range`.
fn layer_strands(g: &groom::Groom, per_area: f32, per_guide: usize, range: (f32, f32)) -> f32 {
    let guides = g.points.len() / g.points_per_guide.max(1);
    (g.scalp_area() * per_area)
        .max((guides * per_guide) as f32)
        .clamp(range.0, range.1)
}

/// Each layer's own budget. The title's counts (`dense` off): the whole
/// counts of the groom's two sets of strands as its root holds them, all
/// drawn (a drawn share of 1: the title's at the closest distances; it
/// drew 0.51 to 0.63 of them a metre away, by a rule not read), rooted
/// as it roots them, each its row's width. The dense counts: as many strands as the scalp's area
/// holds at [`STRANDS_PER_SQUARE_METRE`], spread by area, all cut down
/// alike where the style's segments would pass [`STYLE_SEGMENTS`] (shared
/// by the buffers' sizes, a long tail's many points took the budget and
/// left the crown's layer a few strands: a bare patch), each strand
/// thinned by the share of the title's count it draws.
fn layer_budgets<'a>(
    layers: &'a [(groom::Entry, groom::Groom)],
    growth: &Growth,
    dense: bool,
) -> Vec<(&'a (groom::Entry, groom::Groom), Growth)> {
    let points = |g: &groom::Groom| groom::strand_points(g, growth);
    let title: Vec<f32> = layers
        .iter()
        .map(|(_, g)| match g.strand_counts.iter().sum::<u32>() {
            0 => layer_strands(g, TITLE_STRANDS_PER_SQUARE_METRE, TITLE_STRANDS_PER_GUIDE, TITLE_LAYER),
            whole => whole as f32,
        })
        .collect();
    if !dense {
        return layers
            .iter()
            .zip(title)
            .map(|(layer, n)| {
                let most = n as usize;
                (
                    layer,
                    Growth {
                        most,
                        segments: most * points(&layer.1).max(2),
                        roots: Roots::Title,
                        drawn_share: 1.0,
                        ..*growth
                    },
                )
            })
            .collect();
    }
    let strands: Vec<f32> = layers
        .iter()
        .map(|(_, g)| layer_strands(g, STRANDS_PER_SQUARE_METRE, STRANDS_PER_GUIDE, DENSE_LAYER))
        .collect();
    let segments: f32 = layers
        .iter()
        .zip(&strands)
        .map(|((_, g), n)| n * points(g).saturating_sub(1) as f32)
        .sum();
    let scale = (STYLE_SEGMENTS as f32 / segments.max(1.0)).min(1.0);
    layers
        .iter()
        .zip(strands.into_iter().zip(title))
        .map(|(layer, (n, title))| {
            let most = (n * scale).max(1_000.0) as usize;
            let drawn_share = most as f32 / title.max(1.0);
            (
                layer,
                Growth {
                    most,
                    segments: most * points(&layer.1).max(2),
                    roots: Roots::Spread,
                    drawn_share,
                    ..*growth
                },
            )
        })
        .collect()
}

/// A groom grown, skinned by `posing` where there is one (else as
/// stored), and pushed as a piece of ribbons.
fn grow_groom(data: &Data, entry: &groom::Entry, growth: &Growth, posing: Option<(&Rig, Stance, &[Matrix])>, on_gpu: &HashSet<u64>, built: &mut Built) -> Option<(u32, usize, bool)> {
    let groom = read_groom(data, entry)?;
    grow_read(data, entry, groom, (growth, None), posing, on_gpu, built)
}

/// The title's strand levels of detail (the evaluator's feed 56, section
/// 4): each coarser stored image of a groom holds this share of the
/// finest's guides, and the strands tried are cut alike and drawn wider
/// by it (the drawn share, `user_data[11]`), so a head keeps its cover.
const LEVEL_SHARES: [f32; 1 + groom::MOST_COARSER] = [1.0, 0.61, 0.39, 0.23];
/// How far from the eye each level is drawn, metres: the title picks the
/// level on the CPU side and the distances are not found (inferred: a
/// level each time the distance doubles past 1.5 m, where a head's
/// strands are already narrower than a pixel at this viewer's angle).
/// Stored over the view's distance scale, which `view3d` multiplies a
/// model's level distances by.
const LEVEL_DISTANCES: [f32; 1 + groom::MOST_COARSER] =
    [1.5 / vg_content::scene::DISTANCE_SCALE, 3.0 / vg_content::scene::DISTANCE_SCALE, 6.0 / vg_content::scene::DISTANCE_SCALE, f32::MAX];

/// [`grow_groom`] for a groom already read: its finest level grown (its
/// strands counted), and where the model is not on the GPU yet its
/// coarser levels too ([`LEVEL_SHARES`]), one model of a part a level.
/// `rows`: its style's rows texture, where the library names them
/// ([`rows_texture`]).
fn grow_read(data: &Data, entry: &groom::Entry, groom: groom::Groom, (growth, rows): (&Growth, Option<u64>), posing: Option<(&Rig, Stance, &[Matrix])>, on_gpu: &HashSet<u64>, built: &mut Built) -> Option<(u32, usize, bool)> {
    let strands = grow_level(&groom, growth, posing);
    let curled = growth.styling && !groom.curls.is_empty();
    // Curled or not, in its rows or not, the same groom is another model.
    let key = posed_key(
        0xff00_0000 | entry.item,
        usize::from(curled),
        usize::from(rows.is_some()),
        posing.map(|p| p.1),
    );
    let look = Look {
        family: Family::Hair,
        tint: tint::HAIR,
        strands: true,
        grown: true,
        stack: 1,
        packed: rows,
        ..Look::default()
    };
    let finest = facing_ribbons(&strands, look);
    let (low, high) = bounds(&strands);
    let sub = Sub { key, material: 0, shader: 0, family: Family::Hair, triangles: finest.triangles(), low, high };
    if !on_gpu.contains(&key) {
        let mut levels = vec![finest];
        for (k, &item) in entry.coarser_items.iter().take(usize::from(entry.coarser)).enumerate() {
            let Some(coarse) = read_groom(data, &groom::Entry { item, ..*entry }) else {
                break;
            };
            let share = LEVEL_SHARES[k + 1];
            let thinned = Growth { most: ((growth.most as f32 * share) as usize).max(1), segments: (growth.segments as f32 * share) as usize, drawn_share: growth.drawn_share * share, ..*growth };
            levels.push(facing_ribbons(&grow_level(&coarse, &thinned, posing), look));
        }
        built.gpu.push((key, with_levels(levels)));
    }
    let placed = Placed { model: u32::MAX, matrix: IDENTITY, role: Role::Part("strands".into()) };
    built.pieces.push(Piece { placed, name: Some(format!("groom (item {})", entry.item)), subs: vec![sub], skeleton: None, unread: 0, face_parts: Vec::new() });
    Some((entry.item, strands.len(), curled))
}

/// A groom's strands grown and skinned by `posing` where there is one.
fn grow_level(groom: &groom::Groom, growth: &Growth, posing: Option<(&Rig, Stance, &[Matrix])>) -> Vec<groom::Strand> {
    let mut strands = groom::strands(groom, growth);
    if let Some((rig, _, skins)) = posing {
        skin_strands(groom, growth, rig, skins, &mut strands);
    }
    strands
}

/// The ribbons of each level of detail as one model, the finest first,
/// each level its own part drawn out to its distance
/// ([`LEVEL_DISTANCES`]).
fn with_levels(levels: Vec<CpuModel>) -> CpuModel {
    let mut out = CpuModel { vertices: Vec::new(), indices: Vec::new(), parts: Vec::new(), stride: VERTEX, level_distances: LEVEL_DISTANCES[..levels.len()].to_vec() };
    for (level, model) in levels.into_iter().enumerate() {
        let base = (out.vertices.len() / VERTEX) as u32;
        let first = out.indices.len() as u32;
        out.indices.extend(model.indices.iter().map(|i| i + base));
        out.vertices.extend(model.vertices);
        out.parts.extend(model.parts.into_iter().map(|part| GpuPart { first: part.first + first, level: level as u8, ..part }));
    }
    out
}

/// Moves each strand by the blend of its guides' bones' moves; a strand
/// none of whose bones the rig has (a groom without a skin) moves with
/// the head.
fn skin_strands(groom: &groom::Groom, growth: &Growth, rig: &Rig, skins: &[Matrix], strands: &mut [groom::Strand]) {
    let palette: Vec<Option<usize>> = groom.palette.iter().map(|&h| rig.bone(h)).collect();
    let head = rig.named("SKEL_Head").and_then(|h| skins.get(h)).copied().unwrap_or(IDENTITY);
    let strand_skins = groom::strand_skins(groom, growth);
    for (k, strand) in strands.iter_mut().enumerate() {
        let parts: Vec<(usize, f32)> = strand_skins.get(k).into_iter().flatten().filter_map(|&(b, w)| Some((palette.get(b).copied().flatten()?, w))).collect();
        let m = vg_content::pose::weighted(skins, &parts).unwrap_or(head);
        for point in &mut strand.points {
            *point = vg_content::assembly::apply(&m, *point);
        }
    }
}

/// The box about the strands' points (a ribbon reaches half its width
/// past them).
pub(super) fn bounds(strands: &[groom::Strand]) -> ([f32; 3], [f32; 3]) {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in strands.iter().flat_map(|s| &s.points) {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    (low, high)
}

/// The strand numbers the ribbons carry before they repeat.
const STRAND_NUMBERS: usize = 4096;

/// The strands as ribbons the vertex program turns to the camera, as the
/// title's strand drawing program (`VS_HairStrandGeometry`) does: two
/// vertices per strand point, both on the strand, in the scene's vertex
/// layout ([`VERTEX`] floats, the first twelve) read so (`gpu/scene.wgsl`,
/// `facing_strand`):
///
/// * position: the strand point;
/// * normal: the strand's direction there (unit, root to tip);
/// * uv: across the ribbon (one strand's seventh of the card pattern,
///   which strand by its number, [`STRAND_NUMBERS`] of them: the pixel
///   program turns each strand's samples by it) and v from root (0) to
///   tip (1);
/// * uv2: x the signed half width (metres, - one side, + the other), y
///   the strand's width there (metres, as grown: its row's over the
///   share drawn);
/// * shade: x -1 (the mark of a facing ribbon), y 1 (open);
/// * no tangent, a white colour stream, and the second colour stream's
///   red byte the strand's type (its band of the rows, 0 to 3).
///
/// The vertex program moves each vertex its half width across the strand,
/// square to the strand and to the line to the eye (to the sun in a
/// shadow pass), at least half the pixel's footprint there, and takes the
/// ribbon's normal toward the eye; the pixel program covers the share of
/// the drawn width the strand's own is (`families/hair.wgsl`,
/// `strand_coverage`).
pub(super) fn facing_ribbons(strands: &[groom::Strand], look: Look) -> CpuModel {
    const STRIDE: usize = VERTEX;
    let white = f32::from_bits(u32::MAX);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (n, groom::Strand { points, widths, along, band }) in strands.iter().enumerate() {
        let band = f32::from_bits(*band as u32 & 3);
        let count = points.len();
        if count < 2 {
            continue;
        }
        let base = (vertices.len() / STRIDE) as u32;
        let column = (n % STRAND_NUMBERS) as f32;
        for k in 0..count {
            let d: [f32; 3] = std::array::from_fn(|a| points[(k + 1).min(count - 1)][a] - points[k.saturating_sub(1)][a]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
            let tangent = d.map(|c| c / l);
            // Where the point reads its rows: the colour and property rows
            // are read along this in the window, as the widths were.
            let v = along[k];
            let width = widths[k];
            for side in [0.0f32, 1.0] {
                let p = points[k];
                vertices.extend_from_slice(&[
                    p[0],
                    p[1],
                    p[2],
                    tangent[0],
                    tangent[1],
                    tangent[2],
                    (column + side) / 7.0,
                    v,
                    (side * 2.0 - 1.0) * 0.5 * width,
                    width,
                    -1.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    white,
                    band,
                    0.0,
                    0.0,
                    0.0,
                ]);
            }
        }
        for k in 0..count as u32 - 1 {
            let (a, b) = (base + 2 * k, base + 2 * k + 1);
            indices.extend_from_slice(&[a, b, a + 2, a + 2, b, b + 2]);
        }
    }
    let centre = {
        let (low, high) = bounds(strands);
        std::array::from_fn(|a| (low[a] + high[a]) * 0.5)
    };
    let part = GpuPart { first: 0, count: indices.len() as u32, look, centre, level: 0 };
    CpuModel { vertices, indices, parts: vec![part], stride: STRIDE, level_distances: Vec::new() }
}

impl Assembled {
    /// The style grown as strands (one of those that fit the head; the
    /// title's choice is in variation data that is not plain), its layers
    /// each with a switch, and whether the curls are applied.
    pub(super) fn strands_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            kit::label(ui, "Strands");
            let note = match &self.strands {
                Some(g) => format!("{} styles fit; {} strands", self.head_styles.len(), g.layers.iter().map(|l| l.1).sum::<usize>()),
                None if self.head_styles.is_empty() => "no style fits this head".to_owned(),
                None => format!("{} styles fit", self.head_styles.len()),
            };
            ui.label(egui::RichText::new(note).color(theme::palette().dim).size(11.5));
        });
        let count = self.head_styles.len().max(1);
        let mut shown = match self.style {
            StyleChoice::None => None,
            StyleChoice::Pick(k) => Some(k),
            StyleChoice::Default => self.strands.as_ref().map(|g| g.style).or(Some(0)),
        };
        let firsts: Vec<(u32, usize, bool)> = self.head_styles.iter().map(|s| (s.grooms[0].item, s.grooms.len(), s.curled())).collect();
        let label = |k: usize| {
            firsts.get(k).map_or_else(|| "style".to_owned(), |(item, n, curled)| format!("style {} ({n} layers{}, item {item})", k + 1, if *curled { ", curls" } else { "" }))
        };
        if Self::stepper(ui, "assembled-style", &mut shown, count, true, label) {
            self.style = shown.map_or(StyleChoice::None, StyleChoice::Pick);
            self.hidden_layers.clear();
            self.stale = true;
        }
        if kit::toggle(ui, &mut self.curls, "", "Curls", "The groom's curls and turns as the title's styling pass applies them (off: each strand the blend of its guides alone)") {
            self.stale = true;
        }
        if kit::toggle(
            ui,
            &mut self.dense_strands,
            "",
            "Dense",
            "Some 30,000 strands a head spread by area, each thinned by the share of the title's count drawn (off: the title's counts, some 6,000, rooted as its program roots them)",
        ) {
            self.stale = true;
        }
        self.layer_switches(ui);
    }

    /// A switch per layer of the style shown.
    fn layer_switches(&mut self, ui: &mut egui::Ui) {
        let Some(style) = self.strands.as_ref().and_then(|g| self.head_styles.get(g.style)).cloned() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            for (n, g) in style.grooms.iter().enumerate() {
                let mut on = !self.hidden_layers.contains(&g.item);
                let tip = format!("Layer {} of the style: groom at item {}, its box {:.2?} to {:.2?}", n + 1, g.item, g.low, g.high);
                if kit::toggle(ui, &mut on, "", &format!("{}", n + 1), &tip) {
                    if on {
                        self.hidden_layers.remove(&g.item);
                    } else {
                        self.hidden_layers.insert(g.item);
                    }
                    self.stale = true;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outfits_colour_set_colours_only_its_own_hair() {
        let own = "someone_hairshort_000.#dr";
        let worn = (0x1234_5678, vec![vg_content::wardrobe::asset_key("someone_hairshort_000")]);
        assert_eq!(worn_colour_of(Some(&worn), own), Some(0x1234_5678));
        assert_eq!(worn_colour_of(Some(&worn), "someone_hairlong_001.#dr"), None, "another style in the hair slot");
        assert_eq!(worn_colour_of(None, own), None);
    }
}
