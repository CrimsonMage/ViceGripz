//! Meshes out of a memory image's buffers, found by structure.
//!
//! The title draws with mesh shaders, and a mesh is two buffers of 32-bit
//! words that describe themselves.
//!
//! The **vertex block** starts with 24 words: one per attribute for the
//! first 23 (bits 0-7 a tag, `stride / 4 << 5 | type`; bits 8-31 where the
//! attribute's stream starts, in units of two bytes; 0 for an attribute
//! the mesh lacks), then a word; three floats (the corner of the mesh's
//! box), a word that says which axes the stored triple is, three floats
//! (the size of one step along each), a float. The first attribute is the
//! position, 8 bytes a vertex read as one number `q`: `a` = bits 8-31,
//! `b` = bits 32-47 above bits 0-7, `c` = bits 48-63, each in steps from
//! the corner; the axis word 0 stores (z, y, x), 1 (z, x, y), 2 (x, y, z):
//! the 16-bit field is the axis the word names. (Settled by the box the
//! drawable itself states, and by the stored normals against the faces.)
//! The streams lie one after the other, so the vertex count is the
//! position stream's length over 8, and no stream may have room for
//! fewer vertices. A block whose position tag says three floats has no
//! box and no steps: its streams start behind the table's 24 words.
//!
//! The **meshlet group** is: u32 meshlet count (bit 31 set; the low 17
//! bits the count, flags in between not read), u32 triangle count, u32
//! reference count; per meshlet 16 bytes (u32: bits 0-6 vertices - 1,
//! bits 7-13 triangles - 1, bits 14 and 15 the 17th bits of the next two;
//! u16 first reference; u16 first triangle; two words not read); per
//! triangle a u32 (three 7-bit indices local to its meshlet, then the
//! meshlet's number in bits 21-31); then u16 references into the vertex
//! block. The title's mesh programs read it so, a meshlet a workgroup
//! (`MS_VS_Transform*`).
//!
//! A group goes with the vertex block it indexes whole: the one whose
//! vertex count is the group's largest reference plus one.

use crate::image::{Buffer, Image};
use crate::pixels;

const SLOTS: usize = 24;
const HEADER: usize = (SLOTS + 8) * 4;
/// What a short texture coordinate of one is worth where a block does
/// not say.
const DEFAULT_UV_SCALE: f32 = 32767.0 / 8192.0;
/// The format code of a position stream, 8 bytes a vertex.
pub const POSITION: u8 = 0x42;
#[cfg(test)]
const POSITION_BYTES: usize = 8;

/// The vertices of one buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct Cloud {
    pub points: Vec<[f32; 3]>,
    /// The tags of the buffer's attributes, the position first.
    pub formats: Vec<u8>,
}

/// A vertex block with the triangles of its meshlet group.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    /// Indices into `points`.
    pub triangles: Vec<[u32; 3]>,
    /// A normal per point: the block's own where it has them in a form
    /// that is read, else the mean of the faces about the point.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates per point (v growing downward); empty if the
    /// block has none that are read.
    pub uvs: Vec<[f32; 2]>,
    /// The second set of texture coordinates (a terrain's covers its
    /// tile once); empty if the block has none.
    pub uvs2: Vec<[f32; 2]>,
    /// Whether `normals` are the block's own.
    pub stored_normals: bool,
    /// The block's own tangent per point (x, y, z and the bitangent's
    /// sign, `unpack_frame`); empty if it packs none.
    pub tangents: Vec<[f32; 4]>,
    /// The second set of coordinates' own tangent per point
    /// ([`slot::TANGENT2`], [`unpack_second_tangent`]), which the
    /// four-layer and two-layer programs light a second-set layer's
    /// normal map in; empty if the block packs none.
    pub tangents2: Vec<[f32; 4]>,
    /// The first colour stream per point (red reads as the natural
    /// ambient occlusion: 255 open, lower in corners and under eaves);
    /// empty if the block has none.
    pub colours: Vec<[u8; 4]>,
    /// The second colour stream per point, which layered materials have
    /// (red: how much of the second layer shows); empty if none.
    pub blend: Vec<[u8; 4]>,
    /// The third colour stream per point ([`slot::COLOUR3`]); empty if
    /// none. An interior's windows keep their room's codes there
    /// (`look::room`).
    pub colours3: Vec<[u8; 4]>,
    /// The texture coordinates of [`slot::UV_EXTRA`] and of the slot
    /// after it per point (x and y of each), where the block has both;
    /// empty otherwise. An interior's windows keep the place on their
    /// room's front and the room's size there (`look::room`).
    pub uvs_extra: Vec<[f32; 4]>,
    /// The skin per point: up to eight bones (numbers into the part's
    /// palette, `model::palette`) and their weights out of 255 that add
    /// up to 255; empty for a mesh that is not skinned.
    pub skin: Vec<Influences>,
    /// Per point the skeleton bone it rides on rigidly
    /// ([`Block::rigid_bones`]); empty for a mesh without them.
    pub bones: Vec<u16>,
}

/// A point's bones and weights: the bones' numbers in the first eight,
/// their weights (out of 255) in the last eight.
pub type Influences = [u16; 16];

impl Mesh {
    /// The mesh of a vertex block and the triangles that index it.
    pub fn new(block: &Block, triangles: Vec<[u32; 3]>) -> Mesh {
        let points = block.points();
        let frames = block.frames();
        let stored = block.normals();
        let stored_normals = stored.is_some();
        let normals = stored.unwrap_or_else(|| face_normals(&points, &triangles));
        Mesh {
            tangents: frames.map(|f| f.into_iter().map(|t| t.1).collect()).unwrap_or_default(),
            tangents2: block.second_tangents().unwrap_or_default(),
            uvs: block.uvs(0).unwrap_or_default(),
            uvs2: block.uvs(1).unwrap_or_default(),
            colours: block.colours().unwrap_or_default(),
            blend: block.colours_in(slot::COLOUR2).unwrap_or_default(),
            colours3: block.colours_in(slot::COLOUR3).unwrap_or_default(),
            uvs_extra: extra_uvs(block),
            skin: block.skin().unwrap_or_default(),
            bones: Vec::new(),
            points,
            triangles,
            normals,
            stored_normals,
        }
    }

    /// A mesh of points and triangles alone, its normals from the faces.
    pub fn plain(points: Vec<[f32; 3]>, triangles: Vec<[u32; 3]>) -> Mesh {
        let normals = face_normals(&points, &triangles);
        Mesh {
            points,
            triangles,
            normals,
            ..Mesh::default()
        }
    }

    /// The lowest and highest corner of the points' box.
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for p in &self.points {
            for a in 0..3 {
                low[a] = low[a].min(p[a]);
                high[a] = high[a].max(p[a]);
            }
        }
        (low, high)
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length > 1e-20 {
        [v[0] / length, v[1] / length, v[2] / length]
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// A normal per point from the faces about it, each weighted by its
/// area; a triangle's corners counter-clockwise seen from outside.
pub fn face_normals(points: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut sums = vec![[0f32; 3]; points.len()];
    for t in triangles {
        let corner = |i: usize| points.get(t[i] as usize).copied();
        let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else {
            continue;
        };
        let n = cross(sub(b, a), sub(c, a));
        for &i in t {
            for axis in 0..3 {
                sums[i as usize][axis] += n[axis];
            }
        }
    }
    sums.into_iter().map(unit).collect()
}

/// How the stored normals of a mesh agree with its faces: per triangle
/// with an area, the mean of its corners' stored normals against the
/// face's own normal. Counted: triangles, those within 90 degrees, those
/// within 30.
pub fn normal_agreement(mesh: &Mesh) -> [u64; 3] {
    let mut out = [0u64; 3];
    for t in &mesh.triangles {
        let p = |i: usize| mesh.points[t[i] as usize];
        let face = cross(sub(p(1), p(0)), sub(p(2), p(0)));
        let area = (face[0] * face[0] + face[1] * face[1] + face[2] * face[2]).sqrt();
        if area < 1e-12 {
            continue;
        }
        let mut mean = [0f32; 3];
        for &i in t {
            for axis in 0..3 {
                mean[axis] += mesh.normals[i as usize][axis];
            }
        }
        let mean = unit(mean);
        let cos = (face[0] * mean[0] + face[1] * mean[1] + face[2] * mean[2]) / area;
        out[0] += 1;
        out[1] += u64::from(cos > 0.0);
        out[2] += u64::from(cos > 0.866);
    }
    out
}

/// Why a buffer is not read as vertices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refusal {
    /// Too short for the table.
    Short,
    /// The first attribute is not a position stream.
    NoPosition,
    /// Streams that do not start behind the table, in order, inside the
    /// buffer.
    Streams,
    /// A box corner or step that is not a sane number.
    Box,
    /// A stream that is not its stride times the vertex count.
    Uneven,
    /// An axis word that is not 0, 1 or 2.
    Axes,
}

fn word(bytes: &[u8], index: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| bytes[index * 4 + i]))
}

