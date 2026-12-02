//! Cube textures read for drawing: the six faces of each mip, as pixels.
//! A cube's faces are slices 0 to 5 of its entry (`TextureFile::decode`),
//! in the order the GPU takes a cube's layers (+x, -x, +y, -y, +z, -z).
//! Only cubes the databases hold are read this way; a dictionary's
//! texture is always flat.

use vg_game::ttpf::Shape;

use crate::Error;
use crate::pixels::Image;
use crate::textures::Library;

/// The faces of a cube's mips: `levels[k]` holds the six faces of the
/// k-th mip read, the largest first, each `size >> k` texels a side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cube {
    /// Texels a side of the largest mip read.
    pub size: u32,
    pub levels: Vec<[Image; 6]>,
}

impl Cube {
    /// Bytes of the faces' pixels.
    pub fn bytes(&self) -> usize {
        self.levels.iter().flat_map(|faces| faces.iter()).map(|face| face.rgba.len()).sum()
    }
}

impl Library {
    /// Whether texture `id` is a cube the databases hold.
    pub fn is_cube(&self, id: u64) -> bool {
        self.find(id).is_some_and(|(_, entry)| entry.shape == Shape::Cube)
    }

    /// The cube `id` as pixels: its largest mip of at most `side` texels a
    /// side (the smallest there is, if all are larger) and every smaller
    /// mip that reads, each as its six faces. A mip a face of which does
    /// not read ends the chain there.
    pub fn decode_cube(&self, id: u64, side: u32) -> Result<Cube, Error> {
        let (file, entry) = self.find(id).ok_or(Error::Unsupported("no such texture".into()))?;
        if entry.shape != Shape::Cube {
            return Err(Error::Unsupported("not a cube".into()));
        }
        let mips = file.plan(entry)?.mips();
        let top = crate::sources::mip_for_side(entry.width, entry.height, mips.clone(), side);
        let mut levels = Vec::new();
        for mip in top..mips.end {
            let faces: Result<Vec<Image>, Error> = (0..6).map(|face| file.decode(entry, mip, face)).collect();
            let Ok(faces) = faces else {
                break;
            };
            let Ok(faces) = <[Image; 6]>::try_from(faces) else {
                break;
            };
            levels.push(faces);
        }
        let first = levels.first().ok_or(Error::Unsupported(format!("mip {top} of the cube cannot be read")))?;
        Ok(Cube { size: first[0].width, levels })
    }
}

#[cfg(test)]
mod tests {
    use crate::textures::Library;
    use crate::textures::tests::cube_file;

    #[test]
    fn a_cube_reads_as_six_faces_per_mip_from_the_side_asked() {
        let (f, id) = cube_file();
        let library = Library::of(vec![crate::textures::TextureFile::open(f.path()).unwrap()]);
        assert!(library.is_cube(id));
        let cube = library.decode_cube(id, 16).unwrap();
        // 64 a side: 16 is mip 2, then mips 3 to 6.
        assert_eq!(cube.size, 16);
        assert_eq!(cube.levels.len(), 5);
        for (k, faces) in cube.levels.iter().enumerate() {
            for (face, image) in faces.iter().enumerate() {
                assert_eq!(image.width, 16 >> k);
                // The synthetic texel: blue is the mip's 40s plus the face.
                assert_eq!(image.rgba[2], (k as u8 + 2) * 40 + face as u8, "mip {k} face {face}");
            }
        }
        assert_eq!(cube.bytes(), (0..5).map(|k| 6 * 4 * (16usize >> k).pow(2)).sum::<usize>());
    }

    #[test]
    fn a_flat_texture_or_none_is_not_read_as_a_cube() {
        let library = Library::of(Vec::new());
        assert!(!library.is_cube(1));
        assert!(library.decode_cube(1, 64).is_err());
    }
}
