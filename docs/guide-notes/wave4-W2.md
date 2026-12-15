# Guide notes: wave 4 W2 (kiln_fluid CPU MLS-MPM liquid)

Honest entries for the guides used for `crates/kiln_fluid`. The guide gives a useful MLS-MPM mechanism but no physical
units; several fixes were needed for the acceptance tests (free-surface density, friction scaling, acoustic damping).

## /data/blueprintbin/library/guides/add-water/particle-fluid-simulation/README.md
- Used for: choosing between the two particle-fluid implementations in the folder. It is only an index: it names the
  fixed-point atomic MLS-MPM guide and the spatially hashed GPU SPH guide. The SPH guide was background only per the
  specification and was not used to write any code.
- Adopted: the MLS-MPM choice; nothing else concrete.
- Missing or wrong: no method details, no CPU notes, no parameters or units.
- Helpfulness: 2 (correct map of the folder, but a few lines of prose; all real information was in the MLS-MPM page).

## /data/blueprintbin/library/guides/add-water/particle-fluid-simulation/particle-fluid-simulation--matsuoka-601-webgpu-ocean.md
- Used for: the whole stage order of the solver (`clear -> P2G mass and affine momentum -> density/pressure stress
  scatter -> grid update -> G2P velocity/C and advect`), the 3-node quadratic B-spline weights and their identities
  (`sum w = 1`, `sum w d = 0`, `sum w d d^T = I/4`), the factor 4 in the affine gather/scatter, the stress scatter
  `-4 V dt w sigma d`, and the idea of guarding non-finite/zero-density particles.
- Adopted: the stage order and the B-spline MLS-MPM formulas, translated to physical metres/seconds/kg; the fixed
  three-chunk accumulation and combine order for deterministic CPU threading was designed from the guide's warning
  that atomic adds hide order and quantization (we keep one spatial slab decomposition and fixed combine order rather
  than fixed point). Exact quadratic-spline weight derivatives are used for the stress gradient (the guide's `4 w d`
  approximation gave nearly the same dam-break front speed, 2.49 vs 2.50 m/s in a sweep). Explicit finite guards for
  zero/non-finite density and gathered velocity were added as the guide recommends for a robust port.
- Missing or wrong for this workspace: the guide uses unit grid cells with no physical mapping, so `K`, gravity, dt
  and particle mass had to be derived from metres/Pa/kg. Its grid-mass density estimate has a large free-surface
  deficit: at cell 0.025 a resting tank compacted by about 7-8% (highest particle fell from 0.244 to 0.226 m, max
  density 1072 kg/m3), failing the rest density/height criteria. We replaced the EOS density with a particle volume
  ratio updated from `trace(C)` (continuity), clamped at rest density; grid mass is still published through
  `density_grid()`. The guide has no friction term; applying `1 - friction` per substep made the dam-break front far
  too slow (1.83 m/s at friction 0.05 and 19 substeps), so friction is applied as a per-second boundary damping rate.
  Acoustic ringing after settling left max speed 0.058 m/s at 5 s, so a small numerical bulk viscosity (8 Pa*s times
  `trace(C)`) was added; it changed dam-break front speed by <0.1%. Its worked fixed-point fixture is integer-encoded
  and grid-unit based, so it was not ported directly; the physical behaviour tests in `tests/acceptance.rs` replaced
  it. Its `dt = 0.2`, `K = 3`, `rho0 = 4` parameters are for their unit system, not for water in SI.
- Helpfulness: 4 (clear mechanism and exact weight identities that made a correct APIC transfer straightforward; I
  still had to design physical scaling, free-surface handling, friction, damping and all tests myself).

## Needed but not covered by any of these guides
Physical SI scaling (Pa stiffness vs cell size and hydrostatic compression), free-surface density correction, a
friction/damping model that is independent of substep count, deterministic CPU threading, colliders (box/sphere/plane,
including moving spheres), and the acceptance scenarios (rest tank, dam-break front speed, containment, energy bound).
