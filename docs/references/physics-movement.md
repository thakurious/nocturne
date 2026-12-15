# Physics and movement: external references

Scope: 3D rigid-body physics (contacts, solver, CCD, joints, destruction) and first-person movement for Kestrel Range / `kiln_physics`.
Written for implementation engineers. Tag convention: `[Sn]` = taken from source n in section 1; `(our judgement)` = our inference, to be validated by the unit tests listed with each brief; `(our derivation)` = our own algebra, shown so it can be checked.
Units: metres, kg, seconds, 60 Hz fixed step, 4 substeps (h = 1/240 s) unless stated. Source-engine "units" are converted at 1 u = 0.01905 m (1/16 ft) (our judgement; the Valve wiki pages that state this returned 403).

Research date 2026-12-14. Downloads were kept under the scratchpad `research-physics/` folder; nothing was executed.

---------------------------------------------------------------------------------------------------

## 1. Source index

Depth: 1 = mention, 3 = useful detail, 5 = implementable from this alone.

| id | title | author / org | year | URL | type | depth | status | what it gives us |
|---|---|---|---|---|---|---|---|---|
| S1 | Solver2D | Erin Catto | 2024 | https://box2d.org/posts/2024/02/solver2d/ | blog | 4 | READ fully | Soft Step schedule, softness formulas a1/a2/a3, relax, "sub-steps beat iterations", friction anchors explain TGS_Sticky stacking, delta-position precision trick |
| S2 | Box2D v3 manual, simulation chapter | Catto | 2024-25 | https://box2d.org/documentation/md_simulation.html | docs | 3 | READ fully (via summarizer, two chunks) | CCD rules (static by default, bullets), 4 substeps, restitution threshold + iterations, rolling resistance model, joint hertz < half step rate, contact recycling 5 cm |
| S3 | Box2D `types.c` defaults | Catto | 2025 | https://raw.githubusercontent.com/erincatto/box2d/main/src/types.c | source constants | 4 | READ fully | contactHertz 30, contactDampingRatio 10, contactSpeed 3 m/s, restitutionThreshold 1 m/s, restitutionIterations 2, sleepThreshold 0.05 m/s, friction 0.6, safetyFactor 0.5, maxLinearSpeed 400 m/s |
| S4 | Soft Constraints (GDC 2011) | Catto | 2011 | https://box2d.org/files/ErinCatto_SoftConstraints_GDC2011.pdf | slides | 3 | READ fully (text); equations are images, so formulas below are cross-checked against S1 | spring -> soft constraint equivalence (implicit Euler), designer-facing parameters (frequency, damping ratio), effective mass |
| S5 | Continuous Collision (GDC 2013) | Catto | 2013 | https://box2d.org/files/ErinCatto_ContinuousCollision_GDC2013.pdf | slides | 4 | READ partly (first ~25%: problem statement, speculative failure mode, conservative advancement worst case, bilateral advancement with separating axis + bisection; the rest of the root-finder/ polygon details not read) | CA formula and why it stalls, bracketed root finding, "stop at TOI = hitch, sub-step = costly" |
| S6 | Understanding Constraints (GDC 2014) | Catto | 2014 | https://box2d.org/files/ErinCatto_UnderstandingConstraints_GDC2014.pdf | slides | 3 | READ partly (SI convergence, mass-ratio stacks, warm starting, accumulated clamping; block solver section skimmed) | convergence behaviour of SI for stacks and mass ratios, warm start caveats, accumulated-impulse clamping |
| S7 | Numerical Methods (GDC 2015) | Catto | 2015 | https://box2d.org/files/ErinCatto_NumericalMethods_GDC2015.pdf | slides | 4 | READ partly (gyroscopic section fully; earlier calculus/ODE review skimmed) | implicit gyroscopic solve with one Newton step in body space |
| S8 | Dynamic Bounding Volume Hierarchies (GDC 2019) | Catto | 2019 | https://box2d.org/files/ErinCatto_DynamicBVH_Full.pdf | slides | 3 | READ partly (insertion/SAH/branch-and-bound/rotations headings and text; not every figure) | SAH insertion, branch and bound, tree rotations, sorted-input failure |
| S9 | Contact Manifolds (GDC 2007) | Catto | 2007 | https://box2d.org/files/ErinCatto_ContactManifolds_GDC2007.pdf | slides | 2 | READ fully (short) | manifold vocabulary, coherence, fuzziness under deep overlap |
| S10 | Announcing Box3D | Catto | 2026-06 | https://box2d.org/posts/2026/06/announcing-box3d/ | blog | 2 | READ fully | confirms Soft Step + hull/mesh/heightfield + determinism in a 3D engine; gyroscopic term via S7; "improved ghost collision mitigation" planned |
| S11 | Box3D README and manual overview | Catto | 2026 | https://github.com/erincatto/box3d , https://box2d.org/documentation3d/ | docs | 2 | READ fully | feature list, units (0.1-10 m moving, statics to 50 m) |
| S12 | Box3D docs: collision.md, character.md, simulation.md, faq.md, compound.md, known_limitations.md | Catto | 2026 | https://raw.githubusercontent.com/erincatto/box3d/main/docs/ (file names as listed) | docs | 5 | READ fully (via summarizer) | hull limits and thin-hull rule, 4-point manifolds with friction/twist/rolling impulses, SAT cache, mesh `identifyEdges`, mover algorithm (cast -> collide planes -> solve planes -> clip velocity), joint parameter examples, bullets/CCD rules |
| S13 | Box3D `include/box3d/constants.h` | Catto | 2026 | https://raw.githubusercontent.com/erincatto/box3d/main/include/box3d/constants.h | source constants | 5 | READ fully | linear slop 5 mm, speculative distance 2 cm, mesh rest offset 5 mm, max rotation per step 0.25 pi, recycle 5 cm / 10 deg, AABB margin 5 cm, sleep time 0.5 s, 4 manifold points, 8 manifolds per pair, parallel-edge tolerance 0.005, hull limits 128 |
| S14 | Box3D `src/contact_solver.c` (prose summary only; no code copied) | Catto | 2026 | https://raw.githubusercontent.com/erincatto/box3d/main/src/contact_solver.c | source | 4 | READ fully (via summarizer) | 3D friction design: one friction anchor per manifold, 2x2 effective mass, twist and rolling rows, friction weights for speculative points, restitution arming rule |
| S15 | Releasing Box2D 3.0 | Catto | 2024 | https://box2d.org/posts/2024/08/releasing-box2d-3.0 | blog | 3 | READ fully | hybrid speculative + TOI CCD rationale, graph colouring + AVX2 contact solver, "more stable than 2.4, but loses to NGS block solver on vertical box stacks" |
| S16 | The Separating Axis Test between Convex Polyhedra (GDC 2013) | Dirk Gregorius (Valve) | 2013 | https://media.steampowered.com/apps/valve/2013/DGregorius_GDC2013.zip (contains the PDF) | slides | 5 | READ fully | Minkowski/Gauss-map pruning of edge pairs, O(1) edge distance, face queries via support points, clipping recipe |
| S17 | Robust Contact Creation for Physics Simulations (GDC 2015) | Gregorius | 2015 | https://media.steampowered.com/apps/valve/2015/DirkGregorius_Contacts.pdf | slides | 5 | READ fully | one-shot vs incremental manifolds, every shape-pair recipe (sphere, capsule, hull), reference/incident clipping, face-vs-edge bias, coherence tricks, 4-point reduction algorithm, triangles as double-sided hulls |
| S18 | Architecting Jolt Physics for Horizon Forbidden West (GDC 2022 notes) | Jorrit Rouwe (Guerrilla) | 2022 | https://jrouwe.nl/architectingjolt/ArchitectingJoltPhysics_Rouwe_Jorrit_Notes.pdf | slides + notes | 2 | READ partly (threading focus; island building via union-find with path compression, rebuilt every step, O(N) read; the lock-free BVH part skimmed) | islands rebuilt per step with union-find, deterministic ordering ideas |
| S19 | Jolt Physics architecture documentation | Rouwe | 2023-26 | https://jrouwe.github.io/JoltPhysics/ | docs | 3 | READ partly (first ~140k chars in two chunks; the character-controller chapters are thin there) | active-edge ghost handling (5 deg), motion quality Discrete vs LinearCast and its "time stealing", sleeping, motors, units guidance |
| S20 | Jolt `CharacterVirtual.h` | Rouwe | 2026 | https://raw.githubusercontent.com/jrouwe/JoltPhysics/master/Jolt/Physics/Character/CharacterVirtual.h | source (header comments) | 4 | READ fully (via summarizer) | padding 0.02, predictive distance 0.1, recovery speed, hit reduction cos 0.999, stairs 0.4 / 0.02 / 0.15, stick-to-floor 0.5, mass 70 kg / max strength 100 N, inner-body idea |
| S21 | Jolt `PhysicsSettings.h` | Rouwe | 2026 | https://raw.githubusercontent.com/jrouwe/JoltPhysics/master/Jolt/Physics/PhysicsSettings.h | source constants | 5 | READ fully (via summarizer) | baumgarte 0.2, speculative 0.02, slop 0.02, 10 velocity + 2 position iterations, cache and manifold tolerances, sleep 0.5 s / 0.03 m/s, restitution min velocity 1 m/s |
| S22 | Detailed Rigid Body Simulation with Extended Position Based Dynamics | Müller, Macklin, Chentanez, Jeschke, Kim | 2020 | https://matthias-research.github.io/pages/publications/PBDBodies.pdf | paper | 3 | READ partly (method, contacts/friction/restitution, joints, results; related-work and appendix skimmed) | 20 substeps x 1 iteration, velocity pass for restitution/friction/damping, restitution threshold 2\|g\|h, joint compliance model, mass-ratio and chain results |
| S23 | Small Steps in Physics Simulation | Macklin et al. | 2019 | https://diglib.eg.org/bitstreams/5ccd0aa4-edd9-48a1-8ed5-1c50d227a37a/download | paper | - | NOT READ (HTTP 403). Only the abstract was seen in a search result; its claim is also restated inside S22, which we did read | - |
| S24 | Quake III `bg_pmove.c`, `bg_slidemove.c`, `bg_public.h` | id Software | 1999 (GPL release 2005) | https://raw.githubusercontent.com/id-Software/Quake-III-Arena/master/code/game/ | source (read for algorithm and constants; no code copied) | 5 | READ fully (bg_public.h partly: JUMP_VELOCITY, STEPSIZE not in the file) | accelerate/friction/air-move/step-slide algorithms, constants, plane-clipping and crease handling, jump-held rule, landing timer |
| S25 | Source SDK 2013: `gamemovement.cpp`, `movevars_shared.cpp`, `baseplayer_shared.cpp` | Valve | 2013 | https://raw.githubusercontent.com/ValveSoftware/source-sdk-2013/master/src/game/shared/ | source (read for algorithm and constants) | 5 | READ partly (gamemovement.cpp 139k chars in two chunks; the air-speed cap constant and TIME_TO_DUCK were not visible) | movement convar defaults, half-step gravity, StayOnGround, StepMove, CheckStuck table, duck scale 1/3, ground probe 2 u, walkable normal 0.7, stair smoothing 150 u/s clamp 18 u |
| S26 | Bunnyhopping from the Programmer's Perspective | Flafla2 (adrianb.io) | 2015 | https://adrianb.io/2015/02/14/bunnyhop.html | blog | 3 | READ fully | projection-clamped accelerate, why strafing gains speed, one-frame friction window |
| S27 | Rapier user guide: kinematic character controller | Dimforge | 2025 | https://rapier.rs/docs/user_guides/rust/character_controller/ | docs | 3 | READ fully | offset, autostep (max height, min width), snap-to-ground, slope angles, push via impulses |
| S28 | PhysX 5 character controller guide | NVIDIA | 2023 | https://nvidia-omniverse.github.io/PhysX/physx/5.3.1/docs/CharacterControllers.html | docs | 3 | READ fully (via summarizer) | capsule vs box, contact offset, slope limit modes, riding, overlap recovery, update order |
| S29 | Improving the Numerical Robustness of Sphere Swept Collision Detection | Jeff Linahan | 2012 | https://arxiv.org/pdf/1211.0059 | paper | 3 | READ partly (collide-and-slide overview and the "very close distance" rule; the robust rewrite read to the jitter discussion only) | Fauerby's slide loop, why you stop a skin short of the surface, recursion depth 5 |
| S30 | Source SDK 2013: `weapon_physcannon.cpp` | Valve | 2013 | https://raw.githubusercontent.com/ValveSoftware/source-sdk-2013/master/src/game/server/hl2/weapon_physcannon.cpp | source (read for algorithm and constants) | 4 | READ partly (100k of 128k chars) | shipped gravity-gun hold: target distance, wall trace shortening, shadow-controller speed caps, mass handling, drop-on-error, launch forces, release clamps |
| S31 | Fix Your Timestep | Glenn Fiedler | 2004 | https://gafferongames.com/post/fix_your_timestep/ | blog | 2 | READ fully | accumulator, 0.25 s clamp, alpha interpolation, slerp |
| S32 | Designer interview: getting Titanfall's controls just right | Game Developer | 2014 | https://www.gamedeveloper.com/design/designer-interview-getting-i-titanfall-i-s-controls-just-right | interview | 2 | READ fully | qualitative slide/bob/landing/camera-tilt principles; "moving the view without input can cause motion sickness" |
| S33 | Apex Legends Wiki: Movement | community (wiki.gg) | live | https://apexlegends.wiki.gg/wiki/Movement | community measurements | 2 | READ fully (community-measured, treat as approximate) | walk 5.07, sprint 7.59, crouch-walk 2.34 m/s; sprint-slide lasts about 1 s |
| S34 | NVIDIA Blast SDK introduction | NVIDIA | 2024 | https://docs.omniverse.nvidia.com/kit/docs/blast-sdk/latest/docs/api/introduction.html | docs | 3 | READ fully (intro page only; damage-shader and stress-solver pages not read) | chunk hierarchy, support graph with bonds + health, island detection -> new actors |
| S35 | Two-Pass Shock Propagation for Stable Stacking with Gauss-Seidel | Xiong et al. | 2025 | https://ziyanxiong.github.io/2PSP/ | project page | 2 | READ fully (page only; paper https://dl.acm.org/doi/10.1145/3747867 not read) | recent evidence that plain Gauss-Seidel stacks fail from slow information propagation; upward + downward pass remedy |
| S36 | Celeste & Forgiveness | Maddy Thorson (blog mirror) | 2020 | https://maddymakesgames.com/articles/celeste_and_forgiveness/ | blog | 2 | READ fully | list of forgiveness mechanics (coyote, buffer, apex gravity halving, corner correction, lift momentum) without frame counts |

