//! The materials, each kept in a numbered slot: a frame's draws name
//! their material by its slot, so recording a pass compares and looks up
//! numbers, not keys of several hundred bytes (a frame of the world draws
//! tens of thousands of parts, each in several passes).
//!
//! A material is a record in one uniform buffer (group 3, reached at the
//! draw's dynamic offset): its layer values and the places of its maps in
//! the frame's texture table (group 1, one binding array of every texture
//! the frame's materials sample, and one of their cube maps). This is
//! 6SW's world layout: switching materials between draws sets one offset,
//! where a bind group per material made wgpu track each of its 27
//! resources every time one was set (at thousands of draws a frame, that
//! tracking was most of the frame's time on the CPU).
//!
//! The drawn parts' slots and flags are kept too, while what they were
//! worked out from stands ([`Under`]): working them out (each of a
//! part's 23 textures looked up, its key of some 450 bytes hashed) for
//! every part in every pass, every frame, took milliseconds.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use eframe::egui_wgpu::wgpu;

use super::device::{self, Shared};
use super::draw::MaterialKey;

/// More keys than this and the slots start again at a frame's beginning
/// (the keys of what is no longer drawn are not kept for ever).
const MOST_SLOTS: usize = 8192;

/// Frames to wait before looking again for places to give up, once a
/// look found none (the frame's own materials then need more room than
/// the table has).
const EVICT_WAIT: u64 = 30;

/// Places a record names its maps by (`MapSlots` in `scene.wgsl`): the
/// 23 slots of `look::Uber`, and one spare.
const MAP_SLOTS: usize = 24;

/// Bytes of a material's record: its layer values, its maps' places and
/// its two cube maps' places (`MaterialRecord`).
pub const RECORD_BYTES: u64 = device::UBER_BYTES + MAP_SLOTS as u64 * 4 + 16;

/// The records by slot, the slots by key, and the texture table.
#[derive(Default)]
pub struct Materials {
    slots: HashMap<MaterialKey, u32, BuildHasherDefault<WordHasher>>,
    keys: Vec<MaterialKey>,
    /// Whether each slot's record is written for the table as it stands.
    made: Vec<bool>,
    /// The frame each slot was last drawn in.
    drawn: Vec<u64>,
    /// Frames begun.
    frame: u64,
    /// Slots written while the table was full (a map of theirs reads the
    /// stand-in), to be written again once places are given up.
    short: Vec<u32>,
    /// The first frame the table may next be searched for places to give
    /// up.
    next_evict: u64,
    /// Each drawn part's (model, part number) slot and flags.
    parts: HashMap<(u64, usize), (u32, u32), BuildHasherDefault<WordHasher>>,
    /// What `parts` were worked out under.
    parts_under: Option<Under>,
    textures: Places,
    cubes: Places,
    /// The table's bind group, made again once a place changes.
    table: Option<wgpu::BindGroup>,
    records: Records,
}

/// What decides a part's material besides its look: how many times the
/// models, the textures and the imposter atlases on the GPU have changed
/// (`counted.rs`), and the frame's switches (textured, wires, studio
/// shading, the detail atlas there).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Under {
    pub changes: [u64; 3],
    pub switches: [bool; 4],
}

/// One of the table's binding arrays: each texture's view (by its id and
/// whether it is read as sRGB) at a place; place 0 the stand-in, which
/// also fills the places given up.
#[derive(Default)]
struct Places {
    at: HashMap<(u64, bool), u32, BuildHasherDefault<WordHasher>>,
    views: Vec<wgpu::TextureView>,
    free: Vec<u32>,
    /// A place was asked for past the table's room (the material then
    /// reads the stand-in until places no longer drawn are given up).
    full: bool,
}

impl Places {
    /// The place of `key` (id 0 is the stand-in's), given one from `view`
    /// if it has none and there is room among `room` places.
    fn place(&mut self, key: (u64, bool), room: u32, stand_in: &wgpu::TextureView, view: impl FnOnce() -> wgpu::TextureView) -> (u32, bool) {
        if self.views.is_empty() {
            self.views.push(stand_in.clone());
        }
        if key.0 == 0 {
            return (0, false);
        }
        if let Some(&place) = self.at.get(&key) {
            return (place, false);
        }
        let place = match self.free.pop() {
            Some(place) => {
                self.views[place as usize] = view();
                place
            }
            None if (self.views.len() as u32) < room => {
                self.views.push(view());
                self.views.len() as u32 - 1
            }
            None => {
                self.full = true;
                return (0, false);
            }
        };
        self.at.insert(key, place);
        (place, true)
    }

