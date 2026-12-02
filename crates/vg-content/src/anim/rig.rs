//! Rig programs: the small register programs of the animation archive's
//! rig dictionaries that turn animated controls into bones' local turns
//! and places. The faces' rigs (`.../facial/LOD0_Face_Shapes_<sex>`,
//! `.../LOD3_Face_Shapes_<sex>`) read the facial controls a face clip
//! animates (`facialtranslation` tracks, [`super::controls`]) and move the
//! face rig's `FB_Retargeting_*` bones: jaw, lips, cheeks, nose, brows and
//! lids. The detailed heads move by a learned shape model instead (data
//! not read); the coarser heads are skinned to these bones.
//!
//! A **rig dictionary** is a memory image of one system segment; its
//! word at +0x70 is `RIG\x02`. Each program in it starts with `RIG0` and
//! is followed by its name (`anim/rig/canonical/source/...`) as text, so a
//! program is found by the end of its name ([`find`]).
//!
//! A **program** (offsets from its `RIG0`): +0x14 six offsets: the ops,
//! the inputs, the outputs, the data, and two more. The ops section: a
//! hash, a size, a count, a word, then a word per op, `kind << 24 |
//! offset into the data`, ended by kind 0xff. The inputs and outputs: a
//! hash, a size, a count, then 8 bytes each: a kind (0 a bone's place, 1
//! its turn, 4 a control's first component, 5 its second), a byte 3, the
//! register (16 bits) and the hash of the bone's or control's name. A
//! place takes three registers, a turn four (x, y, z, w). The data
//! section: a hash and a size, then the ops' records:
//!
//! - kind 0x85, **constants**: 16 bits unused, 16 bits a count, that many
//!   floats;
//! - kind 0x81, **remap** (24 bytes): the register written, the register
//!   read, a word 0, a word 2 (two keys), the keys' inputs (two floats)
//!   and their outputs (two 16-bit numbers of constants): the input
//!   clamped to the keys and the output interpolated between them;
//! - kind 0x86, **additive pose**: a count of places and of turns, then
//!   per entry three 16-bit registers (written, weight, read), then a
//!   place's offset (three floats) per place and a turn (a quaternion) per
//!   turn: a place becomes the one read plus the weight times the offset,
//!   a turn the one read times the turn blended from none by the weight.
//!
//! Read off the data and checked on it: with every control at rest the
//! programs give the bones' own bind turns and places; with the lids'
//! controls at -1 the lids close (the upper lid over the eyeball).

use std::collections::HashMap;

use super::Pose;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// The word a rig dictionary's root holds at +0x70.
pub const DICTIONARY_MAGIC: &[u8; 4] = b"RIG\x02";
const PROGRAM_MAGIC: &[u8; 4] = b"RIG0";
const NAME_START: &[u8] = b"anim/rig/";

/// Whether a system segment is a rig dictionary's.
pub fn is_dictionary(system: &[u8]) -> bool {
    system.get(0x70..0x74) == Some(&DICTIONARY_MAGIC[..])
}

