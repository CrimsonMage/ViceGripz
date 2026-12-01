//! BC6H block assembly.
//!
//! Lane 15 names the block's mode (unit 0, mode number minus one) and
//! partition (unit 1). The references are described in [`super::modal`].
//!
//! Endpoints are coded as the mode's own fields: endpoint 0 absolute, the
//! other three as the signed deltas of the transformed modes or absolute
//! in the others. Endpoint 0's fields are in lanes 2-4 and endpoint 1's in
//! lanes 5-7, each split bit by bit over the two units (unit 0 the even
//! bits); endpoints 2 and 3 take lanes 8-10 of unit 0 and of unit 1. A
//! field is a zigzag delta from the endpoint reference's, modulo its
//! range.
//!
//! The state keeps each field with its top bit flipped, left-aligned in 16
//! bits; a prediction is that shifted down to the current precision, top
//! bit flipped back. The zero reference is all zeros in that form. A block
//! with one region also fills the second region's fields: endpoint 3 with
//! endpoint 1's, and endpoint 2 with endpoint 0's, as is in the mode that
//! is not transformed and otherwise as endpoint 0's value left-aligned at
//! the delta precision (its low bits, top bit not flipped). The history's
//! one-region entries keep whatever their second region held.
//!
//! Indices are coded as described in [`super::modal`], in lanes 11-14, 3
//! bits with two regions and 4 with one; the zero reference's indices are
//! half the range.

use super::Error;
use super::blocks::{Lanes, zigzag_wide};
use super::modal::{self, BitWriter, IndexSet, Reference};
use super::tables::{self, HISTORY_LEN};

/// One run of a field's bits in a block: bits `low..low + count` of
/// channel `channel` of endpoint `endpoint`, lowest first.
#[derive(Debug, Clone, Copy)]
struct Run {
    endpoint: u8,
    channel: u8,
    low: u8,
    count: u8,
}

/// `field[high:low]` in the specification's notation.
const fn bits(field: (u8, u8), high: u8, low: u8) -> Run {
    Run {
        endpoint: field.0,
        channel: field.1,
        low,
        count: high - low + 1,
    }
}

const R0: (u8, u8) = (0, 0);
const G0: (u8, u8) = (0, 1);
const B0: (u8, u8) = (0, 2);
const R1: (u8, u8) = (1, 0);
const G1: (u8, u8) = (1, 1);
const B1: (u8, u8) = (1, 2);
const R2: (u8, u8) = (2, 0);
const G2: (u8, u8) = (2, 1);
const B2: (u8, u8) = (2, 2);
const R3: (u8, u8) = (3, 0);
const G3: (u8, u8) = (3, 1);
const B3: (u8, u8) = (3, 2);

/// A BC6H mode: its code, layout and precisions.
struct Mode {
    /// The mode bits' value (2 bits for modes 1 and 2, else 5).
    code: u32,
    code_bits: u32,
    /// Bits of endpoint 0's channels.
    endpoint_bits: u8,
    /// Bits of the other endpoints' channels (R, G, B).
    delta_bits: [u8; 3],
    transformed: bool,
    regions: usize,
    layout: &'static [Run],
}

