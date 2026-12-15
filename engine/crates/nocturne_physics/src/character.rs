//! Kinematic capsule character controller (not a rigid body).
//!
//! Follows the Rapier guide's structure: shape-cast the capsule along the desired displacement with a skin
//! gap, slide along contact planes, try an autostep (lift, probe forward, probe down for a landing) when a
//! near-vertical obstacle is hit, snap down to the floor after walking over edges, report grounding from a
//! short downward probe, push dynamic bodies with a mass-limited impulse, depenetrate when overlapped.
//! The skin is implemented by casting a capsule inflated by `skin`, so the gap is exact along the contact
//! normal for any approach angle. The capsule keeps the player's whole motion inside the static world: bodies
//! can never push it, only block it.

use crate::body::BodyHandle;
use crate::query::Penetration;
use crate::world::*;
use glam::Vec3;
use nocturne_core::SurfaceKind;

#[derive(Clone, Debug)]
pub struct CharacterController {
    pub radius: f32,
    /// Half-length of the capsule's core segment (total height = 2 * (half_height + radius)).
    pub half_height: f32,
    pub step_height: f32,
    /// Landing depth required beyond the ledge edge for an autostep (m).
    pub min_step_width: f32,
    pub max_slope_deg: f32,
    pub skin: f32,
    /// Max distance to snap down onto ground after a move (0 disables).
    pub snap_to_ground: f32,
    pub autostep: bool,
    /// Effective character mass used for pushing bodies (kg).
    pub mass: f32,
    /// Maximum push force on bodies (N); heavy bodies simply block.
    pub push_force: f32,
    pub push_bodies: bool,
    pub filter: QueryFilter,
    pub max_iterations: u32,
}