/// Where the program whose name ends with `suffix` starts in a rig
/// dictionary's system segment: the last `RIG0` before its name.
pub fn find(system: &[u8], suffix: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = find_bytes(&system[at..], NAME_START) {
        let start = at + found;
        let end = system[start..].iter().position(|&b| !(0x20..0x7f).contains(&b)).map_or(system.len(), |n| start + n);
        if system[start..end].ends_with(suffix.as_bytes()) {
            return rfind_bytes(&system[..start], PROGRAM_MAGIC);
        }
        at = end;
    }
    None
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// The rig dictionaries among an archive's images: the items their
/// images start at (a pass over every image's system segment).
pub fn catalogue(bytes: &[u8], items: &[crate::scan::Item]) -> Vec<u32> {
    let mut out = Vec::new();
    for (at, item) in items.iter().enumerate() {
        if item.kind != crate::scan::Kind::Pages || !item.packed {
            continue;
        }
        if let Ok(Some(system)) = crate::image::load_system(bytes, items, at)
            && is_dictionary(&system)
        {
            out.push(at as u32);
        }
    }
    out
}

/// Where the list of an archive's rig dictionaries is kept under `cache`.
pub fn catalogue_path(cache: &std::path::Path, archive: &std::path::Path) -> std::path::PathBuf {
    crate::cachekey::archive_file(cache, archive, "rigs")
}

/// The list kept at `path` (an item a line).
pub fn load_catalogue(path: &std::path::Path) -> Option<Vec<u32>> {
    std::fs::read_to_string(path).ok()?.lines().map(|l| l.trim().parse().ok()).collect()
}

/// Keeps the list at `path` (outside the repository).
pub fn save_catalogue(path: &std::path::Path, items: &[u32]) -> std::io::Result<()> {
    crate::ensure_outside_repo(path).map_err(std::io::Error::other)?;
    let text: String = items.iter().map(|item| format!("{item}\n")).collect();
    let partial = path.with_extension("rigs-partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(partial, path)
}

/// What a port of a program reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    /// A bone's place against its parent (three registers).
    Place,
    /// A bone's turn against its parent (four registers).
    Turn,
    /// A control's first component (one register).
    ControlX,
    /// A control's second component (one register).
    ControlY,
}

/// An input or output of a program: what it is, its first register, and
/// the hash of the bone's or control's name in lower case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Port {
    pub kind: PortKind,
    pub register: u16,
    pub hash: u32,
}

/// One op of a program.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// The constants the remaps' outputs name.
    Constants(Vec<f32>),
    /// `written = interpolate(constants[outputs], clamp(read, keys))`.
    Remap { written: u16, read: u16, keys: [f32; 2], outputs: [u16; 2] },
    /// Additive pose entries: places (offsets) and turns (quaternions),
    /// each `(written, weight, read)`.
    AddPose { places: Vec<([u16; 3], [f32; 3])>, turns: Vec<([u16; 3], [f32; 4])> },
}

/// A rig program read from a rig dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub ops: Vec<Op>,
}

const REMAP: u8 = 0x81;
const CONSTANTS: u8 = 0x85;
const ADD_POSE: u8 = 0x86;
const END: u8 = 0xff;

impl Program {
    /// The program starting at `at` (its `RIG0`); `None` where it does not
    /// read or holds an op of a kind not known here.
    pub fn read(b: &[u8], at: usize) -> Option<Program> {
        if b.get(at..at + 4)? != PROGRAM_MAGIC {
            return None;
        }
        let section = |k: usize| u32_at(b, at + 0x14 + 4 * k).map(|o| at + o as usize);
        let (ops_at, inputs_at, outputs_at, data_at) = (section(0)?, section(1)?, section(2)?, section(3)?);
        let data = data_at + 8;
        let data_end = data + u32_at(b, data_at + 4)? as usize;
        let count = u32_at(b, ops_at + 8)? as usize;
        let mut words = Vec::new();
        for i in 0..count.min(4096) {
            let word = u32_at(b, ops_at + 16 + 4 * i)?;
            if (word >> 24) as u8 == END {
                break;
            }
            words.push(word);
        }
        let mut ops = Vec::with_capacity(words.len());
        for (i, &word) in words.iter().enumerate() {
            let start = data + (word & 0xff_ffff) as usize;
            let end = words.get(i + 1).map_or(data_end, |w| data + (w & 0xff_ffff) as usize);
            ops.push(read_op((word >> 24) as u8, b.get(start..end.min(b.len()))?)?);
        }
        Some(Program { inputs: read_ports(b, inputs_at)?, outputs: read_ports(b, outputs_at)?, ops })
    }

