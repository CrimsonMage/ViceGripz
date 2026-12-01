//! The static probability models of BCPack's rANS coder.
//!
//! A record names its model by an index `q` (0..15) and a symbol width
//! `w` (1..8 bits, `2^w` symbols). The tables are not transmitted: `q = 0`
//! is uniform and every other `q` is a truncated geometric law over the
//! symbol values, with one fitted parameter per `q`. Symbols are grouped in
//! buckets `{0}, {1}, {2, 3}, {4..7}, …` that share one frequency, which is
//! what lets hardware search the cumulative table by bucket.
//!
//! Slot 0 of every table (frequency 1) belongs to no symbol: an encoder
//! starts from the state `2^24`, whose low 16 bits are 0, and no encoded
//! symbol can produce that, so a decoder that lands on slot 0 knows the
//! record is over. The law, its parameters and the bucket rounding follow
//! the description in Tim0219800's `bcpack-decoder` (MIT); the result
//! equals the `base_table` / `freq_table` of Microsoft's MIT-licensed
//! `silicon-rans` sample decoder.

/// Probability scale: tables sum to `2^16`.
pub const SCALE_BITS: u32 = 16;
const SCALE: u32 = 1 << SCALE_BITS;
/// Widest symbol any lane uses.
pub const MAX_WIDTH: u32 = 8;
/// Number of model indices a record header can name.
pub const MODEL_COUNT: usize = 16;

/// The decay parameter of each geometric model `q = 1..15`, in units of
/// the alphabet size (`rho = exp(-lambda / n)`). Fitted values: the integer
/// tables they produce are what matters.
const LAMBDAS: [f64; MODEL_COUNT - 1] = [
    0.739_943_4,
    1.496_249_4,
    2.307_157_45,
    3.221_015_65,
    4.307_374_2,
    5.675_950_8,
    7.508_11,
    10.112_437_5,
    14.037_37,
    20.352_37,
    31.446_2,
    53.679_77,
    109.257_9,
    328.076,
    3000.0,
];

/// One model at one width: per bucket, the first cumulative slot and the
/// frequency each symbol of the bucket has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    width: u32,
    /// `bucket_start[k]`: cumulative slot where bucket `k` begins (bucket 0
    /// begins at 1, after the end-of-record slot); `u32::MAX` past the last
    /// bucket, so a slot's bucket is the number of later starts it reaches.
    bucket_start: [u32; MAX_WIDTH as usize + 1],
    /// `bucket_frequency[k]`: slots per symbol in bucket `k`.
    bucket_frequency: [u32; MAX_WIDTH as usize + 1],
    /// `ceil(2^32 / bucket_frequency[k])`: dividing a slot offset (below
    /// `2^16`) by the frequency becomes a multiplication, exact for every
    /// such offset. Decoding spends much of its time here otherwise.
    bucket_reciprocal: [u64; MAX_WIDTH as usize + 1],
}

/// What decoding one slot gives (for the tests' reference schedule).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    /// The symbol value.
    pub symbol: u32,
    /// Its first cumulative slot.
    pub start: u32,
    /// Its frequency.
    pub frequency: u32,
}

/// Rounds half to even, as IEEE `roundTiesToEven`.
fn round_even(value: f64) -> f64 {
    let floor = value.floor();
    let diff = value - floor;
    if diff > 0.5 || (diff == 0.5 && floor % 2.0 != 0.0) {
        floor + 1.0
    } else {
        floor
    }
}

/// First symbol of bucket `k`: 0, 1, 2, 4, 8, …
fn bucket_first(k: u32) -> u32 {
    if k == 0 { 0 } else { 1 << (k - 1) }
}

/// Number of symbols in bucket `k`.
fn bucket_size(k: u32) -> u32 {
    if k == 0 { 1 } else { 1 << (k - 1) }
}

impl Model {
    /// The model `q` at symbol width `width` (1..=8).
    pub fn new(q: usize, width: u32) -> Model {
        assert!((1..=MAX_WIDTH).contains(&width) && q < MODEL_COUNT);
        if q == 0 {
            return Model::uniform(width);
        }
        Model::geometric(LAMBDAS[q - 1], width)
    }

