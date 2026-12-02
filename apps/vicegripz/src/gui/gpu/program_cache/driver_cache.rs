//! The driver's compiled pipelines on disk: wgpu's [`wgpu::PipelineCache`]
//! (`Features::PIPELINE_CACHE`, Vulkan only in wgpu 30), loaded when the
//! window opens and written back after pipelines are made, so the next
//! run builds them from the cache instead of compiling them again.
//! Adapted from 6StarWarrant's `warrant-render/src/pipelines/cache.rs`
//! (the user's own code).
//!
//! One file per adapter: wgpu's key for it (vendor and device) and a hash
//! of the driver and wgpu's version, in the cache folder (outside the
//! repository). wgpu checks the file's header itself and starts empty when
//! it does not fit. Files are written through a temporary file and a
//! rename, so a run stopped mid-write leaves the old file.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui_wgpu::wgpu;

use super::{WGPU_VERSION, fnv1a, pop_scope};

/// A pipeline cache and its file (cloned for the thread that writes it).
#[derive(Clone)]
pub struct DriverCache {
    cache: wgpu::PipelineCache,
    path: PathBuf,
    /// The length and hash of the data loaded (or last taken to write),
    /// so an unchanged cache is not written again.
    on_disk: Arc<Mutex<Option<(usize, u64)>>>,
}

/// The file's name for an adapter, `None` where wgpu has no pipeline
/// cache for its backend.
pub fn file_name(info: &wgpu::AdapterInfo) -> Option<String> {
    let key = wgpu::util::pipeline_cache_key(info)?;
    let driver = fnv1a([info.driver.as_bytes(), b"\0", info.driver_info.as_bytes(), b"\0", WGPU_VERSION.as_bytes()].concat().as_slice());
    Some(format!("{key}_{driver:016x}.bin"))
}

impl DriverCache {
    /// The cache for `device` (on the adapter `info` describes) under
    /// `folder`, loaded from its file when there is one; `Err` says why
    /// there is none.
    pub fn open(device: &wgpu::Device, info: &wgpu::AdapterInfo, folder: &Path) -> Result<(DriverCache, String), String> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return Err(format!("no pipeline cache on {:?}", info.backend));
        }
        let name = file_name(info).ok_or_else(|| format!("no pipeline cache key for {:?}", info.backend))?;
        let path = folder.join(name);
        let data = std::fs::read(&path).ok().filter(|data| !data.is_empty());
        let Some(data) = data else {
            let cache = create(device, None);
            return Ok((DriverCache { cache, path, on_disk: Arc::default() }, "pipeline cache: none yet (cold)".to_owned()));
        };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let loaded = create(device, Some(&data));
        if let Some(error) = pop_scope(scope) {
            let cache = create(device, None);
            return Ok((DriverCache { cache, path, on_disk: Arc::default() }, format!("pipeline cache: refused ({error}), cold")));
        }
        let status = format!("pipeline cache: {} KiB loaded", data.len() >> 10);
        Ok((DriverCache { cache: loaded, path, on_disk: Arc::new(Mutex::new(Some((data.len(), fnv1a(&data))))) }, status))
    }

    /// The cache, for pipeline descriptors.
    pub fn cache(&self) -> &wgpu::PipelineCache {
        &self.cache
    }

    /// What to write, if the cache's data differs from the file's: the
    /// path and the bytes (taken now, written by the caller, perhaps on
    /// another thread).
    pub fn changed(&self) -> Option<(PathBuf, Vec<u8>)> {
        let data = self.cache.get_data()?;
        let stamp = (data.len(), fnv1a(&data));
        let mut on_disk = self.on_disk.lock().ok()?;
        if *on_disk == Some(stamp) {
            return None;
        }
        *on_disk = Some(stamp);
        Some((self.path.clone(), data))
    }
}

fn create(device: &wgpu::Device, data: Option<&[u8]>) -> wgpu::PipelineCache {
    // SAFETY: `data` is a file this module wrote from `get_data` of a cache
    // for an adapter of the same key (the file's name holds the vendor,
    // device, driver and wgpu's version); wgpu checks its header (magic,
    // version, adapter, driver, size) and, with `fallback`, starts empty on
    // a mismatch it could not have avoided; one it reports is caught by the
    // caller's error scope.
    unsafe { device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor { label: Some("vicegripz pipelines"), data, fallback: true }) }
}

/// Writes `bytes` to `path` through a temporary file beside it and a
/// rename, so a reader never sees half a file.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension(format!("partial-{}", std::process::id()));
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(backend: wgpu::Backend, driver: &str) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo { vendor: 0x10de, device: 0x2d04, driver: driver.into(), driver_info: "1.2.3".into(), ..wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, backend) }
    }

    #[test]
    fn a_file_is_named_per_adapter_and_driver_and_only_on_vulkan() {
        let vulkan = file_name(&adapter(wgpu::Backend::Vulkan, "NVIDIA")).expect("Vulkan has a key");
        assert!(vulkan.starts_with("wgpu_pipeline_cache_vulkan_4318_11524_"), "{vulkan}");
        assert_ne!(Some(vulkan), file_name(&adapter(wgpu::Backend::Vulkan, "other driver")));
        assert_eq!(file_name(&adapter(wgpu::Backend::Gl, "NVIDIA")), None);
        assert_eq!(file_name(&adapter(wgpu::Backend::Metal, "Apple")), None);
    }

    #[test]
    fn a_file_is_replaced_whole() {
        let dir = tempfile::tempdir().expect("temporary folder");
        let path = dir.path().join("deeper").join("cache.bin");
        write_atomically(&path, b"first").expect("written");
        write_atomically(&path, b"second").expect("written again");
        assert_eq!(std::fs::read(&path).expect("read"), b"second");
        let names: Vec<_> = std::fs::read_dir(path.parent().expect("folder")).expect("listed").map(|e| e.expect("entry").file_name()).collect();
        assert_eq!(names, ["cache.bin"]);
    }
}
