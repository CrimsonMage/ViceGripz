//! A character's hair as strands: the styles that fit its head
//! (`vg_content::groom::styles`), the one asked for grown layer by layer
//! (each groom a ribbon model in the hair's tint), and the Characters
//! panel's row that steps through the styles and turns layers on and off.

use std::collections::HashSet;

use eframe::egui;
use vg_content::assembly::{IDENTITY, Placed, Role};
use vg_content::groom::{self, Growth, Style};
use vg_content::look::{Family, Look, tint};
use vg_content::pose::{Rig, Stance};
use vg_content::scene::{Loaded, Part};

use super::super::super::gpu::CpuModel;
use super::super::super::kit;
use super::super::super::theme;
use super::super::super::world::Data;
use super::build::{Built, Piece, Sub, posed_key};
use super::Assembled;

/// Segments a whole style may take (shared by its layers by their
/// buffers' sizes): about 1.8 million triangles of ribbons.
const STYLE_SEGMENTS: usize = 900_000;

/// Which style a character wears as strands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StyleChoice {
    /// The default for the hair drawable worn (`groom::default_style`).
    #[default]
    Default,
    /// No strands: the hair's stand-in shell and its cards.
    None,
    /// The n-th style that fits the head.
    Pick(usize),
}

/// What the strands of a style came to: which style (among those that
/// fit), and per layer its groom's item, its strands and whether it curls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Grown {
    pub style: usize,
    pub layers: Vec<(u32, usize, bool)>,
}

/// What is asked of the hair.
#[derive(Debug, Clone, Default)]
pub struct HairRequest {
    pub grooms: Vec<groom::Entry>,
    pub choice: StyleChoice,
    /// Layers (grooms, by item) left out.
    pub hidden: HashSet<u32>,
    /// The groom's curls and turns applied (off: the guides' blend alone).
    pub curls: bool,
}

/// The middle of the head of `rig` (a little above and behind its bone)
/// and the bone's height.
fn head_of(rig: &Rig) -> Option<([f32; 3], f32)> {
    let head = rig.named("SKEL_Head").map(|i| rig.bind[i])?;
    Some(([head[0][3], head[1][3] + 0.01, head[2][3] + 0.06], head[2][3]))
}

/// Grows the style asked for on the head of `rig` into `built`: the
/// styles that fit (densest first), and per layer not hidden a piece of
/// ribbons. `hair_name` is the hair drawable worn (for the default).
pub fn grow_style(data: &Data, hair: &HairRequest, rig: &Rig, stance: Stance, hair_name: Option<&str>, on_gpu: &HashSet<u64>, built: &mut Built) {
    let Some((middle, head)) = head_of(rig) else {
        return;
    };
    let mut fitting: Vec<Style> = groom::styles(&hair.grooms).into_iter().filter(|s| s.fits_head(head)).collect();
    fitting.sort_by_key(|s| (std::cmp::Reverse(s.bytes()), s.grooms[0].item));
    let chosen = match hair.choice {
        StyleChoice::None => None,
        StyleChoice::Pick(k) => (!fitting.is_empty()).then(|| k % fitting.len()),
        StyleChoice::Default => groom::default_style(&fitting, head, hair_name.map(groom::Wanted::of).unwrap_or_default()),
    };
    if let Some(k) = chosen {
        let growth = Growth { styling: hair.curls, segments: STYLE_SEGMENTS, most: 120_000, ..Growth::default() };
        let layers: Vec<groom::Entry> = fitting[k].grooms.iter().copied().filter(|g| !hair.hidden.contains(&g.item)).collect();
        // The budget is shared by the layers, by their buffers' sizes.
        let total: u64 = layers.iter().map(|g| g.bytes).sum::<u64>().max(1);
        let mut grown = Grown { style: k, layers: Vec::new() };
        for g in &layers {
            let share = Growth { segments: (growth.segments as u64 * g.bytes / total).max(2_000) as usize, ..growth };
            if let Some(layer) = grow_layer(data, g, &share, middle, stance, on_gpu, built) {
                grown.layers.push(layer);
            }
        }
        built.strands = Some(grown);
    }
    built.styles = fitting;
}

