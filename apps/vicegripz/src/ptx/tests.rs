//! The simulation on made-up rules: emission over time, life and death,
//! curve-driven size, movement toward the target, and that the random
//! picks repeat.

use std::sync::Arc;

use vg_content::effects::{
    Behaviour, BehaviourKind, Domain, DomainShape, DrawKind, EffectRule, EmitterRule, EventEmitter, FxList, Keyframe, KeyframeProperty, ParticleRule, properties,
};

use super::rules;
use super::{DrawList, EffectInstance, EffectRules, Environment, System, Transform};

fn entry(time: f32, value: [f32; 4]) -> Keyframe {
    Keyframe { time, inverse_step: 0.0, raw: [0; 2], value }
}

fn curve(hash: u32, entries: &[(f32, [f32; 4])]) -> KeyframeProperty {
    KeyframeProperty { hash, entries: entries.iter().map(|&(t, v)| entry(t, v)).collect() }
}

fn constant(hash: u32, value: [f32; 4]) -> KeyframeProperty {
    curve(hash, &[(0.0, value)])
}

fn behaviour(kind: BehaviourKind, keyframes: Vec<KeyframeProperty>) -> Behaviour {
    let inverted = vec![false; keyframes.len()];
    Behaviour { kind, keyframes, inverted, tail: vec![0; 0x60] }
}

/// A velocity behaviour that only moves (no turns, no top speed).
fn velocity() -> Behaviour {
    let mut b = behaviour(BehaviourKind::Velocity, vec![KeyframeProperty { hash: 0x2aba_ae94, entries: Vec::new() }]);
    b.tail[0x1c..0x20].copy_from_slice(&(-1.0f32).to_le_bytes());
    b
}

/// A box domain of nothing at the origin.
fn point_domain() -> Domain {
    Domain { shape: DomainShape::Box, shape_value: 0, version: 2.1, keyframes: Vec::new(), raw: Vec::new() }
}

/// A list of one effect: an emitter spawning `rate` a second, each
/// particle living `life` seconds and growing from 1 m to 3 m.
fn list(rate: f32, life: f32, num_loops: i32, pre_update: f32) -> FxList {
    let emitter = EmitterRule {
        name_hash: 2,
        stated_name_hash: 2,
        name: "e".into(),
        version: 4.1,
        creation: Some(point_domain()),
        target: Some(Domain { keyframes: vec![constant(0, [0.0, 0.0, 1.0, 0.0])], ..point_domain() }),
        keyframes: vec![
            constant(properties::SPAWN_RATE_OVER_TIME, [rate, rate, 0.0, 0.0]),
            constant(properties::PARTICLE_LIFE, [life, life, 0.0, 0.0]),
            constant(properties::SPEED_SCALAR, [1.0, 1.0, 0.0, 0.0]),
        ],
        raw: Vec::new(),
    };
    let size = |hash| curve(hash, &[(0.0, [1.0, 1.0, 0.0, 0.0]), (1.0, [3.0, 3.0, 0.0, 0.0])]);
    let particle = ParticleRule {
        name_hash: 3,
        name: "p".into(),
        tex_frame_id: [0, 0],
        behaviours: vec![velocity(), behaviour(BehaviourKind::Size, vec![size(properties::SIZE_MIN), size(properties::SIZE_MAX)])],
        textures: [0; 11],
        shader_options: Vec::new(),
        sort_mode: 0,
        draw: DrawKind::Sprite,
        keyframe_texture: None,
        raw: Vec::new(),
    };
    let event = EventEmitter {
        ratio: [0.0, 1.0],
        emitter_rule_name: "e".into(),
        emitter_rule: 2,
        particle_rule_name: "p".into(),
        particle_rule: 3,
        playback_rate: [1.0, 1.0],
        zoom: [1.0, 1.0],
        colour_tint: [u32::MAX; 2],
        evolutions: None,
        raw: Vec::new(),
    };
    let effect = EffectRule {
        name_hash: 1,
        name: "fx".into(),
        version: 4.2,
        num_loops,
        flags: 0,
        pre_update_time: pre_update,
        pre_update_interval: 0.25,
        duration: [1.0, 1.0],
        playback_rate: [1.0, 1.0],
        culling_modes: [0; 2],
        cull_sphere_offset: [0.0; 3],
        cull_sphere_radius: 1.0,
        fade_distance: 0.0,
        cull_distance: 0.0,
        lod_evolution: [0.0; 2],
        has_evolutions: false,
        evolutions: None,
        keyframes: Vec::new(),
        event_emitters: vec![event],
        raw: Vec::new(),
    };
    FxList { name: "list".into(), effects: vec![effect], emitters: vec![emitter], particles: vec![particle], unread: 0, root: Vec::new() }
}

