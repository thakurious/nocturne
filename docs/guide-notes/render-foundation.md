# Guide notes: render foundation (kiln_render, kestrel shell, kiln_core time/profiler)

Candid summary: the eleven guides are dense, well audited mechanism descriptions, but for this task they mostly confirmed things I
already knew. None of them changed an architecture decision. Several describe GPU-driven or web/JS systems whose mechanism does not map to
a wgpu CPU-driven renderer. The biggest gaps (nothing in the set covers them): wgpu 31 API details, WGSL tooling, PBR shading and tonemapping,
mip generation, parallax mapping, LOD selection, timestamp-query readback, winit 0.30 loop structure.

## frame-graph--google-filament (/data/blueprintbin/library/guides/run-fast/frame-graph/frame-graph--google-filament.md)
- Used for: the ordered pass list in `crates/kiln_render/src/renderer.rs` (`render_impl`, markers `// [n]`), each pass owning its pipelines (`passes/*.rs`), and "settings-gated passes cost nothing" (sky/clouds/particles skipped for debug views).
- Adopted: declaration order is execution order; passes are plain objects with a record callback; transient targets owned centrally (`targets.rs`).
- Not used / wrong / missing: the dependency-graph compiler (peel unused sinks, first/last-use resource lifetimes, discard flags). That solves a problem we do not have: a fixed pass list of ~12 passes with long-lived targets, and wgpu already handles barriers and lifetimes. The guide gives no help for how wgpu pass boundaries or resource usage tracking would look.
- Helpfulness: 1
- Counterfactual: I would have built exactly the same fixed ordered list; I never considered a graph compiler because the experiment brief asks for a skeleton others fill in without editing shared files.

