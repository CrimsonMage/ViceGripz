//! The face network's chain on made-up data, and on a real dump the
//! plausibility check of the evaluator's feed (`#[ignore]`d).

use std::collections::HashMap;

use super::formula::synthetic::{Write, graphics as formula_graphics};
use super::graph::kind;
use super::graph::synthetic::{arena, constants, output, put_halves, put_words, record, system};
use super::links::synthetic::record as link;
use super::scheme::{Entry, PARAMETER_KIND};
use super::*;

const LEFT: u32 = 0x1111_0001;
const RIGHT: u32 = 0x1111_0002;
const TRACK: u32 = 0x4444_0000;

/// A scheme of two controls (slots 0, 1) and one parameter (slot 4).
fn two_controls() -> Scheme {
    Scheme {
        hash: 0x5555_0001,
        entries: vec![
            Entry {
                name: LEFT,
                kind: TRACK,
            },
            Entry {
                name: RIGHT,
                kind: TRACK,
            },
        ],
        slots: vec![0, 1],
        components: vec![1, 1],
        outputs: vec![Entry {
            name: 0x6666_0001,
            kind: PARAMETER_KIND,
        }],
        output_slots: vec![4],
        output_types: vec![5],
    }
}

/// Five inputs; four features: s0, s1, max(-s0, 0), s0 · s1.
fn features_formula() -> Formula {
    let sections = vec![vec![
        // Constants from 8 (0.0); temporaries from 12.
        Some(Write {
            opcode: 8,
            destination: 12,
            lanes: vec![[0, 0]],
        }),
        Some(Write {
            opcode: 10,
            destination: 16,
            lanes: vec![[12, 8]],
        }),
        Some(Write {
            opcode: 5,
            destination: 20,
            lanes: vec![[0, 1]],
        }),
        Some(Write {
            opcode: 2,
            destination: 0xffff,
            lanes: vec![[0, 0], [1, 1], [2, 16], [3, 20]],
        }),
    ]];
    Formula::read(&formula_graphics(5, &[0.0], &sections)).unwrap()
}

/// A graph of four features to three points (nine outputs): the clamp,
/// a gather that keeps the order, one product into the accumulator, the
/// final gather that keeps the order. Point p's translation along axis
/// a is (p + 1) · feature a (a < 3) + feature 3 on x.
fn three_points() -> (Graph, Vec<u8>) {
    let mut weights = Vec::new();
    put_words(&mut weights, 0, &[0, 1, 2, 3]);
    put_words(&mut weights, 16, &(0..9).collect::<Vec<u32>>());
    let mut w = vec![0.0f32; 4 * 9];
    for p in 0..3 {
        for a in 0..3 {
            w[a * 9 + 3 * p + a] = (p + 1) as f32;
        }
        w[3 * 9 + 3 * p] = 1.0;
    }
    put_halves(&mut weights, 64, &w);
    let records = vec![
        record(
            0,
            kind::CLAMP,
            &[
                (1, arena(4)),
                (2, 0f32.to_bits()),
                (3, 8),
                (5, 1f32.to_bits()),
            ],
        ),
        record(
            1,
            kind::GATHER,
            &[(1, arena(5)), (2, arena(4)), (3, constants(0)), (6, 4)],
        ),
        record(
            2,
            kind::MATMUL,
            &[
                (1, arena(0)),
                (2, arena(5)),
                (3, constants(4)),
                (4, 1),
                (5, 4),
                (6, 9),
            ],
        ),
        [
            record(
                3,
                kind::GATHER,
                &[(1, output(0)), (2, arena(0)), (3, constants(1)), (6, 9)],
            ),
            vec![0],
        ]
        .concat(),
    ];
    (
        Graph::read(&system(&records, 6 * 16, 4, 9)).unwrap(),
        weights,
    )
}

