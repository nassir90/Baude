"""Geometry for the theme's models, in plain Python: meshes as flat lists, and the shapes the scene's made of."""
import math
import random


class Geo:
    def __init__(self):
        self.pos, self.nrm, self.uv, self.col, self.custom, self.idx = [], [], [], [], [], []

    @property
    def n(self):
        return len(self.pos) // 3

    def vert(self, p, nrm=(0, 1, 0), uv=(0, 0)):
        self.pos += p; self.nrm += nrm; self.uv += uv
        return self.n - 1

    def add(self, other, m=None):
        base = self.n
        if m is None:
            self.pos += other.pos; self.nrm += other.nrm
        else:
            for i in range(other.n):
                self.pos += apply(m, other.pos[i * 3:i * 3 + 3])
                self.nrm += normalize(apply3(m, other.nrm[i * 3:i * 3 + 3]))
        self.uv += other.uv if other.uv else [0, 0] * other.n
        self.idx += [i + base for i in other.idx]
        return self

    def transformed(self, m):
        return Geo().add(self, m)

    def recompute_normals(self):
        nrm = [0.0] * len(self.pos)
        for t in range(0, len(self.idx), 3):
            a, b, c = self.idx[t:t + 3]
            pa, pb, pc = self.pos[a * 3:a * 3 + 3], self.pos[b * 3:b * 3 + 3], self.pos[c * 3:c * 3 + 3]
            n = cross(sub(pb, pa), sub(pc, pa))
            for v in (a, b, c):
                for k in range(3):
                    nrm[v * 3 + k] += n[k]
        self.nrm = []
        for i in range(self.n):
            self.nrm += normalize(nrm[i * 3:i * 3 + 3])
        return self


def sub(a, b): return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
def cross(a, b): return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
def dot(a, b): return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def normalize(v):
    l = math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) or 1.0
    return [v[0] / l, v[1] / l, v[2] / l]


# 4x4 column-major matrices
def ident(): return [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
def mul(a, b): return [sum(a[k * 4 + r] * b[c * 4 + k] for k in range(4)) for c in range(4) for r in range(4)]
def T(x, y, z): m = ident(); m[12], m[13], m[14] = x, y, z; return m
def S(x, y=None, z=None): m = ident(); m[0], m[5], m[10] = x, x if y is None else y, x if z is None else z; return m


def RX(a):
    c, s = math.cos(a), math.sin(a)
    return [1, 0, 0, 0, 0, c, s, 0, 0, -s, c, 0, 0, 0, 0, 1]


def RY(a):
    c, s = math.cos(a), math.sin(a)
    return [c, 0, -s, 0, 0, 1, 0, 0, s, 0, c, 0, 0, 0, 0, 1]


def RZ(a):
    c, s = math.cos(a), math.sin(a)
    return [c, s, 0, 0, -s, c, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]


def chain(*ms):
    m = ident()
    for x in ms:
        m = mul(m, x)
    return m


def apply(m, p): return [m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12], m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13],
                         m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]]
def apply3(m, p): return [m[0] * p[0] + m[4] * p[1] + m[8] * p[2], m[1] * p[0] + m[5] * p[1] + m[9] * p[2],
                          m[2] * p[0] + m[6] * p[1] + m[10] * p[2]]


def quat_of(m):
    """A rotation matrix's quaternion (x, y, z, w); m without scale."""
    tr = m[0] + m[5] + m[10]
    if tr > 0:
        s = math.sqrt(tr + 1.0) * 2
        return [(m[6] - m[9]) / s, (m[8] - m[2]) / s, (m[1] - m[4]) / s, 0.25 * s]
    if m[0] > m[5] and m[0] > m[10]:
        s = math.sqrt(1.0 + m[0] - m[5] - m[10]) * 2
        return [0.25 * s, (m[4] + m[1]) / s, (m[8] + m[2]) / s, (m[6] - m[9]) / s]
    if m[5] > m[10]:
        s = math.sqrt(1.0 + m[5] - m[0] - m[10]) * 2
        return [(m[4] + m[1]) / s, 0.25 * s, (m[9] + m[6]) / s, (m[8] - m[2]) / s]
    s = math.sqrt(1.0 + m[10] - m[0] - m[5]) * 2
    return [(m[8] + m[2]) / s, (m[9] + m[6]) / s, 0.25 * s, (m[1] - m[4]) / s]


# ---- shapes