Consulted but NOT relied on (no briefs are based on them):

| id | item | status |
|---|---|---|
| N1 | Müller, Chentanez, Kim, "Real Time Dynamic Fracture with Volumetric Approximate Convex Decompositions" (SIGGRAPH 2013) | NOT READ: the only copy found (a disc mirror) returned 404; the ACM DOI 10.1145/2461912.2461934 was not fetched |
| N2 | Kyle Pittman, "Building a Better Jump" (GDC 2016) | NOT READ: the speakerdeck link resolved to an unrelated deck; the mirror refused the connection. The jump kinematics in section 4 are plain physics, not his numbers |
| N3 | Valve Developer Community cvar pages (sv_accelerate etc.) | NOT READ: HTTP 403 for all; values were taken from the SDK source instead (S25) |
| N4 | Gregorius "Implementing Quickhull" (GDC 2014); Bullet `btInternalEdgeUtility`; Allen Chou series; Randy Gaul articles; Mirtich polyhedral mass properties; Tournier et al. Stable Constrained Dynamics; Terdiman "Contact generation for meshes"; Fauerby original paper; Unreal AddRadialImpulse docs | NOT READ: not fetched (time budget) or no readable copy found. Search-result snippets about Unreal radial impulse (linear falloff, no occlusion) are used only as context |
| N5 | Titanfall 2 / Apex slide friction, boost and air-control numbers | NOT FOUND in any readable primary source |
| N6 | Celeste "coyote 5 frames" figure | seen only in a search snippet of secondary articles; not read, so not used as a sourced constant |

---------------------------------------------------------------------------------------------------

## 2. Fix list for the existing engine

State of the engine as reported by its author and confirmed by skimming `solver.rs`, `world.rs`, `character.rs` (soft step with hertz 30, zeta 10, push 3 m/s, slop 3 mm, 4 substeps, restitution threshold 1 m/s: these already equal Box2D 3.1 defaults [S3]; speculative margin is `0.02 + 1.2*vrel*dt` capped at 2 m; fat AABB margin 0.1; sleep 0.5 s / 0.06 m/s).

Effort: S = under 1 day, M = 2-4 days, L = about 1 week or more.