    /// Gives up the places of the textures `gone` says are gone (their
    /// views dropped); whether any was given up.
    fn forget(&mut self, gone: &impl Fn(u64) -> bool) -> bool {
        let given_up: Vec<((u64, bool), u32)> = self.at.iter().filter(|((id, _), _)| gone(*id)).map(|(&key, &place)| (key, place)).collect();
        for (key, place) in &given_up {
            self.at.remove(key);
            self.views[*place as usize] = self.views[0].clone();
            self.free.push(*place);
        }
        !given_up.is_empty()
    }

    fn clear(&mut self) {
        self.at.clear();
        self.views.truncate(1);
        self.free.clear();
        self.full = false;
    }

    /// The views to bind for `count` elements: every place, padded with
    /// the stand-in where the device cannot leave the rest unbound.
    fn bound(&self, count: u32, partial: bool) -> Vec<&wgpu::TextureView> {
        let mut views: Vec<&wgpu::TextureView> = self.views.iter().collect();
        if !partial {
            views.resize(count as usize, &self.views[0]);
        }
        views
    }
}

/// The records' uniform buffer (a stride each, the device's offset
/// alignment) and its bind group.
#[derive(Default)]
struct Records {
    buffer: Option<wgpu::Buffer>,
    bind: Option<wgpu::BindGroup>,
    capacity: u32,
}

