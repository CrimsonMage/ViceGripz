//! A shader's declared blend state (`vg_game::shader_states`) as the
//! G-buffer targets' wgpu states: the decals' second pass, drawn over the
//! opaque parts' targets.

use vg_game::shader_states::{BlendState, TargetBlend};

/// The G-buffer's location that is the bridge's room (`room.rs`), not a
/// target of the title's: a decal leaves the room of the surface under it.
const ROOM_LOCATION: usize = 6;

/// The colour target states of the G-buffer's `formats` for a pixel
/// program writing `outputs`, blended by `blend` where given; `Err` with
/// the reason where the state has no wgpu equal.
pub fn targets(formats: &[wgpu::TextureFormat], outputs: &[u32], blend: Option<&BlendState>) -> Result<Vec<Option<wgpu::ColorTargetState>>, String> {
    if blend.is_some_and(|b| b.alpha_to_coverage) {
        return Err("the declared blend state takes alpha to coverage (no multisampled G-buffer)".into());
    }
    formats
        .iter()
        .enumerate()
        .map(|(location, &format)| {
            let written = outputs.contains(&(location as u32));
            let (blend, write_mask) = match blend {
                None => (None, wgpu::ColorWrites::ALL),
                Some(_) if location == ROOM_LOCATION => (None, wgpu::ColorWrites::empty()),
                Some(state) => {
                    // One state for every target unless it blends per target.
                    let target = state.targets[if state.independent { location } else { 0 }];
                    (component_blend(&target)?, wgpu::ColorWrites::from_bits_truncate(u32::from(target.write_mask)))
                }
            };
            let write_mask = if written { write_mask } else { wgpu::ColorWrites::empty() };
            Ok(Some(wgpu::ColorTargetState { format, blend, write_mask }))
        })
        .collect()
}

/// A target's blend, `None` where it does not blend.
fn component_blend(target: &TargetBlend) -> Result<Option<wgpu::BlendState>, String> {
    if !target.enabled {
        return Ok(None);
    }
    Ok(Some(wgpu::BlendState {
        color: component(target.source, target.destination, target.operation)?,
        alpha: component(target.source_alpha, target.destination_alpha, target.operation_alpha)?,
    }))
}

fn component(source: u8, destination: u8, operation: u8) -> Result<wgpu::BlendComponent, String> {
    let operation = match operation {
        1 => wgpu::BlendOperation::Add,
        2 => wgpu::BlendOperation::Subtract,
        3 => wgpu::BlendOperation::ReverseSubtract,
        4 => wgpu::BlendOperation::Min,
        5 => wgpu::BlendOperation::Max,
        _ => return Err(format!("blend operation {operation} unknown")),
    };
    // Direct3D ignores the factors of a minimum or maximum; wgpu takes
    // them as one.
    if matches!(operation, wgpu::BlendOperation::Min | wgpu::BlendOperation::Max) {
        return Ok(wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation });
    }
    Ok(wgpu::BlendComponent { src_factor: factor(source)?, dst_factor: factor(destination)?, operation })
}

/// A Direct3D 12 blend factor's number as wgpu's factor.
// A flat table of the API's numbering.
fn factor(number: u8) -> Result<wgpu::BlendFactor, String> {
    use wgpu::BlendFactor as F;
    Ok(match number {
        1 => F::Zero,
        2 => F::One,
        3 => F::Src,
        4 => F::OneMinusSrc,
        5 => F::SrcAlpha,
        6 => F::OneMinusSrcAlpha,
        7 => F::DstAlpha,
        8 => F::OneMinusDstAlpha,
        9 => F::Dst,
        10 => F::OneMinusDst,
        11 => F::SrcAlphaSaturated,
        14 => F::Constant,
        15 => F::OneMinusConstant,
        16 => F::Src1,
        17 => F::OneMinusSrc1,
        18 => F::Src1Alpha,
        19 => F::OneMinusSrc1Alpha,
        _ => return Err(format!("blend factor {number} has no wgpu equal")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMATS: [wgpu::TextureFormat; 7] = [wgpu::TextureFormat::Rgba8Unorm; 7];

    fn target(enabled: bool, factors: [u8; 4], write_mask: u8) -> TargetBlend {
        TargetBlend { enabled, source: factors[0], destination: factors[1], operation: 1, source_alpha: factors[2], destination_alpha: factors[3], operation_alpha: 1, write_mask }
    }

    #[test]
    fn an_opaque_pair_writes_its_outputs_unblended() {
        let made = targets(&FORMATS, &[0, 2], None).unwrap();
        assert_eq!(made[0].as_ref().map(|t| (t.blend, t.write_mask)), Some((None, wgpu::ColorWrites::ALL)));
        assert_eq!(made[1].as_ref().map(|t| t.write_mask), Some(wgpu::ColorWrites::empty()));
    }

    #[test]
    fn a_decal_blends_per_target_and_keeps_the_room() {
        let mut state = BlendState { alpha_to_coverage: false, independent: true, targets: [target(false, [2, 1, 2, 1], 0xf); 8] };
        state.targets[0] = target(true, [5, 6, 2, 2], 7);
        let made = targets(&FORMATS, &[0, 1, 6], Some(&state)).unwrap();
        let first = made[0].as_ref().unwrap();
        assert_eq!(first.write_mask, wgpu::ColorWrites::COLOR);
        assert_eq!(first.blend.unwrap().color, wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add });
        assert_eq!(made[1].as_ref().unwrap().blend, None);
        assert_eq!(made[6].as_ref().unwrap().write_mask, wgpu::ColorWrites::empty());
        state.alpha_to_coverage = true;
        assert!(targets(&FORMATS, &[0], Some(&state)).is_err());
    }
}
