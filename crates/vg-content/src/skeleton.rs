//! A drawable's skeleton, where it has one: the bones with their names,
//! parents and places in the model's space.
//!
//! A drawable's pointer at +0x18 (`model.rs`) leads to its skeleton, 0
//! without one. The skeleton: +0x28 a pointer to the bones, +0x40 a
//! pointer to one signed 16-bit parent number per bone (-1 for a root),
//! +0x60 a 64-bit number that is the same for skeletons of the same bones
//! (shared by a body and the parts made for it), +0x6c the number of
//! bones. A bone is 0x50 bytes: its turn against its parent as a
//! quaternion (x, y, z, w) at +0x00, its place in the parent's space at
//! +0x10, its scale at +0x20, a pointer to its name at +0x30.
//!
//! Read off the people, animals and vehicles of the dump: a human head
//! has a face rig of some 43 bones, a garment a handful of its own, an
//! animal's body skeleton 100 to 200, the physics shapes of a character
//! the main joints at the origin.
//!
//! A bone's name is packed text, not aligned: its pointer may point at
//! any byte (read as unaligned; an aligned-only read left most names of
//! a vehicle's 292 bones out). The bone record repeats the parent at
//! +0x46 (and the next sibling at +0x44), the same numbers as the
//! skeleton's array; the places chained through them stand where the
//! parts they carry are (a vehicle's wheels at its four corners).

use crate::model::{pointer, u16_at, u64_at};

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: Option<String>,
    pub parent: Option<usize>,
    /// Where it stands in the model's space.
    pub at: [f32; 3],
    /// Its turn in the model's space, a quaternion (x, y, z, w).
    pub turn: [f32; 4],
}

impl Bone {
    /// The bone's frame in the model's space: rows of a 3 by 4 matrix
    /// (a point of the bone's space to the model's).
    pub fn matrix(&self) -> [[f32; 4]; 3] {
        let [x, y, z, w] = self.turn;
        let r = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
        ];
        std::array::from_fn(|i| [r[i][0], r[i][1], r[i][2], self.at[i]])
    }
}

impl Skeleton {
    /// The bone named `name` (case as written), if there is one.
    pub fn find(&self, name: &str) -> Option<&Bone> {
        self.bones.iter().find(|b| b.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
    }
}

/// Text the pointer at `at` leads to, wherever in the segment it points
/// (bone names are packed, not aligned).
fn packed_text(system: &[u8], at: usize) -> Option<String> {
    let value = u64_at(system, at)?;
    let start = usize::try_from(value.checked_sub(crate::image::SYSTEM_BASE)?).ok()?;
    let rest = system.get(start..(start + 256).min(system.len()))?;
    let end = rest.iter().position(|&b| b == 0)?;
    let text = std::str::from_utf8(&rest[..end]).ok()?;
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic())).then(|| text.to_owned())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
    /// The same for skeletons of the same bones.
    pub signature: u64,
}

const BONE: usize = 0x50;
/// More bones than this is no skeleton.
const MOST: usize = 2048;

/// The skeleton of the drawable at `drawable`: where it lies, its
/// number of bones and its signature, if it has one that reads.
pub fn head(system: &[u8], drawable: usize) -> Option<(usize, usize, u64)> {
    let at = pointer(system, drawable + 0x18)?;
    let count = usize::from(u16_at(system, at + 0x6c)?);
    let bones = pointer(system, at + 0x28)?;
    let parents = pointer(system, at + 0x40)?;
    let fits = system.len() >= bones.checked_add(count * BONE)? && system.len() >= parents + 2 * count;
    (count > 0 && count <= MOST && fits).then(|| (at, count, u64_at(system, at + 0x60).unwrap_or(0)))
}

