//! Tests of the effect library's reader on hand-built images, and one on
//! a dump.

use super::*;
use crate::image::SYSTEM_BASE;
use crate::schema::hash_lower;

/// A system segment being laid out: structures placed one after the
/// other, 16-byte aligned, with pointers written as the title writes
/// them.
#[derive(Default)]
struct Builder {
    bytes: Vec<u8>,
}

impl Builder {
    /// Room for `size` zero bytes; where it starts.
    fn alloc(&mut self, size: usize) -> usize {
        let at = self.bytes.len().next_multiple_of(16);
        self.bytes.resize(at + size, 0);
        at
    }

    fn u16(&mut self, at: usize, value: u16) {
        self.bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, at: usize, value: f32) {
        self.u32(at, value.to_bits());
    }

    fn floats(&mut self, at: usize, values: &[f32]) {
        for (k, v) in values.iter().enumerate() {
            self.f32(at + 4 * k, *v);
        }
    }

    fn pointer(&mut self, at: usize, to: usize) {
        self.bytes[at..at + 8].copy_from_slice(&(SYSTEM_BASE + to as u64).to_le_bytes());
    }

    /// An array (pointer, count, capacity) at `at` of `count` elements at
    /// `to`.
    fn array(&mut self, at: usize, to: usize, count: u16) {
        self.pointer(at, to);
        self.u16(at + 8, count);
        self.u16(at + 10, count);
    }

    /// A zero-ended text; where it starts.
    fn text(&mut self, text: &str) -> usize {
        let at = self.alloc(text.len() + 1);
        self.bytes[at..at + text.len()].copy_from_slice(text.as_bytes());
        at
    }

    /// A keyframe property at `at` with entries of (time, value).
    fn keyframes(&mut self, at: usize, hash: u32, entries: &[(f32, [f32; 4])]) {
        self.u32(at + 0x30, hash);
        self.u32(at + 0x34, hash);
        if entries.is_empty() {
            return;
        }
        let list = self.alloc(0x20 * entries.len());
        for (k, (time, value)) in entries.iter().enumerate() {
            let entry = list + 0x20 * k;
            self.f32(entry, *time);
            if k > 0 {
                self.f32(entry + 4, 1.0 / (time - entries[k - 1].0));
            }
            self.floats(entry + 0x10, value);
        }
        self.array(at + 0x10, list, entries.len() as u16);
    }

    /// An evolution list naming `names`, with one evolved property
    /// `hash` of curves (evolution, source, entries); where it starts.
    fn evolution_list(&mut self, names: &[&str], hash: u32, curves: &[(u32, u8, &[(f32, [f32; 4])])]) -> usize {
        let list = self.alloc(evolution::EVOLUTION_LIST_SIZE);
        let evolutions = self.alloc(evolution::EVOLUTION_SIZE * names.len());
        for (k, name) in names.iter().enumerate() {
            let text = self.text(name);
            let at = evolutions + evolution::EVOLUTION_SIZE * k;
            self.pointer(at, text);
            self.u32(at + 8, hash_lower(name));
        }
        self.array(list, evolutions, names.len() as u16);
        let items = self.alloc(evolution::EVOLVED_CURVE_SIZE * curves.len());
        for (k, (index, source, entries)) in curves.iter().enumerate() {
            let at = items + evolution::EVOLVED_CURVE_SIZE * k;
            // The entries are laid out as a keyframe property's, whose
            // array is at +0x10; the curve's is at +0.
            let scratch = self.alloc(0x40);
            self.keyframes(scratch, hash, entries);
            let header: [u8; 16] = self.bytes[scratch + 0x10..scratch + 0x20].try_into().unwrap();
            self.bytes[at..at + 16].copy_from_slice(&header);
            self.u32(at + 0x20, *index);
            self.bytes[at + 0x24] = *source;
        }
        let property = self.alloc(evolution::EVOLVED_PROPERTY_SIZE);
        self.array(property, items, curves.len() as u16);
        self.u32(property + 0x10, hash);
        self.u32(property + 0x14, 1);
        self.array(list + 0x10, property, 1);
        self.u32(list + 0x28, 11);
        self.u32(list + 0x30, 1);
        list
    }

