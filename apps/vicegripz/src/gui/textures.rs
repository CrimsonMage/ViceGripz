//! A texture database in the window: its entries, and the one picked as a
//! picture with its facts.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use eframe::egui;
use vg_content::pixels::{self, Image};
use vg_content::textures::TextureFile;
use vg_game::ttpf::{Codec, Entry, Shape};

use super::kit;
use super::state::State;
use super::theme;
use super::tree::size_text;
use super::worker::{Job, THUMB, Worker};

/// Decoded pictures kept, in bytes of pixels.
const CACHE_BYTES: usize = 256 << 20;
/// The first picture shown of a texture is at most this wide and high.
const FIRST_VIEW: u32 = 2048;

/// Thumbnails kept.
const THUMBS: usize = 1024;
/// A cell of the grid, in points.
const CELL: f32 = THUMB as f32 + 8.0;

/// Entry, mip, slice.
type Key = (usize, u32, u32);

struct Shown {
    key: Key,
    alpha: bool,
    channel: Channel,
    handle: egui::TextureHandle,
    /// Which channels hold one value over the whole picture.
    constant: [bool; 4],
}

/// What of a picture is shown: its colour, or one channel as grey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Rgb,
    One(usize),
}

/// The pixels of `rgba` as shown for `channel`: one channel as grey,
/// or the colour, with its alpha or opaque.
fn shown_pixels(rgba: &[u8], channel: Channel, alpha: bool) -> Vec<egui::Color32> {
    rgba.chunks_exact(4)
        .map(|p| match channel {
            Channel::One(c) => egui::Color32::from_gray(p[c]),
            Channel::Rgb if alpha => egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]),
            Channel::Rgb => egui::Color32::from_rgb(p[0], p[1], p[2]),
        })
        .collect()
}

/// Which channels of `rgba` hold one value (to within 2 of 255) over
/// the whole picture.
fn constant_channels(rgba: &[u8]) -> [bool; 4] {
    std::array::from_fn(|c| {
        let values = rgba.iter().skip(c).step_by(4);
        let (low, high) = values.fold((255u8, 0u8), |(l, h), &v| (l.min(v), h.max(v)));
        high.saturating_sub(low) <= 2
    })
}

/// A line about a picture whose channels look packed: some colour
/// channel the same everywhere while another varies.
fn packed_note(constant: [bool; 4]) -> Option<String> {
    let names = ["R", "G", "B"];
    let flat: Vec<&str> = (0..3).filter(|&c| constant[c]).map(|c| names[c]).collect();
    (!flat.is_empty() && flat.len() < 3).then(|| {
        format!(
            "Looks packed: {} the same everywhere, so likely a mask or data texture that a material combines, not a colour picture.",
            flat.join(", ")
        )
    })
}

pub struct TextureView {
    file: Arc<TextureFile>,
    filter: String,
    /// The entries the filter lets through.
    rows: Vec<u32>,
    pub selected: Option<usize>,
    mip: u32,
    slice: u32,
    alpha: bool,
    pub channel: Channel,
    shown: Option<Shown>,
    /// The picture asked of the worker, with the job's ticket.
    waiting: Option<(Key, u64)>,
    error: Option<String>,
    cache: VecDeque<(Key, Arc<Image>)>,
    /// The list is to show the entry picked.
    scroll: bool,
    /// Thumbnails instead of rows.
    grid: bool,
    thumbs: HashMap<usize, Option<egui::TextureHandle>>,
    /// Thumbnails in the order they came, the oldest first.
    thumb_order: VecDeque<usize>,
    thumbs_asked: HashSet<usize>,
    /// The last export, or why it failed.
    message: String,
}

/// The list's columns.
const COLUMNS: [kit::Column; 5] = [kit::num("#", 60.0), kit::num("Size", 96.0), kit::col("Format", 150.0), kit::num("Mips", 56.0), kit::col("Id", 140.0)];

/// An entry's cells in [`COLUMNS`].
fn cells(index: usize, e: &Entry) -> [String; 5] {
    [index.to_string(), format!("{}\u{d7}{}", e.width, e.height), pixels::format_name(e.format).to_owned(), format!("{}+{}", e.base_mips, e.streamed_mips), format!("{:016x}", e.id)]
}

fn row_text(index: usize, e: &Entry) -> String {
    format!(
        "{index:>6}  {:>5}x{:<5} {:<19} {}+{}",
        e.width,
        e.height,
        pixels::format_name(e.format),
        e.base_mips,
        e.streamed_mips
    )
}

