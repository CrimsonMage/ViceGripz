//! Textures of plain mips (`upload.rs`) on the GPU, and which of their
//! larger mips to ask for. A texture comes with its smallest mips (its
//! base) and is made with room for its whole chain, from the largest mip
//! the view allows down; it is viewed from the largest mip written, so
//! a mip not there yet is never sampled. Every few frames the instances
//! drawn say how large each model is on the screen; a texture whose
//! largest mip written is smaller than its largest model wants is asked
//! for the mips between ([`Gpu::take_requests`]), which the view's
//! streamer reads and hands back ([`Gpu::add_mips`]).
//!
//! What is decided here depends only on the size on the screen of what
//! is drawn and on a budget of bytes: a texture is made with room for
//! mips up to [`Streaming::side`] texels a side while the textures take
//! less than half of [`Streaming::budget`], a quarter of that side past
//! half, and its base alone past the whole.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::time::Instant;

use eframe::egui_wgpu::wgpu;

use super::upload::{self, PlainFormat, PlainMip, PlainTexture};
use super::{Frame, Gpu, GpuTexture, UPLOAD_TIME};

/// Texels of a texture wanted per pixel a model covers across: a
/// texture repeats over a large model, so more than one.
const DETAIL: f32 = 2.0;
/// Frames between passes over what is wanted (one follows at once when
/// a texture arrived or grew).
const WANT_EVERY: u32 = 8;
/// Requests handed out and not answered, at most: what the camera wants
/// next is asked for soon after it changes.
const MAX_IN_FLIGHT: usize = 48;

/// A texture of plain mips on the GPU.
pub(super) struct Streamed {
    texture: wgpu::Texture,
    format: PlainFormat,
    /// Levels of the chain the texture leaves out: its level 0 is the
    /// chain's level `skip`.
    skip: u32,
    /// The largest mip written, as the chain's level: the views start
    /// there.
    top: u32,
    /// The longer side of the chain's mip 0, in texels.
    side: u32,
    /// Whether larger mips can be asked for.
    streams: bool,
    /// The levels asked for and not come yet.
    asked: Option<Range<u32>>,
}

/// What the plain textures of a view wait for, want and may take.
pub(super) struct Streaming {
    /// Textures to make: id, the texture with its first mips, whether
    /// larger mips can be asked for.
    waiting: VecDeque<(u64, PlainTexture, bool)>,
    /// Mips come back: id, the levels asked, the mips (`None`: they do
    /// not read).
    mips: VecDeque<(u64, Range<u32>, Option<Vec<PlainMip>>)>,
    /// Levels to ask for, not handed out yet.
    requests: Vec<(u64, Range<u32>)>,
    /// Requests handed out and not answered.
    in_flight: usize,
    /// A texture arrived or grew since the last pass over what is wanted.
    changed: bool,
    frames: u32,
    /// The largest side of a texture made, in texels.
    pub side: u32,
    /// Bytes the textures may take.
    pub budget: usize,
}

impl Default for Streaming {
    fn default() -> Streaming {
        Streaming {
            waiting: VecDeque::new(),
            mips: VecDeque::new(),
            requests: Vec::new(),
            in_flight: 0,
            changed: false,
            frames: 0,
            side: 2048,
            budget: 1 << 30,
        }
    }
}

impl Streaming {
    /// Drops what waits and what is to be asked for (answers to requests
    /// handed out still come, and find no texture).
    pub(super) fn clear(&mut self) {
        self.waiting.clear();
        self.mips.clear();
        self.requests.clear();
        self.changed = false;
    }

    /// Nothing waits, is to be asked for or is on the way, and what is
    /// wanted was looked at since the last change.
    pub(super) fn idle(&self) -> bool {
        self.waiting.is_empty() && self.mips.is_empty() && self.requests.is_empty() && self.in_flight == 0 && !self.changed
    }

