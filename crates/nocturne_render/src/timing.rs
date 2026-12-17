//! Per-pass CPU + GPU timing. GPU time comes from encoder-level timestamp queries written between passes,
//! resolved into a small ring of readback buffers and mapped asynchronously (results are a few frames latent),
//! or read the same frame when `sync` is requested (benchmarks).
//!
//! Guide: `scripted-flight-benchmark--noniv-atlantis` (GPU samples enter a separate stream only when a new
//! completed query arrives; missing timestamps are reported as unavailable, not as zero).
//!
//! Usage inside the renderer (the whole per-pass glue):
//! ```ignore
//! let s = timer.begin(&mut enc, pass_names::FORWARD);
//! forward.record(..);
//! timer.end(&mut enc, s);
//! ```

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Stable pass names used in `FrameStats::passes` and the bench JSON.
pub mod pass_names {
    pub const CULL: &str = "cull_sort_upload";
    pub const SHADOWS: &str = "shadows";
    pub const PREPASS: &str = "prepass";
    pub const GTAO: &str = "gtao";
    pub const CLUSTERS: &str = "clusters";
    pub const ATMOSPHERE: &str = "atmosphere";
    pub const FORWARD: &str = "forward";
    pub const GRASS: &str = "grass";
    pub const IMPOSTORS: &str = "impostors";
    pub const WATER: &str = "water";
    pub const SKY: &str = "sky_fog";
    pub const CLOUDS: &str = "clouds";
    pub const SHAFTS: &str = "shafts";
    pub const VOLUMETRIC_FOG: &str = "volumetric_fog";
    pub const TRANSPARENT: &str = "transparent";
    pub const WEATHER: &str = "weather";
    pub const TRACKS: &str = "tracks";
    pub const TRAILS: &str = "trails"; // W7-1A blade/claw ribbon trails
    pub const HIZ: &str = "hiz"; // W9-B1 reverse-Z Hi-Z depth pyramid
    pub const SSR: &str = "ssr"; // W8-4A/W9-B1 Hi-Z screen-space reflections
    pub const TAA: &str = "taa";
    pub const BLOOM: &str = "bloom_meter";
    pub const POST: &str = "post";
    pub const UI: &str = "ui";
}

pub const MAX_SCOPES: usize = 32;
const RING: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassStat {
    pub name: &'static str,
    pub cpu_ms: f32,
    /// None when timestamps are unsupported or no result has arrived yet.
    pub gpu_ms: Option<f32>,
}

struct Scope {
    name: &'static str,
    start: Instant,
    cpu_ms: f32,
}

struct Slot {
    buf: wgpu::Buffer,
    state: Arc<AtomicU8>, // 0 free, 1 mapping requested, 2 ready
    names: Vec<&'static str>,
    queries: u32,
}

pub struct PassTimer {
    enabled: bool,
    period_ns: f32,
    qs: Option<wgpu::QuerySet>,
    resolve: Option<wgpu::Buffer>,
    ring: Vec<Slot>,
    cur: Option<usize>,
    next_slot: usize,
    scopes: Vec<Scope>,
    cpu_only: Vec<(&'static str, f32)>,
    /// Latest completed GPU timings by pass name, plus the whole-frame GPU span.
    pub last_gpu: Vec<(&'static str, f32)>,
    pub last_gpu_total: Option<f32>,
}

impl PassTimer {
    pub fn new(device: &wgpu::Device, enabled: bool, period_ns: f32) -> Self {
        let (qs, resolve, ring) = if enabled {
            let n = (MAX_SCOPES * 2) as u32;
            let qs = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("pass timestamps"), ty: wgpu::QueryType::Timestamp, count: n });
            let resolve = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size: n as u64 * 8,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let ring = (0..RING)
                .map(|_| Slot {
                    buf: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("timestamp readback"),
                        size: n as u64 * 8,
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    state: Arc::new(AtomicU8::new(0)),
                    names: Vec::with_capacity(MAX_SCOPES),
                    queries: 0,
                })
                .collect();
            (Some(qs), Some(resolve), ring)
        } else {
            (None, None, Vec::new())
        };
        Self { enabled, period_ns, qs, resolve, ring, cur: None, next_slot: 0, scopes: Vec::with_capacity(MAX_SCOPES), cpu_only: Vec::new(), last_gpu: Vec::new(), last_gpu_total: None }
    }

    pub fn gpu_enabled(&self) -> bool {
        self.enabled
    }

    pub fn begin_frame(&mut self) {
        self.scopes.clear();
        self.cpu_only.clear();
        // Pick a free ring slot for this frame's readback (None = skip GPU timing this frame).
        self.cur = None;
        if self.enabled {
            for k in 0..RING {
                let i = (self.next_slot + k) % RING;
                if self.ring[i].state.load(Ordering::Acquire) == 0 {
                    self.cur = Some(i);
                    break;
                }
            }
        }
    }