    /// A dictionary of one rule; where it starts.
    fn dictionary(&mut self, hash: u32, rule: usize) -> usize {
        let dictionary = self.alloc(0x40);
        let hashes = self.alloc(4);
        let items = self.alloc(8);
        self.u32(hashes, hash);
        self.pointer(items, rule);
        self.array(dictionary + 0x20, hashes, 1);
        self.array(dictionary + 0x30, items, 1);
        dictionary
    }
}

const STEAM: [f32; 4] = [0.9, 0.9, 0.9, 0.0];

/// A list "test" of one effect "puff" playing emitter "puff_emit" with
/// particle "puff_part": a cylinder heading for a sphere, 3..4 a second
/// for 2..4 seconds; a sprite growing from 1 to 3 with a 32-frame
/// flipbook, a soft steam-lit shader.
fn minimal_list() -> (Vec<u8>, usize) {
    let mut b = Builder::default();
    let root = b.alloc(ROOT_SIZE);
    let list_name = b.text("test");
    b.pointer(root + 0x10, list_name);

    // The emitter rule and its two domains.
    let emitter = b.alloc(rules::EMITTER_RULE_SIZE);
    b.f32(emitter + 0x18, 4.1);
    b.u32(emitter + 0x1c, hash_lower("puff_emit"));
    let emitter_name = b.text("puff_emit");
    b.pointer(emitter + 0x20, emitter_name);
    for (offset, shape, size) in [(0x30, 2u32, [0.2, 0.07, 0.2, 0.0]), (0x38, 1, [0.1, 0.0, 0.0, 0.0])] {
        let domain = b.alloc(rules::DOMAIN_SIZE);
        b.u32(domain + 0x18c, shape);
        b.f32(domain + 0x194, 2.1);
        b.keyframes(domain + 2 * 0x40, 0x1234_5678, &[(0.0, size)]);
        b.pointer(emitter + offset, domain);
    }
    let emitter_keyframes = [properties::SPAWN_RATE_OVER_TIME, properties::SPAWN_RATE_OVER_DIST, properties::PARTICLE_LIFE];
    b.keyframes(emitter + 0x40, emitter_keyframes[0], &[(0.0, [3.0, 4.0, 0.0, 0.0])]);
    b.keyframes(emitter + 0x80, emitter_keyframes[1], &[]);
    b.keyframes(emitter + 0xc0, emitter_keyframes[2], &[(0.0, [2.0, 4.0, 0.0, 0.0])]);

    // The particle rule: a size behaviour, an animate-texture behaviour
    // and a draw behaviour without keyframes.
    let particle = b.alloc(particle::PARTICLE_RULE_SIZE);
    b.u32(particle + 0x170, 15);
    b.u32(particle + 0x174, 40);
    let particle_name = b.text("puff_part");
    b.pointer(particle + 0x178, particle_name);
    let size = b.alloc(0x100);
    b.keyframes(size, properties::SIZE_MIN, &[(0.0, [1.0, 1.0, 0.0, 0.0]), (1.0, [3.0, 3.0, 0.0, 0.0])]);
    let animate = b.alloc(0x60);
    b.keyframes(animate, properties::ANIMATION_RATE, &[(0.0, [1.0, 1.0, 0.0, 0.0])]);
    b.u32(animate + 0x4c, 31);
    let draw = b.alloc(0x60);
    b.f32(draw + 0x30, 1.0);
    b.f32(draw + 0x34, 1.0);
    let behaviours = b.alloc(24);
    for (k, behaviour) in [size, animate, draw].into_iter().enumerate() {
        b.pointer(behaviours + 8 * k, behaviour);
    }
    b.array(particle + 0x188, behaviours, 3);
    b.bytes[particle + 0x2f0..particle + 0x2f8].copy_from_slice(&0x0123_4567_89ab_cdefu64.to_le_bytes());
    let options = b.alloc(16);
    b.u32(options, properties::LIGHTING_MODE);
    b.u32(options + 4, 0xc703_b792);
    b.u32(options + 8, properties::SOFT);
    b.array(particle + 0x370, options, 2);
    b.bytes[particle + 0x410] = 3;

    // The effect rule and its event emitter.
    let effect = b.alloc(rules::EFFECT_RULE_SIZE);
    b.f32(effect + 0x18, 4.2);
    let effect_name = b.text("puff");
    b.pointer(effect + 0x20, effect_name);
    b.u32(effect + 0x50, u32::MAX);
    b.floats(effect + 0x70, &[3.0, 0.25]);
    b.floats(effect + 0x90, &[0.0, 0.0, 0.5, 0.0, 1.0, 75.0, 120.0]);
    b.keyframes(effect + 0xb8 + 2 * 0x40, properties::ZOOM_SCALAR, &[(0.0, [1.0; 4])]);
    let event = b.alloc(rules::EVENT_EMITTER_SIZE);
    b.floats(event + 0x10, &[0.0, 1.0]);
    b.pointer(event + 0x40, emitter_name);
    b.pointer(event + 0x48, particle_name);
    b.pointer(event + 0x50, emitter);
    b.pointer(event + 0x58, particle);
    b.u32(event + 0x78, u32::MAX);
    let evolutions = b.evolution_list(&["speed", "LOD"], properties::SPAWN_RATE_OVER_TIME, &[(0, 0, &[(0.0, [6.0, 8.0, 0.0, 0.0])]), (1, 1, &[])]);
    b.pointer(event + 0x30, evolutions);
    let events = b.alloc(8);
    b.pointer(events, event);
    b.array(effect + 0x38, events, 1);

    let dictionaries = [(effect, "puff"), (emitter, "puff_emit"), (particle, "puff_part")];
    for (k, (rule, name)) in dictionaries.into_iter().enumerate() {
        let dictionary = b.dictionary(hash_lower(name), rule);
        b.pointer(root + 0x28 + 8 * k, dictionary);
    }
    (b.bytes, effect)
}

