//! A vehicle's paint records as the title's vehicle programs read them
//! (`standard_vehicle_2lyr` and its kin; the evaluator's feed 75,
//! sections 0 to 3, and feed 73 for where the colours come from), built
//! on the CPU for the window's `families/vehicle_paint.wgsl`:
//!
//! * a **paint record** of 100 bytes per part ([`PaintRecord`]): the two
//!   wear layers' masks, scales, thresholds and coordinates, the grime's
//!   remap and the flags;
//! * three **layer records** of 76 bytes per paint ([`LayerRecord`]),
//!   `3 p + k`: k = 0 the base, 1 wear layer B, 2 wear layer A, each a
//!   whole material (colour, metal and roughness ranges, coat, flakes);
//! * a **slot map** of 260 words per draw ([`SlotMap`]): a vertex's
//!   first colour stream's alpha names its part, `slot = map[round(255
//!   a)]` (0 where that word is 256 or more), and the paint is `map[256] +
//!   slot`;
//! * the **vehicle record** of 1,580 bytes ([`VehicleRecord`]): the
//!   per-vehicle dirt, wear switches, coordinates' scale and lamp terms
//!   the programs read.
//!
//! The layouts and every reader's offset are the title's (READ in its
//! programs). What the title's CPU writes into them is not traced (feed
//! 75 §2: the writer was not reached), so the values are filled from what
//! is known, each marked: the colour and palette row and layer from the
//! vehicle's preset (feed 73 §7: a base layer's own colour is its palette
//! colour made linear, MEASURED on every live record that is not a
//! palette one), the default finish's metal and roughness ends (feed 73,
//! the `default` paint config, 0.71 to 0.87, metal 0), and for the rest
//! the words most live records hold in the memory dump (MEASURED, frame
//! 5200 of the `ent1` run): stand-ins until the writer is read.
//!
//! Pure: records in, bytes out. The GPU's packing of them is
//! [`VehicleRecords::words`].

/// Bytes of a paint record, of a layer record, of the vehicle record.
pub const PAINT_BYTES: usize = 100;
pub const LAYER_BYTES: usize = 76;
pub const VEHICLE_BYTES: usize = 1580;
/// Layer records a paint: the base, wear layer B, wear layer A.
pub const LAYERS_A_PAINT: usize = 3;
/// The layer records' order within a paint (feed 75 §0).
pub const BASE_LAYER: usize = 0;
pub const WEAR_LAYER_B: usize = 1;
pub const WEAR_LAYER_A: usize = 2;
/// Words of a slot map, and the word holding the vehicle's first paint.
pub const SLOT_MAP_WORDS: usize = 260;
pub const SLOT_MAP_FIRST_PAINT: usize = 256;

/// The paint record's fields, by byte offset (feed 75 §2, READ).
pub mod paint_offset {
    /// The grime map's red and green remap: byte 0 a scale, byte 1 a bias.
    pub const GRIME_RED_REMAP: usize = 0;
    pub const GRIME_GREEN_REMAP: usize = 4;
    /// Wear layer B's per-channel scale, bias and sharpness bytes (r, g, b).
    pub const LAYER_B_SCALE: usize = 8;
    pub const LAYER_B_BIAS: usize = 12;
    pub const LAYER_B_SHARPNESS: usize = 16;
    /// Wear layer B's coordinates: a half scale, bytes 2 and 3 an offset.
    pub const LAYER_B_UV: usize = 20;
    /// Wear layer A's per-channel scale, bias and sharpness bytes.
    pub const LAYER_A_SCALE: usize = 24;
    pub const LAYER_A_BIAS: usize = 28;
    pub const LAYER_A_SHARPNESS: usize = 32;
    /// Wear layer A's coordinates: a half scale (times the vehicle's
    /// coordinate scale), bytes 2 and 3 an offset over 255.
    pub const LAYER_A_UV: usize = 36;
    /// The edge normal's half strength, bytes 2 and 3 a range.
    pub const EDGE_NORMAL: usize = 40;
    /// The flags ([`super::paint_flag`]).
    pub const FLAGS: usize = 48;
    /// A half weight of the place map's blue (low half).
    pub const PLACE_WEIGHT: usize = 52;
    /// Wear layer B's place remap.
    pub const LAYER_B_PLACE_REMAP: usize = 56;
    /// The grime's signed bytes 1 and 3 and its strength byte 0.
    pub const GRIME_SIGNED: usize = 60;
    /// Wear layer A's offsets and ranges: green and place, red and blue.
    pub const LAYER_A_GREEN_PLACE: usize = 64;
    pub const LAYER_A_RED_BLUE: usize = 68;
    /// Wear layer B's offset (byte 0) and range (byte 1); byte 2 a
    /// vertex term's weight.
    pub const LAYER_B_THRESHOLD: usize = 72;
    /// Wear layer B's colour remap.
    pub const LAYER_B_COLOUR_REMAP: usize = 76;
    /// Wear layer A's second mask's offsets and ranges.
    pub const LAYER_A_SECOND_MASK: [usize; 3] = [80, 84, 88];
    /// The grime map's coordinate scale (byte 3) and strengths (1, 2).
    pub const GRIME_SCALES: usize = 92;
    /// A window's absorbed tint (r, g, b, a bytes): the glass's mesh
    /// program reads it from its part's record and, where it is not 0,
    /// takes it for the absorb colour (feed 75 §5.4, READ; the colour is
    /// the tint colour record's `color`, MEASURED greys 03 to 4a on the
    /// 666 live records holding one).
    pub const WINDOW_TINT: usize = 96;
}