impl Default for CharacterController {
    fn default() -> Self {
        Self {
            radius: 0.35,
            half_height: 0.55,
            step_height: 0.35,
            min_step_width: 0.1,
            max_slope_deg: 50.0,
            skin: 0.02,
            snap_to_ground: 0.3,
            autostep: true,
            mass: 80.0,
            push_force: 900.0,
            push_bodies: true,
            filter: QueryFilter::default(),
            max_iterations: 8,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CharacterState {
    /// Capsule centre.
    pub pos: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    pub ground_surface: SurfaceKind,
    pub ground_body: Option<BodyHandle>,
    pub hit_ceiling: bool,
    /// Normal of the last (near-)vertical wall hit this move.
    pub hit_wall: Option<Vec3>,
    /// Standing on a too-steep slope (caller should let gravity slide the player down).
    pub sliding: bool,
    /// Displacement actually achieved by the last call.
    pub moved: Vec3,
}

impl CharacterState {
    pub fn new(pos: Vec3) -> Self {
        Self {
            pos,
            grounded: false,
            ground_normal: Vec3::Y,
            ground_surface: SurfaceKind::Sand,
            ground_body: None,
            hit_ceiling: false,
            hit_wall: None,
            sliding: false,
            moved: Vec3::ZERO,
        }
    }
}

impl CharacterController {
    fn cos_max(&self) -> f32 {
        self.max_slope_deg.to_radians().cos()
    }

    fn cast(&self, world: &PhysicsWorld, pos: Vec3, dir: Vec3, dist: f32) -> Option<RayHit> {
        if dist <= 0.0 {
            return None;
        }
        world.capsule_cast(pos, self.radius + self.skin, self.half_height, dir, dist, self.filter)
    }

    /// Turn `desired_delta` into a collision-correct displacement and update `state`.
    pub fn move_and_slide(&self, world: &mut PhysicsWorld, state: &mut CharacterState, desired_delta: Vec3, dt: f32) {
        let start = state.pos;
        let was_grounded = state.grounded;
        state.hit_ceiling = false;
        state.hit_wall = None;
        state.sliding = false;

        self.depenetrate(world, state);

        // ride the body we were standing on
        if let Some(gb) = state.ground_body {
            if let Some(b) = world.body(gb) {
                let foot = state.pos - Vec3::Y * (self.half_height + self.radius);
                let d = b.velocity_at(foot) * dt;
                if d.length_squared() > 1e-10 {
                    self.slide(world, state, d, false, false, was_grounded, dt);
                }
            }
        }

        self.slide(world, state, desired_delta, self.autostep, self.push_bodies, was_grounded, dt);

        // ground probe
        self.probe_ground(world, state, 0.03);
        if !state.grounded && was_grounded && desired_delta.y <= 1e-4 && self.snap_to_ground > 0.0 {
            if let Some((h, _, true)) = self.ground_hit(world, state.pos, self.snap_to_ground) {
                state.pos.y -= h.t.max(0.0);
                self.probe_ground(world, state, 0.03);
            }
        }
        state.moved = state.pos - start;
    }

    /// Downward cast with edge handling: stair/ledge edges produce tilted contact normals even though the
    /// floor under the capsule is flat, so a tilted hit is accepted when a ray straight down from the
    /// capsule centre finds walkable ground within reach.
    fn ground_hit(&self, world: &PhysicsWorld, pos: Vec3, dist: f32) -> Option<(RayHit, Vec3, bool)> {
        let h = self.cast(world, pos, -Vec3::Y, dist)?;
        if h.normal.y >= self.cos_max() {
            return Some((h, h.normal, true));
        }
        let reach = self.half_height + self.radius + self.skin + dist + 0.01;
        let ray = world.raycast(nocturne_core::Ray::new(pos, -Vec3::Y), reach, self.filter);
        if let Some(r) = ray {
            if r.normal.y >= self.cos_max() {
                return Some((h, r.normal, true));
            }
        }
        Some((h, h.normal, false))
    }

    fn probe_ground(&self, world: &PhysicsWorld, st: &mut CharacterState, dist: f32) {
        st.grounded = false;
        st.ground_body = None;
        st.ground_normal = Vec3::Y;
        if let Some((h, n, walkable)) = self.ground_hit(world, st.pos, dist) {
            st.ground_normal = n;
            st.ground_surface = h.surface;
            if walkable {
                st.grounded = true;
                if let ColliderRef::Body(b) = h.collider {
                    st.ground_body = Some(b);
                }
            } else if n.y > 0.05 {
                st.sliding = true;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn slide(
        &self,
        world: &mut PhysicsWorld,
        st: &mut CharacterState,
        mut remaining: Vec3,
        allow_step: bool,
        push: bool,
        was_grounded: bool,
        dt: f32,
    ) {
        let cos_max = self.cos_max();
        for _ in 0..self.max_iterations {
            let len = remaining.length();
            if len < 1e-5 {
                break;
            }
            let dir = remaining / len;
            let Some(hit) = self.cast(world, st.pos, dir, len) else {
                st.pos += remaining;
                return;
            };
            let travel = hit.t.max(0.0).min(len);
            st.pos += dir * travel;
            remaining -= dir * travel;
            let n = hit.normal;

            if push {
                if let ColliderRef::Body(b) = hit.collider {
                    self.push_body(world, b, hit.point, n, remaining, dt);
                }
            }

            let rem_h = Vec3::new(remaining.x, 0.0, remaining.z);
            if n.y >= cos_max {
                // walkable: follow the surface keeping the horizontal progress; drop the downward push
                let y = -(rem_h.dot(n)) / n.y;
                remaining = rem_h + Vec3::Y * y;
                continue;
            }
            if n.y < -0.5 {
                st.hit_ceiling = true;
            } else if n.y.abs() <= 0.5 {
                st.hit_wall = Some(n);
            }
            if allow_step && (was_grounded || st.grounded) && n.y > -0.5 && rem_h.length_squared() > 1e-10 {
                if let Some(lift) = self.try_step(world, st.pos, rem_h.normalize()) {
                    st.pos.y += lift;
                    continue;
                }
            }
            if n.y > 0.05 {
                // too-steep slope: never climb, slide down it
                st.sliding = true;
                let mut v = remaining - n * remaining.dot(n);
                if v.y > 0.0 {
                    let nh = Vec3::new(n.x, 0.0, n.z).normalize_or_zero();
                    let mut rh = rem_h - nh * rem_h.dot(nh).min(0.0);
                    rh.y = remaining.y.min(0.0);
                    v = if rh.y < 0.0 { rh - n * rh.dot(n).min(0.0) } else { rh };
                    if v.y > 0.0 {
                        v.y = 0.0;
                    }
                }
                remaining = v;
            } else {
                remaining -= n * remaining.dot(n);
            }
        }
    }

    /// Autostep probe. Returns the vertical lift that puts the capsule on the ledge ahead, if any.
    fn try_step(&self, world: &PhysicsWorld, pos: Vec3, dir_h: Vec3) -> Option<f32> {
        let up_avail = match self.cast(world, pos, Vec3::Y, self.step_height) {
            Some(h) => h.t.max(0.0),
            None => self.step_height,
        };
        if up_avail < 0.02 {
            return None;
        }
        let p1 = pos + Vec3::Y * up_avail;
        let fwd = self.radius + self.skin + self.min_step_width;
        if let Some(h) = self.cast(world, p1, dir_h, fwd) {
            if h.t < fwd - 1e-3 {
                return None;
            }
        }
        let p2 = p1 + dir_h * fwd;
        let down = self.cast(world, p2, -Vec3::Y, up_avail + 0.01)?;
        if down.normal.y < self.cos_max() {
            return None;
        }
        let lift = up_avail - down.t.max(0.0);
        if lift < 1e-3 || lift > self.step_height + 1e-3 {
            return None;
        }
        // small extra so the inflated capsule clears the ledge corner
        Some((lift + self.skin * 1.5).min(up_avail))
    }

    fn push_body(&self, world: &mut PhysicsWorld, h: BodyHandle, point: Vec3, n: Vec3, remaining: Vec3, dt: f32) {
        let Some(b) = world.body(h) else { return };
        if b.fixed || dt <= 0.0 {
            return;
        }
        let into = -remaining.dot(n);
        if into <= 0.0 {
            return;
        }
        let u = into / dt;
        let vb = b.velocity_at(point).dot(-n);
        let dv = (u - vb).max(0.0);
        if dv <= 0.0 {
            return;
        }
        let reduced = 1.0 / (1.0 / self.mass.max(1e-3) + b.inv_mass);
        let j = (reduced * dv).min(self.push_force * dt);
        // apply halfway between the contact and the centre so shoves do not spin boxes wildly
        let at = b.pos + (point - b.pos) * 0.5;
        world.apply_impulse(h, -n * j, Some(at));
    }

    fn depenetrate(&self, world: &PhysicsWorld, st: &mut CharacterState) {
        let mut pens: Vec<Penetration> = Vec::new();
        for _ in 0..4 {
            pens.clear();
            world.capsule_contacts(st.pos, self.radius, self.half_height, self.filter, &mut pens);
            let Some(deep) = pens.iter().copied().fold(None::<Penetration>, |b, p| match b {
                Some(b) if b.depth >= p.depth => Some(b),
                _ => Some(p),
            }) else {
                return;
            };
            if deep.depth < 1e-3 {
                return;
            }
            let dist = deep.depth + 1e-3;
            let allowed = match self.cast(world, st.pos, deep.normal, dist) {
                Some(h) => h.t.max(0.0).min(dist),
                None => dist,
            };
            st.pos += deep.normal * allowed;
            if allowed < 1e-4 {
                return;
            }
        }
    }

    /// True if a capsule with this controller's radius and the given `half_height` centred at `pos` fits.
    pub fn can_stand(&self, world: &PhysicsWorld, pos: Vec3, half_height: f32) -> bool {
        let mut pens = Vec::new();
        world.capsule_contacts(pos, self.radius, half_height, self.filter, &mut pens);
        !pens.iter().any(|p| p.depth > 0.004)
    }
}
