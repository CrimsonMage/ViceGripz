//! Tests of the branch records on hand-built files, and one against the
//! title's own buffer where a path to it is given.

use super::*;

/// A stored entry: `level`, the length, the profile, and a frame that
/// turns model space by `turn` (rows) and moves it by `shift`.
fn entry(level: u32, length: f32, profile: u32, turn: [[f32; 3]; 3], shift: [f32; 3]) -> Vec<u8> {
    let mut e = vec![0u8; ENTRY_SIZE];
    e[LEVEL..LEVEL + 4].copy_from_slice(&level.to_le_bytes());
    e[PATH] = 3;
    e[LENGTH..LENGTH + 4].copy_from_slice(&length.to_le_bytes());
    e[PROFILE..PROFILE + 4].copy_from_slice(&profile.to_le_bytes());
    e[GAIN..GAIN + 2].copy_from_slice(&0x4200u16.to_le_bytes()); // 3.0
    for r in 0..3 {
        for c in 0..3 {
            let at = TO_BRANCH + r * 16 + c * 4;
            e[at..at + 4].copy_from_slice(&turn[r][c].to_le_bytes());
        }
        let at = TO_BRANCH + r * 16 + 12;
        e[at..at + 4].copy_from_slice(&shift[r].to_le_bytes());
    }
    e
}

/// A file of the whole tree's entry and `branches`.
fn file(whole: Vec<u8>, branches: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0u8; FIRST_ENTRY];
    out[ROOT..ROOT + 4].copy_from_slice(&(branches.len() as u32).to_le_bytes());
    out.extend(whole);
    for b in branches {
        out.extend(b);
    }
    out
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn float_at(record: &[u8; RECORD_SIZE], at: usize) -> f32 {
    f32::from_le_bytes(record[at..at + 4].try_into().unwrap())
}

#[test]
fn records_put_the_whole_tree_last() {
    let bytes = file(entry(0, 0.0, 6, IDENTITY, [0.0; 3]), &[entry(1, 2.0, 1, IDENTITY, [0.0; 3]), entry(2, 0.5, 3, IDENTITY, [0.0; 3])]);
    let tree = read(&bytes).unwrap();
    let records = tree.records();
    assert_eq!(records.len(), 3);
    assert_eq!(records[0][0], 1);
    assert_eq!(records[1][0], 2);
    // The whole tree: level 0, profile 6, its zero length written as 0.1.
    assert_eq!(&records[2][0..2], &[0, 6]);
    assert_eq!(u16::from_le_bytes([records[2][2], records[2][3]]), half_toward_zero(0.1));
    assert_eq!(records[0][4], 3);
    assert_eq!(float_at(&records[0], 28), 3.0);
}

#[test]
fn the_pivot_and_direction_come_from_the_frame_inverted() {
    // The frame turns model space a quarter about z (x to y) and moves
    // it: the branch's origin in model space is where the frame maps to
    // zero, its z axis model z; a scale on x must not move the pivot.
    let turn = [[0.0, 2.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let pivot = [1.0, -4.0, 2.0];
    let shift = std::array::from_fn(|r| -(turn[r][0] * pivot[0] + turn[r][1] * pivot[1] + turn[r][2] * pivot[2]));
    let record = read(&file(entry(0, 0.0, 6, IDENTITY, [0.0; 3]), &[entry(1, 4.0, 0, turn, shift)])).unwrap().records()[0];
    for (k, expected) in pivot.iter().enumerate() {
        assert!((float_at(&record, 56 + 4 * k) - expected).abs() < 1e-5);
    }
    assert!((float_at(&record, 76) - 0.25).abs() < 1e-6);
    assert_eq!(float_at(&record, 68), 0.0);
}

#[test]
fn a_singular_frame_gives_nan_as_the_title_does() {
    let record = read(&file(entry(0, 0.0, 6, [[0.0; 3]; 3], [0.0; 3]), &[])).unwrap().records()[0];
    assert!(float_at(&record, 56).is_nan());
}

#[test]
fn halves_round_toward_zero() {
    assert_eq!(half_toward_zero(1.0), 0x3c00);
    assert_eq!(half_toward_zero(-2.0), 0xc000);
    // 1 + 1/1024 + a little: rounds down to 1 + 1/1024, never up.
    assert_eq!(half_toward_zero(1.0 + 1.0 / 1024.0 + 1.0 / 4096.0), 0x3c01);
    assert_eq!(half_toward_zero(1.0 + 1.0 / 1024.0 - 1e-6), 0x3c00);
    assert_eq!(half_toward_zero(0.1), 0x2e66);
    assert_eq!(half_toward_zero(1e6), 0x7bff);
    assert_eq!(half_toward_zero(f32::INFINITY), 0x7c00);
    assert_eq!(half_toward_zero(6e-8), 0x0001);
    assert_eq!(half_toward_zero(1e-9), 0);
}

#[test]
fn a_short_file_is_none() {
    assert_eq!(read(&[0u8; 0x20]), None);
    let mut bytes = file(entry(0, 0.0, 6, IDENTITY, [0.0; 3]), &[]);
    bytes[ROOT..ROOT + 4].copy_from_slice(&5u32.to_le_bytes());
    assert_eq!(read(&bytes), None);
}

/// Against the title's own buffer: `VG_BRANCH_FILE` a tree's `#mt` file
/// and `VG_BRANCH_GPU` the records the title uploaded for it (taken from a
/// memory dump; neither is in the repository). Heads identical, floats
/// within rounding.
#[test]
#[ignore]
fn records_match_the_titles_buffer() {
    let (Ok(file), Ok(gpu)) = (std::env::var("VG_BRANCH_FILE"), std::env::var("VG_BRANCH_GPU")) else {
        panic!("set VG_BRANCH_FILE and VG_BRANCH_GPU");
    };
    let records = read(&std::fs::read(file).unwrap()).unwrap().records();
    let reference = std::fs::read(gpu).unwrap();
    assert_eq!(records.len() * RECORD_SIZE, reference.len());
    for (k, record) in records.iter().enumerate() {
        let theirs = &reference[k * RECORD_SIZE..(k + 1) * RECORD_SIZE];
        assert_eq!(&record[..32], &theirs[..32], "record {k}'s head");
        for at in (32..RECORD_SIZE).step_by(4) {
            let (a, b) = (float_at(record, at), f32::from_le_bytes(theirs[at..at + 4].try_into().unwrap()));
            assert!((a - b).abs() < 1e-4 || (a.is_nan() && b.is_nan()), "record {k} at {at}: {a} against {b}");
        }
    }
}
