//! BC7 block assembly.
//!
//! Lane 15 names the block's mode code: unit 1 the row and unit 0 the
//! column of a 16 × 32 table from the table file, whose entry gives the
//! BC7 mode, partition, rotation and index selection. The references are
//! described in [`super::modal`].
//!
//! Endpoints are coded as fields: every channel of every endpoint at the
//! mode's precision, with the p-bit (if the mode has them) appended below
//! red, and channels in their decoded order (rotation undone). Unit `e`
//! carries endpoint `e`; the lane is per subset and channel (subset 0 in
//! lanes 2-5, subset 1 in 6-9, subset 2 in 10, 5 and 9). A field is a
//! zigzag delta from the endpoint reference's field, modulo its range.
//!
//! So that blocks of any mode can predict from each other, the state keeps
//! fields left-aligned in 16 bits: a prediction is the reference's field
//! shifted down to the current precision. A subset the reference lacks is
//! predicted from its subset 0, an alpha it lacks from 0.
//!
//! Indices (see [`super::modal`]) are in lanes 11-14, and the second set
//! of modes 4 and 5 in lanes 6, 7, 8 and 10. Lanes 11-14 carry the 3-bit
//! set in mode 4 and the colour set in mode 5.

use super::Error;
use super::blocks::{Lanes, zigzag};
use super::modal::{self, BitWriter, IndexSet, Reference};
use super::tables::{self, HISTORY_LEN};

/// A BC7 mode's layout.
struct Mode {
    subsets: usize,
    partition_bits: u32,
    rotation_bits: u32,
    selection_bits: u32,
    colour_bits: u8,
    alpha_bits: u8,
    pbits: PBits,
    index_bits: u8,
    second_index_bits: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PBits {
    None,
    PerEndpoint,
    PerSubset,
}

/// A mode from the specification's table: subsets, the bits of the
/// partition, rotation and index selection fields, the bits of colour and
/// alpha, the p-bits, and the bits of the two index sets.
const fn mode(
    subsets: usize,
    header: [u32; 3],
    channels: [u8; 2],
    pbits: PBits,
    indices: [u8; 2],
) -> Mode {
    Mode {
        subsets,
        partition_bits: header[0],
        rotation_bits: header[1],
        selection_bits: header[2],
        colour_bits: channels[0],
        alpha_bits: channels[1],
        pbits,
        index_bits: indices[0],
        second_index_bits: indices[1],
    }
}

/// The eight BC7 modes, as the BC7 specification defines them.
const MODES: [Mode; 8] = [
    mode(3, [4, 0, 0], [4, 0], PBits::PerEndpoint, [3, 0]),
    mode(2, [6, 0, 0], [6, 0], PBits::PerSubset, [3, 0]),
    mode(3, [6, 0, 0], [5, 0], PBits::None, [2, 0]),
    mode(2, [6, 0, 0], [7, 0], PBits::PerEndpoint, [2, 0]),
    mode(1, [0, 2, 1], [5, 6], PBits::None, [2, 3]),
    mode(1, [0, 2, 0], [7, 8], PBits::None, [2, 2]),
    mode(1, [0, 0, 0], [7, 7], PBits::PerEndpoint, [4, 0]),
    mode(2, [6, 0, 0], [5, 5], PBits::PerEndpoint, [2, 0]),
];

/// The endpoint lane of each subset and channel (R, G, B, A); subset 2
/// exists only without alpha.
const ENDPOINT_LANES: [[usize; 4]; 3] = [[2, 3, 4, 5], [6, 7, 8, 9], [10, 5, 9, 0]];
/// The lanes of the main index set, by row.
const INDEX_LANES: [usize; 4] = [11, 12, 13, 14];
/// The lanes of the second index set of modes 4 and 5, by row.
const SECOND_INDEX_LANES: [usize; 4] = [6, 7, 8, 10];
/// The lane of the mode code.
const MODE_LANE: usize = 15;
/// Columns of the mode code table.
pub const MODE_COLUMNS: usize = 32;
/// Rows of the mode code table.
pub const MODE_ROWS: usize = 16;
/// The widest index BC7 has.
const MAX_INDEX_BITS: u16 = 4;

/// What a mode code stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeCode {
    /// BC7 mode, 0-7.
    pub mode: u8,
    /// Channel swapped with alpha (modes 4 and 5).
    pub rotation: u8,
    /// Index selection (mode 4).
    pub selection: u8,
    /// Partition.
    pub partition: u8,
}

impl ModeCode {
    /// From a table entry: bits 0-2 mode, 3-4 rotation, 5 index selection,
    /// 6-7 subsets (0: no entry), 8-15 partition.
    pub fn from_entry(entry: u16) -> Option<ModeCode> {
        if entry >> 6 & 3 == 0 {
            return None;
        }
        Some(ModeCode {
            mode: (entry & 7) as u8,
            rotation: (entry >> 3 & 3) as u8,
            selection: (entry >> 5 & 1) as u8,
            partition: (entry >> 8) as u8,
        })
    }
}

