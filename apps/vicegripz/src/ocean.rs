//! The sea's waves from the weather (the evaluator's feed 53, section
//! 1.2 and plan (i)): the title's ocean spectrum, its fetch-limited
//! JONSWAP term, sampled into a set of waves the programs sum per pixel
//! (`sea_wave` of `gui/gpu/wind.wgsl`; `SeaState` there is
//! [`sea_floats`]).
//!
//! The title runs a Tessendorf FFT over three 256 by 256 cascades (READ,
//! not ported); its spectrum and its dispersion are what is kept here:
//!
//! ```text
//! wp    = 21.991 g / U (g X / U^2)^(-1/3)          peak angular frequency
//! alpha = 0.076 (g X / U^2)^(-0.22)
//! S(w)  = alpha g^3 w^-6 exp(-1.25 (wp/w)^4) 3.3^r,  r = exp(-(w/wp - 1)^2 / (2 sigma^2))
//! D(t)  = 1/(2 pi) + s ((2/pi) cos^2 t - 1/(2 pi))  about the wind, none against it
//! w     = sqrt(g k)                                 deep water, no depth term
//! ```
//!
//! U comes from the weather's Beaufort number by the usual formula
//! U = 0.836 B^1.5 m/s and X from its fetch read as kilometres (both
//! inferred: the title converts them on its CPU, not traced). The waves
//! are log-spaced bands of wavenumber, each with a few directions drawn
//! from D; a wave's amplitude is the band's share of the spectrum's
//! variance (the discrete sum's normalisation is inferred; the title's
//! per-cascade amplitude scales were not measured).

use crate::wind_table::{SeaState, hash};

/// Gravity as the title's ocean programs write it (m/s^2).
pub const G: f32 = 9.81;
/// The waves the programs sum: bands of wavenumber, directions in each.
pub const WAVES: usize = BANDS * DIRECTIONS;
const BANDS: usize = 16;
const DIRECTIONS: usize = 4;
/// Floats of the programs' block (`SeaState`): its state, then a vector
/// per wave.
pub const SEA_FLOATS: usize = 4 + 4 * WAVES;
/// JONSWAP's peak enhancement and its widths below and above the peak
/// (READ).
const GAMMA: f32 = 3.3;
const SIGMA_BELOW: f32 = 0.07;
const SIGMA_ABOVE: f32 = 0.09;
/// The directional spreading's blend between all round (0) and the cos^2
/// lobe about the wind (1): the title's is a per-cascade value not
/// measured (inferred; less than 1 so some waves cross the wind).
const SPREADING: f32 = 0.75;
/// The bands run from this share of the peak's wavenumber to the
/// shortest waves drawn (radians a metre: some 15 cm; inferred).
const LONGEST_SHARE: f32 = 0.5;
const SHORTEST: f32 = 40.0;
/// The least wind speed (m/s; the title floors it at 0.001, READ).
const LEAST_WIND: f32 = 0.001;

/// The wind speed the sea of Beaufort number `beaufort` stands for (m/s;
/// inferred, the usual formula).
pub fn beaufort_wind_speed(beaufort: f32) -> f32 {
    0.836 * beaufort.max(0.0).powf(1.5)
}

/// The fetch in metres of the timecycle's `water_ocean_fetch` (inferred:
/// kilometres; its 100 gives a 5.8 s peak at 8 m/s, plausible).
pub fn fetch_metres(fetch: f32) -> f32 {
    fetch.max(0.0) * 1000.0
}

/// The dimensionless fetch g X / U^2.
fn dimensionless_fetch(wind: f32, fetch: f32) -> f32 {
    (G * fetch / (wind * wind)).max(1e-3)
}

/// The fetch-limited spectrum's peak angular frequency (rad/s; feed 53
/// 1.2, READ: 215.73318 / U in the program, 21.991 g).
pub fn fetch_peak_frequency(wind: f32, fetch: f32) -> f32 {
    let wind = wind.max(LEAST_WIND);
    21.991 * G / wind * dimensionless_fetch(wind, fetch).powf(-1.0 / 3.0)
}

/// The fetch-limited spectrum's Phillips constant (READ: 14.627887 in the
/// program, 2 x 0.076 g^2).
pub fn fetch_alpha(wind: f32, fetch: f32) -> f32 {
    let wind = wind.max(LEAST_WIND);
    0.076 * dimensionless_fetch(wind, fetch).powf(-0.22)
}

