//! A fragment's physics: what a breakable or movable model (`#ft`)
//! weighs and collides as, piece by piece.
//!
//! From the fragment's root: +0x10 a pointer to its archetype, +0x28 a
//! pointer to its children (80 bytes each), +0x36 the number of children
//! (16 bits). The archetype: +0x20 a pointer to its bound (a composite,
//! one child bound per piece, `bounds.rs`), +0x40 the principal moments
//! of inertia and +0x4c the mass in kilograms (the four floats at +0x50
//! are their inverses), +0x60 the gravity factor, the highest speed and
//! spin, the buoyancy factor, +0x70 six damping vectors (linear and
//! angular, each a constant, a speed and a squared-speed term). A child:
//! +0x00 its turn (a quaternion x, y, z, w), +0x10 its place, +0x20 its
//! moments of inertia and +0x2c its mass, +0x30 a pointer to its bound,
//! +0x38 its type and +0x40 its include bits, +0x48 its group and +0x4a
//! its number (16 bits each).
//!
//! The groups (what breaks off together) lie in place at +0x20 of the
//! root, 0x70 bytes each, their number at +0x34 (16 bits): +0x08 the
//! hash of the group's name, +0x10 its bone (a number into the
//! drawable's skeleton, whose vertices the group's pieces carry: the
//! skin's bone numbers or the rigid bones of the drawable's meshes),
//! +0x16 its parent group (0xffff: none),
//! +0x1a its first piece and +0x1c the piece after its last, +0x28 its
//! strength as a half float (-1: it never breaks off). The halves after
//! the strength (force carried up and down, joint stiffness, the soft
//! angles' limits) are not read.

use crate::bounds::{self, Bound};
use crate::model::{pointer, u16_at, u32_at, u64_at};

/// The most pieces a fragment is believed to have.
const MAX_CHILDREN: usize = 4096;

/// A piece of a fragment.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Its turn (x, y, z, w) and place in the fragment.
    pub rotation: [f32; 4],
    pub position: [f32; 3],
    /// Its principal moments of inertia and its mass, kilograms.
    pub inertia: [f32; 3],
    pub mass: f32,
    /// What it collides as.
    pub bound: Option<Bound>,
    pub type_flags: u64,
    pub include_flags: u64,
    /// The group it breaks off with.
    pub group: u16,
}

/// A group of pieces that breaks off together.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The hash of its name.
    pub name: u32,
    /// Its bone in the drawable's skeleton: the vertices that move with
    /// it.
    pub bone: u16,
    /// The group it hangs on; `None` for the root.
    pub parent: Option<u16>,
    /// Its pieces, by number.
    pub pieces: std::ops::Range<u16>,
    /// How hard it holds on (the title's units; below 0 it never breaks).
    pub strength: f32,
}

/// A fragment's physics.
#[derive(Debug, Clone, PartialEq)]
pub struct Physics {
    /// Its whole bound (a composite of the pieces' bounds).
    pub bound: Option<Bound>,
    /// Its principal moments of inertia and mass, kilograms.
    pub inertia: [f32; 3],
    pub mass: f32,
    /// How strongly gravity pulls it (1 as usual).
    pub gravity_factor: f32,
    /// Its highest speed (m/s) and spin (radians a second).
    pub max_speed: f32,
    pub max_spin: f32,
    /// How strongly water lifts it.
    pub buoyancy_factor: f32,
    /// Damping: linear then angular, each a constant, a term by the speed
    /// and one by its square (x, y, z each).
    pub damping: [[f32; 3]; 6],
    /// Its pieces.
    pub pieces: Vec<Piece>,
    /// Its groups.
    pub groups: Vec<Group>,
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits).filter(|v| v.is_finite())
}

fn floats<const N: usize>(bytes: &[u8], at: usize) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (k, v) in out.iter_mut().enumerate() {
        *v = f32_at(bytes, at + 4 * k)?;
    }
    Some(out)
}

/// The physics of the fragment whose image's system segment is `bytes`
/// (its root at 0); `None` where it has none that reads.
pub fn read(bytes: &[u8]) -> Option<Physics> {
    let archetype = pointer(bytes, 0x10)?;
    let mass = f32_at(bytes, archetype + 0x4c)?;
    if mass <= 0.0 {
        return None;
    }
    let [gravity_factor, max_speed, max_spin, buoyancy_factor] = floats(bytes, archetype + 0x60)?;
    let mut damping = [[0.0; 3]; 6];
    for (k, d) in damping.iter_mut().enumerate() {
        *d = floats(bytes, archetype + 0x70 + 16 * k)?;
    }
    Some(Physics {
        bound: pointer(bytes, archetype + 0x20).and_then(|at| bounds::read(bytes, at)),
        inertia: floats(bytes, archetype + 0x40)?,
        mass,
        gravity_factor,
        max_speed,
        max_spin,
        buoyancy_factor,
        damping,
        pieces: pieces(bytes).unwrap_or_default(),
        groups: groups(bytes).unwrap_or_default(),
    })
}

/// A half float (IEEE 754 binary16) as a float.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * fraction * 2f32.powi(-24),
        31 => sign * f32::INFINITY,
        _ => sign * (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    }
}