#[test]
fn controls_move_vertices_through_the_whole_chain() {
    let (graph, weights) = three_points();
    // Vertices 0 and 2 on point 2, vertex 1 on none, vertex 3 on point 0.
    let links = links::read(
        &[
            link(3, 1, 1, [0; 3]),
            link(links::NONE, 2, 2, [0; 3]),
            link(3, 1, 3, [0; 3]),
            link(1, 3, 4, [0; 3]),
        ]
        .concat(),
    )
    .unwrap();
    let network = Network::new(
        graph,
        &weights,
        features_formula(),
        two_controls(),
        links::points(&links),
    )
    .expect("fits");
    assert_eq!(network.points(), &[0, 2]);
    let controls = Controls::from([(LEFT, [0.5, 0.0, 0.0, 0.0]), (RIGHT, [2.0, 0.0, 0.0, 0.0])]);
    let slots = network.slots(&controls, &HashMap::new());
    assert_eq!(slots, vec![0.5, 2.0, 0.0, 0.0, 0.0]);
    let features = network.features(&slots);
    assert_eq!(features, vec![0.5, 2.0, 0.0, 1.0]);
    // Clamped: (0.5, 1, 0, 1). Point 0: (0.5 + 1, 1, 0); point 2: 3 × that, + 1 on x.
    let moves = network.point_moves(&controls);
    assert_eq!(moves, vec![[1.5, 1.0, 0.0], [2.5, 3.0, 0.0]]);
    let vertices = links::vertex_moves(&links, network.points(), &moves);
    assert_eq!(
        vertices,
        vec![[2.5, 3.0, 0.0], [0.0; 3], [2.5, 3.0, 0.0], [1.5, 1.0, 0.0]]
    );
    // A negative control: the clamp keeps only its other half.
    let moves = network.point_moves(&Controls::from([(LEFT, [-0.25, 0.0, 0.0, 0.0])]));
    assert_eq!(moves, vec![[0.0, 0.0, 0.25], [0.0, 0.0, 0.75]]);
    assert!(
        network
            .point_moves(&Controls::new())
            .iter()
            .all(|m| *m == [0.0; 3]),
        "no bias"
    );
    assert!(network.summary().contains("2 points moved"));
}

#[test]
fn a_network_that_does_not_fit_is_refused() {
    let (graph, weights) = three_points();
    // A point past the graph's three.
    assert!(
        Network::new(
            graph.clone(),
            &weights,
            features_formula(),
            two_controls(),
            vec![3]
        )
        .is_err()
    );
    // A formula of another width.
    let narrow = Formula::read(&formula_graphics(
        5,
        &[],
        &[vec![Some(Write {
            opcode: 2,
            destination: 0,
            lanes: vec![[0, 0]],
        })]],
    ))
    .unwrap();
    assert!(Network::new(graph, &weights, narrow, two_controls(), vec![0]).is_err());
}

#[test]
fn normals_turn_with_their_faces() {
    // A square in z = 0; its corner 3 lifted.
    let rest = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ];
    let triangles = vec![[0, 1, 2], [1, 3, 2]];
    let rest_faces = welded_face_normals(&rest, &triangles, &[]);
    let stored = vec![[0.0, 0.0, 1.0]; 4];
    assert_eq!(
        moved_normals(&stored, &rest_faces, &rest, &triangles, &[]),
        stored,
        "unmoved: as stored"
    );
    let mut moved = rest.clone();
    moved[3][2] = 0.5;
    let normals = moved_normals(&stored, &rest_faces, &moved, &triangles, &[]);
    assert_eq!(
        normals[0],
        [0.0, 0.0, 1.0],
        "corner 0's one face did not move"
    );
    assert!(
        normals[3][0] < -0.1 && normals[3][2] > 0.5,
        "{:?}",
        normals[3]
    );
}

#[test]
fn the_copies_of_a_welded_point_turn_alike() {
    // Two squares side by side whose shared edge is split into copies
    // (2 and 4, 3 and 5), welded to one position each; corner 6 lifted.
    let rest = vec![
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
    ];
    let triangles = vec![[0, 2, 1], [2, 3, 1], [4, 6, 5], [6, 7, 5]];
    let welded = [0u16, 1, 2, 3, 2, 3, 4, 5];
    let links: Vec<Link> = welded
        .iter()
        .map(|&w| Link {
            raw: link(links::NONE, w + 1, 1, [0; 3]),
        })
        .collect();
    let rest_faces = welded_face_normals(&rest, &triangles, &links);
    let mut moved = rest.clone();
    moved[6][2] = 0.5;
    let stored = vec![[0.0, 0.0, 1.0]; 8];
    let normals = moved_normals(&stored, &rest_faces, &moved, &triangles, &links);
    assert_eq!(normals[2], normals[4], "the copies of a welded point");
    assert!(normals[2][2] < 0.9999, "turned by the lifted square");
    let apart = moved_normals(&stored, &rest_faces, &moved, &triangles, &[]);
    assert_ne!(apart[2], apart[4], "unwelded, the copies part");
}

