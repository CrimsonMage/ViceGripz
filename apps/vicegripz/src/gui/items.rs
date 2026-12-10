//! An archive's payloads in the window: the list a scan made (or the scan
//! itself, with its progress), a filter by kind, and the payload picked as
//! text, as a hex view or, for an audio bank, as its streams with a play
//! button.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use vg_content::audio::Sound;
use vg_content::map::Mapped;
use vg_content::scan::{self, Index, Item, Kind};

use super::kit;
use super::theme;
use super::audio_out::Player;
use super::state::State;
use super::tree::size_text;
use super::view3d::{Instance, View3d};
use super::worker::{Job, PREVIEW, Preview, SharedLibrary, Worker};

/// A scan running on a thread of its own.
struct ScanTask {
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Index, String>>,
}

fn start_scan(cache: &Path, path: &Path, file: &Arc<Mapped>, ctx: &egui::Context) -> ScanTask {
    let (done, stop) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (send, result) = channel();
    let (cache, path, file, ctx) = (
        cache.to_path_buf(),
        path.to_path_buf(),
        Arc::clone(file),
        ctx.clone(),
    );
    let (told, stopped) = (Arc::clone(&done), Arc::clone(&stop));
    std::thread::spawn(move || {
        let index = scan::scan(&cache, &path, file.bytes(), &mut |at, _| {
            told.store(at, Ordering::Release);
            ctx.request_repaint();
            !stopped.load(Ordering::Acquire)
        });
        let _ = send.send(index.map_err(|e| e.to_string()));
        ctx.request_repaint();
    });
    ScanTask { done, stop, result }
}

/// What a sound asked of the worker is for.
enum Wanted {
    /// Playing; the bank's offset and the stream, to know it again.
    Play((u64, usize)),
    Export(PathBuf),
}

pub struct ItemsView {
    path: PathBuf,
    file: Arc<Mapped>,
    cache: PathBuf,
    index: Option<Index>,
    scan: Option<ScanTask>,
    kind: Option<Kind>,
    /// The items the filter lets through.
    rows: Vec<u32>,
    pub selected: Option<usize>,
    scroll: bool,
    preview: Option<Preview>,
    /// The ticket of the preview asked of the worker.
    waiting: Option<u64>,
    stream: Option<usize>,
    sound: Option<(u64, Wanted)>,
    player: Player,
    /// The bank's offset and the stream the player holds.
    played: Option<(u64, usize)>,
    /// The last thing that happened: an export, an error.
    message: String,
    /// The dump's folder and its texture databases, for a model's
    /// textures.
    root: PathBuf,
    library: SharedLibrary,
    /// The model picked, drawn on the GPU: the view, where the model
    /// stands in it, and what it is.
    view: View3d,
    instances: Vec<Instance>,
    facts: String,
}

/// Items behind the first of a memory image handed to the reader: its
/// pages are among them.
const IMAGE_ITEMS: usize = 512;

/// The list's columns.
const COLUMNS: [kit::Column; 4] = [kit::num("#", 72.0), kit::col("Kind", 90.0), kit::num("Size", 90.0), kit::col("What", 120.0)];

/// A payload's cells in [`COLUMNS`].
fn cells(index: usize, item: &Item) -> [String; 4] {
    let what = match item.kind {
        Kind::AudioBank => format!("{} streams", item.count),
        Kind::Video => format!("{} frames", item.count),
        Kind::Tagged => item.head_text(),
        _ => String::new(),
    };
    [index.to_string(), item.kind.name().to_owned(), size_text(item.unpacked), what]
}


/// Seconds as minutes and seconds.
fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

#[cfg(test)]
fn row_text(index: usize, item: &Item) -> String {
    let what = match item.kind {
        Kind::AudioBank => format!("{} streams", item.count),
        Kind::Video => format!("{} frames", item.count),
        Kind::Tagged => item.head_text(),
        _ => String::new(),
    };
    format!(
        "{index:>8}  {:<9} {:>10}  {what}",
        item.kind.name(),
        size_text(item.unpacked)
    )
}

