//! The resources a translated program declares, read from its IR, and the
//! bind group layout entries that hold them.
//!
//! The shader lab's layout (its README, "Cache format"): group 0 the root
//! constants (`user_data`), the table views and root views, every buffer a
//! `array<u32>` in storage; group 1 binding 0 the views' strides
//! (`view_info`) where a stride comes from the view; group 2 the
//! descriptor heaps as `binding_array<…, 256>`. The mesh and the pixel
//! program of a pair number their bindings independently, so the pixel
//! program's are moved up by [`PIXEL_BINDINGS`] in every group before
//! the two share one pipeline layout.

use eframe::egui_wgpu::wgpu;
use naga::{AddressSpace, ImageClass, ImageDimension, Module, ScalarKind, TypeInner};

/// What the pixel program's binding numbers are moved up by.
pub const PIXEL_BINDINGS: u32 = 64;

/// The shape of a resource a program binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Buffer { writable: bool },
    Texture { dimension: wgpu::TextureViewDimension, depth: bool, integer: bool, multisampled: bool },
    StorageTexture { dimension: wgpu::TextureViewDimension },
    Sampler { comparison: bool },
}

/// One binding of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub group: u32,
    pub binding: u32,
    pub shape: Shape,
    /// A heap's element count (`binding_array`); `None` for one resource.
    pub count: Option<u32>,
}

fn dimension(dim: ImageDimension, arrayed: bool) -> wgpu::TextureViewDimension {
    match (dim, arrayed) {
        (ImageDimension::D1, _) => wgpu::TextureViewDimension::D1,
        (ImageDimension::D2, false) => wgpu::TextureViewDimension::D2,
        (ImageDimension::D2, true) => wgpu::TextureViewDimension::D2Array,
        (ImageDimension::D3, _) => wgpu::TextureViewDimension::D3,
        (ImageDimension::Cube, false) => wgpu::TextureViewDimension::Cube,
        (ImageDimension::Cube, true) => wgpu::TextureViewDimension::CubeArray,
    }
}

/// The shape of a resource of type `inner` in `space`.
fn shape(module: &Module, inner: &TypeInner, space: AddressSpace) -> Option<Shape> {
    match inner {
        TypeInner::Image { dim, arrayed, class } => Some(match class {
            ImageClass::Sampled { kind, multi } => Shape::Texture { dimension: dimension(*dim, *arrayed), depth: false, integer: *kind != ScalarKind::Float, multisampled: *multi },
            ImageClass::Depth { multi } => Shape::Texture { dimension: dimension(*dim, *arrayed), depth: true, integer: false, multisampled: *multi },
            ImageClass::Storage { .. } => Shape::StorageTexture { dimension: dimension(*dim, *arrayed) },
            ImageClass::External => return None,
        }),
        TypeInner::Sampler { comparison } => Some(Shape::Sampler { comparison: *comparison }),
        TypeInner::BindingArray { base, .. } => shape(module, &module.types[*base].inner, space),
        _ => match space {
            AddressSpace::Storage { access } => Some(Shape::Buffer { writable: access.contains(naga::StorageAccess::STORE) }),
            AddressSpace::Uniform => Some(Shape::Buffer { writable: false }),
            _ => None,
        },
    }
}

/// Every resource binding `module` declares, in binding order.
pub fn slots(module: &Module) -> Result<Vec<Slot>, String> {
    let mut out = Vec::new();
    for (_, global) in module.global_variables.iter() {
        let Some(binding) = &global.binding else { continue };
        let inner = &module.types[global.ty].inner;
        let shape = shape(module, inner, global.space).ok_or_else(|| format!("binding {}/{}: a resource of a kind not emulated", binding.group, binding.binding))?;
        let count = match inner {
            TypeInner::BindingArray { size: naga::ArraySize::Constant(n), .. } => Some(n.get()),
            TypeInner::BindingArray { .. } => return Err("a heap without a size".into()),
            _ => None,
        };
        out.push(Slot { group: binding.group, binding: binding.binding, shape, count });
    }
    out.sort_by_key(|s| (s.group, s.binding));
    Ok(out)
}

/// Moves every binding of `module` up by `by` (its groups kept).
pub fn renumber(module: &mut Module, by: u32) {
    for (_, global) in module.global_variables.iter_mut() {
        if let Some(binding) = &mut global.binding {
            binding.binding += by;
        }
    }
}

/// The layout entry of `slot`, seen by `visibility`; `dynamic` where its
/// buffer is bound at an offset given with each draw.
pub fn layout_entry(slot: &Slot, visibility: wgpu::ShaderStages, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    let ty = match slot.shape {
        Shape::Buffer { writable } => wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: !writable }, has_dynamic_offset: dynamic, min_binding_size: None },
        Shape::Texture { dimension, depth, integer, multisampled } => wgpu::BindingType::Texture {
            sample_type: match (depth, integer) {
                (true, _) => wgpu::TextureSampleType::Depth,
                (false, true) => wgpu::TextureSampleType::Uint,
                (false, false) => wgpu::TextureSampleType::Float { filterable: !multisampled },
            },
            view_dimension: dimension,
            multisampled,
        },
        Shape::StorageTexture { dimension } => wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::ReadWrite, format: wgpu::TextureFormat::R32Float, view_dimension: dimension },
        Shape::Sampler { comparison } => wgpu::BindingType::Sampler(if comparison { wgpu::SamplerBindingType::Comparison } else { wgpu::SamplerBindingType::Filtering }),
    };
    wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: slot.count.and_then(std::num::NonZeroU32::new) }
}
