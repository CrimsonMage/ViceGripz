//! `census`: what the memory images of an archive are made of, counted by
//! structure: the types of their directories' blocks (by the hash the
//! file gives; no names), how the blocks point at each other, the buffer
//! records, and where position-like numbers lie.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, bail};
use vg_content::image::{self, Block, Image, Segment};
use vg_content::map::Mapped;
use vg_content::scan;

#[derive(Default)]
struct Type {
    blocks: u64,
    bytes: u64,
    smallest: u32,
    largest: u32,
    pointers_out: u64,
    pointers_in: u64,
    /// Types its pointers lead to, with how often.
    targets: BTreeMap<u32, u64>,
    /// Position-like triples of floats at multiples of 16 in its blocks.
    positions: u64,
    /// Turns (four floats of length one, not the null turn) at multiples
    /// of 16, and those with a position-like triple in the 16 bytes
    /// before or after: placements, by their form.
    turns: u64,
    placed: u64,
}

/// Four floats that are a turn (a unit quaternion) other than no turn.
pub fn turn(bytes: &[u8]) -> bool {
    let f = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (Some(x), Some(y), Some(z), Some(w)) = (f(0), f(4), f(8), f(12)) else {
        return false;
    };
    let length = x * x + y * y + z * z + w * w;
    (length - 1.0).abs() < 1e-3 && [x, y, z, w].iter().all(|c| c.abs() < 0.9999)
}

#[derive(Default)]
struct Census {
    images: u64,
    skipped: u64,
    with_directory: u64,
    with_blocks: u64,
    pointers: (u64, u64),
    types: BTreeMap<u32, Type>,
    /// By (element size, kind, format): records, elements.
    buffers: BTreeMap<(u16, u16, u32), (u64, u64)>,
    /// Positions of the type asked for.
    points: Vec<[f32; 3]>,
    /// Buffers of 4-byte elements read as vertices: buffers, vertices.
    vertex_buffers: (u64, u64),
    /// Those not read, by reason.
    refused: BTreeMap<vg_content::mesh::Refusal, u64>,
    /// Images with at least one vertex buffer.
    with_vertices: u64,
    /// Meshes (a meshlet group with its vertex block), groups without a
    /// block.
    meshes: (u64, u64),
    /// Sums over the meshes: triangles, degenerate ones, edges, edges
    /// shared by exactly two triangles.
    sound: [u64; 4],
    /// Meshes by their mean edge length over their box's diagonal, in
    /// tenths (the last: one or more).
    edge_lengths: [u64; 11],
}

/// Three floats that could be a place in a world: finite, within some
/// tens of kilometres, not near the origin, not whole numbers.
pub fn position(bytes: &[u8]) -> Option<[f32; 3]> {
    let f = |at: usize| Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let p = [f(0)?, f(4)?, f(8)?];
    let plausible = p.iter().all(|v| v.is_finite())
        && p[0].abs() < 16000.0
        && p[1].abs() < 16000.0
        && p[2].abs() < 4000.0
        && (p[0].abs() > 8.0 || p[1].abs() > 8.0)
        && (p[0].fract() != 0.0 || p[1].fract() != 0.0);
    plausible.then_some(p)
}

fn block_of(blocks: &[Block], offset: usize) -> Option<&Block> {
    let at = blocks
        .partition_point(|b| b.offset <= offset)
        .checked_sub(1)?;
    let b = &blocks[at];
    (offset < b.offset + b.size as usize).then_some(b)
}

