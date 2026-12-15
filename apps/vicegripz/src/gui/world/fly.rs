//! Flying the whole map: the flat mode, the categories' side panel,
//! scenario points as markers, the jump to the next of a category, and
//! the self-test's steps of a flight.

use std::sync::atomic::Ordering;

use eframe::egui;
use vg_content::category::{self, Category};
use vg_content::world::Placement;


use super::{Data, FLY_HEIGHT, FLY_RADIUS, FLY_SPEED, Instance, Mode, POINT_BASE, Tab, WorldView, ground, named, places};
use vg_content::activity::Group;

/// What a jump looks at.
#[derive(Clone, Copy)]
enum Target<'a> {
    Point(&'a vg_content::marks::Point),
    Placement(&'a Placement),
}

impl WorldView {
    /// The category and hours of a placement drawn now.
    pub(super) fn classify(&self, data: &Data, placement: u32, model: u64) -> (u8, u32) {
        let p = self.effective(data, placement);
        let what = category::of(&data.world, &p, self.terrain.contains(&model), self.gathered.as_ref().map(|g| &g.uses));
        (what as u8, category::hours(&data.world, &p))
    }

    /// Flies over the whole map from (x, y), at `z` or above the ground
    /// there: the flat mode, levels of detail by distance, the eye
    /// followed.
    pub(super) fn start_fly(&mut self, ctx: &egui::Context, at: [f32; 2], z: Option<f32>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if !self.flat {
            self.set_flat(true);
        }
        self.by_distance = true;
        self.follow = true;
        self.radius = FLY_RADIUS;
        self.budget = self.budget.max(12.0);
        self.set_centre(at);
        let height = z.unwrap_or_else(|| ground(&data.world, at, 300.0) + FLY_HEIGHT);
        self.view.mode = Mode::Fly;
        self.view.eye = [at[0], at[1], height];
        self.view.turn = 0.0;
        self.view.tilt = 0.45;
        self.view.distance = 250.0;
        self.view.speed = FLY_SPEED;
        self.tab = Tab::Region;
        self.choose(ctx);
    }

    /// Goes to the place typed: flies there, or loads the region about it.
    pub(super) fn teleport_to(&mut self, ctx: &egui::Context, at: [f32; 3]) {
        let z = at[2].is_finite().then_some(at[2]);
        if self.view.mode == Mode::Fly {
            let Some(data) = self.data.clone() else {
                return;
            };
            let height = z.unwrap_or_else(|| ground(&data.world, [at[0], at[1]], 300.0) + FLY_HEIGHT);
            self.view.eye = [at[0], at[1], height];
            self.set_centre([at[0], at[1]]);
            self.choose(ctx);
        } else {
            self.start_fly(ctx, [at[0], at[1]], z);
        }
    }

    /// Changes between the flat mode and textures: the models on the GPU
    /// are of one or the other, so they are dropped and loaded again.
    pub(super) fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
        self.view.flat = flat;
        if let Ok(mut gpu) = self.view.gpu.lock() {
            gpu.clear();
        }
        if let Some(shown) = &self.shown {
            shown.loading.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Flies to the next placement of `what` in the whole world (the
    /// nearest first, from where the first jump was asked) and picks it.
    /// Terrain is known only once loaded and is not searched.
    pub(super) fn jump(&mut self, ctx: &egui::Context, what: Category) {
        let uses = self.gathered.clone();
        let only = self.view.only_kind;
        self.jump_to(ctx, what as u8, what.name(), |n, data| match n {
            Target::Point(p) => what == Category::Point && only.is_none_or(|k| k == p.scenario),
            Target::Placement(p) => what != Category::Point && category::of(&data.world, p, false, uses.as_ref().map(|g| &g.uses)) == what,
        });
    }

    /// Flies to the next scenario point of an activity group.
    pub(super) fn jump_group(&mut self, ctx: &egui::Context, group: Group) {
        let gathered = self.gathered.clone();
        let only = self.view.only_kind;
        self.jump_to(ctx, 100 + group as u8, group.name(), |n, _| match n {
            Target::Point(p) => gathered.as_ref().is_some_and(|g| g.group(p.scenario) == group) && only.is_none_or(|k| k == p.scenario),
            Target::Placement(_) => false,
        });
    }

    /// Flies to the next of what `wanted` takes (kept by `key`, nearest
    /// first from where the first jump was asked) and picks it.
    fn jump_to(&mut self, ctx: &egui::Context, key: u8, label: &str, wanted: impl Fn(Target, &Data) -> bool) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let eye = self.view.camera().eye;
        let far = |p: [f32; 3]| (p[0] - eye[0]).powi(2) + (p[1] - eye[1]).powi(2);
        let (list, next) = self.jumps.entry(key).or_insert_with(|| {
            let points = data.world.index.points.iter().enumerate();
            let mut found: Vec<(f32, u32)> = points.filter(|(_, p)| wanted(Target::Point(p), &data)).map(|(n, p)| (far(p.position), POINT_BASE | n as u32)).collect();
            let placements = data.world.index.placements.iter().enumerate();
            found.extend(placements.filter(|(_, p)| wanted(Target::Placement(p), &data)).map(|(n, p)| (far(p.position), n as u32)));
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            (found.into_iter().map(|f| f.1).collect(), 0)
        });
        let Some(&target) = list.get(*next % list.len().max(1)) else {
            self.message = format!("No {} found in the world.", label.to_lowercase());
            return;
        };
        *next += 1;
        let at = if target >= POINT_BASE {
            data.world.index.points[(target - POINT_BASE) as usize].position
        } else {
            self.effective(&data, target).position
        };
        if !self.flat || self.view.mode != Mode::Fly {
            self.start_fly(ctx, [at[0], at[1]], Some(at[2] + 15.0));
        }
        // Looking north at it from 30 m south and 15 m up.
        self.view.eye = [at[0], at[1] - 30.0, at[2] + 15.0];
        self.view.turn = 0.0;
        self.view.tilt = 0.46;
        self.set_centre([at[0], at[1]]);
        self.then_pick = Some(target);
        self.choose(ctx);
    }

    /// The self-test's steps of the points' groups and of a steady
    /// flight; whether `what` was one.
    fn smoke_points_step(&mut self, ctx: &egui::Context, what: &str, value: &str) -> bool {
        let group = Group::ALL.into_iter().find(|g| g.short() == value);
        match what {
            "cruise" => {
                let v: Vec<f32> = value.split(':').filter_map(|n| n.parse().ok()).collect();
                if let [speed, seconds] = v[..] {
                    self.view.set_mode(Mode::Fly);
                    // The panel's speed reads the flight's.
                    self.view.speed = speed;
                    self.cruise = Some((speed, seconds));
                }
            }
            // budget:<millions>: the region's triangle budget (a
            // reference flight without one: a large number).
            "budget" => {
                if let Ok(millions) = value.parse::<f32>() {
                    self.budget = millions.max(0.1);
                }
            }
            "nextgroup" => {
                if let Some(g) = group {
                    self.jump_group(ctx, g);
                }
            }
            "hidegroup" => self.view.hidden |= group.map_or(0, named::group_bits),
            "onlygroup" => self.view.hidden = !(group.map_or(0, named::group_bits) | 1 << Category::Point as u8) & named::point_bits() | self.view.hidden & !named::point_bits(),
            "onlytype" => {
                let picked = self.picked_point().and_then(|n| self.data.as_ref().map(|d| d.world.index.points[n].scenario));
                self.view.only_kind = picked;
            }
            _ => return false,
        }
        true
    }

    /// The self-test's steps of a flight and of the side panel:
    /// `flymap`, `forward:<m>`, `up:<m>`, `turn:<degrees>`,
    /// `tilt:<degrees>`, `teleport:x:y[:z]`, `hide:<category>`,
    /// `show:<category>`, `only:<category>`, `hour:<h>`, `pickpoint`,
    /// `nextgroup:<group>`, `hidegroup:<group>`, `onlygroup:<group>`,
    /// `onlytype` (the picked point's), `waitnames` (until the names
    /// are there), `cruise:<m/s>:<seconds>` (a steady flight),
    /// `budget:<millions of triangles>`.
    pub(super) fn smoke_fly_step(&mut self, ctx: &egui::Context, step: &str) {
        let (what, value) = step.split_once(':').unwrap_or((step, ""));
        if self.view.daylight.step(step) || self.smoke_points_step(ctx, what, value) {
            return;
        }
        let number = value.parse::<f32>().unwrap_or(0.0);
        let category = Category::ALL.into_iter().find(|c| c.short() == value);
        let bit = match category {
            Some(Category::Point) => named::point_bits(),
            Some(c) => 1u64 << c as u8,
            None => 0,
        };
        match what {
            "flymap" => {
                let centre = self.centre;
                self.start_fly(ctx, centre, None);
            }
            "forward" | "up" => {
                let forward = self.view.camera().axes()[2];
                let flat = (forward[0].powi(2) + forward[1].powi(2)).sqrt().max(1e-3);
                if what == "up" {
                    self.view.eye[2] += number;
                } else {
                    for i in 0..2 {
                        self.view.eye[i] += forward[i] / flat * number;
                    }
                }
                self.choose(ctx);
            }
            "eye" => {
                // eye:x:y:z:turn:tilt, turn and tilt in degrees: the
                // camera set outright, for pictures that can be compared.
                let v: Vec<f32> = value.split(':').filter_map(|n| n.parse().ok()).collect();
                if let [x, y, z, turn, tilt] = v[..] {
                    self.view.set_mode(Mode::Fly);
                    self.view.eye = [x, y, z];
                    self.view.turn = turn.to_radians();
                    self.view.tilt = tilt.to_radians().clamp(-1.55, 1.55);
                    self.choose(ctx);
                }
            }
            "allsets" => self.show_every_set(ctx, true),
            "turn" => self.view.turn += number.to_radians(),
            "tilt" => self.view.tilt = (self.view.tilt + number.to_radians()).clamp(-1.55, 1.55),
            "teleport" => {
                let place = value.replace(':', ",");
                if let Some(at) = places::parse_place(&place) {
                    self.teleport_to(ctx, at);
                }
            }
            "next" => {
                if let Some(what) = category {
                    self.jump(ctx, what);
                }
            }
            "hide" => self.view.hidden |= bit,
            "show" => self.view.hidden &= !bit,
            "only" => self.view.hidden = !bit,
            "hour" => self.view.hour = value.parse().ok().filter(|h| *h < 24),
            // `sun:<azimuth>:<elevation>` about the view (0 behind the eye,
            // 180 facing it), as the views' Sun control sets it.
            "sun" => self.view.sun = Some(sun_by_hand(value)),
            "pickpoint" => {
                // The scenario point nearest the middle of the view.
                let camera = self.view.camera();
                let view = &self.view;
                if let Some(shown) = &mut self.shown {
                    let [right, up, forward] = camera.axes();
                    let off_axis = |i: &Instance| {
                        let d: [f32; 3] = std::array::from_fn(|a| i.matrix[a][3] - camera.eye[a]);
                        let ahead = (0..3).map(|a| d[a] * forward[a]).sum::<f32>();
                        let side = (0..3).map(|a| d[a] * right[a]).sum::<f32>().hypot((0..3).map(|a| d[a] * up[a]).sum::<f32>());
                        if ahead > 0.0 { side / ahead } else { f32::MAX }
                    };
                    let best = (0..shown.instances.len())
                        .filter(|&n| shown.placements[n] >= POINT_BASE && view.shows(&shown.instances[n]))
                        .min_by(|&a, &b| off_axis(&shown.instances[a]).total_cmp(&off_axis(&shown.instances[b])));
                    shown.selected = best.into_iter().collect();
                }
            }
            _ => {}
        }
    }
}

/// `<azimuth>:<elevation>` in degrees (the elevation 30 where it is not
/// given), the sun set by hand (`View3d::sun`).
fn sun_by_hand(value: &str) -> [f32; 2] {
    let mut numbers = value.split(':').map(|n| n.parse::<f32>().ok());
    let azimuth = numbers.next().flatten().unwrap_or(0.0);
    let elevation = numbers.next().flatten().unwrap_or(30.0);
    [azimuth, elevation]
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sun_by_hand_reads_its_azimuth_and_elevation() {
        assert_eq!(super::sun_by_hand("0:15"), [0.0, 15.0]);
        assert_eq!(super::sun_by_hand("90"), [90.0, 30.0]);
        assert_eq!(super::sun_by_hand(""), [0.0, 30.0]);
    }
}
