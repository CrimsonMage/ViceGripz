//! A head's face graph (`.#cg`, its weights the `.#cgc`): the title's
//! learned map from the face's input features to a translation per graph
//! point (the evaluator's feed, *Face graph ops*, G-1 to G-4).
//!
//! The `.#cg`'s system segment ([`HEADER`] fields) holds a list of op
//! records of 32-bit words, each starting with `stage << 8 | type`
//! ([`Record`]). Tensors are named by `offset << 7 | tag`, the offset in
//! 16-byte units ([`Tensor`]): tag 3 the graph's arena (one half-float
//! array that ops reuse in order), tag 2 the `.#cgc`'s graphics segment
//! (weights and index tables), tag 5 the graph's output.
//!
//! The face graph is linear after its first op, a clamp of the input to
//! 0..1: a gather by a permutation, slices into eight regions, matrix
//! products (an 8 → 4 → 2 → 1 encoder by concatenation and a 1 → 2 → 4
//! → 8 decoder by slices, transposed products and places into a
//! 15,462-wide accumulator), and a final gather. No bias and no
//! activation follows any product (MEASURED in the title's frame). So
//! [`Graph::fold`] folds everything after the clamp into one matrix, of
//! only the outputs wanted, and a frame is a clamp and a matrix-vector
//! product ([`Folded::apply`]); [`Graph::run`] evaluates op by op (in
//! half floats like the title, or single precision) for checks.

use super::half;

/// Fields of the `.#cg`'s system segment (READ off the bytes).
pub mod header {
    /// A pointer to a tail table (not read).
    pub const TAIL: usize = 0x08;
    /// The op list's length in bytes (and again at +0x14).
    pub const OPS_BYTES: usize = 0x10;
    /// A pointer to the op list.
    pub const OPS: usize = 0x18;
    /// The arena's size in bytes.
    pub const ARENA_BYTES: usize = 0x34;
    /// The input's size in bytes (437 or 445 halves in the face graphs),
    /// then padded.
    pub const INPUT_BYTES: usize = 0x38;
    /// The output's size in bytes (15,462 halves), then padded.
    pub const OUTPUT_BYTES: usize = 0x40;
    /// Two hashes (not known).
    pub const HASHES: usize = 0x48;
}

/// The record types (READ: matched to the title's compute programs by
/// the tensors and sizes their dispatches carry).
pub mod kind {
    /// `CS_ClampOperation`, in place.
    pub const CLAMP: u8 = 0x0b;
    /// `CS_GatherOperation` by a `u32` index table.
    pub const GATHER: u8 = 0x3c;
    /// `CS_SliceCopyTechnique`.
    pub const SLICE: u8 = 0x36;
    /// `CS_VecMatMul(Aligned)Operation`: y = x · W, W stored K × N.
    pub const MATMUL: u8 = 0x2e;
    /// `CS_TransposeVecMatMulAlignedOperation`: y = x · Wᵀ, W stored N × K
    /// (inferred from the program's name; the data favour it weakly).
    pub const TRANSPOSED_MATMUL: u8 = 0x2f;
    /// `CS_ConcatAlignedOperation` of two.
    pub const CONCAT: u8 = 0x35;
    /// `CS_PlaceAlignedTechnique`.
    pub const PLACE: u8 = 0x43;
    /// `CS_PlaceAddAlignedTechnique`.
    pub const PLACE_ADD: u8 = 0x44;
    /// `CS_FormulaOperation` (a scheme's formula graph's one op).
    pub const FORMULA: u8 = 0x4e;
}

/// Words per record by type; a gather has 25, the last one 26 (it runs
/// to the next record's head, or the list's end).
fn record_words(kind: u8) -> Option<usize> {
    Some(match kind {
        kind::CLAMP => 10,
        kind::GATHER => 25,
        kind::SLICE => 40,
        kind::MATMUL => 24,
        kind::TRANSPOSED_MATMUL => 39,
        kind::CONCAT => 12,
        kind::PLACE | kind::PLACE_ADD => 6,
        _ => return None,
    })
}

/// A tensor reference: `offset << 7 | tag`, the offset in 16-byte units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tensor(pub u32);