    pub fn begin(&mut self, enc: &mut wgpu::CommandEncoder, name: &'static str) -> usize {
        let id = self.scopes.len();
        if id >= MAX_SCOPES {
            return usize::MAX;
        }
        if let (Some(qs), Some(_)) = (&self.qs, self.cur) {
            enc.write_timestamp(qs, (id * 2) as u32);
        }
        self.scopes.push(Scope { name, start: Instant::now(), cpu_ms: 0.0 });
        id
    }

    pub fn end(&mut self, enc: &mut wgpu::CommandEncoder, id: usize) {
        if id >= self.scopes.len() {
            return;
        }
        if let (Some(qs), Some(_)) = (&self.qs, self.cur) {
            enc.write_timestamp(qs, (id * 2 + 1) as u32);
        }
        let s = &mut self.scopes[id];
        s.cpu_ms = s.start.elapsed().as_secs_f32() * 1000.0;
    }

    /// Record a CPU-only scope (work that is not GPU commands, e.g. culling).
    pub fn cpu_scope(&mut self, name: &'static str, ms: f32) {
        self.cpu_only.push((name, ms));
    }

    /// Resolve this frame's queries into the readback slot. Call after the last scope, before `encoder.finish()`.
    pub fn finish(&mut self, enc: &mut wgpu::CommandEncoder) {
        let (Some(qs), Some(res), Some(i)) = (&self.qs, &self.resolve, self.cur) else { return };
        let n = (self.scopes.len() * 2) as u32;
        if n == 0 {
            self.cur = None;
            return;
        }
        enc.resolve_query_set(qs, 0..n, res, 0);
        enc.copy_buffer_to_buffer(res, 0, &self.ring[i].buf, 0, n as u64 * 8);
        let slot = &mut self.ring[i];
        slot.names.clear();
        for s in &self.scopes {
            slot.names.push(s.name);
        }
        slot.queries = n;
    }

    /// Call after `queue.submit`. Requests the async map; with `sync` waits and reads it immediately.
    pub fn after_submit(&mut self, device: &wgpu::Device, sync: bool) {
        if let Some(i) = self.cur.take() {
            if self.ring[i].queries == 0 {
                return;
            }
            let state = self.ring[i].state.clone();
            state.store(1, Ordering::Release);
            let st2 = state.clone();
            self.ring[i].buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                st2.store(if r.is_ok() { 2 } else { 0 }, Ordering::Release);
            });
            self.next_slot = (i + 1) % RING;
        }
        let _ = device.poll(if sync { wgpu::PollType::wait_indefinitely() } else { wgpu::PollType::Poll });
        self.collect();
    }

    fn collect(&mut self) {
        let period = self.period_ns;
        let mut newest: Option<(usize, Vec<(&'static str, f32)>, f32)> = None;
        for i in 0..self.ring.len() {
            if self.ring[i].state.load(Ordering::Acquire) != 2 {
                continue;
            }
            let slot = &self.ring[i];
            let mut v = Vec::with_capacity(slot.names.len());
            let mut first = u64::MAX;
            let mut last = 0u64;
            {
                let data = slot.buf.slice(..(slot.queries as u64 * 8)).get_mapped_range().unwrap();
                let ts: &[u64] = bytemuck::cast_slice(&data);
                for (k, name) in slot.names.iter().enumerate() {
                    let (a, b) = (ts[k * 2], ts[k * 2 + 1]);
                    first = first.min(a);
                    last = last.max(b);
                    v.push((*name, b.wrapping_sub(a) as f32 * period * 1.0e-6));
                }
            }
            let span = if first != u64::MAX { last.wrapping_sub(first) as f32 * period * 1.0e-6 } else { 0.0 };
            self.ring[i].buf.unmap();
            self.ring[i].state.store(0, Ordering::Release);
            // Slots complete in order, so the last one visited per call is the newest in practice.
            newest = Some((i, v, span));
        }
        if let Some((_, v, span)) = newest {
            self.last_gpu = v;
            self.last_gpu_total = Some(span);
        }
    }

    /// This frame's CPU scope times merged with the latest known GPU times.
    pub fn stats(&self) -> Vec<PassStat> {
        self.scopes
            .iter()
            .map(|s| PassStat {
                name: s.name,
                cpu_ms: s.cpu_ms,
                gpu_ms: self.last_gpu.iter().find(|(n, _)| *n == s.name).map(|(_, g)| *g),
            })
            .chain(self.cpu_only.iter().map(|(n, ms)| PassStat { name: n, cpu_ms: *ms, gpu_ms: None }))
            .collect()
    }
}
