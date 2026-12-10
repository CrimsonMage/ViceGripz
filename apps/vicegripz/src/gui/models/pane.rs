//! The model picked, alone in a 3D view: orbit about its box (or fly),
//! textured, flat or wireframe, a level of detail, one piece of a
//! dictionary or all, materials shown or hidden with their shaders and
//! textures, the box and its size, the skeleton as lines, a turntable,
//! the background, export, and the way to its placement in the world.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui;

use crate::gui::kit::{self, Value};
use crate::gui::theme;
use vg_content::catalogue::{Category, Facts};
use vg_content::model::{LEVELS, Root};

use super::super::state::State;
use super::super::view3d::{Instance, View3d};
use super::super::world::{Data, WorldView};
use super::Action;
use super::load::{self, Shown};

/// What the pane needs of the view around it.
pub struct Context<'a> {
    pub data: &'a Arc<Data>,
    pub facts: Option<&'a Facts>,
    pub category: Option<Category>,
    pub shaders: &'a HashMap<u32, String>,
}

const LEVEL_NAMES: [&str; LEVELS] = ["high", "medium", "low", "very low"];
/// Colours of the materials in the flat mode.
const PALETTE: [[f32; 4]; 8] = [
    [0.85, 0.45, 0.35, 1.0],
    [0.4, 0.7, 0.45, 1.0],
    [0.4, 0.55, 0.9, 1.0],
    [0.9, 0.8, 0.35, 1.0],
    [0.7, 0.45, 0.85, 1.0],
    [0.35, 0.8, 0.85, 1.0],
    [0.75, 0.75, 0.72, 1.0],
    [0.9, 0.6, 0.2, 1.0],
];

pub struct Pane {
    pub view: View3d,
    /// The materials' panel is unfolded.
    pub materials_open: bool,
    reading: Option<load::Reading>,
    shown: Option<Shown>,
    pub level: usize,
    /// The piece shown; all if none.
    pub piece: Option<usize>,
    /// Materials hidden, by piece and number.
    pub hidden: HashSet<(usize, usize)>,
    pub bones: bool,
    pub boxed: bool,
    pub turntable: bool,
    started: std::time::Instant,
    exporting: Option<Receiver<String>>,
    message: String,
}

fn identity() -> [[f32; 4]; 3] {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
}

