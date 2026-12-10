//! The Models view: every model the scanned archives of the folder hold,
//! as a list with a filter by text, kind and category, and the one picked
//! alone in a 3D view (`pane.rs`).
//!
//! The list comes from the world index at once (each model's hash, kind,
//! archive and box); a pass over the models' system segments
//! (`pass.rs`) then fills in names, levels of detail, sizes and, once all
//! are read, the categories (`vg_content::catalogue`). Triangles
//! need a model's buffers and are read for the rows that come into view.

pub(in crate::gui) mod assembled;
mod bones;
mod load;
mod pane;
mod pass;
mod smoke;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use vg_content::catalogue::{Category, Facts};
use vg_content::model::Root;
use vg_content::world::ModelEntry;

use super::kit::{self, Column, col, num};
use super::state::State;
use super::tree::size_text;
use super::world::{Data, WorldView};

/// What the view asks of the window around it.
pub enum Action {
    /// Show the texture `n` of the database at the path.
    Texture(PathBuf, usize),
    /// The World view shows a placement.
    World,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Archive,
    Kind,
    Category,
    Across,
    Bytes,
}

/// The list's columns, and the order each sorts by (none for those
/// that do not sort).
const COLUMNS: [Column; 8] = [
    col("Name", 160.0),
    col("Archive", 92.0),
    col("Kind", 44.0),
    col("Category", 92.0),
    num("Tris", 64.0),
    num("LOD", 38.0),
    num("Across", 58.0),
    num("Image", 74.0),
];
const SORTS: [Option<Sort>; 8] = [
    Some(Sort::Name),
    Some(Sort::Archive),
    Some(Sort::Kind),
    Some(Sort::Category),
    None,
    None,
    Some(Sort::Across),
    Some(Sort::Bytes),
];

/// Archives being scanned, one after the other.
struct ScanRest {
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<usize, String>>,
}

pub struct ModelsView {
    cache: PathBuf,
    root: PathBuf,
    data: Option<Arc<Data>>,
    pass: Option<pass::Pass>,
    details: Option<pass::Details>,
    /// Per model (its number in the world's list) what its image says,
    /// once read.
    facts: Vec<Option<Facts>>,
    read: usize,
    categories: Option<Vec<Category>>,
    shaders: HashMap<u32, String>,
    /// Triangles per level of detail of the rows seen, and those asked.
    triangles: HashMap<u32, [u32; 4]>,
    asked: HashSet<u32>,
    filter: String,
    kind: Option<Root>,
    category: Option<Category>,
    sort: Sort,
    rows: Vec<u32>,
    /// The list is to be filtered again.
    stale: bool,
    last_filter: std::time::Instant,
    selected: Option<u32>,
    scroll: bool,
    pub(super) pane: pane::Pane,
    unscanned: Option<Vec<PathBuf>>,
    scan: Option<ScanRest>,
    message: String,
    /// Steps of the self-test, done one at a time once the view is idle.
    pub smoke: Vec<String>,
    /// The picture a self-test step waits for (`snap.rs`).
    pub snap: Option<String>,
    /// Vehicles, weapons and characters put together (`assembled/`).
    assembled: assembled::Assembled,
    assembling: bool,
}

fn kind_name(root: Root) -> &'static str {
    match root {
        Root::Drawable => "drawable",
        Root::Fragment => "fragment",
        Root::Dictionary => "dictionary",
    }
}

/// The kind in a column of four.
fn kind_short(root: Root) -> &'static str {
    match root {
        Root::Drawable => "draw",
        Root::Fragment => "frag",
        Root::Dictionary => "dict",
    }
}

fn across(m: &ModelEntry) -> f32 {
    (0..3).map(|a| (m.high[a] - m.low[a]).powi(2)).sum::<f32>().sqrt()
}

/// A square of colour, as a category's or a material's mark.
pub(super) fn swatch(ui: &mut egui::Ui, colour: [f32; 4]) {
    let [r, g, b, _] = colour.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, b));
}