/// One groom grown and pushed as a piece of ribbons: its item, its
/// strands and whether it curled.
fn grow_layer(data: &Data, entry: &groom::Entry, growth: &Growth, middle: [f32; 3], stance: Stance, on_gpu: &HashSet<u64>, built: &mut Built) -> Option<(u32, usize, bool)> {
    let archive = data.archives.get(usize::from(entry.archive))?;
    let image = vg_content::image::load(archive.file.bytes(), &archive.items, entry.item as usize).ok()?;
    let groom = groom::Groom::read(&image)?;
    let strands = groom::strands(&groom, growth);
    let curled = growth.styling && !groom.curls.is_empty();
    let mesh = groom::ribbons(&strands, middle, growth.width);
    // Curled or not, the same groom is another model.
    let key = posed_key(0xff00_0000 | entry.item, usize::from(curled), 0, Some(stance));
    let (low, high) = mesh.bounds();
    let loaded = Loaded { parts: vec![Part { mesh, material: 0 }], ..Loaded::default() };
    let look = Look { family: Family::Hair, tint: tint::HAIR, strands: true, stack: 1, ..Look::default() };
    let sub = Sub { key, material: 0, shader: 0, family: Family::Hair, triangles: loaded.triangles(), low, high };
    if !on_gpu.contains(&key) {
        built.gpu.push((key, CpuModel::new(&loaded, &[look])));
    }
    let placed = Placed { model: u32::MAX, matrix: IDENTITY, role: Role::Part("strands".into()) };
    built.pieces.push(Piece { placed, name: Some(format!("groom (item {})", entry.item)), subs: vec![sub], skeleton: None, unread: 0 });
    Some((entry.item, strands.len(), curled))
}

impl Assembled {
    /// The style grown as strands (one of those that fit the head; the
    /// title's choice is in variation data that is not plain), its layers
    /// each with a switch, and whether the curls are applied.
    pub(super) fn strands_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            kit::label(ui, "Strands");
            let note = match &self.strands {
                Some(g) => format!("{} styles fit; {} strands", self.head_styles.len(), g.layers.iter().map(|l| l.1).sum::<usize>()),
                None if self.head_styles.is_empty() => "no style fits this head".to_owned(),
                None => format!("{} styles fit", self.head_styles.len()),
            };
            ui.label(egui::RichText::new(note).color(theme::palette().dim).size(11.5));
        });
        let count = self.head_styles.len().max(1);
        let mut shown = match self.style {
            StyleChoice::None => None,
            StyleChoice::Pick(k) => Some(k),
            StyleChoice::Default => self.strands.as_ref().map(|g| g.style).or(Some(0)),
        };
        let firsts: Vec<(u32, usize, bool)> = self.head_styles.iter().map(|s| (s.grooms[0].item, s.grooms.len(), s.curled())).collect();
        let label = |k: usize| {
            firsts.get(k).map_or_else(|| "style".to_owned(), |(item, n, curled)| format!("style {} ({n} layers{}, item {item})", k + 1, if *curled { ", curls" } else { "" }))
        };
        if Self::stepper(ui, "assembled-style", &mut shown, count, true, label) {
            self.style = shown.map_or(StyleChoice::None, StyleChoice::Pick);
            self.hidden_layers.clear();
            self.stale = true;
        }
        if kit::toggle(ui, &mut self.curls, "", "Curls", "The groom's curls and turns as the title's styling pass applies them (off: each strand the blend of its guides alone)") {
            self.stale = true;
        }
        self.layer_switches(ui);
    }

    /// A switch per layer of the style shown.
    fn layer_switches(&mut self, ui: &mut egui::Ui) {
        let Some(style) = self.strands.as_ref().and_then(|g| self.head_styles.get(g.style)).cloned() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            for (n, g) in style.grooms.iter().enumerate() {
                let mut on = !self.hidden_layers.contains(&g.item);
                let tip = format!("Layer {} of the style: groom at item {}, its box {:.2?} to {:.2?}", n + 1, g.item, g.low, g.high);
                if kit::toggle(ui, &mut on, "", &format!("{}", n + 1), &tip) {
                    if on {
                        self.hidden_layers.remove(&g.item);
                    } else {
                        self.hidden_layers.insert(g.item);
                    }
                    self.stale = true;
                }
            }
        });
    }
}
