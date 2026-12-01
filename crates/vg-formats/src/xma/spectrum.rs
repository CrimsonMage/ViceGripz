//! A WMA Pro block's spectrum: its scale-factor bands, its scale factors
//! (coded as differences, or as runs of changes to the factors of the
//! block before) and its coefficients (coded as vectors of small values,
//! then as runs and levels).

use super::Error;
use super::bits::BitReader;
use super::codebooks as books;
use super::huffman::Codebook;

/// The codebook symbol that stands for a vector coded value by value.
const VECTOR_ESCAPE: u16 = 0;
/// The single-value codebook's symbol for a value coded at length.
const VALUE_ESCAPE: u16 = 100;
/// Run-level symbols with a meaning of their own.
const RUN_LEVEL_ESCAPE: u16 = 0;
const END_OF_BLOCK: u16 = 1;
/// The scale-factor difference coded as zero.
const SCALE_ZERO: i32 = 60;

/// Every codebook of the format, built once per decoder.
#[derive(Debug, Clone)]
pub struct Codebooks {
    scale: Codebook,
    scale_runs: Codebook,
    coefficients: [Codebook; 2],
    vector4: Codebook,
    vector2: Codebook,
    vector1: Codebook,
}

impl Codebooks {
    pub fn new() -> Codebooks {
        let coef0 = books::COEF0_SYMBOLS
            .iter()
            .copied()
            .zip(books::COEF0_LENGTHS);
        let vector4 = books::VEC4_SYMBOLS.iter().copied().zip(books::VEC4_LENGTHS);
        Codebooks {
            scale: Codebook::new(books::SCALE_CODEBOOK),
            scale_runs: Codebook::new(books::SCALE_RUN_LEVEL_CODEBOOK),
            coefficients: [Codebook::new(coef0), Codebook::new(books::COEF1_CODEBOOK)],
            vector4: Codebook::new(vector4),
            vector2: Codebook::new(books::VEC2_CODEBOOK),
            vector1: Codebook::new(books::VEC1_CODEBOOK),
        }
    }
}

/// The scale-factor bands of every block size of a frame.
#[derive(Debug, Clone)]
pub struct Bands {
    /// By block size (0: the whole frame, then halves): the bands' edges,
    /// from 0 to the block's length.
    edges: Vec<Vec<usize>>,
    /// By block size, then the size the factors were sent for: which of
    /// those factors stands for each band.
    resample: Vec<Vec<Vec<usize>>>,
}

impl Bands {
    /// The bands of blocks of `frame >> i` samples, `i < sizes`, at
    /// `sample_rate`.
    pub fn new(frame: usize, sizes: usize, sample_rate: u32) -> Result<Bands, Error> {
        let edges: Vec<Vec<usize>> = (0..sizes)
            .map(|i| band_edges(frame >> i, sample_rate))
            .collect::<Result<_, _>>()?;
        let resample = (0..sizes)
            .map(|size| {
                (0..sizes)
                    .map(|from| {
                        (0..edges[size].len() - 1)
                            .map(|band| source_band(&edges, size, band, from))
                            .collect()
                    })
                    .collect()
            })
            .collect();
        Ok(Bands { edges, resample })
    }

    /// The edges of block size `size`'s bands.
    pub fn edges(&self, size: usize) -> &[usize] {
        &self.edges[size]
    }

    fn count(&self, size: usize) -> usize {
        self.edges[size].len() - 1
    }
}

/// The band of block size `from` whose factor stands for `band` of block
/// size `size`: the one under the band's middle, on the frame's scale.
fn source_band(edges: &[Vec<usize>], size: usize, band: usize, from: usize) -> usize {
    let middle = ((edges[size][band] + edges[size][band + 1] - 1) << size) >> 1;
    let last = edges[from].len() - 2;
    let mut source = 0;
    while source < last && edges[from][source + 1] << from < middle {
        source += 1;
    }
    source
}

