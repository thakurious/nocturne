//! Surface configuration helpers shared by windowed games and tools.
//!
//! These functions encode the cross-platform defaults used by Nocturne: an sRGB surface format, a vsync-aware
//! present mode that prefers low-latency modes when vsync is off, and cursor-grab fallbacks for platforms where
//! `Locked` is unsupported (Windows and some Wayland compositors only allow `Confined`).

use winit::window::{Fullscreen, Window};

/// Pick an sRGB surface format when the adapter offers one, otherwise fall back to the first reported format.
/// An empty capability list (an incompatible surface) falls back to `Bgra8UnormSrgb` so callers never panic.
pub fn pick_surface_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    caps.formats
        .iter()
        .copied()
        .find(|f| f.remove_srgb_suffix() != *f)
        .or_else(|| caps.formats.first().copied())
        .unwrap_or(wgpu::TextureFormat::Bgra8UnormSrgb)
}

/// Pick a present mode: vsync always uses `Fifo`; without vsync prefer `Immediate`, then `Mailbox`, then `Fifo`.
pub fn pick_present_mode(caps: &wgpu::SurfaceCapabilities, vsync: bool) -> wgpu::PresentMode {
    use wgpu::PresentMode::*;
    let has = |m| caps.present_modes.contains(&m);
    if vsync {
        Fifo
    } else if has(Immediate) {
        Immediate
    } else if has(Mailbox) {
        Mailbox
    } else {
        Fifo
    }
}

/// Build and apply a surface configuration for `width` x `height`.
///
/// `max_frame_latency` is clamped to at least 1 so wgpu never receives an invalid value; pass 2 for the usual
/// double-buffered feel on every backend.
pub fn configure_surface(
    device: &wgpu::Device,
    adapter: &wgpu::Adapter,
    surface: &wgpu::Surface,
    width: u32,
    height: u32,
    vsync: bool,
    max_frame_latency: u32,
) -> Result<wgpu::SurfaceConfiguration, String> {
    let caps = surface.get_capabilities(adapter);
    let width = width.max(1);
    let height = height.max(1);
    let mut config = surface
        .get_default_config(adapter, width, height)
        .ok_or_else(|| "surface not supported by the adapter".to_string())?;
    config.format = pick_surface_format(&caps);
    config.present_mode = pick_present_mode(&caps, vsync);
    config.width = width;
    config.height = height;
    config.desired_maximum_frame_latency = max_frame_latency.max(1);
    surface.configure(device, &config);
    Ok(config)
}

/// Grab or release the cursor, returning whether the cursor is currently grabbed.
///
/// Grabbing tries `Locked` (raw motion, preferred on macOS/Linux) and falls back to `Confined` (Windows/Web) before
/// hiding the cursor. Releasing always restores normal cursor visibility.
pub fn set_cursor_grab(window: &Window, grab: bool) -> bool {
    use winit::window::CursorGrabMode;
    if grab {
        let ok = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
            .is_ok();
        window.set_cursor_visible(!ok);
        ok
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
        false
    }
}

/// Toggle between borderless fullscreen and a normal window (the usual F11 binding).
pub fn toggle_fullscreen(window: &Window) {
    let fs = if window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) };
    window.set_fullscreen(fs);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(formats: Vec<wgpu::TextureFormat>, present_modes: Vec<wgpu::PresentMode>) -> wgpu::SurfaceCapabilities {
        wgpu::SurfaceCapabilities { formats, present_modes, ..Default::default() }
    }

    #[test]
    fn surface_format_prefers_srgb() {
        let c = caps(vec![wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8UnormSrgb], vec![]);
        assert_eq!(pick_surface_format(&c), wgpu::TextureFormat::Rgba8UnormSrgb);
    }

    #[test]
    fn surface_format_falls_back_to_first_then_default() {
        let c = caps(vec![wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm], vec![]);
        assert_eq!(pick_surface_format(&c), wgpu::TextureFormat::Bgra8Unorm);
        assert_eq!(pick_surface_format(&caps(vec![], vec![])), wgpu::TextureFormat::Bgra8UnormSrgb);
    }

    #[test]
    fn present_mode_respects_vsync_and_preferences() {
        use wgpu::PresentMode::*;
        let all = caps(vec![], vec![Fifo, Mailbox, Immediate]);
        assert_eq!(pick_present_mode(&all, true), Fifo);
        assert_eq!(pick_present_mode(&all, false), Immediate);

        let mailbox = caps(vec![], vec![Mailbox, Fifo]);
        assert_eq!(pick_present_mode(&mailbox, false), Mailbox);

        let fifo_only = caps(vec![], vec![Fifo]);
        assert_eq!(pick_present_mode(&fifo_only, false), Fifo);

        let empty = caps(vec![], vec![]);
        assert_eq!(pick_present_mode(&empty, false), Fifo);
    }
}
