//! A made-up dump: a texture database, a shared archive and a model's
//! own archive with texture dictionaries, looked up in order.

use super::*;
use crate::dictionary::tests::{MadeUp, dictionary_image, texel};
use crate::schema::hash;
use crate::synthetic;

/// A dump's folder with a database holding texture 9, `textures.rpf`
/// holding `shared_a` and a small `both`, and `own.rpf` holding a large
/// `both` and `own_only`; the archives scanned into a cache folder.
fn made_up_dump() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let ttdb = dir.path().join("data/ttdb");
    std::fs::create_dir_all(&ttdb).unwrap();
    let texture = synthetic::Texture { x: synthetic::record(4, 4, 1, 0, 28, 1), id: 9, parts: vec![(vec![0x80; 4096], false)] };
    std::fs::write(ttdb.join("t.ttpf"), synthetic::file(&[texture])).unwrap();
    let cache = dir.path().join("cache");
    let archives = [
        ("textures.rpf", [MadeUp { name: "shared_a", side: 16, mips: 1, data: 0 }, MadeUp { name: "both", side: 8, mips: 1, data: 0x1000 }]),
        ("own.rpf", [MadeUp { name: "both", side: 32, mips: 2, data: 0 }, MadeUp { name: "own_only", side: 16, mips: 1, data: 0x2000 }]),
    ];
    for (name, textures) in archives {
        let image = dictionary_image(&textures);
        let bytes = synthetic::archive(&[&image.system, &image.graphics]);
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let index = scan::scan(&cache, &path, &bytes, &mut |_, _| true).unwrap();
        assert_eq!(index.items.len(), 2, "{name}: a page of each segment");
    }
    (dir, cache)
}

/// A reference to texture `id` named `name`.
fn named(id: u64, name: &str) -> TextureRef {
    TextureRef { parameter: 1, id, name_hash: Some(hash(name)) }
}

#[test]
fn a_reference_is_found_in_the_databases_then_its_own_archive_then_the_shared() {
    let (dir, cache) = made_up_dump();
    let (library, failed) = Library::open(dir.path()).unwrap();
    let library = library.with_cache(&cache);
    assert_eq!((library.len(), failed), (1, 0));
    let own = dir.path().join("own.rpf");
    let own = Some(own.as_path());

    // By id first, whatever its name.
    assert_eq!(library.key(&named(9, "both"), own), Some(9));
    assert_eq!(library.found(&named(9, "both"), own), Some(Found::Database));
    // Then by name: the model's own archive before the shared one.
    let both = library.key(&named(2, "both"), own).unwrap();
    assert_eq!(both & DICTIONARY_KEY, DICTIONARY_KEY);
    assert_eq!(library.info(both).map(|i| (i.width, i.mips, i.format)), Some((32, 2, 28)));
    assert_eq!(library.found(&named(2, "both"), own), Some(Found::OwnDictionary));
    let shared_both = library.key(&named(2, "both"), None).unwrap();
    assert_eq!(library.info(shared_both).map(|i| i.width), Some(8));
    assert_eq!(library.found(&named(2, "both"), None), Some(Found::SharedDictionary));
    assert_eq!(library.found(&named(3, "shared_a"), own), Some(Found::SharedDictionary));
    assert!(library.key(&named(4, "own_only"), own).is_some());
    assert_eq!(library.key(&named(4, "own_only"), None), None);
    // Nowhere: an unknown name, or no name and an unknown id.
    assert_eq!(library.key(&named(5, "nowhere"), own), None);
    assert_eq!(library.key(&TextureRef { parameter: 1, id: 6, name_hash: None }, own), None);

    // Decoded by key: the largest mip that fits the side asked for.
    let picture = library.decode(both, 64).unwrap();
    assert_eq!((picture.width, picture.rgba[4 * 3..4 * 4].to_vec()), (32, texel(0, 3, 0).to_vec()));
    assert_eq!(library.decode(both, 16).unwrap().width, 16);
    let by_reference = library.decode_ref(&named(3, "shared_a"), own, 64).unwrap();
    assert_eq!(by_reference.width, 16);
    assert!(library.decode_ref(&named(5, "nowhere"), own, 64).is_err());
    assert!(library.decode(DICTIONARY_KEY | 77 << 32, 64).is_err());
}

#[test]
fn without_a_scan_index_an_archive_holds_no_dictionaries() {
    let (dir, _) = made_up_dump();
    let (library, _) = Library::open(dir.path()).unwrap();
    let elsewhere = dir.path().join("another cache");
    let library = library.with_cache(&elsewhere);
    let own = dir.path().join("own.rpf");
    assert_eq!(library.key(&named(2, "both"), Some(&own)), None);
    assert_eq!(library.key(&named(9, "both"), Some(&own)), Some(9));
}

#[test]
fn the_mip_for_a_side_is_the_largest_that_fits() {
    assert_eq!(mip_for_side(256, 128, 0..9, 512), 0);
    assert_eq!(mip_for_side(256, 128, 0..9, 64), 2);
    assert_eq!(mip_for_side(256, 128, 0..3, 16), 2);
    assert_eq!(mip_for_side(256, 128, 2..9, 512), 2);
}
