//! nocturne_render: the wgpu renderer. Takes a `RenderFrame` description, draws it. Read README.md first.
//!
//! The renderer does not own the window: the game creates a surface and hands a target view per frame;
//! headless modes call `render_to_rgba8`.

pub mod bcn;
pub mod atmo_noise;
pub mod atmosphere;
pub mod culling;
pub mod drs;
pub mod exposure;
pub mod gi;
pub mod globals;
pub mod gpu;
pub mod impostor;
pub mod layouts;
pub mod lighting;
pub mod lod;
pub mod math;
pub mod passes;
pub mod reflection_probe;
pub mod renderer;
pub mod resources;
pub mod settings;
pub mod shader;
pub mod skinning; // W7-1A: GPU dual-quaternion skinning + ribbon trails
pub mod targets;
pub mod timing;
pub mod types;
pub mod water; // W4-W1: CPU wave model and GPU band tiles
pub mod weather; // W6-4: dynamic weather state, presets and ground-track stamps
pub use water::{Wave, WaveSet}; // W4-W1
pub use weather::{GroundTrackStamp, WeatherPreset, WeatherState}; // W6-4
pub use nocturne_core::Aabb;

pub use gi::{mean_albedo, GiSource};
pub use impostor::{ImpostorBakePart, ImpostorDesc, ImpostorId, ImpostorInstance, ImpostorMeta};
pub use nocturne_trace;
pub use gpu::{create_device, create_device_with, create_instance, Gpu, GpuCapabilities};
pub use reflection_probe::ReflectionProbeDesc;
pub use renderer::{FrameStats, Renderer};
pub use resources::{DynamicMeshPool, DynamicMeshPoolStats, ImportedMaterialDesc};
pub use settings::{ColorGrade, ColorLutPreset, DebugView, Level, MaterialSettings, PostSettings, QualityPreset, RenderSettings, ShadowSettings, Tonemapper, Upscaler, COLOR_LUT_BYTES, COLOR_LUT_SIZE};
pub use skinning::{DualQuatGpu, SkinnedInstance, SkinnedMeshData, SkinnedMeshId, TrailRibbon, TrailVertex}; // W7-1A
pub use timing::{pass_names, PassStat};
pub use types::*;
pub use wgpu;
