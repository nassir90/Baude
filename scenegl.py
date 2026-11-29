"""scenegl — OpenGL for a theme's scene on the desktop (scenerender), through libepoxy, the GL loader GTK itself
draws with: each GL function looked up by ctypes from epoxy's dispatch table, called in a Gtk.GLArea's context
(desktop GL 3.3 core or later; macOS gives 4.1). Small helpers over it too: programs, buffers, textures and render
targets, and every object a scene made, deleted before its context goes (release). Loaded only while a theme with a
scene is drawn."""
import array
import ctypes as C
import ctypes.util
import os
import sys

# (the constants the scene uses: GL's own numbers)
DEPTH_BUFFER_BIT, COLOR_BUFFER_BIT = 0x0100, 0x4000
TRIANGLES, TRIANGLE_STRIP = 0x0004, 0x0005
NONE, ZERO, ONE = 0, 0, 1
ONE_MINUS_SRC_ALPHA = 0x0303
LEQUAL = 0x0203
BACK = 0x0405
CULL_FACE, BLEND, DEPTH_TEST, POLYGON_OFFSET_FILL = 0x0B44, 0x0BE2, 0x0B71, 0x8037
FRAMEBUFFER_SRGB, MULTISAMPLE = 0x8DB9, 0x809D
UNPACK_ALIGNMENT = 0x0CF5
TEXTURE_2D = 0x0DE1
UNSIGNED_BYTE, UNSIGNED_INT, FLOAT, HALF_FLOAT = 0x1401, 0x1405, 0x1406, 0x140B
RGB, RGBA, BGRA, RGBA8, RGBA16F, SRGB8_ALPHA8 = 0x1907, 0x1908, 0x80E1, 0x8058, 0x881A, 0x8C43
DEPTH_COMPONENT, DEPTH_COMPONENT24 = 0x1902, 0x81A6
NEAREST, LINEAR, LINEAR_MIPMAP_LINEAR = 0x2600, 0x2601, 0x2703
TEXTURE_MAG_FILTER, TEXTURE_MIN_FILTER, TEXTURE_WRAP_S, TEXTURE_WRAP_T = 0x2800, 0x2801, 0x2802, 0x2803
REPEAT, CLAMP_TO_EDGE = 0x2901, 0x812F
TEXTURE_COMPARE_MODE, TEXTURE_COMPARE_FUNC, COMPARE_REF_TO_TEXTURE = 0x884C, 0x884D, 0x884E
TEXTURE_MAX_ANISOTROPY, MAX_TEXTURE_MAX_ANISOTROPY = 0x84FE, 0x84FF
TEXTURE0 = 0x84C0
ARRAY_BUFFER, ELEMENT_ARRAY_BUFFER = 0x8892, 0x8893
STATIC_DRAW, DYNAMIC_DRAW = 0x88E4, 0x88E8
FRAGMENT_SHADER, VERTEX_SHADER = 0x8B30, 0x8B31
COMPILE_STATUS, LINK_STATUS = 0x8B81, 0x8B82
FRAMEBUFFER, READ_FRAMEBUFFER, DRAW_FRAMEBUFFER = 0x8D40, 0x8CA8, 0x8CA9
FRAMEBUFFER_BINDING = 0x8CA6
RENDERBUFFER = 0x8D41
COLOR_ATTACHMENT0, DEPTH_ATTACHMENT = 0x8CE0, 0x8D00
FRAMEBUFFER_COMPLETE = 0x8CD5
MAX_SAMPLES = 0x8D57
VIEWPORT = 0x0BA2
RENDERER, VERSION, EXTENSIONS, NUM_EXTENSIONS = 0x1F01, 0x1F02, 0x1F03, 0x821D
NO_ERROR = 0