fn hex_row(bytes: &[u8], row: usize) -> String {
    let line = &bytes[row * 16..bytes.len().min(row * 16 + 16)];
    let hex: Vec<String> = line.iter().map(|b| format!("{b:02x}")).collect();
    let text: String = line
        .iter()
        .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' })
        .collect();
    format!("{:08x}  {:<47}  {text}", row * 16, hex.join(" "))
}

impl ItemsView {
    pub fn new(
        path: &Path,
        file: Arc<Mapped>,
        cache: &Path,
        index: Option<Index>,
        root: &Path,
        library: SharedLibrary,
    ) -> ItemsView {
        let mut view = ItemsView {
            path: path.to_path_buf(),
            file,
            cache: cache.to_path_buf(),
            index: None,
            scan: None,
            kind: None,
            rows: Vec::new(),
            selected: None,
            scroll: false,
            preview: None,
            waiting: None,
            stream: None,
            sound: None,
            player: Player::default(),
            played: None,
            message: String::new(),
            root: root.to_path_buf(),
            library,
            view: View3d::new(),
            instances: Vec::new(),
            facts: String::new(),
        };
        view.set_index(index);
        view
    }

    fn items(&self) -> &[Item] {
        self.index.as_ref().map_or(&[], |i| &i.items)
    }

    pub fn has_items(&self) -> bool {
        !self.items().is_empty()
    }

    fn set_index(&mut self, index: Option<Index>) {
        self.index = index;
        self.filter();
    }

    fn filter(&mut self) {
        let kind = self.kind;
        self.rows = (0..self.items().len())
            .filter(|&i| kind.is_none_or(|k| self.items()[i].kind == k))
            .map(|i| i as u32)
            .collect();
    }

    pub fn select(&mut self, index: usize, worker: &mut Worker) {
        let Some(item) = self.items().get(index).copied() else {
            return;
        };
        self.selected = Some(index);
        self.scroll = true;
        self.preview = None;
        self.instances.clear();
        self.stream = None;
        self.message.clear();
        let image = vg_content::image::group(self.items(), index);
        let image = image.map_or_else(Vec::new, |range| {
            let end = (range.start + IMAGE_ITEMS).min(self.items().len());
            self.items()[range.start..end].to_vec()
        });
        self.waiting = Some(worker.send(Job::Preview {
            file: Arc::clone(&self.file),
            item,
            image,
            root: self.root.clone(),
            library: Arc::clone(&self.library),
        }));
    }

    pub fn settled(&self) -> bool {
        let uploaded = self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        self.waiting.is_none() && self.sound.is_none() && uploaded
    }

    /// Hands a model that was read to the GPU and looks at it.
    fn show_model(&mut self, model: super::worker::ModelPreview) {
        let (low, high) = (model.low, model.high);
        let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let diagonal = (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt();
        self.view.look_at(middle, diagonal.max(1e-3) * 1.25);
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        self.instances = vec![Instance::plain(0, identity, low, high)];
        self.facts = model.facts;
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
            for (id, decoded) in model.textures {
                decoded.give(&mut gpu, id);
            }
            gpu.add_model(0, model.model);
        }
    }

    pub fn preview(&mut self, ticket: u64, result: Result<Preview, String>) {
        if self.waiting.take_if(|t| *t == ticket).is_none() {
            return;
        }
        match result {
            Ok(Preview::Model(model)) => self.show_model(*model),
            Ok(preview) => self.preview = Some(preview),
            Err(e) => self.message = format!("Not read: {e}"),
        }
    }

    /// A decoded stream comes back: play it or write it.
    pub fn sound(&mut self, ticket: u64, result: Result<Sound, String>) {
        let Some((_, wanted)) = self.sound.take_if(|(t, _)| *t == ticket) else {
            return;
        };
        let done = result.and_then(|sound| match wanted {
            Wanted::Play(key) => {
                let seconds = sound.seconds();
                let output = self.player.load(sound);
                self.played = Some(key);
                Ok(format!("{seconds:.1} s, {output}"))
            }
            Wanted::Export(out) => {
                std::fs::write(&out, sound.wav()).map_err(|e| e.to_string())?;
                Ok(format!(
                    "{:.1} s written to {}",
                    sound.seconds(),
                    out.display()
                ))
            }
        });
        self.message = done.unwrap_or_else(|e| e);
    }

