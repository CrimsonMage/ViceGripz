//! Inspects placement records and saves edits keyed by native TOC slots.

use std::{
    fs::{self, File},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use vg_content::{
    interior, marks,
    patch::{self, Edit, Patch},
    world::{self, Layout, Placement},
};

use super::{EntryId, Reader, Resource, open_overlay, overlay_path, temporary_for};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(super) enum Kind {
    /// A map entity or a local entity in an interior definition.
    Entity,
    /// An instance of an interior in a map.
    InteriorInstance,
}

impl Kind {
    const ALL: [Self; 2] = [Self::Entity, Self::InteriorInstance];

    fn item(self) -> u32 {
        match self {
            Self::Entity => 0,
            Self::InteriorInstance => 1,
        }
    }

    pub(super) fn layout(self, system: &[u8]) -> Result<Layout> {
        match self {
            Self::Entity => Layout::of(system),
            Self::InteriorInstance => Layout::of_interior_instances(system),
        }
        .with_context(|| format!("entry has no {self:?} layout"))
    }
}

#[derive(clap::Args)]
pub(super) struct Change {
    /// Ordinal displayed by inspect.
    pub(super) ordinal: u32,
    /// Record type displayed by inspect.
    #[arg(long, value_enum, default_value = "entity")]
    pub(super) kind: Kind,
    /// Position as stored (interior entities use local coordinates).
    #[arg(long, num_args = 3, allow_negative_numbers = true)]
    position: Option<Vec<f32>>,
    /// Quaternion as stored, X Y Z W.
    #[arg(long, num_args = 4, allow_negative_numbers = true)]
    rotation: Option<Vec<f32>>,
    /// Scale across and up.
    #[arg(long, num_args = 2, allow_negative_numbers = true)]
    scale: Option<Vec<f32>>,
    /// Hide this placement by setting both scale fields to zero.
    #[arg(long, conflicts_with = "scale")]
    delete: bool,
    /// Restore the source values for this placement.
    #[arg(long, conflicts_with_all = ["position", "rotation", "scale", "delete"])]
    reset: bool,
}

fn values<const N: usize>(input: Option<Vec<f32>>) -> Result<Option<[f32; N]>> {
    let Some(input) = input else { return Ok(None) };
    ensure!(
        input.iter().all(|value| value.is_finite()),
        "placement values must be finite"
    );
    input
        .try_into()
        .map(Some)
        .map_err(|_| anyhow::anyhow!("expected {N} placement values"))
}

impl Change {
    pub(super) fn update(self, patch: &mut Patch, item: u32) -> Result<()> {
        let key = (item, self.ordinal);
        if self.reset {
            patch.edits.remove(&key);
            return Ok(());
        }
        let position = values(self.position)?;
        let rotation = values(self.rotation)?;
        let scale = values(self.scale)?;
        ensure!(
            position.is_some() || rotation.is_some() || scale.is_some() || self.delete,
            "supply --position, --rotation, --scale, --delete, or --reset"
        );
        let previous = patch.edits.entry(key).or_default();
        *previous = Edit {
            position: position.or(previous.position),
            rotation: rotation.or(previous.rotation),
            scale: scale.or(previous.scale),
            deleted: self.delete || (scale.is_none() && previous.deleted),
        };
        Ok(())
    }
}

fn show(kind: &str, p: &Placement) {
    println!(
        "{kind} {} hash={:08x} position={:?} rotation={:?} scale={:?}",
        p.ordinal, p.model, p.position, p.rotation, p.scale
    );
}

pub(super) fn inspect(system: &[u8]) -> Result<()> {
    let map = world::placements(system).filter(|map| map.world);
    let inside = interior::read(system)
        .filter(|found| !found.interiors.is_empty() || !found.instances.is_empty());
    let archetypes = marks::archetypes(system);
    ensure!(
        map.is_some() || inside.is_some() || !archetypes.is_empty(),
        "no supported placement or archetype data in this resource"
    );
    if let Some(map) = map {
        println!("map entities={}", map.placements.len());
        for p in &map.placements {
            show("entity", p);
        }
    }
    if let Some(inside) = inside {
        for p in &inside.instances {
            show("interior-instance", p);
        }
        for i in &inside.interiors {
            println!("interior-definition hash={:08x}", i.name);
            for p in &i.entities {
                show("entity", p);
            }
        }
    }
    for archetype in &archetypes {
        println!("archetype hash={:08x}", archetype.name);
    }
    Ok(())
}

pub(super) fn validate_layout(
    layout: &Layout,
    len: usize,
    ordinal: u32,
    edit: &Edit,
) -> Result<()> {
    let start = layout
        .record(ordinal as usize)
        .with_context(|| format!("no placement {ordinal} in this entry"))?;
    ensure!(
        start.checked_add(layout.size).is_some_and(|end| end <= len),
        "placement exceeds the system segment"
    );
    let fits = |offset: usize, count: usize| {
        offset
            .checked_add(count)
            .is_some_and(|end| end <= layout.size)
    };
    ensure!(
        edit.position.is_none() || fits(layout.position, 12),
        "invalid position field"
    );
    ensure!(
        edit.rotation.is_none() || fits(layout.rotation, 16),
        "invalid rotation field"
    );
    if edit.scale.is_some() || edit.deleted {
        ensure!(
            layout
                .scale_xy
                .zip(layout.scale_z)
                .is_some_and(|(xy, z)| fits(xy, 4) && fits(z, 4)),
            "placement has no supported scale fields"
        );
    }
    Ok(())
}

impl Resource {
    fn verify_overlay(&self, patch: &Patch, id: &EntryId) -> Result<()> {
        ensure!(
            patch.archive == id.to_string()
                && patch.size == self.bytes.len() as u64
                && patch.header == patch::hash(&self.bytes),
            "overlay was saved for different source bytes at {id}"
        );
        Ok(())
    }

    pub(super) fn apply_overlay(&mut self, path: &Path, id: &EntryId) -> Result<()> {
        let Some(patch) = open_overlay(path)? else {
            return Ok(());
        };
        self.verify_overlay(&patch, id)?;
        for kind in Kind::ALL {
            let edits = patch
                .edits
                .range((kind.item(), 0)..=(kind.item(), u32::MAX));
            if edits.clone().next().is_none() {
                continue;
            }
            let layout = kind.layout(self.system())?;
            for (&(_, ordinal), edit) in edits {
                validate_layout(&layout, self.system_size, ordinal, edit)?;
            }
            patch::edit_records(
                &mut self.bytes[..self.system_size],
                &layout,
                &patch,
                kind.item(),
            );
        }
        Ok(())
    }
}

pub(super) fn save(reader: &Reader, workspace: &Path, id: &EntryId, change: Change) -> Result<()> {
    let path = overlay_path(workspace, id);
    let _guard = lock_overlay(&path)?;
    let resource = Resource::open(reader, id)?;
    let mut patch = if let Some(patch) = open_overlay(&path)? {
        resource.verify_overlay(&patch, id)?;
        patch
    } else {
        Patch {
            archive: id.to_string(),
            size: resource.bytes.len() as u64,
            header: patch::hash(&resource.bytes),
            ..Patch::default()
        }
    };
    let kind = change.kind;
    save_change(&path, &resource, &mut patch, kind.item(), change)?;
    println!("Saved placement overlay for {id}");
    Ok(())
}

pub(super) fn lock_overlay(path: &Path) -> Result<File> {
    let lock = path.with_extension("lock");
    vg_content::ensure_outside_repo(path)?;
    vg_content::ensure_outside_repo(&lock)?;
    fs::create_dir_all(path.parent().context("missing overlay directory")?)?;
    let guard = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    rustix::fs::flock(&guard, rustix::fs::FlockOperation::LockExclusive)?;
    Ok(guard)
}

pub(super) fn save_change(
    path: &Path,
    resource: &Resource,
    patch: &mut Patch,
    item: u32,
    change: Change,
) -> Result<()> {
    use std::io::Write;
    let kind = change.kind;
    let ordinal = change.ordinal;
    change.update(patch, item)?;
    if patch.edits.is_empty() {
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
    } else {
        let layout = kind.layout(resource.system())?;
        if let Some(edit) = patch.edits.get(&(item, ordinal)) {
            validate_layout(&layout, resource.system_size, ordinal, edit)?;
        }
        let mut file = temporary_for(path)?;
        file.write_all(patch.text().as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
    }
    Ok(())
}
