//! A head's compute scheme (`.#cps`): which face controls and named float
//! parameters fill its formula's input slots; and the head's face set-up
//! (`.#fc`), which names its schemes (the evaluator's feed, sections 1c
//! and F1).
//!
//! A `.#cps` is a memory image's system segment ([`layout`]): the
//! scheme's hash, its input entries (a control's hash and its track
//! kind's, 8 bytes each), a slot per input entry and its component count,
//! and its outputs: named float parameters (kind [`PARAMETER_KIND`], the
//! engine's float-parameter type) with their slots after the inputs'. The
//! face schemes have 82 entries, the first 78 the face's
//! `facialtranslation` controls with slots 0-77, then four parameters
//! without slots, and 75-77 parameters in slots 82 on: 157 or 159 slots,
//! the formula's inputs exactly. Layout READ; the slots' meaning from
//! their numbering and the sizes (inferred).

use std::collections::HashMap;

use crate::anim::rig::Controls;

/// Fields of a `.#cps` (READ off the bytes; arrays are pointers into the
/// system segment).
pub mod layout {
    /// The scheme's hash (and again at +0x14).
    pub const HASH: usize = 0x10;
    /// The entries: (name hash, kind hash) pairs, and their count.
    pub const ENTRIES: usize = 0x20;
    pub const ENTRY_COUNT: usize = 0x28;
    /// A `u16` slot per input, and the count of inputs.
    pub const SLOTS: usize = 0x30;
    pub const SLOT_COUNT: usize = 0x38;
    /// A byte per input: its components (1 or 2).
    pub const COMPONENTS: usize = 0x40;
    /// The outputs: count, (name hash, kind hash) pairs, a `u16` slot
    /// each, a byte each (5: the parameter type's code, inferred).
    pub const OUTPUT_COUNT: usize = 0x98;
    pub const OUTPUTS: usize = 0xa0;
    pub const OUTPUT_SLOTS: usize = 0xb0;
    pub const OUTPUT_TYPES: usize = 0xc0;
}

/// The kind hash of the engine's named float parameter (`{name hash,
/// kind, value}`, 12 bytes; READ in the executable's registration).
pub const PARAMETER_KIND: u32 = 0x8332_88fb;

/// More entries than any scheme holds: a file that states them does not
/// read.
const MOST_ENTRIES: usize = 4096;

/// A name and the kind of thing it names (both hashes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub name: u32,
    pub kind: u32,
}

/// A compute scheme read.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub hash: u32,
    /// Every entry, the inputs first.
    pub entries: Vec<Entry>,
    /// The slot of each of the first `slots.len()` entries.
    pub slots: Vec<u16>,
    pub components: Vec<u8>,
    pub outputs: Vec<Entry>,
    pub output_slots: Vec<u16>,
    pub output_types: Vec<u8>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Where the pointer at `at` points in the system segment (a byte array
/// may start at any byte, so no alignment is asked).
fn target(system: &[u8], at: usize) -> Option<usize> {
    let value = u64::from_le_bytes(system.get(at..at + 8)?.try_into().ok()?);
    let offset = value.checked_sub(crate::image::SYSTEM_BASE)?;
    usize::try_from(offset).ok().filter(|&to| to < system.len())
}

/// `count` entries from the array the pointer at `at` points to.
fn entries(system: &[u8], at: usize, count: usize) -> Option<Vec<Entry>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let start = target(system, at)?;
    (0..count)
        .map(|i| {
            Some(Entry {
                name: u32_at(system, start + 8 * i)?,
                kind: u32_at(system, start + 8 * i + 4)?,
            })
        })
        .collect()
}

/// `count` `u16`s from the array the pointer at `at` points to.
fn words(system: &[u8], at: usize, count: usize) -> Option<Vec<u16>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let start = target(system, at)?;
    let bytes = system.get(start..start + 2 * count)?;
    Some(
        bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect(),
    )
}

/// `count` bytes from the array the pointer at `at` points to.
fn bytes(system: &[u8], at: usize, count: usize) -> Option<Vec<u8>> {
    if count == 0 {
        return Some(Vec::new());
    }
    let start = target(system, at)?;
    system.get(start..start + count).map(<[u8]>::to_vec)
}