/// Where a tensor lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the arena, from this half.
    Arena(usize),
    /// In the `.#cgc`'s graphics segment, from this byte.
    Constants(usize),
    /// In the graph's output, from this half.
    Output(usize),
}

/// Halves in a 16-byte unit.
const HALVES_PER_UNIT: usize = 8;
const TAG_CONSTANTS: u32 = 2;
const TAG_ARENA: u32 = 3;
const TAG_OUTPUT: u32 = 5;

impl Tensor {
    /// Where it lies; `None` for a tag not known.
    pub fn place(self) -> Option<Place> {
        let offset = (self.0 >> 7) as usize;
        match self.0 & 0x7f {
            TAG_ARENA => Some(Place::Arena(HALVES_PER_UNIT * offset)),
            TAG_CONSTANTS => Some(Place::Constants(16 * offset)),
            TAG_OUTPUT => Some(Place::Output(HALVES_PER_UNIT * offset)),
            _ => None,
        }
    }
}

/// What a record does, its fields named (word indices from G-2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    /// Words 1 tensor, 2 low (f32), 3 count (padded), 5 high (f32).
    Clamp {
        tensor: Tensor,
        low: f32,
        count: u32,
        high: f32,
    },
    /// Words 1 destination, 2 source, 3 index table (`u32`s), 6 count.
    Gather {
        destination: Tensor,
        source: Tensor,
        indices: Tensor,
        count: u32,
    },
    /// Words 1 destination, 2 source, 15 offset, 20 size.
    Slice {
        destination: Tensor,
        source: Tensor,
        offset: u32,
        size: u32,
    },
    /// Words 1 destination, 2 source, 3 weights, 4 rows (1), 5 K, 6 N.
    MatMul {
        destination: Tensor,
        source: Tensor,
        weights: Tensor,
        rows: u32,
        inputs: u32,
        outputs: u32,
        transposed: bool,
    },
    /// Words 1 destination, 6 and 7 the sources, 10 and 11 their sizes.
    Concat {
        destination: Tensor,
        first: Tensor,
        second: Tensor,
        first_size: u32,
        second_size: u32,
    },
    /// Words 1 destination, 2 source, 3 destination offset, 4 source
    /// offset (halves), 5 count; `add` for a place-add.
    Place {
        destination: Tensor,
        source: Tensor,
        destination_offset: u32,
        source_offset: u32,
        count: u32,
        add: bool,
    },
}

/// One op record: its stage, its words as stored, and what it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub stage: u32,
    pub kind: u8,
    pub words: Vec<u32>,
    pub op: Op,
}

fn word(words: &[u32], index: usize) -> Option<u32> {
    words.get(index).copied()
}

impl Record {
    fn new(words: Vec<u32>) -> Option<Record> {
        let head = *words.first()?;
        let kind = head as u8;
        let w = |i: usize| word(&words, i);
        let t = |i: usize| w(i).map(Tensor);
        let op = match kind {
            kind::CLAMP => Op::Clamp {
                tensor: t(1)?,
                low: f32::from_bits(w(2)?),
                count: w(3)?,
                high: f32::from_bits(w(5)?),
            },
            kind::GATHER => Op::Gather {
                destination: t(1)?,
                source: t(2)?,
                indices: t(3)?,
                count: w(6)?,
            },
            kind::SLICE => Op::Slice {
                destination: t(1)?,
                source: t(2)?,
                offset: w(15)?,
                size: w(20)?,
            },
            kind::MATMUL | kind::TRANSPOSED_MATMUL => Op::MatMul {
                destination: t(1)?,
                source: t(2)?,
                weights: t(3)?,
                rows: w(4)?,
                inputs: w(5)?,
                outputs: w(6)?,
                transposed: kind == kind::TRANSPOSED_MATMUL,
            },
            kind::CONCAT => Op::Concat {
                destination: t(1)?,
                first: t(6)?,
                second: t(7)?,
                first_size: w(10)?,
                second_size: w(11)?,
            },
            kind::PLACE | kind::PLACE_ADD => Op::Place {
                destination: t(1)?,
                source: t(2)?,
                destination_offset: w(3)?,
                source_offset: w(4)?,
                count: w(5)?,
                add: kind == kind::PLACE_ADD,
            },
            _ => return None,
        };
        Some(Record {
            stage: head >> 8,
            kind,
            words,
            op,
        })
    }
}