/// A turn by `angle` about the up axis through `middle`.
fn turned(angle: f32, middle: [f32; 3]) -> [[f32; 4]; 3] {
    let (s, c) = angle.sin_cos();
    [
        [c, -s, 0.0, middle[0] - (c * middle[0] - s * middle[1])],
        [s, c, 0.0, middle[1] - (s * middle[0] + c * middle[1])],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

impl Pane {
    pub fn new() -> Pane {
        Pane {
            view: View3d { palette: PALETTE.to_vec(), ..View3d::new() },
            materials_open: true,
            reading: None,
            shown: None,
            level: 0,
            piece: None,
            hidden: HashSet::new(),
            bones: false,
            boxed: true,
            turntable: false,
            started: std::time::Instant::now(),
            exporting: None,
            message: String::new(),
        }
    }

    pub fn settled(&self) -> bool {
        let uploaded = self.view.gpu.lock().is_ok_and(|gpu| gpu.settled());
        self.reading.is_none() && self.exporting.is_none() && uploaded
    }

    pub fn open(&mut self, data: Arc<Data>, model: u32, ctx: &egui::Context) {
        if self.view.streamer.is_none() {
            self.view.streamer = Some(crate::gui::view_textures::streamer(Arc::clone(&data), ctx));
        }
        self.reading = Some(load::start(data, model, ctx));
        self.message.clear();
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// The pieces shown.
    fn pieces(&self) -> Vec<usize> {
        let count = self.shown.as_ref().map_or(0, |s| s.pieces.len());
        match self.piece {
            Some(p) if p < count => vec![p],
            _ => (0..count).collect(),
        }
    }

    /// The box about what is shown.
    fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let shown = self.shown.as_ref()?;
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for p in self.pieces() {
            for sub in &shown.pieces[p].levels[self.level] {
                for a in 0..3 {
                    low[a] = low[a].min(sub.low[a]);
                    high[a] = high[a].max(sub.high[a]);
                }
            }
        }
        (low[0] <= high[0]).then_some((low, high))
    }

    /// Looks at what is shown from far enough to see it whole.
    pub fn frame(&mut self) {
        if let Some((low, high)) = self.bounds() {
            let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let diagonal = (0..3).map(|a| (high[a] - low[a]).powi(2)).sum::<f32>().sqrt();
            self.view.look_at(middle, diagonal.max(0.05) * 1.3);
        }
    }

    fn poll(&mut self) {
        if let Some(line) = self.exporting.as_ref().and_then(|r| r.try_recv().ok()) {
            self.message = line;
            self.exporting = None;
        }
        let Some(result) = self.reading.as_ref().and_then(|r| r.result.try_recv().ok()) else {
            return;
        };
        self.reading = None;
        match result {
            Ok(mut shown) => {
                if let Ok(mut gpu) = self.view.gpu.lock() {
                    gpu.clear();
                    for (id, decoded) in std::mem::take(&mut shown.textures) {
                        decoded.give(&mut gpu, id);
                    }
                    for (key, model) in std::mem::take(&mut shown.gpu) {
                        gpu.add_model(key, model);
                    }
                }
                self.piece = (shown.root == Root::Dictionary).then_some(shown.chosen);
                self.hidden.clear();
                self.shown = Some(shown);
                self.level = self.first_level();
                self.started = std::time::Instant::now();
                self.frame();
            }
            Err(e) => self.message = format!("Not read: {e}"),
        }
    }

    fn first_level(&self) -> usize {
        (0..LEVELS).find(|&l| self.has_level(l)).unwrap_or(0)
    }

    pub fn has_level(&self, level: usize) -> bool {
        let Some(shown) = &self.shown else {
            return false;
        };
        self.pieces().iter().any(|&p| !shown.pieces[p].levels[level].is_empty())
    }

    /// The turn of the turntable now.
    fn turn(&self) -> [[f32; 4]; 3] {
        match (self.turntable, self.bounds()) {
            (true, Some((low, high))) => {
                let middle: [f32; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
                turned(self.started.elapsed().as_secs_f32() * 0.6, middle)
            }
            _ => identity(),
        }
    }

    fn instances(&self) -> Vec<Instance> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        let matrix = self.turn();
        let mut out = Vec::new();
        for p in self.pieces() {
            for sub in &shown.pieces[p].levels[self.level] {
                if self.hidden.contains(&(p, sub.material)) {
                    continue;
                }
                out.push(Instance {
                    category: (sub.material % PALETTE.len()) as u8,
                    ..Instance::plain(sub.key, matrix, sub.low, sub.high)
                });
            }
        }
        out
    }

    /// The skeletons of the pieces shown (`bones.rs` draws them).
    fn skeletons(&self) -> Vec<&vg_content::skeleton::Skeleton> {
        let Some(shown) = &self.shown else {
            return Vec::new();
        };
        self.pieces().into_iter().filter_map(|p| shown.pieces[p].skeleton.as_ref()).collect()
    }

    /// The toolbar floating over the view: the view's own controls, the
    /// level of detail and the part, the overlays, the turntable,
    /// framing, and the overflow menu.
    fn controls(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        kit::floating_toolbar(ui, "model-view", rect, egui::Align2::LEFT_BOTTOM, |ui| {
            self.view.controls(ui);
            kit::divider(ui);
            let before = (self.level, self.piece);
            egui::ComboBox::from_id_salt("model-lod")
                .selected_text(format!("LOD {}", LEVEL_NAMES[self.level]))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for (l, name) in LEVEL_NAMES.iter().enumerate() {
                        let enabled = self.has_level(l);
                        ui.add_enabled_ui(enabled, |ui| ui.selectable_value(&mut self.level, l, *name));
                    }
                })
                .response
                .on_hover_text("The level of detail shown");
            self.piece_choice(ui);
            if before.1 != self.piece && !self.has_level(self.level) {
                self.level = self.first_level();
            }
            if before != (self.level, self.piece) {
                self.frame();
            }
            kit::divider(ui);
            kit::toggle(ui, &mut self.boxed, kit::glyph::BOX, "", "Box: the model's box with its size");
            let skeleton = self.shown.as_ref().is_some_and(|s| self.pieces().iter().any(|&p| s.pieces[p].skeleton.is_some()));
            kit::toggle_enabled(ui, skeleton, &mut self.bones, kit::glyph::BONES, "", "Bones: the skeleton as lines, where the model has one");
            kit::toggle(ui, &mut self.turntable, kit::glyph::TURN, "", "Turntable: turn the model slowly about its middle");
            if kit::icon_button(ui, kit::glyph::FRAME, "Frame the model: look at it whole").clicked() {
                self.frame();
            }
            kit::overflow(ui, "More: shading, rays, the sun, the backdrop", |ui| self.view.more_controls(ui));
        });
    }

    fn piece_choice(&mut self, ui: &mut egui::Ui) {
        let Some(shown) = &self.shown else {
            return;
        };
        if shown.pieces.len() < 2 {
            return;
        }
        let label = |p: usize| shown.pieces[p].name.clone().unwrap_or_else(|| format!("{:08x}", shown.pieces[p].hash));
        let text = self.piece.map_or_else(|| format!("all {} parts", shown.pieces.len()), label);
        egui::ComboBox::from_id_salt("model-piece").selected_text(text).width(220.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.piece, None, "all parts");
            for p in 0..shown.pieces.len() {
                ui.selectable_value(&mut self.piece, Some(p), label(p));
            }
        });
    }

    /// What the model is, as a property grid.
    fn facts(&self, ui: &mut egui::Ui, cx: &Context) {
        let Some(shown) = &self.shown else {
            return;
        };
        let entry = &cx.data.world.index.models[shown.model as usize];
        let piece = &shown.pieces[self.piece.unwrap_or(shown.chosen).min(shown.pieces.len() - 1)];
        let name = piece.name.clone().unwrap_or_else(|| format!("{:08x}", piece.hash));
        let triangles: usize = self.pieces().iter().flat_map(|&p| &shown.pieces[p].levels[self.level]).map(|s| s.triangles).sum();
        let unread: usize = self.pieces().iter().map(|&p| shown.pieces[p].unread[self.level]).sum();
        ui.add(egui::Label::new(egui::RichText::new(&name).family(theme::medium()).size(theme::HEADING).color(theme::palette().text)).wrap())
            .on_hover_text(if piece.name.is_some() { "The name the image states" } else { "No name stated: the hash of its name" });
        let placed = cx.data.counts.get(&piece.hash).copied().unwrap_or(0);
        let mut rows = vec![
            ("Kind", Value::Text(super::kind_name(shown.root).to_owned())),
            ("Archive", Value::Text(super::ModelsView::archive_name(cx.data, entry))),
            ("Payload", Value::Tag(entry.item.to_string())),
            ("Hash", Value::Tag(format!("{:08x}", piece.hash))),
            ("Category", Value::Text(cx.category.map_or_else(|| "not known yet".to_owned(), |c| c.name().to_owned()))),
            ("Parts", Value::Mono(super::kit::thousands(shown.pieces.len() as u64))),
            ("Triangles", Value::Mono(if unread > 0 { format!("{} ({unread} geometries unread)", super::kit::thousands(triangles as u64)) } else { super::kit::thousands(triangles as u64) })),
            ("Placed", Value::Text(format!("{placed} times in the world"))),
        ];
        if let Some((low, high)) = self.bounds() {
            rows.push(("Size", Value::Mono(format!("{:.2} \u{d7} {:.2} \u{d7} {:.2} m", high[0] - low[0], high[1] - low[1], high[2] - low[2]))));
            rows.push(("From", Value::Mono(format!("{:.2}, {:.2}, {:.2}", low[0], low[1], low[2]))));
            rows.push(("To", Value::Mono(format!("{:.2}, {:.2}, {:.2}", high[0], high[1], high[2]))));
        }
        if let Some(f) = cx.facts {
            rows.push(("Materials", Value::Mono(f.materials.to_string())));
            rows.push(("Skeleton", Value::Text(piece.skeleton.as_ref().map_or_else(|| "none".to_owned(), |s| format!("{} bones", s.bones.len())))));
            rows.push(("Image", Value::Mono(super::size_text(f.bytes))));
        }
        kit::props(ui, "model-facts", &rows);
    }

    /// The textures of a material as rows; a click on one in a database
    /// asks for it in the texture view.
    fn texture_rows(ui: &mut egui::Ui, material: &load::Material) -> Option<Action> {
        let p = theme::palette();
        let mut action = None;
        for t in &material.textures {
            let role = vg_content::look::parameter_name(t.parameter).map_or_else(|| format!("{:08x}", t.parameter), str::to_owned);
            let size = t.size.map_or_else(|| "in no database".to_owned(), |(w, h)| format!("{w}\u{d7}{h}{}", if t.srgb { " sRGB" } else { "" }));
            ui.horizontal(|ui| {
                ui.add_space(30.0);
                ui.label(egui::RichText::new(&role).color(p.dim).size(12.0));
                let id = egui::RichText::new(format!("{:016x}", t.id)).monospace().size(11.5);
                match &t.file {
                    Some((path, n)) => {
                        if ui.link(id).on_hover_text("Show it in the texture view").clicked() {
                            action = Some(Action::Texture(path.clone(), *n));
                        }
                    }
                    None => {
                        ui.label(id.color(p.dim));
                    }
                }
                ui.label(egui::RichText::new(size).color(p.dim).size(12.0));
            });
        }
        action
    }

    /// The materials of the pieces shown: an eye each, the shader's
    /// name, the textures; a click on a texture shows it.
    fn materials(&mut self, ui: &mut egui::Ui, cx: &Context) -> Option<Action> {
        let shown = self.shown.as_ref()?;
        let mut action = None;
        let mut toggled = None;
        let rows: Vec<(usize, usize)> = self
            .pieces()
            .into_iter()
            .flat_map(|p| (0..shown.pieces[p].materials.len()).map(move |k| (p, k)))
            .collect();
        for (p, k) in rows {
            let piece = &shown.pieces[p];
            let subs: Vec<_> = piece.levels[self.level].iter().filter(|s| s.material == k).collect();
            if subs.is_empty() {
                continue;
            }
            let triangles: usize = subs.iter().map(|s| s.triangles).sum();
            let material = &piece.materials[k];
            let shader = cx.shaders.get(&material.shader).cloned().unwrap_or_else(|| format!("{:08x}", material.shader));
            let mut on = !self.hidden.contains(&(p, k));
            ui.horizontal(|ui| {
                if kit::eye(ui, &mut on, "Show or hide this material") {
                    toggled = Some((p, k));
                }
                super::swatch(ui, PALETTE[k % PALETTE.len()]);
                ui.label(egui::RichText::new(format!("{k}  {shader}")).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(format!("{} meshes \u{b7} {} tris", subs.len(), super::kit::thousands(triangles as u64))).monospace().size(11.5).color(theme::palette().dim));
                });
            });
            if let Some(a) = Self::texture_rows(ui, material) {
                action = Some(a);
            }
        }
        if let Some(t) = toggled
            && !self.hidden.remove(&t)
        {
            self.hidden.insert(t);
        }
        action
    }

    fn export_row(&mut self, ui: &mut egui::Ui, cx: &Context, state: &mut State) {
        let Some(shown) = &self.shown else {
            return;
        };
        let model = shown.model;
        let piece = self.piece.or((shown.pieces.len() == 1).then_some(0));
        let stem = piece
            .and_then(|p| shown.pieces[p].name.clone())
            .map(|n| n.split('.').next().unwrap_or_default().to_owned())
            .unwrap_or_else(|| format!("model-{model}"));
        kit::field(ui, &mut state.export, "Export folder, outside the repository", ui.available_width());
        ui.horizontal(|ui| {
            let glb = kit::button(ui, kit::glyph::EXPORT, "glTF .glb", "The part or parts and level shown, with textures, into the folder above").clicked();
            let obj = kit::button(ui, kit::glyph::EXPORT, "OBJ", "The part or parts and level shown as OBJ, into the folder above").clicked();
            let ending = match (glb, obj) {
                (true, _) => "glb",
                (_, true) => "obj",
                _ => return,
            };
            self.export(cx, state, model, piece, &format!("{stem}-{}.{ending}", LEVEL_NAMES[self.level].replace(' ', "")), ui.ctx());
        });
    }

    pub fn export(&mut self, cx: &Context, state: &State, model: u32, piece: Option<usize>, name: &str, ctx: &egui::Context) {
        match state.target(name) {
            Ok(out) => self.export_to(cx, model, piece, out, ctx),
            Err(e) => self.message = e,
        }
    }

    /// Writes the model to `out`, which must lie outside the repository.
    pub fn export_to(&mut self, cx: &Context, model: u32, piece: Option<usize>, out: std::path::PathBuf, ctx: &egui::Context) {
        if let Err(e) = vg_content::ensure_outside_repo(&out) {
            self.message = e.to_string();
            return;
        }
        let job = load::Export { model, piece, level: self.level, out };
        self.exporting = Some(load::export(Arc::clone(cx.data), job, ctx));
    }

    /// Goes to the model's placement nearest the middle of the map.
    pub fn show_in_world(&mut self, world: &mut WorldView, ctx: &egui::Context) -> Option<Action> {
        let shown = self.shown.as_ref()?;
        let piece = &shown.pieces[self.piece.unwrap_or(shown.chosen).min(shown.pieces.len() - 1)];
        let across = (0..3).map(|a| (piece.high[a] - piece.low[a]).powi(2)).sum::<f32>().sqrt();
        match world.go_to_model(ctx, piece.hash, across) {
            Some(_) => Some(Action::World),
            None => {
                self.message = "This model is not placed in the world.".into();
                None
            }
        }
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        let instances = self.instances();
        let response = self.view.show(ui, &instances);
        let rect = response.rect;
        let matrix = self.turn();
        if self.boxed
            && let Some((low, high)) = self.bounds()
        {
            self.view.outline(ui, rect, &Instance::plain(0, matrix, low, high));
        }
        if self.bones {
            let skeletons: Vec<_> = self.skeletons().into_iter().map(|s| (s, matrix)).collect();
            super::bones::draw(&self.view, ui, rect, &skeletons);
        }
        if self.turntable {
            ui.ctx().request_repaint();
        }
        self.controls(ui, rect);
    }

    /// Draws the pane; what the window is to do.
    pub fn show(&mut self, ui: &mut egui::Ui, cx: &Context, world: &mut WorldView, state: &mut State) -> Option<Action> {
        self.poll();
        if self.shown.is_none() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                if self.reading.is_some() {
                    ui.spinner();
                } else {
                    ui.label(egui::RichText::new("Pick a model from the list").color(theme::palette().dim).size(theme::HEADING));
                }
                ui.label(&self.message);
            });
            return None;
        }
        let mut action = None;
        if self.materials_open {
            egui::Panel::right("model-inspector").resizable(true).default_size((ui.available_width() * 0.36).clamp(280.0, 400.0)).size_range(260.0..=560.0).frame(kit::panel_frame()).show(ui, |ui| {
                action = self.inspector(ui, cx, world, state);
            });
        } else {
            egui::Panel::right("model-inspector-folded").exact_size(30.0).resizable(false).frame(theme::strip_frame()).show(ui, |ui| {
                if theme::folded_strip(ui, "\u{2039}", "Inspector", &format!("Show the inspector ({})", kit::shortcut(ui.ctx(), true, "B"))) {
                    self.materials_open = true;
                }
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 0))).show(ui, |ui| {
            self.view(ui);
        });
        action
    }

    /// The inspector at the right: what the model is, the way to the
    /// world, export, the materials.
    fn inspector(&mut self, ui: &mut egui::Ui, cx: &Context, world: &mut WorldView, state: &mut State) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            if theme::chevron(ui, "\u{203a}", &format!("Fold the inspector ({})", kit::shortcut(ui.ctx(), true, "B"))) {
                self.materials_open = false;
            }
            theme::heading(ui, "Inspector");
            if self.reading.is_some() || self.exporting.is_some() {
                ui.spinner();
            }
        });
        egui::ScrollArea::vertical().id_salt("model-inspector-scroll").auto_shrink([false, false]).show(ui, |ui| {
            kit::section(ui, "model-facts", "Model", "", true, |ui| {
                self.facts(ui, cx);
                ui.add_space(kit::GAP);
                if kit::button(ui, kit::glyph::WORLD, "Show in world", "Its placement nearest the middle of the World view's map").clicked() {
                    action = self.show_in_world(world, ui.ctx());
                }
            });
            if !self.message.is_empty() {
                kit::note(ui, &self.message);
            }
            kit::section(ui, "model-export", "Export", "", false, |ui| self.export_row(ui, cx, state));
            let count = self.shown.as_ref().map_or(0, |s| self.pieces().iter().map(|&p| s.pieces[p].materials.len()).sum());
            kit::section(ui, "model-materials", "Materials", &count.to_string(), true, |ui| {
                kit::note(ui, "The eye shows or hides a material; a texture in a database opens in the texture view");
                if let Some(a) = self.materials(ui, cx) {
                    action = Some(a);
                }
            });
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::assembly::apply;

    #[test]
    fn the_turntable_turns_about_the_middle() {
        let m = turned(std::f32::consts::FRAC_PI_2, [1.0, 1.0, 0.0]);
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(close(apply(&m, [1.0, 1.0, 5.0]), [1.0, 1.0, 5.0]));
        assert!(close(apply(&m, [2.0, 1.0, 0.0]), [1.0, 2.0, 0.0]));
        assert!(close(apply(&identity(), [3.0, 4.0, 5.0]), [3.0, 4.0, 5.0]));
    }

    #[test]
    fn an_empty_pane_shows_nothing() {
        let pane = Pane::new();
        assert!(pane.settled() && pane.instances().is_empty() && pane.bounds().is_none());
        assert!(!pane.has_level(0));
    }
}