/// On a real dump (`VG_DUMP`; `packs.rpf` and `audio.rpf` scanned into
/// the default cache; the face members listed once through
/// `VG_RPF9_WORKSPACE`): the female story player's head
/// (`VG_FACE_HEAD` to pick another) speaking the feed's line
/// (`VG_FACE_LINE`), the parameters 0, as the evaluator measured it:
/// the largest move per frame has a median of 7.4 mm and a maximum of
/// 9.8 mm, at the mouth; about half of the hundred most moved vertices
/// are of the lips and mouth; the two controls of a left and right pair
/// move mirrored places within 4 mm.
#[test]
#[ignore]
fn a_story_players_head_moves_by_its_network_as_measured() {
    dump::plausibility();
}

mod dump {
    use super::*;
    use crate::scan;

    const HEAD: &str = "player_story000_00_head_fr1_lat_000_m";
    const LINE: &str = "drunk_rude_interaction_negative_01";
    /// The sound's length of the voice the feed measured the line in.
    const LINE_SECONDS: f64 = 1.412;
    /// The control slots of left and right pairs (the feed's G-4): lips
    /// (0/1, 49/50, 51/52), lids (12/13), nose sides (63/64).
    const PAIRS: [(usize, usize); 5] = [(0, 1), (12, 13), (49, 50), (51, 52), (63, 64)];

    struct Head {
        rest: Vec<[f32; 3]>,
        links: Vec<Link>,
        network: Network,
        weights: Vec<u8>,
    }

    fn head(dump: &std::path::Path, name: &str) -> Head {
        let cache = scan::default_cache().unwrap();
        let path = dump.join("packs.rpf");
        let index = scan::load(&cache, &path)
            .unwrap()
            .expect("packs.rpf scanned");
        let file = crate::map::Mapped::open(&path).unwrap();
        let members = members::face_members(&cache, &path, &index.items);
        assert!(
            !members.list.is_empty(),
            "no face members: set VG_RPF9_WORKSPACE once"
        );
        let hash = crate::schema::hash_lower(name);
        let dd = members
            .item_beside(hash, members::GRAPH, members::DRAWABLES)
            .expect("the head's drawables");
        let image = crate::image::load(file.bytes(), &index.items, dd as usize).unwrap();
        let model = crate::model::read(&image.system).expect("a dictionary");
        let drawable = &model
            .drawables
            .iter()
            .find(|(h, _)| *h == hash)
            .expect("the head in its dictionary")
            .1;
        let (geometry, links) = drawable.levels[0]
            .iter()
            .find_map(|g| Some((g, links::of_geometry(&image, g)?)))
            .expect("a geometry with links");
        let rest = crate::model::mesh(&image, geometry).unwrap().points;
        let started = std::time::Instant::now();
        let network =
            load(file.bytes(), &index.items, &members, hash, &links).expect("the network loads");
        println!(
            "{name}: {} vertices, {}; loaded and folded in {:.2} s",
            rest.len(),
            network.summary(),
            started.elapsed().as_secs_f64()
        );
        let weights = crate::image::load(
            file.bytes(),
            &index.items,
            members.item(hash, members::CONSTANTS).unwrap() as usize,
        )
        .unwrap()
        .graphics;
        Head {
            rest,
            links,
            network,
            weights,
        }
    }

    /// The face clip of the line `name` whose sound lasts nearest
    /// `seconds` (a line is spoken by many voices, each in its own bank).
    fn line(dump: &std::path::Path, name: &str, seconds: f64) -> crate::speech::FaceClip {
        let cache = scan::default_cache().unwrap();
        let path = dump.join("audio.rpf");
        let index = scan::load(&cache, &path)
            .unwrap()
            .expect("audio.rpf scanned");
        let file = crate::map::Mapped::open(&path).unwrap();
        let id = crate::speech::stream_id(name);
        let mut best: Option<(f64, crate::speech::FaceClip)> = None;
        for (item, _) in crate::speech::dialogue_banks(file.bytes(), &index.items) {
            let entry = index.items[item as usize];
            let bank = file.range(entry.offset, entry.size).unwrap();
            for stream in crate::audio::streams(bank)
                .unwrap_or_default()
                .iter()
                .filter(|s| s.id == id)
            {
                let (Some(clip), Some(length)) =
                    (crate::speech::face_clip(bank, stream), stream.seconds())
                else {
                    continue;
                };
                let off = (length - seconds).abs();
                if best.as_ref().is_none_or(|(b, _)| off < *b) {
                    best = Some((off, clip));
                }
            }
        }
        best.unwrap_or_else(|| panic!("no line {name}")).1
    }

    fn length(v: [f32; 3]) -> f32 {
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
    }

