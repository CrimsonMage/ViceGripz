//! Meshes to a picture without a GPU: triangles with a depth buffer,
//! lit by their normals, coloured by a texture where there is one. What
//! the command line draws with, and what the window's drawing on the GPU
//! is checked against.

use crate::mesh::Mesh;
use crate::pixels::Image;

/// Where the picture is taken from. The world's z axis is up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub eye: [f32; 3],
    pub target: [f32; 3],
    /// The angle of view from top to bottom, in radians; 0 for a view
    /// without perspective, `span` world units from top to bottom.
    pub angle: f32,
    pub span: f32,
    /// Nearer and farther than this is not drawn.
    pub near: f32,
    pub far: f32,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt().max(1e-20);
    [v[0] / length, v[1] / length, v[2] / length]
}

impl Camera {
    /// Looking at `target` from `distance` away: turned `turn` radians
    /// about the up axis (0 looks north, along +y) and `tilt` radians
    /// down from level.
    pub fn orbit(target: [f32; 3], distance: f32, turn: f32, tilt: f32) -> Camera {
        let (sin_turn, cos_turn) = turn.sin_cos();
        let (sin_tilt, cos_tilt) = tilt.sin_cos();
        let back = [-sin_turn * cos_tilt, -cos_turn * cos_tilt, sin_tilt];
        Camera {
            eye: std::array::from_fn(|i| target[i] + back[i] * distance),
            target,
            angle: 0.9,
            span: distance,
            near: (distance * 0.002).max(0.05),
            far: distance * 20.0,
        }
    }

    /// Straight down on `target`, `span` world units from top to bottom,
    /// north up, without perspective.
    pub fn above(target: [f32; 3], span: f32) -> Camera {
        Camera {
            eye: [target[0], target[1], target[2] + 10_000.0],
            target,
            angle: 0.0,
            span,
            near: 1.0,
            far: 30_000.0,
        }
    }

    /// The camera's right, up and forward axes.
    pub fn axes(&self) -> [[f32; 3]; 3] {
        let forward = unit(sub(self.target, self.eye));
        // Looking straight down, north is up in the picture.
        let up_hint = if forward[2].abs() > 0.999 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let right = unit(cross(forward, up_hint));
        [right, cross(right, forward), forward]
    }

    /// A world point as (x, y, depth): x and y in -1..1 of the picture
    /// (y up, x scaled by `aspect`, the picture's width over its
    /// height), depth the distance along the view. `None` behind the
    /// near plane.
    pub fn project(&self, p: [f32; 3], aspect: f32) -> Option<[f32; 3]> {
        let [right, up, forward] = self.axes();
        let v = sub(p, self.eye);
        let depth = dot(v, forward);
        if depth < self.near {
            return None;
        }
        let scale = if self.angle > 0.0 {
            1.0 / ((self.angle * 0.5).tan() * depth)
        } else {
            2.0 / self.span
        };
        Some([dot(v, right) * scale / aspect, dot(v, up) * scale, depth])
    }

    /// The matrix that takes a world point to clip space (column vectors,
    /// rows first), depth 0 at the near plane and 1 at the far: what the
    /// GPU's vertex shader multiplies by.
    pub fn clip_matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let [right, up, forward] = self.axes();
        let view = |axis: [f32; 3]| [axis[0], axis[1], axis[2], -dot(axis, self.eye)];
        let (x, y, z) = (view(right), view(up), view(forward));
        let scaled = |row: [f32; 4], s: f32| row.map(|v| v * s);
        let (near, far) = (self.near, self.far);
        if self.angle > 0.0 {
            let f = 1.0 / (self.angle * 0.5).tan();
            // Depth far * (z - near) / (far - near) over w = z.
            let (a, b) = (far / (far - near), -far * near / (far - near));
            [
                scaled(x, f / aspect),
                scaled(y, f),
                [z[0] * a, z[1] * a, z[2] * a, z[3] * a + b],
                z,
            ]
        } else {
            let s = 2.0 / self.span;
            let d = 1.0 / (far - near);
            [
                scaled(x, s / aspect),
                scaled(y, s),
                [z[0] * d, z[1] * d, z[2] * d, (z[3] - near) * d],
                [0.0, 0.0, 0.0, 1.0],
            ]
        }
    }
}

