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
/// [`TINT_RECORD`] its palette record, in a slot aligned for a dynamic
/// offset.
pub const TRANSFORM_SLOT: usize = 256;
/// Where in a draw's slot its palette record starts (`t69`, 8 bytes:
/// word 0 the row of the tint palettes as a float, a negative row taking
/// the material's own, `b4[0]`; read off `MS_VS_TransformD`). Bound at
/// this offset, which must meet the device's storage offset alignment.
pub const TINT_RECORD: usize = 128;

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
    for (k, value) in [-camera.eye[0], -camera.eye[1], -camera.eye[2], 1.0].iter().enumerate() {
        bytes[0xc0 + 4 * k..0xc0 + 4 * k + 4].copy_from_slice(&value.to_le_bytes());
    }
    // 0xd0: sixteen bytes whose purpose is not settled; zeros.
    put(&mut bytes, 0x0e0, &v);
    put(&mut bytes, 0x120, &p);
    put(&mut bytes, 0x160, &vp);
    put(&mut bytes, 0x1a0, &vp);
    bytes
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
    for (k, value) in [-eye[0], -eye[1], -eye[2], 1.0].iter().enumerate() {
        bytes[0xc0 + 4 * k..0xc0 + 4 * k + 4].copy_from_slice(&value.to_le_bytes());
    }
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
/// bridge's room, `room.rs`).
pub fn transforms(matrix: &[[f32; 4]; 3], eye: [f32; 3], tint_row: u8, packed_room: f32) -> Vec<u8> {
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
    bytes
}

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
        let bytes = transforms(&matrix, [90.0, 190.0, 0.0], 7, 519.0);
        let m: Vec<f32> = bytes[..64].chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let m: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| m[4 * i + j]));
        // The model's x axis turned to the world's y, placed 10, 10, 5 from the eye.
        assert_eq!(row_times([1.0, 0.0, 0.0, 1.0], &m), [10.0, 11.0, 5.0, 1.0]);
        assert_eq!(&bytes[..64], &bytes[64..128]);
        // The palette row follows, as a float.
        assert_eq!(f32::from_le_bytes(bytes[TINT_RECORD..TINT_RECORD + 4].try_into().unwrap()), 7.0);
        assert_eq!(f32::from_le_bytes(bytes[TINT_RECORD + 4..TINT_RECORD + 8].try_into().unwrap()), 519.0);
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