/// What later blocks predict from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// Fields left-aligned in 16 bits, by subset, channel, endpoint.
    pub endpoints: [[[u16; 2]; 4]; 3],
    /// Subsets the block has.
    pub subsets: usize,
    /// Whether it has alpha.
    pub alpha: bool,
    /// Lanes 11-14's set and the second set.
    pub indices: [IndexSet; 2],
}

impl State {
    const ZERO: State = State {
        endpoints: [[[0; 2]; 4]; 3],
        subsets: 3,
        alpha: true,
        indices: [IndexSet::ABSENT; 2],
    };

    /// The field of `subset`, `channel` and `endpoint` at `bits`.
    fn predicted(&self, subset: usize, channel: usize, endpoint: usize, bits: u8) -> u16 {
        if channel == 3 && !self.alpha {
            return 0;
        }
        let subset = if subset < self.subsets { subset } else { 0 };
        self.endpoints[subset][channel][endpoint] >> (16 - bits)
    }
}

/// The BC7 tables from the table file.
#[derive(Debug, Clone)]
pub struct Bc7Tables {
    /// Mode codes, row-major.
    pub modes: Vec<Option<ModeCode>>,
    /// The history.
    pub history: Vec<State>,
}

/// Reads the BC7 tables.
pub fn parse_tables(file: &[u8]) -> Result<Bc7Tables, Error> {
    let modes = (0..MODE_ROWS * MODE_COLUMNS)
        .map(|k| ModeCode::from_entry(tables::u16_at(file, tables::BC7_MODE_CODES + 2 * k)))
        .collect();
    let history = (0..HISTORY_LEN)
        .map(|k| history_entry(&file[tables::BC7_HISTORY + k * tables::BC7_ENTRY..]))
        .collect::<Result<_, _>>()?;
    Ok(Bc7Tables { modes, history })
}

/// A history entry: u8 mode, u8 0, 24 u16 fields (subset, channel,
/// endpoint), u16 bits of each index set, 16 i16 indices of the first set
/// (the second set's values, zero in the file, are not read).
fn history_entry(entry: &[u8]) -> Result<State, Error> {
    let mode = MODES
        .get(usize::from(entry[0]))
        .ok_or(Error::Tables("a BC7 history mode"))?;
    let mut endpoints = [[[0u16; 2]; 4]; 3];
    for (k, field) in endpoints.iter_mut().flatten().flatten().enumerate() {
        *field = tables::u16_at(entry, 2 + 2 * k);
    }
    let [first_bits, second_bits] = [50, 52].map(|offset| tables::u16_at(entry, offset));
    if first_bits > MAX_INDEX_BITS || second_bits > MAX_INDEX_BITS {
        return Err(Error::Tables("BC7 history index precision"));
    }
    let [first_bits, second_bits] = [first_bits as u8, second_bits as u8];
    let values = std::array::from_fn(|p| {
        let signed = tables::u16_at(entry, 54 + 2 * p) as i16;
        (i32::from(signed) & ((1 << first_bits) - 1)) as u8
    });
    Ok(State {
        endpoints,
        subsets: mode.subsets,
        alpha: mode.alpha_bits > 0,
        indices: [
            IndexSet {
                bits: first_bits,
                values,
            },
            IndexSet {
                bits: second_bits,
                values: [0; 16],
            },
        ],
    })
}

/// The bitstream channel holding decoded channel `channel` under
/// `rotation` (alpha swapped with channel `rotation - 1`).
fn stored_channel(channel: usize, rotation: u8) -> usize {
    match rotation {
        0 => channel,
        r if channel == 3 => usize::from(r) - 1,
        r if channel == usize::from(r) - 1 => 3,
        _ => channel,
    }
}

/// Bits of decoded channel `channel`'s field.
fn field_bits(mode: &Mode, channel: usize, rotation: u8) -> u8 {
    match stored_channel(channel, rotation) {
        3 => mode.alpha_bits,
        0 if mode.pbits != PBits::None => mode.colour_bits + 1,
        _ => mode.colour_bits,
    }
}

/// The index precisions of lanes 11-14's set and of the second set.
fn index_bits(code: ModeCode, mode: &Mode) -> [u8; 2] {
    if code.mode == 4 {
        [mode.second_index_bits, mode.index_bits]
    } else {
        [mode.index_bits, mode.second_index_bits]
    }
}