/// The paint record's flag bits (feed 75 §1, READ).
pub mod paint_flag {
    /// Wear layer A is drawn.
    pub const LAYER_A: u32 = 1 << 0;
    /// Wear layer B's mask is layer A's texture (word 10), not its own
    /// (word 19).
    pub const LAYER_B_MASK_FROM_A: u32 = 1 << 1;
    /// The simple dirt is masked (with the flag record's bit 17).
    pub const DIRT_MASKED: u32 = 1 << 3;
    /// Wear layer B is not drawn.
    pub const NO_LAYER_B: u32 = 1 << 8;
    /// Layer A's edge does not bend the normal.
    pub const NO_EDGE_NORMAL: u32 = 1 << 17;
    /// The colour-shift ramp runs along an object axis, not the place map.
    pub const RAMP_BY_AXIS: u32 = 1 << 27;
    /// The base is a three-stop colour-shift ramp over the three layer
    /// records (every per-layer value blended).
    pub const RAMP: u32 = 1 << 28;
}

/// The layer record's fields, by byte offset (feed 75 §2, READ).
pub mod layer_offset {
    /// Two halves, read by the livery programs only (use not traced).
    pub const LIVERY_HALVES: usize = 0;
    /// The ramp stop's colour (rgb bytes, linear), with the ramp flag.
    pub const RAMP_COLOUR: usize = 4;
    /// Read by the livery programs only.
    pub const LIVERY_WORD: usize = 8;
    /// Absorption under the coat: one half each over the three records.
    pub const ABSORPTION: usize = 12;
    /// The layer's own colour (rgb bytes, linear; 0 = the palette's).
    pub const OWN_COLOUR: usize = 16;
    /// The palette row (byte 0) and layer (byte 1).
    pub const PALETTE: usize = 20;
    /// Metal low, metal high, roughness low, roughness high (bytes).
    pub const METAL_ROUGHNESS: usize = 24;
    /// Byte 1 the grime per layer; bytes 2 and 3 the value and
    /// saturation shift.
    pub const SHIFT: usize = 28;
    /// The specular (pearl) colour (rgb bytes, linear; feed 76 §10.3,
    /// READ; how the programs use it is not traced).
    pub const ADDED_TINT: usize = 32;
    /// The material's two flake and anisotropy records' words, three
    /// each (feed 76 §10.3).
    pub const FLAKE_RECORDS: usize = 36;
    /// The array-normal detail: a half scale, a layer byte.
    pub const ARRAY_NORMAL: usize = 44;
    /// The clear coat: byte 0 the amount, 1 its roughness, 2 a fixed
    /// roughness of the layer ([`super::coat_flag`]).
    pub const COAT: usize = 60;
    /// The flakes: byte 0 the density, 1 the size, 2 the tilt, 3 extra.
    pub const FLAKES: usize = 64;
    /// Two signed bytes, a strength and a flag (use not traced).
    pub const EXTRA: usize = 68;
    /// A second tinted lobe, albedo scale, dielectric reflectance,
    /// emissive (byte roles from 6StarWarrant's reading).
    pub const LOBE: usize = 72;
}

/// The coat word's flag bits (feed 75 §3, READ).
pub mod coat_flag {
    /// The layer's roughness is the coat word's byte 2.
    pub const FIXED_ROUGHNESS: u32 = 1 << 24;
    /// The coat's reflectance at normal incidence is 0.08, not 0.04.
    pub const HIGH_REFLECTANCE: u32 = 1 << 27;
}