fn instance(list: &FxList, seed: u32) -> EffectInstance {
    let rules = Arc::new(EffectRules::resolve(list, &list.effects[0]));
    EffectInstance::new(rules, Transform::at([10.0, 20.0, 30.0]), seed)
}

fn run(effect: &mut EffectInstance, seconds: f32) {
    let steps = (seconds * 60.0).round() as usize;
    for _ in 0..steps {
        effect.update(1.0 / 60.0, &Environment::default());
    }
}

#[test]
fn an_emitter_spawns_at_its_rate() {
    let list = list(10.0, 100.0, -1, 0.0);
    let mut effect = instance(&list, 7);
    run(&mut effect, 2.0);
    let count = effect.particle_count();
    assert!((19..=21).contains(&count), "{count}");
}

#[test]
fn particles_die_at_the_end_of_their_life_and_a_finished_effect_goes() {
    let list = list(10.0, 0.5, 1, 0.0);
    let mut effect = instance(&list, 7);
    run(&mut effect, 0.9);
    let count = effect.particle_count();
    assert!((4..=6).contains(&count), "steady at rate times life: {count}");
    run(&mut effect, 1.0);
    assert_eq!(effect.particle_count(), 0);
    assert!(!effect.alive());
    let mut system = System::default();
    system.place(effect);
    system.update(0.1, &Environment::default());
    assert_eq!(system.counts(), (0, 0));
}

#[test]
fn the_size_follows_its_curve_over_the_life() {
    let list = list(1.0, 2.0, -1, 0.0);
    let mut effect = instance(&list, 3);
    // The first particle is spawned in the first second; then a second
    // later it is half way through its life or near.
    run(&mut effect, 1.5);
    let mut out = DrawList::default();
    effect.points(&Environment::default(), &mut out);
    let point = out.points.first().expect("a particle");
    let width = point.extents[0] + point.extents[1];
    let expected = 1.0 + 2.0 * point.life;
    assert!((width - expected).abs() < 1e-3, "width {width} at life {}", point.life);
    // It heads for the target, up, at 1 m/s from the effect's origin.
    assert!(point.position[2] > 30.0 && (point.position[0] - 10.0).abs() < 1e-4);
}

#[test]
fn the_same_seed_plays_the_same_and_another_differs() {
    let mut list = list(20.0, 3.0, -1, 1.0);
    // Lives of their own: what the seed changes.
    list.emitters[0].keyframes[1] = constant(properties::PARTICLE_LIFE, [2.0, 3.0, 0.0, 0.0]);
    let points = |seed| {
        let mut effect = instance(&list, seed);
        run(&mut effect, 1.0);
        let mut out = DrawList::default();
        effect.points(&Environment::default(), &mut out);
        out.points
    };
    assert_eq!(points(11), points(11));
    assert_ne!(points(11), points(12));
}

#[test]
fn an_effect_run_ahead_has_particles_at_its_start() {
    let list = list(4.0, 4.0, -1, 3.0);
    let effect = instance(&list, 1);
    assert!(effect.particle_count() >= 10, "{}", effect.particle_count());
}

#[test]
fn fades_and_tints_follow_their_rules() {
    assert_eq!(rules::distance_fade(10.0, 75.0, 120.0), 1.0);
    assert_eq!(rules::distance_fade(130.0, 75.0, 120.0), 0.0);
    assert!((rules::distance_fade(97.5, 75.0, 120.0) - 0.5).abs() < 1e-5);
    assert_eq!(rules::tint_of(0xff00_80ff), [1.0, 0.0, 128.0 / 255.0, 1.0]);
}

/// The list with its event's spawn rate evolved by `throttle` to 4 times
/// the rate.
fn throttled(rate: f32) -> FxList {
    use vg_content::effects::{Evolution, EvolutionList, EvolutionSource, EvolvedCurve, EvolvedProperty};
    let mut list = list(rate, 100.0, -1, 0.0);
    let curve = EvolvedCurve { evolution: 0, source: EvolutionSource::Game, flags: [0; 2], curve: constant(properties::SPAWN_RATE_OVER_TIME, [4.0 * rate, 4.0 * rate, 0.0, 0.0]), raw: Vec::new() };
    let throttle = Evolution { name: "throttle".into(), name_hash: vg_content::schema::hash_lower("throttle"), raw: Vec::new() };
    let property = EvolvedProperty { hash: properties::SPAWN_RATE_OVER_TIME, blend_mode: 1, curves: vec![curve] };
    list.effects[0].event_emitters[0].evolutions = Some(EvolutionList { evolutions: vec![throttle], properties: vec![property], map_sizes: [11, 1], raw: Vec::new() });
    list
}