_u, _i, _f, _p, _sz = C.c_uint, C.c_int, C.c_float, C.c_void_p, C.c_ssize_t
_pu, _pi, _pf = C.POINTER(C.c_uint), C.POINTER(C.c_int), C.POINTER(C.c_float)
_b = C.c_ubyte
# name: (result, arguments)
SIGNATURES = {
    "GenBuffers": (None, _i, _pu), "BindBuffer": (None, _u, _u), "BufferData": (None, _u, _sz, _p, _u),
    "BufferSubData": (None, _u, _sz, _sz, _p), "DeleteBuffers": (None, _i, _pu),
    "GenTextures": (None, _i, _pu), "BindTexture": (None, _u, _u), "DeleteTextures": (None, _i, _pu),
    "TexImage2D": (None, _u, _i, _i, _i, _i, _i, _u, _u, _p), "TexParameteri": (None, _u, _u, _i),
    "TexParameterf": (None, _u, _u, _f), "GenerateMipmap": (None, _u), "ActiveTexture": (None, _u),
    "PixelStorei": (None, _u, _i),
    "GenVertexArrays": (None, _i, _pu), "BindVertexArray": (None, _u), "DeleteVertexArrays": (None, _i, _pu),
    "EnableVertexAttribArray": (None, _u), "DisableVertexAttribArray": (None, _u),
    "VertexAttribPointer": (None, _u, _i, _u, _b, _i, _p), "VertexAttribDivisor": (None, _u, _u),
    "VertexAttrib4f": (None, _u, _f, _f, _f, _f),
    "GenFramebuffers": (None, _i, _pu), "BindFramebuffer": (None, _u, _u), "DeleteFramebuffers": (None, _i, _pu),
    "FramebufferTexture2D": (None, _u, _u, _u, _u, _i), "FramebufferRenderbuffer": (None, _u, _u, _u, _u),
    "CheckFramebufferStatus": (_u, _u), "BlitFramebuffer": (None, _i, _i, _i, _i, _i, _i, _i, _i, _u, _u),
    "DrawBuffers": (None, _i, _pu), "ReadBuffer": (None, _u),
    "GenRenderbuffers": (None, _i, _pu), "BindRenderbuffer": (None, _u, _u), "DeleteRenderbuffers": (None, _i, _pu),
    "RenderbufferStorage": (None, _u, _u, _i, _i), "RenderbufferStorageMultisample": (None, _u, _i, _u, _i, _i),
    "CreateShader": (_u, _u), "ShaderSource": (None, _u, _i, C.POINTER(C.c_char_p), _pi), "CompileShader": (None, _u),
    "GetShaderiv": (None, _u, _u, _pi), "GetShaderInfoLog": (None, _u, _i, _pi, C.c_char_p), "DeleteShader": (None, _u),
    "CreateProgram": (_u,), "AttachShader": (None, _u, _u), "LinkProgram": (None, _u), "GetProgramiv": (None, _u, _u, _pi),
    "GetProgramInfoLog": (None, _u, _i, _pi, C.c_char_p), "DeleteProgram": (None, _u), "UseProgram": (None, _u),
    "GetUniformLocation": (_i, _u, C.c_char_p),
    "Uniform1f": (None, _i, _f), "Uniform1i": (None, _i, _i), "Uniform2f": (None, _i, _f, _f),
    "Uniform3f": (None, _i, _f, _f, _f), "Uniform4f": (None, _i, _f, _f, _f, _f),
    "Uniform1fv": (None, _i, _i, _pf), "Uniform3fv": (None, _i, _i, _pf), "Uniform4fv": (None, _i, _i, _pf), "UniformMatrix4fv": (None, _i, _i, _b, _pf),
    "Viewport": (None, _i, _i, _i, _i), "ClearColor": (None, _f, _f, _f, _f), "Clear": (None, _u),
    "Enable": (None, _u), "Disable": (None, _u), "BlendFunc": (None, _u, _u), "DepthMask": (None, _b),
    "DepthFunc": (None, _u), "CullFace": (None, _u), "PolygonOffset": (None, _f, _f),
    "DrawArrays": (None, _u, _i, _i), "DrawElements": (None, _u, _i, _u, _p),
    "DrawArraysInstanced": (None, _u, _i, _i, _i), "DrawElementsInstanced": (None, _u, _i, _u, _p, _i),
    "GetIntegerv": (None, _u, _pi), "GetFloatv": (None, _u, _pf), "GetString": (C.c_char_p, _u),
    "GetStringi": (C.c_char_p, _u, _u), "GetError": (_u,), "Finish": (None,), "Flush": (None,),
    "ReadPixels": (None, _i, _i, _i, _i, _u, _u, _p),
}


def _epoxy():
    names = (["/opt/homebrew/lib/libepoxy.0.dylib", "/usr/local/lib/libepoxy.0.dylib", "libepoxy.0.dylib"]
             if sys.platform == "darwin" else ["libepoxy.so.0", ctypes.util.find_library("epoxy") or "libepoxy.so"])
    for name in names:
        if name.startswith("/") and not os.path.exists(name):
            continue
        try:
            return C.CDLL(name)
        except OSError:
            continue
    raise OSError("libepoxy (GTK's GL loader) isn't here")


