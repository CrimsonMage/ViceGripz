//! The world's lights for the World view: read once, on a thread of
//! their own, when the view first turns to night (every archive's
//! distant lights and light effects, `vg_content::lights`: about half a
//! minute for the levels' archive the first time, kept in the cache
//! folder after; the archetypes' lights that hang on a bone moved to it
//! by their models' skeletons), and those about the region handed to the
//! view, the archetypes' light effects at their placements, and the
//! windows lit at night (`lamps.rs` chooses the nearest each frame).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui;
use vg_content::lights::Light;
use vg_content::windows::Window;

use super::Data;
use crate::gui::view3d::View3d;

/// Light effects this far beyond the region's circle are handed to the
/// view too (their light and coronas show over the edge), and the
/// distant lists' lights as far as the largest are drawn (the title's
/// distant range of its large category, `lamps::FARTHEST`).
const BEYOND: f32 = 500.0;
const DISTANT_BEYOND: f32 = super::super::lamps::FARTHEST[2];
/// A distant list's light this near a light effect stands in for it.
const STANDS_IN: f32 = 1.0;
/// A light effect of at most this intensity whose distant list's
/// stand-in lies this near it with the same reach (to `SAME_REACH`) takes
/// the stand-in's intensity (`lend_strength`).
const UNIT_INTENSITY: f32 = 1.0;
const SAME_PLACE: f32 = 0.1;
const SAME_REACH: f32 = 0.5;
/// The lit windows this far beyond the circle are handed to the view.
const WINDOWS_BEYOND: f32 = 1500.0;

#[derive(Default)]
pub(super) struct WorldLights {
    all: Option<Arc<Read>>,
    reading: Option<Receiver<Read>>,
    /// The circle the view's lights were chosen for.
    chosen_for: Option<([f32; 2], f32)>,
}

/// What is read of every archive's lights: those in the world (the
/// distant lists, the map entities' light effects) and the archetypes'
/// light effects in their own space, by the archetype's name.
#[derive(Default)]
struct Read {
    placed: Vec<Light>,
    archetypes: HashMap<u32, Vec<Light>>,
    /// The windows the title lights at night (`vg_content::windows`).
    windows: Vec<Window>,
    /// The lights of interiors' entities in each entity's space, by the
    /// archive, item and number its placements name (`Placement::archive`,
    /// `item`, `ordinal` of an interior's entity).
    interior: HashMap<(u8, u32, u32), Vec<Light>>,
}

