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
/// G-buffer) program, not one of the mirror reflection's.
fn writes_gbuffer(name: &str) -> bool {
    let name = bare(name);
    name.starts_with("PS_") && (name.contains("Deferred") || name.contains("GBuffer")) && !name.contains("MirrorReflection")
}

/// The G-buffer pair of `shader`: its pixel program (the alpha-tested one
/// where `cut_out` and the shader has one, else the plain one) and the
/// mesh program of the same pass. `None` where the shader lists no such
/// pair.
pub fn gbuffer_pair(shader: &ShaderPrograms, cut_out: bool) -> Option<(&Listed, &Listed)> {
    let candidates: Vec<&Listed> = shader.pixel.iter().filter(|p| p.name.as_deref().is_some_and(writes_gbuffer)).collect();
    let clips = |p: &Listed| p.name.as_deref().is_some_and(|n| n.contains("AlphaClip"));
    let pixel = candidates.iter().copied().find(|p| clips(p) == cut_out).or_else(|| candidates.first().copied())?;
    let pass = suffix(pixel.name.as_deref()?)?;
    let mesh = shader.vertex.iter().find(|v| v.name.as_deref().is_some_and(|n| n.starts_with("MS") && !n.contains("Mirror") && suffix(n) == Some(pass)))?;
    Some((mesh, pixel))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(name: &str, record: usize) -> Listed {
        Listed { name: Some(name.into()), record }
    }

    #[test]
    fn the_pair_shares_the_pass_suffix() {
        let shader = ShaderPrograms {
            name: "standard".into(),
            vertex: vec![listed("MS_VS_Transform_PositionOnly_8d8b5e7b_Wrapped", 1), listed("MS_VS_TransformD_c5fd36bb_Wrapped", 2), listed("MS_VS_MirrorReflectionTransformD_f0a15084_Wrapped", 3), listed("MS_VS_CascadeShadows_draw_65459485_Wrapped", 4)],
            pixel: vec![listed("PS_CascadeShadows_fade_65459485_Wrapped", 10), listed("PS_DeferredTextured_c5fd36bb_Wrapped", 11), listed("PS_MirrorReflectionDeferredTextured_f0a15084_Wrapped", 12), listed("PS_DeferredTextured_AlphaClip_c5fd36bb_Wrapped", 13)],
        };
        let (mesh, pixel) = gbuffer_pair(&shader, false).unwrap();
        assert_eq!((mesh.record, pixel.record), (2, 11));
        let (mesh, pixel) = gbuffer_pair(&shader, true).unwrap();
        assert_eq!((mesh.record, pixel.record), (2, 13));
        assert_eq!(suffix("PS_DeferredTextured_c5fd36bb_Wrapped"), Some("c5fd36bb"));
        assert_eq!(suffix("PS_Blit"), None);
        let none = ShaderPrograms { name: "x".into(), vertex: vec![], pixel: vec![listed("PS_DeferredTextured_c5fd36bb_Wrapped", 1)] };
        assert!(gbuffer_pair(&none, false).is_none());
    }
}