/// JONSWAP as the title writes it, per unit of wavenumber, all
/// directions together (READ, feed 53 1.2: alpha g^3 w^-6 exp(-5/4
/// (wp/w)^4) 3.3^r; m^3, so its integral over k is the height's
/// variance).
pub fn jonswap(omega: f32, peak: f32, alpha: f32) -> f32 {
    if omega <= 0.0 || peak <= 0.0 {
        return 0.0;
    }
    let sigma = if omega <= peak { SIGMA_BELOW } else { SIGMA_ABOVE };
    let r = (-(omega / peak - 1.0).powi(2) / (2.0 * sigma * sigma)).exp();
    alpha * G.powi(3) * omega.powi(-6) * (-1.25 * (peak / omega).powi(4)).exp() * GAMMA.powf(r)
}

/// The title's directional spreading at angle `angle` from the wind
/// (READ, feed 53 1.2): all round blended toward a cos^2 lobe by
/// `spread`, none against the wind in the lobe; it integrates to 1 over
/// the circle. The density [`spreading_angle`] draws from (kept for its
/// test).
#[cfg(test)]
fn spreading(angle: f32, spread: f32) -> f32 {
    let along = angle.cos().max(0.0);
    let round = 1.0 / std::f32::consts::TAU;
    round + spread * ((2.0 / std::f32::consts::PI) * along * along - round)
}