impl Scheme {
    /// The scheme in a `.#cps`'s system segment.
    pub fn read(system: &[u8]) -> Option<Scheme> {
        let count = |at: usize| {
            u32_at(system, at)
                .map(|c| c as usize)
                .filter(|&c| c <= MOST_ENTRIES)
        };
        let (entry_count, slot_count, output_count) = (
            count(layout::ENTRY_COUNT)?,
            count(layout::SLOT_COUNT)?,
            count(layout::OUTPUT_COUNT)?,
        );
        if slot_count > entry_count {
            return None;
        }
        Some(Scheme {
            hash: u32_at(system, layout::HASH)?,
            entries: entries(system, layout::ENTRIES, entry_count)?,
            slots: words(system, layout::SLOTS, slot_count)?,
            components: bytes(system, layout::COMPONENTS, slot_count)?,
            outputs: entries(system, layout::OUTPUTS, output_count)?,
            output_slots: words(system, layout::OUTPUT_SLOTS, output_count)?,
            output_types: bytes(system, layout::OUTPUT_TYPES, output_count)?,
        })
    }

    /// The slots the scheme fills: one past the highest it names.
    pub fn width(&self) -> usize {
        self.slots
            .iter()
            .chain(&self.output_slots)
            .map(|&s| usize::from(s) + 1)
            .max()
            .unwrap_or(0)
    }

    /// The slot vector `width` wide (the formula's inputs): each input
    /// control's first component from `controls` (a pair's second is not
    /// read: inferred; 78 + 4 + 77 = 159 leaves no room for it), each
    /// output parameter's value from `parameters`; 0 where they say
    /// nothing (the parameters' source in the title is not decoded).
    pub fn slot_vector(
        &self,
        controls: &Controls,
        parameters: &HashMap<u32, f32>,
        width: usize,
    ) -> Vec<f32> {
        let mut out = vec![0.0f32; width];
        for (entry, &slot) in self.entries.iter().zip(&self.slots) {
            let value = if entry.kind == PARAMETER_KIND {
                parameters.get(&entry.name).copied()
            } else {
                controls.get(&entry.name).map(|c| c[0])
            };
            if let (Some(value), Some(v)) = (value, out.get_mut(usize::from(slot))) {
                *v = value;
            }
        }
        for (entry, &slot) in self.outputs.iter().zip(&self.output_slots) {
            if let (Some(value), Some(v)) =
                (parameters.get(&entry.name), out.get_mut(usize::from(slot)))
            {
                *v = *value;
            }
        }
        out
    }
}

/// The `.#fc`'s first section: a `PSIN` header of 16 bytes (its tag, its
/// size as a big-endian word, two words), then the face set-up's one
/// structure.
pub mod setup {
    pub const TAG: &[u8; 4] = b"PSIN";
    pub const SIZE: usize = 0x04;
    pub const HEADER: usize = 0x10;
}

