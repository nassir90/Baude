//! Boxes that fall, tumble and rest on the ground (presents under the tree), or float about a home of their own
//! (bubbles, with scene.json's physics.hover): scenephysics.py, ported. Impulses at the boxes' corners, friction, a
//! pillar (the tree's trunk) and walls; boxes push each other apart, round bodies as balls do. Pulling one about on a
//! string isn't ported yet: the scene's drawn at rest.

use glam::{Mat4, Quat, Vec3};

const CORNERS: [[f32; 3]; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [-1.0, 1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, 1.0],
    [1.0, 1.0, 1.0],
];

pub struct Body {
    pub half: Vec3,
    pub mass: f32,
    pub p: Vec3,
    pub q: Quat,
    pub v: Vec3,
    pub w: Vec3,
    inv_i: Vec3,
    still: f32,
    pub asleep: bool,
    /// Where it floats, with hover; None: it falls and rests as a box does.
    pub home: Option<Vec3>,
    pub phase: f32,
    radius: f32,
}

impl Body {
    pub fn new(half: Vec3, mass: f32) -> Self {
        let h = half.max(Vec3::splat(1e-3));
        Self {
            half,
            mass,
            p: Vec3::ZERO,
            q: Quat::IDENTITY,
            v: Vec3::ZERO,
            w: Vec3::ZERO,
            inv_i: Vec3::new(
                12.0 / (mass * (4.0 * h.y * h.y + 4.0 * h.z * h.z)),
                12.0 / (mass * (4.0 * h.x * h.x + 4.0 * h.z * h.z)),
                12.0 / (mass * (4.0 * h.x * h.x + 4.0 * h.y * h.y)),
            ),
            still: 0.0,
            asleep: false,
            home: None,
            phase: 0.0,
            radius: (half.x * half.x + half.z * half.z).sqrt(),
        }
    }

    pub fn matrix(&self) -> Mat4 {
        crate::glb::compose(self.p, self.q, Vec3::ONE)
    }

    pub fn world(&self, local: Vec3) -> Vec3 {
        self.q * local + self.p
    }

    fn velocity_at(&self, at: Vec3) -> Vec3 {
        self.v + self.w.cross(at - self.p)
    }

    fn impulse(&mut self, j: Vec3, at: Vec3) {
        self.v += j / self.mass;
        let t = (at - self.p).cross(j);
        let local = self.q.conjugate() * t;
        self.w += self.q * (local * self.inv_i);
        self.wake();
    }

    pub fn wake(&mut self) {
        self.asleep = false;
        self.still = 0.0;
    }
}

/// Floating, as bubbles do: spring (to home, per s²), damping (per s), wander (how far it drifts about home, m),
/// upright (how fast it turns back upright, facing the camera, per s).
pub struct Hover {
    pub spring: f32,
    pub damping: f32,
    pub wander: f32,
    pub upright: f32,
}

pub struct Physics {
    pub ground: f32,
    /// x, z, radius, top.
    pub pillar: Option<[f32; 4]>,
    /// x0, x1, z0, z1.
    pub bounds: Option<[f32; 4]>,
    pub gravity: f32,
    pub hover: Option<Hover>,
    pub round: bool,
    /// Where floating things turn to (the camera).
    pub face: Option<Vec3>,
    clock: f32,
    pub bodies: Vec<Body>,
    /// The body held and pulled about on a string (scenephysics.Pull).
    pub pull: Option<Pull>,
}

/// A body pulled on a string from a point on it (`local`, in its own frame) towards `target`; it snaps when
/// stretched too far.
#[derive(Clone, Copy, Debug)]
pub struct Pull {
    pub body: usize,
    pub local: Vec3,
    pub target: Vec3,
}

/// The string's slack length, its pull at full stretch (per kg), its damping, and how many lengths it snaps at.
const STRETCH: f32 = 1.4;
const FORCE: f32 = 42.0;
const DAMPING: f32 = 3.2;
const SNAP: f32 = 2.4;

fn integrate(q: Quat, w: Vec3, h: f32) -> Quat {
    let (x, y, z, s) = (q.x, q.y, q.z, q.w);
    let out = Quat::from_xyzw(
        x + 0.5 * h * (w.x * s + w.y * z - w.z * y),
        y + 0.5 * h * (w.y * s + w.z * x - w.x * z),
        z + 0.5 * h * (w.z * s + w.x * y - w.y * x),
        s + 0.5 * h * (-w.x * x - w.y * y - w.z * z),
    );
    let length = out.length();
    if length > 0.0 { out / length } else { out }
}