/// The slots of the attribute table this reader knows.
pub mod slot {
    pub const POSITION: usize = 0;
    pub const COLOUR: usize = 1;
    pub const NORMAL: usize = 2;
    /// The first set of texture coordinates; the second follows it.
    pub const UV: usize = 3;
    /// The second set of coordinates' tangent frame (the four-layer and
    /// two-layer ground have it).
    pub const TANGENT2: usize = 11;
    /// A second colour stream (layered materials have it).
    pub const COLOUR2: usize = 12;
    /// A third colour stream (an interior's windows have it).
    pub const COLOUR3: usize = 13;
    /// Two more sets of texture coordinates, this slot and the next (an
    /// interior's windows have them).
    pub const UV_EXTRA: usize = 14;
    /// The skin's weights: four bytes per point out of 255, four more in
    /// the slot after (eight bones in all, the weights adding up to 255).
    pub const WEIGHTS: usize = 6;
    /// The skin's bones: four numbers into the part's palette, four
    /// more in the slot after.
    pub const BONES: usize = 8;
}

/// Tags of streams this reader decodes.
pub mod tag {
    /// 8 bytes: a packed position, or two floats of texture coordinates.
    pub const WIDE: u8 = 0x42;
    /// 12 bytes: three floats (a position or a normal as it is).
    pub const FLOATS: u8 = 0x63;
    /// 4 bytes: red, green, blue, alpha.
    pub const COLOUR: u8 = 0x26;
    /// 4 bytes: a normal as two 10-bit numbers on an octahedron (bits
    /// 0-9 and 10-19); the upper 12 bits (the tangent's frame) not read.
    pub const NORMAL: u8 = 0x21;
    /// 4 bytes: a tangent as three 10-bit numbers and a 2-bit sign
    /// ([`unpack_second_tangent`](super::unpack_second_tangent)).
    pub const TANGENT: u8 = 0x27;
    /// 4 bytes: texture coordinates as two signed 16-bit numbers, 8192
    /// to one.
    pub const SHORT_UV: u8 = 0x28;
    /// 4 bytes: four small whole numbers (a skin's bones).
    pub const BYTES: u8 = 0x25;
    /// 16 bytes: four 32-bit whole numbers (a skin's bones, the low 12
    /// bits of each).
    pub const WORDS: u8 = 0x8c;
}

/// A vertex block with its table read: where each stream lies.
#[derive(Debug, Clone)]
pub struct Block<'a> {
    bytes: &'a [u8],
    /// (start, tag) per slot; tag 0 for an attribute the mesh lacks.
    streams: [(usize, u8); SLOTS - 1],
    count: usize,
    corner: [f32; 3],
    step: [f32; 3],
    /// Which stored number is x, y and z.
    order: [usize; 3],
    /// What a short texture coordinate of one is worth.
    uv_scale: f32,
}

/// A unit vector from two numbers in -1..1 on an octahedron.
pub fn octahedral(x: f32, y: f32) -> [f32; 3] {
    let z = 1.0 - x.abs() - y.abs();
    // Below the middle the square's corners fold over.
    let fold = (-z).max(0.0);
    let (x, y) = (x - fold.copysign(x), y - fold.copysign(y));
    let length = (x * x + y * y + z * z).sqrt().max(1e-12);
    [x / length, y / length, z / length]
}

/// A normal and its tangent frame from the 32-bit word the title packs
/// them in (tag [`tag::NORMAL`]), as its mesh programs unpack it. Two
/// forms, told apart by bit 31:
///
/// * **set**: the normal as two 10-bit numbers on an octahedron (bits
///   0-9, 10-19) and the tangent as a turn about the normal (bits 20-29,
///   -pi to pi in 1,023 steps) away from a frame the normal alone gives;
/// * **clear**: the normal as two 8-bit numbers on an octahedron (bits
///   0-7, 8-15) and the tangent as two 7-bit numbers on another (bits
///   16-22, 23-29).
///
/// Bit 30 is the sign of the bitangent (set: -1), the tangent's fourth
/// number. A normal that comes out shorter than about a third is taken
/// as straight up, as the programs do.
pub fn unpack_frame(word: u32) -> ([f32; 3], [f32; 4]) {
    let field = |shift: u32, bits: u32| (word >> shift & ((1 << bits) - 1)) as f32 * 2.0 / ((1 << bits) - 1) as f32 - 1.0;
    let sign = if word >> 30 & 1 == 1 { -1.0 } else { 1.0 };
    let (normal, tangent) = if word >> 31 == 1 {
        let n = octahedral(field(0, 10), field(10, 10));
        let angle = (word >> 20 & 0x3ff) as f32 * std::f32::consts::TAU / 1023.0 - std::f32::consts::PI;
        (n, turned_tangent(n, angle))
    } else {
        (octahedral(field(0, 8), field(8, 8)), octahedral(field(16, 7), field(23, 7)))
    };
    let normal = if normal.iter().map(|c| c * c).sum::<f32>() < 0.1 { [0.0, 0.0, 1.0] } else { normal };
    (normal, [tangent[0], tangent[1], tangent[2], sign])
}

/// A second tangent frame's word (slot 11, tag 0x27; read in the
/// four-layer mesh programs, the evaluator's ground-uv note 1): x, y and
/// z as 10-bit numbers from the low bits up (0 to 1,023 for -1 to 1),
/// made unit, and the bitangent's sign in the top two bits (0 to 3 for
/// -1 to 1). Read so the tangents are of unit length and lie in the
/// surface, and the signs follow the second set's handedness (measured).
pub fn unpack_second_tangent(word: u32) -> [f32; 4] {
    let field = |shift: u32| (word >> shift & 1023) as f32 * 2.0 / 1023.0 - 1.0;
    let [x, y, z] = [field(0), field(10), field(20)];
    let length = (x * x + y * y + z * z).sqrt().max(1e-9);
    let sign = if word >> 30 >= 2 { 1.0 } else { -1.0 };
    [x / length, y / length, z / length, sign]
}

/// The tangent `angle` radians about the unit normal `n` from the frame
/// the normal alone fixes (the branchless frame of Duff and others: the
/// sign of z picks the half): `b2 sin - b1 cos`.
fn turned_tangent(n: [f32; 3], angle: f32) -> [f32; 3] {
    let s = if n[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n[2]);
    let b = n[0] * n[1] * a;
    let b1 = [1.0 + s * n[0] * n[0] * a, s * b, -s * n[0]];
    let b2 = [b, s + n[1] * n[1] * a, -n[1]];
    let (sin, cos) = angle.sin_cos();
    std::array::from_fn(|i| b2[i] * sin - b1[i] * cos)
}

