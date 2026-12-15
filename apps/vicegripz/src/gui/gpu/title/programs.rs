//! Which of a material shader's programs draw it into the G-buffer.
//!
//! A material shader's description lists all its programs: depth, shadow,
//! mirror, velocity, transparency, trail map and G-buffer programs
//! (`vg_content::shaders::ShaderPrograms`). The programs of one pass end
//! in the same eight-digit suffix: `standard` lists
//! `MS_VS_TransformD_<s>` and `PS_DeferredTextured_<s>`, its shadow pair
//! `MS_VS_CascadeShadows_draw_<t>` and `PS_CascadeShadows_fade_<t>`. So
//! the G-buffer pair is the pixel program that writes the G-buffer
//! (a deferred program, not of the mirror reflection) and the mesh
//! program with its suffix.
//!
//! Not every shader pairs so: `prop_batch` draws its G-buffer with
//! `MS_VS_TransformD_<s>` and `PS_DeferredTextured_<a>`, and lists
//! `MS_VS_Transform_<b>`, its forward and transparency passes' mesh
//! program, whose outputs meet that pixel program's inputs too. Which
//! programs a pass pairs is in the description's techniques
//! (`vg_game::shader_states`), so the pair is taken from its
//! `deferred_drawmeshlets` technique (`deferredalphaclip_drawmeshlets`
//! for a cut-out). Where the description's techniques are not read, or
//! it has neither, the pair is inferred as above: the mesh programs that
//! may draw a G-buffer are offered, the pixel program's suffix first,
//! then in the description's order, and the caller takes the first whose
//! outputs meet the pixel program's inputs (**inferred**).

use vg_content::shaders::{Listed, ShaderPrograms};

/// A program's name without the `_Wrapped` the archive adds.
fn bare(name: &str) -> &str {
    name.strip_suffix("_Wrapped").unwrap_or(name)
}

/// The pass suffix of a program's name: its last eight hex digits.
pub fn suffix(name: &str) -> Option<&str> {
    let (_, tail) = bare(name).rsplit_once('_')?;
    (tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_hexdigit())).then_some(tail)
}

/// Whether a pixel program writes the G-buffer: a deferred (or
/// G-buffer) program, not one of the mirror reflection's nor a burning
/// variant's (`Fire`).
fn writes_gbuffer(name: &str) -> bool {
    let name = bare(name);
    name.starts_with("PS_") && (name.contains("Deferred") || name.contains("GBuffer")) && !name.contains("MirrorReflection") && !name.contains("Fire")
}

/// Words of a mesh program's name that say it draws for another pass
/// than the G-buffer (depth, shadows, reflections, masks, transparency).
/// `Fire` marks the variants drawn while a thing burns.
const OTHER_PASSES: [&str; 12] = ["PositionOnly", "Mirror", "Shadow", "LinearDepth", "EntityMask", "Trailmap", "AlphaPrepass", "Transmission", "Silhouette", "Voxelize", "PrimeZ", "Fire"];

/// Whether a mesh program may draw a G-buffer.
fn may_draw_gbuffer(name: &str) -> bool {
    name.starts_with("MS") && !OTHER_PASSES.iter().any(|w| name.contains(w))
}

/// The techniques that draw a part that is not skinned into the
/// G-buffer: the plain one and the alpha-tested one.
const DEFERRED: &str = "deferred_drawmeshlets";
const DEFERRED_ALPHA_CLIP: &str = "deferredalphaclip_drawmeshlets";

/// The G-buffer pixel program of `shader` (the alpha-tested one where
/// `cut_out` and the shader has one, else the plain one) and the mesh
/// programs that may draw with it: the one its G-buffer technique names
/// where it has one, else as inferred (the module's comment). `None`
/// where the shader lists no G-buffer pixel program.
pub fn gbuffer_pair(shader: &ShaderPrograms, cut_out: bool) -> Option<(Vec<&Listed>, &Listed)> {
    by_technique(shader, cut_out).or_else(|| inferred_pair(shader, cut_out))
}

/// The blend state `shader`'s plain G-buffer pass names, where its
/// techniques are read and it has that pass: `Some(None)` where the pass
/// names none (the title's code then sets it).
pub fn gbuffer_blend(shader: &ShaderPrograms) -> Option<Option<vg_game::shader_states::BlendState>> {
    let technique = shader.techniques.iter().find(|t| t.name == DEFERRED)?;
    Some(technique.passes.first()?.blend)
}

/// The pair `shader`'s G-buffer technique names: the alpha-tested one's
/// where `cut_out` and it has one, else the plain one's.
fn by_technique(shader: &ShaderPrograms, cut_out: bool) -> Option<(Vec<&Listed>, &Listed)> {
    let technique = |name: &str| shader.techniques.iter().find(|t| t.name == name);
    let chosen = cut_out.then(|| technique(DEFERRED_ALPHA_CLIP)).flatten().or_else(|| technique(DEFERRED))?;
    let pass = chosen.passes.first()?;
    let mesh = shader.vertex.get(pass.vertex?)?;
    let pixel = shader.pixel.get(pass.pixel?)?;
    Some((vec![mesh], pixel))
}

