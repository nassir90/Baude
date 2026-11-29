package dev.baude.android.scene

import android.opengl.Matrix
import kotlin.math.sqrt

/** Column-major 4×4 matrices and small vectors, as GL and glTF have them (android.opengl.Matrix does the rest). */
object Mat {
    fun identity() = FloatArray(16).also { Matrix.setIdentityM(it, 0) }

    /** translation × rotation (a quaternion: x, y, z, w) × scale. */
    fun compose(t: FloatArray, q: FloatArray, s: FloatArray): FloatArray {
        val (x, y, z, w) = q
        val xx = x * x; val yy = y * y; val zz = z * z
        val xy = x * y; val xz = x * z; val yz = y * z
        val wx = w * x; val wy = w * y; val wz = w * z
        return floatArrayOf(
            (1 - 2 * (yy + zz)) * s[0], (2 * (xy + wz)) * s[0], (2 * (xz - wy)) * s[0], 0f,
            (2 * (xy - wz)) * s[1], (1 - 2 * (xx + zz)) * s[1], (2 * (yz + wx)) * s[1], 0f,
            (2 * (xz + wy)) * s[2], (2 * (yz - wx)) * s[2], (1 - 2 * (xx + yy)) * s[2], 0f,
            t[0], t[1], t[2], 1f)
    }

    fun mul(a: FloatArray, b: FloatArray): FloatArray = FloatArray(16).also { Matrix.multiplyMM(it, 0, a, 0, b, 0) }

    fun translate(x: Float, y: Float, z: Float) = identity().also { it[12] = x; it[13] = y; it[14] = z }

    fun rotateY(rad: Float) = identity().also { Matrix.rotateM(it, 0, Math.toDegrees(rad.toDouble()).toFloat(), 0f, 1f, 0f) }

    fun scale(s: Float) = identity().also { it[0] = s; it[5] = s; it[10] = s }

    fun transform(m: FloatArray, x: Float, y: Float, z: Float, w: Float = 1f): FloatArray {
        val out = FloatArray(4)
        Matrix.multiplyMV(out, 0, m, 0, floatArrayOf(x, y, z, w), 0)
        return out
    }

    fun invert(m: FloatArray): FloatArray = FloatArray(16).also { Matrix.invertM(it, 0, m, 0) }

    fun lookAt(eye: FloatArray, at: FloatArray, up: FloatArray = floatArrayOf(0f, 1f, 0f)) = FloatArray(16).also {
        Matrix.setLookAtM(it, 0, eye[0], eye[1], eye[2], at[0], at[1], at[2], up[0], up[1], up[2])
    }

    fun perspective(fovYDeg: Float, aspect: Float, near: Float, far: Float) = FloatArray(16).also {
        Matrix.perspectiveM(it, 0, fovYDeg, aspect, near, far)
    }

    fun ortho(l: Float, r: Float, b: Float, t: Float, n: Float, f: Float) = FloatArray(16).also {
        Matrix.orthoM(it, 0, l, r, b, t, n, f)
    }

    /** The upper 3×3 of m's inverse transpose (normals' matrix), as nine floats. */
    fun normalMatrix(m: FloatArray): FloatArray {
        val inv = invert(m)
        return floatArrayOf(inv[0], inv[4], inv[8], inv[1], inv[5], inv[9], inv[2], inv[6], inv[10])
    }

    fun norm(v: FloatArray): FloatArray {
        val l = sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).takeIf { it > 1e-9f } ?: 1f
        return floatArrayOf(v[0] / l, v[1] / l, v[2] / l)
    }
}
