//! How the views' programs are made: every shader module and pipeline of
//! the 3D views goes through a [`ProgramCache`], which
//!
//! - makes modules from the naga IR the build script packed
//!   (`build.rs`, `ir_pack.rs`): the running viewer never parses WGSL;
//! - builds pipelines through the driver's pipeline cache
//!   (`driver_cache.rs`) where the device has one (Vulkan), and writes it
//!   back to the cache folder on a thread of its own after new pipelines
//!   were made;
//! - times modules and pipelines for the startup line (`startup.rs`,
//!   `VG_STARTUP=1`).
//!
//! What the programs compute is not this module's business: callers give
//! the WGSL source and the full pipeline descriptors, as they would to
//! wgpu. `VG_PIPELINE_CACHE=off` builds pipelines without the cache (to
//! measure the difference).

mod driver_cache;
// Shared with the build script, which writes what this reads.
#[allow(dead_code)]
mod ir_pack;
mod startup;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui_wgpu::wgpu;

use driver_cache::{DriverCache, write_atomically};
use ir_pack::fnv1a;

/// wgpu's version, which naga's is pinned to (`Cargo.toml`): part of the
/// driver cache's key.
const WGPU_VERSION: &str = "30.0.2";

/// Every program's naga IR, packed by the build script from `sources.rs`.
static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/programs.irpack"));

/// The error an error scope caught. Native wgpu answers at once; were the
/// answer not ready, the error is left to the device's own handler.
fn pop_scope(scope: wgpu::ErrorScopeGuard) -> Option<wgpu::Error> {
    let mut answer = std::pin::pin!(scope.pop());
    match answer.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(error) => error,
        std::task::Poll::Pending => None,
    }
}

/// Held by the thread that writes the driver's cache, so two writes of the
/// file never cross.
#[derive(Default)]
struct Writer {
    writing: Mutex<()>,
}

/// Makes and times the views' shader modules and pipelines.
pub struct ProgramCache {
    times: startup::StartupTimes,
    /// The IR of each program, by its source's hash.
    pack: HashMap<u64, &'static [u8]>,
    driver: Option<DriverCache>,
    writer: Arc<Writer>,
    /// Pipelines were made since the last write.
    pipelines_made: AtomicBool,
    /// What the driver's cache was found as, for the status line.
    driver_status: String,
}

impl ProgramCache {
    /// The programs' maker for `device` (on the adapter `info` describes),
    /// the driver's cache in `folder` (none without one); `started` is when
    /// the window was asked for (the startup line counts from it).
    pub fn open(device: &wgpu::Device, info: &wgpu::AdapterInfo, folder: Option<&Path>, started: Instant) -> ProgramCache {
        let folder = folder.filter(|folder| vg_content::ensure_outside_repo(folder).is_ok());
        let off = std::env::var("VG_PIPELINE_CACHE").is_ok_and(|v| v == "off");
        let (driver, driver_status) = match folder {
            _ if off => (None, "pipeline cache: off (VG_PIPELINE_CACHE)".to_owned()),
            None => (None, "pipeline cache: no cache folder".to_owned()),
            Some(folder) => match DriverCache::open(device, info, folder) {
                Ok((cache, status)) => (Some(cache), status),
                Err(why) => (None, format!("pipeline cache: {why}")),
            },
        };
        let pack = ir_pack::read(PACK).expect("the build script writes a whole pack");
        debug_assert_eq!(pack.len(), super::sources::ALL.len(), "the build packs every source");
        ProgramCache {
            times: startup::StartupTimes::new(started),
            pack,
            driver,
            writer: Arc::default(),
            pipelines_made: AtomicBool::new(false),
            driver_status,
        }
    }

    /// The module of the WGSL `source`, made from the IR the build packed
    /// for it (`sources.rs` lists every source; one missing from it is a
    /// mistake in the build, not something to parse here).
    pub fn module(&self, device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
        self.module_with(device, label, source, |_| {})
    }

