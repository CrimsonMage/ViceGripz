//! A skeleton drawn over a 3D view: a dot at every bone and a line from
//! each bone to its parent, except to a hub.
//!
//! The places are right (a vehicle's wheels stand at its corners); what
//! read as a tangle on a vehicle were the lines from its root and its
//! body shell, at the middle of the body, to the hundred-odd bones hung
//! straight from them (lights, doors, seats, the suspension). Links from
//! a root or from a bone with more than [`HUB`] children are left out, so
//! the chains (doors, suspension arms, a character's limbs and fingers)
//! read; the dots still mark every bone.

use eframe::egui;
use vg_content::assembly::{Matrix, apply};
use vg_content::skeleton::Skeleton;

use super::super::view3d::View3d;

/// A bone with more children than this is a hub.
pub const HUB: usize = 6;

/// The lines a skeleton placed by `matrix` draws: each bone to its
/// parent where the parent is no root and no hub; and the bones' places.
pub fn lines(skeleton: &Skeleton, matrix: &Matrix) -> (Vec<([f32; 3], [f32; 3])>, Vec<[f32; 3]>) {
    let mut children = vec![0usize; skeleton.bones.len()];
    for bone in &skeleton.bones {
        if let Some(p) = bone.parent.filter(|&p| p < children.len()) {
            children[p] += 1;
        }
    }
    let mut out = Vec::new();
    for bone in &skeleton.bones {
        let parent = bone.parent.filter(|&p| children.get(p).is_some_and(|&c| c <= HUB));
        if let Some(parent) = parent.and_then(|n| skeleton.bones.get(n)).filter(|p| p.parent.is_some()) {
            out.push((apply(matrix, parent.at), apply(matrix, bone.at)));
        }
    }
    (out, skeleton.bones.iter().map(|b| apply(matrix, b.at)).collect())
}

/// Draws skeletons over the view drawn in `rect`.
pub fn draw(view: &View3d, ui: &egui::Ui, rect: egui::Rect, skeletons: &[(&Skeleton, Matrix)]) {
    let colour = egui::Color32::from_rgb(255, 60, 200);
    let camera = view.camera();
    let aspect = rect.width() / rect.height().max(1.0);
    let painter = ui.painter().with_clip_rect(rect);
    for (skeleton, matrix) in skeletons {
        let (links, points) = lines(skeleton, matrix);
        view.lines(ui, rect, &links, egui::Stroke::new(1.5, colour));
        for p in points {
            if let Some(seen) = camera.project(p, aspect) {
                let at = egui::pos2(rect.left() + (seen[0] * 0.5 + 0.5) * rect.width(), rect.top() + (0.5 - seen[1] * 0.5) * rect.height());
                painter.circle_filled(at, 2.0, colour);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::assembly::IDENTITY;
    use vg_content::skeleton::Bone;

    #[test]
    fn links_to_a_root_or_a_hub_are_left_out() {
        let bone = |parent: Option<usize>, x: f32| Bone { name: None, parent, at: [x, 0.0, 0.0], turn: [0.0, 0.0, 0.0, 1.0] };
        let mut bones = vec![bone(None, 0.0), bone(Some(0), 1.0), bone(Some(1), 2.0), bone(Some(0), -1.0)];
        let skeleton = Skeleton { bones: bones.clone(), signature: 0 };
        let (links, points) = lines(&skeleton, &IDENTITY);
        assert_eq!(links, [([1.0, 0.0, 0.0], [2.0, 0.0, 0.0])]);
        assert_eq!(points.len(), 4);
        // A hub's links go too.
        bones.extend((0..=HUB).map(|k| bone(Some(1), 3.0 + k as f32)));
        let (links, _) = lines(&Skeleton { bones, signature: 0 }, &IDENTITY);
        assert!(links.is_empty());
    }
}