#[test]
fn a_minimal_list_reads_its_three_rules() {
    let (system, _) = minimal_list();
    let list = read_list(&system, &[]).expect("a list");
    assert_eq!((list.name.as_str(), list.unread), ("test", 0));
    assert_eq!((list.effects.len(), list.emitters.len(), list.particles.len()), (1, 1, 1));

    let effect = list.effect(effect_key("puff")).expect("effect");
    assert_eq!((effect.num_loops, effect.pre_update_time, effect.pre_update_interval), (-1, 3.0, 0.25));
    assert_eq!((effect.cull_sphere_offset, effect.cull_sphere_radius), ([0.0, 0.0, 0.5], 1.0));
    assert_eq!((effect.fade_distance, effect.cull_distance), (75.0, 120.0));
    assert_eq!(effect.keyframes[2].hash, properties::ZOOM_SCALAR);
    assert_eq!(effect.raw.len(), rules::EFFECT_RULE_SIZE);
    let event = &effect.event_emitters[0];
    assert_eq!((event.ratio, event.colour_tint[0]), ([0.0, 1.0], u32::MAX));
    let emitter = list.emitter(event.emitter_rule).expect("emitter rule by hash");
    let particle = list.particle(event.particle_rule).expect("particle rule by hash");

    assert_eq!((emitter.name.as_str(), emitter.stated_name_hash), ("puff_emit", emitter.name_hash));
    let creation = emitter.creation.as_ref().unwrap();
    assert_eq!((creation.shape, creation.version), (DomainShape::Cylinder, 2.1));
    assert_eq!(creation.property(2).unwrap().evaluate(0.0), [0.2, 0.07, 0.2, 0.0]);
    assert_eq!(emitter.target.as_ref().unwrap().shape, DomainShape::Sphere);
    assert_eq!(emitter.property(properties::SPAWN_RATE_OVER_TIME).unwrap().range(0.5), (3.0, 4.0));
    assert!(emitter.property(properties::SPAWN_RATE_OVER_DIST).unwrap().is_empty());
    assert_eq!(emitter.property(properties::PARTICLE_LIFE).unwrap().range(0.0), (2.0, 4.0));

    assert_eq!((particle.tex_frame_id, particle.draw, particle.sort_mode), ([15, 40], DrawKind::Sprite, 3));
    let kinds: Vec<BehaviourKind> = particle.behaviours.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BehaviourKind::Size, BehaviourKind::AnimateTexture, BehaviourKind::NoKeyframes]);
    let size = particle.behaviour(BehaviourKind::Size).unwrap().property(properties::SIZE_MIN).unwrap();
    assert_eq!(size.range(0.5), (2.0, 2.0));
    assert_eq!(particle.frame_count(), Some(32));
    assert_eq!(particle.textures[0], 0x0123_4567_89ab_cdef);
    let lighting = particle.option(properties::LIGHTING_MODE).unwrap();
    assert_eq!((lighting.option_name(), lighting.value_name()), (Some("lightingmode"), Some("<steam>")));
    assert!(particle.option(properties::SOFT).is_some() && particle.option(properties::REFRACT).is_none());
}

