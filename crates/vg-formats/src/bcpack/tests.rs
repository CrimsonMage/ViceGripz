//! Tests on synthetic data only: streams from the test encoder
//! ([`encoder`]), lanes and table files made up here.

mod encoder;

use super::blocks::{self, Lanes, distance, interleave, zigzag};
use super::entropy::{self, LANES, LaneModels, Row, Stream, decode_rows};
use super::model::{MAX_WIDTH, MODEL_COUNT, Model, Models};
use super::tables::{self, FILE_SIZE};
use super::{Error, Tables, decode};
use encoder::{Random, Style, chunk};

const BC1_WIDTHS: [u32; 12] = [8, 8, 5, 6, 5, 5, 6, 5, 8, 8, 8, 8];
const BC7_WIDTHS: [u32; 16] = [4, 4, 8, 8, 8, 8, 8, 7, 7, 5, 6, 8, 8, 8, 8, 5];

/// Random lane-major symbols for `widths`.
fn random_lanes(widths: &[u32], units: usize, random: &mut Random) -> Vec<u8> {
    widths
        .iter()
        .flat_map(|&width| (0..units).map(|_| random.symbol(width)).collect::<Vec<_>>())
        .collect()
}

const STYLES: [Style; 3] = [
    Style {
        record_symbols: 37,
        model: 5,
        trim: true,
    },
    Style {
        record_symbols: 200,
        model: 0,
        trim: false,
    },
    Style {
        record_symbols: 9,
        model: 12,
        trim: true,
    },
];

// The probability models.

#[test]
fn every_model_fills_the_probability_scale() {
    for width in 1..=MAX_WIDTH {
        for q in 0..MODEL_COUNT {
            let model = Model::new(q, width);
            let total: u32 = (0..1u32 << width).map(|s| model.locate(s).1).sum();
            assert_eq!(total + 1, 1 << 16, "q {q} width {width}");
            assert_eq!(model.decode(0), None, "slot 0 ends a record");
        }
    }
}

#[test]
fn decoding_a_slot_inverts_locating_a_symbol() {
    let model = Model::new(7, 6);
    for symbol in 0..64 {
        let (start, frequency) = model.locate(symbol);
        for slot in [start, start + frequency - 1] {
            let found = model.decode(slot).expect("a symbol slot");
            assert_eq!(
                (found.symbol, found.start, found.frequency),
                (symbol, start, frequency)
            );
        }
    }
}

/// The reciprocal that replaces the division finds the same symbol as a
/// plain search of the cumulative table, for every slot of every model.
#[test]
fn every_slot_decodes_to_its_symbol() {
    for width in 1..=MAX_WIDTH {
        for q in 0..MODEL_COUNT {
            let model = Model::new(q, width);
            let mut slot = 1;
            for symbol in 0..1u32 << width {
                let (start, frequency) = model.locate(symbol);
                assert_eq!(start, slot, "q {q} width {width} symbol {symbol}");
                for s in start..start + frequency {
                    assert_eq!(model.decode(s).map(|d| d.symbol), Some(symbol));
                }
                slot += frequency;
            }
        }
    }
}

/// Spot values of Microsoft's MIT-licensed `silicon-rans` sample tables.
#[test]
fn models_match_the_published_tables() {
    let frequencies: Vec<u32> = Model::new(12, 5).bucket_frequencies().collect();
    assert_eq!(frequencies, [53291, 9957, 1104, 14, 1, 1]);
    let model = Model::new(1, 8);
    let bucket_starts = [362, 722, 1440, 2864, 5664, 11072, 21184, 38784];
    for (k, &start) in bucket_starts.iter().enumerate() {
        let first_symbol = 1 << k;
        assert_eq!(model.decode(start).map(|d| d.symbol), Some(first_symbol));
        assert_eq!(
            model.decode(start - 1).map(|d| d.symbol),
            Some(first_symbol - 1)
        );
    }
    let uniform: Vec<u32> = Model::new(0, 3).bucket_frequencies().collect();
    assert_eq!(uniform, [8192, 8192, 8192, 8192]);
}

// The entropy layer.

#[test]
fn lanes_survive_a_round_trip() {
    let models = Models::new();
    let mut random = Random::new(7);
    for units in [1, 2, 31, 500] {
        let symbols = random_lanes(&BC1_WIDTHS, units, &mut random);
        let stream = chunk(&symbols, &BC1_WIDTHS, units, &STYLES, &models);
        assert_eq!(
            decode_lanes(&stream, &BC1_WIDTHS, units, &models),
            Ok(symbols)
        );
    }
}