/// Whether a model's row passes the filter `needle` (lower case): its
/// name, or its hash written in hexadecimal.
fn matches(needle: &str, name: Option<&str>, hash: u32) -> bool {
    needle.is_empty() || name.is_some_and(|n| n.to_ascii_lowercase().contains(needle)) || format!("{hash:08x}").contains(needle)
}

/// The archives under `root` without a complete scan.
fn unscanned(cache: &Path, root: &Path) -> Vec<PathBuf> {
    let files = vg_content::stats::files(root).unwrap_or_default();
    files
        .into_iter()
        .filter(|f| vg_content::Kind::of_file(f).ok() == Some(vg_content::Kind::Archive))
        .filter(|f| !vg_content::scan::load(cache, f).ok().flatten().is_some_and(|i| i.complete()))
        .collect()
}

impl ModelsView {
    pub fn new(cache: &Path, root: &Path) -> ModelsView {
        ModelsView {
            cache: cache.to_path_buf(),
            root: root.to_path_buf(),
            data: None,
            pass: None,
            details: None,
            facts: Vec::new(),
            read: 0,
            categories: None,
            shaders: HashMap::new(),
            triangles: HashMap::new(),
            asked: HashSet::new(),
            filter: String::new(),
            kind: None,
            category: None,
            sort: Sort::Name,
            rows: Vec::new(),
            stale: true,
            last_filter: std::time::Instant::now(),
            selected: None,
            scroll: false,
            pane: pane::Pane::new(),
            unscanned: None,
            scan: None,
            message: String::new(),
            smoke: Vec::new(),
            snap: None,
            assembled: assembled::Assembled::new(),
            assembling: false,
        }
    }

    /// Nothing is being read or uploaded, and no step is left.
    /// The picture this view's or the Assembled mode's step waits for.
    pub fn snap_wanted(&self) -> Option<String> {
        self.snap.clone().or_else(|| self.assembled.snap.clone())
    }

    /// The picture is written: the steps go on.
    pub fn snap_written(&mut self) {
        self.snap = None;
        self.assembled.snap = None;
    }

    pub fn settled(&self) -> bool {
        let assembled = !self.assembling || self.assembled.settled();
        self.data.is_some() && self.pane.settled() && self.smoke.is_empty() && self.scan.is_none() && assembled
    }

    fn name(&self, model: u32) -> Option<&str> {
        self.facts.get(model as usize)?.as_ref()?.name.as_deref()
    }

    /// Takes the world's data once it is open, and starts the pass.
    fn take_data(&mut self, world: &mut WorldView, ctx: &egui::Context) {
        let Some(data) = world.data() else {
            return;
        };
        if self.data.as_ref().is_some_and(|d| Arc::ptr_eq(d, &data)) {
            return;
        }
        let models = data.world.index.models.len();
        self.facts = vec![None; models];
        self.read = 0;
        self.categories = None;
        self.triangles.clear();
        self.asked.clear();
        self.pass = Some(pass::start(Arc::clone(&data), self.root.clone(), ctx));
        self.details = Some(pass::Details::start(Arc::clone(&data), ctx));
        self.data = Some(data);
        self.stale = true;
    }

    fn poll(&mut self) {
        if let Some(pass) = &self.pass {
            while let Ok(batch) = pass.batches.try_recv() {
                match batch {
                    pass::Batch::Shaders(names) => self.shaders = names,
                    pass::Batch::Facts(found) => {
                        for (n, f) in found {
                            self.read += 1;
                            if let Some(slot) = self.facts.get_mut(n as usize) {
                                *slot = f;
                            }
                        }
                        self.stale = true;
                    }
                    pass::Batch::Categories(c) => {
                        self.categories = Some(c);
                        self.stale = true;
                    }
                }
            }
        }
        if self.categories.is_some() {
            self.pass = None;
        }
        if let Some(details) = &self.details {
            while let Ok((n, found)) = details.replies.try_recv() {
                self.triangles.insert(n, found.unwrap_or([u32::MAX; 4]));
            }
        }
    }