/// A face graph read: its header fields and records.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub arena_bytes: u32,
    pub input_bytes: u32,
    pub output_bytes: u32,
    pub hashes: [u32; 2],
    pub records: Vec<Record>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// More halves than a face graph's arena or output could hold.
const MOST_HALVES: u32 = 1 << 24;

impl Graph {
    /// The graph in a `.#cg`'s system segment; `None` if its op list does
    /// not read (a record of a type not known).
    pub fn read(system: &[u8]) -> Option<Graph> {
        let (crate::image::Segment::System, start) =
            crate::image::pointer(u64_at(system, header::OPS)?)?
        else {
            return None;
        };
        let length = u32_at(system, header::OPS_BYTES)? as usize;
        let words: Vec<u32> = system
            .get(start..start.checked_add(length)?)?
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let records = split(&words)?;
        let graph = Graph {
            arena_bytes: u32_at(system, header::ARENA_BYTES)?,
            input_bytes: u32_at(system, header::INPUT_BYTES)?,
            output_bytes: u32_at(system, header::OUTPUT_BYTES)?,
            hashes: [
                u32_at(system, header::HASHES)?,
                u32_at(system, header::HASHES + 4)?,
            ],
            records,
        };
        (graph.arena_bytes / 2 < MOST_HALVES && graph.output_bytes / 2 < MOST_HALVES)
            .then_some(graph)
    }

    /// The input's halves (437 or 445 in a face graph).
    pub fn inputs(&self) -> usize {
        self.input_bytes as usize / 2
    }

    /// The output's halves (15,462 in a face graph).
    pub fn outputs(&self) -> usize {
        self.output_bytes as usize / 2
    }

    /// Whether this is a formula graph (one op, the Formula).
    pub fn is_formula(system: &[u8]) -> bool {
        let start = u64_at(system, header::OPS)
            .and_then(crate::image::pointer)
            .map(|(_, at)| at);
        start
            .and_then(|at| u32_at(system, at))
            .is_some_and(|head| head as u8 == kind::FORMULA)
    }

    /// The graph's output for the input `input` (before the clamp), op by
    /// op on a simulated arena, each tensor stored rounded to half floats
    /// as the title stores them when `half`, else in single precision.
    pub fn run(&self, constants: &[u8], input: &[f32], half: bool) -> Option<Vec<f32>> {
        let mut machine = Machine::new(self, constants, 1, half);
        machine.run(&self.records, input)?;
        machine.output.truncate(self.outputs());
        Some(machine.output)
    }

    /// Everything after the clamp folded into one matrix, of the outputs
    /// `wanted` only: the graph run on each unit input in turn (a unit
    /// input is its own clamp), [`FOLD_BATCH`] at a time.
    pub fn fold(&self, constants: &[u8], wanted: &[usize]) -> Option<Folded> {
        let inputs = self.inputs();
        let mut columns = vec![0.0f32; inputs * wanted.len()];
        for first in (0..inputs).step_by(FOLD_BATCH) {
            let width = FOLD_BATCH.min(inputs - first);
            let mut units = vec![0.0f32; inputs * width];
            for k in 0..width {
                units[(first + k) * width + k] = 1.0;
            }
            let mut machine = Machine::new(self, constants, width, false);
            machine.run(&self.records, &units)?;
            for (row, &output) in wanted.iter().enumerate() {
                for k in 0..width {
                    columns[(first + k) * wanted.len() + row] =
                        *machine.output.get(output * width + k)?;
                }
            }
        }
        let clamp = self.records.iter().find_map(|r| match r.op {
            Op::Clamp { low, high, .. } => Some((low, high)),
            _ => None,
        });
        Some(Folded {
            inputs,
            rows: wanted.to_vec(),
            columns,
            clamp,
        })
    }
}

/// A graph's input and output sizes in bytes as its header states them
/// (of any graph, a formula graph's too).
pub fn sizes(system: &[u8]) -> Option<(u32, u32)> {
    Some((
        u32_at(system, header::INPUT_BYTES)?,
        u32_at(system, header::OUTPUT_BYTES)?,
    ))
}

/// Unit inputs run through the graph together when it is folded.
pub const FOLD_BATCH: usize = 64;