/// Decodes every block of a BC7 chunk.
pub fn decode(lanes: &Lanes, tables: &Bc7Tables, dst: &mut [u8]) -> Result<(), Error> {
    let mut states: Vec<State> = Vec::with_capacity(dst.len() / 16);
    for (block, out) in dst.chunks_exact_mut(16).enumerate() {
        let column = usize::from(lanes.get(MODE_LANE, 2 * block));
        let row = usize::from(lanes.get(MODE_LANE, 2 * block + 1));
        let code = tables
            .modes
            .get(row * MODE_COLUMNS + column)
            .copied()
            .flatten()
            .ok_or(Error::Corrupt("unknown BC7 mode code"))?;
        let (endpoint_back, index_back) = modal::references(lanes, block);
        let endpoint_ref = state_of(modal::reference(
            block,
            endpoint_back,
            &states,
            &tables.history,
        ));
        let index_ref = state_of(modal::reference(
            block,
            index_back,
            &states,
            &tables.history,
        ));
        let state = decode_block(lanes, block, code, endpoint_ref, index_ref);
        out.copy_from_slice(&pack(code, &state));
        states.push(state);
    }
    Ok(())
}

fn state_of(reference: Reference<'_, State>) -> &State {
    match reference {
        Reference::None => &State::ZERO,
        Reference::Block(state) => state,
    }
}

/// One block's state from its lanes and references.
fn decode_block(
    lanes: &Lanes,
    block: usize,
    code: ModeCode,
    endpoint_ref: &State,
    index_ref: &State,
) -> State {
    let mode = &MODES[usize::from(code.mode)];
    let alpha = mode.alpha_bits > 0;
    let channels = if alpha { 4 } else { 3 };
    let mut endpoints = [[[0u16; 2]; 4]; 3];
    for subset in 0..mode.subsets {
        for channel in 0..channels {
            let bits = field_bits(mode, channel, code.rotation);
            for endpoint in 0..2 {
                let predicted = endpoint_ref.predicted(subset, channel, endpoint, bits);
                let symbol = lanes.get(ENDPOINT_LANES[subset][channel], 2 * block + endpoint);
                let field = (i32::from(predicted) + zigzag(symbol)) & ((1 << bits) - 1);
                endpoints[subset][channel][endpoint] = (field as u16) << (16 - bits);
            }
        }
    }
    let [main_bits, second_bits] = index_bits(code, mode);
    let main = modal::decode_indices(
        lanes,
        block,
        INDEX_LANES,
        main_bits,
        index_ref.indices[0].converted(main_bits),
    );
    let second = if second_bits == 0 {
        IndexSet::ABSENT
    } else {
        let predicted = index_ref.indices[1].converted(second_bits);
        modal::decode_indices(lanes, block, SECOND_INDEX_LANES, second_bits, predicted)
    };
    State {
        endpoints,
        subsets: mode.subsets,
        alpha,
        indices: [main, second],
    }
}

/// The 16 bytes of a BC7 block.
fn pack(code: ModeCode, state: &State) -> [u8; 16] {
    let mode = &MODES[usize::from(code.mode)];
    let mut out = BitWriter::default();
    out.put(1 << code.mode, u32::from(code.mode) + 1);
    out.put(u32::from(code.partition), mode.partition_bits);
    out.put(u32::from(code.rotation), mode.rotation_bits);
    out.put(u32::from(code.selection), mode.selection_bits);
    let field = |subset: usize, stored: usize, endpoint: usize| {
        let channel = stored_channel(stored, code.rotation);
        let bits = field_bits(mode, channel, code.rotation);
        u32::from(state.endpoints[subset][channel][endpoint] >> (16 - bits))
    };
    let endpoints = || (0..mode.subsets).flat_map(|s| [(s, 0), (s, 1)]);
    let pbit_shift = u32::from(mode.pbits != PBits::None);
    for stored in 0..3 {
        let shift = if stored == 0 { pbit_shift } else { 0 };
        for (subset, endpoint) in endpoints() {
            out.put(
                field(subset, stored, endpoint) >> shift,
                u32::from(mode.colour_bits),
            );
        }
    }
    for (subset, endpoint) in endpoints().filter(|_| mode.alpha_bits > 0) {
        out.put(field(subset, 3, endpoint), u32::from(mode.alpha_bits));
    }
    match mode.pbits {
        PBits::PerEndpoint => endpoints().for_each(|(s, e)| out.put(field(s, 0, e) & 1, 1)),
        PBits::PerSubset => (0..mode.subsets).for_each(|s| out.put(field(s, 0, 0) & 1, 1)),
        PBits::None => {}
    }
    let partition = usize::from(code.partition);
    let [first, second] = if code.mode == 4 {
        [state.indices[1], state.indices[0]]
    } else {
        state.indices
    };
    out.put_indices(&first, |p| modal::is_anchor(p, mode.subsets, partition));
    if second.bits > 0 {
        out.put_indices(&second, |p| p == 0);
    }
    out.finish()
}