#[test]
fn an_event_emitters_evolutions_name_their_curves() {
    let (system, _) = minimal_list();
    let list = read_list(&system, &[]).expect("a list");
    let effect = list.effect(effect_key("puff")).expect("effect");
    assert!(effect.evolutions.is_none() && !effect.has_evolutions);
    let evolutions = effect.event_emitters[0].evolutions.as_ref().expect("the event's list");
    assert_eq!(evolutions.evolutions.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["speed", "LOD"]);
    assert_eq!((evolutions.name_hash(1), evolutions.map_sizes), (Some(hash_lower("lod")), [11, 1]));
    let spawn = evolutions.property(properties::SPAWN_RATE_OVER_TIME).expect("evolved spawn rate");
    assert_eq!((spawn.blend_mode, spawn.curves.len()), (1, 2));
    let speed = &spawn.curves[0];
    assert_eq!((speed.evolution, speed.source, speed.curve.hash), (0, EvolutionSource::Game, properties::SPAWN_RATE_OVER_TIME));
    assert_eq!(speed.curve.range(0.0), (6.0, 8.0));
    assert_eq!((spawn.curves[1].source, spawn.curves[1].curve.is_empty()), (EvolutionSource::LevelOfDetail, true));
    assert!(evolutions.moves_anything());
    assert_eq!(speed.raw.len(), evolution::EVOLVED_CURVE_SIZE);
}

#[test]
fn an_image_without_a_lists_form_is_not_one() {
    assert!(read_list(&[0u8; 0x100], &[]).is_none());
    // A list whose effect rule states another version is not one.
    let (mut system, effect) = minimal_list();
    system[effect + 0x18..effect + 0x1c].copy_from_slice(&5.0f32.to_le_bytes());
    assert!(read_list(&system, &[]).is_none());
}

fn property(entries: &[(f32, f32, [f32; 4])]) -> KeyframeProperty {
    KeyframeProperty { hash: 1, entries: entries.iter().map(|&(time, inverse_step, value)| Keyframe { time, inverse_step, raw: [0; 2], value }).collect() }
}

