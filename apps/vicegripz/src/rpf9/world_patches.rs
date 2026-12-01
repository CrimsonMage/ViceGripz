//! Bridges native RPF9 records to the World view's existing patch format.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use vg_content::{
    image,
    map::Mapped,
    patch::{self, Patch},
    scan, world,
};

use super::{
    EntryId, Reader, Resource, open_overlay,
    placements::{Change, Kind, lock_overlay, save_change, validate_layout},
};

struct Binding {
    source: PathBuf,
    path: PathBuf,
}

impl Binding {
    fn new(workspace: &Path, id: &EntryId, dir: &Path) -> Result<Self> {
        let source = workspace
            .join("input")
            .join(id.root().relative_path())
            .canonicalize()?;
        let path = Patch::path(dir, &source);
        Ok(Self { source, path })
    }

    fn scanned_map(&self, cache: &Path, resource: &Resource) -> Result<(Patch, u32)> {
        let index = scan::load(cache, &self.source)?
            .filter(scan::Index::complete)
            .with_context(|| {
                format!(
                    "build the World view scan for {} first",
                    self.source.display()
                )
            })?;
        let mapped = Mapped::open(&self.source)?;
        // A native RPF9 resource's first compressed chunk follows its 16-byte prefix.
        let first_chunk = resource
            .outer_offset
            .checked_add(16)
            .context("resource offset overflow")?;
        let candidates = index.items.iter().enumerate().filter(|(_, item)| {
            item.kind == scan::Kind::Directory
                && (item.offset == resource.outer_offset || item.offset == first_chunk)
        });
        for (item, _) in candidates {
            let Ok(Some(system)) = image::load_system(mapped.bytes(), &index.items, item) else {
                continue;
            };
            if system == resource.system() {
                return Ok((
                    Patch::of(&self.source, mapped.bytes()),
                    u32::try_from(item)?,
                ));
            }
        }
        anyhow::bail!(
            "resource has no matching map in the World view's scan; use the native entry overlay"
        )
    }
}

fn verify_patch(existing: &Patch, base: &Patch) -> Result<()> {
    ensure!(
        existing.archive == base.archive
            && existing.size == base.size
            && existing.header == base.header,
        "World patch belongs to a different source archive"
    );
    Ok(())
}

pub(super) fn apply(
    resource: &mut Resource,
    workspace: &Path,
    id: &EntryId,
    dir: &Path,
    cache: &Path,
) -> Result<()> {
    let binding = Binding::new(workspace, id, dir)?;
    let Some(patch) = open_overlay(&binding.path)? else {
        return Ok(());
    };
    let (base, item) = binding.scanned_map(cache, resource)?;
    verify_patch(&patch, &base)?;
    let layout = Kind::Entity.layout(resource.system())?;
    for (&(_, ordinal), edit) in patch.edits.range((item, 0)..=(item, u32::MAX)) {
        validate_layout(&layout, resource.system_size, ordinal, edit)?;
    }
    patch::edit_records(
        &mut resource.bytes[..resource.system_size],
        &layout,
        &patch,
        item,
    );
    Ok(())
}

pub(super) fn save(
    reader: &Reader,
    workspace: &Path,
    id: &EntryId,
    change: Change,
    dir: &Path,
    cache: &Path,
) -> Result<()> {
    ensure!(
        matches!(change.kind, Kind::Entity),
        "World view patches address map entities; use the native overlay for interior instances"
    );
    let resource = Resource::open(reader, id)?;
    ensure!(
        world::placements(resource.system()).is_some_and(|map| map.world),
        "World view patches require a map; use the native overlay for interior definitions"
    );
    let binding = Binding::new(workspace, id, dir)?;
    let (base, item) = binding.scanned_map(cache, &resource)?;
    let _lock = lock_overlay(&binding.path)?;
    let mut patch = if let Some(existing) = open_overlay(&binding.path)? {
        verify_patch(&existing, &base)?;
        existing
    } else {
        base
    };
    save_change(&binding.path, &resource, &mut patch, item, change)?;
    println!(
        "Saved World view patch for {id} in {}",
        binding.path.display()
    );
    Ok(())
}
