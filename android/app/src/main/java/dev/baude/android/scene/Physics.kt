package dev.baude.android.scene

import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sqrt

/** Boxes that fall, tumble and rest on the ground, and one of them pulled about on a string: what a scene's slot with
 * "drag": {"string": {...}} does (presents dragged about under the tree). Impulses at the boxes' corners, friction,
 * a pillar (the tree's trunk) and walls; boxes push each other apart. With `hover` (scene.json's physics.hover) a body
 * with a home floats instead: no gravity, a damped spring to its home, a slow wander about it, kept upright and turned
 * to face `face` (the camera); `round` bodies push each other apart as balls do. */
class Physics(val groundY: Float, val pillar: FloatArray?, val bounds: FloatArray?) {
    class Body(val half: FloatArray, val mass: Float) {
        val p = FloatArray(3)
        val q = floatArrayOf(0f, 0f, 0f, 1f)
        val v = FloatArray(3)
        val w = FloatArray(3)
        val invI = floatArrayOf(
            12f / (mass * (4 * half[1] * half[1] + 4 * half[2] * half[2])),
            12f / (mass * (4 * half[0] * half[0] + 4 * half[2] * half[2])),
            12f / (mass * (4 * half[0] * half[0] + 4 * half[1] * half[1])))
        var still = 0f
        var asleep = false
        /** Where it floats, with hover (null: it falls and rests as a box does). */
        var home: FloatArray? = null
        var phase = 0f
        val radius get() = sqrt(half[0] * half[0] + half[2] * half[2])

        fun matrix(): FloatArray = Mat.compose(p, q, floatArrayOf(1f, 1f, 1f))

        /** A point in its own space, in the world's. */
        fun world(local: FloatArray): FloatArray {
            val r = rotate(q, local)
            return floatArrayOf(r[0] + p[0], r[1] + p[1], r[2] + p[2])
        }

        fun velocityAt(at: FloatArray): FloatArray {
            val r = floatArrayOf(at[0] - p[0], at[1] - p[1], at[2] - p[2])
            val c = cross(w, r)
            return floatArrayOf(v[0] + c[0], v[1] + c[1], v[2] + c[2])
        }

        /** An impulse j at point at (the world's): its velocity and spin changed. */
        fun impulse(j: FloatArray, at: FloatArray) {
            for (k in 0..2) v[k] += j[k] / mass
            val r = floatArrayOf(at[0] - p[0], at[1] - p[1], at[2] - p[2])
            val t = cross(r, j)
            // (the inverse inertia in the world: R · I⁻¹ · Rᵀ)
            val local = rotate(conj(q), t)
            for (k in 0..2) local[k] *= invI[k]
            val dw = rotate(q, local)
            for (k in 0..2) w[k] += dw[k]
            wake()
        }

        fun wake() { asleep = false; still = 0f }
    }

    class Pull(val body: Body, val local: FloatArray) {
        val target = FloatArray(3)
    }

    /** Floating, as bubbles do: spring (to home, per s²), damping (per s), wander (how far it drifts about home, m),
     * upright (how fast it turns back upright, facing face, per s). */
    class Hover(val spring: Float, val damping: Float, val wander: Float, val upright: Float)

    val bodies = ArrayList<Body>()
    var pull: Pull? = null
    var gravity = 9.8f
    var hover: Hover? = null
    var round = false
    @Volatile var face: FloatArray? = null
    private var clock = 0f
    var stretch = 1.4f
    var force = 42f
    var damping = 3.2f
    var snap = 2.4f

    fun step(dt0: Float) {
        val dt = min(dt0, 1f / 30f)
        val n = 4
        val h = dt / n
        repeat(n) { sub(h) }
    }

    private fun sub(h: Float) {
        pull?.let { pl ->
            val b = pl.body
            val anchor = b.world(pl.local)
            val d = floatArrayOf(pl.target[0] - anchor[0], pl.target[1] - anchor[1], pl.target[2] - anchor[2])
            val len = sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            if (len > stretch * snap) { pull = null; return@let }
            if (len > 1e-5f) {
                val tension = min(len / stretch, 1f)
                val va = b.velocityAt(anchor)
                val j = FloatArray(3) { (d[it] * (force * tension / len) - va[it] * damping) * h * b.mass }
                b.impulse(j, anchor)
                val f = exp(-1.2f * h)
                for (k in 0..2) b.w[k] *= f
            }
        }
        clock += h
        for (b in bodies) {
            if (b.asleep) continue
            val home = b.home
            val hv = hover
            if (hv != null && home != null) float(b, home, hv, h) else b.v[1] -= gravity * h
            val lin = exp(-0.08f * h)
            val ang = exp(-0.5f * h)
            for (k in 0..2) { b.v[k] *= lin; b.w[k] *= ang; b.p[k] += b.v[k] * h }
            integrate(b.q, b.w, h)
        }
        repeat(2) { contacts() }
        for (b in bodies) {
            if (b.asleep || pull?.body === b || (hover != null && b.home != null)) continue
            val v2 = b.v[0] * b.v[0] + b.v[1] * b.v[1] + b.v[2] * b.v[2]
            val w2 = b.w[0] * b.w[0] + b.w[1] * b.w[1] + b.w[2] * b.w[2]
            if (v2 < 0.004f && w2 < 0.012f) { b.still += h; if (b.still > 0.5f) { b.asleep = true; b.v.fill(0f); b.w.fill(0f) } }
            else b.still = 0f
        }
    }

