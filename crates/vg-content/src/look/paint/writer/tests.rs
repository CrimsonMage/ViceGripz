use super::*;

fn record(len: usize, fields: &[(usize, &[u8])]) -> Vec<u8> {
    let mut raw = vec![0; len];
    for (at, bytes) in fields {
        raw[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
    raw
}

#[test]
fn colours_are_made_linear_per_byte() {
    assert_eq!(linear_word(0xff00_80ff), 0xff00_37ff);
    assert_eq!(linear_word(0), 0);
}

#[test]
fn a_palette_gives_its_base_and_wear_b_colours() {
    let raw = record(88, &[
        (0x0c, &56i32.to_le_bytes()),
        (0x10, &[2]),
        (0x14, &0x00ff_ffffu32.to_le_bytes()),
        (0x20, &7i32.to_le_bytes()),
        (0x24, &(-1i32).to_le_bytes()),
        (0x2c, &[1, 9]),
        (0x40, &0x0000_00ffu32.to_le_bytes()),
        (0x44, &0x0000_ff00u32.to_le_bytes()),
    ]);
    assert_eq!(palette_base(&raw), [0x00ff_ffff, 56 | 2 << 8]);
    assert_eq!(palette_wear_b(&raw, 0, 0), [0x0000_00ff, 7 | 1 << 8]);
    // Entry 1's row is -1: entry 0's colour, row and layer.
    assert_eq!(palette_wear_b(&raw, 0, 1), [0x0000_00ff, 7 | 1 << 8]);
}

#[test]
fn a_roughness_set_packs_its_ends_as_bytes() {
    let raw = record(40, &[(0x14, &0.71f32.to_le_bytes()), (0x18, &0.871f32.to_le_bytes())]);
    assert_eq!(roughness_words(&raw)[0], 0xdeb5_0000);
}

#[test]
fn a_paint_type_packs_its_coat_and_flakes() {
    let one = half::to_bits(1.0).to_le_bytes();
    let raw = record(80, &[(0x10, &[1]), (0x11, &[1]), (0x12, &one), (0x18, &[1]), (0x20, &[1]), (0x24, &0.4f32.to_le_bytes())]);
    let (_, [coat, flakes, _, _]) = paint_type_words(&raw);
    assert_eq!(coat & 0xff, 255, "amount 1");
    assert_eq!((coat >> 16) & 0xff, 102, "fixed roughness 0.4");
    assert_eq!(coat >> 24, 1 | 1 << 3, "fixed roughness used, coat F0 0.08");
    assert_eq!(flakes & 0xff, 255);
}
