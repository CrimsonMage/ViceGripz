//! An archive in the window: what its header says, and its shader records
//! with the one picked as text.

use std::sync::Arc;

use eframe::egui;
use vg_content::shaders::{Program, SEARCH_LIMIT, ShaderFile};

use super::tree::size_text;
use super::worker::{ArchiveContent, Job, Worker};

pub struct ArchiveView {
    content: Box<ArchiveContent>,
    filter: String,
    /// The records the filter lets through.
    rows: Vec<u32>,
    pub selected: Option<usize>,
    /// The picked record as lines of text.
    lines: Vec<String>,
    /// The ticket of the text asked of the worker.
    waiting: Option<u64>,
    error: Option<String>,
}

fn name(p: &Program) -> &str {
    p.name.as_deref().unwrap_or("(no name)")
}

impl ArchiveView {
    pub fn new(content: Box<ArchiveContent>) -> ArchiveView {
        let count = content.shaders.as_ref().map_or(0, |(_, list)| list.len());
        ArchiveView {
            content,
            filter: String::new(),
            rows: (0..count as u32).collect(),
            selected: None,
            lines: Vec::new(),
            waiting: None,
            error: None,
        }
    }

    fn programs(&self) -> &[Program] {
        self.content.shaders.as_ref().map_or(&[], |(_, list)| list)
    }

    pub fn select(&mut self, index: usize, worker: &mut Worker) {
        let Some((file, list)) = &self.content.shaders else {
            return;
        };
        let Some(program) = list.get(index) else {
            return;
        };
        self.selected = Some(index);
        self.lines.clear();
        self.error = None;
        self.waiting = Some(worker.send(Job::Describe {
            file: Arc::<ShaderFile>::clone(file),
            program: program.clone(),
        }));
    }

    pub fn settled(&self) -> bool {
        self.waiting.is_none()
    }

    /// The worker's answer to the job with `ticket`.
    pub fn text(&mut self, ticket: u64, result: Result<String, String>) {
        if self.waiting.take_if(|t| *t == ticket).is_none() {
            return;
        }
        match result {
            Ok(text) => self.lines = text.lines().map(str::to_owned).collect(),
            Err(e) => self.error = Some(e),
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, worker: &mut Worker) {
        ui.horizontal(|ui| {
            ui.label("Filter");
            if ui.text_edit_singleline(&mut self.filter).changed() {
                let filter = self.filter.to_lowercase();
                self.rows = (0..self.programs().len())
                    .filter(|&i| name(&self.programs()[i]).to_lowercase().contains(&filter))
                    .map(|i| i as u32)
                    .collect();
            }
        });
        ui.weak(format!(
            "{} of {} shader records",
            self.rows.len(),
            self.programs().len()
        ));
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        let mut picked = None;
        egui::ScrollArea::both().auto_shrink(false).show_rows(
            ui,
            height,
            self.rows.len(),
            |ui, range| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for row in range {
                    let index = self.rows[row] as usize;
                    let p = &self.programs()[index];
                    let text = format!("{index:>6}  {:>7} B  {}", p.unpacked, name(p));
                    let text = egui::RichText::new(text).monospace();
                    if ui
                        .selectable_label(self.selected == Some(index), text)
                        .clicked()
                    {
                        picked = Some(index);
                    }
                }
            },
        );
        if let Some(index) = picked {
            self.select(index, worker);
        }
    }

    fn text_pane(&self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Not read: {error}"));
            return;
        }
        if self.waiting.is_some() {
            ui.spinner();
            return;
        }
        if self.lines.is_empty() {
            ui.weak("Pick a shader record from the list.");
            return;
        }
        let height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both().auto_shrink(false).show_rows(
            ui,
            height,
            self.lines.len(),
            |ui, range| {
                for line in &self.lines[range] {
                    ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
                }
            },
        );
    }

    /// Two lines about the archive's header and table of contents.
    pub fn header(&self, ui: &mut egui::Ui) {
        let info = &self.content.info;
        let h = &info.header;
        ui.monospace(format!(
            "RPF9 archive, {}   payloads from {:#x}   {} records of {} B in the table's last section",
            size_text(info.size),
            h.data_start,
            h.count,
            8 + u32::from(h.extra)
        ));
        ui.monospace(format!(
            "table of contents: {} B, {:.3} bits of entropy per byte, {} repeated 16-byte blocks",
            info.table_bytes, info.table.entropy, info.table.repeated_blocks
        ));
    }

    pub fn has_records(&self) -> bool {
        !self.programs().is_empty()
    }

    /// Draws the list of shader records and the text of the one picked;
    /// a line for the status bar.
    pub fn show(&mut self, ui: &mut egui::Ui, worker: &mut Worker) -> Option<String> {
        if !self.programs().is_empty() {
            egui::Panel::left("records")
                .default_size(430.0)
                .show(ui, |ui| self.list(ui, worker));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if !self.programs().is_empty() {
                self.text_pane(ui);
            }
        });
        Some(self.status())
    }

    fn status(&self) -> String {
        let table = if self.content.info.table_is_noise {
            "The table of contents is not plain (encrypted), so the archive's entries cannot be listed"
        } else {
            "The table of contents does not read as noise, but there is no reader for it"
        };
        let records = match &self.content.shaders {
            Some((_, list)) if list.is_empty() => "no shader records were found in it".to_owned(),
            Some((_, list)) => format!("{} shader records were found by their marker", list.len()),
            None => format!(
                "it was not searched for shader records (larger than {})",
                size_text(SEARCH_LIMIT)
            ),
        };
        format!("{table}; {records}.")
    }
}
