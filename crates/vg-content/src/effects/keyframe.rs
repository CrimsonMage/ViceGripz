//! Keyframe properties (`ptxKeyframeProp`), the one curve every part of
//! an effect is described with, and the draw-variable texture a
//! particle rule carries for the sprite renderer.
//!
//! A keyframe property is 0x40 bytes:
//!
//! ```text
//! +0x10 pointer to its entries   +0x18 u16 entry count, u16 capacity
//! +0x30 u32 its property's name hash, +0x34 the same hash again
//! ```
//!
//! An entry (`ptxKeyframeEntry`) is 0x20 bytes: +0 the time (0..1), +4
//! one over the time since the entry before (0 on the first; measured: the
//! feed says "to the next", the bytes say from the one before), +8 two
//! words seen zero, +0x10 a float4 value. A scalar keeps its least value
//! in x and its greatest in y (a particle picks between them); a vector
//! property comes as a pair (`…MinKFP` / `…MaxKFP`). One entry is a
//! constant.
//!
//! **Interpolation is inferred**: the feed does not say how the title
//! reads between entries. The stored reciprocal of each segment's length
//! is what a linear blend over the segment needs, so [`KeyframeProperty::evaluate`]
//! blends linearly between the two entries around the time and holds the
//! first and last values outside them.
//!
//! The draw-variable texture ([`KeyframeTexture`], +0x388 of a particle
//! rule) is 4 rows of 16 RGBA16F samples at a 256-byte pitch in the
//! graphics segment, read by the sprite vertex program and the CPU
//! batches' pre-render (the evaluator's feed 55). It is not the
//! behaviours' curves: on the steam and fire examples its rows stay
//! constant where the size and colour curves change (measured). The
//! behaviours' own curve texture (+0x1b8) exists only on the GPU-
//! simulated rules; the title evaluates the CPU rules' keyframes on the
//! CPU. It is kept as stored.

use super::resource::Resource;

/// Bytes of a keyframe property.
pub const KEYFRAME_PROPERTY_SIZE: usize = 0x40;
/// Where a keyframe property's entry array lies.
const ENTRIES: usize = 0x10;
/// Where its property's name hash lies, and its copy.
pub const PROPERTY_HASH: usize = 0x30;
const PROPERTY_HASH_COPY: usize = 0x34;
/// Bytes of an entry.
const ENTRY_SIZE: usize = 0x20;
const ENTRY_TIME: usize = 0x0;
const ENTRY_INVERSE_STEP: usize = 0x4;
const ENTRY_RAW: usize = 0x8;
const ENTRY_VALUE: usize = 0x10;
/// Entries a property has at most (the counts seen are a handful).
const MAX_ENTRIES: usize = 256;

/// One entry of a keyframe property.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe {
    /// When it holds: normalised particle life for a particle rule's
    /// behaviours, effect time or evolution for the effect and emitter
    /// rules (inferred).
    pub time: f32,
    /// One over the time since the entry before (0 on the first).
    pub inverse_step: f32,
    /// The two words at +8, seen zero; kept raw.
    pub raw: [u32; 2],
    /// The value: x the least and y the greatest of a scalar.
    pub value: [f32; 4],
}

/// A keyframe property: its name hash and its entries.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeProperty {
    /// The hash of the property's name (`properties.rs`).
    pub hash: u32,
    pub entries: Vec<Keyframe>,
}

impl KeyframeProperty {
    /// The value at `time`: linear between the entries around it, the
    /// first or last value outside them, zero without entries. Linear is
    /// inferred (see the module's comment).
    pub fn evaluate(&self, time: f32) -> [f32; 4] {
        let (Some(first), Some(last)) = (self.entries.first(), self.entries.last()) else {
            return [0.0; 4];
        };
        if time <= first.time {
            return first.value;
        }
        if time >= last.time {
            return last.value;
        }
        let next = self.entries.iter().position(|e| e.time >= time).unwrap_or(self.entries.len() - 1);
        let (before, after) = (&self.entries[next - 1], &self.entries[next]);
        let span = after.time - before.time;
        let inverse = if after.inverse_step > 0.0 { after.inverse_step } else if span > 0.0 { 1.0 / span } else { 0.0 };
        let blend = ((time - before.time) * inverse).clamp(0.0, 1.0);
        std::array::from_fn(|k| before.value[k] + (after.value[k] - before.value[k]) * blend)
    }

    /// A scalar's least and greatest value at `time` (x and y).
    pub fn range(&self, time: f32) -> (f32, f32) {
        let value = self.evaluate(time);
        (value[0], value[1])
    }