    /// The bones' turns and places the program gives for `controls` (by
    /// the hashes of their names; a control left out is at rest, 0),
    /// starting from the bones' own (`bound`: a bone's place and turn
    /// against its parent, by the hash of its name). `None` where a bone
    /// it reads is not bound or a register lies out of reach.
    pub fn evaluate(&self, controls: &Controls, bound: &dyn Fn(u32) -> Option<([f32; 3], [f32; 4])>) -> Option<Pose> {
        let mut registers = Registers::new(self.reach()?);
        for port in &self.inputs {
            let r = usize::from(port.register);
            match port.kind {
                PortKind::ControlX | PortKind::ControlY => {
                    let value = controls.get(&port.hash).copied().unwrap_or_default();
                    registers.set(r, &[value[usize::from(port.kind == PortKind::ControlY)]]);
                }
                PortKind::Place => registers.set(r, &bound(port.hash)?.0),
                PortKind::Turn => registers.set(r, &bound(port.hash)?.1),
            }
        }
        let mut constants: &[f32] = &[0.0, 1.0];
        for op in &self.ops {
            match op {
                Op::Constants(values) => constants = values,
                Op::Remap { written, read, keys, outputs } => {
                    let at = |k: u16| constants.get(usize::from(k)).copied().unwrap_or_default();
                    let value = remap(registers.get(*read), *keys, [at(outputs[0]), at(outputs[1])]);
                    registers.set(usize::from(*written), &[value]);
                }
                Op::AddPose { places, turns } => registers.add_pose(places, turns),
            }
        }
        let mut pose = Pose::new();
        for port in &self.outputs {
            let r = usize::from(port.register);
            let bone = pose.entry(port.hash).or_default();
            match port.kind {
                PortKind::Place => bone.place = Some(registers.vector(r)),
                PortKind::Turn => bone.turn = Some(registers.quaternion(r)),
                PortKind::ControlX | PortKind::ControlY => {}
            }
        }
        Some(pose)
    }

    /// Registers the program reaches: one past the highest it names.
    fn reach(&self) -> Option<usize> {
        let ports = self.inputs.iter().chain(&self.outputs).map(|p| usize::from(p.register) + 4);
        let ops = self.ops.iter().flat_map(|op| match op {
            Op::Constants(_) => Vec::new(),
            Op::Remap { written, read, .. } => vec![usize::from(*written) + 1, usize::from(*read) + 1],
            Op::AddPose { places, turns } => places.iter().map(|(r, _)| r).chain(turns.iter().map(|(r, _)| r)).flat_map(|r| r.map(|x| usize::from(x) + 4)).collect(),
        });
        let reach = ports.chain(ops).max().unwrap_or(0);
        (reach <= 1 << 12).then_some(reach)
    }
}

/// Controls by the hash of their names: a value of up to four components.
pub type Controls = HashMap<u32, [f32; 4]>;

/// A remap's output: `input` clamped to the keys, its output interpolated
/// between the keys' outputs.
fn remap(input: f32, keys: [f32; 2], outputs: [f32; 2]) -> f32 {
    let span = keys[1] - keys[0];
    let share = if span.abs() > 1e-9 { ((input.clamp(keys[0].min(keys[1]), keys[0].max(keys[1])) - keys[0]) / span).clamp(0.0, 1.0) } else { 0.0 };
    outputs[0] + (outputs[1] - outputs[0]) * share
}

fn read_ports(b: &[u8], at: usize) -> Option<Vec<Port>> {
    let count = u32_at(b, at + 8)? as usize;
    (0..count.min(4096))
        .map(|i| {
            let e = at + 12 + 8 * i;
            let kind = match *b.get(e)? {
                0 => PortKind::Place,
                1 => PortKind::Turn,
                4 => PortKind::ControlX,
                5 => PortKind::ControlY,
                _ => return None,
            };
            Some(Port { kind, register: u16_at(b, e + 2)?, hash: u32_at(b, e + 4)? })
        })
        .collect()
}