/// The hashes a head's `.#fc` may name its schemes by, in its order:
/// every aligned word of its `PSIN` section's data that is neither 0 nor
/// a fill pattern (repeated bytes). The structure's fields are not
/// decoded (the head's own name hash sits at +0x30 of the file, and up to
/// eight scheme hashes about it: MEASURED), so the caller keeps those
/// that name a scheme it has (inferred).
pub fn named_schemes(fc: &[u8]) -> Vec<u32> {
    if fc.get(..4) != Some(setup::TAG.as_slice()) {
        return Vec::new();
    }
    let size = fc
        .get(setup::SIZE..setup::SIZE + 4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let end = size.min(fc.len());
    let mut out = Vec::new();
    for at in (setup::HEADER..end.saturating_sub(3)).step_by(4) {
        let word = u32::from_le_bytes([fc[at], fc[at + 1], fc[at + 2], fc[at + 3]]);
        let fill = word.to_le_bytes().iter().all(|&b| b == word as u8);
        if !fill && !out.contains(&word) {
            out.push(word);
        }
    }
    out
}

/// Writes schemes for tests in the stored layout.
#[cfg(test)]
pub(super) mod synthetic {
    use super::*;
    use crate::image::SYSTEM_BASE;

    /// A `.#cps` system segment of `scheme`.
    pub fn system(scheme: &Scheme) -> Vec<u8> {
        let mut out = vec![0u8; 0xd0];
        let put = |out: &mut Vec<u8>, at: usize, bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes)
        };
        let append = |out: &mut Vec<u8>, pointer_at: usize, bytes: &[u8]| {
            let at = out.len().next_multiple_of(16);
            out.resize(at, 0);
            out.extend_from_slice(bytes);
            out[pointer_at..pointer_at + 8]
                .copy_from_slice(&(SYSTEM_BASE + at as u64).to_le_bytes());
        };
        let pairs = |list: &[Entry]| {
            list.iter()
                .flat_map(|e| [e.name.to_le_bytes(), e.kind.to_le_bytes()].concat())
                .collect::<Vec<u8>>()
        };
        put(&mut out, layout::HASH, &scheme.hash.to_le_bytes());
        put(
            &mut out,
            layout::ENTRY_COUNT,
            &(scheme.entries.len() as u32).to_le_bytes(),
        );
        put(
            &mut out,
            layout::SLOT_COUNT,
            &(scheme.slots.len() as u32).to_le_bytes(),
        );
        put(
            &mut out,
            layout::OUTPUT_COUNT,
            &(scheme.outputs.len() as u32).to_le_bytes(),
        );
        append(&mut out, layout::ENTRIES, &pairs(&scheme.entries));
        append(
            &mut out,
            layout::SLOTS,
            &scheme
                .slots
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        append(&mut out, layout::COMPONENTS, &scheme.components);
        append(&mut out, layout::OUTPUTS, &pairs(&scheme.outputs));
        append(
            &mut out,
            layout::OUTPUT_SLOTS,
            &scheme
                .output_slots
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        append(&mut out, layout::OUTPUT_TYPES, &scheme.output_types);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTROL: u32 = 0x1111_0000;
    const TRACK: u32 = 0x4444_0000;

    fn scheme() -> Scheme {
        Scheme {
            hash: 0xabcd_0001,
            entries: vec![
                Entry {
                    name: CONTROL,
                    kind: TRACK,
                },
                Entry {
                    name: CONTROL + 1,
                    kind: TRACK,
                },
                Entry {
                    name: 0x2222_0000,
                    kind: PARAMETER_KIND,
                },
            ],
            slots: vec![1, 0],
            components: vec![1, 2],
            outputs: vec![
                Entry {
                    name: 0x2222_0000,
                    kind: PARAMETER_KIND,
                },
                Entry {
                    name: 0x2222_0001,
                    kind: PARAMETER_KIND,
                },
            ],
            output_slots: vec![4, 5],
            output_types: vec![5, 5],
        }
    }

    #[test]
    fn a_scheme_reads_and_fills_its_slots() {
        let read = Scheme::read(&synthetic::system(&scheme())).expect("reads");
        assert_eq!(read, scheme());
        assert_eq!(read.width(), 6);
        let controls = Controls::from([
            (CONTROL, [0.5, 0.0, 0.0, 0.0]),
            (CONTROL + 1, [-0.25, 0.75, 0.0, 0.0]),
            (0x9999, [1.0; 4]),
        ]);
        let parameters = HashMap::from([(0x2222_0001, 0.125)]);
        assert_eq!(
            read.slot_vector(&controls, &parameters, 6),
            vec![-0.25, 0.5, 0.0, 0.0, 0.0, 0.125]
        );
        assert_eq!(
            read.slot_vector(&Controls::new(), &HashMap::new(), 6),
            vec![0.0; 6]
        );
    }

    #[test]
    fn a_setup_names_its_schemes_in_order() {
        let mut fc = b"PSIN".to_vec();
        fc.extend_from_slice(&0x30u32.to_be_bytes());
        fc.extend_from_slice(&[0; 8]);
        for word in [
            0xaaaa_aaaau32,
            0x7070_7070,
            0x5000_6005,
            0,
            0x1000_2001,
            0x5000_6005,
            0x0070_8007,
            0,
            0,
            0,
        ] {
            fc.extend_from_slice(&word.to_le_bytes());
        }
        // Past the section's end: another section, not read.
        fc.extend_from_slice(b"LSCH");
        assert_eq!(
            named_schemes(&fc),
            vec![0x5000_6005, 0x1000_2001, 0x0070_8007]
        );
        assert!(named_schemes(b"nope").is_empty());
    }
}
