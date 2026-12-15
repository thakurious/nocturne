//! Small numeric helpers shared by the simulation: springs, analytic ray tests, byte (de)serialisation.
//! Guides: the critically damped spring is the closed form from docs/references/gameplay-ai-feel-level.md 3.2
//! (halflife parameterisation); no Blueprint Bin guide covers it.

use glam::{Quat, Vec3};

/// Exact critically damped spring step towards `goal` with the given halflife (seconds).
pub fn spring_cd(x: &mut f32, v: &mut f32, goal: f32, halflife: f32, dt: f32) {
    let y = (4.0 * std::f32::consts::LN_2 / halflife.max(1e-4)) * 0.5;
    let j0 = *x - goal;
    let j1 = *v + j0 * y;
    let e = (-y * dt).exp();
    *x = e * (j0 + j1 * dt) + goal;
    *v = e * (*v - j1 * y * dt);
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn move_toward(x: f32, target: f32, max_delta: f32) -> f32 {
    if (target - x).abs() <= max_delta {
        target
    } else {
        x + (target - x).signum() * max_delta
    }
}

pub fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

pub fn safe_norm(v: Vec3, fallback: Vec3) -> Vec3 {
    let l = v.length();
    if l > 1e-6 && l.is_finite() {
        v / l
    } else {
        fallback
    }
}

/// Unit view vector from yaw (0 = -Z, positive turns right) and pitch (positive = up).
pub fn dir_from_angles(yaw: f32, pitch: f32) -> Vec3 {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    Vec3::new(sy * cp, sp, -cy * cp)
}

/// Orthonormal basis (right, up) perpendicular to a unit `fwd`.
pub fn basis_from_forward(fwd: Vec3) -> (Vec3, Vec3) {
    let up_hint = if fwd.y.abs() > 0.98 { Vec3::X } else { Vec3::Y };
    let right = fwd.cross(up_hint).normalize_or_zero();
    let up = right.cross(fwd).normalize_or_zero();
    (right, up)
}

/// Rotate `fwd` by `angle` radians off-axis towards the direction `phi` around the axis (uniform cone sampling helper).
pub fn cone_dir(fwd: Vec3, angle: f32, phi: f32) -> Vec3 {
    let (r, u) = basis_from_forward(fwd);
    let (sa, ca) = angle.sin_cos();
    (fwd * ca + (r * phi.cos() + u * phi.sin()) * sa).normalize_or_zero()
}

pub fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32, max_t: f32) -> Option<f32> {
    let oc = o - c;
    let b = oc.dot(d);
    let cc = oc.dot(oc) - r * r;
    let h = b * b - cc;
    if h < 0.0 {
        return None;
    }
    let h = h.sqrt();
    let mut t = -b - h;
    if t < 0.0 {
        t = -b + h;
    }
    if t >= 0.0 && t <= max_t {
        Some(t)
    } else {
        None
    }
}

/// Ray (unit `d`) against a capsule between `a` and `b` with radius `r`. Returns (t, normal).
pub fn ray_capsule(o: Vec3, d: Vec3, a: Vec3, b: Vec3, r: f32, max_t: f32) -> Option<(f32, Vec3)> {
    let ba = b - a;
    let oa = o - a;
    let baba = ba.dot(ba);
    let bard = ba.dot(d);
    let baoa = ba.dot(oa);
    let rdoa = d.dot(oa);
    let oaoa = oa.dot(oa);
    let aq = baba - bard * bard;
    let bq = baba * rdoa - baoa * bard;
    let cq = baba * oaoa - baoa * baoa - r * r * baba;
    let h = bq * bq - aq * cq;
    if h >= 0.0 && aq.abs() > 1e-9 {
        let t = (-bq - h.sqrt()) / aq;
        let y = baoa + t * bard;
        if y > 0.0 && y < baba && t >= 0.0 && t <= max_t {
            let p = oa + d * t;
            let n = (p - ba * (y / baba)) / r;
            return Some((t, n));
        }
    }
    let mut best: Option<(f32, Vec3)> = None;
    for c in [a, b] {
        if let Some(t) = ray_sphere(o, d, c, r, max_t) {
            if best.map_or(true, |(bt, _)| t < bt) {
                let n = ((o + d * t) - c) / r;
                best = Some((t, n));
            }
        }
    }
    best
}

/// Closest point on segment [a,b] to p.
pub fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let l2 = ab.length_squared();
    if l2 < 1e-12 {
        return a;
    }
    a + ab * ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
}

/// Closest point of an AABB to p (used for explosion distances on bodies).
pub fn closest_on_aabb(p: Vec3, min: Vec3, max: Vec3) -> Vec3 {
    p.clamp(min, max)
}

// ------------------------------------------------------------------------------------------------ bytes

#[derive(Default)]
pub struct ByteWriter {
    pub buf: Vec<u8>,
}
impl ByteWriter {
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.buf.push(v as u8);
    }
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn v3(&mut self, v: Vec3) {
        self.f32(v.x);
        self.f32(v.y);
        self.f32(v.z);
    }
    pub fn q(&mut self, q: Quat) {
        self.f32(q.x);
        self.f32(q.y);
        self.f32(q.z);
        self.f32(q.w);
    }
}

pub struct ByteReader<'a> {
    pub b: &'a [u8],
    pub i: usize,
}
type Rd<T> = Result<T, String>;
impl<'a> ByteReader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }
    fn take(&mut self, n: usize) -> Rd<&'a [u8]> {
        if self.i + n > self.b.len() {
            return Err("save data truncated".into());
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    pub fn u8(&mut self) -> Rd<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Rd<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn u32(&mut self) -> Rd<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Rd<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Rd<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn v3(&mut self) -> Rd<Vec3> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    pub fn q(&mut self) -> Rd<Quat> {
        Ok(Quat::from_xyzw(self.f32()?, self.f32()?, self.f32()?, self.f32()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spring_converges_without_overshoot() {
        let (mut x, mut v) = (1.0f32, 0.0f32);
        let mut min = 1.0f32;
        for _ in 0..120 {
            spring_cd(&mut x, &mut v, 0.0, 0.12, 1.0 / 60.0);
            min = min.min(x);
        }
        assert!(x.abs() < 1e-3 && min >= -1e-4);
    }
    #[test]
    fn capsule_ray_hits_cylinder_and_caps() {
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(0.0, 1.0, 0.0);
        let (t, n) = ray_capsule(Vec3::new(-3.0, 0.5, 0.0), Vec3::X, a, b, 0.35, 10.0).unwrap();
        assert!((t - 2.65).abs() < 1e-4 && n.x < -0.99);
        let (t, _) = ray_capsule(Vec3::new(0.0, 3.0, 0.0), -Vec3::Y, a, b, 0.35, 10.0).unwrap();
        assert!((t - 1.65).abs() < 1e-4);
        assert!(ray_capsule(Vec3::new(-3.0, 0.5, 1.0), Vec3::X, a, b, 0.35, 10.0).is_none());
    }
    #[test]
    fn bytes_round_trip() {
        let mut w = ByteWriter::default();
        w.u32(7);
        w.v3(Vec3::new(1.0, 2.0, 3.0));
        w.q(Quat::from_rotation_y(0.3));
        let mut r = ByteReader::new(&w.buf);
        assert_eq!(r.u32().unwrap(), 7);
        assert_eq!(r.v3().unwrap(), Vec3::new(1.0, 2.0, 3.0));
        assert!(r.q().unwrap().abs_diff_eq(Quat::from_rotation_y(0.3), 1e-6));
        assert!(r.u8().is_err());
    }
}