impl Materials {
    /// At a frame's beginning, before any draw is given a slot: starts
    /// the slots again once there are too many, and, once a material went
    /// without room in the table, gives up the places of the textures the
    /// last frame did not draw (`evict`). Starting the whole table again
    /// instead wrote every record and remade the table every frame where
    /// the drawn materials alone need more room than it has.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        if self.keys.len() > MOST_SLOTS {
            self.slots.clear();
            self.keys.clear();
            self.made.clear();
            self.drawn.clear();
            self.short.clear();
            self.parts.clear();
        }
        if (self.textures.full || self.cubes.full) && self.frame >= self.next_evict {
            let freed = self.evict();
            self.next_evict = if freed { self.frame } else { self.frame + EVICT_WAIT };
        }
    }

    /// Gives up the places of the textures and cubes no material drawn in
    /// the last frame reads, and marks the records written short to be
    /// written again; whether any place was given up.
    fn evict(&mut self) -> bool {
        let last = self.frame - 1;
        let live: std::collections::HashSet<u64, BuildHasherDefault<WordHasher>> =
            self.keys.iter().zip(&self.drawn).filter(|&(_, &drawn)| drawn >= last).flat_map(|(key, _)| key.ids()).collect();
        let freed = self.forget(|id| id != 0 && !live.contains(&id));
        self.textures.full = false;
        self.cubes.full = false;
        if freed {
            for slot in self.short.drain(..) {
                self.made[slot as usize] = false;
            }
        }
        freed
    }

    /// The slot and flags of part `part` of model `model`, kept from an
    /// earlier frame where it was worked out under `under`, else worked
    /// out by `find` (its key and flags).
    pub fn part(&mut self, under: Under, (model, part): (u64, usize), find: impl FnOnce() -> (MaterialKey, u32)) -> (u32, u32) {
        if self.parts_under != Some(under) {
            self.parts.clear();
            self.parts_under = Some(under);
        }
        if let Some(&kept) = self.parts.get(&(model, part)) {
            return kept;
        }
        let (key, flags) = find();
        let found = (self.slot(key), flags);
        self.parts.insert((model, part), found);
        found
    }

    /// The slot of `key`, given one if it has none.
    pub fn slot(&mut self, key: MaterialKey) -> u32 {
        if let Some(&slot) = self.slots.get(&key) {
            return slot;
        }
        let slot = self.keys.len() as u32;
        self.slots.insert(key, slot);
        self.keys.push(key);
        self.made.push(false);
        self.drawn.push(0);
        slot
    }

    /// Notes that slot `slot` is drawn this frame.
    pub fn drawn(&mut self, slot: u32) {
        if let Some(drawn) = self.drawn.get_mut(slot as usize) {
            *drawn = self.frame;
        }
    }

    /// The key of slot `slot`, if its record is still to be written.
    pub fn unmade(&self, slot: u32) -> Option<MaterialKey> {
        let at = slot as usize;
        self.made.get(at).is_some_and(|made| !made).then(|| self.keys[at])
    }

    /// Room in the records' buffer for every slot given, before any is
    /// written: a larger buffer drops the records written to the old one.
    pub fn reserve(&mut self, device: &wgpu::Device, shared: &Shared) {
        let wanted = self.keys.len() as u32;
        if wanted <= self.records.capacity && self.records.buffer.is_some() {
            return;
        }
        let capacity = wanted.next_power_of_two().max(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("material records"),
            size: u64::from(capacity) * shared.record_stride,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let binding = wgpu::BufferBinding { buffer: &buffer, offset: 0, size: wgpu::BufferSize::new(RECORD_BYTES) };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material records"),
            layout: &shared.record_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(binding) }],
        });
        self.records = Records { buffer: Some(buffer), bind: Some(bind), capacity };
        self.made.iter_mut().for_each(|made| *made = false);
    }

    /// The place in the table of the texture `id` (read as sRGB or not),
    /// its view from `view` where it has none.
    pub fn texture(&mut self, shared: &Shared, (id, srgb): (u64, bool), view: impl FnOnce() -> wgpu::TextureView) -> u32 {
        let (place, new) = self.textures.place((id, srgb), shared.table_room, &shared.blank, view);
        if new {
            self.table = None;
        }
        place
    }

    /// The place among the table's cube maps of the cube `id` (its colour
    /// view, read as sRGB, or its light), from `view` where it has none.
    pub fn cube(&mut self, shared: &Shared, (id, colour): (u64, bool), view: impl FnOnce() -> wgpu::TextureView) -> u32 {
        let (place, new) = self.cubes.place((id, colour), device::TABLE_CUBES, &shared.blank_cube, view);
        if new {
            self.table = None;
        }
        place
    }

    /// Writes the record of slot `slot`: `values` (the layer values, as
    /// f32 bits), its maps' places `maps` and its cubes' `cubes`.
    pub fn write(&mut self, (queue, shared): (&wgpu::Queue, &Shared), slot: u32, values: &vg_content::look::MaterialValues, maps: &[u32], cubes: [u32; 2]) {
        let Some(buffer) = &self.records.buffer else {
            return;
        };
        if slot >= self.records.capacity {
            return;
        }
        queue.write_buffer(buffer, u64::from(slot) * shared.record_stride, &record_bytes(values, maps, cubes));
        self.made[slot as usize] = true;
        if self.textures.full || self.cubes.full {
            self.short.push(slot);
        }
    }

    /// Makes the table's bind group where a place changed since it was
    /// last made: after every record of the frame is written, before any
    /// pass is recorded. `detail` is the detail atlas (a 2D array).
    pub fn finish(&mut self, device: &wgpu::Device, shared: &Shared, detail: &wgpu::TextureView) {
        if self.table.is_some() {
            return;
        }
        if self.textures.views.is_empty() {
            self.textures.views.push(shared.blank.clone());
        }
        if self.cubes.views.is_empty() {
            self.cubes.views.push(shared.blank_cube.clone());
        }
        let textures = self.textures.bound(shared.table_room, shared.partial_table);
        let cubes = self.cubes.bound(device::TABLE_CUBES, shared.partial_table);
        self.table = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("texture table"),
            layout: &shared.table_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureViewArray(&textures) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(detail) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureViewArray(&cubes) },
            ],
        }));
    }

    /// The table's bind group, once made.
    pub fn table(&self) -> Option<&wgpu::BindGroup> {
        self.table.as_ref()
    }

    /// The records' bind group and the dynamic offset of slot `slot`'s
    /// record, if written.
    pub fn record(&self, slot: u32, stride: u64) -> Option<(&wgpu::BindGroup, u32)> {
        let made = self.made.get(slot as usize).copied().unwrap_or(false);
        let bind = self.records.bind.as_ref().filter(|_| made)?;
        Some((bind, (u64::from(slot) * stride) as u32))
    }

    /// Drops every record and the table (to be written again as drawn);
    /// the slots stay, so the draws of a frame keep theirs.
    pub fn clear(&mut self) {
        self.made.iter_mut().for_each(|made| *made = false);
        self.short.clear();
        self.textures.clear();
        self.cubes.clear();
        self.table = None;
    }

    /// Drops the records that read a texture `gone` says is gone, and
    /// gives up its places in the table; whether any place was given up.
    pub fn forget(&mut self, gone: impl Fn(u64) -> bool) -> bool {
        for (key, made) in self.keys.iter().zip(&mut self.made) {
            if *made && key.ids().any(&gone) {
                *made = false;
            }
        }
        let textures = self.textures.forget(&gone);
        let cubes = self.cubes.forget(&gone);
        if textures || cubes {
            self.table = None;
        }
        textures || cubes
    }
}

