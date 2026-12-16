//! Swept blade-arc hitboxes and Catmull-Rom blade trail ribbon mesh builder.

use nocturne_core::Vec3;

/// One sub-stepped swept blade segment between two recorded frames. The quad is
/// `(base_start, base_end, tip_end, tip_start)`; fast swings are sub-divided so
/// they never tunnel through an enemy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweptHitSegment {
    pub base_start: Vec3,
    pub base_end: Vec3,
    pub tip_start: Vec3,
    pub tip_end: Vec3,
    pub time_s: f32,
    pub intensity: f32,
}

/// One recorded blade sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BladeSample {
    pub base: Vec3,
    pub tip: Vec3,
    pub time_s: f32,
    pub intensity: f32,
}

/// Mesh ready to be uploaded as a `nocturne_render::TrailRibbon`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BladeTrailMesh {
    pub positions: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub additive: bool,
}

impl BladeTrailMesh {
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty() || self.indices.is_empty()
    }

    /// All attribute arrays have consistent lengths and finite values.
    pub fn is_consistent(&self) -> bool {
        let n = self.positions.len();
        n == self.colors.len()
            && n == self.uvs.len()
            && self.indices.len() % 3 == 0
            && self.indices.iter().all(|&i| (i as usize) < n)
            && self.positions.iter().all(|p| p.iter().all(|c| c.is_finite()))
            && self.colors.iter().all(|c| c.iter().all(|v| v.is_finite()))
            && self.uvs.iter().all(|u| u.iter().all(|v| v.is_finite()))
    }
}

/// Records blade base/tip world positions during `HitboxActive` windows,
/// builds sub-stepped swept hit segments and a smooth Catmull-Rom ribbon.
#[derive(Clone, Debug)]
pub struct SweptWeaponTracker {
    pub max_history: usize,
    pub substeps: usize,
    pub trail_lifetime_s: f32,
    pub alpha_decay: f32,
    pub color: [f32; 3],
    pub additive: bool,
    pub history: Vec<BladeSample>,
    pub hit_segments: Vec<SweptHitSegment>,
    prev_sample: Option<BladeSample>,
    window_active: bool,
}

impl SweptWeaponTracker {
    pub fn new(color: [f32; 3]) -> Self {
        Self {
            max_history: 32,
            substeps: 6,
            trail_lifetime_s: 0.28,
            alpha_decay: 7.5,
            color,
            additive: true,
            history: Vec::new(),
            hit_segments: Vec::new(),
            prev_sample: None,
            window_active: false,
        }
    }

    pub fn with_substeps(mut self, substeps: usize) -> Self {
        self.substeps = substeps.max(1);
        self
    }

    pub fn with_history(mut self, max_history: usize, lifetime_s: f32) -> Self {
        self.max_history = max_history.max(2);
        self.trail_lifetime_s = lifetime_s.max(0.01);
        self
    }

    pub fn begin_window(&mut self) {
        self.window_active = true;
        self.prev_sample = None;
        self.hit_segments.clear();
    }

    pub fn end_window(&mut self) {
        self.window_active = false;
        self.prev_sample = None;
    }

    pub fn is_window_active(&self) -> bool {
        self.window_active
    }

    pub fn clear(&mut self) {
        self.history.clear();
        self.hit_segments.clear();
        self.prev_sample = None;
        self.window_active = false;
    }

    /// Push one frame of blade socket world positions. Call every frame while
    /// the attack plays; `active` reflects the current `HitboxActive` notify.
    /// Returns the number of swept sub-segments created this frame.
    pub fn push_frame(
        &mut self,
        base: Vec3,
        tip: Vec3,
        time_s: f32,
        active: bool,
        intensity: f32,
    ) -> usize {
        let sample = BladeSample { base, tip, time_s, intensity: intensity.max(0.0) };
        if !base.is_finite() || !tip.is_finite() {
            return 0;
        }
        if active && !self.window_active {
            self.begin_window();
        } else if !active && self.window_active {
            self.end_window();
        }
        // Record trail history even slightly outside hitbox for a smooth fade.
        let same_frame = self.history.last().map(|s| s.time_s == time_s).unwrap_or(false);
        if same_frame {
            if let Some(last) = self.history.last_mut() {
                last.base = base;
                last.tip = tip;
                last.intensity = intensity.max(0.0);
            }
        } else {
            self.history.push(sample);
            if self.history.len() > self.max_history {
                let drop = self.history.len() - self.max_history;
                self.history.drain(0..drop);
            }
        }
        // Prune expired history by time except keep at least the newest 2.
        if let Some(newest) = self.history.last().map(|s| s.time_s) {
            let mut keep_from = 0;
            while self.history.len().saturating_sub(keep_from) > 2
                && newest - self.history[keep_from].time_s > self.trail_lifetime_s * 1.6
            {
                keep_from += 1;
            }
            if keep_from > 0 {
                self.history.drain(0..keep_from);
            }
        }
        let mut created = 0;
        if active {
            if let Some(prev) = self.prev_sample {
                let steps = self.substeps.max(1);
                let sweep = prev.base.distance(base) + prev.tip.distance(tip);
                let steps = if sweep > 0.8 { (steps * 2).min(32) } else { steps };
                for k in 0..steps {
                    let u0 = k as f32 / steps as f32;
                    let u1 = (k + 1) as f32 / steps as f32;
                    let b0 = prev.base.lerp(base, u0);
                    let t0 = prev.tip.lerp(tip, u0);
                    let b1 = prev.base.lerp(base, u1);
                    let t1 = prev.tip.lerp(tip, u1);
                    let seg = SweptHitSegment {
                        base_start: b0,
                        base_end: b1,
                        tip_start: t0,
                        tip_end: t1,
                        time_s: prev.time_s + (time_s - prev.time_s) * u0,
                        intensity: intensity.max(prev.intensity),
                    };
                    self.hit_segments.push(seg);
                    if self.hit_segments.len() > 512 {
                        let drop = self.hit_segments.len() - 512;
                        self.hit_segments.drain(0..drop);
                    }
                    created += 1;
                }
            }
            self.prev_sample = Some(sample);
        } else {
            self.prev_sample = None;
        }
        created
    }