/// The lights about the circle (middle `[x, y]`, `radius`): the distant
/// lists' within [`DISTANT_BEYOND`] of it, the light effects within
/// [`BEYOND`] (the map entities', the archetypes' where their placements
/// stand, the interiors' entities' where those are placed), each once (a
/// model placed twice at the same place, as some maps do, would light it
/// twice).
fn about(all: &Read, data: &Data, [x, y]: [f32; 2], radius: f32) -> Vec<Light> {
    let within = |p: [f32; 3], reach: f32| (p[0] - x).hypot(p[1] - y) < radius + reach;
    let mut out: Vec<Light> = all.placed.iter().filter(|l| within(l.position, if l.distant { DISTANT_BEYOND } else { BEYOND })).copied().collect();
    for placement in data.world.index.placements.iter().filter(|p| within(p.position, BEYOND)) {
        if let Some(lights) = all.archetypes.get(&placement.model) {
            out.extend(lights.iter().map(|l| l.placed(placement)));
        }
        let entity = (placement.inside != 0).then(|| all.interior.get(&(placement.archive, placement.item, placement.ordinal))).flatten();
        if let Some(lights) = entity {
            out.extend(lights.iter().map(|l| l.placed(placement)));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert((l.position.map(|v| (v * 100.0).round() as i32), l.colour, l.intensity.to_bits())));
    lend_strength(&mut out);
    lend_shape(&mut out);
    drop_indoor_distant(&mut out, data, ([x, y], radius + BEYOND));
    mark_stood_in(&mut out);
    out
}

/// Gives the light effects of intensity 1 or less their distant list
/// stand-in's intensity: a stand-in at the same place with the same
/// reach (the title's tools write the distant lists from the effects).
/// Many fittings' spots read 1 (a prison cell's ceiling light: 1 cd,
/// its stand-in 2,574 cd, reach 6 m both), their strength held in a
/// member not understood yet; as read they lit nothing.
fn lend_strength(lights: &mut [Light]) {
    let cell = |p: [f32; 3]| p.map(|v| (v / SAME_PLACE).floor() as i32);
    let mut stand_ins: HashMap<[i32; 3], Vec<(f32, f32, [f32; 3])>> = HashMap::new();
    for l in lights.iter().filter(|l| l.distant && l.intensity > UNIT_INTENSITY) {
        stand_ins.entry(cell(l.position)).or_default().push((l.intensity, l.reach, l.position));
    }
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>() <= SAME_PLACE * SAME_PLACE;
    for light in lights.iter_mut().filter(|l| !l.distant && l.intensity > 0.0 && l.intensity <= UNIT_INTENSITY) {
        let [x, y, z] = cell(light.position);
        let lent = (-1..=1)
            .flat_map(|i| (-1..=1).flat_map(move |j| (-1..=1).map(move |k| [x + i, y + j, z + k])))
            .filter_map(|c| stand_ins.get(&c))
            .flatten()
            .find(|(_, reach, place)| (reach - light.reach).abs() <= SAME_REACH && near(*place, light.position));
        if let Some(&(intensity, _, _)) = lent {
            light.intensity = intensity;
        }
    }
}

/// The distant list's light at the same place as `light` (within
/// [`SAME_PLACE`]) of the same kind, among `twins` (by their cell of
/// that size).
fn twin_of<'a>(twins: &'a HashMap<[i32; 3], Vec<Light>>, light: &Light) -> Option<&'a Light> {
    let [x, y, z] = light.position.map(|v| (v / SAME_PLACE).floor() as i32);
    let near = |a: [f32; 3], b: [f32; 3]| {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>() <= SAME_PLACE * SAME_PLACE
    };
    (-1..=1)
        .flat_map(|i| (-1..=1).flat_map(move |j| (-1..=1).map(move |k| [x + i, y + j, z + k])))
        .filter_map(|c| twins.get(&c))
        .flatten()
        .find(|t| t.kind == light.kind && near(t.position, light.position))
}

/// Gives the light effects the shape of their distant list's twin (at
/// the same place, of the same kind; the title's tools write the lists
/// from the effects): its clip plane, and a spot its way and its cones.
/// The title lights a list light's volume by them (the evaluator's feed
/// on distant lights, §2 and §4); its full light's own plane and cone
/// are not decoded, and the effects' spots read pointing along a street
/// lamp's arm, the twin straight down.
fn lend_shape(lights: &mut [Light]) {
    let mut twins: HashMap<[i32; 3], Vec<Light>> = HashMap::new();
    for l in lights
        .iter()
        .filter(|l| l.distant && (l.plane != [0.0; 4] || l.cone > -0.99))
    {
        twins
            .entry(l.position.map(|v| (v / SAME_PLACE).floor() as i32))
            .or_default()
            .push(*l);
    }
    if twins.is_empty() {
        return;
    }
    for light in lights.iter_mut().filter(|l| !l.distant) {
        let Some(twin) = twin_of(&twins, light) else {
            continue;
        };
        light.plane = twin.plane;
        if twin.cone > -0.99 {
            (light.direction, light.cone, light.inner) = (twin.direction, twin.cone, twin.inner);
        }
    }
}

