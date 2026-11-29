"""scenephysics — boxes that fall, tumble and rest on the ground, and one of them pulled about on a string: what a
scene's slot with "drag": {"string": {...}} does (presents under the tree), as the phone's Physics.kt does it.
Impulses at the boxes' corners, friction, a pillar (the tree's trunk) and walls; boxes push each other apart. No GTK."""
import math

from scenemath import compose, conj, cross, rotate

CORNERS = [(-1, -1, -1), (1, -1, -1), (-1, -1, 1), (1, -1, 1), (-1, 1, -1), (1, 1, -1), (-1, 1, 1), (1, 1, 1)]


class Body:
    def __init__(self, half, mass=1.0):
        self.half, self.mass = list(half), mass
        self.p, self.q, self.v, self.w = [0.0] * 3, [0.0, 0.0, 0.0, 1.0], [0.0] * 3, [0.0] * 3
        hx, hy, hz = (max(h, 1e-3) for h in half)
        self.inv_i = [12 / (mass * (4 * hy * hy + 4 * hz * hz)), 12 / (mass * (4 * hx * hx + 4 * hz * hz)),
                      12 / (mass * (4 * hx * hx + 4 * hy * hy))]
        self.still, self.asleep = 0.0, False
        self.radius = math.sqrt(half[0] * half[0] + half[2] * half[2])

    def matrix(self):
        return compose(self.p, self.q, (1.0, 1.0, 1.0))

    def world(self, local):
        r = rotate(self.q, local)
        return [r[0] + self.p[0], r[1] + self.p[1], r[2] + self.p[2]]

    def velocity_at(self, at):
        c = cross(self.w, [at[0] - self.p[0], at[1] - self.p[1], at[2] - self.p[2]])
        return [self.v[0] + c[0], self.v[1] + c[1], self.v[2] + c[2]]

    def impulse(self, j, at):
        for k in range(3):
            self.v[k] += j[k] / self.mass
        t = cross([at[0] - self.p[0], at[1] - self.p[1], at[2] - self.p[2]], j)
        local = rotate(conj(self.q), t)
        dw = rotate(self.q, [local[k] * self.inv_i[k] for k in range(3)])
        for k in range(3):
            self.w[k] += dw[k]
        self.wake()

    def wake(self):
        self.asleep, self.still = False, 0.0


class Pull:
    def __init__(self, body, local):
        self.body, self.local, self.target = body, list(local), [0.0] * 3


def integrate(q, w, h):
    x, y, z, s = q
    q[0] += 0.5 * h * (w[0] * s + w[1] * z - w[2] * y)
    q[1] += 0.5 * h * (w[1] * s + w[2] * x - w[0] * z)
    q[2] += 0.5 * h * (w[2] * s + w[0] * y - w[1] * x)
    q[3] += 0.5 * h * (-w[0] * x - w[1] * y - w[2] * z)
    length = math.sqrt(sum(c * c for c in q)) or 1.0
    for k in range(4):
        q[k] /= length


