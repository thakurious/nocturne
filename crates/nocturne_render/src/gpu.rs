//! GPU bootstrap: instance, adapter, device, queue, and the uncaptured-error policy.
//!
//! Works headless (no surface) or surface-compatible. Requests `TIMESTAMP_QUERY` (+ the
//! inside-encoders variant) when the adapter has them and degrades gracefully when it does not.
//! Informed by: no guide (wgpu 31 sources were read directly).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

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
}

impl Gpu {
    pub fn errors(&self) -> u32 {
        self.error_count.load(Ordering::Relaxed)
    }
}

/// Create the wgpu instance. Call this first when a window surface is needed, then create the surface
/// from it and pass both to [`create_device_with`].
pub fn create_instance() -> wgpu::Instance {
    // Vulkan only: this is the target stack and avoids probing GL drivers on startup.
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::VULKAN;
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
    .map_err(|e| format!("no suitable Vulkan adapter found: {e}"))?;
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
    Ok(Gpu { instance, adapter, device, queue, info, timestamps, timestamp_period_ns, error_count, bc_textures })
}