    /// Whether it has no entries (the rule leaves the property unused).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The name hash of the keyframe property at `at`, if both copies agree
/// and it is not zero (what tells a property from the fields after it).
pub fn property_hash(resource: &Resource, at: usize) -> Option<u32> {
    let hash = resource.u32(at + PROPERTY_HASH)?;
    (hash != 0 && resource.u32(at + PROPERTY_HASH_COPY)? == hash).then_some(hash)
}

/// Whether the keyframe property at `at` has a non-empty entry array
/// that lies in the image.
pub fn has_entries(resource: &Resource, at: usize) -> bool {
    resource.array(at + ENTRIES).is_some_and(|(_, count)| count > 0 && count <= MAX_ENTRIES)
}

/// The keyframe property at `at`.
pub fn read(resource: &Resource, at: usize) -> Option<KeyframeProperty> {
    let hash = resource.u32(at + PROPERTY_HASH)?;
    Some(KeyframeProperty { hash, entries: read_entries(resource, at + ENTRIES)? })
}

/// The entries of the array (pointer, count, capacity) at `at`: a
/// keyframe property's, or an evolved curve's (`evolution.rs`).
pub fn read_entries(resource: &Resource, at: usize) -> Option<Vec<Keyframe>> {
    let (start, count) = resource.array(at)?;
    if count > MAX_ENTRIES {
        return None;
    }
    (0..count).map(|k| entry(resource, start + ENTRY_SIZE * k)).collect()
}

fn entry(resource: &Resource, at: usize) -> Option<Keyframe> {
    Some(Keyframe {
        time: resource.f32(at + ENTRY_TIME)?,
        inverse_step: resource.f32(at + ENTRY_INVERSE_STEP)?,
        raw: [resource.u32(at + ENTRY_RAW)?, resource.u32(at + ENTRY_RAW + 4)?],
        value: resource.floats(at + ENTRY_VALUE)?,
    })
}

/// `count` keyframe properties side by side from `at`.
pub fn read_run(resource: &Resource, at: usize, count: usize) -> Option<Vec<KeyframeProperty>> {
    (0..count).map(|k| read(resource, at + KEYFRAME_PROPERTY_SIZE * k)).collect()
}

/// Rows of the draw-variable texture.
pub const TEXTURE_ROWS: usize = 4;
/// Samples in a row.
pub const TEXTURE_SAMPLES: usize = 16;
/// Texels from one row's start to the next's: rows lie 256 bytes apart,
/// the second half of each zero (the evaluator's feed 55, measured).
pub const TEXTURE_ROW_PITCH: usize = 32;
/// The buffer record's element count, element size and data pointer
/// (`image.rs`: count +8, element size +0xc, pointer +0x18).
const TEXTURE_COUNT: usize = 0x8;
const TEXTURE_ELEMENT: usize = 0xc;
const TEXTURE_DATA: usize = 0x18;

/// A particle rule's draw-variable texture (+0x388): 4 rows of 16
/// RGBA16F samples at a 256-byte pitch, as the half floats are stored.
/// The sprite vertex program and the CPU batches' pre-render read it
/// (the evaluator's feed 55, read); it is not the behaviours' curves,
/// which the CPU-simulated rules keep as keyframes alone. What its 13
/// values mean is not known.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeTexture {
    /// Row-major, four halves a sample.
    pub halves: Vec<[u16; 4]>,
}

impl KeyframeTexture {
    /// Sample `sample` of row `row`, as floats.
    pub fn texel(&self, row: usize, sample: usize) -> Option<[f32; 4]> {
        if row >= TEXTURE_ROWS || sample >= TEXTURE_SAMPLES {
            return None;
        }
        let halves = self.halves.get(row * TEXTURE_ROW_PITCH + sample)?;
        Some(halves.map(crate::pixels::half_to_f32))
    }

    /// Row `row` at normalised age `age` (0..1): linear between the
    /// two samples around it, sample k standing at k / 15. How the GPU
    /// reads a row is not known; this is the plain reading (inferred).
    pub fn sample(&self, row: usize, age: f32) -> Option<[f32; 4]> {
        let place = age.clamp(0.0, 1.0) * (TEXTURE_SAMPLES - 1) as f32;
        let low = place.floor() as usize;
        let high = (low + 1).min(TEXTURE_SAMPLES - 1);
        let (a, b) = (self.texel(row, low)?, self.texel(row, high)?);
        let blend = place - low as f32;
        Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * blend))
    }
}

/// The draw-variable texture whose buffer record is at `at`: its count
/// (128) is one row's bytes, the data four rows at the pitch (1,024
/// bytes, read as 128 texels of 8 bytes).
pub fn read_texture(resource: &Resource, at: usize) -> Option<KeyframeTexture> {
    let count = resource.u32(at + TEXTURE_COUNT)? as usize;
    let element = usize::from(resource.u16(at + TEXTURE_ELEMENT)?);
    if count != TEXTURE_SAMPLES * 8 || element != 8 {
        return None;
    }
    let data = resource.pointer(at + TEXTURE_DATA)?;
    let bytes = resource.bytes(data, TEXTURE_ROWS * TEXTURE_ROW_PITCH * element)?;
    let halves = bytes
        .chunks_exact(8)
        .map(|texel| std::array::from_fn(|k| u16::from_le_bytes([texel[2 * k], texel[2 * k + 1]])))
        .collect();
    Some(KeyframeTexture { halves })
}
