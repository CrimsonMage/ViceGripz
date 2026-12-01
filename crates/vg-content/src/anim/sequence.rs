//! One sequence of an animation: a run of frames whose values are stored
//! as channels, each a number per frame (or one number for all of them)
//! that is one component of one of the animation's tracks.
//!
//! A sequence is a 0x20-byte header and its data. The header: +0x04 the
//! data's length, +0x0c where the frame data starts in it, +0x16 the
//! frames, +0x18 the bytes a frame takes, +0x1e the number of channel
//! kinds (11). The data, in order:
//!
//! 1. the channels' definitions, grouped by kind (0 to 10), ending where
//!    the frame data starts;
//! 2. the frame data: per frame a row of bits read from the lowest bit
//!    of the first byte up, holding the kind 3 values, then the kind 4
//!    values, then the kind 5 indices, each kind in its channels' order;
//! 3. sixteen-bit counts of the channels of each kind;
//! 4. per kind a list of sixteen-bit words, one per channel, each
//!    `track << 2 | component`, the list padded to a multiple of four.
//!
//! The kinds ([`Kind`]): constants (a quaternion by its x, y and z, a
//! vector, a number), numbers per frame (a float; an unsigned number of
//! some bits scaled by a step and moved by an offset; an index into a
//! table of such numbers), markers that say how a quaternion track is
//! made of its components, and numbers coded by their second
//! differences in chunks of 64 frames (kind 10, [`deltas`]).
//!
//! Read as the format's own fields and counts state them; the meaning
//! of each kind was checked against the data (a quaternion rebuilt from
//! three stored components is a unit one; consecutive sequences agree on
//! the frame they share).

/// The kinds of channel a sequence may hold.
pub const KINDS: usize = 11;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// Reads bits from the lowest bit of the first byte up.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `count` bits (up to 32) as a number; past the end, zeros.
    fn take(&mut self, count: u32) -> u32 {
        let value = bits_at(self.bytes, self.at, count);
        self.at += count as usize;
        value
    }

    /// The number of zero bits before the next one bit, which is passed.
    fn unary(&mut self) -> u32 {
        let mut zeros = 0;
        while self.take(1) == 0 && zeros < 32 {
            zeros += 1;
        }
        zeros
    }
}

/// `count` bits (up to 32) starting at bit `at` of `bytes`, lowest first.
fn bits_at(bytes: &[u8], at: usize, count: u32) -> u32 {
    let mut value = 0u64;
    let first = at / 8;
    for k in 0..8 {
        value |= u64::from(bytes.get(first + k).copied().unwrap_or(0)) << (8 * k);
    }
    let value = value >> (at % 8);
    if count >= 32 { value as u32 } else { (value & ((1u64 << count) - 1)) as u32 }
}

/// What a channel holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Kind 0: a unit quaternion for every frame, by its x, y and z (w
    /// the positive root).
    ConstantQuaternion([f32; 3]),
    /// Kind 1: a vector for every frame.
    ConstantVector([f32; 3]),
    /// Kind 2: a number for every frame.
    Constant(f32),
    /// Kind 3: a float per frame, 32 bits of the frame's row from `bit`.
    Float { bit: usize },
    /// Kind 4: `bits` bits of the frame's row from `bit`, times `step`
    /// plus `offset`.
    Quantized { bit: usize, bits: u32, step: f32, offset: f32 },
    /// Kind 5: `index_bits` bits of the row from `bit` index a table of
    /// numbers of `value_bits` bits each, times `step` plus `offset`.
    Indexed { bit: usize, index_bits: u32, value_bits: u32, table: Vec<u32>, step: f32, offset: f32 },
    /// Kind 7: the quaternion track's component at this channel's place
    /// is the positive root of one minus the squares of its other three,
    /// which are stored in order in the other places.
    Rebuilt,
    /// Kind 8: the quaternion track stores all four components.
    Four,
    /// Kind 10: a value per frame, decoded from its second differences.
    Decoded(Vec<f32>),
    /// Kinds 6 and 9 (not seen in the data).
    Unknown,
}

/// A channel: what it holds and which track's component it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub kind: Kind,
    pub track: u16,
    pub component: u8,
}