    /// A rough region of a point of the head, by its place in the head's
    /// box (the face toward -y): shares of the box taken from the
    /// evaluator's landmarks on the story player's head (inferred).
    fn region(p: [f32; 3], low: [f32; 3], high: [f32; 3]) -> &'static str {
        let share = |a: usize| (p[a] - low[a]) / (high[a] - low[a]).max(1e-6);
        let (across, depth, height) = ((share(0) - 0.5).abs() * 2.0, share(1), share(2));
        if depth > 0.34 {
            return "back";
        }
        match (height, across) {
            (h, _) if h < 0.28 => "chin/jaw",
            (h, a) if h < 0.46 && a < 0.36 => "lips/mouth",
            (h, _) if h < 0.46 => "lower cheek",
            (h, a) if h < 0.58 && a < 0.25 => "nose",
            (h, _) if h < 0.58 => "cheek",
            (h, _) if h < 0.71 => "eyes",
            _ => "brow",
        }
    }

    /// The vertex moves of a frame's controls.
    fn moves(head: &Head, controls: &Controls) -> Vec<[f32; 3]> {
        links::vertex_moves(
            &head.links,
            head.network.points(),
            &head.network.point_moves(controls),
        )
    }

    /// Where the slots `slots` move the head, across (x): the centre of
    /// the vertices moved more than half the most, each weighted by its
    /// move; and the most.
    fn centre_across(head: &Head, slots: &[f32]) -> (f32, f32) {
        let moved = links::vertex_moves(
            &head.links,
            head.network.points(),
            &head
                .network
                .moves_of_features(&head.network.features(slots)),
        );
        let most = moved.iter().map(|&m| length(m)).fold(0.0, f32::max);
        let (sum, weight) = moved
            .iter()
            .zip(&head.rest)
            .filter(|(m, _)| length(**m) > most / 2.0)
            .fold((0.0, 0.0), |(s, w), (m, p)| {
                (s + p[0] * length(*m), w + length(*m))
            });
        (sum / weight.max(1e-12), most)
    }

    pub fn plausibility() {
        let dump = std::path::PathBuf::from(std::env::var("VG_DUMP").expect("VG_DUMP"));
        let head = head(
            &dump,
            &std::env::var("VG_FACE_HEAD").unwrap_or_else(|_| HEAD.into()),
        );
        let seconds = std::env::var("VG_FACE_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(LINE_SECONDS);
        let clip = line(
            &dump,
            &std::env::var("VG_FACE_LINE").unwrap_or_else(|_| LINE.into()),
            seconds,
        );
        let frames = clip.animation.frames;
        let frame_time =
            |f: usize| f as f32 * clip.animation.duration / frames.saturating_sub(1).max(1) as f32;
        let mut largest: Vec<(f32, usize)> = Vec::new();
        let mut spent = Vec::new();
        for f in 0..frames {
            let controls = clip.controls(frame_time(f));
            let started = std::time::Instant::now();
            let m = moves(&head, &controls);
            spent.push(started.elapsed().as_secs_f64() * 1e3);
            largest.push((m.iter().map(|&v| length(v)).fold(0.0, f32::max) * 1e3, f));
        }
        let mut sorted: Vec<f32> = largest.iter().map(|l| l.0).collect();
        sorted.sort_by(f32::total_cmp);
        spent.sort_by(f64::total_cmp);
        let (median, (most, at)) = (
            sorted[sorted.len() / 2],
            largest
                .iter()
                .copied()
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap(),
        );
        println!(
            "{frames} frames: the largest move per frame has a median of {median:.2} mm, a maximum of {most:.2} mm at frame {at}; a frame's chain (slots, formula, product, vertices) takes {:.3} ms (median; {:.3} the slowest)",
            spent[spent.len() / 2],
            spent[spent.len() - 1]
        );
        let controls = clip.controls(frame_time(at));
        let m = moves(&head, &controls);
        let low: [f32; 3] =
            std::array::from_fn(|a| head.rest.iter().map(|p| p[a]).fold(f32::MAX, f32::min));
        let high: [f32; 3] =
            std::array::from_fn(|a| head.rest.iter().map(|p| p[a]).fold(f32::MIN, f32::max));
        let mut order: Vec<usize> = (0..m.len()).collect();
        order.sort_by(|&a, &b| length(m[b]).total_cmp(&length(m[a])));
        let mut regions: HashMap<&str, usize> = HashMap::new();
        for &v in order.iter().take(100) {
            *regions.entry(region(head.rest[v], low, high)).or_default() += 1;
        }
        let top = order[0];
        println!(
            "frame {at}: the most moved vertex at {:?} ({}), moved {:?}; the 100 most moved: {regions:?}",
            head.rest[top],
            region(head.rest[top], low, high),
            m[top]
        );
        compare_precision(&head, &controls);
        let (split, parted) = seam_split(&head, &m);
        println!(
            "the copies of a welded position parted by at most {:.4} mm; {parted} pairs at one rest place but welded apart (the lips' edges) parted",
            split * 1e3
        );
        let width = head.network.formula.inputs();
        for (left, right) in PAIRS {
            let alone = |slot: usize| {
                let mut slots = vec![0.0f32; width];
                slots[slot] = 0.8;
                centre_across(&head, &slots)
            };
            let ((a, a_most), (b, b_most)) = (alone(left), alone(right));
            println!(
                "slots {left}/{right} at 0.8: most moved {:.2} / {:.2} mm, centred at x {a:+.4} / {b:+.4} m",
                a_most * 1e3,
                b_most * 1e3
            );
            assert!(
                a * b < 0.0 && (a.abs() - b.abs()).abs() < 0.004,
                "slots {left}/{right}: {a} {b}"
            );
        }
        // The feed: a median of 7.4 mm, a maximum of 9.8 mm; 54 of 100 at
        // the lips and mouth.
        assert!((6.5..=8.5).contains(&median), "median {median}");
        assert!((9.0..=11.0).contains(&most), "max {most}");
        assert!(
            regions.get("lips/mouth").copied().unwrap_or(0) >= 45,
            "{regions:?}"
        );
        assert!(split < 1e-6, "a seam cracks by {split} m");
        assert!(
            head.network
                .point_moves(&Controls::new())
                .iter()
                .all(|m| *m == [0.0; 3]),
            "zero in, zero out"
        );
    }

    /// How far `moves` part two vertices that share a welded position
    /// (the copies of a seam: a crack where it is not 0), and how many
    /// pairs of vertices at one rest place without one it parts (the
    /// lips' meeting edges, which part as the mouth opens).
    fn seam_split(head: &Head, moves: &[[f32; 3]]) -> (f32, usize) {
        let mut by_place: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
        for (v, p) in head.rest.iter().enumerate() {
            by_place.entry(p.map(f32::to_bits)).or_default().push(v);
        }
        let (mut welded, mut parted) = (0.0f32, 0);
        for copies in by_place.values() {
            for (k, &a) in copies.iter().enumerate() {
                for &b in &copies[k + 1..] {
                    let gap = length(std::array::from_fn(|i| moves[a][i] - moves[b][i]));
                    if head.links[a].welded() == head.links[b].welded() {
                        welded = welded.max(gap);
                    } else if gap > 1e-5 {
                        parted += 1;
                    }
                }
            }
        }
        (welded, parted)
    }

    /// The folded single-precision product against the title's way (each
    /// tensor a half float, op by op), and the formula in half floats
    /// against single precision, on one frame.
    fn compare_precision(head: &Head, controls: &Controls) {
        let network = &head.network;
        let slots = network.slots(controls, &HashMap::new());
        let half_features = network.formula.run(&slots, Arithmetic::Half);
        let single_features = network.formula.run(&slots, Arithmetic::Single);
        let feature_gap = half_features
            .iter()
            .zip(&single_features)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        let started = std::time::Instant::now();
        let by_ops = network
            .graph
            .run(&head.weights, &half_features, true)
            .unwrap();
        let op_time = started.elapsed().as_secs_f64() * 1e3;
        let folded = network.moves_of_features(&half_features);
        let gap = network
            .points()
            .iter()
            .zip(&folded)
            .map(|(&p, f)| {
                (0..3)
                    .map(|a| (by_ops[3 * p as usize + a] - f[a]).abs())
                    .fold(0.0, f32::max)
            })
            .fold(0.0, f32::max);
        let single_moves = network.moves_of_features(&single_features);
        let formula_effect = single_moves
            .iter()
            .zip(&folded)
            .map(|(s, h)| (0..3).map(|a| (s[a] - h[a]).abs()).fold(0.0, f32::max))
            .fold(0.0, f32::max);
        println!(
            "precision: features half against single differ by at most {feature_gap:.5} (moves by {:.4} mm); the folded product against the graph op by op in halves ({op_time:.1} ms) by at most {:.4} mm",
            formula_effect * 1e3,
            gap * 1e3
        );
        assert!(gap < 2e-4, "{gap}");
    }
}