    fn category(&self, model: u32) -> Option<Category> {
        self.categories.as_ref()?.get(model as usize).copied()
    }

    /// Filters and sorts the list again (at most every half second
    /// while the pass is filling it in).
    fn refilter(&mut self, force: bool) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !(force || self.stale && self.last_filter.elapsed().as_millis() > 500) {
            return;
        }
        self.stale = false;
        self.last_filter = std::time::Instant::now();
        let needle = self.filter.trim().to_ascii_lowercase();
        let models = &data.world.index.models;
        let mut rows: Vec<u32> = (0..models.len() as u32)
            .filter(|&n| {
                let m = &models[n as usize];
                self.kind.is_none_or(|k| m.root == k)
                    && self.category.is_none_or(|c| self.category(n) == Some(c))
                    && matches(&needle, self.name(n), m.name)
            })
            .collect();
        self.sort_rows(&data, &mut rows);
        self.rows = rows;
    }

    fn sort_rows(&self, data: &Data, rows: &mut [u32]) {
        let models = &data.world.index.models;
        let bytes = |n: u32| self.facts[n as usize].as_ref().map_or(0, |f| f.bytes);
        match self.sort {
            // Named ones first, by name; then by hash.
            Sort::Name => rows.sort_by(|&a, &b| {
                let (na, nb) = (self.name(a), self.name(b));
                (na.is_none(), na, models[a as usize].name).cmp(&(nb.is_none(), nb, models[b as usize].name))
            }),
            Sort::Archive => rows.sort_by_key(|&n| (models[n as usize].archive, models[n as usize].item)),
            Sort::Kind => rows.sort_by_key(|&n| models[n as usize].root as u8),
            Sort::Category => rows.sort_by_key(|&n| self.category(n)),
            Sort::Across => rows.sort_by(|&a, &b| across(&models[b as usize]).total_cmp(&across(&models[a as usize]))),
            Sort::Bytes => rows.sort_by_key(|&n| std::cmp::Reverse(bytes(n))),
        }
    }

    fn archive_name(data: &Data, m: &ModelEntry) -> String {
        data.archives
            .get(usize::from(m.archive))
            .and_then(|a| a.path.file_name())
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    /// A model's cells in the list's columns ([`COLUMNS`]).
    fn cells(&self, data: &Data, n: u32) -> [String; 8] {
        let m = &data.world.index.models[n as usize];
        let name = self.name(n).map_or_else(|| format!("{:08x}", m.name), str::to_owned);
        let facts = self.facts[n as usize].as_ref();
        let lods = facts.map_or_else(|| "\u{2026}".to_owned(), |f| f.lods().to_string());
        let tris = match self.triangles.get(&n) {
            Some(t) if t[0] == u32::MAX => "?".to_owned(),
            Some(t) => t.iter().find(|&&c| c > 0).map_or(0, |&c| c).to_string(),
            None => "\u{2026}".to_owned(),
        };
        let bytes = facts.map_or_else(|| "\u{2026}".to_owned(), |f| size_text(f.bytes));
        let category = self.category(n).map_or("\u{2026}", Category::short).to_owned();
        let archive = Self::archive_name(data, m).trim_end_matches(".rpf").to_owned();
        [name, archive, kind_short(m.root).to_owned(), category, tris, lods, format!("{:.1}", across(m)), bytes]
    }

    /// The search field, the kind and the category, in a toolbar.
    fn filters(&mut self, ui: &mut egui::Ui) {
        kit::toolbar(ui, |ui| {
            if kit::search(ui, &mut self.filter, "Name or hash", 220.0).changed() {
                self.stale = true;
            }
            let before = self.kind;
            egui::ComboBox::from_id_salt("model-kind")
                .selected_text(self.kind.map_or("Every kind", kind_name))
                .width(110.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.kind, None, "Every kind");
                    for k in [Root::Drawable, Root::Fragment, Root::Dictionary] {
                        ui.selectable_value(&mut self.kind, Some(k), kind_name(k));
                    }
                })
                .response
                .on_hover_text("Drawables, fragments (a drawable with physics) and dictionaries' entries");
            if before != self.kind {
                self.stale = true;
            }
            self.category_filter(ui);
        });
    }

    fn category_filter(&mut self, ui: &mut egui::Ui) {
        let Some(categories) = &self.categories else {
            kit::label(ui, "Categories once every model is read");
            return;
        };
        let mut counts = [0usize; Category::ALL.len()];
        for c in categories {
            counts[*c as usize] += 1;
        }
        let before = self.category;
        egui::ComboBox::from_id_salt("model-category")
            .selected_text(self.category.map_or("Every category", Category::name))
            .width(170.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.category, None, format!("Every category ({})", categories.len()));
                for c in Category::ALL {
                    ui.horizontal(|ui| {
                        swatch(ui, c.colour());
                        ui.selectable_value(&mut self.category, Some(c), format!("{} ({})", c.name(), counts[c as usize]))
                            .on_hover_text(c.source());
                    });
                }
            });
        if before != self.category {
            self.stale = true;
        }
    }

    /// The list's header: a click on a column sorts by it.
    fn header(&mut self, ui: &mut egui::Ui) {
        let sorted = SORTS.iter().position(|s| *s == Some(self.sort));
        if let Some(n) = kit::header(ui, &COLUMNS, sorted, 20.0)
            && let Some(sort) = SORTS[n]
            && sort != self.sort
        {
            self.sort = sort;
            self.stale = true;
        }
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.data.clone() else {
            return;
        };
        self.filters(ui);
        ui.add_space(2.0);
        self.header(ui);
        let height = kit::LIST_ROW;
        let mut area = egui::ScrollArea::vertical().auto_shrink(false).id_salt("model-rows");
        if std::mem::take(&mut self.scroll) {
            let row = self.selected.and_then(|s| self.rows.iter().position(|&r| r == s));
            area = area.vertical_scroll_offset((row.unwrap_or(0) as f32 - 4.0).max(0.0) * height);
        }
        let mut picked = None;
        let rows = std::mem::take(&mut self.rows);
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, height, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (k, &n) in rows[range.clone()].iter().enumerate() {
                if self.asked.insert(n)
                    && let Some(details) = &self.details
                {
                    details.ask(n);
                }
                let cells = self.cells(&data, n);
                let cells: Vec<&str> = cells.iter().map(String::as_str).collect();
                let [r, g, b, a] = self.category(n).map_or([0.0; 4], Category::colour).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
                let lead = Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a));
                if kit::row(ui, range.start + k, self.selected == Some(n), &COLUMNS, &cells, lead).clicked() {
                    picked = Some(n);
                }
            }
        });
        self.rows = rows;
        if let Some(n) = picked {
            self.select(n, ui.ctx());
        }
    }

    fn scan_button(&mut self, ui: &mut egui::Ui) {
        if let Some(scan) = &self.scan {
            ui.add(egui::ProgressBar::new(0.0).desired_width(120.0).text(format!("scanning, {}", size_text(scan.done.load(Ordering::Relaxed)))));
            if kit::button(ui, kit::glyph::STOP, "Stop", "Stop scanning; what was scanned is kept").clicked() {
                scan.stop.store(true, Ordering::Release);
            }
            return;
        }
        let rest = self.unscanned.get_or_insert_with(|| unscanned(&self.cache, &self.root));
        if rest.is_empty() {
            ui.label(egui::RichText::new("All scanned").color(super::theme::palette().dim))
                .on_hover_text("Every archive of the folder is scanned: every model is listed");
        } else if kit::button(ui, kit::glyph::SCAN, &format!("Scan {} more", rest.len()), "Scan the archives of the folder not scanned yet; the world is opened again with them").clicked() {
            self.scan = Some(start_scan(&self.cache, rest.clone(), ui.ctx()));
        }
    }

    fn poll_scan(&mut self, world: &mut WorldView, ctx: &egui::Context) {
        let Some(result) = self.scan.as_ref().and_then(|s| s.result.try_recv().ok()) else {
            return;
        };
        self.scan = None;
        self.unscanned = None;
        self.message = match result {
            Ok(n) => format!("{n} archives scanned; the world is opened again with them."),
            Err(e) => format!("The scan stopped: {e}"),
        };
        self.data = None;
        world.reopen(ctx);
    }

    pub fn select(&mut self, model: u32, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        self.selected = Some(model);
        self.scroll = true;
        self.pane.open(data, model, ctx);
    }

    /// Draws the view; a line for the status bar and what the window is
    /// to do.
    /// Whether the side panel of the mode shown is unfolded: the
    /// assembly's list and controls, or a model's inspector.
    pub fn side_open(&self) -> bool {
        if self.assembling { self.assembled.side_open } else { self.pane.materials_open }
    }

    /// Unfolds or folds the side panels of both modes.
    pub fn set_side_open(&mut self, open: bool) {
        self.assembled.side_open = open;
        self.pane.materials_open = open;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, world: &mut WorldView, state: &mut State) -> (Option<String>, Option<Action>) {
        let ctx = ui.ctx().clone();
        self.take_data(world, &ctx);
        self.poll_scan(world, &ctx);
        let Some(data) = self.data.clone() else {
            self.waiting(ui, world);
            return (Some("Models: the world index is being opened.".into()), None);
        };
        self.poll();
        self.refilter(false);
        let mut action = self.smoke_step(world, state, &ctx);
        ui.add_space(2.0);
        if self.assembling {
            let cx = assembled::Context { data: &data, facts: &self.facts, categories: self.categories.as_deref(), shaders: &self.shaders, cache: &self.cache, root: &self.root };
            kit::toolbar(ui, |ui| {
                mode_switch(ui, &mut self.assembling);
                self.assembled.top_row(ui, &cx, state);
            });
        } else {
            kit::toolbar(ui, |ui| {
                mode_switch(ui, &mut self.assembling);
                let shown = format!("{} of {} models", kit::thousands(self.rows.len() as u64), kit::thousands(data.world.index.models.len() as u64));
                ui.label(egui::RichText::new(shown).color(super::theme::palette().muted));
                if let Some(pass) = &self.pass {
                    let share = pass.done.load(Ordering::Relaxed) as f32 / pass.total.max(1) as f32;
                    ui.add(egui::ProgressBar::new(share).desired_width(160.0).text(format!("reading {} images", pass.total)))
                        .on_hover_text("Names, levels of detail and sizes are read from each model's image; categories once all are read");
                }
                self.scan_button(ui);
                if !self.message.is_empty() {
                    kit::message(ui, &self.message);
                }
            });
        }
        ui.add_space(4.0);
        if self.assembling {
            let cx = assembled::Context { data: &data, facts: &self.facts, categories: self.categories.as_deref(), shaders: &self.shaders, cache: &self.cache, root: &self.root };
            let line = self.assembled.show(ui, &cx, state);
            return (line, action);
        }
        egui::Panel::left("model-list").resizable(true).default_size((ui.available_width() * 0.42).clamp(520.0, 700.0)).size_range(360.0..=1000.0).frame(kit::panel_frame()).show(ui, |ui| self.list(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show(ui, |ui| {
            let context = pane::Context {
                data: &data,
                facts: self.selected.and_then(|n| self.facts.get(n as usize)?.as_ref()),
                category: self.selected.and_then(|n| self.category(n)),
                shaders: &self.shaders,
            };
            if let Some(a) = self.pane.show(ui, &context, world, state) {
                action = Some(a);
            }
        });
        (Some(self.status(&data)), action)
    }

    fn waiting(&mut self, ui: &mut egui::Ui, world: &mut WorldView) {
        if world.opening() {
            ui.horizontal(|ui| {
                ui.add(egui::ProgressBar::new(world.progress()).show_percentage().desired_width(300.0));
                ui.weak("Opening the world index of every scanned archive of the folder.");
            });
        } else if world.has_index() {
            world.start(ui.ctx());
        } else {
            ui.horizontal(|ui| {
                if ui.button("Build the world index").clicked() {
                    world.start(ui.ctx());
                }
                ui.weak("Models are listed from the world index: one pass over each scanned archive of the folder.");
            });
        }
    }

    fn status(&self, data: &Data) -> String {
        let models = data.world.index.models.len();
        let unknown = self.categories.as_ref().map(|c| c.iter().filter(|&&c| c == Category::Unknown).count());
        format!(
            "{models} models in {} archives; {} of them read{}. {} (Found by what their images state; the table of contents is not read.)",
            data.archives.len(),
            self.read,
            unknown.map_or_else(String::new, |u| format!(", {u} of unknown category")),
            gpu_textures(&self.pane.view.gpu)
        )
    }
}

/// What textures a view has on the GPU, in a sentence.
pub fn gpu_textures(gpu: &std::sync::Mutex<crate::gui::gpu::Gpu>) -> String {
    gpu.lock().map_or_else(|_| String::new(), |g| format!("On the GPU: {} of {} textures.", size_text(g.texture_bytes as u64), g.textures()))
}

/// Models one at a time, or assembled.
fn mode_switch(ui: &mut egui::Ui, assembling: &mut bool) {
    kit::segmented(
        ui,
        assembling,
        &[
            (false, "Models", "Every model, one at a time"),
            (true, "Assembled", "Vehicles with their wheels and parts, weapons with attachments, characters and animals from their parts"),
        ],
    );
    kit::divider(ui);
}

fn start_scan(cache: &Path, files: Vec<PathBuf>, ctx: &egui::Context) -> ScanRest {
    let (done, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
    let (send, result) = channel();
    let (cache, ctx) = (cache.to_path_buf(), ctx.clone());
    let (told, stopped) = (Arc::clone(&done), Arc::clone(&stop));
    std::thread::spawn(move || {
        let mut scanned = 0;
        let mut outcome = Ok(0);
        for file in files {
            let mapped = match vg_content::map::Mapped::open(&file) {
                Ok(m) => m,
                Err(e) => {
                    outcome = Err(e.to_string());
                    break;
                }
            };
            let index = vg_content::scan::scan(&cache, &file, mapped.bytes(), &mut |at, _| {
                told.store(at, Ordering::Release);
                ctx.request_repaint();
                !stopped.load(Ordering::Acquire)
            });
            match index {
                Ok(i) if i.complete() => scanned += 1,
                Ok(_) => {
                    outcome = Err("stopped; what was scanned is kept".into());
                    break;
                }
                Err(e) => {
                    outcome = Err(e.to_string());
                    break;
                }
            }
            outcome = Ok(scanned);
        }
        let _ = send.send(outcome);
        ctx.request_repaint();
    });
    ScanRest { done, stop, result }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_match_by_name_or_hash() {
        assert!(matches("", None, 1));
        assert!(matches("lamp", Some("Street_Lamp_01"), 1));
        assert!(matches("00ab", None, 0x00ab_cdef));
        assert!(!matches("pole", Some("Street_Lamp_01"), 0x00ab_cdef));
    }

    #[test]
    fn an_archive_without_a_whole_scan_is_unscanned() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hello").unwrap();
        let mut header = vec![0u8; 64];
        header[..4].copy_from_slice(vg_game::rpf::MAGIC);
        std::fs::write(dir.path().join("a.rpf"), &header).unwrap();
        let cache = dir.path().join("cache");
        assert_eq!(unscanned(&cache, dir.path()), [dir.path().join("a.rpf")]);
    }
}
