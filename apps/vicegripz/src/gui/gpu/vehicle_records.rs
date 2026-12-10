//! The vehicle's paint records on the GPU (`look::paint`): the buffer
//! the frame binds at 19, which `families/vehicle_paint.wgsl` reads as
//! the title's programs read theirs (a draw's slot map, then its paint
//! and that paint's three layer records), written when what they are
//! built from changes.
//!
//! The view's own vehicle's records come first; the world's traffic
//! lays its vehicles' records after them ([`FLEET_FIRST_WORD`]), one
//! block a model and preset shared by every car painted so, and each
//! instance names the first word of its block (`world::traffic::paint`).

use std::sync::Arc;

use vg_content::look::paint::built::BuiltSlots;
use vg_content::look::paint::{Finish, PaintChoice, VehicleRecords, Written};

/// Words the view's own records may take: room for one vehicle with its
/// eight uses' paints and a full slot table's 255 (`VehicleRecords::words`,
/// 82 words a paint with its layers, 260 a slot map).
const VIEW_WORDS: u64 = 32768;
/// Where the traffic's records start, and the words they may take (8
/// MiB: about 150 blocks of a 124-slot preset's 13,300 words).
pub const FLEET_FIRST_WORD: u32 = VIEW_WORDS as u32;
pub const FLEET_WORDS: usize = 1 << 21;

/// What the paint records are built from besides the picked colours and
/// the dirt (`gpu::Shading`): each body colour's finish and the words the
/// title's writer makes from its records, and the windows' tint.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintInputs {
    /// The primary's and the secondary's finish, where their paint type
    /// is not known (`finish_forced`: even where it is).
    pub finishes: [Finish; 2],
    pub finish_forced: bool,
    /// The primary's and the secondary's words from the vehicle
    /// metadata's records (`look::paint::Written`).
    pub written: [Written; 2],
    /// How much wear layer A shows (0 to 1; `PaintChoice::wear`).
    pub wear: f32,
    /// The windows' tint colour record's absorbed colour word (0 none).
    pub window_tint: u32,
    /// The paints the preset's slot table builds, per part (shared: built
    /// once a preset).
    pub built: Option<Arc<BuiltSlots>>,
    /// The traffic's records, laid end to end from [`FLEET_FIRST_WORD`]
    /// (none outside the World view).
    pub fleet: Option<Arc<Vec<u32>>>,
}

/// A gloss under a clear coat stands in for a paint whose type is not
/// known (the commonest paint type on the live vehicles' coated paints;
/// INFERRED).
impl Default for PaintInputs {
    fn default() -> PaintInputs {
        PaintInputs { finishes: [Finish::Gloss; 2], finish_forced: false, written: [Written::default(); 2], wear: 0.0, window_tint: 0, built: None, fleet: None }
    }
}

/// The records' words of a vehicle painted `primary` and `secondary`
/// (linear colours) with `inputs` and `dirt`.
pub fn words_of((primary, secondary): ([f32; 3], [f32; 3]), inputs: &PaintInputs, dirt: f32) -> Vec<u32> {
    let choice = |k: usize, colour: [f32; 3]| PaintChoice { colour, finish: inputs.finishes[k], wear: inputs.wear, written: inputs.written[k] };
    let mut records = VehicleRecords::new(&choice(0, primary), &choice(1, secondary), dirt, inputs.window_tint);
    if let Some(built) = inputs.built.as_deref() {
        records = records.with_built(built, primary, secondary);
    }
    records.words()
}

/// The buffer and the words last written to it.
pub struct Records {
    pub buffer: wgpu::Buffer,
    sent: Vec<u32>,
    sent_fleet: Option<Arc<Vec<u32>>>,
}

impl Records {
    pub fn new(device: &wgpu::Device) -> Records {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vehicle records"),
            size: 4 * (VIEW_WORDS + FLEET_WORDS as u64),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Records { buffer, sent: Vec::new(), sent_fleet: None }
    }

    /// Writes the records of a vehicle painted `primary` and `secondary`
    /// (linear colours) with `inputs` and `dirt`, where they differ from
    /// those last written.
    pub fn write(&mut self, queue: &wgpu::Queue, colours: ([f32; 3], [f32; 3]), inputs: &PaintInputs, dirt: f32) {
        self.write_fleet(queue, inputs.fleet.as_ref());
        let words = words_of(colours, inputs, dirt);
        if words == self.sent || words.len() as u64 > VIEW_WORDS {
            return;
        }
        queue.write_buffer(&self.buffer, 0, &bytes_of(&words));
        self.sent = words;
    }

    /// Writes the traffic's records where they are not those last
    /// written (the same shared words: nothing to do).
    fn write_fleet(&mut self, queue: &wgpu::Queue, fleet: Option<&Arc<Vec<u32>>>) {
        let same = match (fleet, &self.sent_fleet) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(words) = fleet.filter(|w| w.len() <= FLEET_WORDS) {
            queue.write_buffer(&self.buffer, 4 * u64::from(FLEET_FIRST_WORD), &bytes_of(words));
        }
        self.sent_fleet = fleet.cloned();
    }
}

fn bytes_of(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}