    /** A floating body's step: its spring home, past a wandering point (three slow sines a body, its own phase), and
     * turned back upright, its front to face. */
    private fun float(b: Body, home: FloatArray, hv: Hover, h: Float) {
        val k = b.phase * 6.2831f
        val wx = hv.wander * kotlin.math.sin(clock * 0.31f + k)
        val wy = hv.wander * 0.6f * kotlin.math.sin(clock * 0.43f + k * 1.7f)
        val wz = hv.wander * 0.5f * kotlin.math.sin(clock * 0.27f + k * 2.3f)
        val goal = floatArrayOf(home[0] + wx, home[1] + wy, home[2] + wz)
        val damp = exp(-hv.damping * h)
        for (i in 0..2) { b.v[i] += (goal[i] - b.p[i]) * hv.spring * h; b.v[i] *= damp }
        if (pull?.body === b) return
        val f = face
        val yaw = if (f != null) kotlin.math.atan2(f[0] - b.p[0], f[2] - b.p[2]) else 0f
        val want = yaw(yaw + 0.12f * kotlin.math.sin(clock * 0.5f + k))
        // (the shorter way round, eased toward it; its spin let go)
        val dot = want[0] * b.q[0] + want[1] * b.q[1] + want[2] * b.q[2] + want[3] * b.q[3]
        val sgn = if (dot < 0) -1f else 1f
        val e = 1f - exp(-hv.upright * h)
        for (i in 0..3) b.q[i] += (want[i] * sgn - b.q[i]) * e
        val l = sqrt(b.q[0] * b.q[0] + b.q[1] * b.q[1] + b.q[2] * b.q[2] + b.q[3] * b.q[3])
        for (i in 0..3) b.q[i] /= l
        val wd = exp(-hv.upright * 2f * h)
        for (i in 0..2) b.w[i] *= wd
    }

    private val corners = arrayOf(
        floatArrayOf(-1f, -1f, -1f), floatArrayOf(1f, -1f, -1f), floatArrayOf(-1f, -1f, 1f), floatArrayOf(1f, -1f, 1f),
        floatArrayOf(-1f, 1f, -1f), floatArrayOf(1f, 1f, -1f), floatArrayOf(-1f, 1f, 1f), floatArrayOf(1f, 1f, 1f))