fn groups(bytes: &[u8]) -> Option<Vec<Group>> {
    let at = pointer(bytes, 0x20)?;
    let count = usize::from(u16_at(bytes, 0x34)?).min(MAX_CHILDREN);
    (0..count)
        .map(|i| {
            let g = at + 0x70 * i;
            let parent = u16_at(bytes, g + 0x16)?;
            Some(Group {
                name: u32_at(bytes, g + 0x08)?,
                bone: u16_at(bytes, g + 0x10)?,
                parent: (parent != u16::MAX).then_some(parent),
                pieces: u16_at(bytes, g + 0x1a)?..u16_at(bytes, g + 0x1c)?,
                strength: half(u16_at(bytes, g + 0x28)?),
            })
        })
        .collect()
}

fn pieces(bytes: &[u8]) -> Option<Vec<Piece>> {
    let list = pointer(bytes, 0x28)?;
    let count = usize::from(u16_at(bytes, 0x36)?).min(MAX_CHILDREN);
    (0..count).map(|i| piece(bytes, list + 80 * i)).collect()
}

fn piece(bytes: &[u8], at: usize) -> Option<Piece> {
    Some(Piece {
        rotation: floats(bytes, at)?,
        position: floats(bytes, at + 0x10)?,
        inertia: floats(bytes, at + 0x20)?,
        mass: f32_at(bytes, at + 0x2c)?,
        bound: pointer(bytes, at + 0x30).and_then(|b| bounds::read(bytes, b)),
        type_flags: u64_at(bytes, at + 0x38)?,
        include_flags: u64_at(bytes, at + 0x40)?,
        group: u16_at(bytes, at + 0x48)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::SYSTEM_BASE;

    fn put(bytes: &mut [u8], at: usize, data: &[u8]) {
        bytes[at..at + data.len()].copy_from_slice(data);
    }

    fn floats_into(bytes: &mut [u8], at: usize, values: &[f32]) {
        for (k, v) in values.iter().enumerate() {
            put(bytes, at + 4 * k, &v.to_le_bytes());
        }
    }

    /// A fragment of one piece: a box bound turned about y; two groups,
    /// the second hanging on the first with a strength of 100.
    fn sample() -> Vec<u8> {
        let mut b = vec![0u8; 0x800];
        put(&mut b, 0x20, &(SYSTEM_BASE + 0x600).to_le_bytes());
        put(&mut b, 0x34, &2u16.to_le_bytes());
        put(&mut b, 0x616, &[0xff, 0xff, 1, 0, 0, 0, 1, 0]);
        put(&mut b, 0x628, &0xbc00u16.to_le_bytes());
        put(&mut b, 0x678, &0x1234_5678u32.to_le_bytes());
        put(&mut b, 0x680, &3u16.to_le_bytes());
        put(&mut b, 0x686, &[0, 0, 0, 0, 1, 0, 1, 0]);
        put(&mut b, 0x698, &0x5640u16.to_le_bytes());
        put(&mut b, 0x10, &(SYSTEM_BASE + 0x100).to_le_bytes());
        put(&mut b, 0x28, &(SYSTEM_BASE + 0x300).to_le_bytes());
        put(&mut b, 0x36, &1u16.to_le_bytes());
        floats_into(&mut b, 0x140, &[0.5, 0.25, 0.75, 4.0]);
        floats_into(&mut b, 0x160, &[1.0, 150.0, 6.5, 1.0]);
        for k in 0..6 {
            floats_into(&mut b, 0x170 + 16 * k, &[0.02, 0.02, 0.01]);
        }
        floats_into(&mut b, 0x300, &[0.0, 0.6, 0.0, 0.8, 0.0, 0.0, 0.01, 0.0, 0.75, 0.25, 0.5, 4.0]);
        put(&mut b, 0x330, &(SYSTEM_BASE + 0x400).to_le_bytes());
        put(&mut b, 0x338, &0x3e_u64.to_le_bytes());
        put(&mut b, 0x348, &[2, 0, 7, 0]);
        b[0x410] = bounds::KIND_BOX;
        floats_into(&mut b, 0x420, &[0.01, 0.06, 0.04]);
        floats_into(&mut b, 0x430, &[-0.01, -0.06, -0.04]);
        b
    }

    #[test]
    fn a_fragment_gives_its_mass_inertia_damping_and_pieces() {
        let physics = read(&sample()).expect("reads");
        assert_eq!(physics.mass, 4.0);
        assert_eq!(physics.inertia, [0.5, 0.25, 0.75]);
        assert_eq!((physics.gravity_factor, physics.max_speed), (1.0, 150.0));
        assert_eq!(physics.damping[5], [0.02, 0.02, 0.01]);
        assert_eq!(physics.pieces.len(), 1);
        let piece = &physics.pieces[0];
        assert_eq!((piece.position, piece.mass, piece.group, piece.type_flags), ([0.0, 0.0, 0.01], 4.0, 2, 0x3e));
        assert_eq!(piece.bound.as_ref().map(|b| b.kind), Some(bounds::KIND_BOX));
        assert_eq!(physics.groups.len(), 2);
        assert_eq!((physics.groups[0].parent, physics.groups[0].strength), (None, -1.0));
        let second = &physics.groups[1];
        assert_eq!((second.name, second.bone, second.parent, second.pieces.clone(), second.strength), (0x1234_5678, 3, Some(0), 1..1, 100.0));
    }

    #[test]
    fn half_floats_read() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0x3400), 0.25);
        assert_eq!(half(0x63d0), 1000.0);
        assert_eq!(half(0xbc00), -1.0);
    }

    #[test]
    fn a_fragment_without_mass_has_no_physics() {
        let mut bytes = sample();
        floats_into(&mut bytes, 0x14c, &[0.0]);
        assert!(read(&bytes).is_none());
    }
}