    /// The textures waiting to be made.
    pub(super) fn waiting_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.waiting.iter().map(|(id, ..)| *id)
    }

    /// Levels of `plain`'s chain a new texture leaves out, with
    /// `taken` bytes of textures on the GPU: down to [`Streaming::side`],
    /// a quarter of it past half the budget, the base alone past the
    /// budget; its mip 0 always whole blocks.
    fn skip_for(&self, plain: &PlainTexture, taken: usize) -> u32 {
        let longest = plain.width.max(plain.height);
        let last = plain.levels.saturating_sub(1);
        let mut skip = (0..last).find(|&level| longest >> level <= self.side).unwrap_or(last);
        let base = plain.mips.iter().map(|m| m.level).min().unwrap_or(last);
        let chain = |skip: u32| upload::chain_bytes(plain.format, plain.width >> skip, plain.height >> skip, plain.levels - skip) as usize;
        if taken + chain(skip) > self.budget {
            skip = skip.max(base);
        } else if taken > self.budget / 2 {
            skip = (skip + 2).min(base.max(skip));
        }
        let side = plain.format.unit_side();
        while skip > 0 && !((plain.width >> skip).is_multiple_of(side) && (plain.height >> skip).is_multiple_of(side)) {
            skip -= 1;
        }
        skip
    }
}

/// How many texels across a sphere (middle, radius) in the world covers
/// on a view `height` pixels high: as many as the view where it has no
/// perspective.
fn on_screen(frame: &Frame, sphere: &[f32; 4], height: u32) -> f32 {
    if frame.tan_half <= 0.0 {
        return height as f32;
    }
    let distance = (0..3).map(|a| (sphere[a] - frame.eye[a]).powi(2)).sum::<f32>().sqrt();
    sphere[3] / (distance.max(frame.near) * frame.tan_half) * height as f32
}

/// The chain's level wanted of a texture whose mip 0 is `side` texels a
/// side, drawn on a model `pixels` across.
fn wanted_level(side: u32, pixels: f32) -> u32 {
    let texels = (pixels * DETAIL).max(1.0);
    (side as f32 / texels).log2().floor().max(0.0) as u32
}

impl Gpu {
    /// Has the texture `id` drawn from the next frame on, made from plain
    /// mips (the mips given, its smallest at least); with `streams`
    /// its larger mips are asked for as the camera comes near.
    pub fn add_plain(&mut self, id: u64, texture: PlainTexture, streams: bool) {
        self.streaming.waiting.push_back((id, texture, streams));
    }

    /// The mips of `levels` of texture `id`, read as asked
    /// ([`Gpu::take_requests`]); `None` where they did not read (they are
    /// not asked for again).
    pub fn add_mips(&mut self, id: u64, levels: Range<u32>, mips: Option<Vec<PlainMip>>) {
        self.streaming.in_flight = self.streaming.in_flight.saturating_sub(1);
        self.streaming.mips.push_back((id, levels, mips));
    }

    /// The levels of textures to read and give back with
    /// [`Gpu::add_mips`], the most wanted first.
    pub fn take_requests(&mut self) -> Vec<(u64, Range<u32>)> {
        let requests = std::mem::take(&mut self.streaming.requests);
        self.streaming.in_flight += requests.len();
        requests
    }

    /// The largest side of a plain texture made from now on, in texels,
    /// and the bytes all textures may take.
    pub fn set_texture_limits(&mut self, side: u32, budget: usize) {
        (self.streaming.side, self.streaming.budget) = (side.max(1), budget);
    }

