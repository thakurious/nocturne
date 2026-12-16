# W6-1b: Physics Decision Spike — Own `nocturne_physics` vs `rapier3d`

Workspace (read-only engine reference): `/data/nocturne` (`crates/nocturne_core`, `crates/nocturne_physics`).
Isolated spike project directory: `/data/nocturne-scratch/w6-1b-physics-spike/` (standalone Cargo package with its own `target/` so it NEVER contends with `/data/nocturne/target/`).
Deliverable report: `/data/nocturne/docs/wave6/W6-1b-physics-decision-report.md`.

## Goal

Run an objective, apples-to-apples engineering & benchmark spike comparing:
1. **Nocturne's existing from-scratch `nocturne_physics`** (`crates/nocturne_physics`)
2. **`rapier3d` (latest 0.22–0.23+ stable on crates.io, Apache-2.0)** with `enhanced-determinism` vs default

across the exact workloads Wave 6 requires (fracture convex-hull debris, vehicles on uneven heightfield terrain, articulated joints/chains, heavy crate stacks, character movement, and cross-run determinism), and deliver an honest, data-backed architectural recommendation:
- **Option A:** Keep & extend our from-scratch `nocturne_physics` (adding convex hulls, trimesh/compound colliders, joints).
- **Option B:** Adopt `rapier3d` as the hidden backend behind `nocturne_physics`'s clean, stable public API (so games & `/data/kestrel-range` never depend directly on `rapier3d` types, while gaining production convex hulls, trimesh/compound colliders, joints, CCD, and multithreading).

## Hard Rules & File Ownership

**Owned files ONLY (strictly disjoint from W6-0a and W6-0b):**
- Everything inside `/data/nocturne-scratch/w6-1b-physics-spike/**` (new standalone Rust harness)
- `/data/nocturne/docs/wave6/W6-1b-physics-decision-report.md` (new report)

**Do NOT touch** any crate under `/data/nocturne/crates/`, `/data/nocturne/tools/`, `/data/nocturne/Cargo.toml`, `docs/ROADMAP.md`, or `docs/WAVE6.md`.
- Do NOT run `git commit`, `git reset`, `git checkout`, or `git stash`.
- Prefix every `cargo` command with `nice -n 10`.
- Pure CPU spike — no GPU lock needed.

---

## Benchmark & Evaluation Scenarios (5 Workloads)

Build a clean `--release` Rust benchmark binary in `/data/nocturne-scratch/w6-1b-physics-spike/` using `nocturne_core` + `nocturne_physics` (via path deps to `/data/nocturne/crates/...`) and `rapier3d` (latest stable crates.io version; check exact license Apache-2.0 and compile time!). Run all 5 scenarios at fixed `dt = 1.0 / 60.0` (`nocturne_core::SIM_DT`):

1. **S1 — 100-Crate Stack Stability & Settling (300 ticks = 5 s):**
   - 10 stacks of 10 boxes (`1×1×1 m`, density 500, friction 0.6) resting on a static floor.
   - Measure: active & resting step `avg_ms` / `p95_ms`, max interpenetration, stack drift/collapse count (how many stacks remain upright after 300 ticks), and sleep convergence tick.
2. **S2 — 300-Body Pile + Sleeping Field (300 ticks):**
   - Match `nocturne_physics::testkit` style: 300 dynamic boxes/spheres/capsules dropped into a walled arena + 1,000 static/sleeping boxes with 50 awake spheres.
   - Measure: active `avg_ms` / `p95_ms`, resting `avg_ms`, max penetration.
3. **S3 — Fractured Debris Convex-Hull Pile (W6-2 readiness, 300 ticks):**
   - 150 irregular 12-vertex convex shards (representing fractured stone/wood chunks) dropped onto a rolling `65×65` terrain heightfield (`Heightfield`).
   - In `rapier3d`: real `SharedShape::convex_hull` + `SharedShape::heightfield`.
   - In `nocturne_physics`: note current shape gap (`Shape` has only `Box`/`Sphere`/`Capsule`, no `ConvexHull`) and benchmark bounding-box proxy (`Box`) + estimate engineering cost & edge-case risk to add GJK/EPA convex-hull manifolds + compound shapes from scratch.