impl Census {
    fn add(&mut self, image: &Image, wanted: Option<u32>) {
        self.images += 1;
        let (inside, all) = image.pointers_inside();
        self.pointers = (
            self.pointers.0 + inside as u64,
            self.pointers.1 + all as u64,
        );
        let mut any = false;
        for b in image.buffers() {
            let entry = self
                .buffers
                .entry((b.element, b.kind, b.format))
                .or_default();
            *entry = (entry.0 + 1, entry.1 + u64::from(b.count));
            if b.element != 4 {
                continue;
            }
            match vg_content::mesh::cloud(vg_content::mesh::bytes_of(image, &b)) {
                Ok(cloud) => {
                    any = true;
                    self.vertex_buffers.0 += 1;
                    self.vertex_buffers.1 += cloud.points.len() as u64;
                }
                Err(why) => *self.refused.entry(why).or_default() += 1,
            }
        }
        self.with_vertices += u64::from(any);
        let (meshes, alone) = vg_content::mesh::meshes(image);
        self.meshes = (
            self.meshes.0 + meshes.len() as u64,
            self.meshes.1 + alone as u64,
        );
        for mesh in &meshes {
            let s = vg_content::mesh::soundness(mesh);
            for (sum, n) in
                self.sound
                    .iter_mut()
                    .zip([s.triangles, s.degenerate, s.edges, s.shared_by_two])
            {
                *sum += n;
            }
            self.edge_lengths[((s.edge_over_box * 10.0) as usize).min(10)] += 1;
        }
        self.with_directory += u64::from(image.directory_version().is_some());
        let Some(mut blocks) = image.blocks() else {
            return;
        };
        self.with_blocks += 1;
        // Only blocks of the system segment are looked into.
        blocks.retain(|b| b.segment == Segment::System);
        blocks.sort_by_key(|b| b.offset);
        for b in &blocks {
            let t = self.types.entry(b.kind).or_default();
            t.blocks += 1;
            t.bytes += u64::from(b.size);
            t.smallest = if t.blocks == 1 {
                b.size
            } else {
                t.smallest.min(b.size)
            };
            t.largest = t.largest.max(b.size);
            let bytes = &image.system[b.offset..b.offset + b.size as usize];
            t.positions += bytes.chunks_exact(16).filter_map(position).count() as u64;
            for at in (0..bytes.len() / 16).filter(|&i| turn(&bytes[16 * i..])) {
                t.turns += 1;
                let before = at.checked_sub(1).and_then(|i| position(&bytes[16 * i..]));
                let place = before.or_else(|| position(bytes.get(16 * (at + 1)..)?));
                t.placed += u64::from(place.is_some());
                if let (Some(place), true) = (place, wanted == Some(b.kind)) {
                    self.points.push(place);
                }
            }
        }
        for (at, segment, target) in image.pointers() {
            let Some(from) = block_of(&blocks, at) else {
                continue;
            };
            self.types.entry(from.kind).or_default().pointers_out += 1;
            if segment != Segment::System {
                continue;
            }
            if let Some(to) = block_of(&blocks, target) {
                *self
                    .types
                    .entry(from.kind)
                    .or_default()
                    .targets
                    .entry(to.kind)
                    .or_default() += 1;
                self.types.entry(to.kind).or_default().pointers_in += 1;
            }
        }
    }

    fn text(&self, every: usize) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "memory images     {} (every {every}; {} too large or unreadable)",
            self.images, self.skipped
        );
        let _ = writeln!(
            out,
            "  with a directory {}, block table read on {}",
            self.with_directory, self.with_blocks
        );
        let share = self.pointers.0 as f64 * 100.0 / self.pointers.1.max(1) as f64;
        let _ = writeln!(
            out,
            "  pointers inside their segment {} of {} ({share:.2}%)",
            self.pointers.0, self.pointers.1
        );
        let _ = writeln!(
            out,
            "buffer records by element size, kind, format: records, elements"
        );
        for ((element, kind, format), (records, elements)) in &self.buffers {
            let _ = writeln!(
                out,
                "  {element:>3} B  kind {kind:<3} format {format:#010x}  {records:>9}  {elements:>12}"
            );
        }
        let _ = writeln!(
            out,
            "vertex buffers read: {} ({} vertices) in {} images; 4-byte buffers not read as vertices: {:?}",
            self.vertex_buffers.0, self.vertex_buffers.1, self.with_vertices, self.refused
        );
        let _ = writeln!(
            out,
            "meshes: {} (groups without a vertex block: {}); triangles {}, degenerate {}, edges {}, shared by exactly two triangles {}",
            self.meshes.0,
            self.meshes.1,
            self.sound[0],
            self.sound[1],
            self.sound[2],
            self.sound[3]
        );
        let _ = writeln!(
            out,
            "  meshes by mean edge length over box diagonal, in tenths: {:?}",
            self.edge_lengths
        );
        let _ = writeln!(out, "block types: {}", self.types.len());
        let _ = writeln!(
            out,
            "  type      blocks        bytes  size min..max   pointers out / in   position-like  turns / with a place  points to (type x times)"
        );
        let mut types: Vec<_> = self.types.iter().collect();
        types.sort_by_key(|(_, t)| std::cmp::Reverse(t.blocks));
        for (kind, t) in types {
            let mut targets: Vec<_> = t.targets.iter().collect();
            targets.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
            let targets: Vec<String> = targets
                .iter()
                .take(4)
                .map(|(k, n)| format!("{k:08x} x{n}"))
                .collect();
            let _ = writeln!(
                out,
                "  {kind:08x} {:>8} {:>12}  {:>6}..{:<8} {:>9} / {:<9} {:>9}  {:>8} / {:<8} {}",
                t.blocks,
                t.bytes,
                t.smallest,
                t.largest,
                t.pointers_out,
                t.pointers_in,
                t.positions,
                t.turns,
                t.placed,
                targets.join(", ")
            );
        }
        out
    }
}

