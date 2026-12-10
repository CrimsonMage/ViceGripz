//! Texture dictionaries made up in memory images, read and decoded.

use super::*;
use crate::image::GRAPHICS_BASE;
use crate::model::synthetic::Builder;
use crate::scan::Kind;
use crate::schema::hash;
use crate::synthetic::zlib_stored;

const RGBA8: u32 = 28;

/// The texel (x, y) of mip `mip`: saying where it is.
pub(crate) fn texel(mip: u32, x: u32, y: u32) -> [u8; 4] {
    [x as u8, y as u8, mip as u8 * 30, 255]
}

/// A made-up texture: its name, size, mips and where its pixels start.
pub(crate) struct MadeUp {
    pub(crate) name: &'static str,
    pub(crate) side: u32,
    pub(crate) mips: u32,
    pub(crate) data: usize,
}

impl MadeUp {
    fn texture(&self) -> DictionaryTexture {
        DictionaryTexture {
            name_hash: hash(self.name),
            name: Some(self.name.to_owned()),
            width: self.side,
            height: self.side,
            depth: 1,
            volume: false,
            mips: self.mips,
            format: RGBA8,
            data: self.data,
        }
    }
}

/// Every mip of `texture` tiled into `graphics` at its place, filled
/// with [`texel`].
fn tile_into(graphics: &mut Vec<u8>, texture: &DictionaryTexture) {
    let layout = texture.layout().unwrap();
    graphics.resize(graphics.len().max(texture.data + layout.size as usize), 0);
    let tiled = &mut graphics[texture.data..texture.data + layout.size as usize];
    for (mip, placed) in layout.mips.iter().enumerate() {
        let mip = mip as u32;
        let linear: Vec<u8> =
            (0..placed.height).flat_map(|y| (0..placed.width).flat_map(move |x| texel(mip, x, y))).collect();
        let row_bytes = placed.width as usize * 4;
        layout.tile(tiled, mip, 0, &linear, row_bytes, linear.len()).unwrap();
    }
}

/// An image whose root is a dictionary of `textures`.
pub(crate) fn dictionary_image(textures: &[MadeUp]) -> crate::image::Image {
    let mut builder = Builder::default();
    let root = builder.reserve(0x40);
    let mut placed = Vec::new();
    for made_up in textures {
        let texture = made_up.texture();
        let at = builder.reserve(0x70);
        builder.put(at + 0x18, &(GRAPHICS_BASE + texture.data as u64).to_le_bytes());
        let record = builder.reserve(8 + made_up.name.len() + 1);
        builder.put(record + 8, made_up.name.as_bytes());
        builder.point(at + 0x30, record);
        for (offset, side) in [(0x38, texture.width), (0x3a, texture.height), (0x3c, 1)] {
            builder.put(at + offset, &(side as u16).to_le_bytes());
        }
        builder.put(at + 0x3e, &[1, RGBA8 as u8, 5, 0, texture.mips as u8]);
        tile_into(&mut builder.graphics, &texture);
        placed.push(at);
    }
    let hashes = builder.reserve(4 * textures.len());
    for (i, made_up) in textures.iter().enumerate() {
        builder.put(hashes + 4 * i, &hash(made_up.name).to_le_bytes());
    }
    builder.point(root + 0x20, hashes);
    let count = (textures.len() as u16).to_le_bytes();
    builder.put(root + 0x28, &count);
    builder.put(root + 0x2a, &count);
    builder.array(root + 0x30, &placed);
    builder.finish()
}

fn two_textures() -> [MadeUp; 2] {
    [
        MadeUp { name: "sign_d", side: 128, mips: 6, data: 0 },
        MadeUp { name: "sign_n", side: 64, mips: 5, data: 0x20000 },
    ]
}

