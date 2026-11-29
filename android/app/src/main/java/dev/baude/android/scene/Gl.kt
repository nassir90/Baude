package dev.baude.android.scene

import android.graphics.Bitmap
import android.opengl.GLES30.*
import android.opengl.GLUtils
import android.util.Log
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.FloatBuffer
import java.nio.IntBuffer

/** Small helpers over GLES 3.0: programs, buffers, textures and render targets. Everything here runs on the GL
 * thread. */
internal object Gl {
    const val TAG = "BaudeScene"

    fun floats(a: FloatArray): FloatBuffer =
        ByteBuffer.allocateDirect(a.size * 4).order(ByteOrder.nativeOrder()).asFloatBuffer().put(a).also { it.position(0) }

    fun ints(a: IntArray): IntBuffer =
        ByteBuffer.allocateDirect(a.size * 4).order(ByteOrder.nativeOrder()).asIntBuffer().put(a).also { it.position(0) }

    private val one = IntArray(1)

    fun gen(f: (Int, IntArray, Int) -> Unit): Int { f(1, one, 0); return one[0] }

    fun shader(type: Int, src: String): Int {
        val s = glCreateShader(type)
        glShaderSource(s, src)
        glCompileShader(s)
        glGetShaderiv(s, GL_COMPILE_STATUS, one, 0)
        if (one[0] == 0) {
            val log = glGetShaderInfoLog(s)
            glDeleteShader(s)
            val numbered = src.lines().mapIndexed { i, l -> "${i + 1}: $l" }.joinToString("\n")
            Log.e(TAG, "shader failed: $log\n$numbered")
            throw IllegalStateException("shader: $log")
        }
        return s
    }

    fun program(vs: String, fs: String): Program {
        val p = glCreateProgram()
        val v = shader(GL_VERTEX_SHADER, vs)
        val f = shader(GL_FRAGMENT_SHADER, fs)
        glAttachShader(p, v)
        glAttachShader(p, f)
        glLinkProgram(p)
        glGetProgramiv(p, GL_LINK_STATUS, one, 0)
        glDeleteShader(v)
        glDeleteShader(f)
        if (one[0] == 0) {
            val log = glGetProgramInfoLog(p)
            glDeleteProgram(p)
            throw IllegalStateException("link: $log")
        }
        return Program(p)
    }

    fun arrayBuffer(data: FloatArray, usage: Int = GL_STATIC_DRAW): Int {
        val b = gen(::glGenBuffers)
        glBindBuffer(GL_ARRAY_BUFFER, b)
        glBufferData(GL_ARRAY_BUFFER, data.size * 4, floats(data), usage)
        return b
    }

    /** A texture from a bitmap, mipmapped, repeating or clamped. */
    fun texture(bmp: Bitmap, repeat: Boolean, mipmaps: Boolean = true): Int {
        val t = gen(::glGenTextures)
        glBindTexture(GL_TEXTURE_2D, t)
        GLUtils.texImage2D(GL_TEXTURE_2D, 0, bmp, 0)
        if (mipmaps) glGenerateMipmap(GL_TEXTURE_2D)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, if (mipmaps) GL_LINEAR_MIPMAP_LINEAR else GL_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
        val wrap = if (repeat) GL_REPEAT else GL_CLAMP_TO_EDGE
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, wrap)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, wrap)
        if (anisotropy > 1f) glTexParameterf(GL_TEXTURE_2D, 0x84FE, anisotropy.coerceAtMost(8f))
        return t
    }

    var anisotropy = 1f

    fun solidTexture(r: Int, g: Int, b: Int, a: Int = 255): Int {
        val bmp = Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888)
        bmp.setPixel(0, 0, android.graphics.Color.argb(a, r, g, b))
        return texture(bmp, true, false).also { bmp.recycle() }
    }

    /** A colour texture to draw into (filtering linear, clamped). */
    fun targetTexture(w: Int, h: Int, internal: Int, format: Int, type: Int): Int {
        val t = gen(::glGenTextures)
        glBindTexture(GL_TEXTURE_2D, t)
        glTexImage2D(GL_TEXTURE_2D, 0, internal, w, h, 0, format, type, null)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE)
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE)
        return t
    }

    fun framebuffer(color: Int): Int {
        val f = gen(::glGenFramebuffers)
        glBindFramebuffer(GL_FRAMEBUFFER, f)
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, color, 0)
        return f
    }

    fun check(what: String) {
        val e = glGetError()
        if (e != GL_NO_ERROR) Log.w(TAG, "gl error 0x${Integer.toHexString(e)} at $what")
    }
}

/** A linked program, its uniforms' locations looked up once. */
internal class Program(val id: Int) {
    private val locations = HashMap<String, Int>()
    fun loc(name: String): Int = locations.getOrPut(name) { glGetUniformLocation(id, name) }
    fun use() = glUseProgram(id)
    fun f(name: String, v: Float) { val l = loc(name); if (l >= 0) glUniform1f(l, v) }
    fun i(name: String, v: Int) { val l = loc(name); if (l >= 0) glUniform1i(l, v) }
    fun v2(name: String, x: Float, y: Float) { val l = loc(name); if (l >= 0) glUniform2f(l, x, y) }
    fun v3(name: String, v: FloatArray) { val l = loc(name); if (l >= 0) glUniform3f(l, v[0], v[1], v[2]) }
    fun v4(name: String, v: FloatArray) { val l = loc(name); if (l >= 0) glUniform4f(l, v[0], v[1], v[2], v[3]) }
    fun m4(name: String, m: FloatArray) { val l = loc(name); if (l >= 0) glUniformMatrix4fv(l, 1, false, m, 0) }
    fun m3(name: String, m: FloatArray) { val l = loc(name); if (l >= 0) glUniformMatrix3fv(l, 1, false, m, 0) }
    fun v3a(name: String, a: FloatArray, n: Int) { val l = loc(name); if (l >= 0 && n > 0) glUniform3fv(l, n, a, 0) }
    fun v4a(name: String, a: FloatArray, n: Int) { val l = loc(name); if (l >= 0 && n > 0) glUniform4fv(l, n, a, 0) }
    fun tex(name: String, unit: Int, texture: Int, target: Int = GL_TEXTURE_2D) {
        val l = loc(name)
        if (l < 0) return
        glActiveTexture(GL_TEXTURE0 + unit)
        glBindTexture(target, texture)
        glUniform1i(l, unit)
    }
}