/// The vehicle record's fields the window fills, by byte offset (feed
/// 75 §1b, §3, §6 and §7, READ; their meanings partly inferred).
pub mod vehicle_offset {
    /// How much dirt takes off the coat (complex dirt).
    pub const COAT_LOSS: usize = 40;
    /// The grime map's strength.
    pub const GRIME_STRENGTH: usize = 44;
    /// The flakes' distance fade: exponent, threshold, mode.
    pub const FLAKE_FADE_EXPONENT: usize = 96;
    pub const FLAKE_FADE_THRESHOLD: usize = 124;
    pub const FLAKE_FADE_MODE: usize = 152;
    /// The brake discs' glow, by day and by night.
    pub const DISC_GLOW_DAY: usize = 180;
    pub const DISC_GLOW_NIGHT: usize = 184;
    /// Dirt's roughness (complex dirt).
    pub const DIRT_ROUGHNESS: usize = 200;
    /// The dirt's colour, three floats.
    pub const DIRT_COLOUR: usize = 240;
    /// The dirt amount (the first dirt layer's).
    pub const DIRT_AMOUNT: usize = 352;
    /// The dirt layers' weights.
    pub const DIRT_WEIGHTS: [usize; 3] = [392, 396, 400];
    /// The tyres' band weight.
    pub const TYRE_DIRT_BANDS: usize = 416;
    /// The second dirt layer's weight.
    pub const DIRT_SECOND: usize = 444;
    /// The dirt map's and the tyre dirt map's coordinate scales.
    pub const DIRT_UV_SCALE: usize = 484;
    pub const TYRE_DIRT_UV_SCALE: usize = 488;
    /// The dirt's overall level.
    pub const DIRT_LEVEL: usize = 536;
    /// The wear layers' switches (1 shown, 0 not).
    pub const LAYER_A_SHOWN: usize = 544;
    pub const LAYER_B_SHOWN: usize = 548;
    /// The dirt level's ends.
    pub const DIRT_LOW: usize = 700;
    pub const DIRT_HIGH: usize = 704;
    /// The tyres' dirt ends.
    pub const TYRE_DIRT_LOW: usize = 908;
    pub const TYRE_DIRT_HIGH: usize = 912;
    /// The coordinates' scale of the second set (`uv1` times this).
    pub const UV_SCALE: usize = 956;
}

/// The words most live paint records hold (MEASURED: the commonest value
/// of each word over the 72,555 live paint records of the memory dump;
/// stand-ins for what the title's writer puts there, not traced), but for
/// the wear layers' scale and bias: those the writer makes per slot from
/// the slot's wear preset and wear level (feed 76 §10.4, the preset
/// record's conversion OPEN), so the stand-in is no wear at all, both
/// zero (no mask shows through: INFERRED as the neutral choice, rather
/// than one live slot's wear on every slot).
const LIVE_PAINT_WORDS: [(usize, u32); 18] = [
    (paint_offset::GRIME_RED_REMAP, 0xff00_0000),
    (paint_offset::GRIME_GREEN_REMAP, 0xd800_0000),
    (paint_offset::LAYER_B_SCALE, NO_WEAR),
    (paint_offset::LAYER_B_BIAS, NO_WEAR),
    (paint_offset::LAYER_B_SHARPNESS, 0x00ff_ffff),
    (paint_offset::LAYER_B_UV, 0x0000_3f12),
    (paint_offset::LAYER_A_SCALE, NO_WEAR),
    (paint_offset::LAYER_A_BIAS, NO_WEAR),
    (paint_offset::LAYER_A_SHARPNESS, 0x00e5_e5e5),
    (paint_offset::LAYER_A_UV, 0x0000_4186),
    (paint_offset::EDGE_NORMAL, 0xff00_32b8),
    (paint_offset::PLACE_WEIGHT, 0xb400_0000),
    (paint_offset::LAYER_B_PLACE_REMAP, 0x000c_3f7f),
    (paint_offset::GRIME_SIGNED, 0x7f19_7f0a),
    (paint_offset::LAYER_A_GREEN_PLACE, 0xff00_3333),
    (paint_offset::LAYER_A_RED_BLUE, 0x3333_3333),
    (paint_offset::LAYER_B_THRESHOLD, 0xff00_750a),
    (paint_offset::GRIME_SCALES, 0x4000_2c00),
];

/// A wear layer's scale or bias bytes for no wear (the live records'
/// commonest were `00020304` and `00010104` for layer B, `000d0d0d` and
/// `00080808` for layer A).
const NO_WEAR: u32 = 0;