    pub fn exported(&mut self, result: Result<String, String>) {
        self.message = result.unwrap_or_else(|e| e);
    }

    fn poll_scan(&mut self) {
        let Some(result) = self.scan.as_ref().and_then(|s| s.result.try_recv().ok()) else {
            return;
        };
        self.scan = None;
        match result {
            Ok(index) => self.set_index(Some(index)),
            Err(e) => self.message = format!("The scan failed: {e}"),
        }
    }

    fn scan_bar(&mut self, ui: &mut egui::Ui) {
        let total = self.file.bytes().len() as u64;
        ui.horizontal(|ui| {
            if let Some(scan) = &self.scan {
                let done = scan.done.load(Ordering::Acquire);
                ui.add(
                    egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                        .desired_width(240.0)
                        .show_percentage(),
                );
                if kit::button(ui, kit::glyph::STOP, "Stop", "Stop scanning; what was scanned is kept").clicked() {
                    scan.stop.store(true, Ordering::Release);
                }
                return;
            }
            let label = match &self.index {
                Some(index) if index.complete() => return,
                Some(index) => format!(
                    "Go on scanning (at {} of {})",
                    size_text(index.resume),
                    size_text(total)
                ),
                None => format!("Scan for payloads ({})", size_text(total)),
            };
            if theme::primary(ui, &label).on_hover_text("Find the payloads by what marks them (the table of contents is not readable)").clicked() {
                self.scan = Some(start_scan(&self.cache, &self.path, &self.file, ui.ctx()));
            }
        });
    }