/// An angle drawn from the spreading (`lobe` and `at` from 0 to 1): from
/// the cos^2 lobe with chance `spread` (its distribution inverted by
/// halving), else all round.
fn spreading_angle(lobe: f32, at: f32, spread: f32) -> f32 {
    use std::f32::consts::{FRAC_PI_2, PI};
    if lobe >= spread {
        return (at - 0.5) * 2.0 * PI;
    }
    // The lobe's cumulative share up to t: 1/2 + (t + sin t cos t) / pi.
    let (mut low, mut high) = (-FRAC_PI_2, FRAC_PI_2);
    for _ in 0..24 {
        let middle = 0.5 * (low + high);
        if 0.5 + (middle + middle.sin() * middle.cos()) / PI < at {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

/// A number from 0 to 1 for wave `wave` and what it is for.
fn random(wave: usize, what: u32) -> f32 {
    hash(hash(wave as u32 ^ 0x5eed_0000) ^ what.wrapping_mul(0x9e37_79b9)) as f32 / 4_294_967_296.0
}

/// The waves of the sea `sea` with the wind blowing toward `toward`
/// (unit, across the ground): per wave its wavenumber vector, amplitude
/// (m) and phase, the largest first. None in a calm.
pub fn waves(sea: &SeaState, toward: [f32; 2]) -> Vec<[f32; 4]> {
    let wind = beaufort_wind_speed(sea.beaufort);
    if wind < 0.05 {
        return Vec::new();
    }
    let fetch = fetch_metres(sea.fetch);
    let peak = fetch_peak_frequency(wind, fetch);
    let alpha = fetch_alpha(wind, fetch);
    let longest = (LONGEST_SHARE * peak * peak / G).min(SHORTEST * 0.5);
    let ratio = (SHORTEST / longest).powf(1.0 / BANDS as f32);
    let wind_angle = toward[1].atan2(toward[0]);
    let mut out = Vec::with_capacity(WAVES);
    for band in 0..BANDS {
        let low = longest * ratio.powi(band as i32);
        let high = low * ratio;
        for d in 0..DIRECTIONS {
            let n = band * DIRECTIONS + d;
            // Jittered within the band (log-uniform), so the waves do not
            // fall on one series.
            let k = low * ratio.powf(random(n, 0));
            let variance = jonswap((G * k).sqrt(), peak, alpha) * (high - low) / DIRECTIONS as f32;
            let amplitude = (2.0 * variance).sqrt();
            let angle = wind_angle + spreading_angle(random(n, 1), random(n, 2), SPREADING);
            let phase = random(n, 3) * std::f32::consts::TAU;
            out.push([k * angle.cos(), k * angle.sin(), amplitude, phase]);
        }
    }
    out.sort_by(|a, b| b[2].total_cmp(&a[2]));
    out
}

/// The sea as the programs take it (`SeaState` of `wind.wgsl`): the
/// Beaufort number, the wind speed, the waves' count, the tide; then the
/// waves.
pub fn sea_floats(sea: &SeaState, toward: [f32; 2]) -> [f32; SEA_FLOATS] {
    let set = waves(sea, toward);
    let mut out = [0.0; SEA_FLOATS];
    out[..4].copy_from_slice(&[sea.beaufort, beaufort_wind_speed(sea.beaufort), set.len() as f32, sea.tide]);
    for (slot, wave) in out[4..].chunks_exact_mut(4).zip(&set) {
        slot.copy_from_slice(wave);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fetch_terms_match_the_programs_constants() {
        // 215.73318 / U at g X / U^2 = 1 (READ), and 2 x 0.076 g^2 = 14.627887.
        let u = 8.0;
        let x = u * u / G;
        assert!((fetch_peak_frequency(u, x) - 215.733_18 / u).abs() < 1e-2);
        assert!((2.0 * fetch_alpha(u, x) * G * G - 14.627_887).abs() < 1e-3);
        // A 100 km fetch at 8 m/s: a peak of some 1.09 rad/s (feed 53).
        assert!((fetch_peak_frequency(8.0, 100_000.0) - 1.09).abs() < 0.02);
    }

    #[test]
    fn the_spectrum_peaks_at_its_peak_and_falls_away() {
        let (peak, alpha) = (1.0, 0.01);
        let at = |w: f32| jonswap(w, peak, alpha);
        assert!(at(1.0) > at(0.9) && at(1.0) > at(1.1));
        assert!(at(0.5) < 1e-3 * at(1.0));
        assert!(at(4.0) < at(2.0) && at(2.0) < at(1.0));
        assert_eq!(jonswap(0.0, peak, alpha), 0.0);
    }

    #[test]
    fn the_spreading_integrates_to_one_and_has_no_back_lobe() {
        for spread in [0.0, 0.5, 1.0] {
            let steps = 3600;
            let total: f32 = (0..steps).map(|i| spreading((i as f32 + 0.5) / steps as f32 * std::f32::consts::TAU, spread)).sum::<f32>() * std::f32::consts::TAU / steps as f32;
            assert!((total - 1.0).abs() < 1e-3, "{spread}: {total}");
        }
        assert!(spreading(std::f32::consts::PI, 1.0).abs() < 1e-6);
        // Drawn from the lobe, an angle stays within a right angle of the wind.
        for k in 0..50 {
            let a = spreading_angle(0.0, k as f32 / 49.0, 1.0);
            assert!(a.abs() <= std::f32::consts::FRAC_PI_2 + 1e-4);
        }
    }

    #[test]
    fn a_stormier_sea_has_higher_and_longer_waves_mostly_with_the_wind() {
        let calm = SeaState { beaufort: 2.0, fetch: 100.0, tide: 0.0 };
        let storm = SeaState { beaufort: 8.0, ..calm };
        let height = |set: &[[f32; 4]]| set.iter().map(|w| w[2] * w[2] * 0.5).sum::<f32>().sqrt() * 4.0;
        let (a, b) = (waves(&calm, [1.0, 0.0]), waves(&storm, [1.0, 0.0]));
        assert_eq!((a.len(), b.len()), (WAVES, WAVES));
        assert!(height(&b) > 4.0 * height(&a), "{} {}", height(&a), height(&b));
        let longest = |set: &[[f32; 4]]| set.iter().map(|w| w[0].hypot(w[1])).fold(f32::MAX, f32::min);
        assert!(longest(&b) < longest(&a));
        // The largest first, and the energy along +x.
        assert!(b.windows(2).all(|w| w[0][2] >= w[1][2]));
        let along: f32 = b.iter().map(|w| w[2] * w[2] * w[0] / w[0].hypot(w[1])).sum();
        assert!(along > 0.0);
        assert!(waves(&SeaState { beaufort: 0.0, ..calm }, [1.0, 0.0]).is_empty());
    }

    #[test]
    fn the_block_holds_the_state_and_the_waves() {
        let sea = SeaState { beaufort: 4.0, fetch: 100.0, tide: 0.45 };
        let floats = sea_floats(&sea, [0.0, 1.0]);
        assert_eq!(floats[2], WAVES as f32);
        assert_eq!(floats[3], 0.45);
        assert!((floats[1] - 0.836 * 8.0).abs() < 1e-4);
        assert!(floats[4 + 2] > 0.0);
    }
}
