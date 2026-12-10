//! A tree's branch records: what its wind program bends it by, branch
//! by branch from the root (the evaluator's feeds 60 and 62).
//!
//! Each tree model has its own metadata file (`#mt`, PSIN) in `data.rpf`'s
//! nested archive of them, named by the model's own 64-bit name hash
//! (`rpf9::name_hash64` of its name without the extension). The model
//! holds only the link: its vertices' colour red is the branch index.
//!
//! The file's root object sits at 0x30: the branch count N, a capacity,
//! a pointer to the branches, and the whole tree's own entry embedded at
//! 0x40; the N branch entries follow it, 0x70 bytes each (the evaluator's
//! converter reads them so, and its output matches the title's GPU buffer
//! on all 30 trees in the memory dump: 1,826 of 1,826 records).
//!
//! The title uploads one 80-byte record per entry ([`Branch::record`]):
//! the branches in order, then the whole tree. This module converts as
//! the title does (measured against that buffer: the length's half float
//! rounded toward zero, the pivot through a general 3×3 inverse).

/// Where the root object lies in the file.
const ROOT: usize = 0x30;
/// The root's branch count.
const ROOT_COUNT: usize = 0x0;
/// Where the whole tree's entry lies (embedded in the root, +0x10).
const FIRST_ENTRY: usize = ROOT + 0x10;
/// Bytes of one stored entry (structure 5a236345).
pub const ENTRY_SIZE: usize = 0x70;
/// Bytes of one record as the title's wind program reads it.
pub const RECORD_SIZE: usize = 80;
/// Branch counts seen are 2 to 254; more is taken for a bad file.
const MOST_BRANCHES: usize = 1024;

// The stored entry's fields.
const LEVEL: usize = 0x00;
const PATH: usize = 0x04;
const ATTACH: usize = 0x0c;
const LENGTH: usize = 0x10;
const PROFILE: usize = 0x14;
const CURVE_HALVES: usize = 0x18;
const GAIN: usize = 0x24;
const AXIS_A: usize = 0x28;
const AXIS_B: usize = 0x34;
const TO_BRANCH: usize = 0x40;

/// The shortest length a record states: a whole tree's entry stores 0
/// and the title writes this instead (measured).
const SHORTEST: f32 = 0.1;

/// One stored branch entry, its fields as the file holds them.
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    /// How many ancestors it has (0 for the whole tree).
    pub level: u32,
    /// Byte k: the entry index of its ancestor at level k, root first.
    pub path: [u8; 8],
    /// Two half floats: where it sits on its parent (0..1) and its wind
    /// weight (the evaluator's feed 60).
    pub attach: [u8; 4],
    /// Its length in metres.
    pub length: f32,
    /// The bend profile, 0 to 7 (picks the curve's constants).
    pub profile: u32,
    /// Six half floats: the wind-speed range of the curve lookup, two
    /// noise scroll speeds (× 0.01), the amplitude range (calm, windy).
    pub curve: [u8; 12],
    /// The steady push's gain, a half float.
    pub gain: u16,
    /// Its x and y axes in its parent's rest frame (the root's in model
    /// space); its direction is their cross product.
    pub axis_a: [f32; 3],
    pub axis_b: [f32; 3],
    /// Model space to the branch's frame, rows first (a rotation, with a
    /// scale on x and y on some).
    pub to_branch: [[f32; 4]; 3],
}

/// A tree's branches as its file stores them: the whole tree's entry
/// first, then its branches.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeBranches {
    pub whole_tree: Branch,
    pub branches: Vec<Branch>,
}

impl TreeBranches {
    /// The records the title's wind program reads, in its order: the
    /// branches, then the whole tree (N + 1 records).
    pub fn records(&self) -> Vec<[u8; RECORD_SIZE]> {
        self.branches.iter().chain(std::iter::once(&self.whole_tree)).map(Branch::record).collect()
    }
}

/// The branches of the metadata file `bytes`; `None` if it is not one.
pub fn read(bytes: &[u8]) -> Option<TreeBranches> {
    let count = u32_at(bytes, ROOT + ROOT_COUNT)? as usize;
    if count > MOST_BRANCHES {
        return None;
    }
    let entry = |k: usize| read_entry(bytes.get(FIRST_ENTRY + k * ENTRY_SIZE..FIRST_ENTRY + (k + 1) * ENTRY_SIZE)?);
    let whole_tree = entry(0)?;
    let branches = (1..=count).map(entry).collect::<Option<Vec<_>>>()?;
    Some(TreeBranches { whole_tree, branches })
}