/// The fourteen BC6H modes, as the BC6H specification lays them out; in
/// modes 13 and 14 the top bits of endpoint 0 come lowest first, as the
/// data has them.
const MODES: [Mode; 14] = [
    Mode {
        code: 0,
        code_bits: 2,
        endpoint_bits: 10,
        delta_bits: [5, 5, 5],
        transformed: true,
        regions: 2,
        layout: &[
            bits(G2, 4, 4),
            bits(B2, 4, 4),
            bits(B3, 4, 4),
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 4, 0),
            bits(G3, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 4, 0),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 4, 0),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 4, 0),
            bits(B3, 2, 2),
            bits(R3, 4, 0),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 1,
        code_bits: 2,
        endpoint_bits: 7,
        delta_bits: [6, 6, 6],
        transformed: true,
        regions: 2,
        layout: &[
            bits(G2, 5, 5),
            bits(G3, 4, 4),
            bits(G3, 5, 5),
            bits(R0, 6, 0),
            bits(B3, 0, 0),
            bits(B3, 1, 1),
            bits(B2, 4, 4),
            bits(G0, 6, 0),
            bits(B2, 5, 5),
            bits(B3, 2, 2),
            bits(G2, 4, 4),
            bits(B0, 6, 0),
            bits(B3, 3, 3),
            bits(B3, 5, 5),
            bits(B3, 4, 4),
            bits(R1, 5, 0),
            bits(G2, 3, 0),
            bits(G1, 5, 0),
            bits(G3, 3, 0),
            bits(B1, 5, 0),
            bits(B2, 3, 0),
            bits(R2, 5, 0),
            bits(R3, 5, 0),
        ],
    },
    Mode {
        code: 2,
        code_bits: 5,
        endpoint_bits: 11,
        delta_bits: [5, 4, 4],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 4, 0),
            bits(R0, 10, 10),
            bits(G2, 3, 0),
            bits(G1, 3, 0),
            bits(G0, 10, 10),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 3, 0),
            bits(B0, 10, 10),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 4, 0),
            bits(B3, 2, 2),
            bits(R3, 4, 0),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 6,
        code_bits: 5,
        endpoint_bits: 11,
        delta_bits: [4, 5, 4],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 3, 0),
            bits(R0, 10, 10),
            bits(G3, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 4, 0),
            bits(G0, 10, 10),
            bits(G3, 3, 0),
            bits(B1, 3, 0),
            bits(B0, 10, 10),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 3, 0),
            bits(B3, 0, 0),
            bits(B3, 2, 2),
            bits(R3, 3, 0),
            bits(G2, 4, 4),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 10,
        code_bits: 5,
        endpoint_bits: 11,
        delta_bits: [4, 4, 5],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 3, 0),
            bits(R0, 10, 10),
            bits(B2, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 3, 0),
            bits(G0, 10, 10),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 4, 0),
            bits(B0, 10, 10),
            bits(B2, 3, 0),
            bits(R2, 3, 0),
            bits(B3, 1, 1),
            bits(B3, 2, 2),
            bits(R3, 3, 0),
            bits(B3, 4, 4),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 14,
        code_bits: 5,
        endpoint_bits: 9,
        delta_bits: [5, 5, 5],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 8, 0),
            bits(B2, 4, 4),
            bits(G0, 8, 0),
            bits(G2, 4, 4),
            bits(B0, 8, 0),
            bits(B3, 4, 4),
            bits(R1, 4, 0),
            bits(G3, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 4, 0),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 4, 0),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 4, 0),
            bits(B3, 2, 2),
            bits(R3, 4, 0),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 18,
        code_bits: 5,
        endpoint_bits: 8,
        delta_bits: [6, 5, 5],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 7, 0),
            bits(G3, 4, 4),
            bits(B2, 4, 4),
            bits(G0, 7, 0),
            bits(B3, 2, 2),
            bits(G2, 4, 4),
            bits(B0, 7, 0),
            bits(B3, 3, 3),
            bits(B3, 4, 4),
            bits(R1, 5, 0),
            bits(G2, 3, 0),
            bits(G1, 4, 0),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 4, 0),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 5, 0),
            bits(R3, 5, 0),
        ],
    },
    Mode {
        code: 22,
        code_bits: 5,
        endpoint_bits: 8,
        delta_bits: [5, 6, 5],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 7, 0),
            bits(B3, 0, 0),
            bits(B2, 4, 4),
            bits(G0, 7, 0),
            bits(G2, 5, 5),
            bits(G2, 4, 4),
            bits(B0, 7, 0),
            bits(G3, 5, 5),
            bits(B3, 4, 4),
            bits(R1, 4, 0),
            bits(G3, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 5, 0),
            bits(G3, 3, 0),
            bits(B1, 4, 0),
            bits(B3, 1, 1),
            bits(B2, 3, 0),
            bits(R2, 4, 0),
            bits(B3, 2, 2),
            bits(R3, 4, 0),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 26,
        code_bits: 5,
        endpoint_bits: 8,
        delta_bits: [5, 5, 6],
        transformed: true,
        regions: 2,
        layout: &[
            bits(R0, 7, 0),
            bits(B3, 1, 1),
            bits(B2, 4, 4),
            bits(G0, 7, 0),
            bits(B2, 5, 5),
            bits(G2, 4, 4),
            bits(B0, 7, 0),
            bits(B3, 5, 5),
            bits(B3, 4, 4),
            bits(R1, 4, 0),
            bits(G3, 4, 4),
            bits(G2, 3, 0),
            bits(G1, 4, 0),
            bits(B3, 0, 0),
            bits(G3, 3, 0),
            bits(B1, 5, 0),
            bits(B2, 3, 0),
            bits(R2, 4, 0),
            bits(B3, 2, 2),
            bits(R3, 4, 0),
            bits(B3, 3, 3),
        ],
    },
    Mode {
        code: 30,
        code_bits: 5,
        endpoint_bits: 6,
        delta_bits: [6, 6, 6],
        transformed: false,
        regions: 2,
        layout: &[
            bits(R0, 5, 0),
            bits(G3, 4, 4),
            bits(B3, 0, 0),
            bits(B3, 1, 1),
            bits(B2, 4, 4),
            bits(G0, 5, 0),
            bits(G2, 5, 5),
            bits(B2, 5, 5),
            bits(B3, 2, 2),
            bits(G2, 4, 4),
            bits(B0, 5, 0),
            bits(G3, 5, 5),
            bits(B3, 3, 3),
            bits(B3, 5, 5),
            bits(B3, 4, 4),
            bits(R1, 5, 0),
            bits(G2, 3, 0),
            bits(G1, 5, 0),
            bits(G3, 3, 0),
            bits(B1, 5, 0),
            bits(B2, 3, 0),
            bits(R2, 5, 0),
            bits(R3, 5, 0),
        ],
    },
    Mode {
        code: 3,
        code_bits: 5,
        endpoint_bits: 10,
        delta_bits: [10, 10, 10],
        transformed: false,
        regions: 1,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 9, 0),
            bits(G1, 9, 0),
            bits(B1, 9, 0),
        ],
    },
    Mode {
        code: 7,
        code_bits: 5,
        endpoint_bits: 11,
        delta_bits: [9, 9, 9],
        transformed: true,
        regions: 1,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 8, 0),
            bits(R0, 10, 10),
            bits(G1, 8, 0),
            bits(G0, 10, 10),
            bits(B1, 8, 0),
            bits(B0, 10, 10),
        ],
    },
    Mode {
        code: 11,
        code_bits: 5,
        endpoint_bits: 12,
        delta_bits: [8, 8, 8],
        transformed: true,
        regions: 1,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 7, 0),
            bits(R0, 11, 10),
            bits(G1, 7, 0),
            bits(G0, 11, 10),
            bits(B1, 7, 0),
            bits(B0, 11, 10),
        ],
    },
    Mode {
        code: 15,
        code_bits: 5,
        endpoint_bits: 16,
        delta_bits: [4, 4, 4],
        transformed: true,
        regions: 1,
        layout: &[
            bits(R0, 9, 0),
            bits(G0, 9, 0),
            bits(B0, 9, 0),
            bits(R1, 3, 0),
            bits(R0, 15, 10),
            bits(G1, 3, 0),
            bits(G0, 15, 10),
            bits(B1, 3, 0),
            bits(B0, 15, 10),
        ],
    },
];

