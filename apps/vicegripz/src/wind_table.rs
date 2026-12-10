//! The title's wind (the evaluator's feed 54): one table a frame that
//! every consumer reads the same way (trees, grass, props, particles,
//! the water), and the one function of it, the wind at a point.
//!
//! The title's CPU writes a 680-byte table per frame (READ); what is
//! ported of it here is the global wind (item 1a): the direction, the
//! speed near the ground and aloft with the height ramp between them, the
//! overall scale, two scrolling noise layers and the gust fronts (60-byte
//! records), with the clock. Its 3D volumes (a simulated field about the
//! camera) are not: with none, the volume's fade is 0 and the wind at a
//! point is the global wind plus the gusts (item 1c, steps 3, 5 and 7):
//!
//! ```text
//! G(P) = DIR * mix(LOW, HIGH, sat(ramp * P.z))
//! W(P) = G(P) + gust fronts
//! E(P) = WIND_SCALE * W(P)                      what moves things
//! ```
//!
//! [`fill`] makes the table from the weather (`vg_content::timecycle::
//! WeatherWind`) and the clock, [`WindTable::at`] is the function, and
//! [`WindTable::floats`] lays it out as the programs take it (`WindBlock`
//! of `gui/gpu/wind.wgsl`, whose `wind_at` is the same function). The
//! title's gust shape and its two noise layers are textures of its own
//! (feed 54: slots 181, 153 and 183) not found in the dump; value noise
//! stands in for them (inferred), the same here and on the GPU.

use vg_content::timecycle::WeatherWind;

/// `WIND_SCALE`, the table's T[280]: the multiplier on everything the
/// wind moves (READ in the programs, 0.792 MEASURED; the title's source
/// of it is not traced).
pub const WIND_SCALE: f32 = 0.792_172;
/// The noise layers' frequency (T[192], T[208]: one tile is 4 km, READ).
const NOISE_FREQUENCY: f32 = 0.000_25;
/// How far the first noise layer jitters a gust front (T[196], metres,
/// READ).
const NOISE_DISPLACEMENT: f32 = 30.0;
/// A gust record's texture scale (+52: one over 800 m, READ).
const FRONT_SCALE: f32 = 1.0 / 800.0;
/// Gust fronts in the table (T[284]: 2 MEASURED).
pub const FRONTS: usize = 2;
/// How fast the noise layers scroll along the wind per metre a second
/// of the low and of the high speed (inferred from the one frame
/// measured: 1.38 m/s at a low of 5.55, about 27 m/s at a high of 23.29).
const NOISE1_PER_LOW: f32 = 1.38 / 5.55;
const NOISE2_PER_HIGH: f32 = 27.0 / 23.29;
/// The period the speeds drift over within their ranges (seconds;
/// inferred: the title picks them within the module's range and lets
/// them drift, how is not traced).
const DRIFT_PERIOD: f32 = 97.0;
/// How far a gust front heads off the wind's direction at most (radians;
/// inferred: the two measured both head roughly along it).
const FRONT_SPREAD: f32 = 0.35;
/// The grid a front's path is laid on about the camera (metres;
/// inferred), and how far from its cell's middle it may pass.
const FRONT_CELL: f32 = 1000.0;
const FRONT_OFFSET: f32 = 400.0;
/// Floats of the programs' block (`WindBlock`): 5 vectors, then 4 per
/// gust front.
pub const WIND_FLOATS: usize = 4 * (5 + 4 * FRONTS);

/// A gust front: a moving record that adds the gusts where its shape
/// says (the title's 60-byte record at slot 32, READ: +0 position, +12
/// unit direction, +24 velocity, +36 perpendicular, +48 speed, +52
/// texture scale, +56 intensity).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GustFront {
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub velocity: [f32; 3],
    pub perpendicular: [f32; 3],
    pub speed: f32,
    pub scale: f32,
    /// Fades in and out over the gust's life (0 to 1).
    pub intensity: f32,
}

/// The sea the weather raises (the timecycle's, feed 53 section 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SeaState {
    pub beaufort: f32,
    /// As the files give it (2 to 800).
    pub fetch: f32,
    /// The tide's offset (metres).
    pub tide: f32,
}