/// How a mesh is drawn.
#[derive(Clone, Copy)]
pub struct Surface<'a> {
    /// Its colour texture; without one the surface is `tint`.
    pub texture: Option<&'a Image>,
    pub tint: [u8; 3],
    /// Draw only the edges of the triangles.
    pub wire: bool,
}

impl Surface<'_> {
    pub const GREY: Surface<'static> = Surface {
        texture: None,
        tint: [200, 200, 200],
        wire: false,
    };
}

/// The direction the light comes from (toward it), and how much light
/// there is without it.
pub const SUN: [f32; 3] = [0.35, -0.45, 0.82];
pub const AMBIENT: f32 = 0.38;

/// How lit a surface with the unit normal `n` is: 0..1.
pub fn lit(n: [f32; 3]) -> f32 {
    let direct = dot(n, unit(SUN));
    // The side away from the sun is not black: a weak light from below.
    AMBIENT + (1.0 - AMBIENT) * direct.max(0.0) + 0.12 * (-direct).max(0.0)
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    rgba: Vec<u8>,
    depth: Vec<f32>,
    /// Triangles given, and those that touched a pixel.
    pub triangles: u64,
    pub drawn: u64,
    /// Nothing above this height of the world is drawn: a cut through
    /// buildings that shows their insides.
    pub cut: Option<f32>,
}

/// The colour a canvas starts with: the sky.
pub const SKY: [u8; 3] = [150, 176, 204];

struct Corner {
    /// Picture coordinates and depth.
    p: [f32; 3],
    light: f32,
    uv: [f32; 2],
    /// The height in the world.
    height: f32,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Canvas {
        let pixels = (width * height) as usize;
        Canvas {
            width,
            height,
            rgba: [SKY[0], SKY[1], SKY[2], 255].repeat(pixels),
            depth: vec![f32::MAX; pixels],
            triangles: 0,
            drawn: 0,
            cut: None,
        }
    }

    pub fn into_image(self) -> Image {
        Image {
            width: self.width,
            height: self.height,
            rgba: self.rgba,
        }
    }

