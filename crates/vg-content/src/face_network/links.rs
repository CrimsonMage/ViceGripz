//! A network head's vertex links: which graph point moves each vertex
//! (the evaluator's feed, section 1d; the title's
//! `CS_ComputeBlendshapeMappings` and `..HSSGraphOutputExtract`).
//!
//! The links ride in the head's bone stream (slot 8 of its vertex block,
//! [`crate::mesh::slot::BONES`], tag 0x8c: four 32-bit words a vertex,
//! the bones in each word's low 12 bits). In a network head every record
//! ends in the byte [`MARKER`], and the words' upper halves carry three
//! numbers ([`Link`]): A, the graph point + 1 ([`NONE`]: no point); B,
//! the welded position + 1 (up to five vertices share one, and all of
//! them one A); C, a permutation of the vertices (the canonical vertex
//! number + 1: the same in heads of one topology, whose meshlet orders
//! differ). The other fields (the low halves, three bytes) are the
//! bones, kept as stored.
//!
//! The title writes, per welded position, its rest position plus the
//! graph's translation of point A - 1 (the graph's output read as three
//! halves a point), re-quantised as the mesh's positions; so each vertex
//! moves by its point's translation ([`vertex_moves`]). The identity
//! offset it can add (from a table read at C - 1; the `.#fid`'s records
//! are in neither A, B nor C order) is left off: its table's order is
//! not known.

/// Bytes of one record.
pub const RECORD_SIZE: usize = 16;
/// The byte a network head's records end in (the marker the title's
/// mapping program tests).
pub const MARKER: u8 = 0xb6;
const MARKER_AT: usize = 15;
/// Where the record holds A (graph point + 1), B (welded position + 1)
/// and C (canonical vertex + 1), each a `u16`.
const POINT_AT: usize = 2;
const WELDED_AT: usize = 6;
const CANONICAL_AT: usize = 10;
/// The A of a vertex no graph point moves.
pub const NONE: u16 = 0xffff;
/// The bone stream's tag (four words a vertex).
const BONE_WORDS: u8 = 0x8c;

/// One vertex's link record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// The record as stored.
    pub raw: [u8; RECORD_SIZE],
}

fn u16_at(raw: &[u8; RECORD_SIZE], at: usize) -> u16 {
    u16::from_le_bytes([raw[at], raw[at + 1]])
}

impl Link {
    /// The graph point that moves the vertex (A - 1), if any.
    pub fn point(&self) -> Option<u32> {
        match u16_at(&self.raw, POINT_AT) {
            0 | NONE => None,
            a => Some(u32::from(a) - 1),
        }
    }

    /// The vertex's welded position (B - 1).
    pub fn welded(&self) -> Option<u32> {
        u32::from(u16_at(&self.raw, WELDED_AT)).checked_sub(1)
    }

    /// The vertex's canonical number (C - 1).
    pub fn canonical(&self) -> Option<u32> {
        u32::from(u16_at(&self.raw, CANONICAL_AT)).checked_sub(1)
    }
}

/// The links in a bone stream's bytes (16 a vertex); `None` unless every
/// record carries the marker (a head without a network).
pub fn read(stream: &[u8]) -> Option<Vec<Link>> {
    if stream.is_empty() || !stream.len().is_multiple_of(RECORD_SIZE) {
        return None;
    }
    let links: Vec<Link> = stream
        .chunks_exact(RECORD_SIZE)
        .map(|r| Link {
            raw: r.try_into().expect("a whole record"),
        })
        .collect();
    links
        .iter()
        .all(|l| l.raw[MARKER_AT] == MARKER)
        .then_some(links)
}

/// The links of a geometry of `image`: its vertex block's bone stream,
/// where it has the four-word form and carries them.
pub fn of_geometry(
    image: &crate::image::Image,
    geometry: &crate::model::Geometry,
) -> Option<Vec<Link>> {
    let words = geometry.vertices;
    let bytes = image
        .graphics
        .get(words.offset..words.offset.checked_add(words.count.checked_mul(4)?)?)?;
    let block = crate::mesh::Block::read(bytes).ok()?;
    if block.tag(crate::mesh::slot::BONES) != BONE_WORDS {
        return None;
    }
    read(block.slot_bytes(crate::mesh::slot::BONES)?)
}