/// One frame's wind table (feed 54 item 1a).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WindTable {
    /// Whether anything moves (off: every consumer stands as modelled).
    pub on: bool,
    /// The unit direction the wind blows toward (T[160..168]).
    pub direction: [f32; 3],
    /// The speed near the ground and aloft, metres a second (T[176],
    /// T[180]), and the ramp between them per metre of height (T[172]).
    pub low: f32,
    pub high: f32,
    pub ramp: f32,
    /// `WIND_SCALE` (T[280]).
    pub scale: f32,
    /// The noise layers' scroll offsets (T[184..188], T[200..204]),
    /// their frequency and the first's displacement of a front (T[196]).
    pub noise1_offset: [f32; 2],
    pub noise2_offset: [f32; 2],
    pub noise_frequency: f32,
    pub displacement: f32,
    /// The gusts' strength by channel (T[212..220]).
    pub gust_channels: [f32; 3],
    pub fronts: [GustFront; FRONTS],
    /// The clock (seconds).
    pub clock: f32,
    /// The sea, for the water.
    pub sea: SeaState,
}

/// A hash of a word (PCG's output step), the same as `wind_hash` of
/// `wind.wgsl`.
pub fn hash(x: u32) -> u32 {
    let state = x.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

/// A number from 0 to 1 for lattice cell `cell` of a tile `cells` wide
/// (it wraps, as the title's textures do) and channel `channel`.
fn lattice(cell: [i32; 2], cells: i32, channel: u32) -> f32 {
    let x = cell[0].rem_euclid(cells) as u32;
    let y = cell[1].rem_euclid(cells) as u32;
    hash(x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ channel.wrapping_mul(83_492_791)) as f32 / 4_294_967_296.0
}

/// Value noise in three channels (0 to 1) at `uv` (1 a tile) over a tile
/// `cells` wide: the stand-in for the title's noise textures (`wind_noise`
/// of `wind.wgsl`).
pub fn noise(uv: [f32; 2], cells: i32) -> [f32; 3] {
    let p = [uv[0] * cells as f32, uv[1] * cells as f32];
    let base = [p[0].floor(), p[1].floor()];
    let f = [p[0] - base[0], p[1] - base[1]];
    let s = f.map(|t| t * t * (3.0 - 2.0 * t));
    let cell = [base[0] as i32, base[1] as i32];
    std::array::from_fn(|channel| {
        let at = |dx: i32, dy: i32| lattice([cell[0] + dx, cell[1] + dy], cells, channel as u32);
        let bottom = at(0, 0) + (at(1, 0) - at(0, 0)) * s[0];
        let top = at(0, 1) + (at(1, 1) - at(0, 1)) * s[0];
        bottom + (top - bottom) * s[1]
    })
}

/// Cells across the stand-ins' tiles: the first noise layer (the
/// title's 128 by 128 texture), the second (64 by 64) and the gust shape
/// (its 512 by 512 texture over 800 m, here 8 cells: patches about 100 m
/// across; inferred).
const NOISE1_CELLS: i32 = 128;
const NOISE2_CELLS: i32 = 64;
const SHAPE_CELLS: i32 = 8;

/// The gust shape at a front's coordinates `uv`: the stand-in for the
/// title's shape texture (inferred: patches that blow and patches that
/// do not).
fn gust_shape(uv: [f32; 2]) -> f32 {
    let n = noise(uv, SHAPE_CELLS)[0];
    let t = ((n - 0.35) / 0.45).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl WindTable {
    /// A steady wind of `velocity` everywhere (no ramp, no gusts, a scale
    /// of 1): for the command line's simulation and tests.
    pub fn steady(velocity: [f32; 3]) -> WindTable {
        let speed = dot3(velocity, velocity).sqrt();
        let direction = if speed > 0.0 { velocity.map(|v| v / speed) } else { [1.0, 0.0, 0.0] };
        WindTable { on: true, direction, low: speed, high: speed, scale: 1.0,..WindTable::default() }
    }

    /// The global wind at `p` (feed 54 item 1c step 3): along the
    /// direction, from the low speed at height 0 to the high at
    /// 1 / ramp metres.
    pub fn global_at(&self, p: [f32; 3]) -> [f32; 3] {
        let speed = self.low + (self.high - self.low) * (self.ramp * p[2]).clamp(0.0, 1.0);
        self.direction.map(|d| d * speed)
    }

    /// What the gust fronts add at `p` (item 1c step 5): each front's
    /// shape about it (its place jittered by the first noise layer)
    /// times its intensity, the second noise layer by channel and the
    /// first's direction; the largest of the fronts by channel, summed,
    /// times the fastest front's velocity.
    pub fn gusts_at(&self, p: [f32; 3]) -> [f32; 3] {
        let n1 = noise([(p[0] - self.noise1_offset[0]) * self.noise_frequency, (p[1] - self.noise1_offset[1]) * self.noise_frequency], NOISE1_CELLS);
        let n2 = noise([(p[0] - self.noise2_offset[0]) * self.noise_frequency, (p[1] - self.noise2_offset[1]) * self.noise_frequency], NOISE2_CELLS);
        let length = dot3(n1, n1).sqrt().max(1e-6);
        let mut most = [0.0f32; 3];
        let mut fastest = [0.0f32; 3];
        let mut fastest_speed = -1.0f32;
        for front in &self.fronts {
            let mut d = [p[0] - front.position[0], p[1] - front.position[1], p[2] - front.position[2]];
            d[0] += self.displacement * (n1[0] * 2.0 - 1.0);
            d[1] += self.displacement * (n1[1] * 2.0 - 1.0);
            let uv = [dot3(front.perpendicular, d) * front.scale, -dot3(front.direction, d) * front.scale];
            let shape = gust_shape(uv);
            for k in 0..3 {
                let c = front.intensity * self.gust_channels[k] * n2[k] * shape * n1[k] / length;
                most[k] = most[k].max(c);
            }
            let speed = dot3(front.velocity, front.velocity);
            if speed > fastest_speed {
                fastest_speed = speed;
                fastest = front.velocity;
            }
        }
        let sum = most[0] + most[1] + most[2];
        fastest.map(|v| v * sum)
    }

    /// The wind that moves things at `p` (item 1c step 7): `WIND_SCALE`
    /// times the global wind and the gusts; nothing while off.
    pub fn at(&self, p: [f32; 3]) -> [f32; 3] {
        if !self.on {
            return [0.0; 3];
        }
        let g = self.global_at(p);
        let gusts = self.gusts_at(p);
        std::array::from_fn(|k| self.scale * (g[k] + gusts[k]))
    }

    /// The table as the programs take it (`WindBlock` of `wind.wgsl`):
    /// the direction and whether on; the speeds, the ramp and the scale;
    /// each noise layer's offset, the frequency, then the displacement
    /// and the clock; the channels and the fronts' count; per front its
    /// position and speed, direction and scale, velocity and intensity,
    /// perpendicular.
    pub fn floats(&self) -> [f32; WIND_FLOATS] {
        let mut out = Vec::with_capacity(WIND_FLOATS);
        let [x, y, z] = self.direction;
        out.extend([x, y, z, f32::from(u8::from(self.on))]);
        out.extend([self.low, self.high, self.ramp, self.scale]);
        out.extend([self.noise1_offset[0], self.noise1_offset[1], self.noise_frequency, self.displacement]);
        out.extend([self.noise2_offset[0], self.noise2_offset[1], self.noise_frequency, self.clock]);
        out.extend([self.gust_channels[0], self.gust_channels[1], self.gust_channels[2], FRONTS as f32]);
        for f in &self.fronts {
            out.extend(f.position.iter().copied().chain([f.speed]));
            out.extend(f.direction.iter().copied().chain([f.scale]));
            out.extend(f.velocity.iter().copied().chain([f.intensity]));
            out.extend(f.perpendicular.iter().copied().chain([0.0]));
        }
        out.try_into().unwrap_or([0.0; WIND_FLOATS])
    }
}

/// A number from 0 to 1 for a front's span and what it is for.
fn front_random(front: usize, span: i64, what: u32) -> f32 {
    let seed = hash((front as u32).wrapping_mul(0x9e37_79b9) ^ (span as u32).wrapping_mul(0x85eb_ca6b) ^ what.wrapping_mul(0xc2b2_ae35));
    hash(seed) as f32 / 4_294_967_296.0
}

fn lerp(range: [f32; 2], t: f32) -> f32 {
    range[0] + (range[1] - range[0]) * t
}

/// How strong a gust is `share` of the way through its life: rising
/// over the share `fade_in`, falling after the share `fade_out` (the
/// weather's fade ratios, READ; the envelope's shape inferred).
fn gust_envelope(share: f32, fade_in: f32, fade_out: f32) -> f32 {
    if !(0.0..=1.0).contains(&share) {
        return 0.0;
    }
    if share < fade_in {
        return share / fade_in.max(1e-3);
    }
    if share > fade_out {
        return (1.0 - share) / (1.0 - fade_out).max(1e-3);
    }
    1.0
}

/// Gust front `index` at the clock (inferred: the title spawns them at
/// random by the weather's gust chance, speeds, durations and fade
/// ratios on its CPU, which is not traced). The clock is cut into spans
/// of the longest gust over its chance; in each, the front lives a
/// random duration from the span's start, at a random speed, heading off
/// the wind by a little, passing a random point near the camera's cell
/// (`around`) half-way through its life.
fn gust_front(weather: &WeatherWind, direction: [f32; 2], (clock, around): (f32, [f32; 3]), index: usize) -> GustFront {
    let span_length = (weather.gust_duration[1] / weather.gust_chance.max(0.1)).max(1.0);
    let shifted = clock + index as f32 * span_length * 0.5;
    let span = (shifted / span_length).floor();
    let age = shifted - span * span_length;
    let span = span as i64;
    let random = |what: u32| front_random(index, span, what);
    let life = lerp(weather.gust_duration, random(0)).max(0.1);
    let speed = lerp(weather.gust_speed, random(1));
    let turn = (random(2) - 0.5) * 2.0 * FRONT_SPREAD;
    let (sin, cos) = turn.sin_cos();
    let dir = [direction[0] * cos - direction[1] * sin, direction[0] * sin + direction[1] * cos, 0.0];
    let cell = [(around[0] / FRONT_CELL).round() * FRONT_CELL, (around[1] / FRONT_CELL).round() * FRONT_CELL];
    let through = [cell[0] + (random(3) - 0.5) * 2.0 * FRONT_OFFSET, cell[1] + (random(4) - 0.5) * 2.0 * FRONT_OFFSET];
    let travelled = speed * (age - 0.5 * life);
    let fade_in = lerp(weather.gust_fade_in, random(5));
    let fade_out = lerp(weather.gust_fade_out, random(6));
    GustFront {
        position: [through[0] + dir[0] * travelled, through[1] + dir[1] * travelled, 0.0],
        direction: dir,
        velocity: dir.map(|d| d * speed),
        perpendicular: [-dir[1], dir[0], 0.0],
        speed,
        scale: FRONT_SCALE,
        intensity: gust_envelope(age / life, fade_in, fade_out),
    }
}

/// The table at `clock` seconds for `weather`, with the camera at
/// `around` (the CPU's per-frame fill, feed 54 item 4 (i)): the speeds
/// drifting within their ranges, the noise layers scrolled along the
/// wind, the gust fronts.
pub fn fill(weather: &WeatherWind, clock: f32, around: [f32; 3]) -> WindTable {
    let [x, y] = weather.toward;
    let length = (x * x + y * y).sqrt().max(1e-6);
    let toward = [x / length, y / length];
    let drift = 0.5 + 0.5 * (std::f32::consts::TAU * clock / DRIFT_PERIOD).sin();
    let low = lerp(weather.low, drift);
    let high = lerp(weather.high, drift);
    let scroll = |rate: f32| [toward[0] * rate * clock, toward[1] * rate * clock];
    WindTable {
        on: true,
        direction: [toward[0], toward[1], 0.0],
        low,
        high,
        ramp: 1.0 / weather.falloff_height.max(1.0),
        scale: WIND_SCALE,
        noise1_offset: scroll(NOISE1_PER_LOW * low),
        noise2_offset: scroll(NOISE2_PER_HIGH * high),
        noise_frequency: NOISE_FREQUENCY,
        displacement: NOISE_DISPLACEMENT,
        gust_channels: weather.gust_channels,
        fronts: std::array::from_fn(|k| gust_front(weather, toward, (clock, around), k)),
        clock,
        sea: SeaState { beaufort: weather.beaufort, fetch: weather.fetch, tide: weather.tide },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_global_wind_ramps_from_low_to_high_with_height() {
        let table = fill(&WeatherWind { low: [4.0; 2], high: [20.0; 2], falloff_height: 500.0, toward: [0.0, 1.0], ..WeatherWind::default() }, 0.0, [0.0; 3]);
        let ground = table.global_at([0.0, 0.0, 0.0]);
        let half = table.global_at([0.0, 0.0, 250.0]);
        let above = table.global_at([0.0, 0.0, 900.0]);
        assert!((ground[1] - 4.0).abs() < 1e-5 && ground[0].abs() < 1e-6);
        assert!((half[1] - 12.0).abs() < 1e-4);
        assert!((above[1] - 20.0).abs() < 1e-4);
        assert!((table.ramp - 0.002).abs() < 1e-7);
    }

    #[test]
    fn the_wind_that_moves_things_is_scaled_and_off_is_still() {
        let mut table = fill(&WeatherWind { gust_channels: [0.0; 3], ..WeatherWind::default() }, 3.0, [0.0; 3]);
        let e = table.at([10.0, 20.0, 0.0]);
        let g = table.global_at([10.0, 20.0, 0.0]);
        for k in 0..3 {
            assert!((e[k] - WIND_SCALE * g[k]).abs() < 1e-5);
        }
        table.on = false;
        assert_eq!(table.at([0.0; 3]), [0.0; 3]);
    }

    #[test]
    fn gusts_blow_along_their_front_and_fade_out_after_their_life() {
        assert_eq!(gust_envelope(0.5, 0.1, 0.7), 1.0);
        assert!((gust_envelope(0.05, 0.1, 0.7) - 0.5).abs() < 1e-6);
        assert!((gust_envelope(0.85, 0.1, 0.7) - 0.5).abs() < 1e-5);
        assert_eq!(gust_envelope(1.2, 0.1, 0.7), 0.0);
        let weather = WeatherWind::default();
        let table = fill(&weather, 12.0, [0.0; 3]);
        for front in &table.fronts {
            assert!((0.0..=1.0).contains(&front.intensity));
            assert!(front.speed >= weather.gust_speed[0] && front.speed <= weather.gust_speed[1]);
            // Heading roughly along the wind.
            assert!(front.direction[0] * table.direction[0] + front.direction[1] * table.direction[1] > FRONT_SPREAD.cos() - 1e-4);
        }
        // At a moment a front lives, somewhere about it a gust adds.
        let live = (0..600).map(|t| fill(&weather, t as f32, [0.0; 3])).find(|t| t.fronts.iter().any(|f| f.intensity > 0.5)).expect("a front lives within ten minutes");
        let front = live.fronts.iter().find(|f| f.intensity > 0.5).unwrap();
        let near = |k: usize| [front.position[0] + (k % 20) as f32 * 40.0 - 400.0, front.position[1] + (k / 20) as f32 * 40.0 - 400.0, 0.0];
        let most = (0..400).map(|k| live.gusts_at(near(k))).map(|g| g[0].abs() + g[1].abs()).fold(0.0, f32::max);
        assert!(most > 0.0);
    }

    #[test]
    fn the_noise_tiles_and_stays_in_range() {
        for k in 0..50 {
            let uv = [k as f32 * 0.137, k as f32 * 0.071];
            let a = noise(uv, 8);
            let b = noise([uv[0] + 1.0, uv[1] - 2.0], 8);
            for c in 0..3 {
                assert!((0.0..=1.0).contains(&a[c]));
                assert!((a[c] - b[c]).abs() < 1e-4, "{uv:?}");
            }
        }
    }

    #[test]
    fn the_block_holds_the_table_in_the_programs_order() {
        let table = fill(&WeatherWind::default(), 7.0, [0.0; 3]);
        let floats = table.floats();
        assert_eq!(floats.len(), WIND_FLOATS);
        assert_eq!(floats[3], 1.0);
        assert_eq!(floats[7], WIND_SCALE);
        assert_eq!(floats[15], 7.0);
        assert_eq!(floats[19], FRONTS as f32);
        assert_eq!(floats[20 + 7], FRONT_SCALE);
    }
}