#[test]
fn sixteen_lanes_with_long_records_survive_a_round_trip() {
    let models = Models::new();
    let mut random = Random::new(11);
    let units = 1200;
    let symbols = random_lanes(&BC7_WIDTHS, units, &mut random);
    let long = Style {
        record_symbols: units,
        model: 0,
        trim: true,
    };
    let stream = chunk(&symbols, &BC7_WIDTHS, units, &[long, STYLES[0]], &models);
    assert!(stream.len() > 257 * 4, "records of the extended form");
    assert_eq!(
        decode_lanes(&stream, &BC7_WIDTHS, units, &models),
        Ok(symbols)
    );
}

#[test]
fn a_stream_must_be_used_exactly() {
    let models = Models::new();
    let mut random = Random::new(3);
    let symbols = random_lanes(&BC1_WIDTHS, 64, &mut random);
    let stream = chunk(&symbols, &BC1_WIDTHS, 64, &STYLES, &models);
    assert_eq!(decode_lanes(&stream, &BC1_WIDTHS, 64, &models), Ok(symbols));
    // Lanes ask for bytes a little ahead, so the very last byte may come
    // too late to matter; half the stream cannot do.
    let short = &stream[..stream.len() / 2];
    assert!(decode_lanes(short, &BC1_WIDTHS, 64, &models).is_err());
    let mut long = stream.clone();
    long.extend([0x5a; 64]);
    assert!(decode_lanes(&long, &BC1_WIDTHS, 64, &models).is_err());
    assert!(decode_lanes(&stream, &BC1_WIDTHS, 65, &models).is_err());
}

#[test]
fn corrupt_streams_fail_without_panicking() {
    let models = Models::new();
    let mut random = Random::new(5);
    let symbols = random_lanes(&BC1_WIDTHS, 80, &mut random);
    let stream = chunk(&symbols, &BC1_WIDTHS, 80, &STYLES, &models);
    for _ in 0..300 {
        let mut broken = stream.clone();
        let at = random.below(broken.len() as u32) as usize;
        broken[at] ^= 1 << random.below(8);
        if let Ok(decoded) = decode_lanes(&broken, &BC1_WIDTHS, 80, &models) {
            assert_eq!(decoded.len(), symbols.len());
        }
    }
}

#[test]
fn records_that_keep_their_state_decode_without_panicking() {
    let models = Models::new();
    // One lane: mode with the restart bit clear, length 1, state byte.
    let stream = [0x05, 0x00, 0x01];
    let _ = decode_lanes(&stream, &[8], 1, &models);
}

// Block assembly helpers.

#[test]
fn folded_distances() {
    assert_eq!([0, 2, 4, 254].map(distance), [0, 1, 2, 127]);
    assert_eq!([1, 3, 255].map(distance), [255, 254, 128]);
}

#[test]
fn interleaving_and_zigzag() {
    assert_eq!(interleave(0b1111, 0), 0b0101_0101);
    assert_eq!(interleave(0, 0b1111), 0b1010_1010);
    assert_eq!(interleave(0b0001, 0b1000), 0b1000_0001);
    assert_eq!([0, 1, 2, 3, 4, 255].map(zigzag), [0, -1, 1, -2, 2, -128]);
}

// A synthetic table file.