/// A sequence read: its frames and channels.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence<'a> {
    pub frames: usize,
    bytes_per_frame: usize,
    rows: &'a [u8],
    pub channels: Vec<Channel>,
}

/// The size of a sequence's header.
pub const HEADER: usize = 0x20;

impl<'a> Sequence<'a> {
    /// The sequence whose header starts at `at` of `system`.
    pub fn read(system: &'a [u8], at: usize) -> Option<Sequence<'a>> {
        let length = u32_at(system, at + 4)? as usize;
        let rows_at = u32_at(system, at + 0x0c)? as usize;
        let frames = usize::from(u16_at(system, at + 0x16)?);
        let bytes_per_frame = usize::from(u16_at(system, at + 0x18)?);
        if usize::from(*system.get(at + 0x1e)?) != KINDS || frames == 0 {
            return None;
        }
        let data = system.get(at + HEADER..at + HEADER + length)?;
        let rows = data.get(rows_at..rows_at + frames * bytes_per_frame)?;
        let tables = rows_at + frames * bytes_per_frame;
        let counts: Vec<usize> = (0..KINDS).map(|k| u16_at(data, tables + 2 * k).map(usize::from)).collect::<Option<_>>()?;
        let mut names = tables + 2 * KINDS;
        let mut definitions = Definitions { data, at: 0, frames, row_bit: 0 };
        let mut channels = Vec::new();
        // The row's bits are laid out kind 3, then 4, then 5: kind by kind
        // in order, as the definitions are.
        for (kind, &count) in counts.iter().enumerate() {
            for i in 0..count {
                let name = u16_at(data, names + 2 * i)?;
                let kind = definitions.next(kind)?;
                channels.push(Channel { kind, track: name >> 2, component: (name & 3) as u8 });
            }
            names += 2 * count.next_multiple_of(4);
        }
        (definitions.at == rows_at).then_some(Sequence { frames, bytes_per_frame, rows, channels })
    }

    /// The value of a channel at `frame` (of this sequence); markers and
    /// constant quaternions and vectors give their first number.
    pub fn value(&self, channel: &Channel, frame: usize) -> f32 {
        let frame = frame.min(self.frames - 1);
        let row = &self.rows[frame * self.bytes_per_frame..(frame + 1) * self.bytes_per_frame];
        match &channel.kind {
            Kind::ConstantQuaternion(v) | Kind::ConstantVector(v) => v[0],
            Kind::Constant(v) => *v,
            Kind::Float { bit } => f32::from_bits(bits_at(row, *bit, 32)),
            Kind::Quantized { bit, bits, step, offset } => bits_at(row, *bit, *bits) as f32 * step + offset,
            Kind::Indexed { bit, index_bits, value_bits, table, step, offset } => {
                let index = bits_at(row, *bit, *index_bits) as usize;
                let bytes: Vec<u8> = table.iter().flat_map(|w| w.to_le_bytes()).collect();
                bits_at(&bytes, index * *value_bits as usize, *value_bits) as f32 * step + offset
            }
            Kind::Decoded(values) => values.get(frame).copied().unwrap_or(0.0),
            Kind::Rebuilt | Kind::Four | Kind::Unknown => 0.0,
        }
    }
}

/// The channels' definitions as they are read, kind by kind.
struct Definitions<'a> {
    data: &'a [u8],
    at: usize,
    frames: usize,
    /// The next free bit of a frame's row.
    row_bit: usize,
}

