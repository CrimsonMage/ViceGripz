//! XMA2 audio: the console's packets of WMA Pro frames, and a decoder of
//! the frames to 16-bit samples.
//!
//! A stream is a row of 2048-byte packets. Each packet starts with a 32-bit
//! header (big-endian: 6 bits the number of frames that start in it, 15 the
//! bit where the first of them starts after the header, 3 bits of metadata,
//! 8 the number of packets to skip to this stream's next one); the frames'
//! bits run on from packet to packet past the headers. A frame starts with
//! its length in bits (15 bits, the length field included); a length of all
//! ones (or one too short to be a frame) fills the rest of a packet.
//!
//! A frame is one WMA Pro frame of 512 samples per channel, split into up
//! to four blocks of 512, 256 or 128 samples. Each block sends a
//! quantization step, scale factors per band and the quantized spectrum
//! ([`spectrum`]); the decoder scales the spectrum, transforms it back with
//! an inverse MDCT and overlaps neighbouring blocks with sine windows
//! ([`transform`]). The codebooks are WMA Pro's own, from FFmpeg
//! ([`codebooks`]); the decoder here is our own. Mono streams only: every
//! XMA stream of the title is mono.

mod bits;
// The tables keep their columns.
#[rustfmt::skip]
mod codebooks;
mod huffman;
mod spectrum;
mod transform;

use bits::BitReader;
use spectrum::{Bands, Codebooks, CoefficientLayout, ScaleFactors};
use transform::InverseMdct;

/// Bytes of a packet.
pub const PACKET_BYTES: usize = 2048;
/// Samples per channel of a frame.
pub const FRAME_SAMPLES: usize = 512;
/// Samples per channel of the shortest block of a frame.
pub const SUBFRAME_SAMPLES: usize = 128;

const PACKET_BITS: usize = PACKET_BYTES * 8;
const PACKET_HEADER_BITS: usize = 32;
/// Bits of a frame's length field.
const LENGTH_BITS: u32 = 15;
/// The length that marks the rest of a packet as filler.
const FILLER: u32 = 0x7FFF;
/// Block sizes of a frame: 512, 256 and 128 samples.
const BLOCK_SIZES: usize = 3;
/// The quantization step every block starts from: 90 dB for 16-bit audio.
const BASE_QUANT_STEP: i32 = 90;

/// Why a frame could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XMA: {}", self.0)
    }
}

impl std::error::Error for Error {}

/// The header of one packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet {
    /// Frames that start in the packet.
    pub frames: u32,
    /// Where the first of them starts, in bits after the header.
    pub first_frame_bit: u32,
    /// Packets of other streams to skip after this one.
    pub skip: u32,
}

/// The header of packet `index` of `data`.
pub fn packet(data: &[u8], index: usize) -> Option<Packet> {
    let at = index.checked_mul(PACKET_BYTES)?;
    let header = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?);
    Some(Packet {
        frames: header >> 26,
        first_frame_bit: header >> 11 & 0x7FFF,
        skip: header & 0xFF,
    })
}

/// One frame, its bits gathered from the packets it spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The frame's bits from its length field on, packed from the top bit.
    pub data: Vec<u8>,
    /// How many bits of `data` belong to the frame.
    pub bits: usize,
    /// Where the frame starts in the stream, in bits.
    pub start: usize,
    /// Where the next frame starts, if one does.
    pub next: Option<usize>,
}

