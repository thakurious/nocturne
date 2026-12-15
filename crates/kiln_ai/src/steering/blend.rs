//! Behaviour arbitration: weighted blending within a priority level, priorities consumed in order
//! against a speed budget (Reynolds "prioritised dithering with budget", GDQuest blend/priority
//! arbiters). Output is a desired velocity.

use super::vehicle::Vector;

#[derive(Clone, Copy, Debug)]
struct Req<V: Vector> {
    priority: u8,
    weight: f32,
    v: V,
}

#[derive(Clone, Debug)]
pub struct Arbiter<V: Vector> {
    reqs: Vec<Req<V>>,
}

impl<V: Vector> Default for Arbiter<V> {
    fn default() -> Self {
        Self { reqs: Vec::new() }
    }
}

impl<V: Vector> Arbiter<V> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        self.reqs.clear();
    }
    /// Add a desired velocity. Higher `priority` is served first; `weight` is the relative share inside
    /// its priority level.
    pub fn add(&mut self, priority: u8, weight: f32, desired: V) {
        if weight > 0.0 {
            self.reqs.push(Req { priority, weight, v: desired });
        }
    }

    /// Resolve: per priority level (highest first) take the weighted average of its requests, then add it
    /// limited to the remaining speed budget `max_speed - |accumulated|`. A strong avoidance request
    /// therefore leaves little for lower priorities (seek) without needing to cancel them explicitly.
    pub fn resolve(&mut self, max_speed: f32) -> V {
        self.reqs.sort_by(|a, b| b.priority.cmp(&a.priority));
        let mut acc = V::ZERO;
        let mut i = 0;
        while i < self.reqs.len() {
            let pr = self.reqs[i].priority;
            let (mut sum, mut wsum) = (V::ZERO, 0.0);
            while i < self.reqs.len() && self.reqs[i].priority == pr {
                sum = sum + self.reqs[i].v * self.reqs[i].weight;
                wsum += self.reqs[i].weight;
                i += 1;
            }
            let group = sum * (1.0 / wsum);
            let remaining = (max_speed - acc.length()).max(0.0);
            if remaining <= 1e-4 {
                break;
            }
            acc = acc + group.clamp_length_max(remaining);
        }
        self.reqs.clear();
        acc.clamp_length_max(max_speed)
    }
}
