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
    /// A storage texture: its dimension, and its format and access as the
    /// program declares them (`None`: a format the emulation does not map).
    StorageTexture { dimension: wgpu::TextureViewDimension, format: Option<wgpu::TextureFormat>, access: wgpu::StorageTextureAccess },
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

/// The wgpu format of a storage texture's declared format (those the
/// translations declare: the lab's placeholder is rgba32float).
fn storage_format(format: naga::StorageFormat) -> Option<wgpu::TextureFormat> {
    use naga::StorageFormat as S;
    use wgpu::TextureFormat as T;
    Some(match format {
        S::Rgba32Float => T::Rgba32Float,
        S::Rgba16Float => T::Rgba16Float,
        S::Rgba8Unorm => T::Rgba8Unorm,
        S::R32Float => T::R32Float,
        S::R32Uint => T::R32Uint,
        S::R32Sint => T::R32Sint,
        S::Rg32Float => T::Rg32Float,
        S::Rgba32Uint => T::Rgba32Uint,
        _ => return None,
    })
}

fn storage_access(access: naga::StorageAccess) -> wgpu::StorageTextureAccess {
    let (load, store) = (access.contains(naga::StorageAccess::LOAD), access.contains(naga::StorageAccess::STORE));
    match (load, store) {
        (true, true) => wgpu::StorageTextureAccess::ReadWrite,
        (true, false) => wgpu::StorageTextureAccess::ReadOnly,
        _ => wgpu::StorageTextureAccess::WriteOnly,
    }
}

/// The shape of a resource of type `inner` in `space`.
fn shape(module: &Module, inner: &TypeInner, space: AddressSpace) -> Option<Shape> {
    match inner {
        TypeInner::Image { dim, arrayed, class } => Some(match class {
            ImageClass::Sampled { kind, multi } => Shape::Texture { dimension: dimension(*dim, *arrayed), depth: false, integer: *kind != ScalarKind::Float, multisampled: *multi },
            ImageClass::Depth { multi } => Shape::Texture { dimension: dimension(*dim, *arrayed), depth: true, integer: false, multisampled: *multi },
            ImageClass::Storage { format, access } => Shape::StorageTexture { dimension: dimension(*dim, *arrayed), format: storage_format(*format), access: storage_access(*access) },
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

/// Elements a texture or buffer heap keeps (`shrink_heaps`): a material's
/// heap is indexed by its table places through the word table
/// (`emulate.rs`), a few of them.
pub const HEAP_TEXTURES: u32 = 16;
/// Elements a sampler heap keeps: the pixel programs read fixed elements
/// (33, 37 and 41 seen).
pub const HEAP_SAMPLERS: u32 = 64;

/// Cuts every heap (`binding_array`) of `module` down to
/// [`HEAP_TEXTURES`] elements ([`HEAP_SAMPLERS`] for samplers): heaps of
/// the console's 256 in every material's bind group cost the driver more
/// descriptors than it has room for (the World view ran out of memory).
pub fn shrink_heaps(module: &mut Module) {
    let handles: Vec<naga::Handle<naga::GlobalVariable>> = module.global_variables.iter().map(|(h, _)| h).collect();
    for handle in handles {
        let ty = module.global_variables[handle].ty;
        let TypeInner::BindingArray { base, size: naga::ArraySize::Constant(n) } = module.types[ty].inner else { continue };
        let keep = if matches!(module.types[base].inner, TypeInner::Sampler { .. }) { HEAP_SAMPLERS } else { HEAP_TEXTURES };
        let Some(size) = std::num::NonZeroU32::new(keep).filter(|&k| k < n) else { continue };
        let shorter = naga::Type { name: module.types[ty].name.clone(), inner: TypeInner::BindingArray { base, size: naga::ArraySize::Constant(size) } };
        let span = module.types.get_span(ty);
        module.global_variables[handle].ty = module.types.insert(shorter, span);
    }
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
        Shape::StorageTexture { dimension, format, access } => wgpu::BindingType::StorageTexture { access, format: format.unwrap_or(wgpu::TextureFormat::Rgba32Float), view_dimension: dimension },
        Shape::Sampler { comparison } => wgpu::BindingType::Sampler(if comparison { wgpu::SamplerBindingType::Comparison } else { wgpu::SamplerBindingType::Filtering }),
    };
    wgpu::BindGroupLayoutEntry { binding: slot.binding, visibility, ty, count: slot.count.and_then(std::num::NonZeroU32::new) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_heaps_are_cut_short() {
        let source = "enable wgpu_binding_array; @group(2) @binding(0) var heap: binding_array<texture_2d<f32>, 256>; @group(2) @binding(1) var few: binding_array<texture_2d<f32>, 4>; @group(2) @binding(2) var samplers: binding_array<sampler, 256>; @fragment fn main() -> @location(0) vec4<f32> { return textureSample(heap[1], samplers[41], vec2<f32>(0.0)) + textureLoad(few[1], vec2<i32>(0), 0); }";
        let mut module = naga::front::wgsl::parse_str(source).unwrap();
        shrink_heaps(&mut module);
        let counts: Vec<Option<u32>> = slots(&module).unwrap().iter().map(|s| s.count).collect();
        assert_eq!(counts, [Some(HEAP_TEXTURES), Some(4), Some(HEAP_SAMPLERS)]);
    }
}
