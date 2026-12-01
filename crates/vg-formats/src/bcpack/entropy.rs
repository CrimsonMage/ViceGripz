//! BCPack's entropy layer: a chunk's byte stream to its lanes of symbols.
//!
//! The block fields of a format are split into lanes, each one symbol per
//! 8 output bytes (a "unit"). A lane is a chain of records; a record is
//!
//! ```text
//! mode  len_lo  [len_hi]  state (up to 4 bytes, big-endian)  payload …
//!   mode bits 0-3 model q, bit 4 restart the state after this record,
//!        bit 5 a second length byte follows, bits 6-7 width reduction
//!   length: len_lo + 1, or (len_lo | len_hi << 8) + 257 when extended
//! ```
//!
//! and its bytes are a byte-wise rANS stream (16-bit probabilities, state
//! in `[2^24, 2^32)`) under the static model the header names. An encoder
//! drops the zero bytes at the end of a record; the decoder shifts zeros
//! back in when a record runs out while the state is below `2^24`.
//!
//! All lanes share one stream with no directory: bytes go to lanes in the
//! order a fixed hardware scheduler asks for them. Each round the first 8
//! lanes (by number) that want a byte get one; a lane decodes at most one
//! symbol ahead of the slowest lane; merging a byte into the state takes a
//! round of its own. Reproducing those rules exactly is the only way to
//! know which lane the next byte belongs to. The scheduler as described in
//! Tim0219800's `bcpack-decoder` specification (MIT); record header and
//! state handling per Microsoft's MIT-licensed `silicon-rans` sample.

use super::Error;
use super::model::{Model, Models};

/// The rANS state's lower bound: a state below it takes another byte.
pub const STATE_LOW: u32 = 1 << 24;
/// Bytes a lane may be handed per round, over all lanes.
const READS_PER_ROUND: usize = 8;
const MODE_FLUSH: u8 = 0x10;
const MODE_EXTENDED: u8 = 0x20;
/// Bytes of the record length field after the mode byte.
const SHORT_LENGTH: usize = 1;
const EXTENDED_LENGTH: usize = 2;
const EXTENDED_BASE: usize = 257;
const MAX_STATE_BYTES: usize = 4;
/// Lanes a [`Served`] bit set can hold.
const MAX_LANES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Collecting a record header (mode, length, initial state).
    Header,
    /// Decoding a record.
    Run,
    /// Has every symbol.
    Done,
}

/// One lane's decoder.
#[derive(Debug, Clone)]
struct Lane<'m> {
    width: u32,
    phase: Phase,
    header: [u8; 1 + EXTENDED_LENGTH + MAX_STATE_BYTES],
    header_len: usize,
    /// The next record starts from a new state read from its header.
    restart: bool,
    model: Option<&'m Model>,
    /// A fetched byte not yet shifted into the state.
    fetched: Option<u8>,
    /// Payload bytes of the record not fetched yet.
    budget: usize,
    state: u32,
    /// Decoded a symbol the slowest lane has not reached yet.
    ahead: bool,
    /// Finished its header this round: waits a round.
    fresh: bool,
    decoded: usize,
}