/// The flag word most coated live paints hold (MEASURED: `876c5e01`,
/// layer A on, the grime routed; the stand-in for a body's paint).
pub const LIVE_PAINT_FLAGS: u32 = 0x876c_5e01;

/// The absorption halves every live paint's three layer records hold
/// (MEASURED: one value each over all 76,269 live paints): sigma 75 a
/// metre in each channel, a depth of a millimetre growing toward
/// grazing angles to 4.7 mm.
const LIVE_ABSORPTION: [u32; LAYERS_A_PAINT] = [0x54b0_54b0, 0x1416_54b0, 0x1d1c_3c00];

/// The wear layers' own colours and metal-roughness words most live
/// records hold (MEASURED: B `ff495138` with the default finish's
/// `deb50000`, A `ff04122c` with `ffa50000`): a grey-brown dirt and a
/// dark worn colour.
const LIVE_LAYER_B: (u32, u32) = (0xff49_5138, 0xdeb5_0000);
const LIVE_LAYER_A: (u32, u32) = (0xff04_122c, 0xffa5_0000);

/// The coat word of an uncoated layer (MEASURED, the commonest).
const NO_COAT: u32 = 0x00b2_1900;
/// The flakes word of a layer without flakes (MEASURED, the commonest).
const NO_FLAKES: u32 = 0x0019_0200;
/// The other words of a layer most live records hold (MEASURED).
const LIVE_LAYER_WORDS: [(usize, u32); 4] = [(layer_offset::LIVERY_HALVES, 0x4b80_51a0), (layer_offset::ADDED_TINT, 0), (layer_offset::EXTRA, 0x0000_0033), (layer_offset::LOBE, 0xff7f_ff00)];

/// A paint's finish: the default config's matte, a gloss under a clear
/// coat, or metallic flakes under it. The title's finish records (feed
/// 73 §1, the paint types `default`, `gloss`, `metallic`) are not traced
/// to these bytes; each finish takes the words the commonest live records
/// of its kind hold (MEASURED; the pairing to a finish INFERRED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Finish {
    /// The `default` config: metal 0, roughness 0.71 to 0.87 (feed 73,
    /// READ), no coat, no flakes.
    #[default]
    Default,
    /// A clear coat of amount 1 and roughness 0 over a roughness fixed at
    /// 0.40 (`016600ff`, `7f330000`: the commonest gloss coat).
    Gloss,
    /// A clear coat of amount 1 and roughness 0 over a roughness fixed at
    /// 0.30, flakes of density 1 and tilt 6/255 (`054c00ff`, `1e000000`,
    /// `000600ff`: the commonest coated paint).
    Metallic,
}

impl Finish {
    /// The metal-roughness, coat and flakes words.
    fn words(self) -> [u32; 3] {
        match self {
            Finish::Default => [DEFAULT_METAL_ROUGHNESS, NO_COAT, NO_FLAKES],
            Finish::Gloss => [0x7f33_0000, 0x0166_00ff, 0x0006_0000],
            Finish::Metallic => [0x1e00_0000, 0x054c_00ff, 0x0006_00ff],
        }
    }

    /// Its name, as the panel and the self-test say it.
    pub fn name(self) -> &'static str {
        match self {
            Finish::Default => "default",
            Finish::Gloss => "gloss",
            Finish::Metallic => "metallic",
        }
    }

    /// The finish named `name`.
    pub fn named(name: &str) -> Option<Finish> {
        [Finish::Default, Finish::Gloss, Finish::Metallic].into_iter().find(|f| f.name() == name)
    }
}

/// The `default` paint config's metal and roughness ends as the layer
/// record holds them: metal 0 to 0, roughness 0.71 to 0.87 (feed 73,
/// READ; MEASURED as `deb50000` on 72,285 live records).
pub const DEFAULT_METAL_ROUGHNESS: u32 = 0xdeb5_0000;

/// A colour as a layer record's rgb bytes: linear light, red first.
pub fn colour_bytes(linear: [f32; 3]) -> u32 {
    let [r, g, b] = linear.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
    0xff00_0000 | b << 16 | g << 8 | r
}

/// One paint's choice: its colour (linear), its finish, how worn it is,
/// and the words the title's writer makes from the vehicle metadata's
/// records where those are known ([`Written`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PaintChoice {
    pub colour: [f32; 3],
    /// The finish, where the paint type's record is not known.
    pub finish: Finish,
    /// How much wear layer A shows, 0 to 1: raises the layer's scale bytes
    /// from the live records' toward 255 (a stand-in for the per-slot wear
    /// the title's writer takes from the wear preset; not traced).
    pub wear: f32,
    pub written: Written,
}