fn read_op(kind: u8, r: &[u8]) -> Option<Op> {
    match kind {
        CONSTANTS => {
            let count = usize::from(u16_at(r, 2)?);
            Some(Op::Constants((0..count).map(|i| f32_at(r, 4 + 4 * i)).collect::<Option<_>>()?))
        }
        REMAP => {
            if u32_at(r, 8)? != 2 {
                return None;
            }
            Some(Op::Remap { written: u16_at(r, 0)?, read: u16_at(r, 2)?, keys: [f32_at(r, 12)?, f32_at(r, 16)?], outputs: [u16_at(r, 20)?, u16_at(r, 22)?] })
        }
        ADD_POSE => {
            let (places, turns) = (u32_at(r, 0)? as usize, u32_at(r, 4)? as usize);
            if places + turns > 4096 {
                return None;
            }
            let triple = |e: usize| Some([u16_at(r, 8 + 6 * e)?, u16_at(r, 10 + 6 * e)?, u16_at(r, 12 + 6 * e)?]);
            let floats = 8 + 6 * (places + turns);
            let place_list = (0..places).map(|e| Some((triple(e)?, [f32_at(r, floats + 12 * e)?, f32_at(r, floats + 12 * e + 4)?, f32_at(r, floats + 12 * e + 8)?]))).collect::<Option<_>>()?;
            let turns_at = floats + 12 * places;
            let turn_list = (0..turns)
                .map(|e| {
                    let q = turns_at + 16 * e;
                    Some((triple(places + e)?, [f32_at(r, q)?, f32_at(r, q + 4)?, f32_at(r, q + 8)?, f32_at(r, q + 12)?]))
                })
                .collect::<Option<_>>()?;
            Some(Op::AddPose { places: place_list, turns: turn_list })
        }
        _ => None,
    }
}

/// A program's registers.
struct Registers(Vec<f32>);

impl Registers {
    fn new(count: usize) -> Registers {
        Registers(vec![0.0; count])
    }

    fn get(&self, r: u16) -> f32 {
        self.0.get(usize::from(r)).copied().unwrap_or_default()
    }

    fn set(&mut self, r: usize, values: &[f32]) {
        if let Some(slot) = self.0.get_mut(r..r + values.len()) {
            slot.copy_from_slice(values);
        }
    }

    fn vector(&self, r: usize) -> [f32; 3] {
        std::array::from_fn(|k| self.0.get(r + k).copied().unwrap_or_default())
    }

    fn quaternion(&self, r: usize) -> [f32; 4] {
        std::array::from_fn(|k| self.0.get(r + k).copied().unwrap_or_default())
    }

    fn add_pose(&mut self, places: &[([u16; 3], [f32; 3])], turns: &[([u16; 3], [f32; 4])]) {
        for &([written, weight, read], offset) in places {
            let (w, from) = (self.get(weight), self.vector(usize::from(read)));
            self.set(usize::from(written), &std::array::from_fn::<f32, 3, _>(|k| from[k] + w * offset[k]));
        }
        for &([written, weight, read], turn) in turns {
            let w = self.get(weight);
            let blended = normalised(std::array::from_fn(|k| turn[k] * w + if k == 3 { 1.0 - w } else { 0.0 }));
            let product = multiply(self.quaternion(usize::from(read)), blended);
            self.set(usize::from(written), &product);
        }
    }
}