impl<'m> Lane<'m> {
    fn new(width: u32) -> Lane<'m> {
        Lane {
            width,
            phase: Phase::Header,
            header: [0; 1 + EXTENDED_LENGTH + MAX_STATE_BYTES],
            header_len: 0,
            restart: true,
            model: None,
            fetched: None,
            budget: 0,
            state: 0,
            ahead: false,
            fresh: false,
            decoded: 0,
        }
    }

    fn wants_byte(&self) -> bool {
        match self.phase {
            Phase::Header => true,
            Phase::Run => {
                self.fetched.is_none() && self.budget > 0 && (self.state < STATE_LOW || !self.ahead)
            }
            Phase::Done => false,
        }
    }

    /// Takes one stream byte, a header byte or the next payload byte.
    fn take(&mut self, byte: u8, models: &'m Models) -> Result<(), Error> {
        if self.phase == Phase::Run {
            self.fetched = Some(byte);
            self.budget -= 1;
            return Ok(());
        }
        self.header[self.header_len] = byte;
        self.header_len += 1;
        self.try_finish_header(models)
    }

    fn try_finish_header(&mut self, models: &'m Models) -> Result<(), Error> {
        let mode = self.header[0];
        let length_bytes = if mode & MODE_EXTENDED != 0 {
            EXTENDED_LENGTH
        } else {
            SHORT_LENGTH
        };
        if self.header_len < 1 + length_bytes {
            return Ok(());
        }
        let total = if length_bytes == EXTENDED_LENGTH {
            usize::from(u16::from_le_bytes([self.header[1], self.header[2]])) + EXTENDED_BASE
        } else {
            usize::from(self.header[1]) + 1
        };
        let state_bytes = if self.restart {
            total.min(MAX_STATE_BYTES)
        } else {
            0
        };
        if self.header_len < 1 + length_bytes + state_bytes {
            return Ok(());
        }
        if mode & MODE_FLUSH == 0 {
            return Err(Error::Unsupported("a record that keeps its state"));
        }
        let reduction = u32::from(mode >> 6);
        if reduction >= self.width {
            return Err(Error::Corrupt("record symbol width"));
        }
        if self.restart {
            let state = &self.header[1 + length_bytes..self.header_len];
            self.state = state.iter().fold(0, |acc, &b| acc << 8 | u32::from(b));
        }
        self.model = Some(models.get(usize::from(mode & 0x0f), self.width - reduction));
        self.restart = mode & MODE_FLUSH != 0;
        self.budget = total - state_bytes;
        self.header_len = 0;
        self.phase = Phase::Run;
        self.fresh = true;
        Ok(())
    }

    /// Shifts in the trimmed zero bytes of a record that has run out.
    fn restore_zeros(&mut self) {
        if self.budget == 0 && self.fetched.is_none() {
            while self.state < STATE_LOW {
                self.state <<= 8;
            }
        }
    }

    fn merge_fetched(&mut self) {
        if let Some(byte) = self.fetched.take() {
            self.state = self.state << 8 | u32::from(byte);
        }
    }

    fn record_ended(&self) -> bool {
        self.budget == 0
            && self.fetched.is_none()
            && self.state >= STATE_LOW
            && (self.state == STATE_LOW || self.state & 0xffff == 0)
    }

    /// Closes a finished record: the lane is done or reads the next header.
    fn end_record(&mut self, units: usize) -> Result<(), Error> {
        if self.state != STATE_LOW {
            return Err(Error::Corrupt("record ends in a wrong state"));
        }
        self.phase = if self.decoded == units {
            Phase::Done
        } else {
            Phase::Header
        };
        Ok(())
    }

    /// One round of decoding work after the reads.
    fn step(&mut self, stalled: bool, symbols: &mut [u8], units: usize) -> Result<(), Error> {
        if !self.settle() {
            return Ok(());
        }
        if self.record_ended() {
            return self.end_record(units);
        }
        if self.ahead || stalled {
            return Ok(());
        }
        if self.decoded == units {
            return Err(Error::Corrupt("a lane has more symbols than the chunk"));
        }
        self.decode_symbol(symbols)?;
        if self.state < STATE_LOW {
            self.merge_fetched();
        }
        self.restore_zeros();
        if self.record_ended() {
            return self.end_record(units);
        }
        Ok(())
    }

    /// The part of a round before a symbol can be decoded: a lane that
    /// just read its header waits, and a state below the bound takes the
    /// fetched byte (which uses up the round) or the trimmed zeros. False
    /// when the round is used up.
    fn settle(&mut self) -> bool {
        if self.phase != Phase::Run {
            return false;
        }
        if self.fresh {
            self.fresh = false;
            return false;
        }
        if self.state >= STATE_LOW {
            return true;
        }
        if self.fetched.is_some() {
            self.merge_fetched();
            return false;
        }
        self.restore_zeros();
        self.budget == 0
    }

    fn decode_symbol(&mut self, symbols: &mut [u8]) -> Result<(), Error> {
        let model = self.model.ok_or(Error::Corrupt("no record"))?;
        let slot = self.state & 0xffff;
        let found = model
            .decode(slot)
            .ok_or(Error::Corrupt("record ends before its bytes"))?;
        self.state = found.frequency * (self.state >> 16) + slot - found.start;
        symbols[self.decoded] = found.symbol as u8;
        self.decoded += 1;
        self.ahead = true;
        Ok(())
    }
}