impl<'a> Block<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Block<'a>, Refusal> {
        if bytes.len() < HEADER {
            return Err(Refusal::Short);
        }
        let position = word(bytes, 0) as u8;
        if position != POSITION && position != tag::FLOATS {
            return Err(Refusal::NoPosition);
        }
        let slots: [(usize, u8); SLOTS - 1] = std::array::from_fn(|slot| {
            let w = word(bytes, slot);
            ((w >> 8) as usize * 2, w as u8)
        });
        // (start, tag) of each stream, in the order they lie.
        let mut streams: Vec<(usize, u8)> = slots.iter().copied().filter(|s| s.1 != 0).collect();
        let position_start = slots[0].0;
        streams.sort_unstable();
        // Two slots may name one stream.
        streams.dedup();
        // The box and the steps are only there for packed positions.
        let header = if position == POSITION { HEADER } else { SLOTS * 4 };
        let ordered = streams[0].0 == position_start
            && position_start >= header
            && streams.windows(2).all(|w| w[0].0 < w[1].0)
            && streams.last().is_some_and(|s| s.0 < bytes.len());
        if !ordered {
            return Err(Refusal::Streams);
        }
        let float = |index: usize| f32::from_bits(word(bytes, index));
        let corner = [float(SLOTS), float(SLOTS + 1), float(SLOTS + 2)];
        let step = [float(SLOTS + 4), float(SLOTS + 5), float(SLOTS + 6)];
        let sane = corner.iter().all(|c| c.is_finite() && c.abs() < 1e6)
            && step.iter().all(|s| *s > 0.0 && *s < 1.0);
        if position == POSITION && !sane {
            return Err(Refusal::Box);
        }
        // A tag's bits 5-7 are the stride in words. The streams lie one
        // after the other, each a whole number of vertices; some blocks
        // have bytes between two streams that the table does not list
        // (a byte per vertex), so the count is what every stream has
        // room for.
        let stride = |tag: u8| usize::from(tag >> 5) * 4;
        if streams.iter().any(|s| stride(s.1) == 0) {
            return Err(Refusal::Uneven);
        }
        let room = |i: usize| {
            let end = streams.get(i + 1).map_or(bytes.len(), |s| s.0);
            (end - streams[i].0) / stride(streams[i].1)
        };
        let count = (0..streams.len()).map(room).min().unwrap_or(0);
        if count < 3 {
            return Err(Refusal::Uneven);
        }
        let order: [usize; 3] = match (position, word(bytes, SLOTS + 3)) {
            (tag::FLOATS, _) => [0, 1, 2],
            (_, 0) => [2, 1, 0],
            (_, 1) => [1, 2, 0],
            (_, 2) => [0, 1, 2],
            _ => return Err(Refusal::Axes),
        };
        // The header's last word scales short texture coordinates; a block
        // of float positions has no such word (32,767 / 8,192 then, the
        // scale most blocks state).
        let stated = float(SLOTS + 7);
        let uv_scale = if position == POSITION && stated.is_finite() && stated > 0.0 && stated < 1e4 { stated } else { DEFAULT_UV_SCALE };
        Ok(Block {
            bytes,
            streams: slots,
            count,
            corner,
            step,
            order,
            uv_scale,
        })
    }

    /// Vertices.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The tag of the stream in `slot`; 0 if the mesh has none.
    pub fn tag(&self, slot: usize) -> u8 {
        self.streams.get(slot).map_or(0, |s| s.1)
    }

    /// The tags of the block's streams in the order they lie, the
    /// position first.
    pub fn tags(&self) -> Vec<u8> {
        let mut streams: Vec<(usize, u8)> =
            self.streams.iter().copied().filter(|s| s.1 != 0).collect();
        streams.sort_unstable();
        streams.iter().map(|s| s.1).collect()
    }

    /// The elements of the stream in `slot`, `N` bytes each, if its tag
    /// is `tag`.
    fn stream<const N: usize>(
        &self,
        slot: usize,
        tag: u8,
    ) -> Option<impl Iterator<Item = [u8; N]> + 'a> {
        let (start, found) = *self.streams.get(slot)?;
        if found != tag || usize::from(tag >> 5) * 4 != N {
            return None;
        }
        let bytes = self.bytes.get(start..start + N * self.count)?;
        Some(
            bytes
                .chunks_exact(N)
                .map(|v| std::array::from_fn(|i| v[i])),
        )
    }

    /// The bytes of the stream in `slot` as stored (its elements' size
    /// is its tag's top three bits times four), for streams not decoded
    /// here (a head's slot 17).
    pub fn slot_bytes(&self, slot: usize) -> Option<&'a [u8]> {
        let (start, tag) = *self.streams.get(slot)?;
        let size = usize::from(tag >> 5) * 4;
        self.bytes.get(start..start + size * self.count)
    }

    pub fn points(&self) -> Vec<[f32; 3]> {
        if let Some(floats) = self.stream::<12>(slot::POSITION, tag::FLOATS) {
            return floats.map(|v| floats3(&v)).collect();
        }
        let Some(packed) = self.stream::<8>(slot::POSITION, POSITION) else {
            return Vec::new();
        };
        packed
            .map(|v| {
                let q = u64::from_le_bytes(v);
                let stored = [
                    q >> 8 & 0xff_ffff,
                    (q >> 32 & 0xffff) << 8 | q & 0xff,
                    q >> 48,
                ];
                std::array::from_fn(|axis| {
                    let n = self.order[axis];
                    self.corner[n] + stored[n] as f32 * self.step[n]
                })
            })
            .collect()
    }

    /// The normals, if the block has them in a form that is read.
    pub fn normals(&self) -> Option<Vec<[f32; 3]>> {
        // Float normals are often not of unit length (132,115 of 143
        // meshes' points, as another reader counted): made unit here, as
        // every normal is before it is lit.
        if let Some(floats) = self.stream::<12>(slot::NORMAL, tag::FLOATS) {
            return Some(floats.map(|v| unit(floats3(&v))).collect());
        }
        Some(self.frames()?.into_iter().map(|f| f.0).collect())
    }

    /// The normals with their tangents (the bitangent's sign fourth),
    /// where the block packs them in one word ([`unpack_frame`]).
    pub fn frames(&self) -> Option<Vec<([f32; 3], [f32; 4])>> {
        let packed = self.stream::<4>(slot::NORMAL, tag::NORMAL)?;
        Some(packed.map(|v| unpack_frame(u32::from_le_bytes(v))).collect())
    }

    /// The second set of coordinates' tangents, where the block has them
    /// ([`unpack_second_tangent`]).
    pub fn second_tangents(&self) -> Option<Vec<[f32; 4]>> {
        let packed = self.stream::<4>(slot::TANGENT2, tag::TANGENT)?;
        Some(packed.map(|v| unpack_second_tangent(u32::from_le_bytes(v))).collect())
    }

    /// Texture coordinates of set `set` (0 or 1), v growing downward.
    /// Short ones are signed 16-bit numbers of the range -1..1 (-32,768
    /// is -1) times the block's scale ([`Block::uv_scale`]), as the mesh
    /// programs read them.
    pub fn uvs(&self, set: usize) -> Option<Vec<[f32; 2]>> {
        self.uvs_in(slot::UV + set)
    }

    /// Texture coordinates in `slot`, read as [`Block::uvs`] reads them.
    pub fn uvs_in(&self, slot: usize) -> Option<Vec<[f32; 2]>> {
        if let Some(floats) = self.stream::<8>(slot, tag::WIDE) {
            let f = |v: &[u8; 8], at: usize| f32::from_le_bytes([v[at], v[at + 1], v[at + 2], v[at + 3]]);
            return Some(floats.map(|v| [f(&v, 0), f(&v, 4)]).collect());
        }
        let short = self.stream::<4>(slot, tag::SHORT_UV)?;
        let scale = self.uv_scale;
        let part = |a: u8, b: u8| (f32::from(i16::from_le_bytes([a, b])) / 32767.0).max(-1.0) * scale;
        Some(short.map(|v| [part(v[0], v[1]), part(v[2], v[3])]).collect())
    }

    /// What a short texture coordinate of one (32,767) is worth: the
    /// header's last word for a block of packed positions, else 4.
    pub fn uv_scale(&self) -> f32 {
        self.uv_scale
    }

    /// The vertex colours (red, green, blue, alpha).
    pub fn colours(&self) -> Option<Vec<[u8; 4]>> {
        self.colours_in(slot::COLOUR)
    }

    /// Per point the skeleton bone it rides on rigidly, as the title's
    /// rigid mesh programs (`MSR_VS_TransformSkinD_NoDeform` and its
    /// kin, which draw a vehicle's body) read it. The bones' slot
    /// ([`slot::BONES`]) then has no tag (no stride): it says where an
    /// array of a bone per point starts, and `head` (the first word of
    /// the mesh's meshlet group) how to read it: with bits 29 and 30
    /// set, every point on the bone in bits 17-28; else a point's bone at
    /// `start + (point << s)`, `s` bits 17-21, two bytes if bits 17-28
    /// are not all clear, else one. The number is the skeleton's bone
    /// (the title adds a per-draw base and looks it up in a per-draw mask
    /// of the bones posed). `None` for a block whose bones are a skin's,
    /// or that has none.
    pub fn rigid_bones(&self, head: u32) -> Option<Vec<u16>> {
        let (start, found) = *self.streams.get(slot::BONES)?;
        if found != 0 || start < HEADER {
            return None;
        }
        let field = head >> 17 & 0xfff;
        if head & 0x6000_0000 == 0x6000_0000 {
            return Some(vec![field as u16; self.count]);
        }
        let shift = (head >> 17 & 31) as usize;
        let read = |point: usize| -> Option<u16> {
            let at = start.checked_add(point.checked_shl(shift as u32)?)?;
            if field != 0 {
                Some(u16::from_le_bytes([*self.bytes.get(at)?, *self.bytes.get(at + 1)?]))
            } else {
                self.bytes.get(at).map(|&b| u16::from(b))
            }
        };
        (0..self.count).map(read).collect()
    }

    /// The skin per point: the bones of [`slot::BONES`] and the slot after
    /// (the second four, if there), the weights of [`slot::WEIGHTS`] and
    /// the slot after. `None` if the block is not skinned. Bones are four
    /// bytes ([`tag::BYTES`]) or four 32-bit words ([`tag::WORDS`], the
    /// low 12 bits the bone), as the mesh and skinning programs read them.
    pub fn skin(&self) -> Option<Vec<Influences>> {
        let weights: Vec<[u8; 4]> = self.stream::<4>(slot::WEIGHTS, tag::COLOUR)?.collect();
        let bones = self.bones(slot::BONES)?;
        let more_weights: Option<Vec<[u8; 4]>> = self.stream::<4>(slot::WEIGHTS + 1, tag::COLOUR).map(Iterator::collect);
        let second = more_weights.zip(self.bones(slot::BONES + 1));
        Some(
            (0..self.count)
                .map(|i| {
                    let mut out = [0u16; 16];
                    out[..4].copy_from_slice(&bones[i]);
                    for k in 0..4 {
                        out[8 + k] = u16::from(weights[i][k]);
                    }
                    if let Some((w, b)) = &second {
                        out[4..8].copy_from_slice(&b[i]);
                        for k in 0..4 {
                            out[12 + k] = u16::from(w[i][k]);
                        }
                    }
                    out
                })
                .collect(),
        )
    }

    /// Four bone numbers per point from the stream in `slot`.
    fn bones(&self, slot: usize) -> Option<Vec<[u16; 4]>> {
        if let Some(bytes) = self.stream::<4>(slot, tag::BYTES) {
            return Some(bytes.map(|b| b.map(u16::from)).collect());
        }
        let words = self.stream::<16>(slot, tag::WORDS)?;
        Some(words.map(|w| std::array::from_fn(|k| u16::from_le_bytes([w[4 * k], w[4 * k + 1]]) & 0xfff)).collect())
    }

    /// The four bytes per vertex of a colour stream in `slot` (the
    /// first is in [`slot::COLOUR`], a second and third in
    /// [`slot::COLOUR2`] and the slot after it).
    pub fn colours_in(&self, slot: usize) -> Option<Vec<[u8; 4]>> {
        Some(self.stream::<4>(slot, tag::COLOUR)?.collect())
    }
}