def grid(w, d, nx, nz, height=None, uv_repeat=1.0):
    g = Geo()
    for j in range(nz + 1):
        for i in range(nx + 1):
            x = -w / 2 + w * i / nx
            z = -d / 2 + d * j / nz
            y = height(x, z) if height else 0.0
            g.vert([x, y, z], [0, 1, 0], [i / nx * uv_repeat, j / nz * uv_repeat])
    for j in range(nz):
        for i in range(nx):
            a = j * (nx + 1) + i
            b, c, d2 = a + 1, a + nx + 1, a + nx + 2
            g.idx += [a, c, b, b, c, d2]
    if height:
        g.recompute_normals()
    return g


def quad(w=1.0, h=1.0, facing="z"):
    g = Geo()
    for (x, y, u, v) in ((-0.5, -0.5, 0, 1), (0.5, -0.5, 1, 1), (0.5, 0.5, 1, 0), (-0.5, 0.5, 0, 0)):
        if facing == "z":
            g.vert([x * w, y * h, 0], [0, 0, 1], [u, v])
        else:
            g.vert([x * w, 0, -y * h], [0, 1, 0], [u, v])
    g.idx += [0, 1, 2, 0, 2, 3]
    return g


def sphere(r=1.0, seg=16, rings=10):
    g = Geo()
    for j in range(rings + 1):
        th = math.pi * j / rings
        for i in range(seg + 1):
            ph = 2 * math.pi * i / seg
            n = [math.sin(th) * math.cos(ph), math.cos(th), math.sin(th) * math.sin(ph)]
            g.vert([n[0] * r, n[1] * r, n[2] * r], n, [i / seg, j / rings])
    for j in range(rings):
        for i in range(seg):
            a = j * (seg + 1) + i
            b, c, d = a + 1, a + seg + 1, a + seg + 2
            g.idx += [a, b, c, b, d, c]
    return g


def cylinder(r0, r1, h, seg=12, caps=True, uv_v=1.0):
    """From y=0 (radius r0) to y=h (radius r1)."""
    g = Geo()
    slope = (r0 - r1) / h if h else 0
    for j in (0, 1):
        for i in range(seg + 1):
            a = 2 * math.pi * i / seg
            r = r0 if j == 0 else r1
            n = normalize([math.cos(a), slope, math.sin(a)])
            g.vert([math.cos(a) * r, j * h, math.sin(a) * r], n, [i / seg, j * uv_v])
    for i in range(seg):
        a, b, c, d = i, i + 1, seg + 1 + i, seg + 2 + i
        g.idx += [a, c, b, b, c, d]
    if caps:
        for (y, r, ny) in ((0, r0, -1), (h, r1, 1)):
            if r <= 0:
                continue
            c0 = g.vert([0, y, 0], [0, ny, 0], [0.5, 0.5])
            for i in range(seg + 1):
                a = 2 * math.pi * i / seg
                g.vert([math.cos(a) * r, y, math.sin(a) * r], [0, ny, 0], [0.5 + math.cos(a) / 2, 0.5 + math.sin(a) / 2])
            for i in range(seg):
                if ny > 0:
                    g.idx += [c0, c0 + 2 + i, c0 + 1 + i]
                else:
                    g.idx += [c0, c0 + 1 + i, c0 + 2 + i]
    return g


def tube(path, radius, seg=8, closed=False, radius_at=None, uv_u=1.0):
    """A tube along a polyline (parallel-transported frames); radius_at(t) shapes it."""
    g = Geo()
    n = len(path)
    tangents = []
    for i in range(n):
        a = path[max(i - 1, 0)]; b = path[min(i + 1, n - 1)]
        tangents.append(normalize(sub(b, a)))
    up = [0, 1, 0] if abs(tangents[0][1]) < 0.9 else [1, 0, 0]
    nrm = normalize(cross(tangents[0], up))
    total = 0.0
    for i in range(n):
        t = tangents[i]
        nrm = normalize(sub(nrm, [x * dot(nrm, t) for x in t]))
        bin_ = cross(t, nrm)
        if i:
            total += math.dist(path[i], path[i - 1])
        r = radius * (radius_at(i / (n - 1)) if radius_at else 1.0)
        for k in range(seg + 1):
            a = 2 * math.pi * k / seg
            d = [math.cos(a) * nrm[j] + math.sin(a) * bin_[j] for j in range(3)]
            g.vert([path[i][j] + d[j] * r for j in range(3)], d, [k / seg, total * uv_u])
    for i in range(n - 1):
        for k in range(seg):
            a = i * (seg + 1) + k
            b, c, d = a + 1, a + seg + 1, a + seg + 2
            g.idx += [a, c, b, b, c, d]
    return g