/// Splits an op list into records.
fn split(words: &[u32]) -> Option<Vec<Record>> {
    let mut records = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let kind = words[at] as u8;
        let mut length = record_words(kind)?;
        if kind == kind::GATHER {
            // Runs on to the next record's head (the last gather: 26).
            while at + length < words.len() && record_words(words[at + length] as u8).is_none() {
                length += 1;
            }
        }
        let end = (at + length).min(words.len());
        records.push(Record::new(words[at..end].to_vec())?);
        at = end;
    }
    Some(records)
}

/// The linear part of a face graph as one matrix: for each wanted output
/// (a row), its weight on each clamped input (a column), stored a column
/// at a time (a frame's input is mostly zero after the clamp).
#[derive(Debug, Clone, PartialEq)]
pub struct Folded {
    pub inputs: usize,
    /// The graph outputs the rows are.
    pub rows: Vec<usize>,
    /// Column-major: `columns[input * rows + row]`.
    pub columns: Vec<f32>,
    /// The clamp the graph applies first (its record's bounds).
    pub clamp: Option<(f32, f32)>,
}

impl Folded {
    /// The wanted outputs for the graph input `input` (before the
    /// clamp): clamped, then the matrix-vector product.
    pub fn apply(&self, input: &[f32]) -> Vec<f32> {
        let rows = self.rows.len();
        let mut out = vec![0.0f32; rows];
        for (k, &x) in input.iter().take(self.inputs).enumerate() {
            let x = match self.clamp {
                Some((low, high)) => x.clamp(low, high),
                None => x,
            };
            if x == 0.0 || !x.is_finite() {
                continue;
            }
            let column = &self.columns[k * rows..(k + 1) * rows];
            for (o, w) in out.iter_mut().zip(column) {
                *o += x * w;
            }
        }
        out
    }
}

/// The arena and the output of a graph being run on `width` inputs at
/// once: element e of input c at `e * width + c`.
struct Machine<'a> {
    constants: &'a [u8],
    width: usize,
    half: bool,
    arena: Vec<f32>,
    output: Vec<f32>,
}

