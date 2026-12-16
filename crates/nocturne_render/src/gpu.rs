//! GPU bootstrap: instance, adapter, device, queue, and the uncaptured-error policy.
//!
//! Works headless (no surface) or surface-compatible across Linux (Vulkan), Windows (DX12/Vulkan) and macOS
//! (Metal) via `wgpu::Backends::PRIMARY`; set `NOCTURNE_BACKEND=vulkan|dx12|metal|primary` to force one backend.
//! Requests optional features (`TIMESTAMP_QUERY`, `TEXTURE_COMPRESSION_BC`, `MULTI_DRAW_INDIRECT_COUNT`,
//! `SHADER_F16`) only when the adapter supports them, and reports what was enabled in [`GpuCapabilities`].
//! Informed by: no guide (wgpu 31 sources were read directly).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// What the device was actually created with, so passes can pick a fallback path per backend/hardware.
#[derive(Clone, Copy, Debug)]
pub struct GpuCapabilities {
    /// The backend the adapter was selected on (Vulkan, DX12, Metal, ...).
    pub backend: wgpu::Backend,
    /// True when timestamp queries are enabled for pass timing.
    pub timestamps: bool,
    /// True when BC texture compression is enabled for material textures.
    pub bc_textures: bool,
    /// True when `MULTI_DRAW_INDIRECT_COUNT` was requested (native multi-draw).
    pub multi_draw_indirect: bool,
    /// True when `SHADER_F16` was requested (native f16 shader math).
    pub shader_f16: bool,
}

/// Everything the renderer needs from the GPU. Cheap to move; `Device`/`Queue` are internally ref-counted.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    /// True when pass timing via timestamp queries is available.
    pub timestamps: bool,
    /// Nanoseconds per timestamp tick.
    pub timestamp_period_ns: f32,
    /// Number of wgpu validation/internal errors seen so far (only non-zero in lenient mode).
    pub error_count: Arc<AtomicU32>,
    /// True when the device was created with `TEXTURE_COMPRESSION_BC` (material textures use BC7/BC5).
    /// Set `NOCTURNE_NO_BC=1` to force the uncompressed fallback.
    pub bc_textures: bool,
    /// Queryable summary of the selected backend and optional features.
    pub caps: GpuCapabilities,
}

impl Gpu {
    pub fn errors(&self) -> u32 {
        self.error_count.load(Ordering::Relaxed)
    }
}

fn parse_backends(value: Option<&str>) -> wgpu::Backends {
    let lowered = value.map(|s| s.trim().to_ascii_lowercase());
    match lowered.as_deref() {
        Some("vulkan") => wgpu::Backends::VULKAN,
        Some("dx12") => wgpu::Backends::DX12,
        Some("metal") => wgpu::Backends::METAL,
        Some("primary") | Some("") | None => wgpu::Backends::PRIMARY,
        Some(other) => {
            eprintln!("[nocturne_render] unknown NOCTURNE_BACKEND '{other}'; using primary backends");
            wgpu::Backends::PRIMARY
        }
    }
}

/// Resolve the backend mask: `PRIMARY` (Vulkan on Linux, DX12/Vulkan on Windows, Metal on macOS) by default,
/// avoiding broken OpenGL probes; `NOCTURNE_BACKEND` may pin one backend for debugging.
fn selected_backends() -> wgpu::Backends {
    parse_backends(std::env::var("NOCTURNE_BACKEND").ok().as_deref())
}

/// Create the wgpu instance. Call this first when a window surface is needed, then create the surface
/// from it and pass both to [`create_device_with`].
pub fn create_instance() -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = selected_backends();
    desc.flags = wgpu::InstanceFlags::default();
    wgpu::Instance::new(desc)
}

/// Headless (or surface-less) device creation. Windowed callers use [`create_instance`] +
/// [`create_device_with`] because a surface has to be created from the same instance as the adapter.
pub fn create_device(compatible_surface: Option<&wgpu::Surface>) -> Result<Gpu, String> {
    create_device_with(create_instance(), compatible_surface)
}