4. **S4 — Articulated Joint Chains & Ragdoll/Door Constraints (W6-5 / W6-7 readiness, 300 ticks):**
   - 10 pendulum/chain links (ball-socket / spherical joints) + 10 hinged doors (revolute joints with angle limits) + 5 spring-damped suspensions.
   - In `rapier3d`: native `MultibodyJointSet` / `ImpulseJointSet` (spherical, revolute with limits, spring). Measure step `avg_ms`, joint drift error (max anchor separation in mm), and energy stability.
   - In `nocturne_physics`: document missing joint solver and engineering effort to implement warm-started 6-DOF constraint joints + motors + limits.
5. **S5 — Raycast Vehicle + Terrain Queries & Determinism (300 ticks):**
   - 4-wheel raycast vehicle chassis driving across an uneven `65×65` rolling heightfield (`4` terrain raycasts/tick + suspension impulse forces + lateral/longitudinal tire impulses), plus `200` extra random LOS raycasts/tick against terrain + 200 static colliders.
   - Measure: step + raycast `avg_ms`, chassis stability (no NaN/tunneling/jitter explosion), AND **bit-exact determinism test**: run S1 and S5 twice from identical initial state and compare SHA-256 / FNV-1a state hashes of all body positions + orientations (`rapier3d` default vs `enhanced-determinism` feature vs `nocturne_physics`).

Also measure & compare:
- **Build footprint:** clean compile time of `rapier3d` + `parry3d` + `nalgebra` vs `nocturne_physics`, binary size impact, and crate dependency count.
- **API compatibility check:** inspect `crates/nocturne_physics/src/lib.rs` and `crates/nocturne_physics/src/{world,body,shape,query,character}.rs` (plus how `/data/kestrel-range` uses `nocturne_physics` if needed — or just `nocturne_physics`'s public API!) and assess how cleanly `rapier3d` can sit BEHIND `nocturne_physics`'s existing API (with additive `Shape::ConvexHull`, `Shape::TriMesh`, `Shape::Compound`, `JointHandle` / `add_joint` extensions).

---

## Deliverable (`/data/nocturne/docs/wave6/W6-1b-physics-decision-report.md`)

Write a crisp, quantitative decision report with:
1. **Executive Recommendation** (clear **Keep Own** vs **Adopt Rapier behind `nocturne_physics`** verdict with concrete rationale).
2. **Head-to-Head Benchmark Table** (S1–S5: `avg_ms`, `p95_ms`, stack stability, max penetration, joint error mm, raycast throughput, determinism hash pass/fail).
3. **Feature & Engineering Effort Matrix** (convex hulls, trimesh/compound colliders, joints/ragdolls, CCD, multithreading, compile time, dependency count, Apache-2.0 license compatibility).
4. **Proposed Migration / Implementation Plan** for whichever option wins (exact public API extensions to `nocturne_physics` so `/data/kestrel-range` and `nocturne_samples` require zero breaking changes!).

## Acceptance Criteria

- **A1:** Standalone spike binary in `/data/nocturne-scratch/w6-1b-physics-spike/` compiles cleanly (`nice -n 10 cargo run --release`) and prints complete JSON/table metrics for all 5 scenarios + determinism checks.
- **A2:** `/data/nocturne/docs/wave6/W6-1b-physics-decision-report.md` is written with real measured numbers (zero fabricated numbers!) and a concrete recommendation + API plan.
- **A3:** Zero modifications to `/data/nocturne/crates/**`, `/data/nocturne/tools/**`, or `/data/nocturne/Cargo.toml`.

Return a concise summary with the headline numbers and your verdict.
