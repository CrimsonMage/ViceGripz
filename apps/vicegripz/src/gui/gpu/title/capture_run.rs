//! `title-render --capture <mesh key>[:<model name part>]`: the draw of a
//! mesh program with the most meshlets (of a model so named, if given)
//! drawn again with its positions and outputs copied out (`capture.rs`),
//! and each position it wrote set beside the nearest of the part's points
//! as ViceGripz decodes them, placed and projected by the same camera.
//! Where the program's positions lie on ViceGripz's points but its
//! triangles are wrong, its indices are; where they do not, its positions
//! are. Each output at a location is set beside the vertex streams
//! ViceGripz decodes (colours, texture coordinates, normals): which
//! stream feeds which output (`streams`).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use eframe::egui_wgpu::wgpu;
use vg_content::raster::Camera;
use vg_content::scene::RawModel;

use super::capture::{row_of, CAPTURE_BYTES, CAPTURE_GROUPS, SLOTS_PER_VERTEX, VERTICES_PER_GROUP};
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

/// Draws the largest draw of mesh program `mesh` (of a model whose name
/// holds `model`, if given) with its positions and outputs copied out;
/// prints the comparisons and writes every row to `<stem>-capture.txt`.
pub fn run(run: &Run, shared: &mut Shared, (mesh, model): (u64, Option<&str>)) -> Result<(), String> {
    let scene = run.scene;
    let named = |part: usize| model.is_none_or(|text| run.models[scene.parts[part].origin.0].as_ref().and_then(|m| m.name.as_deref()).is_some_and(|name| name.contains(text)));
    // The draw of the most meshlets: where workgroups share the GPU's
    // multiprocessors.
    let (draw_number, draw) = scene.draws.iter().enumerate().filter(|(_, d)| scene.parts[d.part].pair.mesh.0 == mesh && named(d.part)).max_by_key(|(_, d)| scene.parts[d.part].meshlets).ok_or_else(|| format!("no draw of mesh program {mesh:016x} (model {model:?})"))?;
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
    let block = vg_content::mesh::Block::read(block).map_err(|e| format!("{e:?}"))?;
    let points = block.points();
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
    let positions: Vec<[f32; 4]> = (0..groups_drawn).flat_map(|g| (0..VERTICES_PER_GROUP).map(move |v| (g, v))).map(|(g, v)| rows[row_of(g, v, 0)]).collect();
    let report = compare(&positions, groups_drawn, &projected, &meshlets);
    // The depth the camera buffer's own matrix gives each point, worked
    // in f64 from the decoded point (`camera::view_projection`, the
    // world relative to the eye): the title's depth set beside it.
    let vp = super::camera::view_projection(run.camera, run.aspect);
    let expected: Vec<[f64; 2]> = points
        .iter()
        .map(|p| {
            let relative: [f64; 4] = std::array::from_fn(|r| if r == 3 { 1.0 } else { f64::from(matrix[r][0]) * f64::from(p[0]) + f64::from(matrix[r][1]) * f64::from(p[1]) + f64::from(matrix[r][2]) * f64::from(p[2]) + f64::from(matrix[r][3]) - f64::from(run.camera.eye[r]) });
            let column = |c: usize| (0..4).map(|r| relative[r] * f64::from(vp[r][c])).sum::<f64>();
            [column(2), column(3)]
        })
        .collect();
    let depths = depth_report(&positions, groups_drawn, &meshlets, &expected);
    let fed = format!("{}{}", interface_names(run.catalogue, part.pair), streams(&rows, groups_drawn, &meshlets, &decoded_streams(&block)));
    let name = |key: (u64, u32)| run.catalogue.records.get(&key).map_or_else(|| format!("{:016x}", key.0), |r| r.name.clone());
    println!("capture {} ({:016x}) + {}: model {:?} part {number}, {} meshlets, {} decoded points", name(part.pair.mesh), part.pair.mesh.0, name(part.pair.pixel), run.models[model].as_ref().and_then(|m| m.name.clone()), part.meshlets, points.len());
    println!("{}", report.summary);
    println!("{depths}");
    let budget = pairs.get(&part.pair).map(|p| p.budget).unwrap_or_default();
    println!("capture budget: mesh output {} bytes, {} components a vertex, workgroup memory {} + {} staged bytes", budget.output_bytes, budget.vertex_components, budget.workgroup_bytes, budget.staged_output_bytes);
    let stem = run.out.file_stem().and_then(|s| s.to_str()).unwrap_or("title");
    let path = run.out.with_file_name(format!("{stem}-capture.txt"));
    print!("{fed}");
    std::fs::write(&path, format!("{fed}{}", report.rows)).map_err(|e| e.to_string())?;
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

/// The title's depth at each row against the camera matrix's, worked in
/// f64, for the meshlet's own vertex: the clip w (metres along the view) and the depth
/// (z over w) as a share of itself, median and largest.
fn depth_report(positions: &[[f32; 4]], groups: u32, meshlets: &[Vec<u32>], expected: &[[f64; 2]]) -> String {
    let mut w_differences = Vec::new();
    let mut depth_shares = Vec::new();
    for group in 0..groups {
        for vertex in 0..VERTICES_PER_GROUP {
            let row = positions[(group * VERTICES_PER_GROUP + vertex) as usize];
            let own = meshlets.get(group as usize).and_then(|list| list.get(vertex as usize));
            let (Some(&own), true) = (own, row[3] > 0.0) else { continue };
            let Some(&[z, w]) = expected.get(own as usize) else { continue };
            w_differences.push(f64::from(row[3]) - w);
            depth_shares.push((f64::from(row[2]) / f64::from(row[3]) - z / w) / (z / w));
        }
    }
    let spread = |values: &mut Vec<f64>| {
        values.sort_by(|a, b| a.abs().total_cmp(&b.abs()));
        (values.get(values.len() / 2).copied().unwrap_or(f64::NAN), values.last().copied().unwrap_or(f64::NAN))
    };
    let ((w_median, w_largest), (d_median, d_largest)) = (spread(&mut w_differences), spread(&mut depth_shares));
    format!("capture depth: {} rows; title w minus the f64 one's: median {w_median:.3e} m, largest {w_largest:.3e} m; depth (z/w) off by a share of itself: median {d_median:.3e}, largest {d_largest:.3e} (one float step is 1.2e-7)", w_differences.len())
}

/// Per location of the linked pair, the mesh program's output and the
/// pixel program's input (their names carry the signature semantics and
/// registers), a line each; a line saying why where the pair does not
/// link by semantic.
fn interface_names(catalogue: &Catalogue, pair: super::pipeline::PairKey) -> String {
    let modules = catalogue.pack.module(pair.mesh.0, pair.mesh.1).and_then(|mesh| Ok((mesh, catalogue.pack.module(pair.pixel.0, pair.pixel.1)?)));
    let Ok((mesh, pixel)) = modules else { return "interface: the modules did not read\n".into() };
    let (linked, renumbered) = match super::linksem::link_pair(&mesh, &pixel) {
        Ok(Some((linked, renumbered, _))) => (linked, renumbered),
        Ok(None) => return "interface: not linked by semantic (no annotations)\n".into(),
        Err(why) => return format!("interface: not linked: {why}\n"),
    };
    let outputs = location_names(&linked, naga::ShaderStage::Mesh);
    let inputs = location_names(&renumbered, naga::ShaderStage::Fragment);
    let mut text = String::new();
    for (location, input) in &inputs {
        let output = outputs.iter().find(|(l, _)| l == location).map_or("-", |(_, name)| name.as_str());
        let _ = writeln!(text, "interface location {location}: mesh output {output} -> pixel input {input}");
    }
    text
}

/// The names of an entry point's members at locations: the mesh
/// program's vertex outputs, or the pixel program's inputs.
fn location_names(module: &naga::Module, stage: naga::ShaderStage) -> Vec<(u32, String)> {
    let Some(entry) = module.entry_points.iter().find(|e| e.stage == stage) else { return Vec::new() };
    let mut types: Vec<naga::Handle<naga::Type>> = entry.function.arguments.iter().map(|a| a.ty).collect();
    let mut out: Vec<(u32, String)> = entry.function.arguments.iter().filter_map(|a| match a.binding {
        Some(naga::Binding::Location { location, .. }) => Some((location, a.name.clone().unwrap_or_default())),
        _ => None,
    }).collect();
    if let Some(info) = &entry.mesh_info {
        types = vec![info.vertex_output_type];
    }
    for ty in types {
        if let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner {
            out.extend(members.iter().filter_map(|m| match m.binding {
                Some(naga::Binding::Location { location, .. }) => Some((location, m.name.clone().unwrap_or_default())),
                _ => None,
            }));
        }
    }
    out.sort();
    out
}

/// A vertex stream as ViceGripz decodes it: its name and per point its
/// components.
struct Stream {
    name: String,
    values: Vec<Vec<f32>>,
}

/// The block's streams as ViceGripz decodes them: points, normals and
/// tangents, and per slot colours (bytes over 255) and texture
/// coordinates.
fn decoded_streams(block: &vg_content::mesh::Block) -> Vec<Stream> {
    let mut out = vec![Stream { name: "position".into(), values: block.points().iter().map(|p| p.to_vec()).collect() }];
    if let Some(frames) = block.frames() {
        out.push(Stream { name: "normal".into(), values: frames.iter().map(|f| f.0.to_vec()).collect() });
        out.push(Stream { name: "tangent".into(), values: frames.iter().map(|f| f.1.to_vec()).collect() });
    }
    for slot in 0..32 {
        if let Some(colours) = block.colours_in(slot) {
            out.push(Stream { name: format!("colour@{slot}"), values: colours.iter().map(|c| c.iter().map(|&b| f32::from(b) / 255.0).collect()).collect() });
        }
        if let Some(uvs) = block.uvs_in(slot) {
            out.push(Stream { name: format!("uv@{slot}"), values: uvs.iter().map(|u| u.to_vec()).collect() });
        }
    }
    out
}

/// Share of an output component's values a stream component must match
/// to be named as what feeds it.
const FED_SHARE: f32 = 0.95;

/// Per output location and component the decoded stream component that
/// matches it at the meshlets' own vertices (within 1e-3, relative above
/// 1), or its range where none does; a line each.
fn streams(rows: &[[f32; 4]], groups: u32, meshlets: &[Vec<u32>], decoded: &[Stream]) -> String {
    let mut text = String::from("output component <- stream component (share of vertices), or its range\n");
    for slot in 1..SLOTS_PER_VERTEX {
        // (captured value, point) at every vertex the position was written.
        let samples: Vec<([f32; 4], u32)> = (0..groups)
            .flat_map(|g| (0..VERTICES_PER_GROUP).map(move |v| (g, v)))
            .filter(|&(g, v)| rows[row_of(g, v, 0)] != [0.0; 4])
            .filter_map(|(g, v)| Some((rows[row_of(g, v, slot)], *meshlets.get(g as usize)?.get(v as usize)?)))
            .collect();
        if samples.is_empty() || samples.iter().all(|(row, _)| *row == [0.0; 4]) {
            continue;
        }
        for component in 0..4 {
            let _ = writeln!(text, "location {} .{}: {}", slot - 1, ["x", "y", "z", "w"][component], fed_by(&samples, component, decoded));
        }
    }
    text
}

/// What feeds one output component: a constant; else the best matching
/// stream component over [`FED_SHARE`]; else its range, and the stream
/// component it follows most closely (a scale, an offset or a curve:
/// rank correlation 0.99 or more).
fn fed_by(samples: &[([f32; 4], u32)], component: usize, decoded: &[Stream]) -> String {
    let (low, high) = samples.iter().map(|(row, _)| row[component]).fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| (l.min(v), h.max(v)));
    if low == high {
        return format!("constant {low}");
    }
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-3 * b.abs().max(1.0);
    // The component as written, and its bits read as two halves (an
    // output of packed half floats).
    let readings: [(&str, fn(f32) -> f32); 3] = [("", |v| v), (" low half", |v| super::draw::f16_to_f32(v.to_bits() as u16)), (" high half", |v| super::draw::f16_to_f32((v.to_bits() >> 16) as u16))];
    let mut best: Option<(f32, String)> = None;
    for (reading, read) in readings {
        for stream in decoded {
            let width = stream.values.first().map_or(0, Vec::len);
            for k in (0..width).filter(|&k| varies(stream, k)) {
                let matched = samples.iter().filter(|(row, point)| stream.values.get(*point as usize).is_some_and(|v| close(read(row[component]), v[k]))).count();
                let share = matched as f32 / samples.len() as f32;
                if share >= FED_SHARE && best.as_ref().is_none_or(|b| share > b.0) {
                    best = Some((share, format!("{}.{k}{reading}", stream.name)));
                }
            }
        }
    }
    if let Some((share, name)) = best {
        return format!("{name} ({:.1}%)", share * 100.0);
    }
    let output: Vec<f32> = samples.iter().map(|(row, _)| row[component]).collect();
    let followed = decoded
        .iter()
        .flat_map(|stream| (0..stream.values.first().map_or(0, Vec::len)).filter(|&k| varies(stream, k)).map(move |k| (stream, k)))
        .filter_map(|(stream, k)| {
            let input: Option<Vec<f32>> = samples.iter().map(|(_, point)| stream.values.get(*point as usize).map(|v| v[k])).collect();
            Some((rank_correlation(&output, &input?), format!("{}.{k}", stream.name)))
        })
        .filter(|(r, _)| r.abs() >= 0.99)
        .max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
    match followed {
        Some((r, name)) => format!("no stream; from {low} to {high}; follows {name} (rank correlation {r:.3})"),
        None => format!("no stream; from {low} to {high}"),
    }
}