/// A record's bytes (`MaterialRecord`): the layer values, the maps'
/// places (the spare one 0), the cubes' places.
fn record_bytes(values: &vg_content::look::MaterialValues, maps: &[u32], cubes: [u32; 2]) -> Vec<u8> {
    let mut words: Vec<u32> = values.as_flattened().to_vec();
    let mut places = [0u32; MAP_SLOTS];
    places.iter_mut().zip(maps).for_each(|(place, &map)| *place = map);
    words.extend_from_slice(&places);
    words.extend_from_slice(&[cubes[0], cubes[1], 0, 0]);
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A hasher for keys of whole words (a material key is ids and values):
/// each word folded in by a multiply and a rotation, as rustc's own does.
/// The default hasher's strength is not needed for keys the viewer makes.
#[derive(Default)]
pub struct WordHasher(u64);

impl WordHasher {
    const K: u64 = 0xf135_7aea_2e62_a9c5;

    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(26) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for WordHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().unwrap_or_default()));
        }
        for &b in chunks.remainder() {
            self.add(u64::from(b));
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.add(u64::from(n));
    }

    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_kept_through_a_clear_and_given_again_once_there_are_too_many() {
        let mut materials = Materials::default();
        let a = materials.slot(MaterialKey::default());
        assert_eq!(materials.slot(MaterialKey::default()), a);
        assert!(materials.unmade(a).is_some());
        materials.clear();
        assert_eq!(materials.slot(MaterialKey::default()), a);
        materials.begin_frame();
        assert_eq!(materials.slot(MaterialKey::default()), a);
    }

    #[test]
    fn a_record_is_the_values_then_the_maps_four_a_vector_then_the_cubes() {
        let mut values = vg_content::look::MaterialValues::default();
        values[0][0] = 1.5f32.to_bits();
        let bytes = record_bytes(&values, &[3, 0, 9], [2, 5]);
        assert_eq!(bytes.len() as u64, RECORD_BYTES);
        let word = |n: usize| u32::from_le_bytes(bytes[n * 4..n * 4 + 4].try_into().unwrap_or_default());
        let maps = vg_content::look::MATERIAL_ROWS * 4;
        assert_eq!(f32::from_bits(word(0)), 1.5);
        assert_eq!([word(maps), word(maps + 1), word(maps + 2), word(maps + 3)], [3, 0, 9, 0]);
        assert_eq!([word(maps + 24), word(maps + 25)], [2, 5]);
    }

    #[test]
    fn a_part_is_worked_out_again_only_once_what_it_stands_under_changes() {
        let mut materials = Materials::default();
        let under = Under { changes: [1, 2, 3], switches: [true, false, true, false] };
        let mut found = 0;
        let mut find = || {
            found += 1;
            (MaterialKey::default(), 5)
        };
        let first = materials.part(under, (7, 0), &mut find);
        assert_eq!(materials.part(under, (7, 0), &mut find), first);
        assert_eq!(first.1, 5);
        materials.part(Under { changes: [1, 3, 3], ..under }, (7, 0), &mut find);
        assert_eq!(found, 2);
    }

    #[test]
    fn the_word_hasher_tells_words_apart() {
        let hash = |words: &[u64]| {
            let mut h = WordHasher::default();
            words.iter().for_each(|&w| h.write_u64(w));
            h.finish()
        };
        assert_ne!(hash(&[1, 2]), hash(&[2, 1]));
        assert_ne!(hash(&[1, 0]), hash(&[1]));
    }
}