/// An archive's bytes and payloads holding `images`, each a page of its
/// system segment and one of its graphics segment.
fn archive(images: &[crate::image::Image]) -> (Vec<u8>, Vec<Item>) {
    let mut bytes = vec![0u8; 32];
    let mut items = Vec::new();
    let pages = images.iter().flat_map(|image| [(&image.system, Kind::Pages), (&image.graphics, Kind::Binary)]);
    for (page, kind) in pages {
        bytes.resize(bytes.len().next_multiple_of(16), 0);
        let offset = bytes.len() as u64;
        bytes.extend(zlib_stored(page));
        items.push(Item {
            offset,
            size: bytes.len() as u64 - offset,
            unpacked: page.len() as u64,
            count: 1,
            kind,
            packed: true,
            head: [0; 8],
        });
    }
    (bytes, items)
}

#[test]
fn a_dictionary_lists_its_textures_by_name_hash() {
    let image = dictionary_image(&two_textures());
    let textures = read(&image.system).unwrap();
    let expected: Vec<DictionaryTexture> = two_textures().iter().map(MadeUp::texture).collect();
    assert_eq!(textures, expected);
}

#[test]
fn a_dictionary_texture_decodes_every_mip() {
    let image = dictionary_image(&two_textures());
    let textures = read(&image.system).unwrap();
    for mip in 0..5 {
        let decoded = decode(&textures[1], &image.graphics, mip).unwrap();
        let side = 64u32 >> mip;
        assert_eq!((decoded.width, decoded.height), (side, side));
        for (x, y) in [(0, 0), (side - 1, 0), (side / 2, side - 1)] {
            let at = ((y * side + x) * 4) as usize;
            assert_eq!(decoded.rgba[at..at + 4], texel(mip, x, y), "mip {mip} at {x},{y}");
        }
    }
    assert!(decode(&textures[1], &image.graphics, 5).is_err());
    // Pixels that would reach past the graphics segment are refused.
    assert!(matches!(decode(&textures[1], &image.graphics[..0x20800], 0), Err(Error::Corrupt(_))));
}

#[test]
fn a_volume_decodes_slice_by_slice_and_a_flat_texture_is_no_volume() {
    let volume = DictionaryTexture { name_hash: 0, name: None, width: 8, height: 8, depth: 4, volume: true, mips: 2, format: RGBA8, data: 0 };
    let layout = volume.layout().unwrap();
    let mut graphics = vec![0u8; layout.size as usize];
    for (mip, placed) in layout.mips.iter().enumerate() {
        let texel = |x: u32, y: u32, z: u32| [x as u8, y as u8, z as u8, mip as u8];
        let linear: Vec<u8> = (0..placed.depth).flat_map(|z| (0..placed.height).flat_map(move |y| (0..placed.width).flat_map(move |x| texel(x, y, z)))).collect();
        let row = placed.width as usize * 4;
        layout.tile(&mut graphics, mip as u32, 0, &linear, row, row * placed.height as usize).unwrap();
    }
    for mip in 0..2u32 {
        let got = decode_volume(&volume, &graphics, mip).unwrap();
        let (side, depth) = (8 >> mip, 4 >> mip);
        assert_eq!((got.width, got.height, got.depth), (side, side, depth));
        let at = |x: u32, y: u32, z: u32| (((z * side + y) * side + x) * 4) as usize;
        for (x, y, z) in [(0, 0, 0), (side - 1, 1, depth - 1), (2, side - 1, 1)] {
            assert_eq!(got.rgba[at(x, y, z)..at(x, y, z) + 4], [x as u8, y as u8, z as u8, mip as u8], "mip {mip} at {x},{y},{z}");
        }
    }
    // The made-up dictionary's textures are of the flat shape.
    let image = dictionary_image(&two_textures());
    let flat = &read(&image.system).unwrap()[0];
    assert!(!flat.volume);
    assert!(decode_volume(flat, &image.graphics, 0).is_err());
}

#[test]
fn a_dictionary_texture_gives_every_mip_as_rows_of_texels() {
    let image = dictionary_image(&two_textures());
    let textures = read(&image.system).unwrap();
    let plain = decode_bc(&textures[1], &image.graphics).unwrap();
    assert_eq!((plain.format, plain.mips.len()), (RGBA8, 5));
    for (mip, got) in plain.mips.iter().enumerate() {
        let mip = mip as u32;
        let side = 64u32 >> mip;
        assert_eq!((got.level, got.width, got.height, got.row_bytes, got.rows), (mip, side, side, side * 4, side));
        // The same texels the pixel path gives.
        assert_eq!(got.bytes, decode(&textures[1], &image.graphics, mip).unwrap().rgba, "mip {mip}");
    }
}

