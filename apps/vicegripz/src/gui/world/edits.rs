//! Edits of placements: the steps back and again, the patches saved and
//! loaded.

use super::*;

/// One step that can be taken back: per placement its edit before and
/// after.
pub(super) type Step = Vec<(u32, Edit, Edit)>;
/// An edit in a line: which placement, and what changed.
pub(super) fn edit_line(data: &Data, p: &Placement, edit: &Edit) -> String {
    let archive = data
        .archives
        .get(usize::from(p.archive))
        .and_then(|a| a.path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut what = Vec::new();
    if edit.deleted {
        what.push("deleted (a scale of nothing: untested with the game)".to_owned());
    }
    if let Some(at) = edit.position {
        what.push(format!("at ({:.2}, {:.2}, {:.2})", at[0], at[1], at[2]));
    }
    if edit.rotation.is_some() {
        what.push("turned".to_owned());
    }
    if let Some(scale) = edit.scale {
        what.push(format!("scaled {:.2} across, {:.2} up", scale[0], scale[1]));
    }
    format!("entity {} of the map at payload {} of {archive}: {}", p.ordinal, p.item, what.join(", "))
}

/// Edits by placement as patches: added to `empty` (one per archive).
pub(super) fn patches_of(mut patches: Vec<Patch>, edits: &HashMap<u32, Edit>, placements: &[Placement]) -> Vec<Patch> {
    for (&placement, edit) in edits {
        let p = &placements[placement as usize];
        if let Some(patch) = patches.get_mut(usize::from(p.archive)) {
            *patch.edit(p.item, p.ordinal) = *edit;
        }
    }
    patches
}

/// The edits of `patches` (one per archive) by the number of the
/// placement they name. An interior's entities are named by none.
pub(super) fn edits_of(patches: &[Patch], placements: &[Placement]) -> Vec<(u32, Edit)> {
    placements
        .iter()
        .enumerate()
        .filter(|(_, p)| p.inside == 0)
        .filter_map(|(n, p)| {
            let edit = patches.get(usize::from(p.archive))?.edits.get(&(p.item, p.ordinal))?;
            Some((n as u32, *edit))
        })
        .collect()
}

impl WorldView {
    /// Reads the patches under `dir` once the world is open, and keeps
    /// Save's folder there.
    pub fn patches_when_ready(&mut self, dir: Option<PathBuf>) {
        if let Some(dir) = dir {
            self.patch_dir = dir.display().to_string();
            self.patches_then = true;
        }
    }

    /// A placement as edited.
    pub(super) fn effective(&self, data: &Data, placement: u32) -> Placement {
        let base = data.world.index.placements[placement as usize];
        self.edits.get(&placement).map_or(base, |e| e.applied(&base))
    }

    /// Sets the edit of a placement and moves it in the region shown.
    pub(super) fn set_edit(&mut self, placement: u32, edit: Edit) {
        if edit.is_empty() {
            self.edits.remove(&placement);
        } else {
            self.edits.insert(placement, edit);
        }
        let Some(data) = self.data.clone() else {
            return;
        };
        let matrix = self.effective(&data, placement).matrix();
        if let Some(shown) = &mut self.shown {
            for (n, _) in shown.placements.iter().enumerate().filter(|(_, p)| **p == placement) {
                shown.instances[n].matrix = matrix;
            }
        }
    }

    /// Changes the edits of `placements` by `change`, as one step that
    /// can be taken back; `same_step` adds it to the step before if that
    /// was of the same placements (a drag). An interior's entity is left
    /// as it is: its record is the interior's, not the map's.
    pub(super) fn change(&mut self, placements: &[u32], same_step: bool, change: impl Fn(&mut Edit, &Placement)) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let mut step = Step::new();
        for &placement in placements {
            if data.world.index.placements.get(placement as usize).is_none_or(|p| p.inside != 0) {
                continue;
            }
            let before = self.edits.get(&placement).copied().unwrap_or_default();
            let mut after = before;
            change(&mut after, &self.effective(&data, placement));
            if after != before {
                step.push((placement, before, after));
            }
        }
        if step.is_empty() {
            return;
        }
        for &(placement, _, after) in &step {
            self.set_edit(placement, after);
        }
        let same = |last: &Step| last.iter().map(|s| s.0).eq(step.iter().map(|s| s.0));
        match self.undo.last_mut() {
            Some(last) if same_step && same(last) => {
                for (old, new) in last.iter_mut().zip(&step) {
                    old.2 = new.2;
                }
            }
            _ => self.undo.push(step),
        }
        self.redo.clear();
    }

    pub(super) fn step_back(&mut self) {
        if let Some(step) = self.undo.pop() {
            for &(placement, before, _) in &step {
                self.set_edit(placement, before);
            }
            self.redo.push(step);
        }
    }

    pub(super) fn step_again(&mut self) {
        if let Some(step) = self.redo.pop() {
            for &(placement, _, after) in &step {
                self.set_edit(placement, after);
            }
            self.undo.push(step);
        }
    }

    /// The placements picked, by their numbers in the index.
    pub(super) fn picked(&self) -> Vec<u32> {
        self.shown
            .as_ref()
            .map(|s| s.selected.iter().map(|&n| s.placements[n]).filter(|&p| p < POINT_BASE).collect())
            .unwrap_or_default()
    }

    /// The scenario point picked first, by its number.
    pub(super) fn picked_point(&self) -> Option<usize> {
        let shown = self.shown.as_ref()?;
        let first = shown.placements[*shown.selected.first()?];
        (first >= POINT_BASE).then(|| (first - POINT_BASE) as usize)
    }

    /// Moves the placements picked by `by`, together.
    pub(super) fn move_picked(&mut self, by: [f32; 3], same_step: bool) {
        self.change(&self.picked(), same_step, |edit, p| {
            edit.position = Some(std::array::from_fn(|i| p.position[i] + by[i]));
        });
    }

    /// The edits as patches, one per archive.
    pub(super) fn patches(&self, data: &Data) -> Vec<Patch> {
        let empty = data.archives.iter().map(|a| Patch::of(&a.path, a.file.bytes())).collect();
        patches_of(empty, &self.edits, &data.world.index.placements)
    }

    pub(super) fn save_patches(&mut self) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let dir = PathBuf::from(self.patch_dir.trim());
        let outside = vg_content::ensure_outside_repo(&dir).map_err(|e| e.to_string());
        let saved = outside.and_then(|()| {
            let patches = self.patches(&data);
            patches.iter().try_for_each(|p| p.save(&dir)).map_err(|e| e.to_string())
        });
        self.message = match saved {
            Ok(()) => format!("{} edits kept in {}", self.edits.len(), dir.display()),
            Err(e) => e,
        };
    }

    pub(super) fn load_patches(&mut self) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let dir = PathBuf::from(self.patch_dir.trim());
        let patches = match vg_content::patch::load(&dir, &data.archives) {
            Ok(patches) => patches,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        for placement in std::mem::take(&mut self.edits).into_keys() {
            self.set_edit(placement, Edit::default());
        }
        self.undo.clear();
        self.redo.clear();
        for (placement, edit) in edits_of(&patches, &data.world.index.placements) {
            self.set_edit(placement, edit);
        }
        self.message = format!("{} edits read from {}", self.edits.len(), dir.display());
    }
}