impl Physics {
    pub fn new(ground: f32, pillar: Option<[f32; 4]>, bounds: Option<[f32; 4]>) -> Self {
        Self {
            ground,
            pillar,
            bounds,
            gravity: 9.8,
            hover: None,
            round: false,
            face: None,
            clock: 0.0,
            bodies: Vec::new(),
            pull: None,
        }
    }

    pub fn step(&mut self, dt: f32) {
        let h = dt.min(1.0 / 30.0) / 4.0;
        for _ in 0..4 {
            self.sub(h);
        }
    }

    /// Whether something's moving that the next frames must show: one held, or one falling (not one floating at
    /// its home: that's the scene's own motion).
    pub fn moving(&self) -> bool {
        self.pull.is_some() || self.bodies.iter().any(|b| !b.asleep && b.home.is_none())
    }

    fn sub(&mut self, h: f32) {
        if let Some(pull) = self.pull
            && let Some(b) = self.bodies.get_mut(pull.body)
        {
            let anchor = b.world(pull.local);
            let d = pull.target - anchor;
            let length = d.length();
            if length > STRETCH * SNAP {
                self.pull = None;
            } else if length > 1e-5 {
                let tension = (length / STRETCH).min(1.0);
                let va = b.velocity_at(anchor);
                let j = (d * (FORCE * tension / length) - va * DAMPING) * h * b.mass;
                b.impulse(j, anchor);
                b.w *= (-1.2 * h).exp();
            }
        }
        self.clock += h;
        let (lin, ang) = ((-0.08 * h).exp(), (-0.5 * h).exp());
        for i in 0..self.bodies.len() {
            if self.bodies[i].asleep {
                continue;
            }
            if self.hover.is_some() && self.bodies[i].home.is_some() {
                self.float(i, h);
            } else {
                self.bodies[i].v.y -= self.gravity * h;
            }
            let b = &mut self.bodies[i];
            b.v *= lin;
            b.w *= ang;
            b.p += b.v * h;
            b.q = integrate(b.q, b.w, h);
        }
        for _ in 0..2 {
            self.contacts();
        }
        let hovering = self.hover.is_some();
        let held = self.pull.map(|pull| pull.body);
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if b.asleep || held == Some(i) || (hovering && b.home.is_some()) {
                continue;
            }
            if b.v.length_squared() < 0.004 && b.w.length_squared() < 0.012 {
                b.still += h;
                if b.still > 0.5 {
                    b.asleep = true;
                    b.v = Vec3::ZERO;
                    b.w = Vec3::ZERO;
                }
            } else {
                b.still = 0.0;
            }
        }
    }

    /// A floating body's step: its spring home, past a wandering point (three slow sines a body, its own phase),
    /// and turned back upright, its front to the camera.
    fn float(&mut self, i: usize, h: f32) {
        let Some(hv) = &self.hover else { return };
        let (t, face) = (self.clock, self.face);
        let b = &mut self.bodies[i];
        let Some(home) = b.home else { return };
        let k = b.phase * std::f32::consts::TAU;
        let goal = home
            + Vec3::new(
                hv.wander * (t * 0.31 + k).sin(),
                hv.wander * 0.6 * (t * 0.43 + k * 1.7).sin(),
                hv.wander * 0.5 * (t * 0.27 + k * 2.3).sin(),
            );
        let damp = (-hv.damping * h).exp();
        b.v = (b.v + (goal - b.p) * hv.spring * h) * damp;
        if self.pull.is_some_and(|pull| pull.body == i) {
            return;
        }
        let turn = face.map_or(0.0, |f| (f.x - b.p.x).atan2(f.z - b.p.z));
        let want = Quat::from_rotation_y(turn + 0.12 * (t * 0.5 + k).sin());
        let sgn = if want.dot(b.q) < 0.0 { -1.0 } else { 1.0 };
        let e = 1.0 - (-hv.upright * h).exp();
        let q = b.q + (want * sgn - b.q) * e;
        let n = q.length();
        b.q = if n > 0.0 { q / n } else { q };
        b.w *= (-hv.upright * 2.0 * h).exp();
    }

    fn contacts(&mut self) {
        let g = self.ground;
        for b in &mut self.bodies {
            if b.asleep {
                continue;
            }
            let mut push = 0.0f32;
            for c in CORNERS {
                let at = b.world(Vec3::from(c) * b.half);
                let depth = g - at.y;
                if depth <= 0.0 {
                    continue;
                }
                push = push.max(depth);
                let va = b.velocity_at(at);
                if va.y < 0.0 {
                    let e = if va.y < -1.0 { 0.2 } else { 0.0 };
                    let jn = -(1.0 + e) * va.y * b.mass / 4.0;
                    let slide = (va.x * va.x + va.z * va.z).sqrt();
                    let jt = if slide > 1e-4 {
                        (0.7 * jn).min(slide * b.mass / 4.0) / slide
                    } else {
                        0.0
                    };
                    b.impulse(Vec3::new(-va.x * jt, jn, -va.z * jt), at);
                }
            }
            if push > 0.002 {
                b.p.y += 0.8 * (push - 0.002);
            }
            if let Some([px, pz, pr, top]) = self.pillar {
                let (dx, dz) = (b.p.x - px, b.p.z - pz);
                let d = (dx * dx + dz * dz).sqrt();
                let r = pr + b.radius * 0.8;
                if d < r && b.p.y - b.half.y < top && d > 1e-4 {
                    let (nx, nz) = (dx / d, dz / d);
                    b.p.x += nx * (r - d);
                    b.p.z += nz * (r - d);
                    let vn = b.v.x * nx + b.v.z * nz;
                    if vn < 0.0 {
                        b.v.x -= 1.3 * vn * nx;
                        b.v.z -= 1.3 * vn * nz;
                    }
                }
            }
            if let Some([x0, x1, z0, z1]) = self.bounds {
                if b.p.x < x0 {
                    (b.p.x, b.v.x) = (x0, b.v.x.abs() * 0.3);
                }
                if b.p.x > x1 {
                    (b.p.x, b.v.x) = (x1, -b.v.x.abs() * 0.3);
                }
                if b.p.z < z0 {
                    (b.p.z, b.v.z) = (z0, b.v.z.abs() * 0.3);
                }
                if b.p.z > z1 {
                    (b.p.z, b.v.z) = (z1, -b.v.z.abs() * 0.3);
                }
            }
            if b.p.y < g - 1.0 {
                b.p.y = g + b.half.y;
                b.v = Vec3::ZERO;
            }
        }
        if self.round {
            self.balls();
        } else {
            self.boxes();
        }
    }

    fn pairs(&mut self, mut each: impl FnMut(&mut Body, &mut Body)) {
        for i in 0..self.bodies.len() {
            let (head, tail) = self.bodies.split_at_mut(i + 1);
            let a = &mut head[i];
            for b in tail {
                if !(a.asleep && b.asleep) {
                    each(a, b);
                }
            }
        }
    }

    /// Round bodies pushed apart in 3D, each a ball as wide as its smallest side, and bounced off each other.
    fn balls(&mut self) {
        self.pairs(|a, b| {
            let d = b.p - a.p;
            let length = d.length();
            let r = a.half.min_element() + b.half.min_element();
            if length >= r || length < 1e-4 {
                return;
            }
            let d = d / length;
            let over = (r - length) * 0.5;
            a.p -= d * over;
            b.p += d * over;
            let rv = (b.v - a.v).dot(d);
            if rv < 0.0 {
                let j = -1.4 * rv / (1.0 / a.mass + 1.0 / b.mass);
                a.v -= j * d / a.mass;
                b.v += j * d / b.mass;
            }
            a.wake();
            b.wake();
        });
    }

    fn boxes(&mut self) {
        self.pairs(|a, b| {
            let (dx, dz) = (b.p.x - a.p.x, b.p.z - a.p.z);
            if (b.p.y - a.p.y).abs() > a.half.y + b.half.y {
                return;
            }
            let d = (dx * dx + dz * dz).sqrt();
            let r = (a.half.x.min(a.half.z) + b.half.x.min(b.half.z)) * 1.05;
            if d >= r || d < 1e-4 {
                return;
            }
            let (nx, nz) = (dx / d, dz / d);
            let over = (r - d) * 0.5;
            a.p.x -= nx * over;
            a.p.z -= nz * over;
            b.p.x += nx * over;
            b.p.z += nz * over;
            let rv = (b.v.x - a.v.x) * nx + (b.v.z - a.v.z) * nz;
            if rv < 0.0 {
                let j = -1.15 * rv / (1.0 / a.mass + 1.0 / b.mass);
                a.v.x -= j * nx / a.mass;
                a.v.z -= j * nz / a.mass;
                b.v.x += j * nx / b.mass;
                b.v.z += j * nz / b.mass;
            }
            a.wake();
            b.wake();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_box_comes_to_rest_on_the_ground() {
        // (as scenephysics.py's does: on the ground, barely moving; it creeps, never quite asleep, there too)
        let mut ph = Physics::new(0.0, None, None);
        let mut b = Body::new(Vec3::new(0.3, 0.2, 0.3), 1.0);
        b.p = Vec3::new(0.0, 1.0, 0.0);
        ph.bodies.push(b);
        for _ in 0..600 {
            ph.step(1.0 / 60.0);
        }
        let b = &ph.bodies[0];
        assert!(b.v.length() < 0.05, "still moving: {:?}", b.v);
        assert!((b.p.y - 0.2).abs() < 0.02, "rests at {}", b.p.y);
    }
}