impl<'a> Machine<'a> {
    fn new(graph: &Graph, constants: &'a [u8], width: usize, half: bool) -> Machine<'a> {
        // The arena with room past its end for a padded last tensor.
        let arena = vec![0.0; (graph.arena_bytes as usize / 2 + 64) * width];
        let output = vec![0.0; (graph.outputs() + 8) * width];
        Machine {
            constants,
            width,
            half,
            arena,
            output,
        }
    }

    /// Runs `records` on `input` (its elements laid out as the arena's).
    fn run(&mut self, records: &[Record], input: &[f32]) -> Option<()> {
        for record in records {
            self.step(&record.op, input)?;
        }
        Some(())
    }

    /// Runs one record's op on every input of the batch.
    fn step(&mut self, op: &Op, input: &[f32]) -> Option<()> {
        // A match over the graph's op types: one arm each.
        match *op {
            Op::Clamp {
                tensor, low, high, ..
            } => {
                let values = input.iter().map(|v| v.clamp(low, high)).collect::<Vec<_>>();
                self.write(tensor, 0, &values, false)
            }
            Op::Gather {
                destination,
                source,
                indices,
                count,
            } => {
                let indices = self.indices(indices, count as usize)?;
                let reach = indices.iter().max().map_or(0, |&m| m + 1);
                let source = self.read(source, 0, reach)?;
                let w = self.width;
                let values: Vec<f32> = indices
                    .iter()
                    .flat_map(|&i| source[i * w..(i + 1) * w].iter().copied())
                    .collect();
                self.write(destination, 0, &values, false)
            }
            Op::Slice {
                destination,
                source,
                offset,
                size,
            } => {
                let values = self.read(source, offset as usize, size as usize)?;
                self.write(destination, 0, &values, false)
            }
            Op::Concat {
                destination,
                first,
                second,
                first_size,
                second_size,
            } => {
                let mut values = self.read(first, 0, first_size as usize)?;
                values.extend(self.read(second, 0, second_size as usize)?);
                self.write(destination, 0, &values, false)
            }
            Op::MatMul {
                destination,
                source,
                weights,
                inputs,
                outputs,
                transposed,
                ..
            } => self.matmul(
                destination,
                source,
                weights,
                (inputs as usize, outputs as usize),
                transposed,
            ),
            Op::Place {
                destination,
                source,
                destination_offset,
                source_offset,
                count,
                add,
            } => {
                let values = self.read(source, source_offset as usize, count as usize)?;
                self.write(destination, destination_offset as usize, &values, add)
            }
        }
    }

    /// y = x · W (W stored K × N), or x · Wᵀ (W stored N × K).
    fn matmul(
        &mut self,
        destination: Tensor,
        source: Tensor,
        weights: Tensor,
        (k, n): (usize, usize),
        transposed: bool,
    ) -> Option<()> {
        let Place::Constants(at) = weights.place()? else {
            return None;
        };
        let w = half::read_many(self.constants, at, k * n)?;
        let x = self.read(source, 0, k)?;
        let width = self.width;
        let mut y = vec![0.0f32; n * width];
        for row in 0..k {
            let x_row = &x[row * width..(row + 1) * width];
            for column in 0..n {
                let weight = if transposed {
                    w[column * k + row]
                } else {
                    w[row * n + column]
                };
                if weight == 0.0 {
                    continue;
                }
                for (out, xv) in y[column * width..(column + 1) * width]
                    .iter_mut()
                    .zip(x_row)
                {
                    *out += weight * xv;
                }
            }
        }
        self.write(destination, 0, &y, false)
    }

    /// The `u32` index table at `tensor`.
    fn indices(&self, tensor: Tensor, count: usize) -> Option<Vec<usize>> {
        let Place::Constants(at) = tensor.place()? else {
            return None;
        };
        let bytes = self.constants.get(at..at.checked_add(4 * count)?)?;
        Some(
            bytes
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
                .collect(),
        )
    }

    /// `count` elements of `tensor` from element `offset`, every column.
    fn read(&self, tensor: Tensor, offset: usize, count: usize) -> Option<Vec<f32>> {
        let w = self.width;
        match tensor.place()? {
            Place::Arena(at) => self
                .arena
                .get((at + offset) * w..(at + offset + count) * w)
                .map(<[f32]>::to_vec),
            Place::Output(at) => self
                .output
                .get((at + offset) * w..(at + offset + count) * w)
                .map(<[f32]>::to_vec),
            Place::Constants(at) => {
                let values = half::read_many(self.constants, at + 2 * offset, count)?;
                Some(
                    values
                        .iter()
                        .flat_map(|&v| std::iter::repeat_n(v, w))
                        .collect(),
                )
            }
        }
    }

    /// Writes `values` (every column) into `tensor` from element
    /// `offset`, or adds them; stored as half floats when asked.
    fn write(&mut self, tensor: Tensor, offset: usize, values: &[f32], add: bool) -> Option<()> {
        let w = self.width;
        let target = match tensor.place()? {
            Place::Arena(at) => self
                .arena
                .get_mut((at + offset) * w..(at + offset) * w + values.len())?,
            Place::Output(at) => self
                .output
                .get_mut((at + offset) * w..(at + offset) * w + values.len())?,
            Place::Constants(_) => return None,
        };
        for (t, v) in target.iter_mut().zip(values) {
            let value = if add { *t + v } else { *v };
            *t = if self.half { half::round(value) } else { value };
        }
        Some(())
    }
}

/// Writes face graphs for tests: a system segment with the header and op
/// list, and the records' words.
#[cfg(test)]
pub(super) mod synthetic {
    use super::*;

    /// A tensor in the arena at unit `offset`.
    pub fn arena(offset: u32) -> u32 {
        offset << 7 | TAG_ARENA
    }

    /// A tensor in the constants at unit `offset`.
    pub fn constants(offset: u32) -> u32 {
        offset << 7 | TAG_CONSTANTS
    }

    /// A tensor in the output at unit `offset`.
    pub fn output(offset: u32) -> u32 {
        offset << 7 | TAG_OUTPUT
    }

