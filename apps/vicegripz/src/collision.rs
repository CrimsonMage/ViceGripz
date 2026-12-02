//! `vicegripz collision`: the title's collision about a point, read into
//! the physics world, with what it costs: how many members and colliders,
//! the time to read and to put them in, the memory they take, and the
//! time of a step with balls dropped on it (which also shows the ground
//! holds them).

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use vg_content::collision;

use crate::physics::collision::{Transform, colliders};
use crate::physics::{BodyDesc, ColliderDesc, Material, Owner, Physics, Pose, Shape, groups};

/// The process's resident memory in bytes, where the system tells it.
fn resident_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

fn mib(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "n/a".into(), |b| format!("{:.1} MiB", b as f64 / 1048576.0))
}

/// Reads the collision within `radius` of `centre` from the scanned
/// archives of `dir`, puts it in a physics world, and drops `balls`
/// balls on it.
pub fn run(dir: &Path, cache: &Path, centre: [f32; 2], radius: f32, balls: usize) -> Result<()> {
    let Some(workspace) = vg_content::sealed::workspace() else {
        bail!("collision is read through the native tables: set VG_RPF9_WORKSPACE");
    };
    let archives = vg_content::gather::scanned(cache, dir)?;
    let start = Instant::now();
    let reader = vg_content::rpf9::Reader::open(&workspace).context("opening the native tables")?;
    let index = collision::open(cache, &reader, &archives, &|_, _, _| true)?.context("the pass was stopped")?;
    let local = index.entries.iter().filter(|e| e.local()).count();
    println!("index: {} members ({local} in spaces of their own) in {:.1} s", index.entries.len(), start.elapsed().as_secs_f32());
    let near = index.within(centre, radius);
    let before = resident_bytes();
    let mut loader = collision::Loader::new(reader, &index);
    let mut physics = Physics::new();
    let (mut read, mut add, mut counts) = (0.0f32, 0.0f32, [0usize; 4]);
    for &i in &near {
        let t = Instant::now();
        let Some(bound) = loader.load(&index.entries[i]) else {
            continue;
        };
        let made = colliders(&bound, &Transform::IDENTITY, Material::default());
        read += t.elapsed().as_secs_f32();
        let t = Instant::now();
        counts[0] += made.colliders.iter().filter_map(|c| physics.add_static(c, Owner::Region)).count();
        add += t.elapsed().as_secs_f32();
        counts[1] += made.triangles;
        counts[2] += made.primitives;
        counts[3] += made.left_out;
    }
    let after = resident_bytes();
    println!(
        "{} members within {radius} m: {} colliders, {} triangles, {} primitives ({} children left out by type); read and made {read:.2} s, put in {add:.2} s; memory {} -> {} ({})",
        near.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        mib(before),
        mib(after),
        mib(after.zip(before).map(|(a, b)| a.saturating_sub(b)))
    );
    drop_balls(&mut physics, centre, balls);
    Ok(())
}

/// Drops `count` balls in a grid about `centre` from 20 m over what is
/// under each, steps five seconds (a fall from 20 m takes two) and tells how many came to rest on
/// something and how long a step took.
fn drop_balls(physics: &mut Physics, centre: [f32; 2], count: usize) {
    let side = (count as f32).sqrt().ceil() as usize;
    let mut dropped = Vec::new();
    for n in 0..count {
        let at = [centre[0] + ((n % side) as f32 - side as f32 * 0.5) * 3.0, centre[1] + ((n / side) as f32 - side as f32 * 0.5) * 3.0];
        let Some(ground) = physics.cast_ray([at[0], at[1], 1000.0], [0.0, 0.0, -1.0], 2000.0, groups::STATIC_WORLD, None) else {
            continue;
        };
        let start = [at[0], at[1], ground.point[2] + 20.0];
        let ball = ColliderDesc::new(Shape::Ball { radius: 0.25 }, Pose::IDENTITY, groups::PROP);
        dropped.push((physics.add_body(&BodyDesc::dynamic(Pose::at(start)), &[ball]), ground.point[2]));
    }
    let start = Instant::now();
    let steps = 300;
    physics.step_fixed(steps, &mut |_, _| {});
    let per_step = start.elapsed().as_secs_f32() / steps as f32;
    let resting = dropped.iter().filter(|(ball, ground)| physics.body_pose(*ball).is_some_and(|p| (p.position[2] - ground).abs() < 3.0)).count();
    // A ball that rolled off a roof lies lower with something under it;
    // one with nothing under it fell through.
    let lying: Vec<Pose> = dropped.iter().filter_map(|(ball, _)| physics.body_pose(*ball)).collect();
    let through = lying.iter().filter(|p| physics.cast_ray(p.position, [0.0, 0.0, -1.0], 100.0, groups::STATIC_WORLD, None).is_none()).count();
    println!(
        "{} balls dropped from 20 m over the ground: {resting} lie within 3 m of where they were dropped over, {through} have nothing under them after {steps} steps; a step took {:.2} ms",
        dropped.len(),
        per_step * 1000.0
    );
}
