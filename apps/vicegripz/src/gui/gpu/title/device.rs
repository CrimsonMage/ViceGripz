//! The device the title's programs need: mesh shaders (wgpu's
//! experimental feature, Vulkan here), descriptor heaps as binding arrays
//! indexed per pixel, subgroup operations, and the adapter's own limits
//! (a translated program binds more storage buffers than wgpu's defaults
//! allow). Asked for only by the title-shader path; the WGSL renderer's
//! device is unchanged.

use eframe::egui_wgpu::wgpu;

/// The features the translated programs use (those the adapter has).
pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features()
        & (wgpu::Features::EXPERIMENTAL_MESH_SHADER
            | wgpu::Features::SUBGROUP
            | wgpu::Features::SUBGROUP_VERTEX
            | wgpu::Features::TEXTURE_BINDING_ARRAY
            | wgpu::Features::BUFFER_BINDING_ARRAY
            | wgpu::Features::STORAGE_RESOURCE_BINDING_ARRAY
            | wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY
            | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | wgpu::Features::STORAGE_TEXTURE_ARRAY_NON_UNIFORM_INDEXING
            | wgpu::Features::VERTEX_WRITABLE_STORAGE
            | wgpu::Features::TEXTURE_ATOMIC
            | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
            | wgpu::Features::PIPELINE_CACHE
            | wgpu::Features::TIMESTAMP_QUERY)
}

/// The features without which no translated mesh draw is made.
pub const NEEDED: wgpu::Features = wgpu::Features::EXPERIMENTAL_MESH_SHADER
    .union(wgpu::Features::TEXTURE_BINDING_ARRAY)
    .union(wgpu::Features::BUFFER_BINDING_ARRAY)
    .union(wgpu::Features::STORAGE_RESOURCE_BINDING_ARRAY)
    .union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING)
    .union(wgpu::Features::SUBGROUP);

/// The device descriptor for the title-shader path: its features and the
/// adapter's limits.
pub fn descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor {
        label: Some("vicegripz title shaders"),
        required_features: wanted_features(adapter),
        required_limits: adapter.limits(),
        // SAFETY: (of the token, not of memory) mesh shaders are wgpu's
        // experimental feature; asked for only on this path, which says in
        // its report that its output is experimental.
        experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        ..Default::default()
    }
}

/// A device of its own, without a window: the first adapter wgpu picks
/// for high performance.
pub fn offscreen() -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).map_err(|e| e.to_string())?;
    let missing = NEEDED - adapter.features();
    if !missing.is_empty() {
        return Err(format!("the adapter lacks {missing:?}"));
    }
    let (device, queue) = block_on(adapter.request_device(&descriptor(&adapter))).map_err(|e| e.to_string())?;
    Ok((adapter, device, queue))
}

/// Runs a future that wgpu completes without a runtime (its native
/// requests resolve at once, or after the device is polled).
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    let mut future = std::pin::pin!(future);
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}