/// A paint's layer words as the title's writer makes them from the
/// vehicle metadata's records (`writer`; feed 76 §10.3), each where its
/// record is known: the stand-ins fill the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Written {
    /// +16 and +20 of the base (the palette record's colour, row and
    /// layer), of wear layer B (the palette's wear-B colour set), of wear
    /// layer A (the material's palette record's). The base's own colour is
    /// the picked colour all the same (the preset's palette colour unless
    /// changed in the panel).
    pub colours: [Option<[u32; 2]>; LAYERS_A_PAINT],
    /// +32 of every layer: the specular (pearl) colour, linear.
    pub specular: Option<u32>,
    /// The paint type's absorption (+12 of each layer) and +60 to +72.
    pub paint_type: Option<([u32; LAYERS_A_PAINT], [u32; 4])>,
    /// +24 and +28 of the base and of wear layer A (the material's
    /// roughness sets).
    pub roughness: [Option<[u32; 2]>; 2],
    /// +36 to +56: the material's two flake records' words, row 0 (the
    /// base's and wear layer B's) then row 1 (wear layer A's).
    pub flakes: Option<[[u32; 6]; 2]>,
}

/// A paint record: 100 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaintRecord(pub [u8; PAINT_BYTES]);

impl PaintRecord {
    /// A record holding the live records' commonest words, with `flags`.
    pub fn live(flags: u32) -> PaintRecord {
        let mut record = PaintRecord([0; PAINT_BYTES]);
        for (offset, word) in LIVE_PAINT_WORDS {
            record.set(offset, word);
        }
        record.set(paint_offset::FLAGS, flags);
        record
    }

    /// The record of `choice`: the live words, wear layer A's scale raised
    /// by its wear.
    pub fn of(choice: &PaintChoice) -> PaintRecord {
        let mut record = PaintRecord::live(LIVE_PAINT_FLAGS);
        let live = record.word(paint_offset::LAYER_A_SCALE);
        let raised = |shift: u32| {
            let byte = (live >> shift) & 0xff;
            let up = byte as f32 + (255.0 - byte as f32) * choice.wear.clamp(0.0, 1.0);
            (up.round() as u32) << shift
        };
        record.set(paint_offset::LAYER_A_SCALE, raised(0) | raised(8) | raised(16));
        record
    }