    /// Makes waiting plain textures and writes mips come back, while
    /// `budget` bytes and the frame's upload time last.
    pub(super) fn upload_plain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, budget: &mut isize, started: Instant) {
        let time_left = || started.elapsed() < UPLOAD_TIME;
        while *budget > 0 && time_left() {
            let Some((id, plain, streams)) = self.streaming.waiting.pop_front() else {
                break;
            };
            let bytes: usize = plain.mips.iter().map(|m| m.bytes.len()).sum();
            *budget -= bytes as isize;
            crate::gui::frames::uploaded(bytes);
            self.make_plain(device, queue, id, plain, streams);
        }
        while *budget > 0 && time_left() {
            let Some((id, levels, mips)) = self.streaming.mips.pop_front() else {
                break;
            };
            let bytes: usize = mips.iter().flatten().map(|m| m.bytes.len()).sum();
            *budget -= bytes as isize;
            crate::gui::frames::uploaded(bytes);
            self.grow(queue, id, levels, mips);
        }
    }

    fn make_plain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, id: u64, mut plain: PlainTexture, streams: bool) {
        let skip = self.streaming.skip_for(&plain, self.texture_bytes);
        // A texture larger than the device takes starts at the first mip
        // that fits.
        let largest = device.limits().max_texture_dimension_2d;
        if plain.width.max(plain.height) > largest {
            eprintln!("texture {id:016x}: {:?} {}x{}, {} levels, past the device's {largest}", plain.format, plain.width, plain.height, plain.levels);
        }
        let skip = (skip..plain.levels).find(|&s| (plain.width >> s) <= largest && (plain.height >> s) <= largest).unwrap_or(skip);
        let (width, height) = ((plain.width >> skip).max(1), (plain.height >> skip).max(1));
        plain.mips.retain(|m| m.level >= skip && m.level < plain.levels);
        let Some(top) = plain.mips.iter().map(|m| m.level).min() else {
            return;
        };
        if !upload::can_upload(device, plain.format, width, height) {
            return;
        }
        for mip in &mut plain.mips {
            mip.level -= skip;
        }
        let side = plain.width.max(plain.height);
        let sized = PlainTexture { width, height, levels: plain.levels - skip, ..plain };
        let uploaded = upload::create(device, queue, &sized);
        let (view, srgb) = if top == skip { (uploaded.view, uploaded.srgb) } else { upload::views(&uploaded.texture, sized.format, top - skip) };
        let stream = Streamed { texture: uploaded.texture, format: sized.format, skip, top, side, streams: streams && top > skip, asked: None };
        let bytes = uploaded.bytes as usize;
        self.texture_bytes += bytes;
        if let Some(old) = self.textures.insert(id, GpuTexture { view, srgb, bytes, stream: Some(stream), cube: false }) {
            self.texture_bytes -= old.bytes;
        }
        self.materials.retain(|key| !key.binds(id));
        self.streaming.changed = true;
    }

    /// Writes the mips come back for texture `id` that carry on from its
    /// largest written, and views it from the new largest.
    fn grow(&mut self, queue: &wgpu::Queue, id: u64, levels: Range<u32>, mips: Option<Vec<PlainMip>>) {
        let Some(texture) = self.textures.get_mut(&id) else {
            return;
        };
        let Some(stream) = &mut texture.stream else {
            return;
        };
        if stream.asked.as_ref() == Some(&levels) {
            stream.asked = None;
        }
        let Some(mut mips) = mips else {
            stream.streams = false;
            return;
        };
        // From the smallest: each must be the next larger than the last.
        mips.sort_by_key(|m| std::cmp::Reverse(m.level));
        let mut top = stream.top;
        for mut mip in mips {
            if mip.level < stream.skip || mip.level + 1 != top {
                continue;
            }
            top = mip.level;
            mip.level -= stream.skip;
            upload::write_mip(queue, &stream.texture, stream.format, &mip);
        }
        if top == stream.top {
            return;
        }
        stream.top = top;
        stream.streams &= top > stream.skip;
        (texture.view, texture.srgb) = upload::views(&stream.texture, stream.format, top - stream.skip);
        self.materials.retain(|key| !key.binds(id));
        self.streaming.changed = true;
    }

    /// Looks at how large each model is drawn and asks for the larger
    /// mips its textures want (every few frames, and at once after a
    /// change).
    pub(super) fn want(&mut self, frame: &Frame, size: [u32; 2]) {
        let streaming = &mut self.streaming;
        streaming.frames = streaming.frames.wrapping_add(1);
        if !streaming.changed && !streaming.frames.is_multiple_of(WANT_EVERY) {
            return;
        }
        streaming.changed = false;
        let room = MAX_IN_FLIGHT.saturating_sub(streaming.in_flight + streaming.requests.len());
        if room == 0 || !frame.textured || frame.wire || frame.flat {
            return;
        }
        // The most pixels across each model is drawn at.
        let mut model_pixels: HashMap<u64, f32> = HashMap::new();
        for run in &frame.draws {
            let key = run.key;
            let spheres = frame.spheres.get(run.first as usize..(run.first + run.count) as usize).unwrap_or(&[]);
            let largest = spheres.iter().map(|s| on_screen(frame, s, size[1])).fold(0.0, f32::max);
            let kept = model_pixels.entry(key).or_insert(0.0);
            *kept = kept.max(largest);
        }
        // And each texture, through the models that draw with it.
        let mut texture_pixels: HashMap<u64, f32> = HashMap::new();
        for (key, pixels) in model_pixels {
            let Some(model) = self.models.get(&key) else {
                continue;
            };
            for id in model.parts.iter().flat_map(|p| p.look.ids()) {
                let kept = texture_pixels.entry(id).or_insert(0.0);
                *kept = kept.max(pixels);
            }
        }
        let mut wanted: Vec<(f32, u64, Range<u32>)> = texture_pixels
            .into_iter()
            .filter_map(|(id, pixels)| {
                let stream = self.textures.get(&id)?.stream.as_ref().filter(|s| s.streams && s.asked.is_none())?;
                let level = wanted_level(stream.side, pixels).max(stream.skip);
                (level < stream.top).then_some((pixels, id, level..stream.top))
            })
            .collect();
        wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, id, levels) in wanted.into_iter().take(room) {
            if let Some(stream) = self.textures.get_mut(&id).and_then(|t| t.stream.as_mut()) {
                stream.asked = Some(levels.clone());
            }
            self.streaming.requests.push((id, levels));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(width: u32, height: u32, levels: u32, base: u32) -> PlainTexture {
        let mips = (base..levels)
            .map(|level| {
                let (w, h) = ((width >> level).max(1), (height >> level).max(1));
                let (row_bytes, rows) = (w.div_ceil(4) * 8, h.div_ceil(4));
                PlainMip { level, width: w, height: h, row_bytes, rows, bytes: vec![0; (row_bytes * rows) as usize] }
            })
            .collect();
        PlainTexture { format: PlainFormat::Bc1, width, height, levels, mips }
    }

    #[test]
    fn a_texture_is_made_with_room_for_what_the_budget_allows() {
        let streaming = Streaming { side: 1024, budget: 64 << 20, ..Streaming::default() };
        // 4096 x 4096 with mips 6.. in the base: room from 1024 down.
        let big = plain(4096, 4096, 13, 6);
        assert_eq!(streaming.skip_for(&big, 0), 2);
        // Past half the budget a quarter of the side; past the whole, the
        // base alone.
        assert_eq!(streaming.skip_for(&big, 40 << 20), 4);
        assert_eq!(streaming.skip_for(&big, 64 << 20), 6);
        // Mip 0 stays whole blocks: 1000 x 600 is 250 x 150 two levels
        // down, 500 x 300 one.
        let odd = plain(1000, 600, 10, 3);
        let tight = Streaming { side: 256, ..Streaming::default() };
        assert_eq!(tight.skip_for(&odd, 0), 1);
    }

    #[test]
    fn nearer_models_want_larger_mips() {
        // 1024 texels a side drawn 64 pixels across: 128 texels wanted.
        assert_eq!(wanted_level(1024, 64.0), 3);
        assert_eq!(wanted_level(1024, 512.0), 0);
        assert_eq!(wanted_level(1024, 2000.0), 0);
        let frame = Frame { eye: [0.0; 3], tan_half: 0.5, near: 0.1, ..Frame::default() };
        // A sphere of radius 1 at 10 m on a view 1000 pixels high.
        let far = on_screen(&frame, &[10.0, 0.0, 0.0, 1.0], 1000);
        assert!((far - 200.0).abs() < 1e-3);
        assert!(on_screen(&frame, &[2.0, 0.0, 0.0, 1.0], 1000) > far);
    }

    #[test]
    fn requests_are_counted_until_answered() {
        let mut gpu = Gpu::default();
        gpu.add_plain(1, plain(64, 64, 7, 3), true);
        assert!(!gpu.settled());
        gpu.streaming.requests.push((1, 0..3));
        assert_eq!(gpu.take_requests(), [(1, 0..3)]);
        gpu.clear();
        assert!(!gpu.settled());
        gpu.add_mips(1, 0..3, None);
        gpu.streaming.mips.clear();
        assert!(gpu.settled());
    }
}