/// Leaves out the distant lists' lights that stand in a room of a placed
/// interior within the circle (middle, radius): the lists are the
/// outside's stand-ins, and a room is lit by its own fittings (a prison
/// cell's LOD ceiling light of 2,574 cd, 0.9 m over the eye, whitened
/// it).
fn drop_indoor_distant(lights: &mut Vec<Light>, data: &Data, ([x, y], radius): ([f32; 2], f32)) {
    let index = &data.world.index;
    let interiors: Vec<(&vg_content::world::Placement, &vg_content::rooms::Layout, f32)> = index
        .instances
        .iter()
        .filter_map(|instance| {
            let layout = index.layouts.get(&instance.model)?;
            let reach = (0..3).map(|a| (layout.high[a] - layout.low[a]).powi(2)).sum::<f32>().sqrt() * instance.scale[0].abs().max(instance.scale[1].abs()).max(1.0) + 1.0;
            ((instance.position[0] - x).hypot(instance.position[1] - y) < radius + reach).then_some((instance, layout.as_ref(), reach))
        })
        .collect();
    if interiors.is_empty() {
        return;
    }
    let indoors = |p: [f32; 3]| {
        interiors.iter().any(|(instance, layout, reach)| {
            let near = (0..3).map(|a| (p[a] - instance.position[a]).powi(2)).sum::<f32>().sqrt() <= *reach;
            near && layout.room_at(vg_content::rooms::local(instance, p)).is_some()
        })
    };
    lights.retain(|l| !l.distant || !indoors(l.position));
}

/// Marks the distant lists' lights that stand in for a light effect
/// here ([`crate::gui::lamps::STOOD_IN`] on their category): one within
/// [`STANDS_IN`] of it. The light effect lights what is near; the LOD
/// light only the far (`scene.wgsl`: `lod_share`). Those for which no
/// light effect is read (an interior's lights whose fittings are not
/// placed) keep lighting what is near.
fn mark_stood_in(lights: &mut [Light]) {
    let cell = |p: [f32; 3]| p.map(|v| (v / STANDS_IN).floor() as i32);
    let effects: std::collections::HashSet<[i32; 3]> = lights.iter().filter(|l| !l.distant).map(|l| cell(l.position)).collect();
    for light in lights.iter_mut().filter(|l| l.distant) {
        let [x, y, z] = cell(light.position);
        let near = (-1..=1).any(|i| (-1..=1).any(|j| (-1..=1).any(|k| effects.contains(&[x + i, y + j, z + k]))));
        if near {
            light.category |= crate::gui::lamps::STOOD_IN;
        }
    }
}

impl WorldLights {
    /// Starts reading the lights once and hands the view those about
    /// `circle` (middle and radius, seen from above) once read: at every
    /// hour, as a light effect is lit by its own hours (the title by day
    /// lights the effects whose hours hold it: the evaluator's feed on
    /// distant lights, §5).
    pub(super) fn feed(&mut self, view: &mut View3d, data: &Arc<Data>, cache: &Path, circle: ([f32; 2], f32), ctx: &egui::Context) {
        if self.all.is_none() && self.reading.is_none() {
            self.reading = Some(read(Arc::clone(data), cache.to_path_buf(), ctx.clone()));
        }
        if let Some(reading) = &self.reading {
            match reading.try_recv() {
                Ok(lights) => {
                    self.all = Some(Arc::new(lights));
                    self.reading = None;
                    self.chosen_for = None;
                }
                Err(_) => return,
            }
        }
        let Some(all) = &self.all else {
            return;
        };
        if self.chosen_for == Some(circle) {
            return;
        }
        let (middle, radius) = circle;
        view.lights = about(all, data, middle, radius);
        let [x, y] = middle;
        view.windows = all.windows.iter().filter(|w| (w.corner[0] - x).hypot(w.corner[1] - y) < radius + WINDOWS_BEYOND).copied().collect();
        self.chosen_for = Some(circle);
    }

    /// Whether the lights are read: a picture of a region waits for
    /// them. They are read only while a region is drawn (`feed`), so
    /// another view (the Map, the Models tab) does not wait: it waited
    /// for ever, and its picture was never taken.
    pub(super) fn settled_for(&self, region: bool) -> bool {
        !region || (self.reading.is_none() && self.all.is_some())
    }
}

