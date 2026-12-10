//! The title's CPU particle random numbers (the evaluator's feed 61, §2,
//! read): stateless. Nothing is drawn in sequence; every random value of
//! a particle is a hash of its seed and a salt, recomputed whenever it is
//! needed, so a particle has the same pick for a property all its life.
//! A keyframe property's salt is its own seed, which in the data is its
//! name hash; its invert byte turns the pick r into 1 - r.
//!
//! Read: the hash ([`bias`]), that a property's salt is its seed, how a
//! particle's seed is made ([`point_seed`], feed 65) and the spawn's
//! salts. Inferred: which of the domain salts the feed lists goes to
//! which draw ([`domain_draw`]), and the size's per-lane salts
//! ([`lanes`]).

/// The multiplier and increment of the hash's linear steps (read).
const MULTIPLIER: u32 = 1_664_525;
const INCREMENT: u32 = 1_013_904_223;

/// The pick in [0, 1) of the particle seeded `point_seed` for the salt
/// `salt` (feed 61, §2, read):
/// s = salt·M + I; b = (point + s)·M + I; c = b·M + s;
/// m = ((c >> 16) ^ c)·M + ((b >> 16) ^ b); r = the mantissa of
/// ((m >> 9) ^ (m >> 25)) as a float in [1, 2), less one.
pub fn bias(point_seed: u32, salt: u32) -> f32 {
    let s = salt.wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
    let b = point_seed.wrapping_add(s).wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
    let c = b.wrapping_mul(MULTIPLIER).wrapping_add(s);
    let m = ((c >> 16) ^ c).wrapping_mul(MULTIPLIER).wrapping_add((b >> 16) ^ b);
    f32::from_bits(((m >> 9) ^ (m >> 25)) | 0x3f80_0000) - 1.0
}

/// The pick of a keyframe property seeded `salt` (its name hash), turned
/// to one less it where the property's invert byte is set (read).
pub fn pick(point_seed: u32, salt: u32, inverted: bool) -> f32 {
    let r = bias(point_seed, salt);
    if inverted { 1.0 - r } else { r }
}

/// Four picks for a property's lanes (the size's w, h, d where it is not
/// proportional: the title's four-lane hash is read, its lane salts are
/// not; lane k's salt is taken as the property's plus k). (inferred)
pub fn lanes(point_seed: u32, salt: u32, inverted: bool) -> [f32; 4] {
    std::array::from_fn(|k| pick(point_seed, salt.wrapping_add(k as u32), inverted))
}

/// The fixed salts the title's domain sampling mixes the particle's seed
/// with (feed 61, §2: these constants are read; their order of use is
/// not, so lane k takes the k-th, and lanes past them the same plus a
/// multiple of the hash's multiplier). (inferred)
const DOMAIN_SALTS: [u32; 4] = [0x1738_5ca9, 0xa839_1f65, 0x3094_11c0, 0xf60c_97e5];

/// Domain draw number `lane` of the particle seeded `point_seed`, for
/// the domain of role `role` (0 creation, 1 target: they draw apart).
pub fn domain_draw(point_seed: u32, role: u32, lane: u32) -> f32 {
    let base = DOMAIN_SALTS[lane as usize % DOMAIN_SALTS.len()];
    let step = lane / DOMAIN_SALTS.len() as u32 + role * 8;
    bias(point_seed, base.wrapping_add(step.wrapping_mul(MULTIPLIER)))
}

/// The salts of the spawn's picks: the life, the speed, the offset
/// along the creation point's normal, the start frame and the inherited
/// velocity (feed 65, S3, read; the feed gives each a pair of
/// constants, the first is taken).
pub const LIFE_SALT: u32 = 0x27ba_82eb;
pub const SPEED_SALT: u32 = 0x83b1_0741;
pub const NORMAL_SALT: u32 = 0x90c6_edf5;
pub const FRAME_SALT: u32 = 0x104b_c68b;
/// The normal speed's pick: its salt is not in the feed. (inferred)
pub const NORMAL_SPEED_SALT: u32 = 0xe963_1dc8;

/// The seed of particle number `index` of the emitter seeded
/// `emitter_seed`: half the emitter's seed plus its count of particles
/// (feed 65, S3 a, read).
pub fn point_seed(emitter_seed: u32, index: u32) -> u32 {
    (emitter_seed >> 1).wrapping_add(index)
}

/// A seed of our own from two numbers (an effect's or emitter's from its
/// placement), well mixed. (inferred: the title's are not traced)
pub fn mixed(a: u32, b: u32) -> u32 {
    let mut x = a ^ b.wrapping_mul(0x9e37_79b9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// `low` to `high` by `share` (0..1).
pub fn lerp(low: f32, high: f32, share: f32) -> f32 {
    low + (high - low) * share
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_lie_in_the_unit_range_repeat_and_spread() {
        let mut sum = 0.0;
        for index in 0..4000 {
            let seed = point_seed(17, index);
            assert_eq!(seed, 8 + index);
            let value = bias(seed, 0x2aba_ae94);
            assert!((0.0..1.0).contains(&value), "{value}");
            assert_eq!(value, bias(seed, 0x2aba_ae94));
            sum += value;
        }
        let mean = sum / 4000.0;
        assert!((mean - 0.5).abs() < 0.03, "mean {mean}");
    }

    #[test]
    fn the_hash_follows_the_feed_step_by_step() {
        // Seed 1, salt 0, by the feed's steps.
        let s = INCREMENT;
        let b = 1u32.wrapping_add(s).wrapping_mul(MULTIPLIER).wrapping_add(INCREMENT);
        let c = b.wrapping_mul(MULTIPLIER).wrapping_add(s);
        let m = ((c >> 16) ^ c).wrapping_mul(MULTIPLIER).wrapping_add((b >> 16) ^ b);
        let mantissa = ((m >> 9) ^ (m >> 25)) & 0x7f_ffff;
        assert!((bias(1, 0) - mantissa as f32 / 8_388_608.0).abs() < 1e-6);
    }

    #[test]
    fn salts_and_seeds_differ_and_invert_turns_the_pick() {
        assert_ne!(bias(5, 1), bias(5, 2));
        assert_ne!(bias(5, 1), bias(6, 1));
        assert!((pick(5, 1, true) - (1.0 - bias(5, 1))).abs() < 1e-7);
        assert_ne!(domain_draw(5, 0, 0), domain_draw(5, 0, 1));
        assert_ne!(domain_draw(5, 0, 0), domain_draw(5, 1, 0));
    }
}