    private fun contacts() {
        for (b in bodies) {
            if (b.asleep) continue
            var push = 0f
            for (c in corners) {
                val at = b.world(floatArrayOf(c[0] * b.half[0], c[1] * b.half[1], c[2] * b.half[2]))
                val depth = groundY - at[1]
                if (depth <= 0f) continue
                push = max(push, depth)
                val va = b.velocityAt(at)
                if (va[1] < 0f) {
                    val e = if (va[1] < -1f) 0.2f else 0f
                    val jn = -(1 + e) * va[1] * b.mass / 4f
                    // (friction against the sliding, at most μ of the push)
                    val slide = sqrt(va[0] * va[0] + va[2] * va[2])
                    val jt = if (slide > 1e-4f) min(0.7f * jn, slide * b.mass / 4f) / slide else 0f
                    b.impulse(floatArrayOf(-va[0] * jt, jn, -va[2] * jt), at)
                }
            }
            if (push > 0.002f) b.p[1] += 0.8f * (push - 0.002f)
            pillar?.let { (px, pz, pr, top) ->
                val dx = b.p[0] - px
                val dz = b.p[2] - pz
                val d = sqrt(dx * dx + dz * dz)
                val r = pr + b.radius * 0.8f
                if (d < r && b.p[1] - b.half[1] < top && d > 1e-4f) {
                    val nx = dx / d; val nz = dz / d
                    b.p[0] += nx * (r - d); b.p[2] += nz * (r - d)
                    val vn = b.v[0] * nx + b.v[2] * nz
                    if (vn < 0) { b.v[0] -= 1.3f * vn * nx; b.v[2] -= 1.3f * vn * nz }
                }
            }
            bounds?.let { (x0, x1, z0, z1) ->
                if (b.p[0] < x0) { b.p[0] = x0; b.v[0] = abs(b.v[0]) * 0.3f }
                if (b.p[0] > x1) { b.p[0] = x1; b.v[0] = -abs(b.v[0]) * 0.3f }
                if (b.p[2] < z0) { b.p[2] = z0; b.v[2] = abs(b.v[2]) * 0.3f }
                if (b.p[2] > z1) { b.p[2] = z1; b.v[2] = -abs(b.v[2]) * 0.3f }
            }
            if (b.p[1] < groundY - 1f) { b.p[1] = groundY + b.half[1]; b.v.fill(0f) }
        }
        // (boxes pushed apart: as round as their footprint, where they overlap in height; round ones as balls)
        if (round) { balls(); return }
        for (i in bodies.indices) for (j in i + 1 until bodies.size) {
            val a = bodies[i]; val b = bodies[j]
            if (a.asleep && b.asleep) continue
            val dx = b.p[0] - a.p[0]; val dz = b.p[2] - a.p[2]
            val dy = abs(b.p[1] - a.p[1])
            if (dy > a.half[1] + b.half[1]) continue
            val d = sqrt(dx * dx + dz * dz)
            val r = (min(a.half[0], a.half[2]) + min(b.half[0], b.half[2])) * 1.05f
            if (d >= r || d < 1e-4f) continue
            val nx = dx / d; val nz = dz / d
            val over = (r - d) * 0.5f
            a.p[0] -= nx * over; a.p[2] -= nz * over
            b.p[0] += nx * over; b.p[2] += nz * over
            val rv = (b.v[0] - a.v[0]) * nx + (b.v[2] - a.v[2]) * nz
            if (rv < 0) {
                val jj = -1.15f * rv / (1 / a.mass + 1 / b.mass)
                a.v[0] -= jj * nx / a.mass; a.v[2] -= jj * nz / a.mass
                b.v[0] += jj * nx / b.mass; b.v[2] += jj * nz / b.mass
            }
            a.wake(); b.wake()
        }
    }

    /** Round bodies pushed apart in 3D, each as a ball as wide as its smallest side, and bounced off each other. */
    private fun balls() {
        for (i in bodies.indices) for (j in i + 1 until bodies.size) {
            val a = bodies[i]; val b = bodies[j]
            if (a.asleep && b.asleep) continue
            val d = floatArrayOf(b.p[0] - a.p[0], b.p[1] - a.p[1], b.p[2] - a.p[2])
            val len = sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            val r = minOf(a.half[0], a.half[1], a.half[2]) + minOf(b.half[0], b.half[1], b.half[2])
            if (len >= r || len < 1e-4f) continue
            for (k in 0..2) d[k] /= len
            val over = (r - len) * 0.5f
            for (k in 0..2) { a.p[k] -= d[k] * over; b.p[k] += d[k] * over }
            val rv = (b.v[0] - a.v[0]) * d[0] + (b.v[1] - a.v[1]) * d[1] + (b.v[2] - a.v[2]) * d[2]
            if (rv < 0) {
                val jj = -1.4f * rv / (1 / a.mass + 1 / b.mass)
                for (k in 0..2) { a.v[k] -= jj * d[k] / a.mass; b.v[k] += jj * d[k] / b.mass }
            }
            a.wake(); b.wake()
        }
    }

    companion object {
        fun cross(a: FloatArray, b: FloatArray) =
            floatArrayOf(a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])

        fun conj(q: FloatArray) = floatArrayOf(-q[0], -q[1], -q[2], q[3])

        fun rotate(q: FloatArray, v: FloatArray): FloatArray {
            val u = floatArrayOf(q[0], q[1], q[2])
            val s = q[3]
            val t = cross(u, v).map { it * 2 }.toFloatArray()
            val c = cross(u, t)
            return floatArrayOf(v[0] + s * t[0] + c[0], v[1] + s * t[1] + c[1], v[2] + s * t[2] + c[2])
        }

        fun integrate(q: FloatArray, w: FloatArray, h: Float) {
            val (x, y, z, s) = q
            val dx = 0.5f * h * (w[0] * s + w[1] * z - w[2] * y)
            val dy = 0.5f * h * (w[1] * s + w[2] * x - w[0] * z)
            val dz = 0.5f * h * (w[2] * s + w[0] * y - w[1] * x)
            val ds = 0.5f * h * (-w[0] * x - w[1] * y - w[2] * z)
            q[0] += dx; q[1] += dy; q[2] += dz; q[3] += ds
            val l = sqrt(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3])
            for (k in 0..3) q[k] /= l
        }

        fun yaw(rad: Float) = floatArrayOf(0f, kotlin.math.sin(rad / 2), 0f, kotlin.math.cos(rad / 2))
    }
}