    fn kind_filter(&mut self, ui: &mut egui::Ui) {
        let before = self.kind;
        egui::ComboBox::from_id_salt("kind")
            .selected_text(self.kind.map_or("Every kind", Kind::name))
            .width(130.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.kind, None, "Every kind");
                for kind in Kind::ALL {
                    ui.selectable_value(&mut self.kind, Some(kind), kind.name());
                }
            });
        if before != self.kind {
            self.filter();
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, worker: &mut Worker) {
        self.scan_bar(ui);
        kit::toolbar(ui, |ui| {
            self.kind_filter(ui);
            kit::label(ui, &format!("{} of {} payloads", kit::thousands(self.rows.len() as u64), kit::thousands(self.items().len() as u64)));
        });
        kit::header(ui, &COLUMNS, None, 0.0);
        let height = kit::LIST_ROW;
        let mut area = egui::ScrollArea::vertical().auto_shrink(false);
        if std::mem::take(&mut self.scroll) {
            let row = self.selected.and_then(|s| self.rows.iter().position(|&r| r as usize == s));
            area = area.vertical_scroll_offset((row.unwrap_or(0) as f32 - 4.0).max(0.0) * height);
        }
        let mut picked = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, height, self.rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in range {
                let index = self.rows[row] as usize;
                let cells = cells(index, &self.items()[index]);
                let cells: Vec<&str> = cells.iter().map(String::as_str).collect();
                if kit::row(ui, row, self.selected == Some(index), &COLUMNS, &cells, None).clicked() {
                    picked = Some(index);
                }
            }
        });
        if let Some(index) = picked {
            self.select(index, worker);
            self.scroll = false;
        }
    }

    fn facts(&self, ui: &mut egui::Ui, item: &Item) {
        let stored = if item.packed { format!("{} zlib streams", item.count) } else { "stored".into() };
        kit::props(
            ui,
            "payload",
            &[
                ("Kind", kit::Value::Text(item.kind.name().to_owned())),
                ("Offset", kit::Value::Tag(format!("{:#x}", item.offset))),
                ("Size", kit::Value::Text(format!("{} in the file, {} unpacked", size_text(item.size), size_text(item.unpacked)))),
                ("Stored as", kit::Value::Text(stored)),
            ],
        );
    }

    /// Play or pause, stop, and where the sound is (dragged to seek).
    fn transport(&mut self, ui: &mut egui::Ui, worker: &mut Worker, item: Item) {
        let picked = self.stream.map(|stream| (item.offset, stream));
        let held = picked.is_some() && picked == self.played && self.player.loaded();
        if self.player.playing() {
            if kit::button(ui, kit::glyph::PAUSE, "Pause", "Pause the stream").clicked() {
                self.player.pause();
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        } else if kit::button_enabled(ui, picked.is_some(), kit::glyph::PLAY, "Play", "Play the stream picked").clicked() {
            if held {
                self.player.resume();
            } else if let Some(key) = picked {
                let file = Arc::clone(&self.file);
                let job = Job::Sound { file, item, stream: key.1 };
                self.sound = Some((worker.send(job), Wanted::Play(key)));
            }
        }
        if kit::button_enabled(ui, self.player.loaded(), kit::glyph::STOP, "Stop", "Stop, back to the start").clicked() {
            self.player.stop();
        }
        if self.player.loaded() {
            self.seek_bar(ui);
        }
    }

    /// Where the sound is, and its length; dragged to seek.
    fn seek_bar(&mut self, ui: &mut egui::Ui) {
        let (mut at, length) = (self.player.position(), self.player.duration());
        let slider = egui::Slider::new(&mut at, 0.0..=length.max(0.001)).show_value(false);
        if ui.add(slider).on_hover_text("Drag to seek").changed() {
            self.player.seek(at);
        }
        ui.label(format!("{} / {}", clock(at), clock(length)));
    }

    fn bank(&mut self, ui: &mut egui::Ui, worker: &mut Worker, item: Item) {
        if !matches!(self.preview, Some(Preview::Bank(_))) {
            return;
        }
        ui.horizontal(|ui| self.transport(ui, worker, item));
        let Some(Preview::Bank(streams)) = &self.preview else {
            return;
        };
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let mut picked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            height,
            streams.len(),
            |ui, range| {
                for n in range {
                    let s = &streams[n];
                    let format = s.format.map_or_else(
                        || "no format".to_owned(),
                        |f| {
                            format!(
                                "{:>7.2} s  {} ch  {:>5} Hz",
                                s.seconds().unwrap_or(0.0),
                                f.channels,
                                f.rate
                            )
                        },
                    );
                    let note = s.unreadable().unwrap_or("");
                    let text = format!("{n:>6}  {:08x}  {format}  {note}", s.id);
                    if ui
                        .selectable_label(
                            self.stream == Some(n),
                            egui::RichText::new(text).monospace(),
                        )
                        .clicked()
                    {
                        picked = Some(n);
                    }
                }
            },
        );
        if picked.is_some() {
            self.stream = picked;
        }
    }

    fn content(&mut self, ui: &mut egui::Ui, item: &Item) {
        if !self.instances.is_empty() {
            kit::note(ui, &self.facts);
            let rect = self.view.show(ui, &self.instances).rect;
            kit::floating_toolbar(ui, "payload-view", rect, egui::Align2::LEFT_BOTTOM, |ui| {
                self.view.controls(ui);
                kit::overflow(ui, "More: shading, rays, the sun, the backdrop", |ui| self.view.more_controls(ui));
            });
            return;
        }
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let area = egui::ScrollArea::both().auto_shrink(false);
        match &self.preview {
            Some(Preview::Text(lines)) => {
                area.show_rows(ui, height, lines.len(), |ui, range| {
                    for line in &lines[range] {
                        ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                    }
                });
            }
            Some(Preview::Bytes(bytes)) => {
                if item.unpacked > PREVIEW as u64 {
                    ui.weak(format!(
                        "The first {} of {}.",
                        size_text(PREVIEW as u64),
                        size_text(item.unpacked)
                    ));
                }
                area.show_rows(ui, height, bytes.len().div_ceil(16), |ui, range| {
                    for row in range {
                        ui.add(
                            egui::Label::new(egui::RichText::new(hex_row(bytes, row)).monospace())
                                .extend(),
                        );
                    }
                });
            }
            Some(Preview::Bank(_) | Preview::Model(_)) => {}
            None if self.waiting.is_some() => {
                ui.spinner();
            }
            None => {}
        }
    }

    /// Writes the payload picked, or the stream picked of a bank, into the
    /// export folder.
    fn export(&mut self, worker: &mut Worker, index: usize, item: Item, state: &State) {
        let stem = self
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = match (item.kind, self.stream) {
            (Kind::AudioBank, Some(stream)) => format!("{stem}-{index}-stream{stream}.wav"),
            (kind, _) if kind.is_text() => format!("{stem}-{index}.txt"),
            _ => format!("{stem}-{index}.bin"),
        };
        let out = match state.target(&name) {
            Ok(out) => out,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        let file = Arc::clone(&self.file);
        match (item.kind, self.stream) {
            (Kind::AudioBank, Some(stream)) => {
                self.sound = Some((
                    worker.send(Job::Sound { file, item, stream }),
                    Wanted::Export(out),
                ));
            }
            _ => {
                worker.send(Job::Export { file, item, out });
            }
        }
    }

    /// Draws the view; a line for the status bar.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        worker: &mut Worker,
        state: &mut State,
    ) -> Option<String> {
        self.poll_scan();
        egui::Panel::left("payloads")
            .default_size(460.0)
            .size_range(320.0..=900.0)
            .frame(kit::panel_frame())
            .show(ui, |ui| self.list(ui, worker));
        let picked = self.selected.and_then(|i| Some((i, *self.items().get(i)?)));
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show(ui, |ui| {
            let Some((index, item)) = picked else {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    ui.label(egui::RichText::new("Pick a payload from the list").color(theme::palette().dim).size(theme::HEADING));
                });
                return;
            };
            let what = if self.stream.is_some() { "stream as WAV" } else { "payload" };
            let export = kit::toolbar(ui, |ui| kit::export(ui, &mut state.export, &format!("Export {what}"), "Write it into the folder named"));
            if export {
                self.export(worker, index, item, state);
            }
            self.facts(ui, &item);
            if !self.message.is_empty() {
                kit::note(ui, &self.message);
            }
            ui.add_space(4.0);
            self.bank(ui, worker, item);
            self.content(ui, &item);
        });
        Some(self.status())
    }

    fn status(&self) -> String {
        match &self.index {
            None => "Not scanned yet: the archive's table of contents is not readable, a scan finds its payloads by what marks them.".into(),
            Some(index) if !index.complete() => format!(
                "Scanned to {} of {}: {} payloads so far, unnamed (the table of contents is not readable).",
                size_text(index.resume),
                size_text(index.file_size),
                index.items.len()
            ),
            Some(index) => format!(
                "{} payloads found by what marks them, unnamed: the table of contents is not readable; 'unread' ones are neither zlib streams nor known stored files.",
                index.items.len()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_the_list_and_of_the_hex_view() {
        let item = Item {
            offset: 0x1000,
            size: 300,
            unpacked: 2048,
            count: 1,
            kind: Kind::Tagged,
            packed: true,
            head: *b"PSIN\0\0\0\0",
        };
        assert_eq!(row_text(7, &item), "       7  tagged       2.0 KiB  PSIN");
        let bytes: Vec<u8> = (0..20u8).map(|b| b + 0x3a).collect();
        assert_eq!(
            hex_row(&bytes, 0),
            "00000000  3a 3b 3c 3d 3e 3f 40 41 42 43 44 45 46 47 48 49  :;<=>?@ABCDEFGHI"
        );
        assert_eq!(
            hex_row(&bytes, 1),
            format!("00000010  {:<47}  JKLM", "4a 4b 4c 4d")
        );
    }
}
