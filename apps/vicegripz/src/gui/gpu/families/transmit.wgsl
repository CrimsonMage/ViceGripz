// ---- Glass and liquids by two blend sources ----
//
// Joined after the scene and its families into the program made where
// the device blends by two sources (`device::TRANSMIT_WGSL`, led by
// `enable dual_source_blending;`). The title keeps the background behind
// glass by what comes through, per channel, and adds the light the
// surface sends (`flora_blend`); the first source is that light, the
// second what comes through (`device::TRANSMIT`: colour = first + what is
// there times second).

struct Transmitted {
    @location(0) @blend_src(0) light: vec4<f32>,
    @location(0) @blend_src(1) through: vec4<f32>,
}

@fragment
fn fs_transmit(in: Varyings, @builtin(front_facing) front: bool) -> Transmitted {
    // Shading sets what the surface sends and lets through.
    _ = shade(in, front);
    let kept = transmitted_kept;
    let coverage = 1.0 - (kept.r + kept.g + kept.b) / 3.0;
    return Transmitted(vec4<f32>(transmitted_light * frame.eye.w, coverage), vec4<f32>(kept, 0.0));
}