    /// The module of `source`, its IR changed by `edit` first (the scene's
    /// texture table cut to the device's room, `device::fit_table`).
    pub fn module_with(&self, device: &wgpu::Device, label: &str, source: &str, edit: impl FnOnce(&mut naga::Module)) -> wgpu::ShaderModule {
        let started = Instant::now();
        let mut ir = self.ir(label, source);
        edit(&mut ir);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Naga(Cow::Owned(ir)) });
        self.times.modules.add(started.elapsed());
        module
    }

    /// The packed IR of `source`.
    fn ir(&self, label: &str, source: &str) -> naga::Module {
        let packed = self.pack.get(&ir_pack::source_hash(source)).unwrap_or_else(|| panic!("program {label}: its source is not in the build's IR pack (list it in gui/gpu/sources.rs, ALL)"));
        bincode::deserialize(packed).unwrap_or_else(|error| panic!("program {label}: the build's IR does not read back ({error})"))
    }

    /// The driver's pipeline cache, for a pipeline descriptor's `cache`.
    pub fn cache(&self) -> Option<&wgpu::PipelineCache> {
        self.driver.as_ref().map(DriverCache::cache)
    }

    /// Makes the render pipeline `descriptor` describes.
    pub fn render(&self, device: &wgpu::Device, descriptor: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        let started = Instant::now();
        let pipeline = device.create_render_pipeline(descriptor);
        self.times.pipelines.add(started.elapsed());
        self.pipelines_made.store(true, Relaxed);
        pipeline
    }

    /// Makes the mesh pipeline `descriptor` describes (the title-shader
    /// path's).
    pub fn mesh(&self, device: &wgpu::Device, descriptor: &wgpu::MeshPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        let started = Instant::now();
        let pipeline = device.create_mesh_pipeline(descriptor);
        self.times.pipelines.add(started.elapsed());
        self.pipelines_made.store(true, Relaxed);
        pipeline
    }

    /// Makes the compute pipeline `descriptor` describes.
    pub fn compute(&self, device: &wgpu::Device, descriptor: &wgpu::ComputePipelineDescriptor<'_>) -> wgpu::ComputePipeline {
        let started = Instant::now();
        let pipeline = device.create_compute_pipeline(descriptor);
        self.times.pipelines.add(started.elapsed());
        self.pipelines_made.store(true, Relaxed);
        pipeline
    }

    /// Writes the driver's cache, if pipelines were made since the last
    /// write and it changed, on a thread of its own (returned, for a
    /// caller that exits next to wait for).
    pub fn persist(&self) -> Option<std::thread::JoinHandle<()>> {
        let driver = self.driver.clone().filter(|_| self.pipelines_made.swap(false, Relaxed))?;
        let writer = Arc::clone(&self.writer);
        let spawned = std::thread::Builder::new().name("pipeline cache".into()).spawn(move || {
            let Ok(_writing) = writer.writing.lock() else { return };
            if let Some((path, bytes)) = driver.changed()
                && let Err(error) = write_atomically(&path, &bytes)
            {
                eprintln!("programs: the pipeline cache not written to {} ({error})", path.display());
            }
        });
        match spawned {
            Ok(handle) => Some(handle),
            Err(error) => {
                eprintln!("programs: the pipeline cache's writer did not start ({error})");
                None
            }
        }
    }

    /// Notes that the shared programs, begun at `began`, are made, says how
    /// they were made, and writes the driver's cache if it changed.
    pub fn installed(&self, began: Instant) {
        self.times.installed(began);
        eprintln!("programs: modules from the build's naga IR ({} programs); {}", self.pack.len(), self.driver_status);
        // The window goes on: the writer finishes on its own.
        drop(self.persist());
    }

    /// Called when a 3D view has encoded a frame: the first time, prints
    /// the startup line if `VG_STARTUP` asks for it.
    pub fn frame_encoded(&self) {
        if let Some(line) = self.times.first_frame().filter(|_| startup::wanted()) {
            eprintln!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caches_name_the_locked_wgpu_and_naga() {
        let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).expect("the workspace's Cargo.lock");
        for name in ["wgpu", "naga"] {
            let locked = format!("name = \"{name}\"\nversion = \"{WGPU_VERSION}\"");
            assert!(lock.contains(&locked), "{name} is not locked at {WGPU_VERSION}: change WGPU_VERSION with it");
        }
    }

    #[test]
    fn every_program_is_in_the_build_pack_and_valid() {
        let pack = ir_pack::read(PACK).expect("a whole pack");
        assert_eq!(pack.len(), crate::gui::gpu::sources::ALL.len());
        for &(name, source) in crate::gui::gpu::sources::ALL {
            let packed = pack.get(&ir_pack::source_hash(source)).unwrap_or_else(|| panic!("{name} not packed"));
            let ir: naga::Module = bincode::deserialize(packed).unwrap_or_else(|error| panic!("{name}: {error}"));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&ir)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(!ir.entry_points.is_empty(), "{name} has entry points");
        }
    }

    /// Every program, as packed, written as HLSL the way wgpu does for
    /// Direct3D 12 on Windows (shader model 6.6), so a construct naga
    /// cannot write there fails here on any system. Bindings are not
    /// checked (they come from the pipeline layouts at run time): missing
    /// ones are made up, and the immediates get a register of their own.
    #[test]
    fn every_program_is_written_as_hlsl_for_direct3d_12() {
        use naga::back::hlsl;
        let pack = ir_pack::read(PACK).expect("a whole pack");
        let options = hlsl::Options {
            shader_model: hlsl::ShaderModel::V6_6,
            immediates_target: Some(hlsl::BindTarget { space: 255, register: 0, ..Default::default() }),
            fake_missing_bindings: true,
            ..Default::default()
        };
        let pipeline = hlsl::PipelineOptions::default();
        for &(name, source) in crate::gui::gpu::sources::ALL {
            let packed = pack.get(&ir_pack::source_hash(source)).unwrap_or_else(|| panic!("{name} not packed"));
            let ir: naga::Module = bincode::deserialize(packed).unwrap_or_else(|error| panic!("{name}: {error}"));
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&ir)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let mut text = String::new();
            hlsl::Writer::new(&mut text, &options, &pipeline)
                .write(&ir, &info, None)
                .unwrap_or_else(|error| panic!("{name} not written as HLSL: {error}"));
            assert!(!text.is_empty(), "{name} has HLSL");
        }
    }
}