def box(x, y, z, bevel=0.0):
    """A box centred on the origin; bevel > 0 rounds its normals at the edges a little (soft look, no extra
    geometry)."""
    g = Geo()
    hx, hy, hz = x / 2, y / 2, z / 2
    faces = [([1, 0, 0], [0, 0, -1], [0, 1, 0]), ([-1, 0, 0], [0, 0, 1], [0, 1, 0]),
             ([0, 1, 0], [1, 0, 0], [0, 0, -1]), ([0, -1, 0], [1, 0, 0], [0, 0, 1]),
             ([0, 0, 1], [1, 0, 0], [0, 1, 0]), ([0, 0, -1], [-1, 0, 0], [0, 1, 0])]
    for n, u, v in faces:
        base = g.n
        for (a, b, uu, vv) in ((-1, -1, 0, 1), (1, -1, 1, 1), (1, 1, 1, 0), (-1, 1, 0, 0)):
            p = [n[k] * [hx, hy, hz][k] + u[k] * a * [hx, hy, hz][k] + v[k] * b * [hx, hy, hz][k] for k in range(3)]
            nn = n if not bevel else normalize([n[k] + bevel * (u[k] * a + v[k] * b) for k in range(3)])
            # (uv scaled by the face's size, so a pattern's the same size on every face)
            su = abs(sum(u[k] * [x, y, z][k] for k in range(3)))
            sv = abs(sum(v[k] * [x, y, z][k] for k in range(3)))
            g.vert(p, nn, [uu * su, vv * sv])
        g.idx += [base, base + 1, base + 2, base, base + 2, base + 3]
    return g


def torus(R, r, seg=24, tube_seg=8):
    g = Geo()
    for i in range(seg + 1):
        a = 2 * math.pi * i / seg
        c = [math.cos(a) * R, 0, math.sin(a) * R]
        for j in range(tube_seg + 1):
            b = 2 * math.pi * j / tube_seg
            n = [math.cos(a) * math.cos(b), math.sin(b), math.sin(a) * math.cos(b)]
            g.vert([c[0] + n[0] * r, n[1] * r, c[2] + n[2] * r], n, [i / seg, j / tube_seg])
    for i in range(seg):
        for j in range(tube_seg):
            a = i * (tube_seg + 1) + j
            b, c, d = a + 1, a + tube_seg + 1, a + tube_seg + 2
            g.idx += [a, b, c, b, d, c]
    return g


def star_solid(size, depth, points=5, inner=0.45):
    """A faceted star: its outline fanned to an apex in front and one behind, flat-shaded."""
    g = Geo()
    outline = []
    for i in range(points * 2):
        a = math.pi / 2 + i * math.pi / points
        r = size if i % 2 == 0 else size * inner
        outline.append([math.cos(a) * r, math.sin(a) * r, 0])
    for apex in ([0, 0, depth], [0, 0, -depth]):
        for i in range(len(outline)):
            a, b = outline[i], outline[(i + 1) % len(outline)]
            tri = [a, b, apex] if apex[2] > 0 else [b, a, apex]
            n = normalize(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0])))
            base = g.n
            for p in tri:
                g.vert(p, n, [0.5, 0.5])
            g.idx += [base, base + 1, base + 2]
    return g


def catmull(points, steps):
    """A Catmull-Rom curve through points, steps samples between each pair."""
    out = []
    n = len(points)
    for i in range(n - 1):
        p0, p1, p2, p3 = points[max(i - 1, 0)], points[i], points[i + 1], points[min(i + 2, n - 1)]
        for s in range(steps):
            t = s / steps
            t2, t3 = t * t, t * t * t
            out.append([0.5 * ((2 * p1[k]) + (-p0[k] + p2[k]) * t + (2 * p0[k] - 5 * p1[k] + 4 * p2[k] - p3[k]) * t2 +
                               (-p0[k] + 3 * p1[k] - 3 * p2[k] + p3[k]) * t3) for k in range(3)])
    out.append(points[-1])
    return out


# ---- noise (Silkrun's: value noise, fbm)

def hash2(x, y):
    v = math.sin(x * 127.1 + y * 311.7) * 43758.5453
    return v - math.floor(v)


def vnoise(x, y):
    ix, iy = math.floor(x), math.floor(y)
    fx, fy = x - ix, y - iy
    ux, uy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
    a, b = hash2(ix, iy), hash2(ix + 1, iy)
    c, d = hash2(ix, iy + 1), hash2(ix + 1, iy + 1)
    return a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy


def fbm(x, y, octaves=4):
    v, a = 0.0, 0.5
    for _ in range(octaves):
        v += a * vnoise(x, y)
        x, y = x * 2.03, y * 2.03
        a *= 0.5
    return v


def smoothstep(e0, e1, x):
    t = max(0.0, min(1.0, (x - e0) / (e1 - e0)))
    return t * t * (3 - 2 * t)