    /// Draws `mesh` placed by `matrix` (three rows of four: a point of
    /// the mesh to the world).
    pub fn draw(
        &mut self,
        camera: &Camera,
        mesh: &Mesh,
        matrix: &[[f32; 4]; 3],
        surface: &Surface,
    ) {
        let aspect = self.width as f32 / self.height as f32;
        let (w, h) = (self.width as f32, self.height as f32);
        let place = |p: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|r| {
                matrix[r][0] * p[0] + matrix[r][1] * p[1] + matrix[r][2] * p[2] + matrix[r][3]
            })
        };
        let turn = |n: [f32; 3]| -> [f32; 3] {
            unit(std::array::from_fn(|r| {
                matrix[r][0] * n[0] + matrix[r][1] * n[1] + matrix[r][2] * n[2]
            }))
        };
        let corners: Vec<Option<Corner>> = mesh
            .points
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let world = place(p);
                let seen = camera.project(world, aspect)?;
                Some(Corner {
                    height: world[2],
                    p: [(seen[0] * 0.5 + 0.5) * w, (0.5 - seen[1] * 0.5) * h, seen[2]],
                    light: lit(turn(mesh.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]))),
                    uv: mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
                })
            })
            .collect();
        let perspective = camera.angle > 0.0;
        for t in &mesh.triangles {
            self.triangles += 1;
            let corner = |i: usize| corners.get(t[i] as usize).and_then(Option::as_ref);
            // A triangle that reaches behind the near plane is left out.
            let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else {
                continue;
            };
            if surface.wire {
                for (from, to) in [(a, b), (b, c), (c, a)] {
                    self.line(from.p, to.p, surface.tint);
                }
                self.drawn += 1;
            } else if self.fill([a, b, c], surface, perspective) {
                self.drawn += 1;
            }
        }
    }

    fn line(&mut self, a: [f32; 3], b: [f32; 3], colour: [u8; 3]) {
        let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil().max(1.0);
        if steps > 4.0 * (self.width + self.height) as f32 {
            return;
        }
        for i in 0..=steps as u32 {
            let f = i as f32 / steps;
            let (x, y) = (a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
            if x < 0.0 || y < 0.0 || x >= self.width as f32 || y >= self.height as f32 {
                continue;
            }
            let at = y as usize * self.width as usize + x as usize;
            let z = a[2] + (b[2] - a[2]) * f - 0.02;
            if z < self.depth[at] {
                self.depth[at] = z;
                self.rgba[at * 4..at * 4 + 3].copy_from_slice(&colour);
            }
        }
    }

    fn fill(&mut self, c: [&Corner; 3], surface: &Surface, perspective: bool) -> bool {
        let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
            (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
        };
        let area = edge(c[0].p, c[1].p, c[2].p[0], c[2].p[1]);
        if area.abs() < 1e-9 || !area.is_finite() {
            return false;
        }
        let span = |axis: usize, size: u32| {
            let low = c.iter().map(|q| q.p[axis]).fold(f32::MAX, f32::min);
            let high = c.iter().map(|q| q.p[axis]).fold(f32::MIN, f32::max);
            (low.floor().max(0.0) as usize, high.ceil().min(size as f32 - 1.0) as isize)
        };
        let ((x0, x1), (y0, y1)) = (span(0, self.width), span(1, self.height));
        // Under perspective what is linear across the picture is the
        // value over its depth.
        let over = |q: &Corner| if perspective { 1.0 / q.p[2] } else { 1.0 };
        let inverse = [over(c[0]), over(c[1]), over(c[2])];
        let mut any = false;
        for y in y0 as isize..=y1 {
            for x in x0 as isize..=x1 {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let w = [
                    edge(c[1].p, c[2].p, fx, fy) / area,
                    edge(c[2].p, c[0].p, fx, fy) / area,
                    edge(c[0].p, c[1].p, fx, fy) / area,
                ];
                if w.iter().any(|&w| w < 0.0) {
                    continue;
                }
                let k: [f32; 3] = std::array::from_fn(|i| w[i] * inverse[i]);
                let sum = k[0] + k[1] + k[2];
                let mix = |f: &dyn Fn(&Corner) -> f32| {
                    (k[0] * f(c[0]) + k[1] * f(c[1]) + k[2] * f(c[2])) / sum
                };
                let z = mix(&|q| q.p[2]);
                let at = y as usize * self.width as usize + x as usize;
                if z >= self.depth[at] || self.cut.is_some_and(|cut| mix(&|q| q.height) > cut) {
                    continue;
                }
                let colour = match surface.texture {
                    Some(texture) => {
                        let texel = sample(texture, mix(&|q| q.uv[0]), mix(&|q| q.uv[1]));
                        // A texel that is nearly clear is a hole (leaves,
                        // fences).
                        if texel[3] < 48 {
                            continue;
                        }
                        [texel[0], texel[1], texel[2]]
                    }
                    None => surface.tint,
                };
                let light = mix(&|q| q.light);
                self.depth[at] = z;
                for (to, from) in self.rgba[at * 4..at * 4 + 3].iter_mut().zip(colour) {
                    *to = (f32::from(from) * light).min(255.0) as u8;
                }
                any = true;
            }
        }
        any
    }
}