#[test]
fn a_dictionary_of_drawables_is_not_one_of_textures() {
    let mut builder = Builder::default();
    let root = builder.reserve(0x40);
    let drawable = builder.reserve(0xb0);
    builder.drawable(drawable, "a_thing.#dr", &[], &[]);
    let hashes = builder.reserve(4);
    builder.put(hashes, &7u32.to_le_bytes());
    builder.point(root + 0x20, hashes);
    builder.put(root + 0x28, &[1, 0, 1, 0]);
    builder.array(root + 0x30, &[drawable]);
    assert_eq!(read(&builder.finish().system), None);
}

#[test]
fn of_two_copies_of_a_dictionary_the_larger_texture_stays() {
    let small = [MadeUp { name: "sign_d", side: 4, mips: 1, data: 0 }];
    let full = [MadeUp { name: "sign_d", side: 128, mips: 6, data: 0 }];
    let mut dictionaries = Dictionaries::default();
    dictionaries.add(3, &small.iter().map(MadeUp::texture).collect::<Vec<_>>());
    dictionaries.add(5, &full.iter().map(MadeUp::texture).collect::<Vec<_>>());
    dictionaries.add(7, &small.iter().map(MadeUp::texture).collect::<Vec<_>>());
    assert_eq!((dictionaries.len(), dictionaries.images()), (1, 3));
    let kept = dictionaries.get(hash("sign_d")).unwrap();
    assert_eq!((kept.image, kept.width, kept.mips), (5, 128, 6));
    // Made again from what it keeps, it is the same.
    let again = Dictionaries::of(dictionaries.iter().map(|(h, p)| (h, *p)), 3);
    assert_eq!(again, dictionaries);
}

#[test]
fn an_archive_is_scanned_for_its_dictionaries_and_a_texture_decodes_from_it() {
    let small = dictionary_image(&[MadeUp { name: "sign_d", side: 8, mips: 1, data: 0 }]);
    let full = dictionary_image(&two_textures());
    let (bytes, items) = archive(&[small, full]);
    let found = Dictionaries::scan(&bytes, &items);
    assert_eq!((found.images(), found.len()), (2, 2));
    assert_eq!(found.get(hash("sign_d")).map(|p| (p.image, p.width)), Some((2, 128)));
    let picture = found.decode(&bytes, &items, hash("sign_n"), 1).unwrap();
    assert_eq!((picture.width, picture.rgba[4 * 3..4 * 4].to_vec()), (32, texel(1, 3, 0).to_vec()));
    assert!(found.decode(&bytes, &items, hash("missing"), 0).is_err());
}