/// Band edges for a block of `length` samples: the critical frequencies
/// as coefficient indices, rounded down to a multiple of 4.
fn band_edges(length: usize, sample_rate: u32) -> Result<Vec<usize>, Error> {
    let rate = sample_rate.max(1) as usize;
    let mut edges = vec![0];
    for &frequency in books::CRITICAL_FREQUENCIES.iter().take(28) {
        if *edges.last().unwrap_or(&0) >= length {
            break;
        }
        let edge = ((length * 2 * frequency as usize) / rate + 2) & !3;
        if edge > *edges.last().unwrap_or(&0) {
            edges.push(edge);
        }
        if edge >= length {
            break;
        }
    }
    let last = edges.len() - 1;
    edges[last] = length;
    if edges.len() < 2 {
        return Err(Error("no scale-factor band fits the block"));
    }
    Ok(edges)
}

/// One channel's scale factors across the blocks of a frame.
#[derive(Debug, Clone, Default)]
pub struct ScaleFactors {
    /// The factors last sent, and a working copy.
    sets: [Vec<i32>; 2],
    /// Which set holds the factors last sent.
    sent: usize,
    /// The block size they were sent for.
    sent_size: usize,
    /// Whether factors were sent in this frame yet.
    in_frame: bool,
    /// Decibel steps per factor.
    pub step: i32,
}

impl ScaleFactors {
    /// A new frame starts: the next factors are coded whole.
    pub fn start_frame(&mut self) {
        self.in_frame = false;
    }

    /// Reads the factors of a block of size `size` (the first of the frame
    /// when `first`), and gives them with their largest.
    pub fn read(
        &mut self,
        reader: &mut BitReader,
        books: &Codebooks,
        bands: &Bands,
        size: usize,
        first: bool,
    ) -> Result<(Vec<i32>, i32), Error> {
        let count = bands.count(size);
        let work = 1 - self.sent;
        for set in &mut self.sets {
            set.resize(32, 0);
        }
        if self.in_frame {
            for band in 0..count {
                let source = bands.resample[size][self.sent_size][band];
                self.sets[work][band] = self.sets[self.sent][source];
            }
        }
        if first || reader.bit()? {
            if self.in_frame {
                read_changes(reader, books, &mut self.sets[work][..count])?;
            } else {
                self.step = reader.read(2)? as i32 + 1;
                read_differences(reader, books, self.step, &mut self.sets[work][..count])?;
            }
            self.sent = work;
            self.sent_size = size;
            self.in_frame = true;
        }
        let factors = self.sets[work][..count].to_vec();
        let largest = factors.iter().copied().max().unwrap_or(0);
        Ok((factors, largest))
    }
}

/// Factors coded as differences from the one before, from a start value.
fn read_differences(
    reader: &mut BitReader,
    books: &Codebooks,
    step: i32,
    factors: &mut [i32],
) -> Result<(), Error> {
    let mut value = 45 / step;
    for factor in factors {
        value += i32::from(books.scale.read(reader)?) - SCALE_ZERO;
        *factor = value;
    }
    Ok(())
}

/// Changes to resampled factors, coded as runs of unchanged bands and
/// signed levels.
fn read_changes(
    reader: &mut BitReader,
    books: &Codebooks,
    factors: &mut [i32],
) -> Result<(), Error> {
    let mut band = 0;
    while band < factors.len() {
        let symbol = usize::from(books.scale_runs.read(reader)?);
        let (run, level, negative) = match symbol {
            0 => {
                let code = reader.read(14)?;
                (
                    (code & 0x3F) as usize >> 1,
                    (code >> 6) as i32,
                    code & 1 == 0,
                )
            }
            1 => break,
            _ => {
                let run = usize::from(books::SCALE_RUN[symbol]);
                let level = i32::from(books::SCALE_LEVEL[symbol]);
                (run, level, !reader.bit()?)
            }
        };
        band += run;
        let slot = factors
            .get_mut(band)
            .ok_or(Error("a scale-factor change past the last band"))?;
        *slot += if negative { -level } else { level };
        band += 1;
    }
    Ok(())
}

/// How the coefficients of a block are sent.
#[derive(Debug, Clone, Copy)]
pub struct CoefficientLayout {
    /// Coefficients in the block.
    pub length: usize,
    /// How many may be vector coded.
    pub vector_count: usize,
    /// Whether that count was sent (else vector coding may stop early).
    pub vector_count_sent: bool,
}