/// The texel at (u, v), the texture repeating.
fn sample(texture: &Image, u: f32, v: f32) -> [u8; 4] {
    if texture.width == 0 || texture.height == 0 || !u.is_finite() || !v.is_finite() {
        return [255, 0, 255, 255];
    }
    let wrap = |t: f32, size: u32| ((t - t.floor()) * size as f32) as u32 % size;
    let at = ((wrap(v, texture.height) * texture.width + wrap(u, texture.width)) * 4) as usize;
    std::array::from_fn(|i| texture.rgba[at + i])
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    fn square(z: f32) -> Mesh {
        let mut mesh = Mesh::plain(
            vec![[-1.0, -1.0, z], [1.0, -1.0, z], [-1.0, 1.0, z], [1.0, 1.0, z]],
            vec![[0, 1, 2], [2, 1, 3]],
        );
        mesh.uvs = vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]];
        mesh
    }

    fn pixel(image: &Image, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * image.width + x) * 4) as usize;
        [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]]
    }

    #[test]
    fn a_square_seen_from_above_fills_the_middle_and_takes_its_texture() {
        // Red at the left (west), blue at the right; north up.
        let texture = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
        };
        let camera = Camera::above([0.0, 0.0, 0.0], 4.0);
        let mut canvas = Canvas::new(64, 64);
        let surface = Surface {
            texture: Some(&texture),
            tint: [0; 3],
            wire: false,
        };
        canvas.draw(&camera, &square(0.0), &IDENTITY, &surface);
        assert_eq!((canvas.triangles, canvas.drawn), (2, 2));
        let image = canvas.into_image();
        let (west, east) = (pixel(&image, 20, 32), pixel(&image, 44, 32));
        assert!(west[0] > 150 && west[2] == 0, "{west:?}");
        assert!(east[2] > 150 && east[0] == 0, "{east:?}");
        assert_eq!(pixel(&image, 2, 2), SKY);
        // The square spans half the picture: 2 of 4 units.
        assert_eq!(pixel(&image, 14, 32), SKY);
        assert_ne!(pixel(&image, 18, 32), SKY);
    }

    #[test]
    fn the_nearer_surface_hides_the_farther_and_a_clear_texel_is_a_hole() {
        let camera = Camera::orbit([0.0, 0.0, 0.0], 6.0, 0.0, 1.2);
        let mut canvas = Canvas::new(48, 48);
        let low = Surface {
            tint: [0, 200, 0],
            ..Surface::GREY
        };
        let high = Surface {
            tint: [200, 0, 0],
            ..Surface::GREY
        };
        // Whatever the order, the upper square is seen.
        canvas.draw(&camera, &square(1.0), &IDENTITY, &high);
        canvas.draw(&camera, &square(0.0), &IDENTITY, &low);
        let image = canvas.into_image();
        let middle = pixel(&image, 24, 22);
        assert!(middle[0] > 100 && middle[1] == 0, "{middle:?}");

        let clear = Image {
            width: 1,
            height: 1,
            rgba: vec![9, 9, 9, 0],
        };
        let mut canvas = Canvas::new(16, 16);
        let holes = Surface {
            texture: Some(&clear),
            ..Surface::GREY
        };
        canvas.draw(&Camera::above([0.0; 3], 4.0), &square(0.0), &IDENTITY, &holes);
        assert_eq!(canvas.drawn, 0);
        // Moved by its matrix out of view.
        let mut far = IDENTITY;
        far[0][3] = 100.0;
        canvas.draw(&Camera::above([0.0; 3], 4.0), &square(0.0), &far, &Surface::GREY);
        assert_eq!(canvas.drawn, 0);
        // Edges only.
        let wire = Surface {
            wire: true,
            ..Surface::GREY
        };
        canvas.draw(&Camera::above([0.0; 3], 4.0), &square(0.0), &IDENTITY, &wire);
        let image = canvas.into_image();
        assert_eq!(pixel(&image, 9, 6), SKY);
        assert_ne!(pixel(&image, 4, 8), SKY);
    }

    #[test]
    fn the_matrix_for_the_gpu_agrees_with_the_projection() {
        for camera in [
            Camera::orbit([10.0, -4.0, 2.0], 30.0, 0.7, 0.5),
            Camera::above([3.0, 3.0, 0.0], 50.0),
        ] {
            let m = camera.clip_matrix(1.5);
            for p in [[9.0, -3.0, 2.5], [14.0, 2.0, 0.0], [3.0, 5.0, 1.0]] {
                let clip: [f32; 4] =
                    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]);
                let seen = camera.project(p, 1.5).unwrap();
                assert!((clip[0] / clip[3] - seen[0]).abs() < 1e-4);
                assert!((clip[1] / clip[3] - seen[1]).abs() < 1e-4);
                let depth = clip[2] / clip[3];
                assert!((0.0..1.0).contains(&depth), "{depth}");
            }
        }
    }

    #[test]
    fn light_is_brightest_toward_the_sun() {
        let toward = lit(unit(SUN));
        let away = lit(unit([-SUN[0], -SUN[1], -SUN[2]]));
        assert!((toward - 1.0).abs() < 1e-5 && away > AMBIENT && away < 0.6);
    }
}
