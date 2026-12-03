//! `title-render --capture <mesh key>`: the draw of a mesh program with the
//! most meshlets
//! drawn again with its positions copied out (`capture.rs`), and each
//! position it wrote set beside the nearest of the part's points as
//! ViceGripz decodes them, placed and projected by the same camera. Where
//! the program's positions lie on ViceGripz's points but its triangles
//! are wrong, its indices are; where they do not, its positions are.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use eframe::egui_wgpu::wgpu;
use vg_content::raster::Camera;
use vg_content::scene::RawModel;

use super::capture::{CAPTURE_BYTES, CAPTURE_GROUPS, VERTICES_PER_GROUP};
use super::catalogue::Catalogue;
use super::draw::{self, Scene, Targets};
use super::pipeline::{self, Instruments};
use super::resources::Shared;
use crate::gui::gpu::program_cache::ProgramCache;

/// What a capture needs of the run.
pub struct Run<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub programs: &'a ProgramCache,
    pub catalogue: &'a Catalogue,
    pub scene: &'a Scene,
    pub targets: &'a Targets,
    pub models: &'a [Option<RawModel>],
    pub camera: &'a Camera,
    pub aspect: f32,
    pub out: &'a Path,
}

/// Distances in the picture (normalised device units, 2 across) under
/// which a position counts as on a decoded point.
const ON_POINT: f32 = 0.002;

/// Draws the largest draw of mesh program `mesh` with its positions copied
/// out; prints the comparison and writes every row to
/// `<stem>-capture.txt`.
pub fn run(run: &Run, shared: &mut Shared, mesh: u64) -> Result<(), String> {
    let scene = run.scene;
    // The draw of the most meshlets: where workgroups share the GPU's
    // multiprocessors.
    let (draw_number, draw) = scene.draws.iter().enumerate().filter(|(_, d)| scene.parts[d.part].pair.mesh.0 == mesh).max_by_key(|(_, d)| scene.parts[d.part].meshlets).ok_or_else(|| format!("no draw of mesh program {mesh:016x}"))?;
    let part = &scene.parts[draw.part];
    let made = pipeline::make(run.device, run.programs, &run.catalogue.pack, &run.catalogue.records, (part.pair, run.catalogue.blend(&part.pair)), Instruments { probe: None, capture: true }).map_err(|e| e.message)?;
    shared.prepare(run.device, &made.bound);
    let pairs = HashMap::from([(part.pair, made)]);
    let groups = draw::bind_groups(run.device, &pairs, shared, scene);
    let mut encoder = run.device.create_command_encoder(&Default::default());
    draw::encode(&mut encoder, &pairs, &groups, scene, run.targets, &draw::PassOptions { only: Some(part.pair), one_draw: Some(draw_number), clear: false, timestamps: None });
    let submission = run.queue.submit([encoder.finish()]);
    run.device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(4)) }).map_err(|e| e.to_string())?;
    let buffer = groups.get(&part.pair).and_then(|g| g.capture.as_ref()).ok_or("the capture was not bound")?;
    let bytes = read_buffer(run.device, run.queue, buffer, CAPTURE_BYTES).ok_or("the capture did not read back")?;
    let rows: Vec<[f32; 4]> = bytes.chunks_exact(16).map(|c| std::array::from_fn(|k| f32::from_le_bytes(c[4 * k..4 * k + 4].try_into().unwrap_or_default()))).collect();
    let (model, number) = part.origin;
    let block = run.models[model].as_ref().map(|m| &m.parts[number].vertex_block).ok_or("the part's model is gone")?;
    let points = vg_content::mesh::Block::read(block).map_err(|e| format!("{e:?}"))?.points();
    let matrix = scene.placements[draw.slot as usize].0;
    let projected: Vec<Option<[f32; 2]>> = points
        .iter()
        .map(|p| {
            let world: [f32; 3] = std::array::from_fn(|r| matrix[r][0] * p[0] + matrix[r][1] * p[1] + matrix[r][2] * p[2] + matrix[r][3]);
            run.camera.project(world, run.aspect).map(|s| [s[0], s[1]])
        })
        .collect();
    let groups_drawn = part.meshlets.min(CAPTURE_GROUPS);
    let meshlets = vg_content::mesh::meshlet_vertices(&run.models[model].as_ref().map(|m| &m.parts[number].meshlet_group).ok_or("the part's model is gone")?[..]).unwrap_or_default();
    let report = compare(&rows, groups_drawn, &projected, &meshlets);
    let name = |key: (u64, u32)| run.catalogue.records.get(&key).map_or_else(|| format!("{:016x}", key.0), |r| r.name.clone());
    println!("capture {} ({:016x}) + {}: model {:?} part {number}, {} meshlets, {} decoded points", name(part.pair.mesh), part.pair.mesh.0, name(part.pair.pixel), run.models[model].as_ref().and_then(|m| m.name.clone()), part.meshlets, points.len());
    println!("{}", report.summary);
    let budget = pairs.get(&part.pair).map(|p| p.budget).unwrap_or_default();
    println!("capture budget: mesh output {} bytes, {} components a vertex, workgroup memory {} + {} staged bytes", budget.output_bytes, budget.vertex_components, budget.workgroup_bytes, budget.staged_output_bytes);
    let stem = run.out.file_stem().and_then(|s| s.to_str()).unwrap_or("title");
    let path = run.out.with_file_name(format!("{stem}-capture.txt"));
    std::fs::write(&path, &report.rows).map_err(|e| e.to_string())?;
    println!("capture rows: {}", path.display());
    Ok(())
}

