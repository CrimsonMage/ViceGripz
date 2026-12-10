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
        draw_low: 0,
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