fn normalised(q: [f32; 4]) -> [f32; 4] {
    let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 1e-9 { q.map(|v| v / length) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// The quaternion product `a b` (x, y, z, w): `b`'s turn first, in `a`'s frame.
fn multiply(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx, aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn halves(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A program of one control (hash 7) and one bone (hash 9): the
    /// control's negative half (-1..0 to 1..0) turns the bone 90 degrees
    /// about x and moves it 1 along z.
    fn program() -> Vec<u8> {
        let mut data = Vec::new();
        let constants = data.len();
        data.extend(halves(&[0, 2]));
        data.extend(floats(&[0.0, 1.0]));
        let remap = data.len();
        data.extend(halves(&[1, 0]));
        data.extend(words(&[0, 2]));
        data.extend(floats(&[-1.0, 0.0]));
        data.extend(halves(&[1, 0]));
        let pose = data.len();
        data.extend(words(&[1, 1]));
        data.extend(halves(&[2, 1, 2, 5, 1, 5]));
        data.extend(floats(&[0.0, 0.0, 1.0]));
        let s = std::f32::consts::FRAC_1_SQRT_2;
        data.extend(floats(&[s, 0.0, 0.0, s]));
        let ports = |list: &[(u8, u16, u32)]| {
            let mut out = words(&[0, 0, list.len() as u32]);
            for &(kind, register, hash) in list {
                out.extend([kind, 3]);
                out.extend(halves(&[register]));
                out.extend(words(&[hash]));
            }
            out
        };
        let inputs = ports(&[(4, 0, 7), (0, 2, 9), (1, 5, 9)]);
        let outputs = ports(&[(0, 2, 9), (1, 5, 9)]);
        let ops = {
            let mut o = words(&[0, 0, 4, 0]);
            o.extend(words(&[u32::from(CONSTANTS) << 24 | constants as u32, u32::from(REMAP) << 24 | remap as u32, u32::from(ADD_POSE) << 24 | pose as u32, u32::from(END) << 24]));
            o
        };
        let header = 0x14 + 4 * 6;
        let ops_at = header;
        let inputs_at = ops_at + ops.len();
        let outputs_at = inputs_at + inputs.len();
        let data_at = outputs_at + outputs.len();
        let mut b = Vec::from(&PROGRAM_MAGIC[..]);
        b.resize(0x14, 0);
        b.extend(words(&[ops_at as u32, inputs_at as u32, outputs_at as u32, data_at as u32, 0, 0]));
        b.extend(ops);
        b.extend(inputs);
        b.extend(outputs);
        b.extend(words(&[0, data.len() as u32]));
        b.extend(data);
        b.extend(b"anim/rig/test/Face_Shapes\0");
        b
    }

    #[test]
    fn a_program_turns_its_bone_by_its_control() {
        let b = program();
        let at = find(&b, "Face_Shapes").unwrap();
        assert_eq!(at, 0);
        let p = Program::read(&b, at).unwrap();
        assert_eq!(p.inputs.len(), 3);
        let bound = |h: u32| (h == 9).then_some(([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0]));
        let rest = p.evaluate(&Controls::new(), &bound).unwrap()[&9];
        assert_eq!(rest.place, Some([1.0, 2.0, 3.0]));
        assert_eq!(rest.turn, Some([0.0, 0.0, 0.0, 1.0]));
        let closed = p.evaluate(&Controls::from([(7, [-1.0, 0.0, 0.0, 0.0])]), &bound).unwrap()[&9];
        assert_eq!(closed.place, Some([1.0, 2.0, 4.0]));
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let turn = closed.turn.unwrap();
        assert!((turn[0] - s).abs() < 1e-6 && (turn[3] - s).abs() < 1e-6, "{turn:?}");
        // Half way: half the offset, a turn of a little under 45 degrees
        // (blended, then normalised).
        let half = p.evaluate(&Controls::from([(7, [-0.5, 0.0, 0.0, 0.0])]), &bound).unwrap()[&9];
        assert_eq!(half.place, Some([1.0, 2.0, 3.5]));
        // A positive value is outside the remap's keys: at rest.
        let other = p.evaluate(&Controls::from([(7, [0.8, 0.0, 0.0, 0.0])]), &bound).unwrap()[&9];
        assert_eq!(other.place, Some([1.0, 2.0, 3.0]));
    }

    #[test]
    fn a_bone_not_bound_refuses_and_an_unknown_op_does_not_read() {
        let b = program();
        let p = Program::read(&b, 0).unwrap();
        assert!(p.evaluate(&Controls::new(), &|_| None).is_none());
        assert!(read_op(0x42, &[0; 16]).is_none());
        assert!(!is_dictionary(&b));
    }

    #[test]
    fn a_remap_clamps_and_interpolates() {
        assert_eq!(remap(-2.0, [-1.0, 0.0], [1.0, 0.0]), 1.0);
        assert_eq!(remap(-0.25, [-1.0, 0.0], [1.0, 0.0]), 0.25);
        assert_eq!(remap(0.5, [0.0, 1.0], [0.0, 1.0]), 0.5);
        assert_eq!(remap(0.5, [1.0, 1.0], [0.0, 1.0]), 0.0);
    }
}
