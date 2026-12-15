//! Cheap scoped CPU timers with per-frame aggregation and a 240-frame history (min/avg/max per scope).
//!
//! Guide: `frame-profiler-instrumentation--embarkstudios-puffin`. We keep its ideas that matter at our
//! scale (thread-local recording, a cached per-call-site ID, one explicit frame boundary, never
//! allocate while recording) and drop the byte-stream tree format and multi-thread collector:
//! each thread owns its own [`Profiler`]; the game thread's feeds the F3 overlay and the bench JSON.
//!
//! ```ignore
//! profiler::begin_frame();
//! { let _s = profiler::scope("physics"); step(); }
//! profiler::end_frame();
//! for s in profiler::stats() { println!("{} {:.2} ms", s.name, s.avg_ms); }
//! ```
//! Nested scopes are inclusive (a parent includes its children); repeated calls of one scope in a frame sum up.
//! Steady state performs no allocation: the scope table and history are allocated once per thread.

use std::cell::RefCell;
use std::time::Instant;

/// Frames of history kept per scope.
pub const HISTORY: usize = 240;
/// Maximum distinct scope names per thread; further names are ignored (counted in [`dropped_scopes`]).
pub const MAX_SCOPES: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScopeStats {
    pub name: &'static str,
    pub min_ms: f32,
    pub avg_ms: f32,
    pub max_ms: f32,
    /// Most recent completed frame.
    pub last_ms: f32,
    /// Calls during the most recent completed frame.
    pub last_calls: u32,
}

struct Profiler {
    epoch: Instant,
    enabled: bool,
    names: [&'static str; MAX_SCOPES],
    count: usize,
    dropped: u32,
    /// Accumulating current frame: total ns and calls per scope.
    cur_ns: [u64; MAX_SCOPES],
    cur_calls: [u32; MAX_SCOPES],
    /// history[frame_slot][scope] in ms.
    history: Box<[[f32; MAX_SCOPES]; HISTORY]>,
    calls_last: [u32; MAX_SCOPES],
    head: usize,
    frames: usize,
}

impl Profiler {
    fn new() -> Self {
        Self {
            epoch: Instant::now(),
            enabled: true,
            names: [""; MAX_SCOPES],
            count: 0,
            dropped: 0,
            cur_ns: [0; MAX_SCOPES],
            cur_calls: [0; MAX_SCOPES],
            history: Box::new([[0.0; MAX_SCOPES]; HISTORY]),
            calls_last: [0; MAX_SCOPES],
            head: 0,
            frames: 0,
        }
    }