/// The comparison: a summary line and a line per captured row.
struct Report {
    summary: String,
    rows: String,
}

/// Each written row of the first `groups` meshlets against the nearest
/// projected point, and against the point the meshlet's own vertex list
/// puts at that row (`meshlets`: ViceGripz's reading of the group).
fn compare(rows: &[[f32; 4]], groups: u32, projected: &[Option<[f32; 2]>], meshlets: &[Vec<u32>]) -> Report {
    let (mut written, mut behind, mut on_point, mut on_own, mut past_list) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut distances = Vec::new();
    let mut lines = String::from("meshlet vertex clip_x clip_y clip_z clip_w nearest_point distance own_point own_distance\n");
    for group in 0..groups {
        for vertex in 0..VERTICES_PER_GROUP {
            let row = rows[(group * VERTICES_PER_GROUP + vertex) as usize];
            if row == [0.0; 4] {
                continue;
            }
            written += 1;
            if row[3] <= 0.0 || !row.iter().all(|v| v.is_finite()) {
                behind += 1;
                let _ = writeln!(lines, "{group} {vertex} {} {} {} {} - -", row[0], row[1], row[2], row[3]);
                continue;
            }
            let at = [row[0] / row[3], row[1] / row[3]];
            let (nearest, distance) = nearest(projected, at);
            if distance < ON_POINT {
                on_point += 1;
            }
            distances.push(distance);
            // The point this row should be: the meshlet's vertex at it.
            let own = meshlets.get(group as usize).and_then(|list| list.get(vertex as usize)).copied();
            let own_distance = own.and_then(|k| projected.get(k as usize).copied().flatten()).map(|p| ((p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2)).sqrt());
            match (own, own_distance) {
                (None, _) => past_list += 1,
                (Some(_), Some(d)) if d < ON_POINT => on_own += 1,
                _ => {}
            }
            let own_text = own.map_or("-".to_owned(), |k| k.to_string());
            let _ = writeln!(lines, "{group} {vertex} {} {} {} {} {nearest} {distance} {own_text} {}", row[0], row[1], row[2], row[3], own_distance.map_or("-".to_owned(), |d| d.to_string()));
        }
    }
    distances.sort_by(f32::total_cmp);
    let median = distances.get(distances.len() / 2).copied().unwrap_or(f32::NAN);
    let largest = distances.last().copied().unwrap_or(f32::NAN);
    let summary = format!("capture: {written} positions written in {groups} meshlets; {behind} behind the eye or not finite; {on_point} within {ON_POINT} of a decoded point, {on_own} of the meshlet's own vertex at that row, {past_list} past the meshlet's vertex list; distance median {median:.5}, largest {largest:.5}");
    Report { summary, rows: lines }
}

/// The nearest projected point to `at`, and how far.
fn nearest(projected: &[Option<[f32; 2]>], at: [f32; 2]) -> (usize, f32) {
    projected.iter().enumerate().filter_map(|(k, p)| p.map(|p| (k, ((p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2)).sqrt()))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((usize::MAX, f32::INFINITY))
}

/// A buffer's first `size` bytes read back.
fn read_buffer(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer, size: u64) -> Option<Vec<u8>> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor { label: Some("title capture read"), size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
    queue.submit([encoder.finish()]);
    staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(4)) }).ok()?;
    let bytes = staging.slice(..).get_mapped_range().ok()?.to_vec();
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_set_beside_the_nearest_point() {
        let mut rows = vec![[0.0f32; 4]; (2 * VERTICES_PER_GROUP) as usize];
        rows[0] = [0.5, 0.5, 0.1, 1.0];
        rows[1] = [0.0, 0.0, 0.0, -1.0];
        rows[VERTICES_PER_GROUP as usize] = [2.0, 0.0, 0.1, 2.0];
        let projected = [Some([0.5, 0.5]), None, Some([1.0, 0.0])];
        let report = compare(&rows, 2, &projected, &[vec![0, 1], vec![0]]);
        assert!(report.summary.starts_with("capture: 3 positions written in 2 meshlets; 1 behind the eye or not finite; 2 within"), "{}", report.summary);
        // Row 0 of meshlet 0 is its own vertex 0; row 0 of meshlet 1 is not.
        assert!(report.summary.contains(", 1 of the meshlet's own vertex at that row, 0 past"), "{}", report.summary);
        assert_eq!(report.rows.lines().count(), 4);
    }
}
