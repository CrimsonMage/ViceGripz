//! The title's physics data files: the surfaces' materials
//! (`common:/data/materials/materials.meta`, XML: a name, friction,
//! elasticity and density per material) and the peds' capsules
//! (`data/pedbounds`, a `PSIN` payload of `data.rpf`), read through the
//! owner's reader of the native tables.
//!
//! The capsule's members are found by the hashes of their names (the
//! names were matched to the file's hashes: `Radius`, `HeadHeight`,
//! `KneeHeight`, `GroundToRootOffset`, `Mass`, `ProbeRadius`), the record
//! by its `Name` (`standard_male`).

use std::path::Path;

use crate::pso::Pso;
use crate::rpf9::Reader;
use crate::schema::{hash, kind};

/// The materials file, as the native table names it.
const MATERIALS: &str = "data/materials/materials.meta";
/// The peds' capsules file.
const PED_BOUNDS: &str = "data/pedbounds";

/// One surface material.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Its name (`DEFAULT`, `TERRAIN_ROCK_HARD` ...).
    pub name: String,
    pub friction: f32,
    pub elasticity: f32,
    /// Kilograms per cubic metre.
    pub density: f32,
}

/// The materials of `xml` (a `MaterialDataList`), in its order.
pub fn materials_of(xml: &str) -> Vec<Material> {
    let value = |item: &str, tag: &str| -> Option<f32> {
        let at = item.find(&format!("<{tag} value=\""))? + tag.len() + 9;
        item[at..].split('"').next()?.parse().ok()
    };
    xml.split("<Item>")
        .skip(1)
        .filter_map(|item| {
            let name = item.split("<name>").nth(1)?.split("</name>").next()?.trim().to_owned();
            Some(Material { name, friction: value(item, "friction")?, elasticity: value(item, "elasticity")?, density: value(item, "density")? })
        })
        .collect()
}

/// A ped's capsule, in metres and kilograms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PedCapsule {
    pub radius: f32,
    /// The top of the head above the root.
    pub head_height: f32,
    /// The capsule's foot above the ground (below it, the ground probe
    /// carries the ped).
    pub knee_height: f32,
    /// The root above the ground.
    pub ground_to_root: f32,
    pub mass: f32,
    pub probe_radius: f32,
}

/// The capsule of the ped kind named `name` in a `pedbounds` payload.
pub fn ped_capsule_of(bytes: &[u8], name: &str) -> Option<PedCapsule> {
    let pso = Pso::read(bytes)?;
    let s = pso.structs.iter().find(|s| s.offset("HeadHeight", kind::F32).is_some() && s.offset("KneeHeight", kind::F32).is_some())?;
    let at = |member: &str| s.offset(member, kind::F32);
    let name_at = s.members.iter().find(|m| m.name == hash("Name"))?.offset as usize;
    let wanted = hash(name);
    let size = s.size as usize;
    let record = pso.blocks.iter().filter(|(k, _)| *k == s.name).flat_map(|(_, b)| b.chunks_exact(size.max(1))).find(|r| r.get(name_at..name_at + 4).is_some_and(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]) == wanted))?;
    let float = |member: &str| -> Option<f32> {
        let o = at(member)?;
        Some(f32::from_le_bytes(record.get(o..o + 4)?.try_into().ok()?))
    };
    Some(PedCapsule {
        radius: float("Radius")?,
        head_height: float("HeadHeight")?,
        knee_height: float("KneeHeight")?,
        ground_to_root: float("GroundToRootOffset")?,
        mass: float("Mass")?,
        probe_radius: float("ProbeRadius")?,
    })
}

/// The member named `name` of the archive `archive`, decoded.
fn member(reader: &Reader, archive: &Path, name: &str) -> Option<Vec<u8>> {
    let opened = reader.archive_at(archive).ok()?;
    let slot = *opened.find(name).first()?;
    let mut bytes = Vec::new();
    opened.copy_to(slot, &mut bytes).ok()?;
    Some(bytes)
}

/// The surface materials of the dump in `dump` (its `common.rpf`).
pub fn materials(reader: &Reader, dump: &Path) -> Vec<Material> {
    member(reader, &dump.join("common.rpf"), MATERIALS).and_then(|b| String::from_utf8(b).ok()).map_or_else(Vec::new, |xml| materials_of(&xml))
}

/// The capsule of the standard (male) ped of the dump in `dump` (its
/// `data.rpf`).
pub fn standard_ped(reader: &Reader, dump: &Path) -> Option<PedCapsule> {
    ped_capsule_of(&member(reader, &dump.join("data.rpf"), PED_BOUNDS)?, "standard_male")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_give_their_name_friction_elasticity_and_density() {
        let xml = r#"<MaterialDataList><materials>
            <Item><name>DEFAULT</name><friction value="1.0"/><elasticity value="0.1"/><density value="1750.0"/></Item>
            <Item><name>ICE</name><filter>X</filter><friction value="0.05"/><elasticity value="0.2"/><density value="900"/></Item>
            <Item><name>BROKEN</name><friction value="1.0"/></Item>
        </materials></MaterialDataList>"#;
        let read = materials_of(xml);
        assert_eq!(read.len(), 2);
        assert_eq!(read[1], Material { name: "ICE".into(), friction: 0.05, elasticity: 0.2, density: 900.0 });
    }

    /// The dump's own files (`VG_DUMP`, with `VG_RPF9_WORKSPACE`): the
    /// default material and a person-sized standard ped.
    #[test]
    #[ignore]
    fn the_dumps_materials_and_standard_ped_read() {
        let (Some(dump), Some(workspace)) = (std::env::var_os("VG_DUMP"), crate::sealed::workspace()) else {
            return;
        };
        let reader = Reader::open(&workspace).unwrap();
        let materials = materials(&reader, Path::new(&dump));
        assert!(materials.iter().any(|m| m.name == "DEFAULT"));
        let ped = standard_ped(&reader, Path::new(&dump)).expect("standard_male");
        assert!(ped.radius > 0.1 && ped.radius < 0.5 && ped.ground_to_root > 0.5 && ped.ground_to_root < 1.5);
    }
}