/// Reads the coefficients of a block.
pub fn read_coefficients(
    reader: &mut BitReader,
    books: &Codebooks,
    layout: CoefficientLayout,
) -> Result<Vec<f32>, Error> {
    let table = usize::from(reader.bit()?);
    let mut coefficients = vec![0.0f32; layout.length];
    let mut at = 0;
    let mut zeros_in_a_row = 0;
    let mut run_level = false;
    while (layout.vector_count_sent || !run_level) && at + 3 < layout.vector_count {
        for value in read_vector(reader, books)? {
            if value == 0 {
                coefficients[at] = 0.0;
                zeros_in_a_row += 1;
                run_level |= zeros_in_a_row > layout.length >> 8;
            } else {
                let magnitude = value as f32;
                coefficients[at] = if reader.bit()? { magnitude } else { -magnitude };
                zeros_in_a_row = 0;
            }
            at += 1;
        }
    }
    if at < layout.length {
        read_runs(reader, books, table, &mut coefficients, at)?;
    }
    Ok(coefficients)
}

/// Four coefficient magnitudes, coded together, in pairs or one by one.
fn read_vector(reader: &mut BitReader, books: &Codebooks) -> Result<[u32; 4], Error> {
    let symbol = books.vector4.read(reader)?;
    if symbol != VECTOR_ESCAPE {
        let packed = u32::from(symbol - 1);
        return Ok([
            packed >> 12,
            packed >> 8 & 0xF,
            packed >> 4 & 0xF,
            packed & 0xF,
        ]);
    }
    let (a, b) = read_pair(reader, books)?;
    let (c, d) = read_pair(reader, books)?;
    Ok([a, b, c, d])
}

fn read_pair(reader: &mut BitReader, books: &Codebooks) -> Result<(u32, u32), Error> {
    let symbol = books.vector2.read(reader)?;
    if symbol != VECTOR_ESCAPE {
        let packed = u32::from(symbol - 1);
        return Ok((packed >> 4, packed & 0xF));
    }
    Ok((read_value(reader, books)?, read_value(reader, books)?))
}

fn read_value(reader: &mut BitReader, books: &Codebooks) -> Result<u32, Error> {
    let symbol = books.vector1.read(reader)?;
    if symbol == VALUE_ESCAPE {
        return Ok(u32::from(symbol) + read_large(reader)?);
    }
    Ok(u32::from(symbol))
}

/// A number of 8, 16, 24 or 31 bits, its size told by up to three bits.
fn read_large(reader: &mut BitReader) -> Result<u32, Error> {
    let mut bits = 8;
    for extra in [8, 8, 7] {
        if !reader.bit()? {
            break;
        }
        bits += extra;
    }
    reader.read(bits)
}

/// The rest of the coefficients from `at`, as runs of zeros and levels.
fn read_runs(
    reader: &mut BitReader,
    books: &Codebooks,
    table: usize,
    coefficients: &mut [f32],
    mut at: usize,
) -> Result<(), Error> {
    let (runs, levels): (&[u16], &[f32]) = if table == 0 {
        (&books::COEF0_RUN, &books::COEF0_LEVEL)
    } else {
        (&books::COEF1_RUN, &books::COEF1_LEVEL)
    };
    let length = coefficients.len();
    let escape_bits = usize::BITS - (length - 1).leading_zeros();
    while at < length {
        let symbol = books.coefficients[table].read(reader)?;
        let level = match symbol {
            END_OF_BLOCK => break,
            RUN_LEVEL_ESCAPE => {
                let level = read_large(reader)?;
                at += read_escaped_run(reader, escape_bits)?;
                level as f32
            }
            _ => {
                at += usize::from(runs[usize::from(symbol)]);
                levels[usize::from(symbol)]
            }
        };
        let value = if reader.bit()? { level } else { -level };
        coefficients[at & (length - 1)] = value;
        at += 1;
    }
    if at > length {
        return Err(Error("coefficients run past the block"));
    }
    Ok(())
}

/// The run before an escaped level: none, 1-4, or a longer one.
fn read_escaped_run(reader: &mut BitReader, escape_bits: u32) -> Result<usize, Error> {
    if !reader.bit()? {
        return Ok(0);
    }
    if !reader.bit()? {
        return Ok(reader.read(2)? as usize + 1);
    }
    if reader.bit()? {
        return Err(Error("a broken escape code"));
    }
    Ok(reader.read(escape_bits)? as usize + 4)
}