pub struct Options<'a> {
    pub every: usize,
    /// A block type whose placements (a turn beside a position-like
    /// triple) are plotted.
    pub positions: Option<u32>,
    /// Where the plot goes (PNG, outside the repository).
    pub out: Option<&'a Path>,
}

fn census(file: &Path, cache: &Path, o: &Options) -> Result<Census> {
    let Some(index) = scan::load(cache, file)? else {
        bail!(
            "{}: not scanned yet; run `vicegripz scan` on it first",
            file.display()
        );
    };
    let mapped = Mapped::open(file)?;
    let mut census = Census::default();
    let starts = (0..index.items.len()).filter(|&i| image::group(&index.items, i).is_some());
    for at in starts.step_by(o.every.max(1)) {
        match image::load(mapped.bytes(), &index.items, at) {
            Ok(image) => census.add(&image, o.positions),
            Err(_) => census.skipped += 1,
        }
    }
    Ok(census)
}

/// A top-down plot of points: x to the right, y up, one dot each. The
/// frame is the middle 98% of the points along each axis, so that a few
/// stray numbers do not shrink the rest to a line.
pub fn plot(points: &[[f32; 3]], side: u32) -> vg_content::pixels::Image {
    let bounds = |axis: usize| {
        let mut values: Vec<f32> = points.iter().map(|p| p[axis]).collect();
        values.sort_by(f32::total_cmp);
        let at = |share: usize| {
            values
                .get(values.len() * share / 100)
                .copied()
                .unwrap_or(0.0)
        };
        (at(1), at(99))
    };
    let ((x0, x1), (y0, y1)) = (bounds(0), bounds(1));
    let span = (x1 - x0).max(y1 - y0).max(1e-6);
    let mut rgba = vec![255u8; (side * side * 4) as usize];
    let inside = |p: &&[f32; 3]| (x0..=x1).contains(&p[0]) && (y0..=y1).contains(&p[1]);
    for p in points.iter().filter(inside) {
        let x = ((p[0] - x0) / span * (side - 1) as f32) as u32;
        let y = side - 1 - ((p[1] - y0) / span * (side - 1) as f32) as u32;
        let at = ((y.min(side - 1) * side + x.min(side - 1)) * 4) as usize;
        rgba[at..at + 3].copy_from_slice(&[0, 0, 0]);
    }
    vg_content::pixels::Image {
        width: side,
        height: side,
        rgba,
    }
}

/// Counts the memory images of an archive; the text is kept in the cache
/// folder beside the archive's index and shown from there the next time.
pub fn run(file: &Path, cache: &Path, o: &Options) -> Result<()> {
    let kept = scan::index_path(cache, file).with_extension(format!("census-{}.txt", o.every));
    if o.positions.is_none()
        && let Ok(text) = std::fs::read_to_string(&kept)
    {
        print!("{text}");
        return Ok(());
    }
    let census = census(file, cache, o)?;
    let text = census.text(o.every);
    print!("{text}");
    if o.positions.is_none() {
        std::fs::write(&kept, &text)?;
    }
    if let (Some(kind), Some(out)) = (o.positions, o.out) {
        vg_content::ensure_outside_repo(out)?;
        crate::export::write_png(out, &plot(&census.points, 1024))?;
        println!(
            "{} position-like triples of type {kind:08x} -> {}",
            census.points.len(),
            out.display()
        );
    }
    Ok(())
}

/// The boxes of the vertex blocks of every `every`th memory image of a
/// scanned archive, each with the number of the item its image starts at.
pub fn boxes(file: &Path, cache: &Path, every: usize) -> Result<Vec<(usize, [f32; 3], [f32; 3])>> {
    let Some(index) = scan::load(cache, file)? else {
        bail!(
            "{}: not scanned yet; run `vicegripz scan` on it first",
            file.display()
        );
    };
    let mapped = Mapped::open(file)?;
    let mut out = Vec::new();
    let starts = (0..index.items.len()).filter(|&i| image::group(&index.items, i).is_some());
    for at in starts.step_by(every.max(1)) {
        let Ok(image) = image::load(mapped.bytes(), &index.items, at) else {
            continue;
        };
        for b in image.buffers().iter().filter(|b| b.element == 4) {
            if let Ok((low, high)) =
                vg_content::mesh::bounds(vg_content::mesh::bytes_of(&image, b))
            {
                out.push((at, low, high));
            }
        }
    }
    Ok(out)
}