class GL:
    """GL's functions, by their names less the gl (gl.Clear(...)): each epoxy's dispatch pointer, read again by
    resolve() once the context's made them point at the driver's own (their first call does)."""

    def __init__(self):
        self.lib = _epoxy()
        self._ptrs, self._protos, self._seen = {}, {}, {}
        for name, (ret, *args) in SIGNATURES.items():
            self._ptrs[name] = C.c_void_p.in_dll(self.lib, "epoxy_gl" + name)
            self._protos[name] = C.CFUNCTYPE(ret, *args)
        self.resolve()

    def resolve(self):
        for name, ptr in self._ptrs.items():
            if self._seen.get(name) != ptr.value and ptr.value:
                self._seen[name] = ptr.value
                setattr(self, name, self._protos[name](ptr.value))


def floats(values):
    """values as GL's float array (a ctypes one, its own memory)."""
    return (C.c_float * len(values))(*values)


def pointer(data):
    """A pointer to an array.array's or bytes' memory, for as long as data is kept."""
    if isinstance(data, array.array):
        addr, _n = data.buffer_info()
        return C.c_void_p(addr)
    if isinstance(data, (bytes, bytearray)):
        return C.cast(C.c_char_p(bytes(data)), C.c_void_p)
    return data


class Objects:
    """What a context's scene made, as (kind, name): all of it deleted by release() before the context goes."""

    def __init__(self, gl):
        self.gl, self.made = gl, []
        self._one = C.c_uint(0)

    def gen(self, kind):
        getattr(self.gl, "Gen" + kind)(1, C.byref(self._one))
        self.made.append((kind, self._one.value))
        return self._one.value

    def forget(self, kind, name):
        """name deleted now (a texture a present's tag no longer needs)."""
        if name:
            one = C.c_uint(name)
            getattr(self.gl, "Delete" + kind)(1, C.byref(one))
            try:
                self.made.remove((kind, name))
            except ValueError:
                pass

    def release(self):
        gl = self.gl
        for kind, name in self.made:
            if kind == "Program":
                gl.DeleteProgram(name)
            else:
                one = C.c_uint(name)
                getattr(gl, "Delete" + kind)(1, C.byref(one))
        n = len(self.made)
        self.made = []
        return n


class Program:
    """A linked program, its uniforms' locations looked up once."""

    def __init__(self, gl, pid):
        self.gl, self.id, self.locs = gl, pid, {}

    def loc(self, name):
        loc = self.locs.get(name)
        if loc is None:
            loc = self.locs[name] = self.gl.GetUniformLocation(self.id, name.encode())
        return loc

    def use(self):
        self.gl.UseProgram(self.id)

    def f(self, name, v):
        if (loc := self.loc(name)) >= 0:
            self.gl.Uniform1f(loc, v)

    def i(self, name, v):
        if (loc := self.loc(name)) >= 0:
            self.gl.Uniform1i(loc, v)

    def v2(self, name, x, y):
        if (loc := self.loc(name)) >= 0:
            self.gl.Uniform2f(loc, x, y)

    def v3(self, name, v):
        if (loc := self.loc(name)) >= 0:
            self.gl.Uniform3f(loc, v[0], v[1], v[2])

    def v4(self, name, v):
        if (loc := self.loc(name)) >= 0:
            self.gl.Uniform4f(loc, v[0], v[1], v[2], v[3])

    def m4(self, name, m):
        if (loc := self.loc(name)) >= 0:
            self.gl.UniformMatrix4fv(loc, 1, 0, m if isinstance(m, C.Array) else floats(m))

    def v4a(self, name, values, n):
        if (loc := self.loc(name)) >= 0 and n > 0:
            self.gl.Uniform4fv(loc, n, values)

    def tex(self, name, unit, texture):
        if (loc := self.loc(name)) < 0:
            return
        self.gl.ActiveTexture(TEXTURE0 + unit)
        self.gl.BindTexture(TEXTURE_2D, texture)
        self.gl.Uniform1i(loc, unit)