    /// Build the Catmull-Rom ribbon mesh from recorded history.
    pub fn build_trail_mesh(&self, now_s: f32) -> BladeTrailMesh {
        let samples: Vec<BladeSample> = self
            .history
            .iter()
            .copied()
            .filter(|s| now_s - s.time_s <= self.trail_lifetime_s * 1.6)
            .collect();
        if samples.len() < 2 {
            return BladeTrailMesh { additive: self.additive, ..Default::default() };
        }
        let sub = 3usize;
        let mut ring: Vec<(Vec3, Vec3, f32, f32)> = Vec::new();
        for i in 0..samples.len() - 1 {
            let p0 = samples[i.saturating_sub(1)];
            let p1 = samples[i];
            let p2 = samples[i + 1];
            let p3 = samples[(i + 2).min(samples.len() - 1)];
            for k in 0..sub {
                let u = k as f32 / sub as f32;
                let base = catmull_rom(p0.base, p1.base, p2.base, p3.base, u);
                let tip = catmull_rom(p0.tip, p1.tip, p2.tip, p3.tip, u);
                let time = p1.time_s + (p2.time_s - p1.time_s) * u;
                let intensity = p1.intensity + (p2.intensity - p1.intensity) * u;
                ring.push((base, tip, time, intensity));
            }
        }
        let last = samples[samples.len() - 1];
        ring.push((last.base, last.tip, last.time_s, last.intensity));
        let n = ring.len();
        let mut mesh = BladeTrailMesh { additive: self.additive, ..Default::default() };
        mesh.positions.reserve(n * 2);
        mesh.colors.reserve(n * 2);
        mesh.uvs.reserve(n * 2);
        mesh.indices.reserve((n - 1) * 6);
        let total_span = self.trail_lifetime_s.max(1e-3);
        for (i, (base, tip, time, intensity)) in ring.iter().enumerate() {
            let age = (now_s - *time).max(0.0);
            let life = (1.0 - age / total_span).clamp(0.0, 1.0);
            let alpha = (-self.alpha_decay * age).exp() * intensity.clamp(0.0, 2.0) * life;
            // Width taper across age: the blade itself is at base->tip, but the
            // ribbon narrows toward the oldest trailing edge.
            let taper = 0.55 + 0.45 * life;
            let mid = (*base + *tip) * 0.5;
            let width_dir = (*tip - *base) * 0.5 * taper;
            let b = mid - width_dir;
            let t = mid + width_dir;
            let u_coord = i as f32 / (n - 1).max(1) as f32;
            mesh.positions.push([b.x, b.y, b.z]);
            mesh.positions.push([t.x, t.y, t.z]);
            mesh.colors.push([self.color[0], self.color[1], self.color[2], alpha]);
            mesh.colors.push([self.color[0], self.color[1], self.color[2], alpha]);
            mesh.uvs.push([u_coord, 0.0]);
            mesh.uvs.push([u_coord, 1.0]);
        }
        for i in 0..n - 1 {
            let i0 = (i * 2) as u32;
            let i1 = i0 + 1;
            let i2 = i0 + 2;
            let i3 = i0 + 3;
            mesh.indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
        }
        mesh
    }

    /// Total arc length swept by the blade tip across all hit segments.
    pub fn total_hit_arc_length(&self) -> f32 {
        self.hit_segments.iter().map(|s| s.tip_start.distance(s.tip_end)).sum()
    }
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let u2 = u * u;
    let u3 = u2 * u;
    0.5 * ((p1 * 2.0)
        + (p2 - p0) * u
        + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * u2
        + (p1 * -3.0 + p2 * 3.0 - p0 + p3) * u3)
}