impl Definitions<'_> {
    fn floats(&self, n: usize) -> Option<[f32; 3]> {
        let mut out = [0.0; 3];
        for (k, v) in out.iter_mut().take(n).enumerate() {
            *v = f32_at(self.data, self.at + 4 * k)?;
        }
        Some(out)
    }

    /// The definition of the next channel of kind `kind`.
    fn next(&mut self, kind: usize) -> Option<Kind> {
        let (read, size) = match kind {
            0 => (Kind::ConstantQuaternion(self.floats(3)?), 12),
            1 => (Kind::ConstantVector(self.floats(3)?), 12),
            2 => (Kind::Constant(self.floats(1)?[0]), 4),
            3 => {
                let bit = self.row_bit;
                self.row_bit += 32;
                (Kind::Float { bit }, 0)
            }
            4 => {
                let bits = u32_at(self.data, self.at)?.min(32);
                let [_, step, offset] = self.floats(3)?;
                let bit = self.row_bit;
                self.row_bit += bits as usize;
                (Kind::Quantized { bit, bits, step, offset }, 12)
            }
            5 => {
                let index_bits = u32_at(self.data, self.at)?.min(32);
                let value_bits = u32_at(self.data, self.at + 4)?.min(32);
                let words = u32_at(self.data, self.at + 8)? as usize;
                let step = f32_at(self.data, self.at + 12)?;
                let offset = f32_at(self.data, self.at + 16)?;
                let table = (0..words).map(|w| u32_at(self.data, self.at + 20 + 4 * w)).collect::<Option<_>>()?;
                let bit = self.row_bit;
                self.row_bit += index_bits as usize;
                (Kind::Indexed { bit, index_bits, value_bits, table, step, offset }, 20 + 4 * words)
            }
            7 => (Kind::Rebuilt, 0),
            8 => (Kind::Four, 0),
            10 => {
                let words = u32_at(self.data, self.at)? as usize;
                let channel = self.data.get(self.at..self.at + 4 * words)?;
                (Kind::Decoded(deltas(channel, self.frames)?), 4 * words)
            }
            _ => (Kind::Unknown, 0),
        };
        self.at += size;
        Some(read)
    }
}

/// A kind 10 channel's values (`channel` its words, the first its count).
///
/// The header: the channel's words, three bit widths `c1`, `c2`, `c3`
/// (bytes 4 to 6), a step and an offset. Then a stream of bits: per chunk
/// of 64 frames a `c1`-bit position (for jumping in; not needed here),
/// per chunk a `c2`-bit start value, then per group of eight differences
/// a width in unary (that many zeros, then a one). The last `8 c3` words
/// are eight lanes, word by word in turn: lane `j` holds difference `j`
/// of each group of eight, as many bits as the group's width. Per chunk
/// the value starts at its start and a speed at zero; each difference
/// (zigzag coded: even `u` is `u / 2`, odd is `-(u + 1) / 2`) is added to
/// the speed and the speed to the value.
pub fn deltas(channel: &[u8], frames: usize) -> Option<Vec<f32>> {
    let words = u32_at(channel, 0)? as usize;
    let (c1, c2, c3) = (u32::from(*channel.get(4)?), u32::from(*channel.get(5)?), *channel.get(6)? as usize);
    let step = f32_at(channel, 8)?;
    let offset = f32_at(channel, 12)?;
    if c1 > 32 || c2 > 32 || words < 4 + 8 * c3 {
        return None;
    }
    let chunks = frames.div_ceil(64);
    let mut head = Bits { bytes: channel.get(16..4 * words)?, at: 0 };
    head.at += chunks * c1 as usize;
    let starts: Vec<u32> = (0..chunks).map(|_| head.take(c2)).collect();
    let differences = frames.saturating_sub(1);
    let widths: Vec<u32> = (0..differences.div_ceil(8)).map(|_| head.unary()).collect();
    // The eight lanes, each its words in order.
    let lanes_at = 4 * (words - 8 * c3);
    let lanes: Vec<Vec<u8>> = (0..8)
        .map(|j| (0..c3).flat_map(|w| channel[lanes_at + 4 * (8 * w + j)..lanes_at + 4 * (8 * w + j) + 4].iter().copied()).collect())
        .collect();
    let mut lane_bit = [0usize; 8];
    let mut values = Vec::with_capacity(frames);
    let (mut value, mut speed) = (0i64, 0i64);
    for frame in 0..frames {
        // The difference that leads into this frame is read whatever it
        // is used for: the lanes hold one per frame after the first.
        let difference = frame.checked_sub(1).map(|d| {
            let (lane, width) = (d % 8, widths[d / 8]);
            let u = bits_at(&lanes[lane], lane_bit[lane], width);
            lane_bit[lane] += width as usize;
            zigzag(u)
        });
        match difference {
            Some(d) if frame % 64 != 0 => {
                speed += d;
                value += speed;
            }
            // A chunk starts at its own value, at rest.
            _ => {
                value = i64::from(starts[frame / 64]);
                speed = 0;
            }
        }
        values.push(value as f32 * step + offset);
    }
    Some(values)
}