fn f32_at(bytes: &[u8], at: usize) -> f32 {
    bytes.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// `v` turned by the quaternion `q` (x, y, z, w).
fn turn(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let u = [q[0], q[1], q[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|c| c * 2.0);
    let ut = cross(u, t);
    std::array::from_fn(|i| v[i] + q[3] * t[i] + ut[i])
}

/// The quaternion `a` after `b`.
fn after(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// The skeleton of the drawable at `drawable` of the system segment
/// `system`, the bones placed by chaining each one's turn and place to
/// its parent's.
pub fn read(system: &[u8], drawable: usize) -> Option<Skeleton> {
    let (at, count, signature) = head(system, drawable)?;
    let bones = pointer(system, at + 0x28)?;
    let parents = pointer(system, at + 0x40)?;
    let mut local = Vec::with_capacity(count);
    for i in 0..count {
        let b = bones + i * BONE;
        let q: [f32; 4] = std::array::from_fn(|k| f32_at(system, b + 4 * k));
        let p: [f32; 3] = std::array::from_fn(|k| f32_at(system, b + 0x10 + 4 * k));
        let parent = u16_at(system, parents + 2 * i).map(|v| v as i16).filter(|&v| v >= 0 && (v as usize) < count && v as usize != i);
        let name = packed_text(system, b + 0x30);
        let sane = q.iter().chain(&p).all(|v| v.is_finite());
        local.push((if sane { q } else { [0.0, 0.0, 0.0, 1.0] }, if sane { p } else { [0.0; 3] }, parent.map(|v| v as usize), name));
    }
    // Places in the model's space, parents first however the bones are
    // ordered (a loop of parents leaves its bones where they are).
    let mut placed: Vec<Option<([f32; 4], [f32; 3])>> = vec![None; count];
    for _ in 0..count {
        let mut progress = false;
        for i in 0..count {
            if placed[i].is_some() {
                continue;
            }
            let (q, p, parent, _) = &local[i];
            let base = match parent {
                None => Some(([0.0, 0.0, 0.0, 1.0], [0.0; 3])),
                Some(n) => placed[*n],
            };
            if let Some((pq, pp)) = base {
                let moved = turn(pq, *p);
                placed[i] = Some((after(pq, *q), std::array::from_fn(|k| pp[k] + moved[k])));
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    let bones = local
        .into_iter()
        .zip(placed)
        .map(|((q, p, parent, name), placed)| Bone {
            name,
            parent,
            at: placed.map_or(p, |(_, at)| at),
            turn: placed.map_or(q, |(turn, _)| turn),
        })
        .collect();
    Some(Skeleton { bones, signature })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::synthetic::Builder;

    #[test]
    fn bones_are_placed_by_their_parents() {
        let mut b = Builder::default();
        let drawable = b.reserve(0xb0);
        let record = b.reserve(0x80);
        let bones = b.reserve(3 * BONE);
        let parents = b.reserve(6);
        b.point(drawable + 0x18, record);
        b.point(record + 0x28, bones);
        b.point(record + 0x40, parents);
        b.put(record + 0x60, &0xABCDu64.to_le_bytes());
        b.put(record + 0x6c, &3u16.to_le_bytes());
        // A root at (0, 0, 1) turned a quarter about z; a child one unit
        // along its parent's x; a grandchild one along the child's x.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let bone = |b: &mut Builder, n: usize, q: [f32; 4], p: [f32; 3], name: &str| {
            let at = bones + n * BONE;
            for (k, v) in q.iter().chain(&p).enumerate() {
                let off = if k < 4 { 4 * k } else { 0x10 + 4 * (k - 4) };
                b.put(at + off, &v.to_le_bytes());
            }
            let text = b.reserve(name.len() + 1);
            b.put(text, name.as_bytes());
            b.point(at + 0x30, text);
        };
        bone(&mut b, 0, [0.0, 0.0, s, s], [0.0, 0.0, 1.0], "root");
        bone(&mut b, 1, [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0], "arm");
        bone(&mut b, 2, [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0], "hand");
        for (i, p) in [-1i16, 0, 1].iter().enumerate() {
            b.put(parents + 2 * i, &p.to_le_bytes());
        }
        let image = b.finish();
        assert_eq!(head(&image.system, drawable).map(|h| (h.1, h.2)), Some((3, 0xABCD)));
        let skeleton = read(&image.system, drawable).unwrap();
        let names: Vec<_> = skeleton.bones.iter().map(|b| b.name.as_deref()).collect();
        assert_eq!(names, [Some("root"), Some("arm"), Some("hand")]);
        assert_eq!(skeleton.bones[2].parent, Some(1));
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(close(skeleton.bones[1].at, [0.0, 1.0, 1.0]), "{:?}", skeleton.bones[1].at);
        assert!(close(skeleton.bones[2].at, [0.0, 2.0, 1.0]));
        // Where +0x18 holds no pointer there is none.
        assert!(read(&image.system, record).is_none());
    }
}
