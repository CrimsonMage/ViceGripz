//! The Models view's self-test steps (`--smoke models,...`): each is what
//! a hand would do, done once the view is idle.
//!
//! `select:<name>` picks the model a name hashes to (no need to wait for
//! the names), `select:#<n>` the n-th row, `first:<category>` the first
//! row of a category (once all are read), `category:<short>` and
//! `filter:<text>` filter the list, `lod:<0-3>`, `part:<n|all>`, `wire`,
//! `flat`, `textured`, `bones`, `nobox`, `turntable`, `bg:<n>`,
//! `hide:<material>`, `fly`, `turn:<degrees>`, `tilt:<degrees>`,
//! `closer:<share>`, `export:glb|obj[:<folder>]`, `world`; `assembled`
//! opens the Assembled mode, the steps after it its own
//! (`assembled/smoke.rs`).

use eframe::egui;
use vg_content::catalogue::Category;
use vg_content::model::name_hash;

use super::super::state::State;
use super::super::view3d::Mode;
use super::super::world::WorldView;
use super::{Action, ModelsView, pane};

impl ModelsView {
    /// Whether the next step can be done now.
    fn ready_for_step(&self) -> bool {
        let Some(step) = self.smoke.first() else {
            return false;
        };
        let needs_categories = step.starts_with("first:") || step.starts_with("category:");
        self.snap.is_none() && self.data.is_some() && self.pane.settled() && !(needs_categories && self.categories.is_none())
    }

    pub(super) fn smoke_step(&mut self, world: &mut WorldView, state: &State, ctx: &egui::Context) -> Option<Action> {
        if !self.ready_for_step() {
            return None;
        }
        let step = self.smoke.remove(0);
        ctx.request_repaint();
        if let Some(name) = crate::gui::snap::name(&step) {
            self.snap = Some(name.to_owned());
            return None;
        }
        let (what, value) = step.split_once(':').unwrap_or((step.as_str(), ""));
        match what {
            "select" | "first" | "category" | "filter" => self.list_step(what, value, ctx),
            "export" => self.export_step(value, state, ctx),
            "world" => return self.pane.show_in_world(world, ctx),
            "assembled" => {
                // The steps after this one are the Assembled mode's.
                self.assembling = true;
                self.assembled.smoke = std::mem::take(&mut self.smoke);
            }
            _ => self.view_step(what, value),
        }
        None
    }

    fn list_step(&mut self, what: &str, value: &str, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let models = &data.world.index.models;
        match what {
            "select" => {
                let found = match value.strip_prefix('#') {
                    Some(n) => n.parse::<usize>().ok().and_then(|n| self.rows.get(n).copied()),
                    None => {
                        let hash = name_hash(value);
                        (0..models.len() as u32).find(|&n| models[n as usize].name == hash)
                    }
                };
                match found {
                    Some(n) => self.select(n, ctx),
                    None => self.message = format!("No model named {value} found."),
                }
            }
            "first" => {
                let category = Category::ALL.into_iter().find(|c| c.short() == value);
                self.category = category;
                self.refilter(true);
                if let Some(&n) = self.rows.first() {
                    self.select(n, ctx);
                }
            }
            "category" => {
                self.category = Category::ALL.into_iter().find(|c| c.short() == value);
                self.refilter(true);
            }
            _ => {
                self.filter = value.to_owned();
                self.refilter(true);
            }
        }
    }

    fn export_step(&mut self, value: &str, state: &State, ctx: &egui::Context) {
        let (Some(data), Some(shown)) = (self.data.clone(), self.pane.shown()) else {
            return;
        };
        let (model, piece) = (shown.model, self.pane.piece);
        let cx = pane::Context { data: &data, facts: None, category: None, shaders: &self.shaders };
        // export:glb into the remembered folder; export:glb:<folder> into
        // that folder, the remembered one left as it is.
        let (ending, dir) = value.split_once(':').unwrap_or((value, ""));
        let name = format!("smoke-model-{model}.{ending}");
        if dir.is_empty() {
            self.pane.export(&cx, state, model, piece, &name, ctx);
        } else {
            self.pane.export_to(&cx, model, piece, std::path::Path::new(dir).join(name), ctx);
        }
    }

    fn view_step(&mut self, what: &str, value: &str) {
        let number = value.parse::<f32>().unwrap_or(0.0);
        let pane = &mut self.pane;
        match what {
            "lod" => {
                let level = value.parse::<usize>().unwrap_or(0).min(3);
                if pane.has_level(level) {
                    pane.level = level;
                    pane.frame();
                }
            }
            "part" => {
                pane.piece = value.parse().ok();
                if !pane.has_level(pane.level) {
                    pane.level = (0..4).find(|&l| pane.has_level(l)).unwrap_or(0);
                }
                pane.frame();
            }
            "wire" => pane.view.wire = true,
            "flat" => pane.view.flat = true,
            "textured" => {
                pane.view.flat = false;
                pane.view.wire = false;
                pane.view.textured = true;
            }
            "bones" => pane.bones = true,
            "nobox" => pane.boxed = false,
            "turntable" => pane.turntable = true,
            "bg" => pane.view.backdrop = crate::gui::theme::Backdrop::nth(value.parse::<usize>().unwrap_or(0)),
            "hide" => {
                pane.hidden.insert((pane.piece.unwrap_or(0), value.parse().unwrap_or(0)));
            }
            "fly" => pane.view.set_mode(Mode::Fly),
            "turn" => pane.view.turn += number.to_radians(),
            "tilt" => pane.view.tilt = (pane.view.tilt + number.to_radians()).clamp(-1.55, 1.55),
            "closer" => pane.view.distance *= number.max(0.01),
            "wind" | "calm" | "windat" => {
                pane.view.wind.step(if value.is_empty() { what.to_owned() } else { format!("{what}:{value}") }.as_str());
            }
            _ => self.message = format!("unknown step {what}"),
        }
    }
}