#[test]
fn a_curve_blends_linearly_between_its_entries_and_holds_outside() {
    // Steam's alpha: 0, 0.353 at 0.223, 0.342 at 0.765, 0 at the end.
    let alpha = property(&[
        (0.0, 0.0, STEAM),
        (0.25, 4.0, [0.9, 0.9, 0.9, 0.4]),
        (0.75, 2.0, [0.9, 0.9, 0.9, 0.2]),
        (1.0, 4.0, STEAM),
    ]);
    assert_eq!(alpha.evaluate(0.0)[3], 0.0);
    assert!((alpha.evaluate(0.125)[3] - 0.2).abs() < 1e-6);
    assert!((alpha.evaluate(0.5)[3] - 0.3).abs() < 1e-6);
    assert!((alpha.evaluate(0.875)[3] - 0.1).abs() < 1e-6);
    assert_eq!(alpha.evaluate(-1.0), STEAM);
    assert_eq!(alpha.evaluate(2.0), STEAM);
    assert_eq!(alpha.evaluate(0.3)[0], 0.9);
}

#[test]
fn a_curve_of_one_entry_is_a_constant_and_one_of_none_is_zero() {
    let constant = property(&[(0.0, 0.0, [2.0, 4.0, 0.0, 0.0])]);
    assert_eq!(constant.range(0.7), (2.0, 4.0));
    assert_eq!(property(&[]).evaluate(0.5), [0.0; 4]);
    // Without the stored reciprocal the step comes from the times.
    let unstored = property(&[(0.0, 0.0, [0.0; 4]), (0.5, 0.0, [1.0; 4])]);
    assert_eq!(unstored.evaluate(0.25), [0.5; 4]);
}

#[test]
fn keyframe_texture_rows_are_sampled_at_the_age() {
    // Row 1 ramps from 0 to 15 over its samples (half floats of k).
    let mut halves = vec![[0u16; 4]; keyframe::TEXTURE_ROWS * keyframe::TEXTURE_ROW_PITCH];
    let half = |k: u16| if k == 0 { 0 } else { ((15 + k.ilog2() as u16) << 10) | ((k << (10 - k.ilog2())) & 0x3ff) };
    for k in 0..16u16 {
        halves[keyframe::TEXTURE_ROW_PITCH + usize::from(k)] = [half(k); 4];
    }
    let texture = KeyframeTexture { halves };
    assert_eq!(texture.texel(1, 15), Some([15.0; 4]));
    assert!((texture.sample(1, 1.0 / 3.0).unwrap()[0] - 5.0).abs() < 1e-4);
    assert_eq!(texture.sample(1, 0.5).unwrap()[0], 7.5);
    assert_eq!(texture.sample(0, 0.5), Some([0.0; 4]));
    assert_eq!(texture.sample(4, 0.5), None);
    assert_eq!(texture.texel(0, 16), None);
}

#[test]
fn effects_are_asked_for_by_name_or_hash() {
    assert_eq!(effect_key("Puff"), hash_lower("puff"));
    assert_eq!(effect_key("0x89dce430"), 0x89dc_e430);
    assert_eq!(effect_key("89dce430"), 0x89dc_e430);
    assert_eq!(effect_key("cafe"), hash_lower("cafe"));
}

#[test]
fn known_property_hashes_are_the_engines_names_hashed() {
    // Hashes the evaluator read from the files for these names.
    assert_eq!(properties::SPAWN_RATE_OVER_TIME, 0x61c5_0318);
    assert_eq!(properties::SIZE_MIN, 0x1f64_1348);
    assert_eq!(properties::LIGHTING_MODE, 0x73a7_7b34);
    assert_eq!(properties::property(0x2abaae94).map(|p| p.behaviour), Some(Some(BehaviourKind::Velocity)));
    let mut hashes: Vec<u32> = properties::PROPERTIES.iter().map(|p| p.hash).collect();
    hashes.sort_unstable();
    hashes.dedup();
    assert_eq!(hashes.len(), properties::PROPERTIES.len());
}