/// Whether component `k` of `stream` takes more than one value.
fn varies(stream: &Stream, k: usize) -> bool {
    let first = stream.values.first().map(|v| v[k]);
    stream.values.iter().any(|v| Some(v[k]) != first)
}

/// Spearman's rank correlation of two equally long series (0 when either
/// is constant).
fn rank_correlation(a: &[f32], b: &[f32]) -> f32 {
    let ranks = |values: &[f32]| {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|&i, &j| values[i].total_cmp(&values[j]));
        let mut rank = vec![0.0f64; values.len()];
        let mut start = 0;
        // Ties share their mean rank.
        while start < order.len() {
            // (Compared by bits: a NaN equals itself and ends its run.)
            let end = (start + 1..order.len()).find(|&e| values[order[e]].to_bits() != values[order[start]].to_bits()).unwrap_or(order.len());
            let mean = (start + end - 1) as f64 / 2.0;
            order[start..end].iter().for_each(|&i| rank[i] = mean);
            start = end;
        }
        rank
    };
    let (ra, rb) = (ranks(a), ranks(b));
    let n = ra.len() as f64;
    let (ma, mb) = (ra.iter().sum::<f64>() / n, rb.iter().sum::<f64>() / n);
    let covariance: f64 = ra.iter().zip(&rb).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let spread = (ra.iter().map(|x| (x - ma).powi(2)).sum::<f64>() * rb.iter().map(|y| (y - mb).powi(2)).sum::<f64>()).sqrt();
    if spread == 0.0 { 0.0 } else { (covariance / spread) as f32 }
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

    #[test]
    fn an_output_is_named_by_the_stream_it_matches() {
        let decoded = [Stream { name: "uv@4".into(), values: vec![vec![0.25, 0.5], vec![0.75, 1.0], vec![0.5, 0.0]] }];
        let samples = [([0.5, 7.0, 0.0, 0.0], 0), ([1.0, 7.0, 0.0, 0.0], 1)];
        assert_eq!(fed_by(&samples, 0, &decoded), "uv@4.1 (100.0%)");
        // Squared: no match, but it follows the stream's order.
        let squared = [([0.0625, 0.0, 0.0, 0.0], 0), ([0.5625, 0.0, 0.0, 0.0], 1), ([0.25, 0.0, 0.0, 0.0], 2)];
        assert!(fed_by(&squared, 0, &decoded).ends_with("follows uv@4.0 (rank correlation 1.000)"), "{}", fed_by(&squared, 0, &decoded));
        assert_eq!(fed_by(&samples, 1, &decoded), "constant 7");
        // A packed pair of halves: 0.25 (0x3400) low, 0.5 (0x3800) high.
        let halves = [([f32::from_bits(0x3800_3400), 0.0, 0.0, 0.0], 0), ([f32::from_bits(0x3c00_3a00), 0.0, 0.0, 0.0], 1)];
        assert_eq!(fed_by(&halves, 0, &decoded), "uv@4.0 low half (100.0%)");
        // NaNs end (they once looped forever in the ranking).
        assert!(rank_correlation(&[f32::NAN, f32::NAN, 1.0], &[1.0, 2.0, 3.0]).is_finite());
    }
}