/// `footprints`: where the meshes of an archive lie, seen from above: a
/// dot at the middle of each mesh's box, and how far the boxes spread.
pub fn footprints(file: &Path, cache: &Path, every: usize, out: &Path) -> Result<()> {
    vg_content::ensure_outside_repo(out)?;
    let boxes = boxes(file, cache, every)?;
    let middles: Vec<[f32; 3]> = boxes
        .iter()
        .map(|(_, low, high)| std::array::from_fn(|a| (low[a] + high[a]) / 2.0))
        .collect();
    let far = middles
        .iter()
        .filter(|m| m[0].abs() > 100.0 || m[1].abs() > 100.0)
        .count();
    let size =
        |(_, low, high): &(usize, [f32; 3], [f32; 3])| (high[0] - low[0]).max(high[1] - low[1]);
    let mut sizes: Vec<f32> = boxes.iter().map(size).collect();
    sizes.sort_by(f32::total_cmp);
    let mut reach: Vec<f32> = middles.iter().map(|m| m[0].abs().max(m[1].abs())).collect();
    reach.sort_by(f32::total_cmp);
    let at = |v: &[f32], share: usize| v.get(v.len() * share / 100).copied().unwrap_or(0.0);
    println!("{} mesh boxes (every {every}th image)", boxes.len());
    println!("  middle farther than 100 from the origin: {far}");
    println!(
        "  distance of the middle from the origin, median {:.1}, 90% {:.1}, 99% {:.1}",
        at(&reach, 50),
        at(&reach, 90),
        at(&reach, 99)
    );
    println!(
        "  box width, median {:.1}, 90% {:.1}, 99% {:.1}",
        at(&sizes, 50),
        at(&sizes, 90),
        at(&sizes, 99)
    );
    crate::export::write_png(out, &plot(&middles, 1024))?;
    println!("  -> {}", out.display());
    Ok(())
}

/// `texture-refs`: how often the ids of the textures under `textures`
/// occur as 8-byte values in the memory images of a scanned archive.
pub fn texture_refs(file: &Path, cache: &Path, textures: &Path, every: usize) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    for path in vg_content::stats::files(textures)? {
        if vg_content::Kind::of_file(&path)? == vg_content::Kind::Textures {
            let opened = vg_content::textures::TextureFile::open(&path)?;
            ids.extend(opened.entries().iter().map(|e| e.id));
        }
    }
    let Some(index) = scan::load(cache, file)? else {
        bail!(
            "{}: not scanned yet; run `vicegripz scan` on it first",
            file.display()
        );
    };
    let mapped = Mapped::open(file)?;
    let (mut images, mut with_hits, mut hits, mut with_meshes, mut meshes_with_hits) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut distinct = std::collections::HashSet::new();
    let starts = (0..index.items.len()).filter(|&i| image::group(&index.items, i).is_some());
    for at in starts.step_by(every.max(1)) {
        let Ok(image) = image::load(mapped.bytes(), &index.items, at) else {
            continue;
        };
        images += 1;
        let found: Vec<u64> = image
            .system
            .chunks_exact(8)
            .map(|w| u64::from_le_bytes(std::array::from_fn(|i| w[i])))
            .filter(|v| ids.contains(v))
            .collect();
        let has_mesh = image.buffers().iter().any(|b| b.element == 4);
        with_meshes += u64::from(has_mesh);
        with_hits += u64::from(!found.is_empty());
        meshes_with_hits += u64::from(has_mesh && !found.is_empty());
        hits += found.len() as u64;
        distinct.extend(found);
    }
    println!(
        "{} texture ids known; {images} memory images read (every {every}th)",
        ids.len()
    );
    println!(
        "  images holding a texture id as an 8-byte value: {with_hits} ({hits} values, {} distinct ids)",
        distinct.len()
    );
    println!(
        "  images with mesh buffers: {with_meshes}, of them with a texture id: {meshes_with_hits}"
    );
    Ok(())
}