/// Reads the frame that starts at bit `start` of the stream `data`.
pub fn read_frame(data: &[u8], start: usize) -> Option<Frame> {
    let length = frame_length(data, start)?;
    let mut cursor = StreamCursor { data, at: start };
    let mut out = vec![0u8; (length as usize).div_ceil(8)];
    for i in 0..length as usize {
        if cursor.read(1)? == 1 {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
    Some(Frame {
        data: out,
        bits: length as usize,
        start,
        next: next_frame(data, cursor.at),
    })
}

/// The length in bits of the frame that starts at bit `start` of `data`;
/// `None` for filler, or when `data` ends inside the length field.
pub fn frame_length(data: &[u8], start: usize) -> Option<u32> {
    let length = StreamCursor { data, at: start }.read(LENGTH_BITS as usize)?;
    (length != FILLER && length >= LENGTH_BITS).then_some(length)
}

/// Where the first frame at or after bit `at` of the stream starts: `at`
/// itself when a frame starts there, else, past filler or the packet's
/// end, the first frame of this stream's next packet that has one (a
/// packet's skip count says how many packets of other streams follow it).
/// `None` when `data` ends first.
pub fn next_frame(data: &[u8], at: usize) -> Option<usize> {
    let mut index = at.checked_sub(1)? / PACKET_BITS;
    let in_packet = at - index * PACKET_BITS;
    if PACKET_BITS - in_packet >= LENGTH_BITS as usize {
        let length = (StreamCursor { data, at }).peek_raw(LENGTH_BITS)?;
        if length != FILLER && length >= LENGTH_BITS {
            return Some(at);
        }
    }
    loop {
        index += 1 + packet(data, index)?.skip as usize;
        let header = packet(data, index)?;
        if header.frames > 0 {
            return Some(
                index * PACKET_BITS + PACKET_HEADER_BITS + header.first_frame_bit as usize,
            );
        }
    }
}

/// Reads stream bits across packets, past their headers and the packets
/// of other streams.
struct StreamCursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl StreamCursor<'_> {
    /// `count` bits (at most 32) of the stream from here on.
    fn read(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            if self.at.is_multiple_of(PACKET_BITS) {
                // A packet just ended (frames never start on a boundary).
                let ended = self.at / PACKET_BITS - 1;
                let skip = packet(self.data, ended)?.skip as usize;
                self.at += skip * PACKET_BITS + PACKET_HEADER_BITS;
            }
            let byte = *self.data.get(self.at / 8)?;
            value = value << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }

    /// `count` bits from here within this packet, headers not skipped.
    fn peek_raw(&self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for i in 0..count as usize {
            let bit = self.at + i;
            let byte = *self.data.get(bit / 8)?;
            value = value << 1 | u32::from(byte >> (7 - bit % 8) & 1);
        }
        Some(value)
    }
}

/// Decodes the frames of one stream, in order.
pub struct Decoder {
    channels: usize,
    books: Codebooks,
    bands: Bands,
    transforms: Vec<InverseMdct>,
    /// Sine windows by the log2 of their length.
    windows: Vec<Vec<f32>>,
    /// The frame being built, after half a frame of the one before.
    pending: Vec<f32>,
    /// Samples in the block before.
    previous_block: usize,
    factors: ScaleFactors,
}

impl Decoder {
    /// A decoder for a stream of `channels` channels at `sample_rate`.
    pub fn new(channels: usize, sample_rate: u32) -> Decoder {
        Decoder {
            channels,
            books: Codebooks::new(),
            bands: Bands::new(FRAME_SAMPLES, BLOCK_SIZES, coding_rate(sample_rate))
                .expect("every coding rate has bands"),
            transforms: (0..BLOCK_SIZES)
                .map(|i| InverseMdct::new(FRAME_SAMPLES >> i))
                .collect(),
            windows: (0..=FRAME_SAMPLES.trailing_zeros() as usize)
                .map(|bits| transform::sine_window(1 << bits))
                .collect(),
            pending: vec![0.0; FRAME_SAMPLES + FRAME_SAMPLES / 2],
            previous_block: FRAME_SAMPLES,
            factors: ScaleFactors::default(),
        }
    }

    /// Decodes the frame in the first `bits` bits of `data` and appends its
    /// samples to `out`. A frame that does not decode adds silence.
    pub fn decode(&mut self, data: &[u8], bits: usize, out: &mut Vec<i16>) -> Result<(), Error> {
        let result = if self.channels == 1 {
            self.frame(&mut BitReader::new(data, bits))
        } else {
            Err(Error("only mono streams are decoded"))
        };
        if result.is_err() {
            self.pending[FRAME_SAMPLES / 2..].fill(0.0);
        }
        self.emit(FRAME_SAMPLES, out);
        result
    }

    /// Appends the half frame still overlapping to `out`.
    pub fn flush(&mut self, out: &mut Vec<i16>) {
        self.emit(FRAME_SAMPLES / 2, out);
    }

    /// Moves `count` finished samples to `out` and shifts the rest down.
    fn emit(&mut self, count: usize, out: &mut Vec<i16>) {
        out.extend(self.pending[..count].iter().map(|&s| to_i16(s)));
        self.pending.copy_within(FRAME_SAMPLES.., 0);
        self.pending[FRAME_SAMPLES / 2..].fill(0.0);
    }

    fn frame(&mut self, reader: &mut BitReader) -> Result<(), Error> {
        reader.skip(LENGTH_BITS as usize)?;
        let blocks = read_tiling(reader)?;
        // Dynamic range compression gain, not applied.
        reader.skip(8)?;
        if reader.bit()? {
            // Samples to trim at the start and the end of the stream.
            for _ in 0..2 {
                if reader.bit()? {
                    reader.skip(10)?;
                }
            }
        }
        self.factors.start_frame();
        let mut offset = 0;
        for (index, &length) in blocks.iter().enumerate() {
            self.block(reader, offset, length, index == 0)?;
            offset += length;
        }
        Ok(())
    }

    fn block(
        &mut self,
        reader: &mut BitReader,
        offset: usize,
        length: usize,
        first: bool,
    ) -> Result<(), Error> {
        let size = (FRAME_SAMPLES / length).trailing_zeros() as usize;
        skip_filler(reader)?;
        if reader.bit()? {
            return Err(Error("a block with its reserved bit set"));
        }
        let start = FRAME_SAMPLES / 2 + offset;
        if reader.bit()? {
            let spectrum = self.spectrum(reader, length, size, first)?;
            // Back to full scale at 1.0: halved block length, 16-bit range.
            let scale = 2.0 / length as f64 / 32768.0;
            self.transforms[size].samples(
                &spectrum,
                scale,
                &mut self.pending[start..start + length],
            );
        } else {
            self.pending[start..start + length].fill(0.0);
        }
        let window_length = self.previous_block.min(length);
        let window = &self.windows[window_length.trailing_zeros() as usize];
        transform::overlap(
            &mut self.pending[start - window_length / 2..start + window_length / 2],
            window,
        );
        self.previous_block = length;
        Ok(())
    }

    /// Reads a block's spectrum and scales it by its quantization step and
    /// scale factors.
    fn spectrum(
        &mut self,
        reader: &mut BitReader,
        length: usize,
        size: usize,
        first: bool,
    ) -> Result<Vec<f32>, Error> {
        let layout = read_vector_count(reader, length)?;
        let quant_step = read_quant_step(reader)?;
        let (factors, largest) =
            self.factors
                .read(reader, &self.books, &self.bands, size, first)?;
        let mut coefficients = if reader.remaining() > 0 {
            spectrum::read_coefficients(reader, &self.books, layout)?
        } else {
            vec![0.0; length]
        };
        let edges = self.bands.edges(size);
        for (band, factor) in factors.iter().enumerate() {
            let exponent = quant_step - (largest - factor) * self.factors.step;
            let gain = 10f64.powf(f64::from(exponent) / 20.0) as f32;
            let end = edges[band + 1].min(length);
            for value in &mut coefficients[edges[band]..end] {
                *value *= gain;
            }
        }
        Ok(coefficients)
    }
}

/// The rates XMA codes at; the scale-factor bands follow the stream's rate
/// rounded up to one of them. (A few of the title's streams say 32,007 Hz
/// and similar: they are coded as 44.1 kHz.)
const CODING_RATES: [u32; 4] = [24_000, 32_000, 44_100, 48_000];

fn coding_rate(sample_rate: u32) -> u32 {
    CODING_RATES
        .into_iter()
        .find(|&rate| sample_rate <= rate)
        .unwrap_or(48_000)
}

/// The lengths of a frame's blocks, in order.
fn read_tiling(reader: &mut BitReader) -> Result<Vec<usize>, Error> {
    // Whether every channel has the same blocks; one channel always does.
    reader.skip(1)?;
    let mut blocks = Vec::new();
    let mut offset = 0;
    while offset < FRAME_SAMPLES {
        let length = read_block_length(reader, offset)?;
        offset += length;
        if offset > FRAME_SAMPLES {
            return Err(Error("blocks longer than their frame"));
        }
        blocks.push(length);
    }
    Ok(blocks)
}

/// A block's length: a whole frame, or a half or a quarter of it. The last
/// quarter of a frame can only be a quarter.
fn read_block_length(reader: &mut BitReader, offset: usize) -> Result<usize, Error> {
    if offset == FRAME_SAMPLES - SUBFRAME_SAMPLES {
        return Ok(SUBFRAME_SAMPLES);
    }
    let halvings = if reader.bit()? {
        1 + reader.read(1)?
    } else {
        0
    };
    Ok(FRAME_SAMPLES >> halvings)
}

/// Skips the filler bits a block may start with.
fn skip_filler(reader: &mut BitReader) -> Result<(), Error> {
    if !reader.bit()? {
        return Ok(());
    }
    let mut count = reader.read(2)? as usize;
    if count == 0 {
        let size = reader.read(4)?;
        count = reader.read(size)? as usize + 1;
    }
    reader.skip(count)
}

/// How many of a block's coefficients may be vector coded.
fn read_vector_count(reader: &mut BitReader, length: usize) -> Result<CoefficientLayout, Error> {
    let sent = reader.bit()?;
    let vector_count = if sent {
        let bits = usize::BITS - length.div_ceil(4).leading_zeros();
        let count = (reader.read(bits)? as usize) << 2;
        if count > length {
            return Err(Error("more vector-coded coefficients than the block has"));
        }
        count
    } else {
        length
    };
    Ok(CoefficientLayout {
        length,
        vector_count,
        vector_count_sent: sent,
    })
}

/// The block's quantization step in dB: a 6-bit change from the base,
/// extended by 5-bit groups when it is at either end of its range.
fn read_quant_step(reader: &mut BitReader) -> Result<i32, Error> {
    let change = reader.signed(6)?;
    if change != -32 && change != 31 {
        return Ok(BASE_QUANT_STEP + change);
    }
    let mut extra = 0;
    loop {
        if reader.remaining() < 5 {
            break;
        }
        let group = reader.read(5)? as i32;
        extra += group;
        if group != 31 {
            break;
        }
    }
    Ok(BASE_QUANT_STEP + change + if change == 31 { extra } else { -extra })
}

fn to_i16(sample: f32) -> i16 {
    (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes bits from the top of each byte.
    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl BitWriter {
        fn put(&mut self, value: u32, count: u32) {
            for i in (0..count).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                if value >> i & 1 == 1 {
                    *self.bytes.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
                }
                self.bits += 1;
            }
        }

        /// The code of `symbol` in a codebook given in code order.
        fn code(&mut self, entries: impl IntoIterator<Item = (u16, u8)>, symbol: u16) {
            let mut next = 0u64;
            for (s, length) in entries {
                if s == symbol {
                    self.put((next >> (32 - u32::from(length))) as u32, u32::from(length));
                    return;
                }
                next += 1 << (32 - u32::from(length));
            }
            panic!("no symbol {symbol}");
        }
    }

    /// A frame of one whole-frame block: silent, or with coefficient
    /// `bin` at level 1 under every scale factor 45 and step 90 dB.
    fn frame(bin: Option<usize>) -> (Vec<u8>, usize) {
        let mut w = BitWriter::default();
        w.put(0, LENGTH_BITS); // length, set below
        w.put(1, 1); // the same blocks in every channel
        w.put(0, 1); // a whole-frame block
        w.put(0, 8); // compression gain
        w.put(0, 1); // no trimming
        w.put(0, 1); // no filler
        w.put(0, 1); // reserved
        w.put(u32::from(bin.is_some()), 1); // coefficients sent
        if let Some(bin) = bin {
            w.put(0, 1); // every coefficient may be vector coded
            w.put(0, 6); // step change 0
            w.put(0, 2); // scale factor step 1: start value 45
            let bands = Bands::new(FRAME_SAMPLES, BLOCK_SIZES, 32_000).unwrap();
            for _ in 0..bands.edges(0).len() - 1 {
                w.code(codebooks::SCALE_CODEBOOK, 60); // no change
            }
            w.put(0, 1); // run-level table 0
            // Vectors of zeros up to past the switch to run-level coding.
            let zeros_symbol = 1;
            for _ in 0..1 {
                w.code(
                    codebooks::VEC4_SYMBOLS
                        .iter()
                        .copied()
                        .zip(codebooks::VEC4_LENGTHS),
                    zeros_symbol,
                );
            }
            // Escape: level 1 after a long run, positive.
            w.code(
                codebooks::COEF0_SYMBOLS
                    .iter()
                    .copied()
                    .zip(codebooks::COEF0_LENGTHS),
                0,
            );
            w.put(0, 1);
            w.put(1, 8); // level 1 in 8 bits
            w.put(1, 1);
            w.put(1, 1);
            w.put(0, 1); // a run in `escape_bits` bits
            w.put((bin - 4 - 4) as u32, 9);
            w.put(1, 1); // positive
            w.code(
                codebooks::COEF0_SYMBOLS
                    .iter()
                    .copied()
                    .zip(codebooks::COEF0_LENGTHS),
                1,
            );
        }
        w.put(0, 2); // trailer
        let bits = w.bits;
        for i in 0..LENGTH_BITS {
            if bits >> (LENGTH_BITS - 1 - i) & 1 == 1 {
                w.bytes[i as usize / 8] |= 0x80 >> (i % 8);
            }
        }
        (w.bytes, bits)
    }

    #[test]
    fn a_frame_without_coefficients_is_silence() {
        let (data, bits) = frame(None);
        let mut decoder = Decoder::new(1, 32_000);
        let mut out = Vec::new();
        decoder.decode(&data, bits, &mut out).unwrap();
        decoder.flush(&mut out);
        assert_eq!(out.len(), FRAME_SAMPLES + FRAME_SAMPLES / 2);
        assert!(out.iter().all(|&s| s == 0));
    }

    #[test]
    fn one_coefficient_gives_a_tone_of_its_frequency() {
        let bin = 40;
        let (data, bits) = frame(Some(bin));
        let mut decoder = Decoder::new(1, 32_000);
        let mut out = Vec::new();
        decoder.decode(&data, bits, &mut out).unwrap();
        decoder
            .decode(&frame(None).0, frame(None).1, &mut out)
            .unwrap();
        // The block's full inverse MDCT spans the first 1024 samples, under
        // a sine window of that length, at a gain of 10^(90/20) * 2 / 512
        // on the 16-bit scale.
        let gain = 10f64.powf(4.5) * 2.0 / 512.0;
        let n = FRAME_SAMPLES as f64;
        let pi = std::f64::consts::PI;
        for t in [5usize, 200, 300, 511, 600, 1000] {
            // The format's transform is the textbook one negated.
            let basis = -(pi / n * (t as f64 + 0.5 + n / 2.0) * (bin as f64 + 0.5)).cos();
            let window = ((t as f64 + 0.5) * pi / (2.0 * n)).sin();
            let expected = gain * basis * window;
            assert!(
                (f64::from(out[t]) - expected).abs() <= 1.0,
                "{t}: {} vs {expected}",
                out[t]
            );
        }
    }

    #[test]
    fn odd_rates_code_at_the_next_xma_rate() {
        assert_eq!(coding_rate(32_000), 32_000);
        assert_eq!(coding_rate(32_007), 44_100);
        assert_eq!(coding_rate(11_025), 24_000);
        assert_eq!(coding_rate(96_000), 48_000);
    }

    #[test]
    fn packets_and_frames_are_read_across_headers() {
        // Two packets; the first frame starts 8 bits in and runs into the
        // second packet; the second frame starts right after it.
        let mut stream = vec![0u8; 2 * PACKET_BYTES];
        let frame_bits = PACKET_BITS - 32 - 8 + 100;
        let header = |frames: u32, first: u32| (frames << 26 | first << 11).to_be_bytes();
        stream[..4].copy_from_slice(&header(1, 8));
        stream[PACKET_BYTES..PACKET_BYTES + 4].copy_from_slice(&header(1, 100));
        let mut put = |at: usize, value: u32, count: usize| {
            for i in 0..count {
                if value >> (count - 1 - i) & 1 == 1 {
                    stream[(at + i) / 8] |= 0x80 >> ((at + i) % 8);
                }
            }
        };
        put(40, frame_bits as u32, 15);
        put(PACKET_BITS + 32 + 100, 20, 15);
        let first = packet(&stream, 0).unwrap();
        assert_eq!((first.frames, first.first_frame_bit), (1, 8));
        let frame = read_frame(&stream, 32 + 8).unwrap();
        assert_eq!(frame.bits, frame_bits);
        assert_eq!(frame.next, Some(PACKET_BITS + 32 + 100));
        let second = read_frame(&stream, frame.next.unwrap()).unwrap();
        assert_eq!(second.bits, 20);
        // Filler after it: no more frames.
        assert_eq!(second.next, None);
    }

    #[test]
    fn a_packet_skip_count_passes_over_other_streams() {
        // Packet 0 (ours, skip 1), packet 1 (another stream's), packet 2
        // (ours): a frame starts in packet 0 and ends in packet 2, and the
        // next starts right after it.
        let mut stream = vec![0u8; 3 * PACKET_BYTES];
        let header =
            |frames: u32, first: u32, skip: u32| (frames << 26 | first << 11 | skip).to_be_bytes();
        stream[..4].copy_from_slice(&header(1, 0, 1));
        stream[PACKET_BYTES..PACKET_BYTES + 4].copy_from_slice(&header(1, 0, 0));
        stream[2 * PACKET_BYTES..2 * PACKET_BYTES + 4].copy_from_slice(&header(1, 50, 0));
        let frame_bits = PACKET_BITS - 32 + 50;
        let mut put = |at: usize, value: u32, count: usize| {
            for i in 0..count {
                if value >> (count - 1 - i) & 1 == 1 {
                    stream[(at + i) / 8] |= 0x80 >> ((at + i) % 8);
                }
            }
        };
        put(32, frame_bits as u32, 15);
        put(2 * PACKET_BITS + 32 + 50, 30, 15);
        // The other stream's packet holds ones that must not be read.
        put(PACKET_BITS + 32, u32::MAX, 32);
        let frame = read_frame(&stream, 32).unwrap();
        assert_eq!(frame.bits, frame_bits);
        assert_eq!(frame.next, Some(2 * PACKET_BITS + 32 + 50));
        assert_eq!(frame_length(&stream, frame.next.unwrap()), Some(30));
        // From the end of a packet, the next one of this stream is found.
        assert_eq!(
            next_frame(&stream, PACKET_BITS),
            Some(2 * PACKET_BITS + 32 + 50)
        );
    }
}