    /// A record of `kind` at stage `stage` with `fields` (word index,
    /// value) set, the rest 0.
    pub fn record(stage: u32, kind: u8, fields: &[(usize, u32)]) -> Vec<u32> {
        let mut words = vec![0u32; record_words(kind).unwrap()];
        words[0] = stage << 8 | u32::from(kind);
        for &(i, v) in fields {
            words[i] = v;
        }
        words
    }

    /// A `.#cg` system segment of `records`, its arena `arena_bytes`, its
    /// input `inputs` and output `outputs` halves.
    pub fn system(records: &[Vec<u32>], arena_bytes: u32, inputs: u32, outputs: u32) -> Vec<u8> {
        const START: usize = 0x60;
        let words: Vec<u32> = records.concat();
        let mut out = vec![0u8; START];
        let length = (4 * words.len()) as u32;
        out[header::OPS_BYTES..header::OPS_BYTES + 4].copy_from_slice(&length.to_le_bytes());
        out[header::OPS..header::OPS + 8]
            .copy_from_slice(&(crate::image::SYSTEM_BASE + START as u64).to_le_bytes());
        out[header::ARENA_BYTES..header::ARENA_BYTES + 4]
            .copy_from_slice(&arena_bytes.to_le_bytes());
        out[header::INPUT_BYTES..header::INPUT_BYTES + 4]
            .copy_from_slice(&(2 * inputs).to_le_bytes());
        out[header::OUTPUT_BYTES..header::OUTPUT_BYTES + 4]
            .copy_from_slice(&(2 * outputs).to_le_bytes());
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        out
    }

    /// Halves at byte `at` of `bytes` (grown to hold them).
    pub fn put_halves(bytes: &mut Vec<u8>, at: usize, values: &[f32]) {
        bytes.resize(bytes.len().max(at + 2 * values.len()), 0);
        for (k, v) in values.iter().enumerate() {
            bytes[at + 2 * k..at + 2 * k + 2].copy_from_slice(&half::to_bits(*v).to_le_bytes());
        }
    }