/// A zigzag-coded number: 0, 1, 2, 3, ... are 0, -1, 1, -2, ...
fn zigzag(u: u32) -> i64 {
    let u = i64::from(u);
    if u % 2 == 0 { u / 2 } else { -(u + 1) / 2 }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes bits from the lowest up, as the format stores them.
    #[derive(Default)]
    pub(crate) struct BitWriter {
        pub bytes: Vec<u8>,
        at: usize,
    }

    impl BitWriter {
        pub fn put(&mut self, value: u32, count: u32) {
            for k in 0..count {
                if self.at / 8 >= self.bytes.len() {
                    self.bytes.push(0);
                }
                if value >> k & 1 == 1 {
                    self.bytes[self.at / 8] |= 1 << (self.at % 8);
                }
                self.at += 1;
            }
        }
    }

    fn unzigzag(v: i64) -> u32 {
        if v >= 0 { (2 * v) as u32 } else { (-2 * v - 1) as u32 }
    }

    /// Codes `values` (integers) as a kind 10 channel, as the format does.
    pub(crate) fn delta_channel(values: &[i64], step: f32, offset: f32) -> Vec<u8> {
        let frames = values.len();
        let chunks = frames.div_ceil(64);
        // Per transition the change of speed, the speed starting at 0 in
        // each chunk.
        let mut differences = Vec::new();
        for f in 1..frames {
            let speed = values[f] - values[f - 1];
            let before = if (f - 1) % 64 == 0 { 0 } else { values[f - 1] - values[f - 2] };
            differences.push(if f % 64 == 0 { 0 } else { speed - before });
        }
        // A chunk's first frame takes its start; the difference that
        // lands on it is not used by the decoder but still coded.
        let coded: Vec<u32> = differences.iter().map(|&d| unzigzag(d)).collect();
        let widths: Vec<u32> = coded.chunks(8).map(|g| g.iter().map(|&u| 32 - u.leading_zeros()).max().unwrap_or(0)).collect();
        let (c1, c2) = (8u32, 20u32);
        let mut head = BitWriter::default();
        for _ in 0..chunks {
            head.put(0, c1);
        }
        for c in 0..chunks {
            head.put(values[c * 64] as u32, c2);
        }
        for &w in &widths {
            head.put(0, w);
            head.put(1, 1);
        }
        let mut lanes: Vec<BitWriter> = (0..8).map(|_| BitWriter::default()).collect();
        for (i, &u) in coded.iter().enumerate() {
            lanes[i % 8].put(u, widths[i / 8]);
        }
        let c3 = lanes.iter().map(|l| l.bytes.len().div_ceil(4)).max().unwrap_or(0).max(1);
        let head_words = head.bytes.len().div_ceil(4);
        let words = 4 + head_words + 8 * c3;
        let mut out = Vec::new();
        out.extend((words as u32).to_le_bytes());
        out.extend([c1 as u8, c2 as u8, c3 as u8, 0]);
        out.extend(step.to_le_bytes());
        out.extend(offset.to_le_bytes());
        let mut head_bytes = head.bytes;
        head_bytes.resize(4 * head_words, 0);
        out.extend(head_bytes);
        for w in 0..c3 {
            for lane in &lanes {
                let mut word = [0u8; 4];
                for (k, b) in word.iter_mut().enumerate() {
                    *b = lane.bytes.get(4 * w + k).copied().unwrap_or(0);
                }
                out.extend(word);
            }
        }
        out
    }

    #[test]
    fn second_differences_decode_back_to_their_values() {
        // A curve over 150 frames (three chunks): it speeds up, turns,
        // and jumps at no chunk border.
        let values: Vec<i64> = (0..150i64).map(|f| 1000 + f * f / 3 - 7 * f + if f > 90 { (f - 90) * 11 } else { 0 }).collect();
        let channel = delta_channel(&values, 0.5, -3.0);
        let decoded = deltas(&channel, values.len()).unwrap();
        for (f, (&got, &want)) in decoded.iter().zip(&values).enumerate() {
            assert!((got - (want as f32 * 0.5 - 3.0)).abs() < 1e-3, "frame {f}: {got} against {want}");
        }
        assert_eq!(zigzag(0), 0);
        assert_eq!(zigzag(1), -1);
        assert_eq!(zigzag(4), 2);
    }

    /// A sequence of `frames` frames with the given channels: (kind,
    /// definition bytes, track, component), and each frame's row.
    pub(crate) fn sequence(frames: usize, channels: &[(usize, Vec<u8>, u16, u8)], rows: &[Vec<u8>]) -> Vec<u8> {
        let bytes_per_frame = rows.first().map_or(0, Vec::len);
        let mut definitions = Vec::new();
        let mut counts = [0u16; KINDS];
        let mut names: Vec<Vec<u16>> = vec![Vec::new(); KINDS];
        let mut sorted: Vec<&(usize, Vec<u8>, u16, u8)> = channels.iter().collect();
        sorted.sort_by_key(|c| c.0);
        for (kind, bytes, track, component) in sorted {
            definitions.extend(bytes);
            counts[*kind] += 1;
            names[*kind].push(track << 2 | u16::from(*component));
        }
        let mut data = definitions.clone();
        for row in rows {
            data.extend(row);
        }
        for c in counts {
            data.extend(c.to_le_bytes());
        }
        for mut list in names {
            list.resize(list.len().next_multiple_of(4), 0);
            for n in list {
                data.extend(n.to_le_bytes());
            }
        }
        let mut out = vec![0u8; HEADER];
        out[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
        out[0x0c..0x10].copy_from_slice(&(definitions.len() as u32).to_le_bytes());
        out[0x16..0x18].copy_from_slice(&(frames as u16).to_le_bytes());
        out[0x18..0x1a].copy_from_slice(&(bytes_per_frame as u16).to_le_bytes());
        out[0x1e] = KINDS as u8;
        out.extend(data);
        out
    }

    pub(crate) fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn a_sequence_reads_its_channels_and_their_frames() {
        // Track 0 a vector: x constant, y quantized (6 bits), z a float;
        // track 1 a number indexed through a table.
        let mut rows = Vec::new();
        for f in 0..3u32 {
            let mut w = BitWriter::default();
            w.put((1.5f32 + f as f32).to_bits(), 32); // kind 3
            w.put(10 + f, 6); // kind 4
            w.put(f % 2, 2); // kind 5 index
            w.bytes.resize(6, 0);
            rows.push(w.bytes);
        }
        let mut table = BitWriter::default();
        table.put(3, 5);
        table.put(9, 5);
        table.bytes.resize(4, 0);
        let mut indexed = Vec::new();
        for v in [2u32, 5, 1] {
            indexed.extend(v.to_le_bytes());
        }
        indexed.extend(floats(&[0.25, 1.0]));
        indexed.extend(&table.bytes);
        let mut quant = 6u32.to_le_bytes().to_vec();
        quant.extend(floats(&[0.5, -1.0]));
        let bytes = sequence(
            3,
            &[(2, floats(&[7.0]), 0, 0), (4, quant, 0, 1), (3, Vec::new(), 0, 2), (5, indexed, 1, 0)],
            &rows,
        );
        let s = Sequence::read(&bytes, 0).unwrap();
        assert_eq!(s.frames, 3);
        let by = |track: u16, component: u8| s.channels.iter().find(|c| c.track == track && c.component == component).unwrap();
        assert_eq!(s.value(by(0, 0), 2), 7.0);
        assert_eq!(s.value(by(0, 1), 2), 12.0 * 0.5 - 1.0);
        assert_eq!(s.value(by(0, 2), 1), 2.5);
        assert_eq!(s.value(by(1, 0), 0), 3.0 * 0.25 + 1.0);
        assert_eq!(s.value(by(1, 0), 1), 9.0 * 0.25 + 1.0);
    }
}