const MODE_LANE: usize = 15;
const INDEX_LANES: [usize; 4] = [11, 12, 13, 14];

impl Mode {
    /// Bits of the field of `endpoint`, `channel`.
    fn field_bits(&self, endpoint: usize, channel: usize) -> u8 {
        if endpoint == 0 || !self.transformed {
            self.endpoint_bits
        } else {
            self.delta_bits[channel]
        }
    }

    fn index_bits(&self) -> u8 {
        if self.regions == 2 { 3 } else { 4 }
    }
}

/// What later blocks predict from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// Fields by endpoint and channel, top bit flipped, left-aligned.
    pub endpoints: [[u16; 3]; 4],
    /// The indices.
    pub indices: IndexSet,
}

/// The BC6H history from the table file.
pub fn parse_history(file: &[u8]) -> Result<Vec<State>, Error> {
    (0..HISTORY_LEN)
        .map(|k| history_entry(&file[tables::BC6_HISTORY + k * tables::BC6_ENTRY..]))
        .collect()
}

/// A history entry: u8 partition, 12 u16 fields (endpoint, channel), u8
/// mode number, 16 i16 indices (each the state's value minus half the
/// range).
fn history_entry(entry: &[u8]) -> Result<State, Error> {
    let mut endpoints = [[0u16; 3]; 4];
    for (k, field) in endpoints.iter_mut().flatten().enumerate() {
        *field = tables::u16_at(entry, 1 + 2 * k);
    }
    let mode = usize::from(entry[25])
        .checked_sub(1)
        .and_then(|number| MODES.get(number))
        .ok_or(Error::Tables("a BC6H history mode"))?;
    let bits = mode.index_bits();
    let values = std::array::from_fn(|p| {
        let signed = i32::from(tables::u16_at(entry, 26 + 2 * p) as i16);
        ((signed + (1 << (bits - 1))) & ((1 << bits) - 1)) as u8
    });
    Ok(State {
        endpoints,
        indices: IndexSet { bits, values },
    })
}

/// The zero reference: all fields zero in the stored form, indices at
/// half their range.
fn zero_state(index_bits: u8) -> State {
    State {
        endpoints: [[0; 3]; 4],
        indices: IndexSet {
            bits: index_bits,
            values: [1 << (index_bits - 1); 16],
        },
    }
}

fn top_bit(bits: u8) -> u32 {
    1 << (bits - 1)
}