/// The skeleton of the model placed by the name `archetype`, if it has one.
fn skeleton_of(data: &Data, archetype: u32) -> Option<vg_content::skeleton::Skeleton> {
    let model = data.world.model(archetype)?;
    let archive = data.archives.get(usize::from(model.archive))?;
    let system = vg_content::image::load_system(archive.file.bytes(), &archive.items, model.item as usize).ok()??;
    vg_content::skeleton::read(&system, model.at as usize)
}

/// Reads every archive's lights on a thread of its own.
fn read(data: Arc<Data>, cache: PathBuf, ctx: egui::Context) -> Receiver<Read> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Read::default();
        for (number, archive) in data.archives.iter().enumerate() {
            match vg_content::lights::kept(&cache, &archive.path, archive.file.bytes(), &archive.items) {
                Ok(mut found) => {
                    for (item, ordinal, light) in std::mem::take(&mut found.effects.interior) {
                        all.interior.entry((number as u8, item, ordinal)).or_default().push(light);
                    }
                    all.placed.extend(found.distant);
                    all.placed.extend(found.effects.placed);
                    vg_content::lights::on_bones(&mut found.effects.archetypes, |archetype| skeleton_of(&data, archetype));
                    for (archetype, light) in found.effects.archetypes {
                        all.archetypes.entry(archetype).or_default().push(light);
                    }
                }
                Err(e) => eprintln!("lights of {}: {e}", archive.path.display()),
            }
            match vg_content::windows::kept(&cache, &archive.path, archive.file.bytes(), &archive.items) {
                Ok(windows) => all.windows.extend(windows),
                Err(e) => eprintln!("windows of {}: {e}", archive.path.display()),
            }
        }
        let _ = send.send(all);
        ctx.request_repaint();
    });
    receive
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_region_waits_for_the_lights() {
        let unread = super::WorldLights::default();
        assert!(!unread.settled_for(true));
        assert!(unread.settled_for(false));
    }

    use super::*;

    #[test]
    fn a_light_effect_takes_its_twins_plane_and_cone() {
        let along_the_arm = Light {
            reach: 15.0,
            distant: false,
            direction: [1.0, 0.0, 0.0],
            cone: 0.2,
            ..Light::distant([1.0, 2.0, 3.0], [255; 3], 300.0, 2)
        };
        let twin = Light {
            direction: [0.0, 0.0, -1.0],
            cone: 0.5,
            inner: 0.9,
            plane: [0.0, 0.0, -2.0, 0.1],
            ..Light::distant([1.0, 2.0, 3.005], [255; 3], 300.0, 2)
        };
        let point = Light {
            kind: 1,
            ..along_the_arm
        };
        let mut lights = vec![along_the_arm, twin, point];
        lend_shape(&mut lights);
        assert_eq!(
            (
                lights[0].direction,
                lights[0].cone,
                lights[0].inner,
                lights[0].plane
            ),
            (twin.direction, 0.5, 0.9, twin.plane)
        );
        assert_eq!(lights[2], point);
    }

    #[test]
    fn a_unit_light_takes_its_stand_ins_intensity() {
        let spot = Light { reach: 6.0, distant: false, kind: 2, ..Light::distant([1.0, 2.0, 3.0], [255; 3], 1.0, 2) };
        let stand_in = Light { reach: 6.0, ..Light::distant([1.0, 2.0, 3.01], [255; 3], 2574.0, 2) };
        let far = Light { position: [1.0, 2.5, 3.0], ..spot };
        let other_reach = Light { position: [9.0, 2.0, 3.0], reach: 2.0, ..spot };
        let mut lights = vec![spot, stand_in, far, other_reach, Light { position: [9.0, 2.0, 3.0], ..stand_in }];
        lend_strength(&mut lights);
        let intensities: Vec<f32> = lights.iter().map(|l| l.intensity).collect();
        assert_eq!(intensities, vec![2574.0, 2574.0, 1.0, 1.0, 2574.0]);
    }
}