    fn uniform(width: u32) -> Model {
        let step = SCALE >> width;
        let mut bucket_start = [u32::MAX; MAX_WIDTH as usize + 1];
        for k in 0..=width {
            bucket_start[k as usize] = bucket_first(k) * step;
        }
        bucket_start[0] = 1;
        let mut frequency = [step; MAX_WIDTH as usize + 1];
        frequency[0] = step - 1;
        Model::from_buckets(width, bucket_start, frequency)
    }

    fn from_buckets(width: u32, bucket_start: [u32; 9], bucket_frequency: [u32; 9]) -> Model {
        let bucket_reciprocal =
            bucket_frequency.map(|f| (1u64 << 32).div_ceil(u64::from(f.max(1))));
        Model {
            width,
            bucket_start,
            bucket_frequency,
            bucket_reciprocal,
        }
    }

    fn geometric(lambda: f64, width: u32) -> Model {
        let symbols = f64::from(1u32 << width);
        let rho = (-lambda / symbols).exp();
        let cumulative = |v: u32| (1.0 - rho.powi(v as i32)) / (1.0 - rho.powf(symbols));
        let buckets = width as usize + 1;
        // Boundaries of each bucket, plus the end of the table.
        let mut bound = [0u32; MAX_WIDTH as usize + 2];
        for k in 0..buckets {
            bound[k] = round_even(f64::from(SCALE) * cumulative(bucket_first(k as u32))) as u32;
        }
        bound[0] = 1;
        bound[buckets] = SCALE;
        let mut frequency = [0u32; MAX_WIDTH as usize + 1];
        for k in (1..buckets).rev() {
            let size = bucket_size(k as u32);
            let start = bound[k].min(bound[k + 1] - size);
            let per_symbol = round_even(f64::from(bound[k + 1] - start) / f64::from(size)) as u32;
            frequency[k] = per_symbol.max(1);
            bound[k] = bound[k + 1] - frequency[k] * size;
        }
        frequency[0] = bound[1] - bound[0];
        let mut bucket_start = [u32::MAX; MAX_WIDTH as usize + 1];
        bucket_start[..buckets].copy_from_slice(&bound[..buckets]);
        Model::from_buckets(width, bucket_start, frequency)
    }

    /// The symbol owning `slot` (a value below `2^16`); `None` for slot 0,
    /// the end-of-record slot.
    #[cfg(test)]
    pub fn decode(&self, slot: u32) -> Option<Decoded> {
        if slot == 0 {
            return None;
        }
        let bucket = self.bucket_start[1..]
            .iter()
            .filter(|&&start| slot >= start)
            .count();
        let frequency = self.bucket_frequency[bucket];
        let offset = u64::from(slot - self.bucket_start[bucket]);
        let steps = ((offset * self.bucket_reciprocal[bucket]) >> 32) as u32;
        Some(Decoded {
            symbol: bucket_first(bucket as u32) + steps,
            start: self.bucket_start[bucket] + steps * frequency,
            frequency,
        })
    }

    /// The first slot and frequency of `symbol`; for the test encoder.
    #[cfg(test)]
    pub fn locate(&self, symbol: u32) -> (u32, u32) {
        let bucket = if symbol == 0 {
            0
        } else {
            (32 - symbol.leading_zeros()) as usize
        };
        let frequency = self.bucket_frequency[bucket];
        let steps = symbol - bucket_first(bucket as u32);
        (self.bucket_start[bucket] + steps * frequency, frequency)
    }

    /// Per bucket, the slots each symbol owns, the end-of-record slot
    /// counted in bucket 0: the layout of a frequency table as hardware
    /// and the table file store it.
    pub fn bucket_frequencies(&self) -> impl Iterator<Item = u32> + '_ {
        (0..=self.width as usize).map(|k| self.bucket_frequency[k] + u32::from(k == 0))
    }
}

/// Every model at every width, built once per decoder.
#[derive(Debug, Clone)]
pub struct Models {
    /// Indexed by `(width - 1) * MODEL_COUNT + q`.
    models: Vec<Model>,
}

impl Models {
    /// Builds all `16 × 8` tables.
    pub fn new() -> Models {
        let models = (1..=MAX_WIDTH)
            .flat_map(|width| (0..MODEL_COUNT).map(move |q| Model::new(q, width)))
            .collect();
        Models { models }
    }

    /// The model `q` at `width` (1..=8).
    pub fn get(&self, q: usize, width: u32) -> &Model {
        &self.models[(width as usize - 1) * MODEL_COUNT + q]
    }
}

impl Default for Models {
    fn default() -> Models {
        Models::new()
    }
}
