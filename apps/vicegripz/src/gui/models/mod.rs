//! The Models view: every model the scanned archives of the folder hold,
//! as a list with a filter by text, kind and category, and the one picked
//! alone in a 3D view (`pane.rs`).
//!
//! The list comes from the world index at once (each model's hash, kind,
//! archive and box); a pass over the models' system segments
//! (`pass.rs`) then fills in names, levels of detail, sizes and, once all
//! are read, the categories (`vg_content::catalogue`). Triangles
//! need a model's buffers and are read for the rows that come into view.

mod assembled;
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
            assembled: assembled::Assembled::new(),
            assembling: false,
        }
    }

    /// Nothing is being read or uploaded, and no step is left.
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

    fn row_text(&self, data: &Data, n: u32) -> String {
        let m = &data.world.index.models[n as usize];
        let name = self.name(n).map_or_else(|| format!("{:08x}", m.name), str::to_owned);
        let facts = self.facts[n as usize].as_ref();
        let lods = facts.map_or_else(|| "…".to_owned(), |f| f.lods().to_string());
        let tris = match self.triangles.get(&n) {
            Some(t) if t[0] == u32::MAX => "?".to_owned(),
            Some(t) => t.iter().find(|&&c| c > 0).map_or(0, |&c| c).to_string(),
            None => "…".to_owned(),
        };
        let bytes = facts.map_or_else(|| "…".to_owned(), |f| size_text(f.bytes));
        let category = self.category(n).map_or("…", Category::short);
        let archive = Self::archive_name(data, m);
        format!(
            "{name:<38.38} {:<14.14} {} {category:<13.13} {tris:>8} {lods:>2} {:>7.1} {bytes:>10}",
            archive.trim_end_matches(".rpf"),
            kind_short(m.root),
            across(m)
        )
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Filter");
            if ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("name or hash").desired_width(200.0)).changed() {
                self.stale = true;
            }
            let before = self.kind;
            egui::ComboBox::from_id_salt("model-kind")
                .selected_text(self.kind.map_or("every kind", kind_name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.kind, None, "every kind");
                    for k in [Root::Drawable, Root::Fragment, Root::Dictionary] {
                        ui.selectable_value(&mut self.kind, Some(k), kind_name(k));
                    }
                });
            if before != self.kind {
                self.stale = true;
            }
            self.category_filter(ui);
        });
    }

    fn category_filter(&mut self, ui: &mut egui::Ui) {
        let Some(categories) = &self.categories else {
            ui.weak("categories once every model is read");
            return;
        };
        let mut counts = [0usize; Category::ALL.len()];
        for c in categories {
            counts[*c as usize] += 1;
        }
        let before = self.category;
        egui::ComboBox::from_id_salt("model-category")
            .selected_text(self.category.map_or("every category", Category::name))
            .width(220.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.category, None, format!("every category ({})", categories.len()));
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

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Sort by");
            for (sort, label) in [
                (Sort::Name, "name"),
                (Sort::Archive, "archive"),
                (Sort::Kind, "kind"),
                (Sort::Category, "category"),
                (Sort::Across, "size across"),
                (Sort::Bytes, "bytes"),
            ] {
                if ui.selectable_label(self.sort == sort, label).clicked() && self.sort != sort {
                    self.sort = sort;
                    self.stale = true;
                }
            }
        });
        let head = format!(
            "{:<38} {:<14} {} {:<13} {:>8} {:>2} {:>7} {:>10}",
            "name (or hash)", "archive", "kind", "category", "tris", "LD", "across", "image"
        );
        ui.add(egui::Label::new(egui::RichText::new(head).monospace().strong()).extend());
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        let Some(data) = self.data.clone() else {
            return;
        };
        self.filters(ui);
        self.progress_line(ui, &data);
        self.header(ui);
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let spacing = ui.spacing().item_spacing.y;
        let mut area = egui::ScrollArea::both().auto_shrink(false).id_salt("model-rows");
        if std::mem::take(&mut self.scroll) {
            let row = self.selected.and_then(|s| self.rows.iter().position(|&r| r == s));
            area = area.vertical_scroll_offset(row.unwrap_or(0) as f32 * (height + spacing));
        }
        let mut picked = None;
        let rows = std::mem::take(&mut self.rows);
        area.show_rows(ui, height, rows.len(), |ui, range| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for &n in &rows[range] {
                if self.asked.insert(n)
                    && let Some(details) = &self.details
                {
                    details.ask(n);
                }
                let text = egui::RichText::new(self.row_text(&data, n)).monospace();
                ui.horizontal(|ui| {
                    swatch(ui, self.category(n).map_or([0.0, 0.0, 0.0, 0.0], Category::colour));
                    if ui.selectable_label(self.selected == Some(n), text).clicked() {
                        picked = Some(n);
                    }
                });
            }
        });
        self.rows = rows;
        if let Some(n) = picked {
            self.select(n, ui.ctx());
        }
    }

    fn progress_line(&mut self, ui: &mut egui::Ui, data: &Data) {
        ui.horizontal(|ui| {
            let models = data.world.index.models.len();
            ui.weak(format!("{} of {models} models", self.rows.len()));
            if let Some(pass) = &self.pass {
                let share = pass.done.load(Ordering::Relaxed) as f32 / pass.total.max(1) as f32;
                ui.add(egui::ProgressBar::new(share).desired_width(140.0).text(format!("reading {} images", pass.total)));
            }
            self.scan_button(ui);
        });
    }

    fn scan_button(&mut self, ui: &mut egui::Ui) {
        if let Some(scan) = &self.scan {
            ui.add(egui::ProgressBar::new(0.0).desired_width(120.0).text(format!("scanning, {}", size_text(scan.done.load(Ordering::Relaxed)))));
            if ui.button("Stop").clicked() {
                scan.stop.store(true, Ordering::Release);
            }
            return;
        }
        let rest = self.unscanned.get_or_insert_with(|| unscanned(&self.cache, &self.root));
        if rest.is_empty() {
            ui.weak("every archive of the folder is scanned");
        } else if ui.button(format!("Scan the other {} archives", rest.len())).clicked() {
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
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.assembling, false, "Models").on_hover_text("Every model, one at a time");
            ui.selectable_value(&mut self.assembling, true, "Assembled")
                .on_hover_text("Vehicles with their wheels and parts, weapons with attachments, characters and animals from their parts");
        });
        if self.assembling {
            let cx = assembled::Context { data: &data, facts: &self.facts, categories: self.categories.as_deref(), shaders: &self.shaders };
            let line = self.assembled.show(ui, &cx, state);
            return (line, action);
        }
        egui::Panel::left("model-list").resizable(true).default_size(600.0).show(ui, |ui| self.list(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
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
            "{models} models in {} archives (from what their images state; no table of contents); {} of them read{}.",
            data.archives.len(),
            self.read,
            unknown.map_or_else(String::new, |u| format!(", {u} of unknown category"))
        )
    }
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