## draw-call-sort-keys--bkaradzic-bgfx (.../run-fast/draw-call-sort-keys/draw-call-sort-keys--bkaradzic-bgfx.md)
- Used for: `culling.rs` `pack_key`, `radix_sort_pairs`, batch run-walk in `CullContext::cull_sort_batch`.
- Adopted: one u64 key with fields packed MSB-first by priority (class | mesh | lod | quantised depth), sort (key, index) pairs without moving payloads, stable LSD radix sort with 8-bit digits, unsigned comparison; the sorted order is then walked to emit batches. Test: radix result equals std stable sort (`radix_matches_std_sort_and_is_stable`), key ordering test.
- Not used / wrong / missing: view/compute/blend/program fields (we have one view per call, no blend sort, and the material is read from a storage buffer per instance so it is NOT in the key; only the mesh splits a draw call. That was my own deviation, the guide's layout assumes program state changes cost draws). Skipping digit passes whose digit is identical for all keys is my addition. The guide admits it does not show the radix digit width; the proposed 8 passes of 8 bits is fine but 6 passes after skipping is what actually runs.
- Helpfulness: 3
- Counterfactual: I would likely have used `sort_unstable_by_key` on (u64,u32); the guide pushed me to hand-roll the radix and to think about depth quantisation (float-bits trick for monotonic depth was mine). Measured result: 20,000 instances cull+sort+upload about 1 ms either way, so the benefit is small at this scale.

## multi-draw-batching--mrdoob-three-js (.../run-fast/multi-draw-batching/multi-draw-batching--mrdoob-three-js.md)
- Used for: `resources.rs` MeshPool (shared vertex/index buffers, per-mesh first_index/base_vertex/counts, cached bounds, growth by copy) and the sphere-then-AABB test in `culling.rs`.
- Adopted: per-geometry cached bounding sphere (AABB centre + max vertex distance), scaling the radius by the largest column length of the instance matrix, tangent sphere is kept (test), draw list maps surviving draws to instance data (we use `first_instance` into one storage buffer instead of a data texture).
- Not used / wrong / missing: data textures for matrices (WebGL limitation, we have storage buffers), compaction/deletion of geometry, sorted-by-depth for transparents, multi-draw-indirect (not in core wgpu). The guide says to reject mirrored transforms; instead the normal matrix uses sign(det) so mirrors work.
- Helpfulness: 2
- Counterfactual: same pool design from experience; the guide's validation list (tangent sphere kept, capacity exhaustion fails cleanly) did produce two tests I would otherwise have skipped.

## culling--bevyengine-bevy and culling--zeux-niagara (.../run-fast/culling/culling--bevyengine-bevy.md, culling--zeux-niagara.md)
- Used for: only the AABB "support radius" test (sum of |n| . half-extents) in `Frustum::aabb_visible`; reverse-Z conventions reassured the depth-pyramid direction for the future occlusion work.
- Adopted: strict inward test with equality kept; near/far handling for an infinite reverse-Z projection (I derived that the near-z plane degenerates and must be dropped, which neither guide says).
- Not used / wrong / missing: everything GPU-driven: two-phase occlusion culling, Hi-Z pyramid, indirect commands, meshlets, visibility history. That is a large amount of text that does not apply to a CPU-driven wgpu renderer at 20k instances (cull cost measured at ~1 ms). Niagara's note that zfar=200 despite an infinite projection is an oddity worth knowing but unused. Both would matter if we later move culling to compute.
- Helpfulness: 1 (bevy), 1 (niagara). Niagara's early/late two-pass explanation is the better reference if occlusion culling is ever added.
- Counterfactual: identical frustum code from Gribb-Hartmann knowledge.

## fixed-timestep-loop--bevyengine-bevy (.../engine-core/fixed-timestep-loop/fixed-timestep-loop--bevyengine-bevy.md)
- Used for: `kiln_core/src/time.rs` `FixedStep` and its tests.
- Adopted: integer-nanosecond accumulator (no float drift; steady 60 Hz test shows 5999-6000 ticks per 6000 frames), subtract-while-possible drain, alpha = remainder / step, equality boundary gives a tick, worked acceptance case (64 Hz: 10 ms then 25.15625 ms gives 2 ticks and alpha 0.25) is a unit test (`bevy_worked_case`).
- Not used / wrong / missing: the guide has no catch-up cap and no delta clamp (it relies on virtual time upstream); I added both (100 ms clamp, 6 ticks/frame, `dropped_s` reported) plus the manual deterministic mode for captures/benches, which the guide does not cover. Changing the timestep mid-drain is not supported by my implementation.
- Helpfulness: 3
- Counterfactual: I would have accumulated f64 seconds and compared with an epsilon; the integer approach and the exact worked case are cleaner and gave a ready-made test.

## bounded-frame-loop--xikhar-papertrails (.../engine-core/bounded-frame-loop/bounded-frame-loop--xikhar-papertrails.md)
- Used for: the delta clamp in `FixedStep::with_limits` (and `real_dt.min(0.1)` for the free camera in `app.rs`).
- Adopted: cap large deltas so a stall cannot teleport state; clamp backwards/non-finite time to zero (tests `bad_deltas_are_zero`).
- Not used / wrong / missing: requestAnimationFrame bookkeeping, restart semantics. The guide itself says exact tick counts need a fixed-step accumulator with a catch-up limit, i.e. the other guide.
- Helpfulness: 1
- Counterfactual: same clamp; it is a one-liner.

## frame-profiler-instrumentation--embarkstudios-puffin (.../run-fast/frame-profiler-instrumentation/frame-profiler-instrumentation--embarkstudios-puffin.md)
- Used for: `kiln_core/src/profiler.rs`.
- Adopted: thread-local recording, guard objects, call-site name registry (cached by pointer then string compare, like the guide's cached call-site id), one explicit frame boundary that commits to history, no allocation while recording, bounded names.
- Not used / wrong / missing: the byte-stream tree encoding with descendant-length patching and the multi-thread collector with a mutex: unnecessary for per-frame min/avg/max aggregation (we do not need a timeline viewer). The guide describes the full flamegraph pipeline, which is more than the brief needed; the aggregation-over-240-frames part is not in the guide at all.
- Helpfulness: 2
- Counterfactual: a thread-local struct with `Instant` guards; the guide confirmed the "frame boundary + guard + thread local" shape, nothing more.

## deterministic-scene-capture--remorses-castle-valley (.../save-replay/deterministic-scene-capture/deterministic-scene-capture--remorses-castle-valley.md)
- Used for: `kestrel/src/modes/capture.rs`.
- Adopted: one owner of simulated time (manual `FixedStep`), warm temporal history by running a fixed tick count then taking the still, a prime frame before the kept frame, history reset on every view cut, return/derive the tick index and time with the image (printed), compare cheaper state before pixels. Result: two full capture runs produced byte-identical PNGs (md5 match for four views).
- Not used / wrong / missing: browser specifics (canvas readback, animation callback). The reference's caveat that clock control alone does not guarantee whole-game determinism did not bite because the test scene is pure and seeded.
- Helpfulness: 2
- Counterfactual: I would have done fixed ticks + `reset_history` anyway because the velocity buffer needs a defined previous frame; the "prime frame" habit is the one thing I probably would have gotten wrong on the first try.

## named-camera-views--starknightt-ink-flight (.../camera/named-camera-views/named-camera-views--starknightt-ink-flight.md)
- Used for: `kestrel/src/views.rs`, `--capture <view>`, `--list-views`.
- Adopted: table of descriptive names with explicit eye/target/fov for every view (never inherit a lens), reject coincident eye/target, unknown name changes nothing (error), "target lands on the forward axis" test for every view.
- Not used / wrong / missing: orbit-controller integration, async scene readiness barrier. Nothing about how many views a game wants or where to put them.
- Helpfulness: 2
- Counterfactual: same table; it is an obvious structure.

## free-camera-override--amirmushichge-worm-rider (.../camera/free-camera-override/free-camera-override--amirmushichge-worm-rider.md)
- Used for: `kestrel/src/camera.rs` (fly camera).
- Adopted: the free camera is the last writer of the view pose; pitch clamped short of the pole so the right vector does not flip.
- Not used / wrong / missing: almost all of it is about a chase/cinematic rig in three.js (shake, easing, focus). No applicability to a fly camera beyond the pole clamp.
- Helpfulness: 1
- Counterfactual: identical, any fly camera clamps pitch.

## scripted-flight-benchmark--noniv-atlantis (.../run-fast/scripted-flight-benchmark/scripted-flight-benchmark--noniv-atlantis.md)
- Used for: `kestrel/src/modes/bench.rs` and `kiln_render/src/timing.rs`.
- Adopted: closed Catmull-Rom route evaluated by simulated route time (every run renders identical poses), warm-up frames excluded (30), p99 index `min(n-1, floor(0.99n))` from a sorted copy (unit test with the guide's 10/12/16.7/33 ms case), fps from summed wall intervals rather than nominal duration, GPU timings kept in a separate stream and reported as `null` when unavailable (never 0), settings/viewport recorded in the JSON, no blocking readback in the timed loop except the explicit `set_sync_timings` mode used by this bench (documented, because the brief asked for real per-frame completion).
- Not used / wrong / missing: stall logging with route position and screenshots of worst frames (worth adding later). The guide's "do not wait for GPU queries in the draw loop" conflicts with the brief's "wait for GPU completion each frame"; I followed the brief and say so in the README.
- Helpfulness: 3
- Counterfactual: I would have reported average and max only and divided frame count by nominal seconds; the percentile rule and the null-vs-zero rule came from here.

## Needed but not covered by any guide
wgpu 31/winit 0.30 API specifics (many signatures changed: `CurrentSurfaceTexture`, `PollType`, `Option` bind group layouts, `immediate_size`), WGSL preprocessing and naga validation without a GPU, PBR BRDF and multiscatter/horizon occlusion, ACES/hue-preserving tonemapping, CPU mip generation (sRGB-linear averaging, normal renormalise), triplanar/whiteout normals and terrain height blending, steep parallax occlusion mapping, LOD selection by projected size, timestamp-query readback ring, reverse-Z infinite projection frustum extraction. All of these came from my own knowledge plus reading the crate sources.