/// The two extra sets of texture coordinates of `block` side by side
/// ([`Mesh::uvs_extra`]); empty unless it has both.
fn extra_uvs(block: &Block) -> Vec<[f32; 4]> {
    match (block.uvs_in(slot::UV_EXTRA), block.uvs_in(slot::UV_EXTRA + 1)) {
        (Some(first), Some(second)) => first.iter().zip(&second).map(|(a, b)| [a[0], a[1], b[0], b[1]]).collect(),
        _ => Vec::new(),
    }
}

fn floats3(v: &[u8; 12]) -> [f32; 3] {
    std::array::from_fn(|i| f32::from_le_bytes([v[4 * i], v[4 * i + 1], v[4 * i + 2], v[4 * i + 3]]))
}

/// Reads `bytes` (one buffer) as vertices.
pub fn cloud(bytes: &[u8]) -> Result<Cloud, Refusal> {
    let block = Block::read(bytes)?;
    Ok(Cloud {
        points: block.points(),
        formats: block.tags(),
    })
}

/// The box a vertex block's positions lie in, from its header alone:
/// its lowest and highest corner.
pub fn bounds(bytes: &[u8]) -> Result<([f32; 3], [f32; 3]), Refusal> {
    if bytes.len() < HEADER {
        return Err(Refusal::Short);
    }
    if word(bytes, 0) as u8 != POSITION {
        return Err(Refusal::NoPosition);
    }
    let float = |index: usize| f32::from_bits(word(bytes, index));
    let order: [usize; 3] = match word(bytes, SLOTS + 3) {
        0 => [2, 1, 0],
        1 => [1, 2, 0],
        2 => [0, 1, 2],
        _ => return Err(Refusal::Axes),
    };
    let steps = [16_777_215.0f32, 16_777_215.0, 65535.0];
    let low: [f32; 3] = std::array::from_fn(|axis| float(SLOTS + order[axis]));
    let high: [f32; 3] = std::array::from_fn(|axis| {
        let n = order[axis];
        float(SLOTS + n) + float(SLOTS + 4 + n) * steps[n]
    });
    let sane = low.iter().chain(&high).all(|v| v.is_finite());
    sane.then_some((low, high)).ok_or(Refusal::Box)
}

/// The triangles of a meshlet group, as references into its vertex
/// block, and the largest reference; `None` for bytes that are no group
/// (a count that does not fit, a meshlet whose triangles or references
/// run past the group's, a corner its meshlet does not have).
///
/// Read as the mesh programs read it: meshlet by meshlet, each its own
/// triangles from its first and its own references from its first. The
/// meshlet count is the low 17 bits of the first word (bits 17 to 28
/// carry flags on some groups: a vehicle's parts have `0xe02a_0003` for
/// three meshlets); a meshlet's first reference and first triangle have
/// a 17th bit in bits 14 and 15 of its counts. The meshlet number a
/// triangle carries in bits 21-31 is not needed (the programs do not
/// read it).
pub fn group(bytes: &[u8]) -> Option<(Vec<[u32; 3]>, u32)> {
    if bytes.len() < 12 || word(bytes, 0) >> 31 == 0 {
        return None;
    }
    let (meshlets, triangles, references) = (
        (word(bytes, 0) & 0x1_ffff) as usize,
        word(bytes, 1) as usize,
        word(bytes, 2) as usize,
    );
    let records = 12usize;
    let faces = records.checked_add(meshlets.checked_mul(16)?)?;
    let refs = faces.checked_add(triangles.checked_mul(4)?)?;
    if meshlets == 0 || refs.checked_add(references.checked_mul(2)?)? > bytes.len() {
        return None;
    }
    let reference = |n: usize| u32::from(u16::from_le_bytes([bytes[refs + 2 * n], bytes[refs + 2 * n + 1]]));
    let mut out = Vec::with_capacity(triangles);
    for m in 0..meshlets {
        let at = records + 16 * m;
        let counts = word(bytes, at / 4);
        let vertices = (counts & 0x7f) as usize + 1;
        let own = (counts >> 7 & 0x7f) as usize + 1;
        let high = |bit: u32| ((counts >> bit & 1) as usize) << 16;
        let first_ref = usize::from(u16::from_le_bytes([bytes[at + 4], bytes[at + 5]])) | high(14);
        let first_tri = usize::from(u16::from_le_bytes([bytes[at + 6], bytes[at + 7]])) | high(15);
        if first_ref + vertices > references || first_tri + own > triangles {
            return None;
        }
        for t in first_tri..first_tri + own {
            let packed = word(bytes, faces / 4 + t);
            let mut corners = [0u32; 3];
            for (corner, shift) in corners.iter_mut().zip([0, 7, 14]) {
                let local = (packed >> shift & 0x7f) as usize;
                if local >= vertices {
                    return None;
                }
                *corner = reference(first_ref + local);
            }
            out.push(corners);
        }
    }
    let largest = (0..references).map(reference).max()?;
    Some((out, largest))
}