def compile_program(gl, objects, vs, fs):
    """vs and fs (GLSL source) compiled and linked: a Program, or RuntimeError saying what the driver said."""
    def shader(kind, src):
        s = gl.CreateShader(kind)
        text = C.c_char_p(src.encode())
        gl.ShaderSource(s, 1, C.byref(text), None)
        gl.CompileShader(s)
        ok = C.c_int(0)
        gl.GetShaderiv(s, COMPILE_STATUS, C.byref(ok))
        if not ok.value:
            log = C.create_string_buffer(8192)
            gl.GetShaderInfoLog(s, 8192, None, log)
            gl.DeleteShader(s)
            numbered = "\n".join(f"{i + 1}: {line}" for i, line in enumerate(src.splitlines()))
            print(f"baude: a scene's shader didn't compile: {log.value.decode(errors='replace')}\n{numbered}",
                  file=sys.stderr)
            raise RuntimeError("shader: " + log.value.decode(errors="replace").strip())
        return s
    p = gl.CreateProgram()
    objects.made.append(("Program", p))
    v, f = shader(VERTEX_SHADER, vs), shader(FRAGMENT_SHADER, fs)
    gl.AttachShader(p, v)
    gl.AttachShader(p, f)
    gl.LinkProgram(p)
    gl.DeleteShader(v)
    gl.DeleteShader(f)
    ok = C.c_int(0)
    gl.GetProgramiv(p, LINK_STATUS, C.byref(ok))
    if not ok.value:
        log = C.create_string_buffer(8192)
        gl.GetProgramInfoLog(p, 8192, None, log)
        raise RuntimeError("link: " + log.value.decode(errors="replace").strip())
    return Program(gl, p)


def array_buffer(gl, objects, data, usage=STATIC_DRAW):
    """data (an array.array of floats) as a buffer of GL's."""
    b = objects.gen("Buffers")
    gl.BindBuffer(ARRAY_BUFFER, b)
    gl.BufferData(ARRAY_BUFFER, len(data) * data.itemsize, pointer(data), usage)
    return b


def texture(gl, objects, rgba, w, h, repeat=True, srgb=True, mipmaps=True, anisotropy=1.0, fmt=None):
    """Pixels (RGBA, straight alpha, top row first; fmt says if they're RGB or BGRA) as a texture: sRGB (colours) or
    linear (normals, roughness)."""
    t = objects.gen("Textures")
    gl.BindTexture(TEXTURE_2D, t)
    gl.PixelStorei(UNPACK_ALIGNMENT, 1)
    gl.TexImage2D(TEXTURE_2D, 0, SRGB8_ALPHA8 if srgb else RGBA8, w, h, 0, fmt or RGBA, UNSIGNED_BYTE, pointer(rgba))
    if mipmaps:
        gl.GenerateMipmap(TEXTURE_2D)
    gl.TexParameteri(TEXTURE_2D, TEXTURE_MIN_FILTER, LINEAR_MIPMAP_LINEAR if mipmaps else LINEAR)
    gl.TexParameteri(TEXTURE_2D, TEXTURE_MAG_FILTER, LINEAR)
    wrap = REPEAT if repeat else CLAMP_TO_EDGE
    gl.TexParameteri(TEXTURE_2D, TEXTURE_WRAP_S, wrap)
    gl.TexParameteri(TEXTURE_2D, TEXTURE_WRAP_T, wrap)
    if anisotropy > 1.0:
        gl.TexParameterf(TEXTURE_2D, TEXTURE_MAX_ANISOTROPY, min(anisotropy, 8.0))
    return t


def target_texture(gl, objects, w, h, internal, fmt, kind):
    """A colour texture to draw into (filtering linear, clamped)."""
    t = objects.gen("Textures")
    gl.BindTexture(TEXTURE_2D, t)
    gl.TexImage2D(TEXTURE_2D, 0, internal, w, h, 0, fmt, kind, None)
    for k, v in ((TEXTURE_MIN_FILTER, LINEAR), (TEXTURE_MAG_FILTER, LINEAR), (TEXTURE_WRAP_S, CLAMP_TO_EDGE),
                 (TEXTURE_WRAP_T, CLAMP_TO_EDGE)):
        gl.TexParameteri(TEXTURE_2D, k, v)
    return t


def framebuffer(gl, objects, colour):
    f = objects.gen("Framebuffers")
    gl.BindFramebuffer(FRAMEBUFFER, f)
    gl.FramebufferTexture2D(FRAMEBUFFER, COLOR_ATTACHMENT0, TEXTURE_2D, colour, 0)
    return f


def integer(gl, what):
    v = C.c_int(0)
    gl.GetIntegerv(what, C.byref(v))
    return v.value


def extensions(gl):
    return {(gl.GetStringi(EXTENSIONS, i) or b"").decode() for i in range(integer(gl, NUM_EXTENSIONS))}