    pub fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|k| self.0[offset + k]))
    }

    pub fn set(&mut self, offset: usize, word: u32) {
        self.0[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// A layer record: 76 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerRecord(pub [u8; LAYER_BYTES]);

impl LayerRecord {
    /// A record holding the live records' commonest words and the
    /// absorption half of layer `k`.
    fn live(k: usize) -> LayerRecord {
        let mut record = LayerRecord([0; LAYER_BYTES]);
        for (offset, word) in LIVE_LAYER_WORDS {
            record.set(offset, word);
        }
        record.set(layer_offset::ABSORPTION, LIVE_ABSORPTION[k]);
        record.set(layer_offset::COAT, NO_COAT);
        record.set(layer_offset::FLAKES, NO_FLAKES);
        record
    }

    /// The three layer records of `choice`: the base in its colour and
    /// finish, the wear layers in the live records' colours.
    pub fn of(choice: &PaintChoice) -> [LayerRecord; LAYERS_A_PAINT] {
        let colour = colour_bytes(choice.colour);
        let [metal_roughness, coat, flakes] = choice.finish.words();
        let mut base = LayerRecord::live(BASE_LAYER);
        base.set(layer_offset::OWN_COLOUR, colour);
        base.set(layer_offset::METAL_ROUGHNESS, metal_roughness);
        base.set(layer_offset::COAT, coat);
        base.set(layer_offset::FLAKES, flakes);
        let mut layer_b = LayerRecord::live(WEAR_LAYER_B);
        layer_b.set(layer_offset::OWN_COLOUR, LIVE_LAYER_B.0);
        layer_b.set(layer_offset::METAL_ROUGHNESS, LIVE_LAYER_B.1);
        let mut layer_a = LayerRecord::live(WEAR_LAYER_A);
        layer_a.set(layer_offset::OWN_COLOUR, LIVE_LAYER_A.0);
        layer_a.set(layer_offset::METAL_ROUGHNESS, LIVE_LAYER_A.1);
        let mut layers = [base, layer_b, layer_a];
        // +4: the paint's colour in all three (READ).
        for layer in &mut layers {
            layer.set(layer_offset::RAMP_COLOUR, colour);
        }
        written_over(&mut layers, &choice.written);
        layers[BASE_LAYER].set(layer_offset::OWN_COLOUR, colour);
        layers
    }

    pub fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|k| self.0[offset + k]))
    }

    pub fn set(&mut self, offset: usize, word: u32) {
        self.0[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// The writer's words over the stand-ins, where they are known (feed 76
/// §10.3: wear layer B's metal and roughness are always the default
/// config's; its paint type's, specular's and first flake row's words are
/// the base's).
fn written_over(layers: &mut [LayerRecord; LAYERS_A_PAINT], written: &Written) {
    for (layer, colour) in layers.iter_mut().zip(written.colours) {
        if let Some([own, palette]) = colour {
            layer.set(layer_offset::OWN_COLOUR, own);
            layer.set(layer_offset::PALETTE, palette);
        }
    }
    for (k, layer) in layers.iter_mut().enumerate() {
        if let Some(specular) = written.specular {
            layer.set(layer_offset::ADDED_TINT, specular & 0x00ff_ffff);
        }
        if let Some((absorption, words)) = written.paint_type {
            layer.set(layer_offset::ABSORPTION, absorption[k]);
            for (n, word) in words.into_iter().enumerate() {
                layer.set(layer_offset::COAT + 4 * n, word);
            }
        }
        if let Some(rows) = written.flakes {
            let row = rows[usize::from(k == WEAR_LAYER_A)];
            for (n, word) in row.into_iter().enumerate() {
                layer.set(layer_offset::FLAKE_RECORDS + 4 * n, word);
            }
        }
    }
    for (k, roughness) in [BASE_LAYER, WEAR_LAYER_A].into_iter().zip(written.roughness) {
        if let Some([metal_roughness, shift]) = roughness {
            layers[k].set(layer_offset::METAL_ROUGHNESS, metal_roughness);
            layers[k].set(layer_offset::SHIFT, shift);
        }
    }
    if written != &Written::default() {
        layers[WEAR_LAYER_B].set(layer_offset::METAL_ROUGHNESS, writer::WEAR_B_METAL_ROUGHNESS);
        layers[WEAR_LAYER_B].set(layer_offset::SHIFT, 0);
    }
}

/// A draw's slot map: 260 words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotMap(pub [u32; SLOT_MAP_WORDS]);

impl SlotMap {
    /// A map giving every alpha `slot`, the vehicle's paints starting at
    /// `first`.
    pub fn uniform(slot: u32, first: u32) -> SlotMap {
        let mut words = [slot; SLOT_MAP_WORDS];
        words[SLOT_MAP_FIRST_PAINT..].fill(0);
        words[SLOT_MAP_FIRST_PAINT] = first;
        SlotMap(words)
    }

    /// This map with the cabin's part ids sent to the cabin's paints
    /// ([`cabin::cabin_of`]), the rest as they were.
    pub fn with_cabin(mut self) -> SlotMap {
        for part in 0..=255u8 {
            match cabin::cabin_of(part) {
                Some(cabin::Cabin::Trim) => self.0[usize::from(part)] = PaintUse::CabinTrim as u32,
                Some(cabin::Cabin::Textile) => self.0[usize::from(part)] = PaintUse::CabinTextile as u32,
                None => {}
            }
        }
        self
    }

    /// The paint a vertex whose first colour stream's alpha is `alpha`
    /// (0 to 1) takes, as the title's programs find it.
    pub fn paint(&self, alpha: f32) -> u32 {
        let slot = self.0[(alpha.clamp(0.0, 1.0) * 255.0).round() as usize];
        let slot = if slot < 256 { slot } else { 0 };
        self.0[SLOT_MAP_FIRST_PAINT] + slot
    }
}

/// The vehicle record: 1,580 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VehicleRecord(pub [u8; VEHICLE_BYTES]);

/// The vehicle record's floats most live vehicles hold (MEASURED over
/// the 422 live vehicle records of the memory dump: 409 to 421 of them
/// hold these values; the dirt amount and level are the view's).
const LIVE_VEHICLE_FLOATS: [(usize, f32); 22] = [
    (vehicle_offset::COAT_LOSS, 0.75),
    (vehicle_offset::GRIME_STRENGTH, 1.0),
    (vehicle_offset::FLAKE_FADE_EXPONENT, 1.0),
    (vehicle_offset::DIRT_ROUGHNESS, 1.0),
    (vehicle_offset::DIRT_COLOUR, 0.1216),
    (vehicle_offset::DIRT_COLOUR + 4, 0.1176),
    (vehicle_offset::DIRT_COLOUR + 8, 0.1137),
    (vehicle_offset::DISC_GLOW_DAY, 0.35),
    (vehicle_offset::DISC_GLOW_NIGHT, 100.0),
    (vehicle_offset::DIRT_WEIGHTS[0], 0.25),
    (vehicle_offset::DIRT_SECOND, 0.25),
    (vehicle_offset::DIRT_UV_SCALE, 4.987),
    (vehicle_offset::TYRE_DIRT_UV_SCALE, 4.025),
    (vehicle_offset::DIRT_LEVEL, 1.0),
    (vehicle_offset::LAYER_A_SHOWN, 1.0),
    (vehicle_offset::LAYER_B_SHOWN, 1.0),
    (vehicle_offset::DIRT_LOW, 0.0),
    (vehicle_offset::DIRT_HIGH, 1.0),
    (vehicle_offset::TYRE_DIRT_LOW, 0.1119),
    (vehicle_offset::TYRE_DIRT_HIGH, 1.0),
    (vehicle_offset::UV_SCALE, 2.0),
    (vehicle_offset::TYRE_DIRT_BANDS, 0.25),
];

impl VehicleRecord {
    /// A record of the live vehicles' commonest values, with `dirt`, from
    /// 0 to 1, its dirt amount and the dirt layers' weights (the title's
    /// live amounts run 0.02 to 0.2; the view's dirt control stands in
    /// for the vehicle's dirt state, which the title's writer sets).
    pub fn live(dirt: f32) -> VehicleRecord {
        let mut record = VehicleRecord([0; VEHICLE_BYTES]);
        for (offset, value) in LIVE_VEHICLE_FLOATS {
            record.set(offset, value);
        }
        let dirt = dirt.clamp(0.0, 1.0);
        record.set(vehicle_offset::DIRT_AMOUNT, dirt);
        record.set(vehicle_offset::DIRT_WEIGHTS[0], dirt);
        record.set(vehicle_offset::DIRT_SECOND, dirt);
        record
    }

    pub fn float(&self, offset: usize) -> f32 {
        f32::from_le_bytes(std::array::from_fn(|k| self.0[offset + k]))
    }

    pub fn set(&mut self, offset: usize, value: f32) {
        self.0[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// What a part of a vehicle takes its paint as, while the title's alpha
/// to part map is not known (feed 75 §0: the draw's slot map, filled by
/// the CPU from the vehicle's parts; not traced): each use is a slot of
/// the vehicle's paints and a slot map that gives it to every alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaintUse {
    Primary = 0,
    Secondary = 1,
    /// Trim: the dark plastic the live trim records mostly hold.
    Trim = 2,
    /// A rim: the default finish in a light metal.
    Rim = 3,
    /// A tyre: a black rubber.
    Tyre = 4,
    /// A window: its record's window tint.
    Glass = 5,
    /// The cabin's hard trim and its textiles ([`cabin`]): the body's
    /// maps send the interior parts to them.
    CabinTrim = 6,
    CabinTextile = 7,
}

impl PaintUse {
    pub const ALL: [PaintUse; 8] = [
        PaintUse::Primary,
        PaintUse::Secondary,
        PaintUse::Trim,
        PaintUse::Rim,
        PaintUse::Tyre,
        PaintUse::Glass,
        PaintUse::CabinTrim,
        PaintUse::CabinTextile,
    ];

    /// Whether a draw of this use is the body's (its materials carry the
    /// cabin's vertices, feed 77 §9.1).
    fn carries_cabin(self) -> bool {
        matches!(self, PaintUse::Primary | PaintUse::Secondary | PaintUse::Trim)
    }
}

/// The window tint a vehicle's glass takes where its preset names none
/// or a clear one (absorbed colour 0, which sends the program to the
/// material's own lookup texture, not read here): the lightest grey the
/// live records hold (MEASURED `00030303`; a stand-in).
pub const CLEAR_WINDOW_TINT: u32 = 0x0003_0303;

/// The colours of the uses with no picked colour (linear; stand-ins, by
/// look): trim near black, a rim light grey metal, a tyre black.
const TRIM_COLOUR: [f32; 3] = [0.012, 0.012, 0.013];
const RIM_COLOUR: [f32; 3] = [0.6, 0.6, 0.58];
const TYRE_COLOUR: [f32; 3] = [0.018, 0.018, 0.018];
/// A rim's metal-roughness word: metal 1, roughness 0.2 to 0.4 (a
/// stand-in by look).
const RIM_METAL_ROUGHNESS: u32 = 0x6633_ffff;

/// A vehicle's records for the GPU: its record, one paint (with its
/// three layers) and one slot map per use ([`PaintUse`]).
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleRecords {
    pub vehicle: VehicleRecord,
    pub paints: Vec<PaintRecord>,
    pub layers: Vec<[LayerRecord; LAYERS_A_PAINT]>,
    pub slot_maps: Vec<SlotMap>,
}

/// Words of the GPU buffer's header ([`VehicleRecords::words`]).
pub const HEADER_WORDS: usize = 4;

impl VehicleRecords {
    /// The records of a vehicle painted `primary` and `secondary`, its
    /// dirt `dirt` (0 to 1), its windows tinted `window_tint` (a tint
    /// colour record's absorbed colour word; 0 the clear stand-in).
    pub fn new(primary: &PaintChoice, secondary: &PaintChoice, dirt: f32, window_tint: u32) -> VehicleRecords {
        let mut records = VehicleRecords { vehicle: VehicleRecord::live(dirt), paints: Vec::new(), layers: Vec::new(), slot_maps: Vec::new() };
        for paint_use in PaintUse::ALL {
            let cabin = match paint_use {
                PaintUse::CabinTrim => Some(cabin::Cabin::Trim),
                PaintUse::CabinTextile => Some(cabin::Cabin::Textile),
                _ => None,
            };
            if let Some(cabin) = cabin {
                let (paint, layers) = cabin::records(cabin);
                records.paints.push(paint);
                records.layers.push(layers);
                records.slot_maps.push(SlotMap::uniform(paint_use as u32, 0));
                continue;
            }
            let choice = match paint_use {
                PaintUse::Primary => *primary,
                PaintUse::Secondary => *secondary,
                PaintUse::Trim => PaintChoice { colour: TRIM_COLOUR, ..PaintChoice::default() },
                PaintUse::Rim => PaintChoice { colour: RIM_COLOUR, ..PaintChoice::default() },
                PaintUse::Tyre => PaintChoice { colour: TYRE_COLOUR, ..PaintChoice::default() },
                PaintUse::Glass | PaintUse::CabinTrim | PaintUse::CabinTextile => PaintChoice { colour: TRIM_COLOUR, ..PaintChoice::default() },
            };
            let mut layers = LayerRecord::of(&choice);
            if paint_use == PaintUse::Rim {
                layers[BASE_LAYER].set(layer_offset::METAL_ROUGHNESS, RIM_METAL_ROUGHNESS);
            }
            let mut paint = PaintRecord::of(&choice);
            if paint_use == PaintUse::Glass {
                let tint = window_tint & 0x00ff_ffff;
                paint.set(paint_offset::WINDOW_TINT, if tint == 0 { CLEAR_WINDOW_TINT } else { tint });
            }
            records.paints.push(paint);
            records.layers.push(layers);
            let map = SlotMap::uniform(paint_use as u32, 0);
            records.slot_maps.push(if paint_use.carries_cabin() { map.with_cabin() } else { map });
        }
        records
    }

    /// The buffer the GPU reads, as words: a header (the first word of the
    /// slot maps, of the paints, of the layers, and the slot maps' count),
    /// the vehicle record, the slot maps, the paints, the layers (three a
    /// paint, `3 p + k`).
    pub fn words(&self) -> Vec<u32> {
        let as_words = |bytes: &[u8]| bytes.chunks_exact(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect::<Vec<u32>>();
        let first_map = HEADER_WORDS + VEHICLE_BYTES / 4;
        let first_paint = first_map + self.slot_maps.len() * SLOT_MAP_WORDS;
        let first_layer = first_paint + self.paints.len() * PAINT_BYTES / 4;
        let mut words = vec![first_map as u32, first_paint as u32, first_layer as u32, self.slot_maps.len() as u32];
        words.extend(as_words(&self.vehicle.0));
        words.extend(self.slot_maps.iter().flat_map(|m| m.0));
        words.extend(self.paints.iter().flat_map(|p| as_words(&p.0)));
        words.extend(self.layers.iter().flatten().flat_map(|l| as_words(&l.0)));
        words
    }
}

pub mod built;
pub mod cabin;
pub mod writer;

#[cfg(test)]
mod tests;