pub fn create_device_with(
    instance: wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface>,
) -> Result<Gpu, String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        force_fallback_adapter: false,
        compatible_surface,
        apply_limit_buckets: false,
    }))
    .map_err(|e| format!("no suitable adapter found: {e}"))?;
    let info = adapter.get_info();
    eprintln!("[nocturne_render] adapter: {} ({:?}, backend {:?}, driver {})", info.name, info.device_type, info.backend, info.driver);

    let supported = adapter.features();
    let mut features = wgpu::Features::empty();
    let mut timestamps = false;
    // Pass timing uses encoder-level `write_timestamp` between passes, which needs both features.
    if supported.contains(wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS) {
        features |= wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        timestamps = true;
    }
    // Block-compressed material textures (BC7/BC5): required for the compressed path, optional otherwise.
    let mut bc_textures = false;
    if supported.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) && std::env::var_os("NOCTURNE_NO_BC").is_none() {
        features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        bc_textures = true;
    } else {
        eprintln!("[nocturne_render] BC texture compression unavailable or disabled: using uncompressed material textures");
    }
    // Optional native multi-draw and f16 shader math: only requested when the adapter reports them, so Metal and
    // older integrated GPUs still create a device and fall back cleanly.
    let mut multi_draw_indirect = false;
    if supported.contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT) {
        features |= wgpu::Features::MULTI_DRAW_INDIRECT_COUNT;
        multi_draw_indirect = true;
    }
    let mut shader_f16 = false;
    if supported.contains(wgpu::Features::SHADER_F16) {
        features |= wgpu::Features::SHADER_F16;
        shader_f16 = true;
    }
    let limits = wgpu::Limits::default();

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("nocturne device"),
        required_features: features,
        required_limits: limits,
        ..Default::default()
    }))
    .map_err(|e| format!("request_device failed: {e}"))?;

    let error_count = Arc::new(AtomicU32::new(0));
    let lenient = std::env::var_os("NOCTURNE_WGPU_LENIENT").is_some();
    {
        let count = error_count.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            count.fetch_add(1, Ordering::Relaxed);
            eprintln!("[nocturne_render] WGPU ERROR: {e}");
            if !lenient {
                // Validation errors are bugs. Fail loudly (tests, captures and benches must never hide them).
                panic!("wgpu uncaptured error: {e}");
            }
        }));
    }
    let timestamp_period_ns = queue.get_timestamp_period();
    if !timestamps {
        eprintln!("[nocturne_render] timestamp queries unavailable: GPU pass timings will read 0");
    }
    let caps = GpuCapabilities {
        backend: info.backend,
        timestamps,
        bc_textures,
        multi_draw_indirect,
        shader_f16,
    };
    eprintln!(
        "[nocturne_render] capabilities: backend {:?}, timestamps {}, bc_textures {}, multi_draw_indirect {}, shader_f16 {}",
        caps.backend, caps.timestamps, caps.bc_textures, caps.multi_draw_indirect, caps.shader_f16
    );
    Ok(Gpu { instance, adapter, device, queue, info, timestamps, timestamp_period_ns, error_count, bc_textures, caps })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_derive_copy_and_debug() {
        let caps = GpuCapabilities {
            backend: wgpu::Backend::Vulkan,
            timestamps: true,
            bc_textures: true,
            multi_draw_indirect: false,
            shader_f16: true,
        };
        let copy = caps;
        assert_eq!(format!("{copy:?}").contains("Vulkan"), true);
        assert_eq!(copy.backend, caps.backend);
    }

    #[test]
    fn backend_selection_supports_primary_and_overrides() {
        assert_eq!(parse_backends(None), wgpu::Backends::PRIMARY);
        assert_eq!(parse_backends(Some("primary")), wgpu::Backends::PRIMARY);
        assert_eq!(parse_backends(Some(" Metal ")), wgpu::Backends::METAL);
        assert_eq!(parse_backends(Some("vulkan")), wgpu::Backends::VULKAN);
        assert_eq!(parse_backends(Some("dx12")), wgpu::Backends::DX12);
        assert_eq!(parse_backends(Some("nonsense")), wgpu::Backends::PRIMARY);
    }
}