/// Decodes the lanes of one chunk.
///
/// `widths` gives each lane's symbol width; every lane yields `units`
/// symbols. The result is lane-major: symbol `u` of lane `l` is at
/// `l * units + u`. The whole stream must be consumed exactly.
pub fn decode_lanes(
    stream: &[u8],
    widths: &[u32],
    units: usize,
    models: &Models,
) -> Result<Vec<u8>, Error> {
    let mut position = 0usize;
    let symbols = schedule(widths, units, models, |_lane| {
        let byte = *stream.get(position).ok_or(Error::Truncated)?;
        position += 1;
        Ok(byte)
    })?;
    if position != stream.len() {
        return Err(Error::Corrupt("bytes left after the last record"));
    }
    Ok(symbols)
}

/// Runs the scheduler: `next_byte(lane)` hands out the next stream byte,
/// which goes to `lane`. Decoding takes it from the shared stream; an
/// encoder replays the scheduler with each lane's own bytes to learn the
/// order to write them in.
pub fn schedule(
    widths: &[u32],
    units: usize,
    models: &Models,
    mut next_byte: impl FnMut(usize) -> Result<u8, Error>,
) -> Result<Vec<u8>, Error> {
    if widths.len() > MAX_LANES {
        return Err(Error::Unsupported("more lanes than the scheduler handles"));
    }
    let mut lanes: Vec<Lane> = widths.iter().map(|&w| Lane::new(w)).collect();
    let mut symbols = vec![0u8; widths.len() * units];
    let mut units_done = 0usize;
    let round_limit = 24 * units + 256;
    for _ in 0..round_limit {
        let served = read_round(&mut lanes, models, &mut next_byte)?;
        match decode_round(&mut lanes, &served, &mut symbols, units, units_done)? {
            RoundEnd::Finished => return Ok(symbols),
            RoundEnd::UnitComplete => {
                lanes.iter_mut().for_each(|lane| lane.ahead = false);
                units_done += 1;
            }
            RoundEnd::Continue => {}
        }
    }
    Err(Error::Corrupt("the lanes do not finish"))
}

/// How a round left the lanes.
enum RoundEnd {
    /// Every lane has all its symbols.
    Finished,
    /// Every lane has decoded the next unit's symbol (step 4).
    UnitComplete,
    Continue,
}

/// Step 3 of a round, every lane in order, and what step 4 and the end
/// test need.
fn decode_round(
    lanes: &mut [Lane],
    served: &Served,
    symbols: &mut [u8],
    units: usize,
    units_done: usize,
) -> Result<RoundEnd, Error> {
    let (mut finished, mut unit_complete) = (true, true);
    for (index, lane) in lanes.iter_mut().enumerate() {
        let stalled = lane.phase == Phase::Run && served.wanted(index) && !served.got(index);
        lane.step(
            stalled,
            &mut symbols[index * units..(index + 1) * units],
            units,
        )?;
        let done = lane.phase == Phase::Done;
        finished &= done;
        unit_complete &= lane.ahead || (done && lane.decoded > units_done);
    }
    Ok(if finished {
        RoundEnd::Finished
    } else if unit_complete {
        RoundEnd::UnitComplete
    } else {
        RoundEnd::Continue
    })
}

/// Which lanes asked for a byte in a round and which were served, as bit
/// sets.
struct Served {
    wanted: u64,
    got: u64,
}

impl Served {
    fn wanted(&self, lane: usize) -> bool {
        self.wanted >> lane & 1 != 0
    }

    fn got(&self, lane: usize) -> bool {
        self.got >> lane & 1 != 0
    }
}

/// Steps 1 and 2 of a round: requests by lane number, then the reads.
fn read_round<'m>(
    lanes: &mut [Lane<'m>],
    models: &'m Models,
    next_byte: &mut impl FnMut(usize) -> Result<u8, Error>,
) -> Result<Served, Error> {
    let mut served = Served { wanted: 0, got: 0 };
    let mut reads = 0;
    for (index, lane) in lanes.iter_mut().enumerate() {
        if !lane.wants_byte() {
            continue;
        }
        served.wanted |= 1 << index;
        if reads == READS_PER_ROUND {
            continue;
        }
        reads += 1;
        served.got |= 1 << index;
        lane.take(next_byte(index)?, models)?;
    }
    Ok(served)
}