#[test]
fn an_evolution_moves_the_spawn_rate_and_a_stopped_effect_ends() {
    let list = throttled(10.0);
    let throttle = vg_content::schema::hash_lower("throttle");
    let mut idle = instance(&list, 7);
    run(&mut idle, 1.0);
    let mut full = instance(&list, 7);
    full.set_evolution(throttle, 1.0);
    assert_eq!(full.evolution(throttle), 1.0);
    run(&mut full, 1.0);
    let (slow, fast) = (idle.particle_count(), full.particle_count());
    assert!((9..=11).contains(&slow) && (38..=42).contains(&fast), "{slow} {fast}");
    // Stopped, it spawns no more and is done once its particles are.
    full.stop();
    run(&mut full, 1.0);
    assert_eq!(full.particle_count(), fast);
    assert!(full.alive());
}

/// A list of one looping effect spawning `rate` a second, particles
/// living a second (`exhaust.rs`'s tests).
pub(super) fn looping_list(rate: f32) -> FxList {
    list(rate, 1.0, -1, 0.0)
}

/// The list with its emitter one-shot (its rule's byte +0x2f0 at 1).
fn one_shot(count: f32, num_loops: i32) -> FxList {
    let mut list = list(count, 0.1, num_loops, 0.0);
    let mut raw = vec![0u8; vg_content::effects::rules::EMITTER_RULE_SIZE];
    raw[0x2f0] = 1;
    list.emitters[0].raw = raw;
    list
}

#[test]
fn a_one_shot_emitter_spawns_its_count_at_once_each_loop() {
    // Read as a rate, 3 a second over a 1 s effect of 0.1 s lives leaves
    // at most one particle alive; as a burst all three live together.
    let list = one_shot(3.0, -1);
    let mut effect = instance(&list, 7);
    run(&mut effect, 1.0 / 60.0);
    assert_eq!(effect.particle_count(), 3);
    run(&mut effect, 0.5);
    assert_eq!(effect.particle_count(), 0, "no more within the loop");
    // The next loop fires it again.
    run(&mut effect, 0.5 + 1.0 / 60.0);
    assert_eq!(effect.particle_count(), 3);
    // A rule played once fires once.
    let once = one_shot(2.0, 0);
    let mut effect = instance(&once, 7);
    run(&mut effect, 1.0 / 60.0);
    assert_eq!(effect.particle_count(), 2);
    run(&mut effect, 2.0);
    assert!(!effect.alive());
}

#[test]
fn a_particle_no_size_behaviour_sizes_reaches_a_metre_each_side() {
    let mut list = list(10.0, 1.0, -1, 0.0);
    list.particles[0].behaviours.truncate(1);
    let mut effect = instance(&list, 2);
    run(&mut effect, 0.5);
    let mut out = DrawList::default();
    effect.points(&Environment::default(), &mut out);
    assert!(!out.points.is_empty());
    assert!(out.points.iter().all(|p| p.extents == rules::UNSIZED_EXTENTS));
}

#[test]
fn a_rule_blends_by_its_lighting_and_refraction_never_by_its_sort_byte() {
    use super::BlendMode;
    use vg_content::effects::ShaderOption;
    const EMISSIVE: u32 = 0xc16b_33cc;
    let rule = |options: &[(u32, u32)], sort_mode: u8| ParticleRule {
        name_hash: 1,
        name: "p".into(),
        tex_frame_id: [0, 0],
        behaviours: Vec::new(),
        textures: [0; 11],
        shader_options: options.iter().map(|&(option, value)| ShaderOption { option, value }).collect(),
        sort_mode,
        draw: DrawKind::Sprite,
        keyframe_texture: None,
        raw: Vec::new(),
    };
    for sort_mode in 0..=4 {
        assert_eq!(rules::blend_mode(&rule(&[(properties::LIGHTING_MODE, EMISSIVE)], sort_mode)), BlendMode::Additive);
        assert_eq!(rules::blend_mode(&rule(&[], sort_mode)), BlendMode::Alpha);
        assert_eq!(rules::blend_mode(&rule(&[(properties::LIGHTING_MODE, EMISSIVE), (properties::REFRACT, 0)], sort_mode)), BlendMode::Refract);
    }
}

#[test]
fn a_rule_sort_byte_gives_the_title_keys_and_unknown_bytes_leave_points_unsorted() {
    use super::point::SortMode;
    let keys: Vec<f32> = (0..6).map(|byte| SortMode::of(byte).key(2.0, 3.0, 0.25)).collect();
    assert_eq!(keys, [2.0, -2.0, 3.0, -3.0, 0.25, 0.0]);
    assert_eq!(SortMode::of(200), SortMode::Unsorted);
}