/// Each meshlet's vertices of a meshlet group (`group`'s layout): the
/// vertex block's vertex numbers it references, in its own order (what a
/// mesh program's workgroup puts out, a vertex a lane).
pub fn meshlet_vertices(bytes: &[u8]) -> Option<Vec<Vec<u32>>> {
    if bytes.len() < 12 || word(bytes, 0) >> 31 == 0 {
        return None;
    }
    let (meshlets, triangles, references) = ((word(bytes, 0) & 0x1_ffff) as usize, word(bytes, 1) as usize, word(bytes, 2) as usize);
    let refs = 12usize.checked_add(meshlets.checked_mul(16)?)?.checked_add(triangles.checked_mul(4)?)?;
    if refs.checked_add(references.checked_mul(2)?)? > bytes.len() {
        return None;
    }
    (0..meshlets)
        .map(|m| {
            let at = 12 + 16 * m;
            let counts = word(bytes, at / 4);
            let vertices = (counts & 0x7f) as usize + 1;
            let first = usize::from(u16::from_le_bytes([bytes[at + 4], bytes[at + 5]])) | ((counts >> 14 & 1) as usize) << 16;
            (first + vertices <= references).then(|| (first..first + vertices).map(|n| u32::from(u16::from_le_bytes([bytes[refs + 2 * n], bytes[refs + 2 * n + 1]]))).collect())
        })
        .collect()
}

/// The bytes of `buffer` in the image's graphics segment.
pub fn bytes_of<'a>(image: &'a Image, buffer: &Buffer) -> &'a [u8] {
    let len = buffer.count as usize * usize::from(buffer.element);
    image
        .graphics
        .get(buffer.offset..buffer.offset + len)
        .unwrap_or(&[])
}

/// Every buffer of `image` that reads as vertices.
pub fn clouds(image: &Image) -> Vec<Cloud> {
    image
        .buffers()
        .iter()
        .filter(|b| b.element == 4)
        .filter_map(|b| cloud(bytes_of(image, b)).ok())
        .collect()
}

/// The meshes of `image` by its buffers alone: each meshlet group with
/// the vertex block it indexes whole (the nearest in record order not
/// yet taken); and the number of groups left without one. The meshes of
/// every level of detail come out together; `model.rs` follows the
/// structures instead and tells them apart.
pub fn meshes(image: &Image) -> (Vec<Mesh>, usize) {
    let buffers = image.buffers();
    let words = buffers.iter().filter(|b| b.element == 4);
    let mut blocks: Vec<Option<Block>> = Vec::new();
    let mut groups = Vec::new();
    for b in words {
        let bytes = bytes_of(image, b);
        match Block::read(bytes) {
            Ok(block) => blocks.push(Some(block)),
            Err(_) => groups.extend(group(bytes).map(|g| (blocks.len(), g))),
        }
    }
    let (mut out, mut alone) = (Vec::new(), 0);
    for (near, (triangles, largest)) in groups {
        let fits = |b: &Option<Block>| b.as_ref().is_some_and(|c| c.count() == largest as usize + 1);
        let found = (0..blocks.len())
            .filter(|&i| fits(&blocks[i]))
            .min_by_key(|&i| i.abs_diff(near));
        match found.and_then(|i| blocks[i].take()) {
            Some(block) => out.push(Mesh::new(&block, triangles)),
            None => alone += 1,
        }
    }
    (out, alone)
}

/// How sound a mesh is, by counts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Soundness {
    pub triangles: u64,
    /// Triangles with two corners at one vertex.
    pub degenerate: u64,
    /// Distinct edges (by the places of their ends), and those shared by
    /// exactly two triangles.
    pub edges: u64,
    pub shared_by_two: u64,
    /// The mean edge length over the diagonal of the mesh's box.
    pub edge_over_box: f32,
}

pub fn soundness(mesh: &Mesh) -> Soundness {
    let (low, high) = mesh.bounds();
    let diagonal = (0..3)
        .map(|a| (high[a] - low[a]).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1e-9);
    let mut edges = std::collections::HashMap::new();
    let (mut degenerate, mut length) = (0u64, 0f64);
    for t in &mesh.triangles {
        degenerate += u64::from(t[0] == t[1] || t[1] == t[2] || t[0] == t[2]);
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (p, q) = (mesh.points[a as usize], mesh.points[b as usize]);
            // An edge is its two places: vertices doubled along a seam
            // (other normals, other texture coordinates) are one corner.
            let (ka, kb) = (p.map(f32::to_bits), q.map(f32::to_bits));
            *edges.entry((ka.min(kb), ka.max(kb))).or_insert(0u32) += 1;
            length += f64::from((0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>().sqrt());
        }
    }
    let sides = (mesh.triangles.len() * 3).max(1) as f64;
    Soundness {
        triangles: mesh.triangles.len() as u64,
        degenerate,
        edges: edges.len() as u64,
        shared_by_two: edges.values().filter(|&&n| n == 2).count() as u64,
        edge_over_box: (length / sides) as f32 / diagonal,
    }
}

/// The meshes as a Wavefront OBJ text: one object each.
pub fn obj_meshes(meshes: &[Mesh]) -> String {
    let mut out = String::new();
    let mut base = 1;
    for (n, mesh) in meshes.iter().enumerate() {
        out.push_str(&format!("o mesh{n}\n"));
        for p in &mesh.points {
            out.push_str(&format!("v {} {} {}\n", p[0], p[1], p[2]));
        }
        for t in &mesh.triangles {
            out.push_str(&format!(
                "f {} {} {}\n",
                t[0] + base,
                t[1] + base,
                t[2] + base
            ));
        }
        base += mesh.points.len() as u32;
    }
    out
}

/// The direction [`render`] looks from when none is chosen: from the
/// front right, above (turn and tilt in radians).
pub const VIEW: (f32, f32) = (0.6435, 0.6435);

/// The meshes drawn flat shaded, z up, seen from `view` (turned about the
/// up axis, tilted down); `side` is the picture's width and height.
pub fn render(meshes: &[Mesh], side: u32, view: (f32, f32)) -> pixels::Image {
    let ((sin_turn, cos_turn), (sin_tilt, cos_tilt)) = (view.0.sin_cos(), view.1.sin_cos());
    // The eye's right, up and toward-the-eye axes.
    let right = [cos_turn, -sin_turn, 0.0];
    let toward = [sin_turn * cos_tilt, cos_turn * cos_tilt, sin_tilt];
    let up = [-sin_turn * sin_tilt, -cos_turn * sin_tilt, cos_tilt];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let seen: Vec<Vec<[f32; 3]>> = meshes
        .iter()
        .map(|m| {
            m.points
                .iter()
                .map(|&p| [dot(p, right), dot(p, up), dot(p, toward)])
                .collect()
        })
        .collect();
    let all = || seen.iter().flatten();
    let bound = |axis: usize, pick: fn(f32, f32) -> f32, start: f32| {
        all().map(|p| p[axis]).fold(start, pick)
    };
    let (x0, x1, y0, y1) = (
        bound(0, f32::min, f32::MAX),
        bound(0, f32::max, f32::MIN),
        bound(1, f32::min, f32::MAX),
        bound(1, f32::max, f32::MIN),
    );
    let scale = (side as f32 - 1.0) / (x1 - x0).max(y1 - y0).max(1e-9);
    let s = side as usize;
    // A blue-grey ground, so that lit faces stand out.
    let mut rgba: Vec<u8> = [96u8, 104, 120, 255].repeat(s * s);
    let mut depth = vec![f32::MIN; s * s];
    for (mesh, points) in meshes.iter().zip(&seen) {
        for t in &mesh.triangles {
            let p: [[f32; 3]; 3] = std::array::from_fn(|i| {
                let v = points[t[i] as usize];
                [(v[0] - x0) * scale, (y1 - v[1]) * scale, v[2]]
            });
            fill(&mut rgba, &mut depth, s, p);
        }
    }
    pixels::Image {
        width: side,
        height: side,
        rgba,
    }
}