/// The dump's library (`VG_DUMP`, its `data.rpf` scanned into the
/// default cache): the totals the evaluator measured, and the steam
/// vent's effect as its worked example gives it.
#[test]
#[ignore]
fn the_dumps_library_reads() {
    let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
    let archive = dump.join("data.rpf");
    let index = scan::load(&scan::default_cache().unwrap(), &archive).unwrap().expect("data.rpf scanned");
    let mapped = crate::map::Mapped::open(&archive).unwrap();
    let library = read_archive(mapped.bytes(), &index.items);
    assert_eq!(library.lists.len(), 147);
    assert_eq!(library.totals(), [2821, 8900, 8229]);
    assert!(library.lists.iter().all(|f| f.list.unread == 0));

    let (list, steam) = library.effect(effect_key("ent_amb_steam_vent_round")).expect("steam vent");
    assert_eq!(list.name, "ent_core_amb");
    assert_eq!((steam.num_loops, steam.pre_update_time, steam.fade_distance, steam.cull_distance), (-1, 3.0, 75.0, 120.0));
    assert_eq!((steam.cull_sphere_offset[2], steam.cull_sphere_radius), (0.5, 1.0));
    assert_eq!(steam.event_emitters.len(), 2);
    let event = &steam.event_emitters[0];
    let emitter = list.emitter(event.emitter_rule).unwrap();
    assert_eq!(emitter.creation.as_ref().unwrap().shape, DomainShape::Cylinder);
    assert_eq!(emitter.target.as_ref().unwrap().shape, DomainShape::Sphere);
    let (low, high) = emitter.property(properties::SPAWN_RATE_OVER_TIME).unwrap().range(0.0);
    assert!((low - 3.341).abs() < 1e-3 && (high - 4.395).abs() < 1e-3);
    assert_eq!(emitter.property(properties::PARTICLE_LIFE).unwrap().range(0.0), (2.0, 4.0));

    let particle = list.particle(event.particle_rule).unwrap();
    assert_eq!((particle.name.as_str(), particle.tex_frame_id, particle.draw), ("ent_amb_steam_vent_steam", [15, 40], DrawKind::Sprite));
    assert_eq!(particle.option(properties::LIGHTING_MODE).map(|o| o.value), Some(0xc703_b792));
    assert!(particle.option(properties::SOFT).is_some());
    assert_eq!(particle.textures.iter().filter(|&&id| id != 0).count(), 4);
    let size = particle.behaviour(BehaviourKind::Size).unwrap();
    let grown = size.property(properties::SIZE_MAX).unwrap().evaluate(1.0);
    assert!((grown[0] - 4.2).abs() < 1e-3);
    let accel = particle.behaviour(BehaviourKind::Acceleration).unwrap().property(properties::ACCELERATION_MAX).unwrap();
    assert!((accel.evaluate(0.0)[2] - 0.5).abs() < 1e-3);
    let alpha = particle.behaviour(BehaviourKind::Colour).unwrap().property(properties::COLOUR_RGBA).unwrap();
    assert_eq!(alpha.entries.len(), 4);
    assert!((alpha.evaluate(0.223)[3] - 0.353).abs() < 2e-3 && alpha.evaluate(1.0)[3] == 0.0);
    let haze = list.particle(steam.event_emitters[1].particle_rule).unwrap();
    assert!(haze.option(properties::REFRACT).is_some());

    // Evolutions: most event emitters carry a list, every curve names an
    // evolution of it.
    let events: Vec<&EventEmitter> = library.lists.iter().flat_map(|f| &f.list.effects).flat_map(|e| &e.event_emitters).collect();
    let listed = events.iter().filter(|e| e.evolutions.is_some()).count();
    assert!(listed * 10 > events.len() * 9, "{listed} of {} event emitters have evolutions", events.len());
    let within = |l: &EvolutionList| l.properties.iter().flat_map(|p| &p.curves).all(|c| c.evolution < l.evolutions.len());
    assert!(events.iter().filter_map(|e| e.evolutions.as_ref()).all(within));
}