/// A field's stored form.
fn stored(value: u32, bits: u8) -> u16 {
    ((value ^ top_bit(bits)) << (16 - bits)) as u16
}

/// A stored field at `bits` precision.
fn predicted(stored: u16, bits: u8) -> u32 {
    (u32::from(stored) >> (16 - bits)) ^ top_bit(bits)
}

/// The symbol of the field of `endpoint`, `channel`: up to 16 bits for
/// endpoints 0 and 1, whose lanes split it over the two units.
fn field_symbol(lanes: &Lanes, block: usize, endpoint: usize, channel: usize) -> u32 {
    let (left, right) = (2 * block, 2 * block + 1);
    match endpoint {
        0 | 1 => {
            let lane = 2 + 3 * endpoint + channel;
            spread(lanes.get(lane, left)) | spread(lanes.get(lane, right)) << 1
        }
        2 => u32::from(lanes.get(8 + channel, left)),
        _ => u32::from(lanes.get(8 + channel, right)),
    }
}

/// Spreads the bits of `value` to the even bit positions.
fn spread(value: u8) -> u32 {
    (0..8).fold(0, |out, bit| out | u32::from(value >> bit & 1) << (2 * bit))
}

/// Decodes every block of a BC6H chunk.
pub fn decode(lanes: &Lanes, history: &[State], dst: &mut [u8]) -> Result<(), Error> {
    let mut states: Vec<State> = Vec::with_capacity(dst.len() / 16);
    for (block, out) in dst.chunks_exact_mut(16).enumerate() {
        let mode_number = usize::from(lanes.get(MODE_LANE, 2 * block));
        let mode = MODES
            .get(mode_number)
            .ok_or(Error::Corrupt("unknown BC6H mode"))?;
        let partition = usize::from(lanes.get(MODE_LANE, 2 * block + 1));
        if partition >= 32 {
            return Err(Error::Corrupt("BC6H partition out of range"));
        }
        let (endpoint_back, index_back) = modal::references(lanes, block);
        let zero = zero_state(mode.index_bits());
        let endpoint_ref = state_of(
            modal::reference(block, endpoint_back, &states, history),
            &zero,
        );
        let index_ref = state_of(modal::reference(block, index_back, &states, history), &zero);
        let (fields, state) = decode_block(lanes, block, mode, endpoint_ref, index_ref);
        out.copy_from_slice(&pack(mode, partition, &fields, &state.indices));
        states.push(state);
    }
    Ok(())
}

fn state_of<'a>(reference: Reference<'a, State>, zero: &'a State) -> &'a State {
    match reference {
        Reference::None => zero,
        Reference::Block(state) => state,
    }
}

/// One block's fields and state.
fn decode_block(
    lanes: &Lanes,
    block: usize,
    mode: &Mode,
    endpoint_ref: &State,
    index_ref: &State,
) -> ([[u32; 3]; 4], State) {
    let mut fields = [[0u32; 3]; 4];
    let mut endpoints = [[0u16; 3]; 4];
    for endpoint in 0..2 * mode.regions {
        for channel in 0..3 {
            let bits = mode.field_bits(endpoint, channel);
            let base = predicted(endpoint_ref.endpoints[endpoint][channel], bits) as i32;
            let symbol = field_symbol(lanes, block, endpoint, channel);
            let value = ((base + zigzag_wide(symbol)) & ((1 << bits) - 1)) as u32;
            fields[endpoint][channel] = value;
            endpoints[endpoint][channel] = stored(value, bits);
        }
    }
    if mode.regions == 1 {
        for channel in 0..3 {
            endpoints[2][channel] = if mode.transformed {
                (fields[0][channel] << (16 - mode.delta_bits[channel])) as u16
            } else {
                endpoints[0][channel]
            };
            endpoints[3][channel] = endpoints[1][channel];
        }
    }
    let bits = mode.index_bits();
    let indices = modal::decode_indices(
        lanes,
        block,
        INDEX_LANES,
        bits,
        index_ref.indices.converted(bits),
    );
    (fields, State { endpoints, indices })
}

/// The 16 bytes of a BC6H block.
fn pack(mode: &Mode, partition: usize, fields: &[[u32; 3]; 4], indices: &IndexSet) -> [u8; 16] {
    let mut out = BitWriter::default();
    out.put(mode.code, mode.code_bits);
    for run in mode.layout {
        let field = fields[usize::from(run.endpoint)][usize::from(run.channel)];
        out.put(field >> run.low, u32::from(run.count));
    }
    if mode.regions == 2 {
        out.put(partition as u32, 5);
    }
    out.put_indices(indices, |p| modal::is_anchor(p, mode.regions, partition));
    out.finish()
}