/// Whether an entry's row or id holds every word of the filter.
fn matches(filter: &str, index: usize, e: &Entry) -> bool {
    let text = format!("{} {:016x}", row_text(index, e), e.id).to_lowercase();
    filter
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

fn slices(e: &Entry, mip: u32) -> u32 {
    match e.shape {
        Shape::Volume => (e.depth >> mip).max(1),
        _ => e.depth,
    }
}

impl TextureView {
    pub fn new(file: Arc<TextureFile>, grid: bool) -> TextureView {
        let rows = (0..file.entries().len() as u32).collect();
        TextureView {
            file,
            filter: String::new(),
            rows,
            selected: None,
            mip: 0,
            slice: 0,
            alpha: false,
            channel: Channel::Rgb,
            shown: None,
            waiting: None,
            error: None,
            cache: VecDeque::new(),
            scroll: false,
            grid,
            thumbs: HashMap::new(),
            thumb_order: VecDeque::new(),
            thumbs_asked: HashSet::new(),
            message: String::new(),
        }
    }

    /// Picks an entry and has the list show it.
    pub fn select_and_show(&mut self, index: usize) {
        self.select(index);
        self.scroll = true;
    }

    /// A thumbnail comes back from the worker.
    pub fn thumb(&mut self, ctx: &egui::Context, index: usize, result: Result<Image, String>) {
        self.thumbs_asked.remove(&index);
        let handle = result.ok().map(|image| {
            let size = [image.width as usize, image.height as usize];
            let mut pixels = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
            for (pixel, rgba) in pixels.pixels.iter_mut().zip(image.rgba.chunks_exact(4)) {
                *pixel = egui::Color32::from_rgb(rgba[0], rgba[1], rgba[2]);
            }
            ctx.load_texture("thumb", pixels, egui::TextureOptions::LINEAR)
        });
        self.thumbs.insert(index, handle);
        self.thumb_order.push_back(index);
        while self.thumb_order.len() > THUMBS {
            if let Some(old) = self.thumb_order.pop_front() {
                self.thumbs.remove(&old);
            }
        }
    }

    /// Picks an entry and the mip first shown of it.
    pub fn select(&mut self, index: usize) {
        let Some(e) = self.file.entries().get(index) else {
            return;
        };
        self.selected = Some(index);
        self.slice = 0;
        self.error = None;
        self.message.clear();
        self.mip = match self.file.plan(e) {
            Ok(plan) => plan
                .mips()
                .find(|mip| e.width.max(e.height) >> mip <= FIRST_VIEW)
                .unwrap_or(plan.mips().start),
            Err(_) => 0,
        };
    }

    /// Whether the picture asked for is on screen (or cannot be).
    pub fn settled(&self) -> bool {
        let picture = self.selected.is_none() || self.shown.is_some() || self.error.is_some();
        self.waiting.is_none() && picture && self.thumbs_asked.is_empty()
    }

    /// A picture is on screen.
    #[cfg(test)]
    pub fn has_picture(&self) -> bool {
        self.shown.is_some()
    }

    /// The worker's answer to the job with `ticket`.
    pub fn picture(&mut self, ticket: u64, result: Result<Image, String>) {
        let Some((key, _)) = self.waiting.take_if(|(_, t)| *t == ticket) else {
            return;
        };
        match result {
            Ok(image) => {
                self.cache.push_back((key, Arc::new(image)));
                let mut bytes: usize = self.cache.iter().map(|(_, i)| i.rgba.len()).sum();
                while bytes > CACHE_BYTES && self.cache.len() > 1 {
                    bytes -= self.cache.pop_front().map_or(0, |(_, i)| i.rgba.len());
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn cached(&self, key: Key) -> Option<Arc<Image>> {
        self.cache
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, image)| Arc::clone(image))
    }

    /// Puts the picture for the current choice on screen, from the cache
    /// or by asking the worker.
    fn refresh(&mut self, ctx: &egui::Context, worker: &mut Worker) {
        let Some(index) = self.selected else {
            return;
        };
        let key = (index, self.mip, self.slice);
        if self
            .shown
            .as_ref()
            .is_some_and(|s| s.key == key && s.alpha == self.alpha && s.channel == self.channel)
        {
            return;
        }
        if let Some(image) = self.cached(key) {
            self.waiting = None;
            self.upload(ctx, key, &image);
        } else if self.waiting.is_none_or(|(k, _)| k != key) && self.error.is_none() {
            let ticket = worker.send(Job::Decode {
                file: Arc::clone(&self.file),
                index,
                mip: self.mip,
                slice: self.slice,
            });
            self.waiting = Some((key, ticket));
        }
    }

    fn upload(&mut self, ctx: &egui::Context, key: Key, image: &Image) {
        let side = ctx.input(|i| i.max_texture_side);
        let size = [image.width as usize, image.height as usize];
        if size[0].max(size[1]) > side {
            self.error = Some(format!(
                "{}x{} is more than this display's textures hold ({side}): pick a smaller mip",
                size[0], size[1]
            ));
            return;
        }
        let mut pixels = egui::ColorImage::from_rgba_unmultiplied(size, &image.rgba);
        pixels.pixels = shown_pixels(&image.rgba, self.channel, self.alpha);
        let options = egui::TextureOptions {
            magnification: egui::TextureFilter::Nearest,
            ..egui::TextureOptions::LINEAR
        };
        self.shown = Some(Shown {
            key,
            alpha: self.alpha,
            channel: self.channel,
            handle: ctx.load_texture("texture", pixels, options),
            constant: constant_channels(&image.rgba),
        });
    }

    fn filter_changed(&mut self) {
        let entries = self.file.entries();
        self.rows = (0..entries.len())
            .filter(|&i| matches(&self.filter, i, &entries[i]))
            .map(|i| i as u32)
            .collect();
        // A whole id typed: go to its texture.
        let whole_id = self.filter.trim().len() == 16 && self.rows.len() == 1;
        if whole_id {
            self.select_and_show(self.rows[0] as usize);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, worker: &mut Worker) {
        kit::toolbar(ui, |ui| {
            if kit::search(ui, &mut self.filter, "Size, format or id", 200.0).changed() {
                self.filter_changed();
            }
            kit::segmented(ui, &mut self.grid, &[(false, "List", "The textures as rows"), (true, "Thumbnails", "The textures as pictures, decoded as they come into view")]);
        });
        ui.label(egui::RichText::new(format!("{} of {} textures", self.rows.len(), self.file.entries().len())).color(theme::palette().muted));
        let picked = if self.grid {
            self.grid_rows(ui, worker)
        } else {
            kit::header(ui, &COLUMNS, None, 0.0);
            self.text_rows(ui)
        };
        if let Some(index) = picked {
            self.select(index);
        }
    }

    /// A scroll area that shows the row of the entry picked, once, if
    /// that was asked for.
    fn area(&mut self, ui: &egui::Ui, row_height: f32, per_row: usize) -> egui::ScrollArea {
        let area = egui::ScrollArea::vertical().auto_shrink(false);
        if !std::mem::take(&mut self.scroll) {
            return area;
        }
        let at = self
            .selected
            .and_then(|s| self.rows.iter().position(|&r| r as usize == s));
        let row = at.unwrap_or(0) / per_row.max(1);
        area.vertical_scroll_offset(row as f32 * (row_height + ui.spacing().item_spacing.y))
    }

    fn text_rows(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let height = kit::LIST_ROW;
        let mut picked = None;
        let area = self.area(ui, height, 1);
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, height, self.rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in range {
                let index = self.rows[row] as usize;
                let cells = cells(index, &self.file.entries()[index]);
                let cells: Vec<&str> = cells.iter().map(String::as_str).collect();
                if kit::row(ui, row, self.selected == Some(index), &COLUMNS, &cells, None).clicked() {
                    picked = Some(index);
                }
            }
        });
        picked
    }

    /// Rows of thumbnails; those in view are asked of the worker.
    fn grid_rows(&mut self, ui: &mut egui::Ui, worker: &mut Worker) -> Option<usize> {
        let per_row =
            ((ui.available_width() / (CELL + ui.spacing().item_spacing.x)) as usize).max(1);
        let mut picked = None;
        let rows = self.rows.len().div_ceil(per_row);
        self.area(ui, CELL, per_row)
            .show_rows(ui, CELL, rows, |ui, range| {
                for row in range {
                    ui.horizontal(|ui| {
                        let cells = self.rows.iter().skip(row * per_row).take(per_row);
                        for index in cells.map(|&r| r as usize).collect::<Vec<_>>() {
                            if self.cell(ui, worker, index) {
                                picked = Some(index);
                            }
                        }
                    });
                }
            });
        picked
    }

    /// One thumbnail; whether it was clicked.
    fn cell(&mut self, ui: &mut egui::Ui, worker: &mut Worker, index: usize) -> bool {
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(CELL), egui::Sense::click());
        if self.selected == Some(index) {
            ui.painter()
                .rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
        }
        match self.thumbs.get(&index) {
            Some(Some(handle)) => {
                let size = handle.size_vec2();
                let scale = (THUMB as f32 / size.x.max(size.y)).min(4.0);
                let at = egui::Rect::from_center_size(rect.center(), size * scale);
                egui::Image::from_texture(handle).paint_at(ui, at);
            }
            Some(None) => {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "?",
                    egui::FontId::monospace(14.0),
                    ui.visuals().weak_text_color(),
                );
            }
            None => {
                if self.thumbs_asked.len() < 64 && self.thumbs_asked.insert(index) {
                    worker.send(Job::Thumb {
                        file: Arc::clone(&self.file),
                        index,
                    });
                }
            }
        }
        let e = &self.file.entries()[index];
        response.on_hover_text(row_text(index, e)).clicked()
    }

    fn controls(&mut self, ui: &mut egui::Ui, e: &Entry, state: &mut State) -> bool {
        let before = (self.mip, self.slice);
        let export = kit::toolbar(ui, |ui| {
            if let Ok(plan) = self.file.plan(e) {
                let mips = plan.mips();
                self.mip = self.mip.clamp(mips.start, mips.end.saturating_sub(1).max(mips.start));
                if mips.len() > 1 {
                    kit::label(ui, "Mip");
                    ui.add(egui::Slider::new(&mut self.mip, mips.start..=mips.end - 1)).on_hover_text("The mip shown: 0 is the largest");
                }
            }
            let count = slices(e, self.mip);
            self.slice = self.slice.min(count - 1);
            if count > 1 {
                kit::label(ui, "Slice");
                ui.add(egui::Slider::new(&mut self.slice, 0..=count - 1)).on_hover_text("The slice of an array, a cube's face or a volume's layer");
            }
            kit::divider(ui);
            kit::segmented(
                ui,
                &mut self.channel,
                &[
                    (Channel::Rgb, "RGB", "The colour"),
                    (Channel::One(0), "R", "The red channel as grey (packed textures keep masks or data in single channels)"),
                    (Channel::One(1), "G", "The green channel as grey"),
                    (Channel::One(2), "B", "The blue channel as grey"),
                    (Channel::One(3), "A", "The alpha channel as grey"),
                ],
            );
            kit::toggle_enabled(ui, self.channel == Channel::Rgb, &mut self.alpha, "", "Alpha", "Blend the colour over a checkerboard by its alpha");
            kit::divider(ui);
            kit::field(ui, &mut state.export, "export folder", 220.0);
            kit::button(ui, kit::glyph::EXPORT, "Export PNG", "The picture on screen as PNG, into the folder named").clicked()
        });
        if let Some(note) = self.shown.as_ref().and_then(|s| packed_note(s.constant)) {
            kit::note(ui, &note);
        }
        if before != (self.mip, self.slice) {
            self.error = None;
        }
        export
    }

    fn facts(&self, ui: &mut egui::Ui, e: &Entry) {
        let mut codecs: Vec<String> = Vec::new();
        let chunks = self.file.chunks(e);
        for chunk in chunks {
            let name = match chunk.codec {
                Codec::Stored => "stored".to_owned(),
                Codec::Zlib => "zlib".to_owned(),
                Codec::BcPack(bc) => format!("BCPack BC{bc}"),
                Codec::Both(bc) => format!("zlib + BCPack BC{bc}"),
            };
            if !codecs.contains(&name) {
                codecs.push(name);
            }
        }
        let packed: u64 = chunks.iter().map(|c| c.packed).sum();
        let depth = if e.depth > 1 { format!(" \u{d7} {}", e.depth) } else { String::new() };
        let left = [
            ("Id", kit::Value::Mono(format!("{:016x}", e.id))),
            ("Size", kit::Value::Mono(format!("{} \u{d7} {}{depth}", e.width, e.height))),
            ("Format", kit::Value::Text(format!("{}, {:?}", pixels::format_name(e.format), e.shape))),
            ("Mips", kit::Value::Text(format!("{} kept + {} streamed", e.base_mips, e.streamed_mips))),
        ];
        let right = [
            ("Bytes", kit::Value::Text(format!("{} unpacked, {} packed", size_text(e.span), size_text(packed)))),
            ("Chunks", kit::Value::Text(format!("{} ({})", chunks.len(), codecs.join(", ")))),
            ("Shown", kit::Value::Mono(format!("mip {}: {} \u{d7} {}", self.mip, (e.width >> self.mip).max(1), (e.height >> self.mip).max(1)))),
        ];
        ui.columns(2, |cols| {
            kit::props(&mut cols[0], "texture-a", &left);
            kit::props(&mut cols[1], "texture-b", &right);
        });
    }

    fn picture_area(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
            return;
        }
        let Some(shown) = &self.shown else {
            ui.spinner();
            return;
        };
        let size = shown.handle.size_vec2();
        let room = ui.available_size();
        // Whole in the room left; small textures enlarged up to 8 times.
        let scale = (room.x / size.x).min(room.y / size.y).clamp(0.01, 8.0);
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            ui.add(egui::Image::from_texture(&shown.handle).fit_to_exact_size(size * scale));
        });
    }

    /// Writes the picture on screen as PNG into the export folder.
    fn export(&mut self, state: &State) {
        let Some(shown) = &self.shown else {
            return;
        };
        let (index, mip, slice) = shown.key;
        let stem = self.file.path().file_stem();
        let stem = stem
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = format!("{stem}-{index}-mip{mip}-slice{slice}.png");
        let written = state.target(&name).and_then(|out| {
            let image = self
                .cached(shown.key)
                .ok_or("the picture is no longer kept")?;
            crate::export::write_png(&out, &image).map_err(|e| format!("{e:#}"))?;
            Ok(format!("Written to {}", out.display()))
        });
        self.message = written.unwrap_or_else(|e| e);
    }

    /// Draws the view; a line for the status bar about the entry picked.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        worker: &mut Worker,
        state: &mut State,
    ) -> Option<String> {
        egui::Panel::left("entries")
            .default_size(500.0)
            .size_range(320.0..=900.0)
            .frame(kit::panel_frame())
            .show(ui, |ui| self.list(ui, worker));
        let entry = self
            .selected
            .and_then(|i| self.file.entries().get(i).copied());
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 })).show(ui, |ui| {
            let Some(e) = entry else {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.4);
                    ui.label(egui::RichText::new("Pick a texture from the list").color(theme::palette().dim).size(15.0));
                });
                return;
            };
            if self.controls(ui, &e, state) {
                self.export(state);
            }
            self.refresh(ui.ctx(), worker);
            self.facts(ui, &e);
            if !self.message.is_empty() {
                kit::note(ui, &self.message);
            }
            ui.add_space(4.0);
            self.picture_area(ui);
        });
        entry.map(|e| match self.file.plan(&e) {
            Ok(plan) if plan.complete => "Every mip of this texture is read.".to_owned(),
            Ok(plan) => format!(
                "Only mips {} and smaller are read: where the larger mips of this {:?} texture lie in its {} is not known.",
                plan.mips().start,
                e.shape,
                size_text(e.span)
            ),
            Err(e) => format!("Not read: {e}."),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_takes_words_of_the_row_and_the_id() {
        let e = Entry {
            id: 0x00AB_CDEF_0123_4567,
            width: 512,
            height: 256,
            base_mips: 5,
            streamed_mips: 2,
            format: 98,
            depth: 1,
            shape: Shape::Flat,
            address: 0,
            span: 0,
            raw: [0; 2],
        };
        assert!(matches("", 3, &e));
        assert!(matches("bc7 512x256", 3, &e));
        assert!(matches("ABCDEF", 3, &e));
        assert!(!matches("bc1", 3, &e));
        assert!(!matches("bc7 1024", 3, &e));
        assert_eq!(slices(&e, 0), 1);
        let volume = Entry {
            shape: Shape::Volume,
            depth: 32,
            ..e
        };
        assert_eq!(
            (slices(&volume, 0), slices(&volume, 2), slices(&volume, 9)),
            (32, 8, 1)
        );
    }


    #[test]
    fn a_channel_is_shown_as_grey_and_constant_channels_read_as_packed() {
        // Two pixels: R 0 everywhere, G varies, B 255 everywhere, A varies.
        let rgba = [0, 10, 255, 7, 1, 200, 255, 9];
        assert_eq!(shown_pixels(&rgba, Channel::One(1), false), [egui::Color32::from_gray(10), egui::Color32::from_gray(200)]);
        assert_eq!(shown_pixels(&rgba, Channel::Rgb, false)[1], egui::Color32::from_rgb(1, 200, 255));
        let constant = constant_channels(&rgba);
        assert_eq!(constant, [true, false, true, true]);
        assert!(packed_note(constant).is_some_and(|n| n.contains("R, B")));
        assert_eq!(packed_note([false, false, false, true]), None);
        assert_eq!(packed_note([true, true, true, false]), None);
    }
}