    fn id_of(&mut self, name: &'static str) -> Option<usize> {
        // Pointer comparison first (string literals are deduplicated per call site), then content.
        for i in 0..self.count {
            let n = self.names[i];
            if std::ptr::eq(n.as_ptr(), name.as_ptr()) && n.len() == name.len() {
                return Some(i);
            }
        }
        for i in 0..self.count {
            if self.names[i] == name {
                return Some(i);
            }
        }
        if self.count < MAX_SCOPES {
            self.names[self.count] = name;
            self.count += 1;
            Some(self.count - 1)
        } else {
            self.dropped += 1;
            None
        }
    }
}

thread_local! {
    static PROFILER: RefCell<Profiler> = RefCell::new(Profiler::new());
}

/// RAII timer. Records on drop. Zero-sized work when the profiler is disabled (one flag check).
#[must_use = "bind the guard: `let _s = profiler::scope(\"x\");`"]
pub struct Scope {
    id: u8,
    start_ns: u64,
}

const NO_SCOPE: u8 = u8::MAX;

/// Start timing `name` on this thread.
pub fn scope(name: &'static str) -> Scope {
    PROFILER.with(|p| {
        let mut p = p.borrow_mut();
        if !p.enabled {
            return Scope { id: NO_SCOPE, start_ns: 0 };
        }
        match p.id_of(name) {
            Some(id) => Scope { id: id as u8, start_ns: p.epoch.elapsed().as_nanos() as u64 },
            None => Scope { id: NO_SCOPE, start_ns: 0 },
        }
    })
}

impl Drop for Scope {
    fn drop(&mut self) {
        if self.id == NO_SCOPE {
            return;
        }
        PROFILER.with(|p| {
            let mut p = p.borrow_mut();
            let now = p.epoch.elapsed().as_nanos() as u64;
            let i = self.id as usize;
            p.cur_ns[i] += now.saturating_sub(self.start_ns);
            p.cur_calls[i] += 1;
        });
    }
}

/// Add an externally measured duration (e.g. a GPU timing) to scope `name` for the current frame.
pub fn record_ms(name: &'static str, ms: f32) {
    PROFILER.with(|p| {
        let mut p = p.borrow_mut();
        if let (true, Some(i)) = (p.enabled, p.id_of(name)) {
            p.cur_ns[i] += (ms.max(0.0) as f64 * 1.0e6) as u64;
            p.cur_calls[i] += 1;
        }
    });
}

/// Frame boundary: call once per frame (after all scopes of the frame closed). Commits the current
/// frame into the history ring and clears the accumulators.
pub fn end_frame() {
    PROFILER.with(|p| {
        let mut p = p.borrow_mut();
        let head = p.head;
        for i in 0..MAX_SCOPES {
            p.history[head][i] = p.cur_ns[i] as f32 * 1.0e-6;
            p.calls_last[i] = p.cur_calls[i];
            p.cur_ns[i] = 0;
            p.cur_calls[i] = 0;
        }
        p.head = (head + 1) % HISTORY;
        p.frames = (p.frames + 1).min(HISTORY);
    });
}

/// Symmetric convenience: clears nothing (accumulation starts after `end_frame`), exists so call sites read naturally.
pub fn begin_frame() {}

pub fn set_enabled(on: bool) {
    PROFILER.with(|p| p.borrow_mut().enabled = on);
}

/// Number of frames currently held in the history (<= `HISTORY`).
pub fn frames_recorded() -> usize {
    PROFILER.with(|p| p.borrow().frames)
}

/// Scope names that could not be registered because `MAX_SCOPES` was reached.
pub fn dropped_scopes() -> u32 {
    PROFILER.with(|p| p.borrow().dropped)
}

/// Visit min/avg/max over the history for every scope, without allocating.
pub fn for_each_stat(mut f: impl FnMut(&ScopeStats)) {
    PROFILER.with(|p| {
        let p = p.borrow();
        let n = p.frames;
        if n == 0 {
            return;
        }
        for i in 0..p.count {
            let (mut mn, mut mx, mut sum) = (f32::INFINITY, 0.0f32, 0.0f32);
            for k in 0..n {
                let v = p.history[(p.head + HISTORY - 1 - k) % HISTORY][i];
                mn = mn.min(v);
                mx = mx.max(v);
                sum += v;
            }
            let last = p.history[(p.head + HISTORY - 1) % HISTORY][i];
            f(&ScopeStats { name: p.names[i], min_ms: mn, avg_ms: sum / n as f32, max_ms: mx, last_ms: last, last_calls: p.calls_last[i] });
        }
    });
}

/// Allocating snapshot of [`for_each_stat`] (for overlays and JSON, not the hot path).
pub fn stats() -> Vec<ScopeStats> {
    let mut v = Vec::new();
    for_each_stat(|s| v.push(*s));
    v
}

/// Drop all history and scope names for this thread (tests, warm-up discard in benchmarks).
pub fn reset() {
    PROFILER.with(|p| *p.borrow_mut() = Profiler::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_nested_and_repeated() {
        reset();
        for _ in 0..3 {
            begin_frame();
            {
                let _a = scope("outer");
                for _ in 0..2 {
                    let _b = scope("inner");
                    std::hint::black_box(0);
                }
            }
            end_frame();
        }
        let s = stats();
        let outer = s.iter().find(|s| s.name == "outer").unwrap();
        let inner = s.iter().find(|s| s.name == "inner").unwrap();
        assert_eq!(outer.last_calls, 1);
        assert_eq!(inner.last_calls, 2);
        assert!(outer.max_ms >= outer.avg_ms && outer.avg_ms >= outer.min_ms);
        assert!(outer.avg_ms >= inner.avg_ms - 1e-6);
        assert_eq!(frames_recorded(), 3);
    }

    #[test]
    fn history_is_bounded() {
        reset();
        for _ in 0..(HISTORY + 50) {
            let _s = scope("x");
            end_frame();
        }
        assert_eq!(frames_recorded(), HISTORY);
    }

    #[test]
    fn record_ms_and_sleep_measure() {
        reset();
        {
            let _s = scope("sleep");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        record_ms("gpu", 2.0);
        end_frame();
        let s = stats();
        assert!(s.iter().find(|s| s.name == "sleep").unwrap().last_ms >= 4.5);
        assert!((s.iter().find(|s| s.name == "gpu").unwrap().last_ms - 2.0).abs() < 1e-3);
    }

    #[test]
    fn scope_table_overflow_is_safe() {
        reset();
        const NAMES: [&str; 70] = [
            "n0","n1","n2","n3","n4","n5","n6","n7","n8","n9","n10","n11","n12","n13","n14","n15","n16","n17","n18","n19",
            "n20","n21","n22","n23","n24","n25","n26","n27","n28","n29","n30","n31","n32","n33","n34","n35","n36","n37","n38","n39",
            "n40","n41","n42","n43","n44","n45","n46","n47","n48","n49","n50","n51","n52","n53","n54","n55","n56","n57","n58","n59",
            "n60","n61","n62","n63","n64","n65","n66","n67","n68","n69",
        ];
        for n in NAMES {
            let _s = scope(n);
        }
        end_frame();
        assert!(dropped_scopes() >= 6);
        assert_eq!(stats().len(), MAX_SCOPES);
    }
}