/// A table file whose frequency section is right and whose other tables
/// are made up: index codes `code(symbol)`, histories filled by `fill`.
fn table_file(fill: u8) -> Vec<u8> {
    let mut file = vec![fill; FILE_SIZE];
    let models = Models::new();
    for width in 1..=MAX_WIDTH {
        for q in 0..MODEL_COUNT {
            let row = ((width as usize - 1) * MODEL_COUNT + q) * 9;
            let frequencies: Vec<u32> = models.get(q, width).bucket_frequencies().collect();
            for k in 0..9 {
                let value = frequencies.get(k).copied().unwrap_or(0) as u16;
                file[2 * (row + k)..2 * (row + k) + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
    }
    for symbol in 0..256 {
        file[0x0900 + symbol] = symbol as u8;
        file[0x0a40 + symbol] = !(symbol as u8);
    }
    for symbol in 0..64 {
        let pair = (symbol & 7) | (symbol >> 3) << 4;
        for offset in [0x0a00, 0x0b40, 0x0b80] {
            file[offset + symbol] = pair as u8;
        }
    }
    let mode_codes: [(usize, u16); 3] = [(0, 0x0046), (1, 0x0044), (2, 0x0581)];
    file[0x0bc0..0x0fc0].fill(0);
    for (slot, entry) in mode_codes {
        file[0x0bc0 + 2 * slot..0x0bc0 + 2 * slot + 2].copy_from_slice(&entry.to_le_bytes());
    }
    for k in 0..255 {
        let bc7 = 0xbd12 + 116 * k;
        file[bc7] = 6;
        file[bc7 + 50..bc7 + 54].copy_from_slice(&[4, 0, 0, 0]);
        file[0x834c + 58 * k + 25] = 11;
    }
    file
}

#[test]
fn the_table_file_is_checked() {
    assert!(Tables::from_bytes(&table_file(0)).is_ok());
    assert_eq!(
        Tables::from_bytes(&[0; 100]).err(),
        Some(Error::Tables("the file has the wrong size"))
    );
    let mut wrong = table_file(0);
    wrong[2 * 9 * 16 + 2] ^= 1;
    assert_eq!(
        Tables::from_bytes(&wrong).err(),
        Some(Error::Tables("the probability tables differ from the file"))
    );
    let mut bad_history = table_file(0);
    bad_history[0xbd12] = 9;
    assert!(Tables::from_bytes(&bad_history).is_err());
}

// BC1, BC3, BC4, BC5.

/// Lane-major symbols from per-unit rows of lane values.
/// Rows of lane symbols from units given as lists of each lane's symbol.
fn rows_from_units(units: &[Vec<u8>]) -> Vec<Row> {
    units
        .iter()
        .map(|unit| {
            let mut row = [0u8; LANES];
            row[..unit.len()].copy_from_slice(unit);
            row
        })
        .collect()
}

/// The fast decoder's rows as lane-major symbols, as the encoder takes them.
fn decode_lanes(
    stream: &[u8],
    widths: &[u32],
    units: usize,
    models: &Models,
) -> Result<Vec<u8>, Error> {
    let rows = decode_rows(stream, widths, units, &LaneModels::new(models))?;
    Ok((0..widths.len())
        .flat_map(|lane| rows.iter().map(move |row| row[lane]))
        .collect())
}

#[test]
fn bc1_blocks_predict_and_refer_back() {
    let formats = tables::parse(&table_file(9));
    // Block 0: no reference; block 1: the block before, no change; block 2:
    // history entry 254 (filled with 9s), R0 one more.
    let units = vec![
        vec![0, 0, 6, 20, 1, 0, 3, 30, 1, 0, 255, 2],
        vec![2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 255, 2],
        vec![5, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ];
    let rows = rows_from_units(&units);
    let lanes = Lanes {
        rows: &rows,
        units: 3,
    };
    let mut out = [0u8; 24];
    blocks::bc1(&lanes, &formats, &mut out).unwrap();
    // R0 3, G0 10, B0 31, R1 0, G1 62, B1 15.
    let c0: u16 = 3 << 11 | 10 << 5 | 31;
    let c1: u16 = 62 << 5 | 15;
    let first = [c0.to_le_bytes(), c1.to_le_bytes()].concat();
    assert_eq!(out[..4], first[..]);
    // Quadrants TL TR BL BR from code bytes 1, 0, 255, 2: pixel (0,0) of
    // weight 1 is selector 2, weight 3 everywhere is selector 1 (0x55),
    // pixel (0,0) of weight 2 is selector 3.
    assert_eq!(out[4..8], [0x02, 0x00, 0x05 | 0x03 << 4, 0x05]);
    assert_eq!(out[8..16], out[..8]);
    let history: u16 = 10 << 11 | 9 << 5 | 9;
    assert_eq!(out[16..18], history.to_le_bytes());
}

#[test]
fn bc4_blocks_start_from_the_middle() {
    let formats = tables::parse(&table_file(0));
    let units = vec![vec![0, 0, 4, 1, 0o01, 0, 0, 0, 0, 0, 0, 0o77]];
    let rows = rows_from_units(&units);
    let lanes = Lanes {
        rows: &rows,
        units: 1,
    };
    let mut out = [0u8; 8];
    blocks::bc4(&lanes, &formats, &mut out).unwrap();
    assert_eq!(out[..2], [130, 127]);
    // Pixel 0 weight 1 -> selector 2; pixels 14 and 15 weight 7 -> 1.
    let bits = u64::from_le_bytes([out[2], out[3], out[4], out[5], out[6], out[7], 0, 0]);
    assert_eq!(bits & 7, 2);
    assert_eq!(bits >> 42, 0o11);
}

#[test]
fn bc5_and_bc3_split_fields_over_two_units() {
    let formats = tables::parse(&table_file(0x80));
    // BC5: red endpoint 0 from unit 0 lane 2, green endpoint 1 from unit 1
    // lane 3; distance bits: unit 0 gives the even bits.
    let units = vec![
        vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    ];
    let rows = rows_from_units(&units);
    let lanes = Lanes {
        rows: &rows,
        units: 2,
    };
    let mut out = [0u8; 16];
    blocks::bc5(&lanes, &formats, &mut out).unwrap();
    assert_eq!([out[0], out[1], out[8], out[9]], [129, 128, 128, 127]);

    // BC3: unit 0's distance symbol 2 is bit 2 of the folded distance 4,
    // two blocks back from block 0: history entry 1, all 0x80 bytes.
    let units = vec![vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], vec![0; 12]];
    let rows = rows_from_units(&units);
    let lanes = Lanes {
        rows: &rows,
        units: 2,
    };
    blocks::bc3(&lanes, &formats, &mut out).unwrap();
    // Colour 128 wraps to 0 in every channel's range; alpha is stored
    // offset by 128, so it is 0.
    assert_eq!([out[0], out[1]], [0, 0]);
    assert_eq!(out[8..12], [0, 0, 0, 0]);
}

#[test]
fn reserved_lanes_must_be_zero() {
    let formats = tables::parse(&table_file(0));
    let mut unit = vec![0u8; 12];
    unit[1] = 1;
    let rows = rows_from_units(&[unit]);
    let lanes = Lanes {
        rows: &rows,
        units: 1,
    };
    let mut out = [0u8; 8];
    assert!(blocks::bc1(&lanes, &formats, &mut out).is_err());
}

// BC7 and BC6H.

/// A 128-bit block written field by field, lowest bit first.
#[derive(Default)]
struct Bits {
    value: u128,
    position: u32,
}

impl Bits {
    fn put(mut self, value: u32, count: u32) -> Bits {
        self.value |= u128::from(value) << self.position;
        self.position += count;
        self
    }

    fn repeat(self, value: u32, count: u32, times: u32) -> Bits {
        (0..times).fold(self, |bits, _| bits.put(value, count))
    }

    fn bytes(self) -> [u8; 16] {
        assert_eq!(self.position, 128);
        self.value.to_le_bytes()
    }
}

/// Decodes blocks of format `bc` straight from per-unit lane values.
fn decode_units(bc: u8, units: &[Vec<u8>], tables: &Tables) -> Vec<u8> {
    let rows = rows_from_units(units);
    let lanes = Lanes {
        rows: &rows,
        units: units.len(),
    };
    let mut out = vec![0u8; units.len() * 8];
    match bc {
        6 => super::bc6::decode(&lanes, &tables.bc6_history, &mut out).unwrap(),
        _ => super::bc7::decode(&lanes, &tables.bc7, &mut out).unwrap(),
    }
    out
}

#[test]
fn bc7_fields_and_indices() {
    let tables = Tables::from_bytes(&table_file(0)).unwrap();
    // Mode 6 (code in row 0, column 0): R0 +5, A1 -1, pixel 0 index -1.
    let mut left = vec![0u8; 16];
    let mut right = vec![0u8; 16];
    left[2] = 10;
    right[5] = 1;
    left[11] = 0b10;
    // Block 1 refers to block 0 for both endpoints and indices.
    let mut next_left = vec![0u8; 16];
    next_left[1] = 1;
    let out = decode_units(7, &[left, right, next_left, vec![0; 16]], &tables);
    let expected = Bits::default()
        .put(1 << 6, 7)
        .put(2, 7)
        .repeat(0, 7, 6)
        .put(127, 7)
        .put(1, 1)
        .put(0, 1)
        .put(7, 3)
        .repeat(0, 4, 15)
        .bytes();
    assert_eq!(out[..16], expected);
    assert_eq!(out[16..], expected);
}

#[test]
fn bc7_history_indices_follow_their_precision() {
    // History entry 0: 4-bit indices, pixel p's index p, the values
    // right after the precision.
    let mut file = table_file(0);
    let entry = 0xbd12;
    file[entry + 50..entry + 52].copy_from_slice(&4u16.to_le_bytes());
    for p in 0..16u16 {
        file[entry + 52 + 2 * p as usize..][..2].copy_from_slice(&p.to_le_bytes());
    }
    let tables = Tables::from_bytes(&file).unwrap();
    // Mode 6, both references one back from block 0 (history entry 0), no
    // deltas: the entry's endpoints (zero) and its indices.
    let mut left = vec![0u8; 16];
    left[1] = 1;
    let out = decode_units(7, &[left, vec![0; 16]], &tables);
    let mut expected = Bits::default()
        .put(1 << 6, 7)
        .repeat(0, 7, 8)
        .repeat(0, 1, 2)
        .put(0, 3);
    for p in 1..16 {
        expected = expected.put(p, 4);
    }
    assert_eq!(out, expected.bytes());
}

#[test]
fn bc7_predicts_across_modes() {
    let tables = Tables::from_bytes(&table_file(0)).unwrap();
    // Block 0: mode 6, R0 field 100. Block 1: mode 4 (column 1), same
    // references, no deltas: R0 at 5 bits is 100 >> 3.
    let mut left = vec![0u8; 16];
    left[2] = 200;
    let mut next_left = vec![0u8; 16];
    next_left[1] = 1;
    next_left[15] = 1;
    let out = decode_units(7, &[left, vec![0; 16], next_left, vec![0; 16]], &tables);
    let expected = Bits::default()
        .put(1 << 4, 5)
        .put(0, 3)
        .put(12, 5)
        .repeat(0, 5, 5)
        .repeat(0, 6, 2)
        .repeat(0, 1, 31)
        .repeat(0, 1, 47)
        .bytes();
    assert_eq!(out[16..], expected);
}

#[test]
fn bc6h_zero_reference_is_mid_range() {
    let tables = Tables::from_bytes(&table_file(0)).unwrap();
    // Mode 11 (lane 15 unit 0 = 10): untransformed, one region.
    let mut left = vec![0u8; 16];
    left[15] = 10;
    let out = decode_units(6, &[left, vec![0; 16]], &tables);
    let expected = Bits::default()
        .put(3, 5)
        .repeat(512, 10, 6)
        .put(0, 3)
        .repeat(8, 4, 15)
        .bytes();
    assert_eq!(out, expected);
}

// The whole pipeline.

#[test]
fn chunks_decode_end_to_end() {
    let tables = Tables::from_bytes(&table_file(0)).unwrap();
    let mut random = Random::new(13);
    let units = 96;
    let mut symbols = random_lanes(&BC1_WIDTHS, units, &mut random);
    symbols[units..2 * units].fill(0);
    let stream = chunk(&symbols, &BC1_WIDTHS, units, &STYLES, &Models::new());
    let mut out = vec![0u8; units * 8];
    decode(1, &stream, &mut out, &tables).unwrap();
    let mut direct = vec![0u8; units * 8];
    let rows: Vec<Row> = (0..units)
        .map(|unit| {
            let mut row = [0u8; LANES];
            for lane in 0..BC1_WIDTHS.len() {
                row[lane] = symbols[lane * units + unit];
            }
            row
        })
        .collect();
    let lanes = Lanes { rows: &rows, units };
    blocks::bc1(&lanes, &tables.formats, &mut direct).unwrap();
    assert_eq!(out, direct);
    assert!(decode(2, &stream, &mut out, &tables).is_err());
    assert!(decode(7, &stream, &mut out[..8], &tables).is_err());
}

/// The AVX2 rounds give what the rounds a lane at a time give.
#[test]
fn wide_and_plain_lanes_agree() {
    let models = Models::new();
    let lane_models = LaneModels::new(&models);
    let mut random = Random::new(21);
    for (widths, units) in [(&BC1_WIDTHS[..], 300), (&BC7_WIDTHS[..], 200)] {
        let symbols = random_lanes(widths, units, &mut random);
        let stream = chunk(&symbols, widths, units, &STYLES, &models);
        let decode = |lanes: entropy::Lanes| {
            let mut lanes = lanes;
            let mut rows = vec![[0u8; LANES]; units];
            lanes
                .run(&mut Stream::new(&stream), &mut rows)
                .map(|_| rows)
        };
        let wide = decode(entropy::Lanes::new(&lane_models, widths));
        let plain = decode(entropy::Lanes::new(&lane_models, widths).plain());
        assert!(wide.is_ok());
        assert_eq!(wide, plain);
    }
}

#[test]
fn the_built_in_tables_are_whole() {
    assert_eq!(super::BUILTIN.len(), FILE_SIZE);
    assert!(Tables::builtin().is_ok());
}
