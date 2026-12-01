//! Locates editable placement fields in decoded resource records.

use crate::{
    image::{self, Segment},
    schema::{self, kind},
};

use super::ENTITY;

/// Where a map's entity records lie in its system segment, for writing
/// a changed one back: the first record of each block of entities, the
/// records' size, and the fields' offsets in a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// (where the block starts, how many records it has), in the order
    /// the entities are numbered.
    pub blocks: Vec<(usize, usize)>,
    pub size: usize,
    pub position: usize,
    pub rotation: usize,
    pub scale_xy: Option<usize>,
    pub scale_z: Option<usize>,
}

impl Layout {
    pub fn of(system: &[u8]) -> Option<Layout> {
        Self::of_type(system, ENTITY)
    }

    /// Record offsets for the interior instances placed by a map.
    pub fn of_interior_instances(system: &[u8]) -> Option<Layout> {
        Self::of_type(system, "CMloInstanceDef")
    }

    fn of_type(system: &[u8], type_name: &str) -> Option<Layout> {
        let structs = schema::structs_in(system)?;
        let entity = structs.iter().find(|s| s.name == schema::hash(type_name))?;
        let size = entity.size as usize;
        let blocks = image::blocks_in(system)?
            .iter()
            .filter(|b| b.kind == entity.name && b.segment == Segment::System && size > 0)
            .map(|b| (b.offset, b.size as usize / size))
            .collect();
        Some(Layout {
            blocks,
            size,
            position: entity.offset("position", kind::VEC3)?,
            rotation: entity.offset("rotation", kind::QUATERNION)?,
            scale_xy: entity.offset("scaleXY", kind::F32),
            scale_z: entity.offset("scaleZ", kind::F32),
        })
    }

    /// Where the record of the entity numbered `ordinal` starts.
    pub fn record(&self, ordinal: usize) -> Option<usize> {
        let mut before = 0;
        for &(start, count) in &self.blocks {
            if ordinal < before + count {
                return Some(start + (ordinal - before) * self.size);
            }
            before += count;
        }
        None
    }
}