/// `footprints --inside`: the position-like float triples (at multiples
/// of 16) inside the system segments of the images that hold meshes,
/// seen from above: would draw a map if such images carry their place.
pub fn places_in_mesh_images(file: &Path, cache: &Path, every: usize, out: &Path) -> Result<()> {
    vg_content::ensure_outside_repo(out)?;
    let Some(index) = scan::load(cache, file)? else {
        bail!(
            "{}: not scanned yet; run `vicegripz scan` on it first",
            file.display()
        );
    };
    let mapped = Mapped::open(file)?;
    let (mut images, mut with, mut points) = (0u64, 0u64, Vec::new());
    let starts = (0..index.items.len()).filter(|&i| image::group(&index.items, i).is_some());
    for at in starts.step_by(every.max(1)) {
        let Ok(image) = image::load(mapped.bytes(), &index.items, at) else {
            continue;
        };
        if !image.buffers().iter().any(|b| b.element == 4) {
            continue;
        }
        images += 1;
        let far = |p: &[f32; 3]| p[0].abs() > 200.0 || p[1].abs() > 200.0;
        let found: Vec<[f32; 3]> = image
            .system
            .chunks_exact(16)
            .filter_map(position)
            .filter(far)
            .collect();
        with += u64::from(!found.is_empty());
        points.extend(found);
    }
    println!(
        "{images} images with meshes (every {every}th image); {with} hold a far position-like triple; {} triples",
        points.len()
    );
    crate::export::write_png(out, &plot(&points, 1024))?;
    println!("  -> {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_told_from_other_numbers() {
        let bytes = |v: [f32; 3]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(
            position(&bytes([1234.5, -87.25, 12.0])),
            Some([1234.5, -87.25, 12.0])
        );
        assert_eq!(position(&bytes([0.5, 0.25, 0.0])), None);
        assert_eq!(position(&bytes([100.0, 200.0, 3.0])), None);
        assert_eq!(position(&bytes([f32::NAN, 20.5, 0.0])), None);
        assert_eq!(position(&bytes([1e9, 20.5, 0.0])), None);
        assert_eq!(position(&[0; 8]), None);
    }

    #[test]
    fn a_plot_puts_points_by_their_x_and_y() {
        let image = plot(&[[0.0, 0.0, 5.0], [10.0, 10.0, 0.0], [10.0, 0.0, 0.0]], 11);
        let dark = |x: u32, y: u32| image.rgba[((y * 11 + x) * 4) as usize] == 0;
        assert!(dark(0, 10) && dark(10, 0) && dark(10, 10));
        assert!(!dark(0, 0) && !dark(5, 5));
        assert_eq!(plot(&[], 4).rgba.len(), 64);
    }

    #[test]
    fn a_census_counts_blocks_pointers_and_buffers() {
        let mut system = vec![0u8; 0x200];
        let put = |bytes: &mut [u8], at: usize, value: u64| {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes())
        };
        system[0x10..0x14].copy_from_slice(b"0DRP");
        system[0x14] = 122;
        put(&mut system, 0x38, image::SYSTEM_BASE + 0x80);
        system[0x4c] = 2;
        put(&mut system, 0x80, 0x1111 | 0x40 << 32);
        put(&mut system, 0x88, image::SYSTEM_BASE + 0x100);
        put(&mut system, 0x90, 0x2222 | 0x40 << 32);
        put(&mut system, 0x98, image::SYSTEM_BASE + 0x140);
        // The first block points at the second, which holds a position.
        put(&mut system, 0x108, image::SYSTEM_BASE + 0x150);
        system[0x140..0x144].copy_from_slice(&1500.5f32.to_le_bytes());
        system[0x144..0x148].copy_from_slice(&(-320.25f32).to_le_bytes());
        let image = Image {
            system,
            graphics: Vec::new(),
        };
        let mut census = Census::default();
        census.add(&image, Some(0x2222));
        assert_eq!((census.images, census.with_blocks), (1, 1));
        let first = &census.types[&0x1111];
        assert_eq!(
            (first.blocks, first.pointers_out, first.targets[&0x2222]),
            (1, 1, 1)
        );
        let second = &census.types[&0x2222];
        assert_eq!((second.pointers_in, second.positions), (1, 1));
        // No turn beside it: counted as a position, not as a placement.
        assert_eq!((second.turns, census.points.len()), (0, 0));
        assert!(turn(&[0.5f32; 4].map(f32::to_le_bytes).concat()));
        assert!(!turn(
            &[0.0f32, 0.0, 0.0, 1.0].map(f32::to_le_bytes).concat()
        ));
        assert!(census.text(1).contains("00001111"));
    }
}
