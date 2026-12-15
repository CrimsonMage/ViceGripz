//! The people's part of the World view's panel, its frame's work, and
//! its self-test steps.

use eframe::egui;

use super::super::WorldView;
use crate::gui::kit;

impl WorldView {
    /// The frame's work for the people: chosen about the eye, assembled,
    /// laid out.
    pub(in crate::gui::world) fn people_frame(&mut self, ctx: &egui::Context) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let eye = self.view.camera().eye;
        let gathered = self.gathered.clone();
        self.people.update(ctx, &data, gathered.as_ref(), &self.root, &self.view.gpu, eye);
    }

    /// The people's section of the panel.
    pub(in crate::gui::world) fn people_section(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.people;
        ui.horizontal_wrapped(|ui| {
            kit::toggle(ui, &mut p.on, "\u{1f9cd}", "People", "The persons the title's model sets place at the scenario points about the eye, standing (needs the native tables' workspace)");
        });
        ui.horizontal(|ui| {
            kit::label(ui, "Within");
            ui.add(egui::DragValue::new(&mut p.budget.radius).range(10.0..=300.0).suffix(" m"));
            kit::label(ui, "At most");
            ui.add(egui::DragValue::new(&mut p.budget.most).range(0..=400));
            kit::label(ui, "Persons");
            ui.add(egui::DragValue::new(&mut p.budget.kinds).range(1..=64));
        });
        if !p.message.is_empty() {
            kit::note(ui, &p.message);
        }
        let (drawn, standing) = p.counts();
        let (persons, (models, textures)) = p.resident();
        let mib = |b: usize| b as f64 / 1048576.0;
        kit::note(ui, &format!("{drawn} of {standing} people about drawn, as {persons} persons ({:.0} MiB of models and {:.0} MiB of textures given so far).", mib(models), mib(textures)));
        kit::note(ui, "Everyone stands: what the title does at a point (sitting, leaning, its clip) is not played.");
    }

    /// The people's self-test steps; whether `step` is one of them:
    /// `people:on|off`, `people:<radius>` (on, within that many metres),
    /// `waitpeople` (until the people about are assembled),
    /// `lookperson[:<distance>]` (the orbit looks at the nearest person).
    pub(in crate::gui::world) fn people_smoke_step(&mut self, step: &str) -> bool {
        let (what, value) = step.split_once(':').unwrap_or((step, ""));
        let number = value.parse::<f32>().ok();
        let p = &mut self.people;
        match what {
            "people" => match number {
                Some(radius) => {
                    p.on = true;
                    p.budget.radius = radius;
                }
                None => p.on = value != "off",
            },
            "waitpeople" if !p.settled() => self.smoke.insert(0, step.to_owned()),
            "waitpeople" => {}
            "lookperson" => {
                if let Some(at) = p.nearest(self.view.camera().eye) {
                    self.view.look_at([at[0], at[1], at[2] + 1.0], number.unwrap_or(4.0));
                }
            }
            _ => return false,
        }
        true
    }
}