/// The pair as inferred from the programs' names (the module's comment).
fn inferred_pair(shader: &ShaderPrograms, cut_out: bool) -> Option<(Vec<&Listed>, &Listed)> {
    let candidates: Vec<&Listed> = shader.pixel.iter().filter(|p| p.name.as_deref().is_some_and(writes_gbuffer)).collect();
    let clips = |p: &Listed| p.name.as_deref().is_some_and(|n| n.contains("AlphaClip"));
    let pixel = candidates.iter().copied().find(|p| clips(p) == cut_out).or_else(|| candidates.first().copied())?;
    let pass = suffix(pixel.name.as_deref()?)?;
    let meshes: Vec<&Listed> = shader.vertex.iter().filter(|v| v.name.as_deref().is_some_and(may_draw_gbuffer)).collect();
    let (same, other): (Vec<&Listed>, Vec<&Listed>) = meshes.into_iter().partition(|v| v.name.as_deref().and_then(suffix) == Some(pass));
    let ordered: Vec<&Listed> = same.into_iter().chain(other).collect();
    (!ordered.is_empty()).then_some((ordered, pixel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_game::shader_states::{Declared, Pass, Technique};

    fn listed(name: &str, record: usize) -> Listed {
        Listed { name: Some(name.into()), record }
    }

    #[test]
    fn the_pair_shares_the_pass_suffix() {
        let shader = ShaderPrograms {
            name: "standard".into(),
            vertex: vec![listed("MS_VS_Transform_PositionOnly_8d8b5e7b_Wrapped", 1), listed("MS_VS_TransformD_c5fd36bb_Wrapped", 2), listed("MS_VS_MirrorReflectionTransformD_f0a15084_Wrapped", 3), listed("MS_VS_CascadeShadows_draw_65459485_Wrapped", 4)],
            pixel: vec![listed("PS_CascadeShadows_fade_65459485_Wrapped", 10), listed("PS_DeferredTextured_c5fd36bb_Wrapped", 11), listed("PS_MirrorReflectionDeferredTextured_f0a15084_Wrapped", 12), listed("PS_DeferredTextured_AlphaClip_c5fd36bb_Wrapped", 13)],
            blend: Declared::None,
            techniques: vec![],
        };
        let (meshes, pixel) = gbuffer_pair(&shader, false).unwrap();
        assert_eq!((meshes.iter().map(|m| m.record).collect::<Vec<_>>(), pixel.record), (vec![2], 11));
        let (meshes, pixel) = gbuffer_pair(&shader, true).unwrap();
        assert_eq!((meshes[0].record, pixel.record), (2, 13));
        assert_eq!(suffix("PS_DeferredTextured_c5fd36bb_Wrapped"), Some("c5fd36bb"));
        assert_eq!(suffix("PS_Blit"), None);
        let none = ShaderPrograms { name: "x".into(), vertex: vec![], pixel: vec![listed("PS_DeferredTextured_c5fd36bb_Wrapped", 1)], blend: Declared::None, techniques: vec![] };
        assert!(gbuffer_pair(&none, false).is_none());
        // A batched prop's: no mesh program of the pixel program's suffix
        // but a depth-only one; the others are offered in order.
        let batched = ShaderPrograms {
            name: "prop".into(),
            vertex: vec![listed("MS_VS_Transform_PositionOnly_4dbafe93_Wrapped", 1), listed("MS_VS_Transform_0c91b99b_Wrapped", 2), listed("MS_VS_Transform_2f2b1ecc_Wrapped", 3)],
            pixel: vec![listed("PS_DeferredTextured_aa5a1a1b_Wrapped", 10)],
            blend: Declared::None,
            techniques: vec![],
        };
        let (meshes, _) = gbuffer_pair(&batched, false).unwrap();
        assert_eq!(meshes.iter().map(|m| m.record).collect::<Vec<_>>(), [2, 3]);
    }

    #[test]
    fn a_technique_names_the_pair() {
        let technique = |name: &str, vertex, pixel| Technique { name: name.into(), passes: vec![Pass { vertex: Some(vertex), pixel: Some(pixel), blend: None }] };
        // A batched prop's: the forward pass's mesh program meets the
        // G-buffer pixel program too, but the technique names another.
        let batched = ShaderPrograms {
            name: "prop".into(),
            vertex: vec![listed("MS_VS_Transform_eb34a03f_Wrapped", 1), listed("MS_VS_TransformD_c5fd36bb_Wrapped", 2)],
            pixel: vec![listed("PS_Textured_Eight_e0305669_Wrapped", 10), listed("PS_DeferredTextured_942fcba4_Wrapped", 11), listed("PS_DeferredTextured_AlphaClip_942fcba4_Wrapped", 12)],
            blend: Declared::None,
            techniques: vec![technique("drawmeshlets", 0, 0), technique(DEFERRED, 1, 1), technique(DEFERRED_ALPHA_CLIP, 1, 2)],
        };
        let records = |(meshes, pixel): (Vec<&Listed>, &Listed)| (meshes.iter().map(|m| m.record).collect::<Vec<_>>(), pixel.record);
        assert_eq!(gbuffer_pair(&batched, false).map(records), Some((vec![2], 11)));
        assert_eq!(gbuffer_pair(&batched, true).map(records), Some((vec![2], 12)));
        // Without the alpha-tested technique a cut-out takes the plain one.
        let plain = ShaderPrograms { techniques: vec![technique(DEFERRED, 1, 1)], ..batched };
        assert_eq!(gbuffer_pair(&plain, true).map(records), Some((vec![2], 11)));
    }
}