    /// `u32`s at byte `at` of `bytes` (grown to hold them).
    pub fn put_words(bytes: &mut Vec<u8>, at: usize, values: &[u32]) {
        bytes.resize(bytes.len().max(at + 4 * values.len()), 0);
        for (k, v) in values.iter().enumerate() {
            bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::*;
    use super::*;

    /// A small graph of the face graph's shape: clamp 4 inputs, gather by
    /// a permutation, two slices of 2, a matrix product each (one plain,
    /// one transposed) into 3, concatenated into 6, placed and
    /// place-added into a 6-wide accumulator, then the final gather.
    fn small() -> (Vec<u8>, Vec<u8>) {
        let mut weights = Vec::new();
        // Unit 0: the input permutation; unit 1: the output permutation.
        put_words(&mut weights, 0, &[2, 0, 3, 1]);
        put_words(&mut weights, 16, &[5, 4, 3, 2, 1, 0]);
        // Unit 3: W1, 2 × 3 stored K × N; unit 4: W2, 3 × 2 stored N × K.
        put_halves(&mut weights, 48, &[1.0, 2.0, 0.0, 0.0, 1.0, -1.0]);
        put_halves(&mut weights, 64, &[0.5, 0.0, 0.0, 0.5, 1.0, 1.0]);
        let (input, gathered, a, b, ya, yb, both, accumulator) = (
            arena(1),
            arena(2),
            arena(3),
            arena(4),
            arena(5),
            arena(6),
            arena(7),
            arena(0),
        );
        let records = vec![
            record(
                0,
                kind::CLAMP,
                &[(1, input), (2, 0f32.to_bits()), (3, 8), (5, 1f32.to_bits())],
            ),
            record(
                1,
                kind::GATHER,
                &[(1, gathered), (2, input), (3, constants(0)), (6, 4)],
            ),
            record(2, kind::SLICE, &[(1, a), (2, gathered), (15, 0), (20, 2)]),
            record(2, kind::SLICE, &[(1, b), (2, gathered), (15, 2), (20, 2)]),
            record(
                3,
                kind::MATMUL,
                &[(1, ya), (2, a), (3, constants(3)), (4, 1), (5, 2), (6, 3)],
            ),
            record(
                3,
                kind::TRANSPOSED_MATMUL,
                &[(1, yb), (2, b), (3, constants(4)), (4, 1), (5, 2), (6, 3)],
            ),
            record(
                4,
                kind::CONCAT,
                &[
                    (1, both),
                    (2, 2),
                    (6, ya),
                    (7, yb),
                    (9, 6),
                    (10, 3),
                    (11, 3),
                ],
            ),
            record(
                5,
                kind::PLACE,
                &[(1, accumulator), (2, both), (3, 0), (4, 0), (5, 6)],
            ),
            record(
                5,
                kind::PLACE_ADD,
                &[(1, accumulator), (2, both), (3, 3), (4, 0), (5, 3)],
            ),
            [
                record(
                    6,
                    kind::GATHER,
                    &[(1, output(0)), (2, accumulator), (3, constants(1)), (6, 6)],
                ),
                vec![0],
            ]
            .concat(),
        ];
        (system(&records, 8 * 16, 4, 6), weights)
    }

    /// The small graph worked by hand.
    fn by_hand(x: [f32; 4]) -> Vec<f32> {
        let g = x.map(|v| v.clamp(0.0, 1.0));
        let gathered = [g[2], g[0], g[3], g[1]];
        let ya = [gathered[0], 2.0 * gathered[0] + gathered[1], -gathered[1]];
        // W2 stored N × K = 3 × 2: rows (0.5, 0), (0, 0.5), (1, 1).
        let yb = [
            0.5 * gathered[2],
            0.5 * gathered[3],
            gathered[2] + gathered[3],
        ];
        let both = [ya[0], ya[1], ya[2], yb[0], yb[1], yb[2]];
        let accumulator = [
            both[0],
            both[1],
            both[2],
            both[3] + both[0],
            both[4] + both[1],
            both[5] + both[2],
        ];
        (0..6).map(|i| accumulator[5 - i]).collect()
    }

    #[test]
    fn a_graph_reads_and_runs_op_by_op() {
        let (segment, constants) = small();
        let graph = Graph::read(&segment).expect("reads");
        assert_eq!(graph.records.len(), 10);
        assert_eq!((graph.inputs(), graph.outputs()), (4, 6));
        assert_eq!(
            graph.records.last().unwrap().words.len(),
            26,
            "the last gather runs to the end"
        );
        assert!(matches!(
            graph.records[5].op,
            Op::MatMul {
                transposed: true,
                inputs: 2,
                outputs: 3,
                ..
            }
        ));
        let x = [0.25, 2.0, -1.0, 0.5];
        let out = graph.run(&constants, &x, false).unwrap();
        assert_eq!(out, by_hand(x));
    }

    #[test]
    fn the_folded_graph_is_the_graph_after_its_clamp() {
        let (segment, constants) = small();
        let graph = Graph::read(&segment).unwrap();
        let wanted = [0, 3, 5];
        let folded = graph.fold(&constants, &wanted).unwrap();
        assert_eq!(folded.clamp, Some((0.0, 1.0)));
        for x in [[0.25, 2.0, -1.0, 0.5], [1.0, 0.0, 0.75, 0.125], [0.0; 4]] {
            let all = by_hand(x);
            let got = folded.apply(&x);
            for (row, &o) in wanted.iter().enumerate() {
                assert!(
                    (got[row] - all[o]).abs() < 1e-6,
                    "{x:?} output {o}: {} against {}",
                    got[row],
                    all[o]
                );
            }
        }
        // Zero in, zero out: no bias anywhere.
        assert!(folded.apply(&[0.0; 4]).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn half_storage_rounds_each_tensor() {
        let (segment, constants) = small();
        let graph = Graph::read(&segment).unwrap();
        let x = [0.1, 0.3, 0.7, 0.9];
        let half_out = graph.run(&constants, &x, true).unwrap();
        let single = graph.run(&constants, &x, false).unwrap();
        for (h, s) in half_out.iter().zip(&single) {
            assert!((h - s).abs() < 2e-3, "{h} {s}");
            assert_eq!(*h, half::round(*h));
        }
    }

    #[test]
    fn a_record_of_an_unknown_type_does_not_read() {
        let segment = system(&[record(0, kind::CLAMP, &[]), vec![0x99, 0, 0]], 64, 4, 4);
        assert!(Graph::read(&segment).is_none());
        assert!(!Graph::is_formula(&segment));
    }
}