| # | Weakness | Probable cause | Fix technique | Effort | Follow |
|---|---|---|---|---|---|
| 1 | Stacks over ~16 boxes lean and topple | (a) Soft-contact compression accumulates: steady-state sink of contact k under n-k boxes is (n-k) g / w^2 (our derivation, 3.2.4); at 30 Hz that is 0.28 mm per box of load, summed over a 16-stack about 35 mm of differential squash, which tilts the column when the four points of a manifold compress unequally. (b) Gauss-Seidel information propagates one contact per iteration/substep [S6, S35]. (c) Per-point friction anchors drift, so lateral restoring force is weak [S1: friction anchors are central to stable stacking]. (d) Manifold point sets flicker between frames (incident-face clipping without feature ids) | 1: raise the contact hertz cap with substeps (hertz <= 0.25 x substep rate [S1]) and run an island-adaptive substep count (8 for islands taller than N contacts deep) [S1, S22]; 2: one friction anchor per manifold with a 2x2 effective mass plus twist row [S14]; 3: stable 4-point manifolds with feature ids and reduction [S17]; 4: optional two-pass shock propagation for tall islands [S35] | M (1+3 are S-M; 2 is M; 4 is L and optional) | 3.1, 3.2 |
| 2 | Contacts go soft at extreme mass ratios (1000:1 sinks) | Same algebra: sink ~ (m_heavy/m_eff) g / w^2; for a 1000 kg crate on a 1 kg object m_eff ~ 1 kg and sink is 0.28 m at 30 Hz, 0.07 m at 60 Hz (our derivation). Soft constraints trade stiffness for stability; `zeta` 10 adds no stiffness. Also warm start cannot reach the load in time [S6] | (a) clamp mass ratio inside contact rows (scale the heavy side's inverse mass up so ratio <= 8-16; apply only for dynamic-dynamic non-joint pairs) (our judgement); (b) after the soft solve, run one rigid position-correction pass (NGS style: separation clamp, no softness) on dynamic-dynamic contacts whose separation < -2 x slop (our judgement; NGS is what Box2D 2.x/Solver2D PGS_NGS did [S1]); (c) author-time rule: avoid ratios above ~50 in content | M | 3.2.4, S1, S6 |
| 3 | Box-on-terrain uses corner/edge samples | Sampling cannot produce face manifolds or correct edge normals | Treat each heightfield triangle in the overlap AABB as a double-sided convex (thin prism) and reuse the hull/box SAT + clipping, then merge manifolds across triangles (normals within 5 deg [S21]) and reduce to 4 points | M | S17 (slides 99-101), 3.1.7 |
| 4 | Capsule-box uses at most 3 samples | Sampling the segment | Segment-vs-OBB test: closest-point for shallow, face/edge SAT for deep, 2-point clipping when the contact normal is parallel to a face [S17] | S | 3.1.5 |
| 5 | Ghost collisions on internal edges of adjacent static boxes | Each box is an independent convex; a dynamic box sliding over the seam gets an edge/vertex normal that is not the shared face normal | Bake an adjacency table at level build: weld coplanar touching box faces into one polygon (or flag internal edges) and drop/replace edge-feature normals on internal edges; the same edge classification handles heightfield triangles | M | 3.1.8, S19, S12 (`identifyEdges`), S13 (mesh rest offset) |
| 6 | Speculative ghost contact against the infinite plane of a wall face | Speculative point created from a plane distance, not from the closest point on the finite face; large margins (up to 2 m) amplify it; Catto lists exactly this failure for speculative contacts [S5] | (a) speculative points only from the clipped manifold or the closest-point test, never from the plane alone; (b) cap speculative distance at 4 x slop (2 cm) like Box3D/Jolt [S13, S21] for contact generation and use TOI (3.3) for fast bodies; (c) normals for sphere/capsule gaps come from closest point on the box (Voronoi-correct), so beyond a corner the normal tilts and no impulse fires | S-M | 3.3, S5, S13 |
| 7 | Dynamic-vs-dynamic fast bodies protected only by a speculative margin | No TOI for dynamic pairs | Keep the engine's default (statics only) as Box2D/Box3D do [S2]; add per-body `bullet` flag that sweeps against dynamics too, spheres first (cheap analytic), boxes via bilateral advancement [S5]; for grenades/projectiles use ray/sphere casts in game code | M | 3.3, S2, S12 |
| 8 | No gyroscopic term | Explicit torque-free tumbling of non-spherical bodies loses the intermediate-axis effect; Catto shows tumbling vanishes without it [S7] | One Newton step of the implicit gyroscopic solve in body space per substep | S | 3.2.6, S7, S13 (1 iteration) |
| 9 | No joints | Not built | Soft-constraint joints (ball, hinge, distance, weld, prismatic) in the same substep loop as contacts | M-L | 3.4, S2, S12 |
| 10 | No convex hulls or compound shapes | Shape enum has three variants | (a) multi-shape bodies (compound of boxes/capsules/spheres) first: needed by fracture groups and by hanging machines; (b) convex hull with half-edge topology + SAT later | M (compound), L (hull) | 3.1, 3.5, S17 |
| 11 | Crate dropped on player passes through | Controller is outside the solver, and the proxy (if any) is not given the character's velocity | Kinematic proxy capsule body in the solver whose velocity is set to displacement / dt every tick (not teleported); contact impulses on the proxy feed back to the controller as push + crush; standing player applies weight to the ground body [S20 inner body, mass 70 kg, S19] | M | 3.7.8 |
| 12 | Controller depenetration pops upward | Resolving the whole overlap in one pass along the deepest normal, including steep-slope normals with an upward component | Limit recovery speed, solve planes jointly with push limits, strip vertical component for non-walkable planes, clamp per-tick correction (Jolt default recovery 1.0 means "all at once": slower is a deliberate choice) [S12, S20] | S-M | 3.7.6 |
| 13 | Narrow stair treads may not count as ground | Edge hits from a capsule cast return blended/tilted normals; a 0.35 m radius capsule touches a tread edge, not its face | Ground test uses a clean face normal: after any hit within the probe distance, re-ray from the hit point straight down (already prototyped as `ground_hit`), plus accept ground if the ray hits within 1.5 x skin; Source tests the *hull* down 2 u but still demands normal.z >= 0.7 on the refined hit [S25] | S | 3.7.4 |
| 14 | "Never sleeps" piles (observed sensitivity to hertz/slop) | Sleep metric uses linear speed only and a hard threshold; chattering contacts keep resetting island timers | Point-velocity metric (linear + angular at extreme points) with 0.03-0.05 m/s and 0.5 s [S3, S13, S21], island timer = min over members, plus a damping ramp and a forced-sleep budget (3.6.4) | S | 3.6 |
| 15 | Fixed 60 Hz step, interpolation | Already present (`prev_pos/prev_rot`) | Keep; clamp frame time 0.25 s, alpha = accumulator/dt, slerp rotation [S31] | - | S31 |

---------------------------------------------------------------------------------------------------

## 3. Implementation briefs

### 3.1 Contact generation (need 1)

#### 3.1.1 Contract between narrowphase and solver [S12, S13, S17]
- A pair produces up to 8 manifolds (more only for meshes), each manifold has up to 4 points sharing one normal (A -> B). [S13: `B3_MAX_MANIFOLDS 8`, `B3_MAX_MANIFOLD_POINTS 4`]
- Point = { position on the reference surface (world or local to A), separation (negative = penetration), feature id, accumulated normal impulse }. Manifold = { normal, points[4], count, friction impulse (2D), twist impulse, rolling impulse } so warm starting covers all rows [S12].
- Positive-separation points are allowed (speculative) only within the speculative distance (2 cm = 4 x linear slop) [S13]. Linear slop 5 mm [S13] (the engine uses 3 mm and found stacks sensitive to it; keep it a tunable and sweep it).
- Normal orientation consistent (A -> B); handle swapped pair order by always ordering shape types (table dispatch with the larger type first) [S17].

#### 3.1.2 Box-box (and any convex polyhedron) by SAT [S16, S17]
Queries (all in a common frame, e.g. A's local space; boxes need no half-edge structure, hulls do):
1. Face query A: for each face plane of A (box: 3 axes x 2 signs), support point of B in direction -n, separation = dot(n, support) - d. Keep the max (least negative). Early out if > speculative distance. Repeat with B's faces against A. [S16: "find support point in opposite normal direction ... distance of that support point to the plane"].
2. Edge query: for every edge pair (eA, eB) that "builds a face of the Minkowski difference" (Gauss-map test below), axis n = normalize(eA x eB); skip near-parallel pairs (|cross| / (|eA||eB|) < 0.005 [S13 `B3_PARALLEL_EDGE_TOL`]); orient n away from A's centre (flip if dot(n, pA - cA) < 0); separation = dot(n, pB - pA) in O(1) (no support search) [S16].
3. Gauss-map pruning [S16]: edge e of a polyhedron is an arc on the unit sphere between the normals of its two adjacent faces. Edges of A and B produce a Minkowski face only if arc(A) (n1, n2) and arc(-B) (-m1, -m2) intersect. With a = n1, b = n2, c = -m1, d = -m2, the test uses scalar triple products: arcs intersect iff c and d lie on opposite sides of the plane through a, b (sign of dot(c, a x b) vs dot(d, a x b)), a and b lie on opposite sides of the plane through c, d, and both arcs are in the same hemisphere (sign test of dot(a, c x d) vs dot(b, c x d) combined with the first signs) [S16 slides 29-34]. Use edge vectors instead of face-normal cross products to dodge degenerate (triangle, double-sided) cases [S16 slide 35-36]. We recalled the exact sign combination from the slide code image, which the text extraction lost: validate against the brute-force 9-axis test (unit test T1) before trusting it. For boxes, 9 axes brute force is already cheap; pruning pays off for hulls (edges x edges).
4. Choose the axis of minimum penetration (max separation). Prefer faces over edges and one face over another with a bias so contact features stay coherent from frame to frame [S17 slide 96]. Concrete starting rule (our judgement, same idea as Box2D-Lite style relative/absolute tolerances): an edge axis replaces the best face axis only if `sep_edge > 0.95*sep_face + 0.1*slop` when both are penetrating (separations negative: closer to zero wins), and face B replaces face A only with the same rule. Apply the previous frame's winning feature first (SAT cache, 3.1.4).
5. Face contact: reference face = winning face; incident face = most anti-parallel face of the other body (minimum dot of normals). Clip the incident polygon against the side planes of the reference face (Sutherland-Hodgman); do NOT clip against the reference plane itself (extra points do not help stability) [S16 slide 47, S17 slide 91-92]. Keep points whose separation to the reference plane <= speculative distance; project them onto the reference face (improves coherence and makes the reduction planar) [S17 slide 93]. Store feature id per point = (reference face index, incident face index, clip-edge/vertex id the point came from).
6. Edge contact: closest points between the two edge segments; contact point = midpoint; normal and depth from the SAT axis [S17 slide 94-95]. One point.
7. Reduction to 4 points when clipping gives more (incident faces with > 4 vertices, hulls) [S17 slides 103-112]: (i) start with the deepest point (or an extreme point in a fixed direction for coherence); (ii) add the point farthest from it; (iii) add the point maximising the absolute triangle area with those two; (iv) add the point that adds the largest area on the opposite side, evaluated with signed area against each triangle edge (only edges where the candidate lies outside); extreme-points-along-two-axes is the alternative but gives wrong sets for rotated polygons [S17 slides 113-115]. For a box face vs box face the clip yields at most 8 points: this reduction is cheap.
8. Coplanar faces: when the supporting feature is a face made of several coplanar triangles the clipper sees only part of it; ensure authored shapes have large faces and sharp edges (10 degree minimum between adjacent faces) [S17 slide 96]. Relevant to future hulls, not boxes.

Data layout (our judgement): `struct Manifold { pair: (u32,u32), normal: Vec3, n: u8, pts: [ManifoldPoint;4], friction: Vec2, twist: f32, roll: Vec3, sat_cache: {kind:u8, idx_a:u8, idx_b:u8} }`; `ManifoldPoint { anchor_a: Vec3 (local), anchor_b: Vec3 (local), base_sep: f32, id: u32, normal_impulse: f32 }`. Local anchors allow per-substep separation updates without re-running the narrowphase [S1].

#### 3.1.3 Persistence and feature matching
- Prefer one-shot manifolds over incremental ones: incremental needs >= 4 frames to become stable and produces artificial torque in the first frames, even rotating bodies out of the world [S17 slides 15-26].
- Warm start by feature id: for each new point find the old point with the same id and copy its accumulated impulse; if no id match, accept an old point within 1 cm (Jolt keeps lambda when old and new points are within 1 cm, `mContactPointPreserveLambdaMaxDistSq` = 1e-4 m^2) [S21]. Reset friction/twist/rolling impulses to zero if the manifold normal rotated by more than ~5 deg (Jolt merges manifolds only within cos 5 deg [S21]) (our judgement for the reset).
- Contact recycling / body-pair cache: skip the narrowphase while the relative pose change since the last compute is below about 1 mm and 2 deg (Jolt [S21]) or, if you keep updating separations via local anchors, up to 5 cm and 10 deg (Box3D [S13]); invalidate on larger change. Gregorius: "contact performance is not about SAT vs GJK, it is about not calling either" and reports order-of-magnitude speedups from coherence [S17 slide 98].

#### 3.1.4 SAT cache
Store the last winning separating axis (feature type + indices). Next step: if it is still separating (separation > speculative distance), exit immediately; if previously overlapping, rebuild the manifold from the same features and verify it is still the minimum within a tolerance; fall back to the full query only when verification fails [S17 slide 98, S12 `b3CollideHulls` SAT cache]. Expected to remove most of the narrowphase cost for resting stacks.

#### 3.1.5 Sphere and capsule cases [S17 slides 37-78]
- Sphere-sphere: separation d = |c2 - c1| - r1 - r2; normal = normalised centre difference; point = midpoint of the two surface points (not of the centres); coincident centres: any normal (up) or no contact.
- Sphere-capsule and capsule-capsule: closest points between point/segment or segment/segment; then treat as sphere-sphere around the closest points. Parallel capsules (segments nearly parallel): clip segment 2 against the side planes of segment 1 to produce two points so that stacked/lying capsules are stable [S17 slide 65-66]. Degenerate overlap of segments: normal from the cross product, else any perpendicular.
- Sphere-box: shallow (centre outside): closest point on box (clamp in box space), normal = centre - closest; deep (centre inside): minimum face distance, normal = that face normal, point = projection onto the face [S17 slides 53-57].
- Capsule-box (replaces the 3-sample test): transform the segment into box space. Shallow (segment outside): closest points segment/box -> single point, then add a second point if the normal is parallel to a box face (iterate faces; if normal ~ face normal within tolerance, call it the reference face and clip the segment against its side planes, project points to the face, depth = distance - r) [S17 slides 70, 76-77]. Deep (segment intersects box): SAT with the 3 face axes and the 3 (segment x box edge) cross axes; face winner -> clip segment against reference face side planes; edge winner -> closest points between segment and edge [S17 slides 71-75].
- Capsule axis = local Y in this engine; a capsule is a segment plus radius, so no special "up" handling [S17 slide 30].

#### 3.1.6 GJK / EPA / MPR: only where needed
- For convex-convex *distance* and for casts/TOI of hulls use GJK; for *overlap* with penetration use SAT, not EPA: Gregorius' pipeline is GJK for disjoint shapes and SAT for overlapping ones and does not use EPA at all [S17 slides 34-36]. Box3D keeps a GJK-style cache for TOI/distance and a SAT cache for hull-hull [S12].
- MPR/EPA are not needed for boxes, spheres, capsules, or for hulls of <= 64 vertices (our judgement: choose a hull vertex/face cap such as Box3D's 128 [S13], but 64 is enough for debris).
- Hull creation rules worth copying [S12]: reject hulls thinner than max(linear slop, 0.1% of largest extent); special-case thin boxes down to 20% of slop; minimum capsule length = slop.

#### 3.1.7 Convex or box vs heightfield / triangle meshes [S17 slides 99-101, S12, S21]
1. Midphase: query the heightfield grid (or mesh BVH) with the shape's AABB expanded by the speculative distance; yields triangles (2 per 513x513 cell).
2. Each triangle is treated as a double-sided convex polygon and run through the same convex-convex routines ("no special code is needed") [S17 slide 101]. Box vs triangle SAT axes: triangle normal, 3 box face normals, 9 (box edge x triangle edge) axes. Clip the triangle against the box reference face or the box incident face against the triangle (triangle as reference face when its normal wins).
3. Merge: gather manifolds of all triangles; merge manifolds whose normals are within cos 5 deg [S21 `mContactNormalCosMaxDeltaRotation`] into one with <= 4 points via the reduction in 3.1.2-7; keep different-normal manifolds separate up to the manifold cap [S13].
4. Keep a small rest offset on meshes so a body sits slightly off the surface: Box3D uses 5 mm (`B3_MESH_REST_OFFSET`, "reduces ghost collisions and assists CCD on meshes", must be >= slop and < speculative distance) [S13].
5. Cost control: heightfield cells under a resting body are the same every frame; cache by cell range + SAT cache; skip midphase while the body is within the recycling tolerance (3.1.3).

#### 3.1.8 Eliminating ghost (internal-edge) collisions
Background: Box3D's `identifyEdges` builds adjacency data for smooth inter-triangle normals and suppresses internal-edge collisions between adjacent triangles; this is its 3D "ghost collision" handling [S12]. Jolt marks each triangle edge active or inactive; an edge is active when the angle between the two triangles exceeds a threshold, 5 degrees by default; on an inactive edge the contact normal is the face normal, on an active edge it may lie between the two face normals [S19]. Jolt's "enhanced internal edge removal" works only between shapes of the same compound/mesh, i.e. it needs adjacency data [S19].
Algorithm for this engine (our judgement, composed from the above):
1. Heightfield: edge (i,j) between two adjacent triangles is *internal-flat* when the angle between their normals < 5 deg (compute from heights on the fly or precompute one byte of flags per cell). Per triangle store 3 edge flags {active-convex, active-concave, inactive}.
2. When SAT picks an edge-edge or vertex feature on a triangle edge that is inactive, discard that axis (take the next best face axis); when it is active-convex, keep the axis only if the resulting normal lies inside the cone spanned by the two adjacent face normals (otherwise replace the normal by the nearer face normal); active-concave: ordinary face contacts from both triangles are already correct.
3. Tiled static boxes: at level build, for each static OBB face find neighbour boxes whose face is coplanar (distance < 1 mm, normals equal within 0.5 deg) and overlapping or touching; mark the shared edges internal. Better: union coplanar-touching faces into one polygon and generate contacts against the polygon (so there is no seam at all). Remaining option: merge touching aligned boxes into one larger OBB when the union is a box (common for floors/walls).
4. Hull-vs-hull seams on compound bodies are a non-issue for dynamics because the children belong to one rigid body and are treated as one contact set; apply the same internal-edge flags only to *static* compounds.
5. Cheap guard that also helps speculative contacts: ignore a contact whose normal makes the closing speed along the *face* normal of the touched feature negative while the contact point lies within `rest offset` of the seam and the body is moving tangentially (our judgement; use only if 1-3 are insufficient).
Pitfalls: threshold too low removes real small steps (5 deg is Jolt's default); merging manifold normals across a real crease below 5 deg slightly rounds the crease (acceptable).

Unit tests (3.1):
- T1 SAT parity: random box pairs (100k), compare pruned SAT against brute-force 15-axis result; separations must match within 1e-5 and the winning feature class must match except ties.
- T2 Manifold coherence: box rests on box with random yaw; over 600 steps the set of feature ids stays constant (no flicker) and manifold has 4 points when faces are parallel.
- T3 Reduction: feed 8 co-planar points of two overlapping squares at random rotation; the 4 selected points must have at least 90% of the convex-hull area of the full set (Gregorius' criterion: max-area 4-subset) [S17 slide 104].
- T4 Capsule-box: capsule lying on a box top gives 2 contacts; resting capsule on an edge gives 1; standing capsule on top gives 1.
- T5 Ghost: sphere and box slid at 5 m/s across the seam of 2 and of 64 abutting static boxes must not deviate in height by more than 1 mm nor change speed by more than 1% (measures spurious impulses); same on a heightfield with a planar slope (all triangles coplanar).
- T6 Speculative wall: sphere moving 30 m/s parallel to a wall 0.3 m away must have zero normal impulse; same grazing a box corner.
- T7 Determinism: two runs bitwise identical (existing `state_hash`).

### 3.2 Solver quality (need 2)

#### 3.2.1 Which solver [S1, S15, S22, S12]
- Catto's Solver2D comparison: PGS with Baumgarte < PGS_NGS (+block) < TGS-soft ("Soft Step") in robustness; stiff, stable stacking in TGS_Sticky comes from persistent friction anchors, not warm starting [S1]. Soft Step = sub-stepping + warm starting + soft constraints + relaxation [S1]. Box3D uses it for 3D and calls the speculative + TOI design "more stable than 2.4 in almost every way (mass ratio, chains, stacks) but behind the 2.4 NGS block solver for vertical box stacks, judged not worth the cost" [S15]. This matches the engine's chosen approach and its observed weakness (tall stacks).
- XPBD (Müller 2020): 20 substeps x 1 iteration; position-level; handles mass ratio (1 g carrying 1 kg) and joint chains well, and its Figure 10 shows sub-steps beat iterations for a fixed budget (100-bunny chain) [S22]. Differences: position-based friction/restitution need an extra velocity pass [S22]. Verdict (our judgement): keep Soft Step (already built, deterministic, cheap) and borrow XPBD's evidence for "more substeps, 1 iteration"; do not rewrite.
- Why sub-stepping beats iterations: smaller h reduces linearisation error and nonlinearity (Taylor argument) and makes soft constraints stiffer for the same stability, since hertz may go up to a quarter of the *substep* rate; one big step with n iterations converges the linear system only and leaves error in geometry, anchors and angular terms [S1, S22]. Cost: each substep re-evaluates separations from stored local anchors (cheap) but runs all rows again; no narrowphase per substep [S1].

#### 3.2.2 Schedule per step (exact order) [S1, S14]
```
prepare: build rows from manifolds (effective masses, local anchors, base separation), joints
for substep in 1..=N:                          h = dt/N
    integrate velocities (gravity, damping, gyroscopic term 3.2.6)
    warm start (apply stored impulses)
    solve joints, then contacts with bias (soft: massScale, impulseScale, biasRate)
    integrate positions (store delta position/rotation; clamp rotation per substep to 0.25 pi [S13])
    relax: solve joints, contacts again with bias disabled (no position update)
restitution pass (once, after substeps)
store impulses to manifolds
```
Order inside a contact row in Box3D (from the 3D solver): normal rows over the manifold points first, accumulating the total normal impulse; then twist, then rolling resistance, then the central tangential friction clamped by mu x total normal impulse of that pass [S14]. The existing engine solves friction *before* normal (Catto's 2D guidance). Treat the order as an experiment (T-S2) since the 3D reference differs; friction last sees the fresh normal load.

#### 3.2.3 Soft constraint formulas and parameters
Given hertz f, damping ratio z, substep h: w = 2 pi f; a1 = 2z + h w; a2 = h w a1; a3 = 1/(1+a2); biasRate = w/a1; massScale = a2 a3; impulseScale = a3. Incremental impulse = -massScale * m_eff * (vn + biasRate * s) - impulseScale * accumulated_impulse [S1]. Origin: the constraint is an implicit-Euler spring with k = m_eff w^2, c = 2 m_eff z w, so tuning is by frequency and damping ratio, independent of mass [S4]. Static-vs-dynamic: double the hertz [engine, after S1]. Rules and values:
| parameter | value | source |
|---|---|---|
| substeps | 4 at 60 Hz (more improves long chains, 8 used for the scissor-lift sample) | S2 |
| contact hertz | 30, and never above 0.25 x substep rate (60 Hz at 4 substeps) | S3, S1 |
| contact damping ratio | 10 (Box2D 3.1 default; heavily over-damped, so no spring-back) | S3 |
| push-out speed cap (contactSpeed) | 3 m/s | S3 (the engine uses 3) |
| linear slop | 5 mm (Box3D), engine 3 mm; sweep 2-5 mm | S13 |
| speculative distance | 4 x slop = 2 cm | S13, S21 |
| restitution threshold | 1 m/s; restitution iterations 2 | S3, S21 |
| max linear speed | 400 m/s in Box2D (engine 200: fine) | S3 |
| max rotation per step | 0.25 pi; at 0.5 pi CCD breaks | S13 |
| joint hertz | below half the step rate for the stability limit; start at 60 Hz with z = 2..5 (our judgement) | S2 (limit), our judgement |
| velocity/position iterations if you used PGS instead | Jolt: 10 + 2, baumgarte 0.2, slop 0.02 | S21 (context only) |
Pitfall from the engine author's sweep: tiny changes in slop (0.01 vs 0) changed an 8-stack drift by 10x and the 300-pile sleep time chaotically. Treat slop, hertz and the sleep thresholds as one tuning set and re-run the pile benchmark over >= 5 seeds after any change.

#### 3.2.4 Stability at high mass ratios and tall stacks
Analysis (our derivation; verify with T-S1/T-S3): a soft contact behaves as spring k = m_eff w^2. A body of mass M resting on a lighter partner of effective mass m_eff compresses it by x = (M/m_eff) g / w^2 (statics) -> for M/m_eff = 1000, w = 2 pi 30 -> x = 0.28 m; at 60 Hz 0.069 m. For an n-box stack of equal mass each contact carries (n-k) boxes: x_k = (n-k) g/w^2 with m_eff ~ m, so total squash = n(n-1)/2 * g/w^2: 16 boxes at 30 Hz -> 35 mm, at 60 Hz -> 8.7 mm, at 120 Hz (8 substeps) -> 2.2 mm.
Ranked techniques:
1. Raise stiffness through substeps: 8 substeps allows 120 Hz (cap 0.25 x 480 Hz); apply per island only where the island's contact-chain depth > 6 or where a high mass ratio exists (cost ~2x for those islands) [S1, S22] (our judgement for the adaptive rule).
2. Mass-ratio limiting in contact rows (our judgement; common practice in game solvers, not sourced here): when both bodies are dynamic and inv_mass ratio > R (start R = 10), raise the heavy body's inverse mass in that row to ratio R x lighter; the heavy body is then slightly pushed by the light one, but sinking stops. Never apply to joints or character proxy contacts.
3. Rigid position pass for deep penetrations (see fix #2).
4. Friction: one anchor per manifold at the weighted centre, 2x2 effective mass, tangential clamp mu x sum of normal impulses; per-point friction weight 2 - separation/speculative_distance clamped [1e-10, 1] so speculative points hardly count [S14]. Add twist row (limit = mu x sum(lever_i x N_i)) and rolling row (limit = rolling_resistance x sum N) [S14]. Persist friction impulses (warm start) [S14].
5. Two-pass shock propagation for islands taller than ~12 contacts: bottom-up pass recording the impulses not absorbed by the bottom body, then top-down reapplication plus constraint correction [S35]. Evidence is qualitative (10-box stack, large mass ratio, Jenga) and the page gives no cost, so prototype only if 1-4 fail.
6. Sleep tall stacks quickly once settled (3.6.4) so they stop accumulating drift.
7. Warm starting reacts badly to sudden load removal (accumulated impulse overshoots), which can make a stack "pop": clamp accumulated impulses every substep and consider scaling warm impulses by 0.9-1.0 only if popping appears [S6] (our judgement for the scale).
8. Content rule: similar densities across stacked shapes [S12 example].

#### 3.2.5 Restitution [S3, S14, S22]
- Apply once after the substeps. A point is armed if restitution > 0, pre-solve relative normal speed < -threshold (1 m/s) and the point carried compression impulse; its target velocity is -e x pre-solve normal speed and the extra impulse is capped by an allowance tied to compression so energy cannot rise; track restitution impulse separately [S14]. Combine: restitution = max, friction = sqrt(muA muB) [S2]. 2 iterations [S3].
- XPBD variant uses threshold |vn| <= 2 |g| h (twice the velocity gravity adds per substep) to avoid jitter [S22]: with g = 9.81, h = 1/240 that is 0.082 m/s; Box2D's 1 m/s threshold is the more conservative game value.

#### 3.2.6 Gyroscopic torque [S7]
Per substep, after the explicit torque update, solve in body space: given q, body-space inertia Ib (diagonal for our shapes), omega1 world: wb = R^T omega1; residual f = h * (wb x (Ib wb)); Jacobian J = Ib + h*(skew(wb) Ib - skew(Ib wb)); one Newton update wb' = wb - J^-1 f; omega2 = R wb'. Costs one 3x3 solve per awake non-spherical body; Box3D defaults to 1 iteration [S13]. Without it, a tumbling capsule/plank loses its rotation, visible in throws [S7]. Pitfall: skip spheres and bodies with isotropic inertia. Test: torque-free box with spin about the intermediate axis must flip periodically (Dzhanibekov effect) and conserve |L| within 1% over 10 s.

#### 3.2.7 Other numerical hygiene
- Keep positions as base + accumulated delta within the step: reduces round-off far from the origin (Catto tested ragdolls 30 km out) [S1]. The engine already follows the delta-position bookkeeping [S1 via guide notes].
- Rolling resistance model: max torque = rolling_resistance x radius x normal force; drive relative angular speed to zero capped at that torque [S2]. Engine's 0.05 coefficient is in the same family.

Unit tests (3.2):
- T-S1 Sink law: box of mass M on a box of mass m on the ground: steady penetration of the upper pair matches (M/m) g/w^2 within 20% before the fix; after the mass-ratio clamp it drops below 1 cm at ratio 1000.
- T-S2 Stack: n = 8, 16, 24, 32 boxes (0.5 m cubes, mu 0.6) stay within 5 cm top drift and 1 deg tilt for 10 s; report max stable n for (4 substeps/30 Hz), (8/60-120 Hz), with/without anchor friction.
- T-S3 Energy: bouncing ball (e = 0.5) rebound height ratio 0.25 +/- 0.03; resting ball produces no jitter above the restitution threshold.
- T-S4 Friction: box on a 30 deg slope with mu 0.6 stays; with mu 0.5 slides; sliding speed within 5% of analytic.
- T-S5 Gyro as above.
- T-S6 300-body pile sleeps within 6 s for 5 seeds; fail if any body awake after 10 s.

### 3.3 Continuous collision (need 3)

Failure modes:
- Speculative contacts: predict contacts before touch and limit approach speed to remaining gap / h. Cheap and parallel, but "speculative constraints may be invalid and cause ghost collisions" at corners/edges, and restitution needs special handling because speed is already zero at impact [S5]. Box2D 3 made speculative + TOI hybrid: speculative handles most, TOI handles dynamic-vs-static leftovers; skins are no longer needed [S15].
- Conservative advancement (CA): advance time by dist / (relative speed + omega x max radius); safe but may need hundreds of iterations when shapes are close but not hitting (a rotating triangle near a plane: iterations double when the gap halves); Catto prefers bilateral advancement: use a separating axis to let the separation function go negative, bracket the root, bisection [S5].
- Stop-at-TOI causes visual hitches (lost time); sub-stepping from TOI is expensive [S5]. Box2D stops the body at the TOI at end of step and lets the next step resolve; no events from that phase [S2]. Jolt's LinearCast: after the move, cast the shape back from old to new pose, move back to the hit ("time stealing"); long fast-rotating objects can still tunnel because the rotation is applied fully before the cast [S19].

What shipping engines do (summary): Box2D/Box3D: CCD vs statics by default (`safetyFactor` 0.5 gates when it kicks in), bullets vs everything except other bullets, used sparingly; max rotation per step 0.25 pi [S2, S3, S13]. Jolt: `Discrete` default; `LinearCast` per body when it moves > 0.75 x inner radius per step, max penetration 0.25 x inner radius [S19, S21]. Recommendation for this engine (our judgement):
1. Contact generation margin: fixed 2 cm (4 x slop) for all pairs [S13, S21]; remove the velocity-scaled margin up to 2 m (cause of fix #6) once the TOI path covers fast bodies.
2. CCD gate per body: needs TOI if displacement this step > 0.5 x min(half extents) (our judgement, similar in spirit to Box2D's safety factor [S3] and Jolt's 0.75 x inner radius [S21]).
3. Sphere/capsule vs static: analytic sphere sweep (exists). Box vs static: sweep the body's *core* (a shrunken sphere at the centre with radius = inner radius) plus swept AABB test; for rotating long boxes use bilateral advancement using the separating axis from the last SAT [S5].
4. Resolution: move the body to TOI minus a small rest gap (>= slop) and zero only the velocity component along the hit normal for that step ("TOI stop"); the next step resolves restitution. Accept the lost sliver of time for small debris (not visible), but for the player's thrown/projectile props use sub-stepping from TOI (re-run the solver over the remaining fraction) if hitch is visible (cost is one extra mini-step for few bodies) [S5].
5. Bullets: opt-in flag (grenades, thrown props, fast debris) enabling sweeps against dynamic bodies; exclude bullet-vs-bullet [S2]; cap count to ~16.
6. Always clamp speed: max linear 200-400 m/s [S3], max rotation per step 0.25 pi [S13]; thick floors (extend the heightfield skirt 2 m) as the cheapest anti-tunnel measure [S5 "make the floor thicker"].
7. Speculative contact quality: keep Box3D's friction weighting so speculative points do not contribute friction [S14]; do not let speculative points create a restitution event.

Unit tests (3.3): sphere 0.05 m at 200 m/s toward a 0.1 m thick wall, 1000 random incidence angles, no tunneling; box 0.3 m spinning 40 rad/s hitting a thin static plank; fast sphere skimming a wall's plane from outside (no velocity change: T6); two bullets crossing do not collide; step cost does not rise by more than 5% when 200 bodies are slow.

### 3.4 Joints and the grab constraint (need 4)

#### 3.4.1 Framework: joints as soft constraints in the same substep loop [S1, S2, S12, S22]
Each joint contributes 1D rows solved exactly like contact rows: row = (J, C, softness). For a ball joint: C = (pB + rB) - (pA + rA) (3 rows or a 3x3 block: K = (mA^-1 + mB^-1) I - skew(rA) IA^-1 skew(rA) - skew(rB) IB^-1 skew(rB)); impulse = -massScale K^-1 (Jv + biasRate C) - impulseScale accumulated (matrix form of 3.2.3). Rows per type (our judgement from standard constraint structure, parameter styles from S2/S12):
| joint | rows | parameters |
|---|---|---|
| ball (spherical) | 3 point | optional cone limit (example half angle 0.25 pi) and twist limit (+-pi/6), alignment spring hertz 5, z 0.7, motor max torque [S12 examples] |
| hinge (revolute) | ball + 2 angular rows | limit lower/upper (example -0.5 pi..0.25 pi), motor speed + max torque; speed 0 with small max torque = friction [S2, S12] |
| distance / rope | 1 row along the anchor line | rigid, or spring (example hertz 2, z 0.5), min/max length, rope = only when length > max (one-sided) [S2, S12] |
| weld (fixed) | ball + 3 angular rows | linear/angular hertz 0 = rigid, else soft (example z 1); chains of welds flex, expect this [S2, S12] |
| prismatic (slider) | 2 translational + 3 angular rows | limits (example -5..2.5 m), motor max force [S2, S12] |
Soft limits: speculative handling like contacts (if C > 0 inactive but bias = C/h). Hertz must be below half the step rate [S2]. Rigid mode: hertz 0 (no softness) or a high hertz near 0.25 x substep rate.
- Joint solve order each substep: joints first, then contacts (our judgement), both before relax; both warm started, accumulated impulses stored.
- Islands: a joint unions its two bodies (union-find) and keeps them awake together; joints between static/kinematic bodies only act on the dynamic one; "a joint touching only static/kinematic bodies has no effect" [S12].
- Mass ratio and chains: sub-stepping helps long chains (100-bunny chain elongation is lowest with 20 x 1 vs 1 x 20) [S22]; 4 substeps is the Box2D default and "more improves long chains" [S2]. For a hanging chain of 10+ links (lamp, cable) use 8 substeps for that island or limit link mass ratio to 1:4 (our judgement).
- Joint-contact conflict: do not create conflicting constraints, e.g. neighbouring ragdoll thighs colliding near their pivot jitter; disable collision between jointed bodies (filter joint) or shrink shapes [S12].
- Breakable joints: after the substep loop, joint reaction force = accumulated impulse sum / dt (impulse accumulated over substeps divided by step dt) and torque likewise; break when > threshold (box3d exposes reaction force/torque getters for this [S12]). Start values (our judgement): hanging prop joint threshold = 8 x m g; crate weld pieces 3 x m g plus an impact term from the contact impulses of 3.5.
- Mass properties of compounds: sum child inertias with the parallel-axis theorem I = sum(I_i + m_i(|d|^2 E - d d^T)) about the combined COM (textbook; Mirtich NOT READ).

#### 3.4.2 Gravity gauntlet "grab" constraint
Reference behaviour (Half-Life 2 physcannon [S30]): hold target = eye + forward * (24 u + 2 x radius + prop offset), i.e. close to the player and scaled by the object's size; trace from the eye to the target and shorten the hold distance against walls (if the hit is < 50% of the path hold at half the radius, otherwise at distance minus radius); pitch of the hold direction clamped to +-75 deg; keep the object at least one radius from the player body; a "shadow controller" drives the object with caps maxSpeed 1000 u/s (~19 m/s), maxAngular 3600 deg/s, damping factor 1; the angular allowance is multiplied by a contact factor that falls toward 0.1 when the held object touches a heavy/immovable object and recovers at 2 per second; held object mass is set to 1 (per part divided by max(1, parts/7.5)) with rotational damping 10 and drag off, original mass restored on release; error timer: grace period 1 s then drop if distance error > 12 u (~0.23 m) (error halved when speed-capped); drop when the player stands on it; launch force 1500; pickup trace 250 u (~4.8 m), pull force 4000 for objects farther than the hold range, cone dot 0.97; release clamps velocity to 1.5 x walk speed and 720 deg/s [S30].
Our design (our judgement, built from [S30] and Box3D's motor joint recommendation to drive a kinematic target and connect with a motor joint [S12]):
1. State: held body B, grab local offset g (point on B in B's space picked at grab time), target pose T (position from the hold rule, orientation = player yaw * the orientation offset captured at grab, optionally snapped to the nearest 90 deg about the yaw axis).
2. Position spring-damper as a soft constraint (3 point rows from anchor g on B to T.pos): hertz 6-8 (limit well under substep Nyquist), damping ratio 1 (critically damped), plus a max-force clamp per row: F_max = 25 x m x g (in impulse form: clamp accumulated impulse <= F_max x h). Add a speed cap |v| <= 18 m/s on the corrective velocity [S30 maxSpeed ~19 m/s]. Use the effective mass method so tuning is mass-independent [S4].
3. Orientation spring: angular soft constraint (3 rows) toward T.rot with hertz 4, damping 1, max torque ~ I x 3600 deg/s^2 and a speed cap 10 rad/s; scale the cap by the contact factor (down to 0.1 when the held body is touching static geometry or a heavy dynamic body, recover at 2/s) [S30]. This gives "torque to orient" while preventing the held crate from wrenching free when wedged.
4. Collision stays ON between the held body and the world (so it cannot be pushed through walls: the solver resists and the spring's max force is bounded); collision OFF (layer filter) between the held body and the player's proxy capsule so it does not shove the player; additionally the controller's push logic excludes the held body.
5. Wall/limit rules: hold distance trace as in [S30]; the target must lie inside the player's reachable sphere (<= 3 m from the eye); the target is never allowed inside static geometry: sweep the held body's shape from the eye to the target and clip the target at the hit + rest gap (our judgement; stronger than [S30]'s single trace).
6. No flight/ push-through exploits: the reaction force on the player is ignored (player is kinematic: no impulse feedback); drop if the player's ground body is the held body, if the held mass > 400 kg (heavy things cannot be held, use an "ineffective pull" instead), if the spring error > 0.25 m for > 0.5 s after the 1 s grace (the [S30] rule), or if the target line of sight is blocked for > 0.3 s (our judgement).
7. Held body must not sleep; wake neighbours it touches; keep CCD flag on while held.
8. Throw: on release apply impulse J = m x v_throw along the view direction with v_throw = 20 m/s (our judgement; [S30] launch force 1500 and release clamps) minus the clamp to 1.5 x sprint speed for plain "drop"; add spin from the offset grab point.
9. Heavy/mass handling: temporarily cap the held body's effective mass seen by contacts to 4x the lightest neighbour (mass-ratio clamp 3.2.4-2) so it cannot crush smaller props through the soft constraint; do not change the real mass (the [S30] approach sets mass 1, which makes thrown objects feel light and breaks stacking on release).
Tests: held 20 kg crate pushed into a wall by a 12 m/s swing never penetrates more than 2 cm and recovers; held body orientation converges within 0.4 s; player cannot ascend by holding a body under their feet; chain of 10 held-and-dropped crates leaves no energy gain (kinetic energy after release <= energy that the spring supplied).

### 3.5 Destruction that is affordable (need 5)

Reference models:
- Blast (NVIDIA): authoring-time chunk hierarchy; "support" chunks form an exact cover of the volume; a support graph links neighbouring support chunks with bonds (surface centroid, normal, area; health); damage applied at a location with a radius reduces bond/chunk health through a user material function; bonds at or below zero health are broken; island detection on the support graph creates new actors; actors connected to the world are static/kinematic ("world-bound"); leaf chunks are managed by the game; runtime fracture is not supported in the version read (pre-fractured only) [S34].
- Müller et al. 2013 (volumetric approximate convex decomposition for dynamic fracture) was NOT READ, so we draw nothing from it beyond its title (N1).

Plan for this engine (our judgement, constrained by "no convex hulls, no compounds yet" and a 2 ms budget):
1. Assets: each destructible has a `FracturePlan` authored offline (by `kiln_procgen` / a Voronoi or plane-slicing tool): pieces[] each with: local transform, visual mesh range, collision shape = a *box* fitted to the piece (oriented, minimum volume from PCA of the piece vertices, shrunk 2-4% so adjacent pieces do not overlap), mass fraction, material; bonds[] = (i, j, strength) built from touching piece faces (area-weighted); `world_bonds` for pieces that touch the ground/support. Pieces are convex by construction (Voronoi cells), and approximating each by its fitted OBB keeps collision at box cost. Convex hull collision (3.1.6) is a later upgrade for large pieces only.
2. Before fracture the object is ONE rigid body with a compound/multi-shape or a single box (cheap). Fracture happens in three tiers:
   a. Whole-object break: all bonds broken, N pieces spawn as N dynamic bodies.
   b. Partial break (machines, walls): apply damage to bonds; union-find over unbroken bonds (+ world bonds) gives groups; each group becomes a body (multi-shape body: this is why the engine needs compounds, 3.1 fix #10) or, until compounds exist, the group stays as one body with its pieces rendered together and only the *broken-off* pieces become bodies (tiered fallback).
   c. Cosmetic debris: tiny shards spawn as sphere/box particles with a very short lifetime, no gameplay collision beyond the world.
3. Damage events: contact impulse above a per-material threshold at a contact point -> damage = (impulse - threshold) x factor at that point (radius ~ piece size); explosion -> radial damage (3.5.1); gauntlet slams -> impulse. Resolve all damage of a step in a deterministic order (sorted by body index) then run union-find once.
4. Velocity of new bodies: inherit the parent's linear + angular velocity at each piece COM (v + w x r) plus the explosion/impact impulse distribution; masses from the mass fractions so total mass is conserved.
5. Budgets (our judgement, to be tuned with the 2 ms CPU budget): max active debris bodies 250 (beyond this the oldest/smallest sleeping ones fade and are removed first); piece lifetime 8-12 s after sleep or 20 s total; pieces under 0.5 kg despawn after 4 s asleep; debris collision layers: debris vs world + gameplay props only (debris-debris OFF for pieces < 2 kg) which removes the O(n^2) pile cost; pieces below a size threshold become static decals on sleep; hard cap of 40 newly fractured pieces per step (queue the rest to following steps in order); fracture one object per step per frame budget of 0.3 ms.
6. Chain reactions: explosions queue (deterministic order, 2-3 tick delay between triggers) so one step never runs an unbounded cascade; barrels have `max_triggers_per_step`.
7. Joints for partially broken machines: bonds can be implemented as breakable weld joints (3.4) for a few big pieces (< 20), and as union-find bonds for many small pieces (cheaper: no solver rows until broken).

#### 3.5.1 Explosion impulse model (our judgement; Unreal's radial impulse offers constant/linear falloff, no occlusion, per snippet N4)
For each body whose AABB intersects the explosion sphere (centre c, radius R):
1. Visibility: cast 1 ray from c to the body's COM and up to 4 more to AABB corner/face points; visibility v = fraction of unblocked rays (blockers = static geometry and bodies heavier than 50 kg). v = 0 skips the body. Cost bounded by <= 5 rays x bodies in sphere; cap 64 bodies per explosion, nearest first.
2. Falloff: d = distance from c to the closest point of the body's shape (not the COM) to avoid huge shapes feeling nothing; w = (1 - clamp(d/R,0,1))^p with p = 2 (pressure-like; linear p = 1 for stylised); impulse magnitude J = J0 x w x v; J0 chosen so a 10 kg body at d = 0 receives dv = 25 m/s: apply as impulse J = m_eff x dv_target so heavy props still move visibly but sub-linearly: dv = dv0 x w x v x (m_ref/(m + m_ref))^0.5 with m_ref 20 kg (our judgement).
3. Direction: from c toward the closest surface point, plus an upward bias of 0.3 (so crates hop); apply at the point p = closest surface point blended 70/30 with the COM: torque arises from r = p - COM, with |r| clamp 0.5 x body radius to avoid absurd spin; clamp resulting |omega| <= 25 rad/s.
4. Damage: damage = D0 x w x v applied to bonds/chunks (3.5) and to enemies; keep the same visibility.
5. Chain reaction: barrels in range take damage; trigger when health <= 0 with a 2-6 tick delay (ordered by distance) (our judgement).
6. Wake and CCD: wake all affected bodies; set bullet flag for 0.5 s for lightweight props hit hard (> 30 m/s).
Tests: barrel next to a 1 m thick wall causes no motion behind the wall; reproducible result (bitwise) for two runs; total impulse monotone decreasing with distance; no body leaves the world faster than max speed.

### 3.6 Broadphase, islands, sleeping, performance (need 6)

#### 3.6.1 Dynamic AABB tree [S8, S13]
- Fat AABBs so that small moves cause no tree update: margin fraction 0.125 of shape extent capped at 0.05 m (Box3D `B3_AABB_MARGIN_FRACTION`, `B3_MAX_AABB_MARGIN`) [S13]; engine uses a fixed 0.1: not wrong, but a fraction-based margin prunes more pairs for small debris.
- Insertion by surface-area heuristic: cost of attaching leaf L to node N = SA(union) + inherited increase up the path; choose the sibling by branch-and-bound with a priority queue (best-first, prune when lower bound exceeds best cost) rather than greedy descent [S8].
- After insertion walk back up, refit boxes and apply tree rotations (4 possible rotations; choose the lowest surface area) to fix the sorted-input degeneration of incremental SAH insertion [S8; rotations after Kensler 2008].
- Pair finding: query each moved proxy against the tree once per step; persistent pair set keyed by sorted (idA,idB) (the engine already sorts and dedups); keep pairs while fat AABBs overlap.
- Static geometry in a separate tree (never moves) to halve cost; the heightfield is handled by grid, not the tree.

#### 3.6.2 Islands [S18, S19]
- Union-find over bodies connected by touching non-sensor contacts (manifold with points) and joints; static bodies never link islands. Jolt rebuilds islands from scratch every step with union-find and path compression, worst-case time O(N) in practice, and builds an array of body indices per island [S18]. Sleep/wake whole islands [S19].
- Deterministic ordering: iterate bodies in index order; choose the union root as the lowest index; process constraints sorted by (min body idx, max body idx, feature id); no hash-map iteration (the engine already does this).
- Large-island splitting is for parallelism and graph colouring [S15, S21]; single-thread engine can ignore it.

#### 3.6.3 Cache-friendly layout (context only) [S15, S13]
Box3D: contact constraints are graph-coloured (24 colours) so constraints in a colour touch distinct bodies, enabling SIMD (AVX2) and threads for the contact solver, which is the bottleneck; overflow constraints are solved single-threaded; body state gathered/scattered per colour [S13, S15]. For us: keep rows in a flat SoA array in solve order (sorted by island, then by body index) to improve cache hits; do not add colouring until the single thread budget is exceeded at ~600+ active bodies (our judgement). Sleeping bodies leave the awake arrays (compaction by island).

#### 3.6.4 Sleep that does not leave "never sleeps" piles
Criteria in shipped engines: Box2D body sleep threshold 0.05 m/s linear (and a matching angular measure) for 0.5 s [S3, S13]; Jolt: velocity of several points on the body's bounding sphere under 0.03 m/s for 0.5 s, using bounding spheres tracked over a timer [S19, S21]. Rules (our judgement, combining these):
1. Per-body metric = max over {COM, 3 extreme points on the shape} of |v + w x r| (point velocity), so a slowly spinning body still counts as moving; threshold 0.04 m/s; timer resets above it.
2. Island sleeps when the minimum body timer in the island >= 0.5 s (already the engine's rule).
3. Prevent endless micro-motion: bodies with speed < 2 x threshold get extra damping ramp (linear 1.0/s, angular 2.0/s) and contact softness/relax unchanged; this drains the chatter that keeps big piles awake.
4. Forced-sleep budget: if an island of > 30 bodies has been awake > 8 s with all speeds < 0.15 m/s, freeze it (zero velocities) and sleep it; the same for single bodies awake > 20 s under 0.1 m/s.
5. Wake rules: a sleeping body wakes when an awake body touches it (new manifold with a point), when a joint/contact partner is removed, when hit by explosions/queries that apply impulses, when the support (static) it rests on is removed [S2]. Never let a kinematic proxy's contact keep a body awake if the proxy has speed < 0.1 m/s.
6. Kinematic/proxy bodies do not link islands (as statics) [S15 notes v3.2 treats kinematic like static in colouring].
Tests: pile sleeps in 5 seeds (T-S6); impulses on sleeping stack wake only its island; sleeping bodies cost < 5 us/frame each.

#### 3.6.5 Budget bookkeeping
Target: 2 ms for hundreds of bodies. Current ~1 ms / 300 active. Expected cost drivers if substeps double for tall islands: +50% on those islands only. Track per phase (broadphase, narrowphase, solve, CCD, islands) in `stats()`; alert if any phase > 40% of budget.

### 3.7 Kinematic character controller (need 7)

#### 3.7.1 Algorithm skeleton (combines S12, S20, S24, S25, S27, S28, S29)
Per tick with desired velocity v (from movement code, includes gravity), dt:
```
displacement d = v * dt
1. gather contacts at current pose within (skin + predict): "predictive" distance 0.1 m [S20]; keep planes
2. CAST: shape-cast the capsule (inflated by skin) along d; move by (fraction * |d| - skin) [S12 b3World_CastMover, S29 stop a skin short]
3. at the new pose gather contact planes (overlap + near), merge planes with normals within cos 0.999 (2.5 deg) [S20]
4. solve planes: find displacement closest to the remaining target that satisfies all planes, iterate (up to 4-8) [S12 b3SolvePlanes; Q3: 4 bumps, 5 planes [S24]]
5. clip velocity against blocking planes (otherwise it accumulates against walls) [S12 b3ClipVector]
6. if horizontal progress was blocked by a non-walkable plane and we were grounded: try step-up (3.7.3)
7. ground check + snap (3.7.4)
```
Constants: skin/padding 0.02 m (Jolt 0.02 [S20], Rapier 0.01 example [S27], engine 0.02 fine); max iterations 4-8 per move (Q3 4 [S24], Rapier up to 20 [guide notes]; engine 8); capsule radius 0.35 "meaningful, a very thin capsule handles encroachment poorly" [S12].

#### 3.7.2 Plane clipping with crease handling [S24, S12]
- Keep up to 5 planes [S24]: ground plane (if grounded), the normalised current velocity as a plane (never turn against own direction), then each hit. If a new plane nearly equals an old one (dot > 0.99) nudge the velocity along it and retry instead of adding.
- Clip velocity by v' = v - n * (v.n) * (1 + overclip) with a small overclip (Q3 OVERCLIP; value not visible, use 1.001) so it does not re-touch (our judgement).
- Two planes with v' still entering the second: project v on the crease direction n1 x n2 (scaled by the sign of v.crease); three planes: velocity = 0 [S24 PM_SlideMove]. Box3D replaces the sequential plane walk by an iterative projection onto all planes with `pushLimit` per plane (soft planes yield, e.g. other bodies) and a `clipVelocity` flag per plane [S12].
- Walls vs slopes: planes with normal.y < cos(max slope) (0.7 in Source [S25]; engine 50 deg) are "walls": remove their vertical component when solving horizontal motion so steep faces never push the player up (PhysX "prevent climbing" [S28]); steep slopes, when the player stands on one, add slide = gravity projected on the slope.
- Grounded and moving on a walkable ground plane: re-project velocity onto the plane keeping its magnitude (speed constant up/down slopes) [S24 PM_WalkMove step 9].

#### 3.7.3 Step up / down (stairs) [S24, S25, S20, S27]
Source/Q3 sequence: try the slide normally and remember the result; if blocked, from the start pose (a) trace up by step height (give up if blocked immediately), (b) slide horizontally with the full velocity, (c) trace down by the height gained (plus extra for step-down); accept if the landing normal is walkable (normal.y >= 0.7); Source then keeps whichever path produced more horizontal progress [S25 StepMove]; Q3 refuses to step if still rising [S24]. Jolt parameters: step up 0.4 m, forward step 0.02 m minimum, alternate forward test 0.15 m, forward-contact cosine cos 75 deg, optional extra step down [S20]. Rapier: autostep max height and *minimum landing width* (stops steps with a too narrow top) and applies only if grounded before and optionally excludes small dynamic bodies so they can be pushed instead [S27]. PhysX: keep step offset "as small as possible"; capsule climbs stairs better than a box [S28]. Starting values (our judgement + S20): max step 0.35-0.4 m (engine 0.35, OK), min width 0.1 m (engine; the author found a tilted edge normal breaks "move forward by W" so lift vertically and let the main loop move), step-down 0.4 m.
Pitfall already found: edge hits return tilted normals on flat treads. Use the face-normal refinement (fix #13): after a cast hit, ray straight down from (hit point + up*0.05) and use that hit's normal when its distance < 0.1; accept ground when that normal.y >= cos(slope).

#### 3.7.4 Ground detection and snapping [S25, S20]
- Ground probe 2 u (~4 cm) below the hull each tick; accepted if normal.y >= 0.7 [S25 CategorizePosition]; treat upward velocity > 140 u/s (~2.7 m/s) as "jumping, not grounded" [S25] (our values: probe 0.05 m, jump threshold 2.5 m/s).
- Stick to floor (StayOnGround): when previously grounded and not jumping, lift 2 u, cast down by the step size, snap if normal.y >= 0.7 and the offset is meaningful [S25]; Jolt `mStickToFloorStepDown` 0.5 m [S20]; Rapier snap-to-ground only when previously grounded and the move has a slight downward component [S27]. Use 0.3 m (engine) or step height + skin.
- Support state = {grounded, ground_normal, ground_body, ground_velocity, steep}. Keep "was grounded" for coyote time in movement code, not here.

#### 3.7.5 Moving platforms [S20, S28, S24]
- Ground velocity at the contact = v_COM + w x (p - COM) of the ground body; Jolt computes it from COM and angular velocity rather than point velocity to avoid drift over time [S20].
- Move order: update platforms first, then controllers, then camera, to avoid jitter [S28]. Add platform displacement (delta over the tick) to the desired displacement before the cast; also rotate yaw by the platform's yaw delta around the vertical axis (our judgement).
- On jump or walk-off, carry the platform velocity into air velocity (Celeste "lift momentum" idea [S36]).

#### 3.7.6 Depenetration without popping [S20, S12, S24, S25]
- Tools: Jolt `mPenetrationRecoverySpeed` 1.0 (all in one update) with padding 0.02 [S20]; Box3D soft planes with `pushLimit` [S12]; Source brute-force `CheckStuck`: try a table of 54 offsets until a free one is found, throttled 20 Hz [S25]; PhysX overlap recovery ignores dynamic objects [S28].
- Our recipe (our judgement): (1) recover only against static + kinematic planes immediately; recover against dynamics via push (they move away) with pushLimit; (2) per-tick correction cap 0.1 m (6 m/s), applied along the least-penetration normal after removing the vertical component of non-walkable planes; (3) if still stuck for 3 ticks, run the offset-table search (Source-style) and teleport to the first free spot; (4) never apply recovery upward more than step height per tick; (5) when crouch/un-crouch or capsule resize overlaps, use `can_stand` before applying.

#### 3.7.7 Interaction with dynamic bodies [S20, S27, S12]
- Pushing: collect contacts with dynamic bodies during the move; impulse along the contact normal scaled by closing speed and reduced mass [S27]; cap by character strength: Jolt max strength 100 N, character mass 70 kg [S20]; the engine adds a force cap (`push_force` 900 N, `push_force*dt` impulse): that is a stronger player than Jolt's default but reasonable for a toybox with heavy crates. Heavier bodies than ~400 kg simply block (also stand-on logic).
- Standing on a body: apply the character's weight (80 kg x g) as a downward impulse to the ground body each tick so seesaws, crates and piles react [S20 mass for pushing down]; use the body's point velocity as ground velocity [3.7.5].
- Crushing/being pushed: see 3.7.8.
- Autostep off for small dynamic bodies if you want them pushed rather than climbed (`include_dynamic_bodies` false) [S27]; choose by mass: step over bodies < 5 kg, push those > 5 kg.

#### 3.7.8 Putting the player in the solver (fix #11)
Jolt's `mInnerBodyShape` gives the virtual character a real rigid body so sensors and regular collision tests see it [S20, S19]. Implementation (our judgement): one kinematic (or `fixed`) capsule body for the player in `kiln_physics`; each tick *after* move_and_slide set its linear velocity = (new_pos - old_pos)/dt and its pose to new_pos (do not teleport without velocity or dropped crates will not get a contact normal speed). Falling crate lands -> contact impulse on the proxy; read `impulse/dt` back through the contact events: (a) if the crate rests on the player's head the proxy's ground-facing push is resolved by the controller's depenetration as a "ceiling": clamp player's vertical velocity >= 0 downward; (b) if the crate pushes the player into the floor (crush), treat the overlap as a soft plane with push limit = 600 N so the player is shoved along the least-penetration axis, and apply damage proportional to impulse; (c) proxy must be excluded from the held-object collision (3.4.2). Mass for contact resolution: use 80 kg *with a mass-ratio clamp 3.2.4-2* so a 500 kg crate doesn't sink the proxy.
Tests: 20 kg crate dropped from 3 m on a standing player stops on the head (does not pass through) and the player's position changes by < 3 cm; 500 kg crate triggers crush logic, not tunneling; standing on a rocking plank moves with it.

#### 3.7.9 Capsule vs cylinder vs box, and kinematic vs dynamic character
- Capsule: smooth sliding, climbs stairs, recommended by PhysX and Rapier and the Box3D mover (fixed rotation) [S28, S27, S12]. Box (AABB hull as in Source) is blocked by small steps more easily [S28]. Cylinder: flat bottom helps standing on narrow edges but catches on walls/edges; not recommended (our judgement). Keep the engine's capsule radius 0.35, height 1.8 (crouch 1.1).
- Dynamic rigid-body character: natural interaction with everything and being pushed, but fights tuning (friction, restitution, depenetration, jitter at stairs), hard to give crisp input response and deterministic feel; kinematic controller + proxy (3.7.8) keeps crisp movement and gets most interactions (our judgement, consistent with the mover's "full control but you resolve collisions" tradeoff in [S12]).

Unit tests (3.7): walk into a wall at 45 deg: slide speed = |v| cos 45 within 2%, no jitter (position variance < 1 mm); two-wall corner (crease): player ends moving along the crease, never enters walls; stairs 0.17 m risers x 0.28 m treads climbed at sprint speed without leaving ground for more than 2 ticks, and descended grounded at 8 m/s (the author's failing case); 60 deg slope refused, 44 deg climbed; step over a 0.3 m curb, not a 0.5 m one; narrow 0.12 m tread counts as ground; pushing a 2000 kg crate yields speed <= 0.2 m/s; zero upward pops (> 5 cm) in a fuzz of 10,000 random spawn overlaps; moving platform at 3 m/s carries the player within 1 cm/s of relative drift over 10 s.

### 3.8 FPS movement feel: mechanism (need 8; numbers in section 4)

#### 3.8.1 Core loop (Quake/Source family) [S24, S25, S26]
Per tick:
1. Wish: wishdir from input in the view yaw plane (flatten forward/right onto the ground plane when grounded, then normalise), wishspeed = max_speed x input magnitude x stance scale; diagonals normalised (Q3 PM_CmdScale) [S24].
2. Friction (grounded only): speed s = |v| (horizontal only); if s < 1 u (0.02 m/s) zero it; control = max(s, stop_speed); drop = control x friction x dt; v *= max(s - drop, 0)/s. Source: friction 4, stop speed 100 u/s; Q3: friction 6, stop speed 100 [S24, S25]. Skipped when airborne, on slick surfaces, and during knockback [S24]. Source applies friction only if on the ground at the *start* of the tick, which is why a jump on the landing tick keeps speed: the "one-frame window" of bunnyhopping [S26].
3. Accelerate: current = dot(v, wishdir); add = wishspeed - current; if add <= 0 stop; accel_speed = accel x dt x wishspeed capped at add; v += wishdir x accel_speed. The cap is on the *projection* so total speed can exceed wishspeed by turning (strafing) [S24, S26]. Source ground accel 10, Q3 ground 10, air 1; Source airaccel 10 [S24, S25].
4. Air: same function but wishspeed is clamped to a small cap before the projection test (Source's air-speed cap; the cap value was not visible in the code chunks we read, widely cited as 30 u/s ~0.57 m/s: (our judgement, unverified)). Strafing gain per tick = accel x dt x cap along the new wishdir, while the projection onto wishdir stays under the cap; turning the wishdir while strafing therefore keeps adding speed [S26].
5. Gravity: split in two halves around the move (start-of-tick half and end-of-tick half) so the average over the tick matches a full step: Source does exactly this in StartGravity/FinishGravity [S25]. Use it: jump height then does not depend on frame rate.
6. Jump: if jump pressed (or buffered) and grounded: v.y = jump speed; clear ground; set "jump held" so holding does not auto-repeat unless you want auto-hop (Q3/Source block re-jump while the key is held [S24, S25]).
7. Move: collide-and-slide (3.7) with step-up and ground snap; clip velocity to the ground plane preserving speed on slopes [S24].
8. Land: on transition air -> ground compute fall speed; view punch (roll = speed x 0.013 deg, pitch capped at 8 deg in Source [S25]); landing timer blocks jump 250 ms in Q3 after a hard landing (speed > 200 u/s) [S24] (do NOT port: modern feel wants immediate bhop-able jumps; use a tiny 1-tick friction suppression if jump buffered).

#### 3.8.2 Coyote time, jump buffering, variable jump, apex gravity
- Coyote: allow jump for T_c after leaving ground by walking (not after jumping). Buffer: remember a jump press for T_b before landing and fire on the landing tick. Both are forgiveness devices in the Celeste list; frame counts not given in S36; (our judgement) T_c = 0.10 s (6 ticks), T_b = 0.12 s (7 ticks) for a 60 Hz arena shooter, since there is no stated published value to copy. Implement with integer tick counters (deterministic), consume on use, reset when grounded; coyote cleared by an actual jump or by ledge mantle.
- Variable height: when jump is released while rising, multiply gravity by 2.0-3.0 (jump-cut) or cap vertical speed to 0.4 x v0 (our judgement). Apex hang: reduce gravity by 50% when |v.y| < 1.0 m/s and jump held ([S36] reports halved gravity at the jump peak in Celeste; the multiplier/threshold were not published). Faster fall: gravity x 1.3-1.6 when v.y < 0 (our judgement; Pittman's talk N2 not read).
- Kinematics for tuning (standard physics): with desired height h and time-to-apex t: g = 2h / t^2, v0 = 2h / t. Source: v0 268.33 u/s at g = 800 u/s^2 -> h = 45 u (0.857 m), t_apex = 0.335 s [S25 jump impulse]; HL2 build: 160 u/s with g 600: 21 u (0.4 m) [S25].
- Never change gravity mid-air in a way that changes the arc discontinuously for the *view*: smooth the camera, not the physics.

#### 3.8.3 Crouch, crouch-slide, sprint, mantle
- Crouch (Source): duck scales input to about 1/3 speed [S25]; Q3 0.25 [S24]; crouch view offset blended between standing and ducked with a spline; before uncrouching check clearance (Source checks 36 u below when airborne) [S25]. Our `can_stand` already does the headroom test.
- Slide (Titanfall-style, qualitative only [S32]): triggered by crouch while sprinting; a small speed boost; reduced ability to stop or turn compared with walking; permits slide-hop (slide after jumping, repeated); weapon canted ~45 deg in first person as the slide pose [S32]. Apex measured: sprint-slide on flat ground lasts about 1 s before decelerating; downhill slides last longer and can accelerate on steep slopes [S33 community]. No published friction/boost numbers (N5). Implementation (our judgement): slide state with friction coefficient 0.6-1.0 (vs ground friction 4-6 => decel about 1/6 as strong), steering limited to ~15 deg/s of velocity-direction rotation via a weak accelerate (accel 1.5), slope term g sin(theta) added along the slope direction (so downhill extends), exit when speed < 3 m/s or jump (keeps speed) or crouch released with headroom, 0.4 s cool-down; hitbox = crouch capsule.
- Sprint: speed multiplier 1.3-1.5 over run, cancelled by ADS/fire if desired; Apex community measurements: walk 5.07, sprint 7.59, crouch-walk 2.34 m/s (x1.50 and x0.46) [S33].
- Mantle (optional): from a grounded or airborne state forward-cast; if the ledge is within 1.2 m above the capsule bottom and the top surface is walkable with headroom, run a 0.25-0.35 s scripted vertical-then-forward move with collision disabled except the ledge (our judgement; Apex climbs ~6 m of wall by rule [S33], Titanfall wall-run checks surfaces constantly and ignores the sides of steps [S32]).
- Wall-run: not required.

#### 3.8.4 Camera: bob, landing compression, stair smoothing, latency
- View motion rules: "any time we move the view without your input that can cause motion sickness" [S32]. Titanfall's bob was added to convey physical motion but kept steadier than Halo's because bob with a fixed crosshair feels like constantly looking left-right and caused nausea [S32]; landing spring depth scales with fall height [S32]; view tilts away from a wall when wall-running [S32].
- Stair smoothing in Source: when the player's origin Z changes while standing, the *rendered* eye height eases toward the real height at about 150 u/s (~2.9 m/s) and never lags by more than 18 u (~0.34 m) [S25 SmoothViewOnStairs]; physics position is untouched. Use: eye_offset += clamp(target - offset, -speed*dt, speed*dt) with speed 3 m/s, max lag 0.35 m (our values = Source converted); disable while airborne.
- Landing compression (our judgement): dy = -clamp(0.012 x fall_speed, 0, 0.10) m applied to the eye with a critically damped spring (hertz 5, z 0.8), plus pitch kick up to 2 deg; no roll.
- Head bob (our judgement): amplitude <= 0.025 m vertical, 0.012 m lateral at sprint; frequency tied to distance travelled (one cycle per 2.2 m), scaled by speed fraction, off while sliding/aiming; provide a slider and a "reduce motion" setting.
- Input-to-motion latency: sample input at the start of the render frame and apply look rotation immediately in the render thread; movement itself runs in the fixed 60 Hz step with interpolation `alpha = accumulator/dt` and slerp [S31]; clamp frame time to 0.25 s [S31]; to cut latency, poll input right before each fixed step as well as each frame and apply mouse look un-quantised (camera uses the latest view angles, not the tick's) (our judgement). Latency budget target: input to photons <= 50 ms at 60 fps.

Unit tests (3.8): ground speed reaches 99% of wishspeed in <= 0.12 s at accel 10 from rest (linear model: time = 1/accel_const = 0.1 s) and stops from 6 m/s within 0.55 s at friction 4 / stop speed 1.9 m/s; frame-rate independence: same jump height (+-1 cm) at dt 1/30, 1/60, 1/120 (half-step gravity); strafe-jump gain: with the air cap 0.6 m/s and accel 10 horizontal speed after 2 s of ideal strafing must not exceed the design cap (assert the soft cap 12 m/s); coyote: jump allowed 0.1 s after walking off, denied after 0.11 s, denied after a jump; buffer: jump pressed 0.1 s before landing fires on the landing tick; slide ends within 0.8-1.4 s on flat ground from sprint speed; diagonal input speed equals straight (normalised).

---------------------------------------------------------------------------------------------------

## 4. Movement tuning sheet (starting numbers, metres/seconds)

Published reference values (verified from the sources read) and the proposed Kestrel value. Proposed values are (our judgement) unless a tag is given; all need a play test session.

| quantity | Quake III | Source (HL2/CS) | Apex (community) | Kestrel starting value | why |
|---|---|---|---|---|---|
| gravity | 800 u/s^2 [S24 bg_public.h] (= 15.2 m/s^2 at 0.01905 m/u) | 800 (600 in HL2 builds) [S25] | - | 13.75 m/s^2 rising, x1.4 falling, x0.5 near apex if jump held (see jump row) | arena feel needs snappier arcs than 9.81; fall multiplier gives weight |
| run speed | g_speed 320 u/s (typical; not in the files read) | sv_maxspeed 320 u/s = 6.1 m/s [S25] | walk 5.07 m/s [S33] | 6.0 m/s | matches Source 6.1 |
| sprint speed | - | - | 7.59 m/s [S33] | 7.6 m/s (x1.27 of run), accel as ground | Apex measured sprint |
| crouch-walk | duckscale 0.25 [S24] | 1/3 of speed [S25] = 2.0 m/s at 6.1 | 2.34 m/s [S33] | 2.3 m/s | Apex |
| ground acceleration | pm_accelerate 10 [S24] | sv_accelerate 10 [S25] | - | 10 (per-second multiplier of wishspeed: reaches full speed in 0.1 s) | crisp start |
| ground friction | pm_friction 6 [S24] | sv_friction 4 [S25] | - | 5.0 | between the two; stops from 6 m/s in ~0.5 s |
| stop speed | 100 u [S24] | sv_stopspeed 100 u = 1.9 m/s [S25] | - | 1.9 m/s | friction floor so slow stops are quick |
| air acceleration | pm_airaccelerate 1 [S24] | sv_airaccelerate 10 [S25] | - | 12 with wishspeed cap 0.9 m/s (Source cap ~0.57 m/s, unverified); soft cap on horizontal speed 11 m/s via air drag above 1.4 x sprint | keeps strafing alive but bounded |
| jump height / apex time | JUMP_VELOCITY not visible in files read | 45 u = 0.857 m, apex 0.335 s (v0 268.33 u/s) [S25] | not stated | 1.1 m, apex 0.40 s, v0 5.5 m/s, g_up = 2h/t^2 = 13.75 m/s^2; g_down = 13.75 x 1.4 = 19.3 m/s^2 | modern arena jump |
| jump-cut | - | - | - | on release while rising gravity x2.5 | variable height |
| coyote / buffer | - | - | - | 0.10 s / 0.12 s | forgiveness [S36 qualitative] |
| step height | STEPSIZE (not read) | sv_stepsize 18 u = 0.34 m [S25] | - | 0.35 m (engine) | matches Source |
| walkable slope | MIN_WALK_NORMAL (not read) | normal.y >= 0.7 = 45.6 deg [S25] | - | 50 deg (engine) | slightly generous |
| ground probe | - | 2 u = 0.04 m [S25] | - | 0.05 m | |
| stair eye smoothing | - | 150 u/s = 2.9 m/s, max lag 18 u = 0.34 m [S25] | - | 3.0 m/s, 0.35 m | |
| capsule | hull size not read | hull size not read | - | radius 0.35, height 1.8 standing, 1.1 crouched, eye 1.62 / 0.95 | engine capsule |
| slide | - | - | ~1 s on flat from sprint; downhill longer [S33]; small boost [S32] | enter at >= 5.5 m/s with crouch; boost +1.5 m/s (cap 9.0); friction 0.8; steer accel 1.5; end < 3.0 m/s; cooldown 0.4 s | no published numbers (N5) |
| landing view punch | pitch cap 8 deg, roll 0.013 deg per u/s [S25] | | spring depth scales with fall height [S32] | dip 0.012 x fall speed capped 0.10 m, pitch <= 2 deg | tasteful |
| bob | bobmove 0.4 per ms-step cycle [S24] (animation-side) | cl_bob* not read | steadier than Halo [S32] | amplitude <= 0.025 m, 2.2 m per cycle, setting to disable | |
| player push | - | max strength 100 N, mass 70 kg (Jolt, S20) | - | 900 N cap, 80 kg (engine) | |

Derived timing checks (our arithmetic): ground accel 10 => reaches wishspeed in 0.1 s from rest (add = accel x dt x wishspeed per tick); friction 5, stop speed 1.9 m/s from 6.0 m/s: exponential phase until 1.9 m/s takes ln(6/1.9)/5 = 0.23 s, then linear 1.9/(1.9 x 5) = 0.2 s, total 0.43 s.

---------------------------------------------------------------------------------------------------

## 5. Gaps (what we could not find or verify)

1. Titanfall 2 / Apex slide boost, slide friction, air-control and wall-run numbers: no readable primary source (N5). The slide values in section 4 are our proposals; only "~1 s flat slide", sprint/walk/crouch speeds (community-measured, one wiki, which conflicts with a 3.8 m/s walk number seen in a search snippet) and qualitative design notes were verified.
2. Pittman "Building a Better Jump" (N2) and Celeste's exact frame counts (N6) were not read; coyote/buffer/apex-gravity multipliers are our judgement, with only the existence of the techniques sourced [S36].
3. Source's air-speed cap constant (commonly 30 u/s) and TIME_TO_DUCK / duck view heights were not visible in the code chunks we could read; Q3 JUMP_VELOCITY, STEPSIZE, OVERCLIP were not in the files fetched.
4. Müller et al. 2013 fracture paper (N1) and Blast's damage-shader / stress-solver pages were not read; the destruction plan relies on the Blast intro page (support graph, bonds, islands) plus our own budgets. No published numbers for debris lifetimes (Battlefield/Siege talks not located).
5. Bullet `btInternalEdgeUtility`, Terdiman's mesh contact generation, Allen Chou / Randy Gaul / Mirtich / Tournier / Quickhull (N4): not read. The internal-edge algorithm in 3.1.8 is built from Jolt's active-edge rule and Box3D's `identifyEdges` description, not from the Bullet utility; its normal-cone rule is our judgement.
6. Small Steps (S23) and the 2PSP paper body (S35): not read; only abstracts/pages. Quantitative claims about shock propagation cost are unknown.
7. Box3D solver internals were read through summaries of `contact_solver.c` and docs; exact softness derivation, joint solver details and mover plane-solve algorithm (`b3SolvePlanes`) were not available at algorithm level. The solve order (normal -> twist -> rolling -> friction) should be verified by experiment, since Box2D 3.x historically solved friction first.
8. Box2D v3 joint default hertz/damping and the TOI safety constants beyond `safetyFactor` 0.5 were not visible; joint hertz 60 / z 2-5 is our start value.
9. Mass-ratio clamping and the rigid position-correction pass (3.2.4) are our remedies; the sink formula (M/m_eff) g / w^2 is our derivation. Both must be verified by T-S1 before being relied on.
10. No sources found for explosion impulse models in shipped shooters; 3.5.1 is original design checked only against Unreal's documented radial-impulse behaviour (snippet level).
11. Heightfield-specific convex contact (polygon clipping vs 513x513 grid) is described in general terms via the mesh recipe [S17]; no source treats heightfield-specific edge flags beyond Box3D's per-cell material/hole mechanics and `identifyEdges`.