/// Fills one triangle given in picture coordinates and depth, lit by how
/// far it faces the eye.
fn fill(rgba: &mut [u8], depth: &mut [f32], side: usize, p: [[f32; 3]; 3]) {
    let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    let area = edge(p[0], p[1], p[2][0], p[2][1]);
    if area.abs() < 1e-9 {
        return;
    }
    // The normal's part toward the eye, from the triangle in eye space.
    let (u, v) = (
        [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]],
        [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]],
    );
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    // Lit from the upper left of the picture, a little from the front.
    let light = [-0.5f32, -0.6, 0.62];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
    let lit = ((n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / length).abs();
    let shade = (50.0 + 190.0 * lit) as u8;
    let span = |axis: usize| {
        let low = p
            .iter()
            .map(|q| q[axis])
            .fold(f32::MAX, f32::min)
            .floor()
            .max(0.0) as usize;
        let high = p
            .iter()
            .map(|q| q[axis])
            .fold(f32::MIN, f32::max)
            .ceil()
            .min(side as f32 - 1.0) as usize;
        low..=high
    };
    for y in span(1) {
        for x in span(0) {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w = [
                edge(p[1], p[2], fx, fy) / area,
                edge(p[2], p[0], fx, fy) / area,
                edge(p[0], p[1], fx, fy) / area,
            ];
            if w.iter().any(|&w| w < 0.0) {
                continue;
            }
            let z = w[0] * p[0][2] + w[1] * p[1][2] + w[2] * p[2][2];
            if z > depth[y * side + x] {
                depth[y * side + x] = z;
                rgba[(y * side + x) * 4..][..3].copy_from_slice(&[shade, shade, shade]);
            }
        }
    }
}

/// The clouds as a Wavefront OBJ text: one object each, vertices only.
pub fn obj(clouds: &[Cloud]) -> String {
    let mut out = String::from("# points only: faces are not decoded\n");
    for (n, cloud) in clouds.iter().enumerate() {
        out.push_str(&format!("o buffer{n}\n"));
        for p in &cloud.points {
            out.push_str(&format!("v {} {} {}\n", p[0], p[1], p[2]));
        }
    }
    out
}