fn read_entry(e: &[u8]) -> Option<Branch> {
    let floats = |at: usize| -> Option<[f32; 3]> { Some([f32_at(e, at)?, f32_at(e, at + 4)?, f32_at(e, at + 8)?]) };
    let row = |r: usize| -> Option<[f32; 4]> {
        let at = TO_BRANCH + r * 16;
        Some([f32_at(e, at)?, f32_at(e, at + 4)?, f32_at(e, at + 8)?, f32_at(e, at + 12)?])
    };
    Some(Branch {
        level: u32_at(e, LEVEL)?,
        path: e.get(PATH..PATH + 8)?.try_into().ok()?,
        attach: e.get(ATTACH..ATTACH + 4)?.try_into().ok()?,
        length: f32_at(e, LENGTH)?,
        profile: u32_at(e, PROFILE)?,
        curve: e.get(CURVE_HALVES..CURVE_HALVES + 12)?.try_into().ok()?,
        gain: u16::from_le_bytes(e.get(GAIN..GAIN + 2)?.try_into().ok()?),
        axis_a: floats(AXIS_A)?,
        axis_b: floats(AXIS_B)?,
        to_branch: [row(0)?, row(1)?, row(2)?],
    })
}

impl Branch {
    /// The 80-byte record the title's wind program reads (feed 60's
    /// layout):
    ///
    /// - +0 the level, the profile << 8 and the length (at least 0.1) as
    ///   a half float << 16;
    /// - +4 the path, +12 the attach halves, +16 the curve halves;
    /// - +28 the gain widened to a float;
    /// - +32 axis A, +44 axis B;
    /// - +56 the pivot in model space, +68 the branch's direction in
    ///   model space over its length.
    pub fn record(&self) -> [u8; RECORD_SIZE] {
        let length = self.length.max(SHORTEST);
        let (pivot, direction) = self.pivot_and_direction(length);
        let mut out = [0u8; RECORD_SIZE];
        let head = (self.level & 0xff) | ((self.profile & 0xff) << 8) | (u32::from(half_toward_zero(length)) << 16);
        out[0..4].copy_from_slice(&head.to_le_bytes());
        out[4..12].copy_from_slice(&self.path);
        out[12..16].copy_from_slice(&self.attach);
        out[16..28].copy_from_slice(&self.curve);
        out[28..32].copy_from_slice(&crate::pixels::half_to_f32(self.gain).to_le_bytes());
        let floats = self.axis_a.iter().chain(&self.axis_b).chain(&pivot).chain(&direction);
        for (k, value) in floats.enumerate() {
            out[32 + 4 * k..36 + 4 * k].copy_from_slice(&value.to_le_bytes());
        }
        out
    }

    /// The branch frame's origin in model space (−R⁻¹ t) and its z axis
    /// in model space over `length` (R⁻¹ (0, 0, 1) / length). A general
    /// inverse, not the transpose: some frames scale x and y, and the
    /// transpose put those pivots off by up to half a metre (measured).
    /// A singular frame gives NaN, as in the title.
    fn pivot_and_direction(&self, length: f32) -> ([f32; 3], [f32; 3]) {
        let rotation = self.to_branch.map(|row| [row[0], row[1], row[2]]);
        let shift = self.to_branch.map(|row| row[3]);
        let Some(inverse) = inverse3(rotation) else {
            return ([f32::NAN; 3], [f32::NAN; 3]);
        };
        let pivot = std::array::from_fn(|i| -(inverse[i][0] * shift[0] + inverse[i][1] * shift[1] + inverse[i][2] * shift[2]));
        let direction = std::array::from_fn(|i| inverse[i][2] / length);
        (pivot, direction)
    }
}

/// The inverse of a 3×3 matrix (rows first), by cofactors in double
/// precision; `None` if it is singular.
fn inverse3(m: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let a = m.map(|row| row.map(f64::from));
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        a[r1][c1] * a[r2][c2] - a[r1][c2] * a[r2][c1]
    };
    let determinant = a[0][0] * cofactor(0, 0) + a[0][1] * cofactor(0, 1) + a[0][2] * cofactor(0, 2);
    if determinant == 0.0 || !determinant.is_finite() {
        return None;
    }
    // The inverse is the transposed cofactor matrix over the determinant.
    Some(std::array::from_fn(|i| std::array::from_fn(|j| (cofactor(j, i) / determinant) as f32)))
}

/// `value` as a half float, rounded toward zero, as the title converts
/// the branch length (round-to-nearest was one step high on 25 of the
/// mahogany's 55 lengths, measured). Too large for a half: the largest
/// finite one (toward zero); infinities and NaN kept.
pub fn half_toward_zero(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let magnitude = bits & 0x7fff_ffff;
    if magnitude > 0x7f80_0000 {
        return sign | 0x7e00;
    }
    if magnitude == 0x7f80_0000 {
        return sign | 0x7c00;
    }
    let exponent = ((magnitude >> 23) as i32) - 127 + 15;
    let mantissa = magnitude & 0x7f_ffff;
    if exponent >= 31 {
        return sign | 0x7bff;
    }
    if exponent <= 0 {
        // A half's subnormal: (1.m) 2^(e - 15) in units of 2^-24.
        if exponent < -10 {
            return sign;
        }
        return sign | ((mantissa | 0x80_0000) >> (14 - exponent)) as u16;
    }
    sign | ((exponent as u16) << 10) | (mantissa >> 13) as u16
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

#[cfg(test)]
mod tests;