#[test]
fn what_a_pass_found_is_kept_and_read_back() {
    let (bytes, items) = archive(&[dictionary_image(&two_textures())]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("textures.rpf");
    std::fs::write(&path, &bytes).unwrap();
    let cache = dir.path().join("cache");
    assert_eq!(load(&cache, &path, items.len()).unwrap(), None);
    let found = kept(&cache, &path, &bytes, &items);
    assert_eq!(found.len(), 2);
    assert_eq!(load(&cache, &path, items.len()).unwrap(), Some(found.clone()));
    // Asked again, it is read back the same.
    assert_eq!(kept(&cache, &path, &bytes, &items), found);
    // Another list of payloads is another archive.
    assert_eq!(load(&cache, &path, items.len() + 1).unwrap(), None);
}

#[test]
fn only_a_root_of_a_dictionary_form_is_looked_into() {
    let image = dictionary_image(&two_textures());
    assert!(dictionary_shaped(&image.system[..ROOT]));
    let mut other = image.system[..ROOT].to_vec();
    other[0x38] = 1;
    assert!(!dictionary_shaped(&other), "arrays of two counts");
    assert!(!dictionary_shaped(&[0; ROOT]));
    assert!(!dictionary_shaped(&image.system[..0x30]), "too short");
}

#[test]
fn a_dictionary_whose_first_entry_is_no_texture_is_passed_over() {
    let image = dictionary_image(&two_textures());
    assert!(first_may_be_texture(&image.system));
    // Its first entry seen only in part: the whole segment must tell.
    let first = crate::model::pointer(&image.system, 0x30).and_then(|values| crate::model::pointer(&image.system, values)).unwrap();
    assert!(first_may_be_texture(&image.system[..first + 8]));
    let mut builder = Builder::default();
    let root = builder.reserve(0x40);
    let drawable = builder.reserve(0xb0);
    builder.drawable(drawable, "a_thing.#dr", &[], &[]);
    let hashes = builder.reserve(4);
    builder.point(root + 0x20, hashes);
    builder.put(root + 0x28, &[1, 0, 1, 0]);
    builder.array(root + 0x30, &[drawable]);
    assert!(!first_may_be_texture(&builder.finish().system));
}

#[test]
fn a_row_held_in_a_models_image_is_copied_out_and_found_by_its_id() {
    // A palette of 8 texels lying as it is at 0x10 of the graphics segment.
    let row: Vec<u8> = (0..8u8).flat_map(|k| [k * 30, 255 - k * 30, k, 255]).collect();
    let mut graphics = vec![0u8; 0x10];
    graphics.extend(&row);
    let texture = DictionaryTexture { name_hash: 0, name: None, width: 8, height: 1, depth: 1, volume: false, mips: 1, format: RGBA8, data: 0x10 };
    let held = in_image(&texture, &graphics, 0xabcd).unwrap();
    assert_eq!((&held.pixels[..], held.texture.data), (&row[..], 0));
    assert_eq!(held.decode().unwrap().rgba, row);
    // Not one row, or past the segment's end: nothing.
    assert!(in_image(&DictionaryTexture { height: 2, ..texture.clone() }, &graphics, 1).is_none());
    assert!(in_image(&texture, &graphics[..0x20], 1).is_none());

    // A library finds it by its id once a model has given it.
    let library = crate::textures::Library::of(Vec::new());
    let reference = crate::model::TextureRef { parameter: 1, id: 0xabcd, name_hash: None };
    assert_eq!(library.key(&reference, None), None);
    library.adopt(&[held]);
    assert_eq!(library.key(&reference, None), Some(0xabcd));
    assert_eq!(library.found(&reference, None), Some(crate::sources::Found::InImage));
    assert_eq!(library.info(0xabcd).map(|i| (i.width, i.height, i.mips)), Some((8, 1, 1)));
    let plain = library.decode_bc(0xabcd, 0).unwrap();
    assert_eq!((plain.mips[0].row_bytes, plain.mips[0].rows, &plain.mips[0].bytes), (32, 1, &row));
    assert_eq!(library.decode(0xabcd, 16).unwrap().rgba, row);

    // Two models' own palettes under one id: each model's under an id of
    // its own (`sources::held_id`, as `scene::drawable_level` gives them),
    // whichever was given first; the same id from another model is not it.
    let held = |model: u32, colour: u8| InImage {
        id: crate::sources::held_id(0x77, model),
        texture: held_texture(),
        pixels: std::sync::Arc::from(vec![colour; 32]),
    };
    let library = crate::textures::Library::of(Vec::new());
    library.adopt(&[held(0x11, 10)]);
    library.adopt(&[held(0x22, 20)]);
    let of_model = |model: u32| crate::model::TextureRef { parameter: 1, id: crate::sources::held_id(0x77, model), name_hash: None };
    let first = library.key(&of_model(0x11), None).unwrap();
    let second = library.key(&of_model(0x22), None).unwrap();
    assert_eq!((library.decode(first, 16).unwrap().rgba[0], library.decode(second, 16).unwrap().rgba[0]), (10, 20));
    assert_eq!(library.key(&of_model(0x33), None), None);
    assert_ne!(crate::sources::held_id(0x77, 0x11) & crate::sources::HELD_KEY, 0);
}

/// A held row of eight RGBA texels (for the tests above).
fn held_texture() -> DictionaryTexture {
    DictionaryTexture { name_hash: 0, name: None, width: 8, height: 1, depth: 1, volume: false, mips: 1, format: 28, data: 0 }
}