/// The points seen along the three axes, side by side: a dot each, darker
/// where they pile up. `side` is the width and height of one view.
pub fn views(points: &[[f32; 3]], side: u32) -> pixels::Image {
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for p in points {
        for axis in 0..3 {
            low[axis] = low[axis].min(p[axis]);
            high[axis] = high[axis].max(p[axis]);
        }
    }
    let span = (0..3).map(|a| high[a] - low[a]).fold(1e-6f32, f32::max);
    let (width, s) = (side * 3, side as usize);
    let mut rgba = vec![255u8; (width * side * 4) as usize];
    // (right, up) axes of each view: from the front, the side, above.
    for (view, (right, up)) in [(0usize, 2usize), (1, 2), (0, 1)].into_iter().enumerate() {
        for p in points {
            let x = ((p[right] - low[right]) / span * (s - 1) as f32) as usize;
            let y = s - 1 - ((p[up] - low[up]) / span * (s - 1) as f32) as usize;
            let at = (y.min(s - 1) * width as usize + view * s + x.min(s - 1)) * 4;
            for c in &mut rgba[at..at + 3] {
                *c = c.saturating_sub(96);
            }
        }
    }
    pixels::Image {
        width,
        height: side,
        rgba,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::image::GRAPHICS_BASE;

    /// The two 10-bit numbers a normal is stored as.
    fn packed_normal(n: [f32; 3]) -> u32 {
        let sum = n[0].abs() + n[1].abs() + n[2].abs();
        let (mut x, mut y) = (n[0] / sum, n[1] / sum);
        if n[2] < 0.0 {
            (x, y) = ((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y));
        }
        let field = |v: f32| ((v * 0.5 + 0.5) * 1023.0).round() as u32;
        field(x) | field(y) << 10 | 0xabc << 20
    }

    /// A vertex block of `points` (in steps) with a normal and texture
    /// coordinates per point.
    pub(crate) fn block_with(
        points: &[[u64; 3]],
        axes: u32,
        normals: &[[f32; 3]],
        uvs: &[[f32; 2]],
    ) -> Vec<u8> {
        let mut bytes = block(points, axes);
        bytes.truncate(HEADER + points.len() * POSITION_BYTES);
        let put = |bytes: &mut Vec<u8>, slot: usize, tag: u8| {
            let word = (bytes.len() as u32 / 2) << 8 | u32::from(tag);
            bytes[slot * 4..slot * 4 + 4].copy_from_slice(&word.to_le_bytes());
        };
        put(&mut bytes, slot::NORMAL, tag::NORMAL);
        for n in normals {
            bytes.extend_from_slice(&packed_normal(*n).to_le_bytes());
        }
        put(&mut bytes, slot::UV, tag::WIDE);
        for uv in uvs {
            bytes.extend_from_slice(&uv[0].to_le_bytes());
            bytes.extend_from_slice(&uv[1].to_le_bytes());
        }
        bytes
    }

    /// A vertex block of `points` (in steps), stored in the order `axes`
    /// says, with a second stream of four bytes a vertex.
    fn block(points: &[[u64; 3]], axes: u32) -> Vec<u8> {
        let mut words = [0u32; SLOTS + 8];
        let start = HEADER;
        let second = start + points.len() * POSITION_BYTES;
        words[0] = (start as u32 / 2) << 8 | u32::from(POSITION);
        words[2] = (second as u32 / 2) << 8 | 0x28;
        words[SLOTS + 3] = axes;
        for (i, v) in [10.0f32, -5.0, 0.5].iter().enumerate() {
            words[SLOTS + i] = v.to_bits();
        }
        for (i, v) in [0.5f32, 0.25, 0.125].iter().enumerate() {
            words[SLOTS + 4 + i] = v.to_bits();
        }
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        for [a, b, c] in points {
            let q = a << 8 | b & 0xff | (b >> 8) << 32 | c << 48;
            bytes.extend_from_slice(&q.to_le_bytes());
        }
        bytes.resize(bytes.len() + points.len() * 4, 0x7f);
        bytes
    }

    /// A meshlet group of one meshlet per entry: (references, triangles
    /// of local indices).
    pub(crate) fn group_bytes(meshlets: &[(&[u16], &[[u32; 3]])]) -> Vec<u8> {
        let triangles: usize = meshlets.iter().map(|m| m.1.len()).sum();
        let references: usize = meshlets.iter().map(|m| m.0.len()).sum();
        let mut out = Vec::new();
        for word in [
            meshlets.len() as u32 | 1 << 31,
            triangles as u32,
            references as u32,
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        let (mut first_ref, mut first_tri) = (0u16, 0u16);
        for (refs, tris) in meshlets {
            let counts = (refs.len() as u32 - 1) | (tris.len() as u32 - 1) << 7;
            out.extend_from_slice(&counts.to_le_bytes());
            out.extend_from_slice(&first_ref.to_le_bytes());
            out.extend_from_slice(&first_tri.to_le_bytes());
            out.extend_from_slice(&[0xff; 8]);
            first_ref += refs.len() as u16;
            first_tri += tris.len() as u16;
        }
        for (n, (_, tris)) in meshlets.iter().enumerate() {
            for t in *tris {
                out.extend_from_slice(
                    &(t[0] | t[1] << 7 | t[2] << 14 | (n as u32) << 21).to_le_bytes(),
                );
            }
        }
        for (refs, _) in meshlets {
            out.extend(refs.iter().flat_map(|r| r.to_le_bytes()));
        }
        // Buffers are whole words.
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    #[test]
    fn a_second_tangent_unpacks_x_from_the_low_bits_and_its_sign_from_the_top_two() {
        // x 1 (1023), y and z 0 (the middles, 511.5 rounded down), sign 3.
        let word = 1023 | 511 << 10 | 511 << 20 | 3 << 30;
        let [x, y, z, sign] = unpack_second_tangent(word);
        assert!((x - 1.0).abs() < 1e-3 && y.abs() < 1e-2 && z.abs() < 1e-2);
        assert_eq!(sign, 1.0);
        assert_eq!(unpack_second_tangent(1023)[3], -1.0);
    }

    #[test]
    fn positions_are_steps_from_the_corner_in_the_stored_order() {
        let stored = [[0, 0, 0], [2, 4, 8], [0xab_cdef, 0x12_3456, 0xffff]];
        let cloud = cloud(&block(&stored, 2)).unwrap();
        assert_eq!(cloud.formats, [POSITION, 0x28]);
        assert_eq!(cloud.points[0], [10.0, -5.0, 0.5]);
        assert_eq!(cloud.points[1], [11.0, -4.0, 1.5]);
        let (low, high) = bounds(&block(&stored, 2)).unwrap();
        assert_eq!(low, [10.0, -5.0, 0.5]);
        assert_eq!(high[2], 0.5 + 0.125 * 65535.0);
        assert_eq!(bounds(&block(&stored, 0)).unwrap().0, [0.5, -5.0, 10.0]);
        let far = [
            10.0 + 0.5 * 11_259_375.0,
            -5.0 + 0.25 * 1_193_046.0,
            0.5 + 0.125 * 65535.0,
        ];
        assert_eq!(cloud.points[2], far);
        // Stored as (z, y, x) and as (z, x, y): the same numbers, other axes.
        assert_eq!(
            super::cloud(&block(&stored, 0)).unwrap().points[1],
            [0.5 + 0.125 * 8.0, -4.0, 11.0]
        );
        assert_eq!(
            super::cloud(&block(&stored, 1)).unwrap().points[1],
            [-4.0, 1.5, 11.0]
        );
    }

    #[test]
    fn other_words_are_refused_with_the_reason() {
        let good = block(&[[1, 2, 3]; 5], 2);
        assert_eq!(cloud(&good[..100]), Err(Refusal::Short));
        let mut other = good.clone();
        other[0] = 0x26;
        assert_eq!(cloud(&other), Err(Refusal::NoPosition));
        let mut order = good.clone();
        order[8..12].copy_from_slice(&(0x10u32 << 8 | 0x28).to_le_bytes());
        assert_eq!(cloud(&order), Err(Refusal::Streams));
        let mut step = good.clone();
        step[(SLOTS + 4) * 4..(SLOTS + 5) * 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(cloud(&step), Err(Refusal::Box));
        assert_eq!(cloud(&block(&[[1, 2, 3]; 5], 3)), Err(Refusal::Axes));
        // A third stream that leaves the second less than its vertices.
        let mut uneven = good.clone();
        let third = (uneven.len() as u32 - 6) / 2;
        uneven[12..16].copy_from_slice(&(third << 8 | 0x21).to_le_bytes());
        uneven.resize(uneven.len() + 30, 0);
        assert_eq!(cloud(&uneven).unwrap().points.len(), 3);
        // Bytes the table does not list between two streams are passed.
        let mut gap = good.clone();
        let third = (gap.len() as u32 + 6) / 2;
        gap[12..16].copy_from_slice(&(third << 8 | 0x21).to_le_bytes());
        gap.resize(gap.len() + 6 + 20, 0);
        assert_eq!(cloud(&gap).unwrap().points.len(), 5);
        // Fewer than three vertices in some stream.
        let mut short = good.clone();
        let second = (HEADER as u32 + 16) / 2;
        short[8..12].copy_from_slice(&(second << 8 | 0x28).to_le_bytes());
        assert_eq!(cloud(&short), Err(Refusal::Uneven));
    }

    #[test]
    fn a_group_gives_triangles_of_the_block_it_indexes() {
        // Two meshlets over four vertices: a square of two triangles each
        // way round.
        let bytes = group_bytes(&[(&[0, 1, 2], &[[0, 1, 2]]), (&[2, 1, 3], &[[0, 1, 2]])]);
        let (triangles, largest) = group(&bytes).unwrap();
        assert_eq!((triangles.clone(), largest), (vec![[0, 1, 2], [2, 1, 3]], 3));
        // A local index its meshlet does not have, a meshlet that is not
        // there, counts past the end, no mark.
        let mut local = bytes.clone();
        local[12 + 32..12 + 36].copy_from_slice(&(3u32 | 1 << 7 | 2 << 14).to_le_bytes());
        assert_eq!(group(&local), None);
        // The meshlet number a triangle carries is not read: the
        // meshlet's own first triangle and count say which are its.
        let mut meshlet = bytes.clone();
        meshlet[12 + 32 + 3] = 0xff;
        assert_eq!(group(&meshlet).unwrap().0, triangles);
        // A meshlet whose triangles run past the group's.
        let mut past = bytes.clone();
        past[12 + 16 + 6] = 7;
        assert_eq!(group(&past), None);
        assert_eq!(group(&bytes[..bytes.len() - 5]), None);
        let mut unmarked = bytes.clone();
        unmarked[3] = 0;
        assert_eq!(group(&unmarked), None);
        // Each meshlet's vertices in its own order.
        assert_eq!(meshlet_vertices(&bytes), Some(vec![vec![0, 1, 2], vec![2, 1, 3]]));
        assert_eq!(meshlet_vertices(&unmarked), None);
    }

    #[test]
    fn rigid_points_name_their_bones() {
        let points = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
        let mut bytes = block(&points, 0);
        // The bones' slot without a tag, at an array behind the streams.
        let start = bytes.len();
        bytes[slot::BONES * 4..slot::BONES * 4 + 4].copy_from_slice(&((start as u32 / 2) << 8).to_le_bytes());
        bytes.extend_from_slice(&[5, 0, 7, 0, 300u16 as u8, 1]);
        let block = Block::read(&bytes).unwrap();
        // One byte a point.
        assert_eq!(block.rigid_bones(1 << 31), Some(vec![5, 0, 7]));
        // Two bytes a point (bit 17: shift 1, wide).
        assert_eq!(block.rigid_bones(1 << 31 | 1 << 17), Some(vec![5, 7, 300]));
        // One bone for all.
        assert_eq!(block.rigid_bones(0x6000_0000 | 42 << 17), Some(vec![42; 3]));
        // A skin's bones are not these.
        let skinned_bytes = block_with(&points, 0, &[[0.0, 0.0, 1.0]; 3], &[[0.0; 2]; 3]);
        let skinned = Block::read(&skinned_bytes).unwrap();
        assert_eq!(skinned.rigid_bones(1 << 31), None);
    }

    #[test]
    fn meshes_pair_groups_with_blocks_and_are_measured_and_drawn() {
        let corners = [[0, 0, 0], [8, 0, 0], [0, 8, 0], [8, 8, 0]];
        let vertices = block(&corners, 2);
        let faces = group_bytes(&[(&[0, 1, 2, 3], &[[0, 1, 2], [2, 1, 3]])]);
        // A group over five vertices finds no block.
        let lone = group_bytes(&[(&[0, 1, 4], &[[0, 1, 2]])]);
        let mut image = Image {
            system: vec![0u8; 0x100],
            graphics: Vec::new(),
        };
        for (n, (bytes, kind)) in [(&faces, 8u64), (&vertices, 9), (&lone, 8)]
            .into_iter()
            .enumerate()
        {
            let at = 0x20 + 0x40 * n;
            let offset = image.graphics.len() as u64;
            let record = (bytes.len() as u64 / 4) | 4 << 32 | kind << 48;
            image.system[at - 16..at - 8].copy_from_slice(&record.to_le_bytes());
            image.system[at..at + 8].copy_from_slice(&(GRAPHICS_BASE + offset).to_le_bytes());
            image.graphics.extend_from_slice(bytes);
            image
                .graphics
                .resize(image.graphics.len().next_multiple_of(16), 0);
        }
        let (meshes, alone) = meshes(&image);
        assert_eq!((meshes.len(), alone), (1, 1));
        let mesh = &meshes[0];
        assert_eq!(mesh.triangles, [[0, 1, 2], [2, 1, 3]]);
        assert_eq!(mesh.points[3], [14.0, -3.0, 0.5]);

        let sound = soundness(mesh);
        assert_eq!(
            (
                sound.triangles,
                sound.degenerate,
                sound.edges,
                sound.shared_by_two
            ),
            (2, 0, 5, 1)
        );
        assert!((0.3..0.9).contains(&sound.edge_over_box));
        assert!(obj_meshes(&meshes).contains("\nf 3 2 4\n"));

        // A flat square seen from above the front right: grey on white.
        let picture = render(&meshes, 32, VIEW);
        let grey = picture
            .rgba
            .chunks_exact(4)
            .filter(|p| p[0] == p[2])
            .count();
        assert!(grey > 100 && grey < 32 * 32, "{grey}");
        assert_eq!(render(&[], 4, VIEW).rgba.len(), 64);
    }

    #[test]
    fn views_show_the_points_from_three_sides() {
        let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let image = views(&points, 8);
        assert_eq!((image.width, image.height), (24, 8));
        let dark = |x: usize, y: usize| image.rgba[(y * 24 + x) * 4] < 255;
        assert!(dark(0, 7) && dark(7, 7) && dark(0, 0) && !dark(7, 0));
    }

    #[test]
    fn normals_and_texture_coordinates_are_read_from_their_streams() {
        let points = [[0, 0, 0], [8, 0, 0], [0, 8, 0], [8, 8, 0], [4, 4, 4]];
        let third = 1.0 / 3f32.sqrt();
        let normals = [
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [third, -third, -third],
            [0.0, 0.0, -1.0],
        ];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.25, -2.5], [3.0, 3.0]];
        let bytes = block_with(&points, 2, &normals, &uvs);
        let whole = Block::read(&bytes).unwrap();
        assert_eq!(whole.count(), 5);
        assert_eq!(whole.tags(), [POSITION, tag::NORMAL, tag::WIDE]);
        let read = whole.normals().unwrap();
        for (got, want) in read.iter().zip(&normals) {
            for axis in 0..3 {
                assert!((got[axis] - want[axis]).abs() < 0.004, "{got:?} {want:?}");
            }
        }
        assert_eq!(whole.uvs(0).unwrap(), uvs);
        assert_eq!(whole.uvs(1), None);
        assert_eq!(whole.colours(), None);

        // Short texture coordinates: 8192 to one, signed.
        let mut short = block(&points, 2);
        short[slot::NORMAL * 4] = 0;
        let start = HEADER + points.len() * POSITION_BYTES;
        let word = (start as u32 / 2) << 8 | u32::from(tag::SHORT_UV);
        short[slot::UV * 4..slot::UV * 4 + 4].copy_from_slice(&word.to_le_bytes());
        for (i, v) in [8192i16, -4096].iter().enumerate() {
            short[start + 2 * i..start + 2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        let read = Block::read(&short).unwrap();
        let uv = read.uvs(0).unwrap()[0];
        assert!((uv[0] - 1.0).abs() < 1e-6 && (uv[1] + 0.5).abs() < 1e-6, "{uv:?}");
        // A block that states its scale: 32,767 is the scale, and the
        // lowest number is -1 of it.
        short[(SLOTS + 7) * 4..(SLOTS + 8) * 4].copy_from_slice(&2.0f32.to_le_bytes());
        for (i, v) in [32767i16, -32768].iter().enumerate() {
            short[start + 2 * i..start + 2 * i + 2].copy_from_slice(&v.to_le_bytes());
        }
        let short = Block::read(&short).unwrap();
        assert_eq!(short.uv_scale(), 2.0);
        assert_eq!(short.uvs(0).unwrap()[0], [2.0, -2.0]);
        assert_eq!(short.normals(), None);

        // Positions as three floats.
        let mut floats = vec![0u8; SLOTS * 4];
        floats[..4]
            .copy_from_slice(&((SLOTS as u32 * 2) << 8 | u32::from(tag::FLOATS)).to_le_bytes());
        for v in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0] {
            floats.extend_from_slice(&v.to_le_bytes());
        }
        let floats = Block::read(&floats).unwrap();
        assert_eq!(floats.points(), [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]]);

        // Float normals are made unit.
        let mut both = vec![0u8; SLOTS * 4];
        both[..4].copy_from_slice(&((SLOTS as u32 * 2) << 8 | u32::from(tag::FLOATS)).to_le_bytes());
        let normals_at = SLOTS * 4 + 36;
        both[slot::NORMAL * 4..slot::NORMAL * 4 + 4].copy_from_slice(&((normals_at as u32 / 2) << 8 | u32::from(tag::FLOATS)).to_le_bytes());
        for v in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 0.0, 0.0, 2.0, 3.0, 0.0, 4.0, 0.0, 0.0, 0.0] {
            both.extend_from_slice(&v.to_le_bytes());
        }
        let normals = Block::read(&both).unwrap().normals().unwrap();
        assert_eq!(normals, [[0.0, 0.0, 1.0], [0.6, 0.0, 0.8], [0.0, 0.0, 1.0]]);
    }

    fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Two numbers on the octahedron for the unit vector `n`.
    fn on_octahedron(n: [f32; 3]) -> (f32, f32) {
        let sum = n[0].abs() + n[1].abs() + n[2].abs();
        let (x, y) = (n[0] / sum, n[1] / sum);
        if n[2] < 0.0 { ((1.0 - y.abs()).copysign(x), (1.0 - x.abs()).copysign(y)) } else { (x, y) }
    }

    #[test]
    fn frames_unpack_in_both_forms() {
        let field = |v: f32, bits: u32| ((v * 0.5 + 0.5) * ((1 << bits) - 1) as f32).round() as u32;
        let n = [0.36, -0.48, 0.8];
        // A tangent at right angles to it, and the bitangent turned round.
        let t = [0.8, 0.6, 0.0];
        let (nx, ny) = on_octahedron(n);
        let (tx, ty) = on_octahedron(t);
        let small = field(nx, 8) | field(ny, 8) << 8 | field(tx, 7) << 16 | field(ty, 7) << 23 | 1 << 30;
        let (normal, tangent) = unpack_frame(small);
        assert!(dot3(normal, n) > 0.999, "{normal:?}");
        assert!(dot3([tangent[0], tangent[1], tangent[2]], t) > 0.99, "{tangent:?}");
        assert_eq!(tangent[3], -1.0);
        // The wide form: the tangent a turn about the normal. At no turn
        // (the middle of the field, -pi + pi) it is -b1 of the normal's
        // own frame; a quarter turn on, b2. Both lie across the normal.
        let wide = |angle_field: u32| field(nx, 10) | field(ny, 10) << 10 | angle_field << 20 | 1 << 31;
        let (normal, start) = unpack_frame(wide(511));
        assert!(dot3(normal, n) > 0.9999, "{normal:?}");
        assert_eq!(start[3], 1.0);
        let (_, quarter) = unpack_frame(wide(767));
        for t in [start, quarter] {
            let t3 = [t[0], t[1], t[2]];
            assert!(dot3(t3, normal).abs() < 0.01 && (dot3(t3, t3) - 1.0).abs() < 0.01, "{t:?}");
        }
        assert!(dot3([start[0], start[1], start[2]], [quarter[0], quarter[1], quarter[2]]).abs() < 0.01);
        // Straight down: the frame of the lower half.
        let (down, across) = unpack_frame(field(1.0, 10) | field(1.0, 10) << 10 | 511 << 20 | 1 << 31);
        assert!((down[2] + 1.0).abs() < 1e-3 && across[2].abs() < 1e-3, "{down:?} {across:?}");
    }

    #[test]
    fn a_mesh_without_stored_normals_takes_them_from_its_faces() {
        let points = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mesh = Mesh::plain(points, vec![[0, 1, 2]]);
        assert_eq!(mesh.normals, [[0.0, 0.0, 1.0]; 3]);
        assert!(!mesh.stored_normals);
        assert_eq!(normal_agreement(&mesh), [1, 1, 1]);
        let mut turned = mesh.clone();
        turned.normals = vec![[0.0, 0.0, -1.0]; 3];
        assert_eq!(normal_agreement(&turned), [1, 0, 0]);
        assert_eq!(mesh.bounds(), ([0.0, 0.0, 0.0], [1.0, 1.0, 0.0]));
        // The fold of the octahedron below the middle.
        let down = octahedral(1.0, 1.0);
        assert!((down[2] + 1.0).abs() < 1e-6, "{down:?}");
        let side = octahedral(-0.75, -0.75);
        assert!(side[0] < 0.0 && side[1] < 0.0 && side[2] < 0.0);
    }
}
