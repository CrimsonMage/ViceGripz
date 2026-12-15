//! The title's camera constant buffer (`b0` space 1, 480 bytes) and the
//! per-placement transforms, laid out as 6StarWarrant read them from the
//! title's frames (its `docs/camera.md`): row-vector matrices
//! (`clip = [x y z 1] · M`), a view of rotation only, a reversed-depth
//! projection with near 0.15 m and far 10 km, and every position relative
//! to the camera.

use vg_content::raster::Camera;

/// The title's near and far planes, in metres.
pub const NEAR: f32 = 0.15;
pub const FAR: f32 = 10_000.0;
/// Bytes of the camera buffer.
pub const CAMERA_BYTES: usize = 480;
/// Bytes of one draw's slot: this frame's and the last frame's
/// model-to-camera-relative matrix (64 bytes each), then at
/// [`TINT_RECORD`] its palette record, at [`PLACEMENT_RECORD`] its batch
/// placement record, in a slot aligned for a dynamic offset.
pub const TRANSFORM_SLOT: usize = 512;
/// Where in a draw's slot its palette record starts (`t69`, 8 bytes:
/// word 0 the row of the tint palettes as a float, a negative row taking
/// the material's own, `b4[0]`; read off `MS_VS_TransformD`). Bound at
/// this offset, which must meet the device's storage offset alignment.
pub const TINT_RECORD: usize = 128;
/// Where in a draw's slot its batch placement record starts: the 64-byte
/// record the batched props' mesh programs read (`t244`, and `t245` for
/// the last frame), as the archive's instance lists hold it
/// ([`placement_record`]).
pub const PLACEMENT_RECORD: usize = 256;
/// Bytes of a batch placement record.
pub const PLACEMENT_BYTES: usize = 64;
/// The size of the camera's cells, in metres: a batched prop's mesh
/// program takes the eye as a position in its cell (`0xd0`) and the cell
/// (word 55), and subtracts both from a placement's world position.
const CELL: f32 = 32.0;

type Matrix = [[f32; 4]; 4];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}

fn transpose(a: &Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-20);
    [v[0] / length, v[1] / length, v[2] / length]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The view's rotation: its columns the camera's right, up and back