class Physics:
    def __init__(self, ground=0.0, pillar=None, bounds=None):
        self.ground, self.pillar, self.bounds = ground, pillar, bounds
        self.bodies, self.pull = [], None
        self.stretch, self.force, self.damping, self.snap = 1.4, 42.0, 3.2, 2.4

    def moving(self):
        return self.pull is not None or any(not b.asleep for b in self.bodies)

    def step(self, dt):
        h = min(dt, 1 / 30) / 4
        for _ in range(4):
            self._sub(h)

    def _sub(self, h):
        pl = self.pull
        if pl is not None:
            b = pl.body
            anchor = b.world(pl.local)
            d = [pl.target[k] - anchor[k] for k in range(3)]
            length = math.sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            if length > self.stretch * self.snap:
                self.pull = None
            elif length > 1e-5:
                tension = min(length / self.stretch, 1.0)
                va = b.velocity_at(anchor)
                b.impulse([(d[k] * (self.force * tension / length) - va[k] * self.damping) * h * b.mass
                           for k in range(3)], anchor)
                f = math.exp(-1.2 * h)
                b.w = [c * f for c in b.w]
        lin, ang = math.exp(-0.08 * h), math.exp(-0.5 * h)
        for b in self.bodies:
            if b.asleep:
                continue
            b.v[1] -= 9.8 * h
            for k in range(3):
                b.v[k] *= lin
                b.w[k] *= ang
                b.p[k] += b.v[k] * h
            integrate(b.q, b.w, h)
        for _ in range(2):
            self._contacts()
        for b in self.bodies:
            if b.asleep or (self.pull is not None and self.pull.body is b):
                continue
            v2, w2 = sum(c * c for c in b.v), sum(c * c for c in b.w)
            if v2 < 0.004 and w2 < 0.012:
                b.still += h
                if b.still > 0.5:
                    b.asleep, b.v, b.w = True, [0.0] * 3, [0.0] * 3
            else:
                b.still = 0.0

    def _contacts(self):
        g = self.ground
        for b in self.bodies:
            if b.asleep:
                continue
            push = 0.0
            for c in CORNERS:
                at = b.world([c[0] * b.half[0], c[1] * b.half[1], c[2] * b.half[2]])
                depth = g - at[1]
                if depth <= 0:
                    continue
                push = max(push, depth)
                va = b.velocity_at(at)
                if va[1] < 0:
                    e = 0.2 if va[1] < -1 else 0.0
                    jn = -(1 + e) * va[1] * b.mass / 4
                    slide = math.sqrt(va[0] * va[0] + va[2] * va[2])
                    jt = min(0.7 * jn, slide * b.mass / 4) / slide if slide > 1e-4 else 0.0
                    b.impulse([-va[0] * jt, jn, -va[2] * jt], at)
            if push > 0.002:
                b.p[1] += 0.8 * (push - 0.002)
            if self.pillar:
                px, pz, pr, top = self.pillar
                dx, dz = b.p[0] - px, b.p[2] - pz
                d = math.sqrt(dx * dx + dz * dz)
                r = pr + b.radius * 0.8
                if d < r and b.p[1] - b.half[1] < top and d > 1e-4:
                    nx, nz = dx / d, dz / d
                    b.p[0] += nx * (r - d)
                    b.p[2] += nz * (r - d)
                    vn = b.v[0] * nx + b.v[2] * nz
                    if vn < 0:
                        b.v[0] -= 1.3 * vn * nx
                        b.v[2] -= 1.3 * vn * nz
            if self.bounds:
                x0, x1, z0, z1 = self.bounds
                if b.p[0] < x0:
                    b.p[0], b.v[0] = x0, abs(b.v[0]) * 0.3
                if b.p[0] > x1:
                    b.p[0], b.v[0] = x1, -abs(b.v[0]) * 0.3
                if b.p[2] < z0:
                    b.p[2], b.v[2] = z0, abs(b.v[2]) * 0.3
                if b.p[2] > z1:
                    b.p[2], b.v[2] = z1, -abs(b.v[2]) * 0.3
            if b.p[1] < g - 1:
                b.p[1], b.v = g + b.half[1], [0.0] * 3
        bodies = self.bodies
        for i in range(len(bodies)):
            for j in range(i + 1, len(bodies)):
                a, b = bodies[i], bodies[j]
                if a.asleep and b.asleep:
                    continue
                dx, dz = b.p[0] - a.p[0], b.p[2] - a.p[2]
                if abs(b.p[1] - a.p[1]) > a.half[1] + b.half[1]:
                    continue
                d = math.sqrt(dx * dx + dz * dz)
                r = (min(a.half[0], a.half[2]) + min(b.half[0], b.half[2])) * 1.05
                if d >= r or d < 1e-4:
                    continue
                nx, nz = dx / d, dz / d
                over = (r - d) * 0.5
                a.p[0] -= nx * over
                a.p[2] -= nz * over
                b.p[0] += nx * over
                b.p[2] += nz * over
                rv = (b.v[0] - a.v[0]) * nx + (b.v[2] - a.v[2]) * nz
                if rv < 0:
                    jj = -1.15 * rv / (1 / a.mass + 1 / b.mass)
                    a.v[0] -= jj * nx / a.mass
                    a.v[2] -= jj * nz / a.mass
                    b.v[0] += jj * nx / b.mass
                    b.v[2] += jj * nz / b.mass
                a.wake()
                b.wake()