/// The title's mapping (`CS_ComputeBlendshapeMappings`, READ): for each
/// record `i` with the marker, `mapping[B - 1] = (A - 1) << 16 | i`, as
/// many as the highest B; positions no record names stay 0.
pub fn mapping(links: &[Link]) -> Vec<u32> {
    let size = links
        .iter()
        .filter_map(|l| l.welded())
        .max()
        .map_or(0, |b| b as usize + 1);
    let mut out = vec![0u32; size];
    for (i, link) in links.iter().enumerate() {
        if let Some(welded) = link.welded() {
            let a = u32::from(u16_at(&link.raw, POINT_AT)).wrapping_sub(1);
            out[welded as usize] = a << 16 | i as u32;
        }
    }
    out
}

/// The graph points the links name, ascending, each once.
pub fn points(links: &[Link]) -> Vec<u32> {
    let mut out: Vec<u32> = links.iter().filter_map(Link::point).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Each vertex's move: its point's translation, where `moves[k]` is the
/// translation of point `points[k]`; zero for a vertex no point moves.
pub fn vertex_moves(links: &[Link], points: &[u32], moves: &[[f32; 3]]) -> Vec<[f32; 3]> {
    links
        .iter()
        .map(|l| {
            l.point()
                .and_then(|p| points.binary_search(&p).ok())
                .and_then(|k| moves.get(k).copied())
                .unwrap_or([0.0; 3])
        })
        .collect()
}

/// Writes link records for tests.
#[cfg(test)]
pub(super) mod synthetic {
    use super::*;

    /// A record with A, B and C as stored and the bones `bones`.
    pub fn record(a: u16, b: u16, c: u16, bones: [u16; 3]) -> [u8; RECORD_SIZE] {
        let mut raw = [0u8; RECORD_SIZE];
        for (k, (low, high)) in [(bones[0], a), (bones[1], b), (bones[2], c)]
            .into_iter()
            .enumerate()
        {
            raw[4 * k..4 * k + 2].copy_from_slice(&low.to_le_bytes());
            raw[4 * k + 2..4 * k + 4].copy_from_slice(&high.to_le_bytes());
        }
        raw[MARKER_AT] = MARKER;
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::synthetic::record;
    use super::*;

    #[test]
    fn links_read_and_map_as_the_title_does() {
        let stream: Vec<u8> = [
            record(3, 1, 2, [4, 0, 0]),
            record(NONE, 2, 3, [4, 0, 0]),
            record(3, 1, 1, [5, 0, 0]),
            record(8, 3, 4, [0, 0, 0]),
        ]
        .concat();
        let links = read(&stream).expect("marked");
        assert_eq!(
            links.iter().map(Link::point).collect::<Vec<_>>(),
            vec![Some(2), None, Some(2), Some(7)]
        );
        assert_eq!(links[3].canonical(), Some(3));
        // Two records of position 0: the later one stays, as the title's
        // writes in record order would leave it.
        assert_eq!(
            mapping(&links),
            vec![2 << 16 | 2, 0xfffe << 16 | 1, 7 << 16 | 3]
        );
        assert_eq!(points(&links), vec![2, 7]);
        let moves = vertex_moves(&links, &[2, 7], &[[0.001, 0.0, 0.0], [0.0, 0.0, -0.002]]);
        assert_eq!(
            moves,
            vec![
                [0.001, 0.0, 0.0],
                [0.0; 3],
                [0.001, 0.0, 0.0],
                [0.0, 0.0, -0.002]
            ]
        );
    }

    #[test]
    fn a_bone_stream_without_the_marker_has_no_links() {
        let mut stream = record(1, 1, 1, [0; 3]).to_vec();
        stream.extend_from_slice(&[0u8; RECORD_SIZE]);
        assert!(read(&stream).is_none());
        assert!(read(&stream[..15]).is_none());
        assert!(read(&[]).is_none());
    }
}