/// directions in the world (Z up).
pub fn view(camera: &Camera) -> Matrix {
    let forward = unit([camera.target[0] - camera.eye[0], camera.target[1] - camera.eye[1], camera.target[2] - camera.eye[2]]);
    let right = unit(cross(forward, [0.0, 0.0, 1.0]));
    let up = cross(right, forward);
    let back = [-forward[0], -forward[1], -forward[2]];
    [[right[0], up[0], back[0], 0.0], [right[1], up[1], back[1], 0.0], [right[2], up[2], back[2], 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// The reversed-depth projection of a vertical angle of view and an
/// aspect (width over height), without jitter.
pub fn projection(angle: f32, aspect: f32) -> Matrix {
    let f = 1.0 / (angle * 0.5).tan();
    let depth = NEAR / (FAR - NEAR);
    [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, depth, -1.0], [0.0, 0.0, FAR * depth, 0.0]]
}

fn put(bytes: &mut [u8], at: usize, m: &Matrix) {
    for (k, v) in m.iter().flatten().enumerate() {
        bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// The row-vector matrix `buffer` gives the programs from the world
/// relative to the eye to clip space (view times projection).
pub fn view_projection(camera: &Camera, aspect: f32) -> Matrix {
    multiply(&view(camera), &projection(camera.angle, aspect))
}

/// The camera buffer for `camera` seen at `aspect`: this frame and the
/// last the same (a still view).
pub fn buffer(camera: &Camera, aspect: f32) -> Vec<u8> {
    let v = view(camera);
    let p = projection(camera.angle, aspect);
    let vp = view_projection(camera, aspect);
    let mut bytes = vec![0u8; CAMERA_BYTES];
    put(&mut bytes, 0x000, &v);
    put(&mut bytes, 0x040, &p);
    put(&mut bytes, 0x080, &transpose(&v));
    put_eye(&mut bytes, camera.eye);
    put(&mut bytes, 0x0e0, &v);
    put(&mut bytes, 0x120, &p);
    put(&mut bytes, 0x160, &vp);
    put(&mut bytes, 0x1a0, &vp);
    bytes
}

/// The eye in the camera buffer: at `0xc0` minus the eye (and 1); at
/// `0xd0` the eye in its cell of [`CELL`] metres across, and in word 55
/// the cell (x in the low half, y in the high half, signed; height has no
/// cells), as a batched prop's mesh program subtracts them from a
/// placement's world position (`(p - word 52) - 32 · cell` per axis, read
/// off `MS_VS_TransformD`'s batched form).
fn put_eye(bytes: &mut [u8], eye: [f32; 3]) {
    let mut put_word = |at: usize, word: u32| bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    for (k, value) in [-eye[0], -eye[1], -eye[2], 1.0].iter().enumerate() {
        put_word(0xc0 + 4 * k, value.to_bits());
    }
    let cell = |axis: usize| (eye[axis] / CELL).trunc().clamp(f32::from(i16::MIN), f32::from(i16::MAX));
    let (cell_x, cell_y) = (cell(0), cell(1));
    put_word(0xd0, (eye[0] - CELL * cell_x).to_bits());
    put_word(0xd4, (eye[1] - CELL * cell_y).to_bits());
    put_word(0xd8, eye[2].to_bits());
    put_word(0xdc, u32::from(cell_x as i16 as u16) | u32::from(cell_y as i16 as u16) << 16);
}

/// The camera buffer for a view whose clip matrix (rows first, column
/// vectors, the World view's: depth reversed) is `clip`, seen from `eye`
/// along `axes` (right, up, forward): the title's programs then put each
/// point where the World view's own programs do, at the same depth.
pub fn buffer_from_clip(clip: &Matrix, eye: [f32; 3], axes: [[f32; 3]; 3]) -> Vec<u8> {
    // The positions arrive relative to the eye: the eye's clip position
    // goes into the translation.
    let mut relative = *clip;
    for (row, out) in clip.iter().zip(relative.iter_mut()) {
        out[3] = row[0] * eye[0] + row[1] * eye[1] + row[2] * eye[2] + row[3];
    }
    let vp = transpose(&relative);
    let [right, up, forward] = axes;
    let v: Matrix = [[right[0], up[0], -forward[0], 0.0], [right[1], up[1], -forward[1], 0.0], [right[2], up[2], -forward[2], 0.0], [0.0, 0.0, 0.0, 1.0]];
    let p = multiply(&transpose(&v), &vp);
    let mut bytes = vec![0u8; CAMERA_BYTES];
    put(&mut bytes, 0x000, &v);
    put(&mut bytes, 0x040, &p);
    put(&mut bytes, 0x080, &transpose(&v));
    put_eye(&mut bytes, eye);
    put(&mut bytes, 0x0e0, &v);
    put(&mut bytes, 0x120, &p);
    put(&mut bytes, 0x160, &vp);
    put(&mut bytes, 0x1a0, &vp);
    bytes
}

/// A placement's slot for a draw: its matrix (three rows of four,
/// column-vector, `World::matrix`) as a row-vector matrix to the world
/// relative to the eye, this frame's and the last's, and its palette
/// record: its `tintValue` as the row (the row the WGSL families take),
/// then its row and room packed as `view3d::palette_row` packs them (the
/// bridge's room, `room.rs`); and its batch placement record
/// ([`placement_record`], with its tint colour: rgb, how much).
pub fn transforms(matrix: &[[f32; 4]; 3], eye: [f32; 3], tint_row: u8, packed_room: f32, tint_colour: [u8; 4]) -> Vec<u8> {
    let mut m: Matrix = [[0.0; 4]; 4];
    for column in 0..3 {
        for row in 0..3 {
            m[column][row] = matrix[row][column];
        }
        m[3][column] = matrix[column][3] - eye[column];
    }
    m[3][3] = 1.0;
    let mut bytes = vec![0u8; TRANSFORM_SLOT];
    put(&mut bytes, 0, &m);
    put(&mut bytes, 64, &m);
    bytes[TINT_RECORD..TINT_RECORD + 4].copy_from_slice(&f32::from(tint_row).to_le_bytes());
    bytes[TINT_RECORD + 4..TINT_RECORD + 8].copy_from_slice(&packed_room.to_le_bytes());
    bytes[PLACEMENT_RECORD..PLACEMENT_RECORD + PLACEMENT_BYTES].copy_from_slice(&placement_record(matrix, tint_row, tint_colour));
    bytes
}

/// A placement as a batched prop's record (`t244`, read off
/// `MS_VS_TransformD`'s batched form): three float4s, the k-th the
/// matrix's column k (its first three rows) with the position on axis k
/// last, in the world's space (the program takes `x = c0.x·px + c1.x·py +
/// c2.x·pz + c0.w`, as a capture of a turned prop lands on its decoded
/// points only so); then word 13 the tint (bit 31 clear: the top byte the
/// palette row, the low three bytes a colour; set: bits 24-30 over 127
/// how much of the colour). Words 12 and 14 are not read; word 15 (bytes
/// 2 and 3 the metalness and roughness over 255, its low half the
/// culling's distance scale, 6StarWarrant) is not in the kept instance:
/// zero (**untraced**).
pub fn placement_record(matrix: &[[f32; 4]; 3], tint_row: u8, tint_colour: [u8; 4]) -> [u8; PLACEMENT_BYTES] {
    let mut record = [0u8; PLACEMENT_BYTES];
    for k in 0..3 {
        let words = [matrix[0][k], matrix[1][k], matrix[2][k], matrix[k][3]];
        for (j, value) in words.iter().enumerate() {
            record[16 * k + 4 * j..16 * k + 4 * j + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    record[52..56].copy_from_slice(&tint_word(tint_row, tint_colour).to_le_bytes());
    record
}

/// The archive's tint word, as far as the kept instance gives it back
/// (`vg_content::instanced`): a palette row in the top byte; else a
/// colour with how much of it (bit 31 set, bits 24-30 over 127); else
/// [`NO_TINT`].
fn tint_word(tint_row: u8, [red, green, blue, share]: [u8; 4]) -> u32 {
    if tint_row != 0 {
        return u32::from(tint_row) << 24;
    }
    if share == 0 {
        return NO_TINT;
    }
    let how_much = (u32::from(share) * 127 + 127) / 255;
    u32::from_le_bytes([red, green, blue, 0]) | (0x80 | how_much) << 24
}

/// The tint word of a placement tinted by nothing: a colour applied not at
/// all (bit 31 set, the amount 0). A word of 0 is black applied whole: the
/// batched mesh program takes the low bytes as the colour, wholly applied
/// while bit 31 is clear (6StarWarrant's reading of its translation).
const NO_TINT: u32 = 0x8000_0000;

#[cfg(test)]
mod tests {
    use super::*;

    fn row_times(p: [f32; 4], m: &Matrix) -> [f32; 4] {
        std::array::from_fn(|j| (0..4).map(|i| p[i] * m[i][j]).sum())
    }

    #[test]
    fn the_target_lands_in_the_middle_and_depth_is_reversed() {
        let camera = Camera { eye: [10.0, -20.0, 5.0], target: [10.0, 0.0, 5.0], angle: 0.9, span: 20.0, near: 0.1, far: 100.0 };
        let vp = multiply(&view(&camera), &projection(camera.angle, 1.5));
        let clip = |p: [f32; 3]| row_times([p[0] - camera.eye[0], p[1] - camera.eye[1], p[2] - camera.eye[2], 1.0], &vp);
        let middle = clip(camera.target);
        assert!(middle[0].abs() < 1e-5 && middle[1].abs() < 1e-5);
        // Near the near plane depth is 1, far away it falls toward 0.
        let near = clip([10.0, -20.0 + NEAR, 5.0]);
        assert!((near[2] / near[3] - 1.0).abs() < 1e-3);
        let far = clip([10.0, 2000.0, 5.0]);
        assert!(far[2] / far[3] < 1e-3);
        // Up in the world is up on the screen.
        assert!(clip([10.0, 0.0, 6.0])[1] > 0.0);
        assert!(clip([11.0, 0.0, 5.0])[0] > 0.0);
    }

    #[test]
    fn a_placement_is_moved_relative_to_the_eye() {
        let matrix = [[0.0, -1.0, 0.0, 100.0], [1.0, 0.0, 0.0, 200.0], [0.0, 0.0, 1.0, 5.0]];
        let bytes = transforms(&matrix, [90.0, 190.0, 0.0], 7, 519.0, [0; 4]);
        let m: Vec<f32> = bytes[..64].chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let m: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| m[4 * i + j]));
        // The model's x axis turned to the world's y, placed 10, 10, 5 from the eye.
        assert_eq!(row_times([1.0, 0.0, 0.0, 1.0], &m), [10.0, 11.0, 5.0, 1.0]);
        assert_eq!(&bytes[..64], &bytes[64..128]);
        // The palette row follows, as a float.
        assert_eq!(f32::from_le_bytes(bytes[TINT_RECORD..TINT_RECORD + 4].try_into().unwrap()), 7.0);
        assert_eq!(f32::from_le_bytes(bytes[TINT_RECORD + 4..TINT_RECORD + 8].try_into().unwrap()), 519.0);
        // The batch record: the columns, each with its axis's position, then the tint.
        let record = &bytes[PLACEMENT_RECORD..PLACEMENT_RECORD + PLACEMENT_BYTES];
        let word = |k: usize| u32::from_le_bytes(record[4 * k..4 * k + 4].try_into().unwrap());
        let floats = |k: usize| f32::from_bits(word(k));
        assert_eq!([floats(0), floats(1), floats(2), floats(3)], [0.0, 1.0, 0.0, 100.0]);
        assert_eq!([floats(4), floats(5), floats(6), floats(7)], [-1.0, 0.0, 0.0, 200.0]);
        assert_eq!(floats(11), 5.0);
        assert_eq!(word(13), 7 << 24);
    }

    #[test]
    fn a_tint_colour_is_its_share_over_127() {
        assert_eq!(tint_word(0, [0x44, 0x5b, 0x16, 255]), 0xff16_5b44);
        assert_eq!(tint_word(0, [1, 2, 3, 0]), NO_TINT);
        assert_eq!(tint_word(0, [1, 2, 3, 128]) >> 24, 0x80 | 64);
    }

    #[test]
    fn a_batched_program_finds_the_eye_from_its_cell() {
        let camera = Camera { eye: [1846.5, -330.25, 12.0], target: [0.0, 0.0, 0.0], angle: 0.9, span: 20.0, near: 0.1, far: 100.0 };
        let bytes = buffer(&camera, 1.5);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let cell = word(0xdc);
        let (cell_x, cell_y) = (f32::from(cell as u16 as i16), f32::from((cell >> 16) as u16 as i16));
        // A placement's world position less the eye, as the program forms it.
        let relative = |p: f32, at: usize, cell: f32| (p - f32::from_bits(word(at))) - 32.0 * cell;
        assert_eq!(relative(1850.5, 0xd0, cell_x), 4.0);
        assert_eq!(relative(-320.25, 0xd4, cell_y), 10.0);
        assert_eq!(17.0 - f32::from_bits(word(0xd8)), 5.0);
    }

    #[test]
    fn a_clip_matrix_becomes_the_same_projection_relative_to_the_eye() {
        // A clip matrix of world points (column vectors): the WGSL view's.
        let camera = Camera { eye: [10.0, -20.0, 5.0], target: [10.0, 0.0, 5.0], angle: 0.9, span: 20.0, near: 0.1, far: 100.0 };
        let clip = camera.clip_matrix(1.5);
        let bytes = buffer_from_clip(&clip, camera.eye, camera.axes());
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let vp: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| float(0x160 + 4 * (4 * i + j))));
        let world = [13.0, 4.0, 7.0];
        let expected: [f32; 4] = std::array::from_fn(|r| (0..3).map(|c| clip[r][c] * world[c]).sum::<f32>() + clip[r][3]);
        let got = row_times([world[0] - camera.eye[0], world[1] - camera.eye[1], world[2] - camera.eye[2], 1.0], &vp);
        for k in 0..4 {
            assert!((expected[k] - got[k]).abs() < 1e-3, "{expected:?} {got:?}");
        }
        // V times P is the product written.
        let v: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| float(4 * (4 * i + j))));
        let p: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| float(0x40 + 4 * (4 * i + j))));
        let product = multiply(&v, &p);
        for i in 0..4 {
            for j in 0..4 {
                assert!((product[i][j] - vp[i][j]).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn the_buffer_holds_the_eye_and_the_product() {
        let camera = Camera { eye: [1.0, 2.0, 3.0], target: [1.0, 3.0, 3.0], angle: 0.9, span: 1.0, near: 0.1, far: 10.0 };
        let bytes = buffer(&camera, 1.0);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0xc0), float(0xc4), float(0xc8), float(0xcc)), (-1.0, -2.0, -3.0, 1.0));
        assert_eq!(&bytes[0x160..0x1a0], &bytes[0x1a0..0x1e0]);
    }
}
