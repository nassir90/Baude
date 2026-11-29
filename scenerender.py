"""scenerender — a theme package's scene drawn with desktop OpenGL in a Gtk.GLArea (themescene), as the phone's
SceneRenderer.kt draws it, so one package serves both apps: scene.json's glTF models placed and animated, lit by the
sun (soft shadows), a hemisphere, the sky's light and point lights (colour cycles); HDR, multisampled, bloom over
what's brighter than white, ACES-filmic tone mapping. Its slots bound to the app's things (presents for chats, their
names on their tags), tapped and pulled about on a string. Everything here runs in the GLArea's context, on GTK's
thread: realize, resize, frame and release are called with it current."""
import array
import ctypes as C
import math
import sys
import time
import zlib

import scenegl as G
import sceneshaders as S
from scenemath import (about, compose, cross, identity, invert, look_at, mul, norm, ortho, perspective, rotate,
                       rotate_y, scale, transform, translate, yaw)
from sceneglb import DEFAULT_MATERIAL, Glb
from scenephysics import Body, Hover, Physics, Pull
from themepackage import decode_image


SOFTWARE = ("llvmpipe", "softpipe", "swiftshader", "software rasterizer", "software renderer")  # (GL_RENDERER's
# words for GL drawn by the CPU)


def colour(hex_):
    """#rrggbb as linear RGB."""
    try:
        h = hex_.lstrip("#")
        return [(int(h[i:i + 2], 16) / 255) ** 2.2 for i in (0, 2, 4)]
    except (ValueError, AttributeError):
        return [1.0, 1.0, 1.0]


def linear(o, key, fallback):
    v = o.get(key)
    if isinstance(v, str):
        return colour(v)
    if isinstance(v, list) and len(v) >= 3:
        return [float(x) for x in v[:3]]
    return fallback


def argb(hex_, fallback):
    """#rrggbb or #aarrggbb (the phone's) as (r, g, b, a), 0 to 1."""
    try:
        v = hex_.lstrip("#")
        if len(v) == 8:
            return tuple(int(v[i:i + 2], 16) / 255 for i in (2, 4, 6, 0))
        return tuple(int(v[i:i + 2], 16) / 255 for i in (0, 2, 4)) + (1.0,)
    except (AttributeError, ValueError):
        return fallback


def _cairo_picture(texture):
    """A Gdk.Texture as a cairo surface (premultiplied BGRA, as cairo's ARGB32 is here), or None."""
    try:
        import cairo
        import gi
        gi.require_version("Gdk", "4.0")
        from gi.repository import Gdk
        down = Gdk.TextureDownloader.new(texture)
        down.set_format(Gdk.MemoryFormat.B8G8R8A8_PREMULTIPLIED)
        data, stride = down.download_bytes()
        buf = bytearray(data.get_data())
        return cairo.ImageSurface.create_for_data(buf, cairo.FORMAT_ARGB32, texture.get_width(),
                                                  texture.get_height(), stride)
    except Exception:  # noqa: BLE001 (no picture: its words alone)
        return None


def key_hash(key):
    """A chat's key as a number that's the same every run (a present's look is picked by it)."""
    return zlib.crc32(key.encode())


class Prim:
    __slots__ = ("vao", "count", "indexed", "bounds", "triangles", "has")

    def __init__(self, vao, count, indexed, bounds, has):
        self.vao, self.count, self.indexed, self.bounds, self.has = vao, count, indexed, bounds, has
        self.triangles = count // 3


class Surf:
    __slots__ = ("m", "base", "mr", "normal", "emissive", "hook")

    def __init__(self, m, base, mr, normal, emissive, hook):
        self.m, self.base, self.mr, self.normal, self.emissive, self.hook = m, base, mr, normal, emissive, hook


class Draw:
    __slots__ = ("prim", "mat", "model", "inst_vbo", "inst_count", "node", "tex")

    def __init__(self, prim, mat, model, inst_vbo, inst_count, node):
        self.prim, self.mat, self.model, self.inst_vbo, self.inst_count, self.node = \
            prim, mat, model, inst_vbo, inst_count, node
        self.tex = 0


class Anim:
    def __init__(self, kind, o, draws, pivot):
        self.kind, self.o, self.draws, self.pivot = kind, o, draws, pivot
        self.base = [list(d.model) for d in draws]


class Slot:
    def __init__(self, key):
        self.key, self.draws, self.local, self.body, self.label = key, [], [], None, None
        self.item = None  # (what its tag shows: (label, its picture's identity))
        self.model = identity()


class Scene:
    """A package's scene in a GL context. on_tap(key) is told the key of a present tapped."""

    def __init__(self, pkg, on_tap=None):
        self.pkg, self.scene, self.on_tap = pkg, pkg.scene or {}, on_tap
        self.gl = self.objects = None
        self.ready, self.error = False, None
        self.time, self.still, self.time_scale = 0.0, False, 1.0
        self.software = False  # (its GL drawn by the CPU, not a GPU: realize says)
        self.settle = False  # (a frame drawn while it's paused: the camera at its shot, the presents at rest, at once)
        self.width = self.height = 1  # (the widget's, in its own px: touches and the stage are in them)
        self.dw = self.dh = 1  # (its framebuffer's, in device px)
        self.rw = self.rh = 1  # (the scene's own: the framebuffer's times renderScale)
        self.render_scale = min(1.0, max(0.3, float(self.scene.get("renderScale", 0.75))))
        self.stage = None  # ((x, y, w, h) in the widget's px: where the shot's framed; None, the whole of it)
        self.frost = []  # ([(x, y, w, h, radius)] in the widget's px: the glass panes over it, the scene blurred there)
        self.shot = "home"
        self.draws, self.anims, self.lights, self.slots, self.templates = [], [], [], [], {}
        self.programs, self.hooks, self.stamped = {}, {}, {}
        self.string_calm, self.string_taut = [0.95, 0.82, 0.45], [0.75, 0.12, 0.1]
        self.grab = False  # (a copy of the opaque scene each frame, for hooks that refract it: sceneColor)
        self.grab_fbo = self.grab_tex = 0
        self.items, self.slot_spec, self.physics = None, None, None
        self.cam_pos, self.cam_at, self.goal_pos, self.goal_at = [0.0, 2.9, 8.6], [0.0, 3.1, 0.0], None, None
        self.cam_fov = 40.0
        self.view = self.proj = self.view_proj = self.light_vp = identity()
        self.cam_right, self.cam_up, self.sun_dir = [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]
        self.held, self.down_at, self.moved = None, (0.0, 0.0), False
        self.plane_point, self.plane_normal = [0.0] * 3, [0.0, 0.0, 1.0]
        self.frame_no, self.drawn_frames, self.light_count = 0, 0, 0
        self.point_pos = (C.c_float * (S.MAX_LIGHTS * 4))()
        self.point_col = (C.c_float * (S.MAX_LIGHTS * 4))()
        self.draw_count = self.tri_count = 0
        self.ms_fbo = self.scene_fbo = 0
        self.bloom = []  # ([(texture, fbo, w, h)] from half the scene's size down)
        self.samples, self.hdr = 0, True
        self.frame_ms = []  # (each frame's time drawing, the last few hundred: stats)
        self.last = None
        self.hits = []  # (each present's box on the screen as last drawn: (left, top, right, bottom, slot))

    # ---- in the context

    def realize(self, gl=None):
        """Everything loaded and uploaded (its context current): False if it couldn't be (self.error says why)."""
        try:
            self.gl = gl or G.GL()
            self.objects = G.Objects(self.gl)
            renderer = (self.gl.GetString(G.RENDERER) or b"").decode(errors="replace").lower()
            # (GL drawn by the CPU: no multisampling, half the size, and a still frame: themescene)
            self.software = any(w in renderer for w in SOFTWARE)
            if self.software:
                self.render_scale = min(self.render_scale, 0.5)
            ext = G.extensions(self.gl)
            self.anisotropy = 1.0
            if "GL_EXT_texture_filter_anisotropic" in ext or "GL_ARB_texture_filter_anisotropic" in ext:
                v = C.c_float(1.0)
                self.gl.GetFloatv(G.MAX_TEXTURE_MAX_ANISOTROPY, C.byref(v))
                self.anisotropy = v.value
            self.white = self._solid(255, 255, 255)
            self.black = self._solid(0, 0, 0)
            self.flat_normal = self._solid(128, 128, 255)
            self.quad = self._quad()
            prog = lambda vs, fs: G.compile_program(self.gl, self.objects, S.desktop(vs), S.desktop(fs))  # noqa: E731
            self.bright, self.down = prog(S.QUAD_VS, S.BRIGHT_FS), prog(S.QUAD_VS, S.DOWN_FS)
            self.up, self.composite = prog(S.QUAD_VS, S.UP_FS), prog(S.QUAD_VS, S.COMPOSITE_FS)
            self.string_program = prog(S.STRING_VS, S.STRING_FS)
            gl = self.gl
            self.string_vao = self.objects.gen("VertexArrays")
            gl.BindVertexArray(self.string_vao)
            self.string_vbo = self.objects.gen("Buffers")
            gl.BindBuffer(G.ARRAY_BUFFER, self.string_vbo)
            gl.BufferData(G.ARRAY_BUFFER, S.STRING_SEGMENTS * 2 * 4 * 4, None, G.DYNAMIC_DRAW)
            gl.EnableVertexAttribArray(0)
            gl.VertexAttribPointer(0, 4, G.FLOAT, 0, 0, None)
            gl.BindVertexArray(0)
            self._load()
            self._shadow_map()
            self.gl.resolve()
            self.ready = True
        except Exception as e:  # noqa: BLE001 (a package that can't be drawn: said, and its colours drawn alone)
            import traceback
            traceback.print_exc()
            self.error = str(e) or type(e).__name__
            self.ready = False
        return self.ready

    def resize(self, width, height, dw, dh):
        self.width, self.height = max(1, width), max(1, height)
        if (dw, dh) == (self.dw, self.dh) and self.scene_fbo:
            return
        self.dw, self.dh = max(1, dw), max(1, dh)
        self.rw, self.rh = max(1, int(self.dw * self.render_scale)), max(1, int(self.dh * self.render_scale))
        if self.ready:
            self._targets()

    def release(self):
        """Every GL object it made, deleted (its context current)."""
        n = self.objects.release() if self.objects else 0
        self.ready = False
        return n

    # ---- loading

    def _solid(self, r, g, b):
        return G.texture(self.gl, self.objects, bytes((r, g, b, 255)), 1, 1, True, False, False)

    def _quad(self):
        vao = self.objects.gen("VertexArrays")
        self.gl.BindVertexArray(vao)
        G.array_buffer(self.gl, self.objects, array.array("f", [-1, -1, 3, -1, -1, 3]))
        self.gl.EnableVertexAttribArray(0)
        self.gl.VertexAttribPointer(0, 2, G.FLOAT, 0, 0, None)
        self.gl.BindVertexArray(0)
        return vao

    def _load(self):
        sc, pkg = self.scene, self.pkg
        for k, path in (sc.get("shaders") or {}).items():
            text = pkg.text(path)
            if text is None:
                raise ValueError(f"no {path}")
            self.hooks[k] = text
        self.label_font = pkg.font("label")
        self.grab = any("sceneColor" in h for h in self.hooks.values())
        models = {}
        for k, path in (sc.get("models") or {}).items():
            data = pkg.bytes(path)
            if data is None:
                raise ValueError(f"no {path}")
            glb = Glb(data)
            cache = {}
            mats = [self._material(glb, m, cache) for m in glb.materials]
            prims = [[self._upload(p) for p in prims] for _name, prims in glb.meshes]
            models[k] = (glb, mats, prims)
        default = Surf(DEFAULT_MATERIAL, self.white, self.white, self.flat_normal, self.white, None)

        def place(model, at, only, hook):
            if model not in models:
                raise ValueError(f"no model {model}")
            glb, mats, prims = models[model]
            out = []

            def walk(i, parent, inside):
                n = glb.nodes[i]
                m = mul(parent, n.matrix)
                take = inside or only is None or n.name == only
                if take and n.mesh is not None and n.mesh < len(prims):
                    for pi, prim in enumerate(prims[n.mesh]):
                        src = glb.meshes[n.mesh][1][pi]
                        mat0 = mats[src.material] if 0 <= src.material < len(mats) else default
                        mat = mat0 if hook is None or mat0.hook is not None else \
                            Surf(mat0.m, mat0.base, mat0.mr, mat0.normal, mat0.emissive, hook)
                        inst = n.instances
                        vbo = self._instances(inst) if inst is not None and inst.count > 0 else 0
                        out.append(Draw(prim, mat, m, vbo, inst.count if inst else 0, n.name))
                for c in n.children:
                    walk(c, m, take and only is not None)
            root = glb.node_named(only) if only else None
            if root is not None:
                walk(root, mul(at, invert(glb.nodes[root].matrix)), True)
            else:
                for r in glb.roots:
                    walk(r, at, False)
            return out

        for p in sc.get("place") or []:
            made = place(p["model"], self._place_matrix(p), p.get("node") or None, p.get("hook") or None)
            self.draws += made
            for a in p.get("animate") or []:
                node = a.get("node") or None
                ds = [d for d in made if node is None or d.node == node]
                pivot = a.get("pivot")
                if pivot is None and ds:
                    b = ds[0].prim.bounds
                    pivot = transform(ds[0].model, (b[0] + b[3]) / 2, (b[1] + b[4]) / 2, (b[2] + b[5]) / 2)[:3]
                self.anims.append(Anim(a.get("type"), a, ds, pivot or [0.0, 0.0, 0.0]))
        for li in sc.get("pointLights") or []:
            self.lights.append((li["position"], colour(li.get("color", "#ffffff")), float(li.get("intensity", 1.0)),
                                float(li.get("distance", 5.0)), li.get("cycle")))
        if (ph := sc.get("physics")) is not None:
            self.physics = Physics(float(ph.get("ground", 0.0)), ph.get("pillar"), ph.get("bounds"))
            self.physics.gravity = float(ph.get("gravity", 9.8))
            self.physics.round = ph.get("shape") == "ball"
            if isinstance(hv := ph.get("hover"), dict):
                self.physics.hover = Hover(float(hv.get("spring", 2.0)), float(hv.get("damping", 1.6)),
                                           float(hv.get("wander", 0.25)), float(hv.get("upright", 1.5)))
        for s in sc.get("slots") or []:
            names = set(s.get("variants") or [])
            for kind in (s.get("kinds") or {}).values():  # (each kind of thing's own: a Bot's, an ask's)
                names.update(kind or [])
            for name in names:
                self.templates[name] = place(s["model"], identity(), name, None)
            st = (s.get("drag") or {}).get("string")
            if st and self.physics is not None:
                self.physics.stretch = float(st.get("stretch", 1.4))
                self.physics.force = float(st.get("force", 42))
                self.physics.damping = float(st.get("damping", 3.2))
                self.physics.snap = float(st.get("snap", 2.4))
            if st:
                self.string_calm = colour(st.get("color", "#f9e8b4"))
                self.string_taut = colour(st.get("tautColor", "#e05a55"))
            self.slot_spec = s
        self.shadow_size = int((sc.get("shadow") or {}).get("size", 1024))
        self.look = self._read_look()
        self._camera(0.0, jump=True)
        if self.items is not None:
            self._apply_items(self.items)

    def _place_matrix(self, p):
        pos = p.get("position") or [0, 0, 0]
        rot = p.get("rotation") or yaw(float(p.get("rotationY", 0.0)))
        s = p.get("scale", 1.0)
        s = s if isinstance(s, list) else [float(s)] * 3
        m = compose(pos, rot, s)
        off = p.get("offset")
        return mul(m, translate(*off)) if off else m

    def _material(self, glb, m, cache):
        def tex(ref, srgb, fallback):
            if ref is None:
                return fallback
            key = (ref.image, srgb, ref.repeat)
            if key not in cache:
                data = glb.image_bytes(ref.image)
                if data is None and glb.image_uri(ref.image):
                    data = self.pkg.bytes(glb.image_uri(ref.image))
                img = decode_image(data) if data else None
                if img is None:
                    cache[key] = fallback
                else:
                    raw, w, h, n = img
                    cache[key] = G.texture(self.gl, self.objects, raw, w, h, ref.repeat, srgb, True, self.anisotropy,
                                           G.RGBA if n == 4 else G.RGB)
            return cache[key]
        return Surf(m, tex(m.base_color_tex, True, self.white), tex(m.metal_rough_tex, False, self.white),
                    tex(m.normal_tex, False, self.flat_normal), tex(m.emissive_tex, True, self.white), m.hook)

    def _upload(self, p):
        gl = self.gl
        vao = self.objects.gen("VertexArrays")
        gl.BindVertexArray(vao)

        def attr(loc, data, n):
            if data is None or not len(data):
                gl.DisableVertexAttribArray(loc)
                return False
            G.array_buffer(gl, self.objects, data)
            gl.EnableVertexAttribArray(loc)
            gl.VertexAttribPointer(loc, n, G.FLOAT, 0, 0, None)
            return True
        attr(0, p.positions, 3)
        has = (attr(1, p.normals, 3), attr(2, p.uvs, 2), attr(3, p.colors, 4), attr(4, p.custom, 4))
        if p.indices is not None:
            b = self.objects.gen("Buffers")
            gl.BindBuffer(G.ELEMENT_ARRAY_BUFFER, b)
            gl.BufferData(G.ELEMENT_ARRAY_BUFFER, len(p.indices) * 4, G.pointer(p.indices), G.STATIC_DRAW)
        gl.BindVertexArray(0)
        count = len(p.indices) if p.indices is not None else p.vertex_count
        return Prim(vao, count, p.indices is not None, p.bounds, has)

    def _instances(self, inst):
        data = array.array("f")
        for i in range(inst.count):
            t = inst.translation[i * 3:i * 3 + 3] if inst.translation is not None else (0, 0, 0)
            r = inst.rotation[i * 4:i * 4 + 4] if inst.rotation is not None else (0, 0, 0, 1)
            s = inst.scale[i * 3:i * 3 + 3] if inst.scale is not None else (1, 1, 1)
            data.extend(compose(t, r, s))
            data.extend(inst.custom[i * 4:i * 4 + 4] if inst.custom is not None else (0, 0, 0, 0))
        return G.array_buffer(self.gl, self.objects, data)

    def _program(self, hook, shadow):
        key = (hook or "", shadow)
        p = self.programs.get(key)
        if p is None:
            src = None
            if hook is not None:
                if hook not in self.hooks:
                    raise ValueError(f"no shader {hook}")
                src = self.hooks[hook]
            vs = S.desktop(S.vertex(src, shadow))
            fs = S.desktop(S.shadow_fragment(src) if shadow else S.surface_fragment(src))
            p = self.programs[key] = G.compile_program(self.gl, self.objects, vs, fs)
        return p

    def _read_look(self):
        sc = self.scene
        sun = sc.get("sun") or {}
        sc_, si = colour(sun.get("color", "#c4d4ff")), float(sun.get("intensity", 1.5))
        hemi = sc.get("hemisphere") or {}
        hi = float(hemi.get("intensity", 0.55))
        sky, ground = colour(hemi.get("sky", "#3a4f8f")), colour(hemi.get("ground", "#c8d4f0"))
        env, fog, bloom = sc.get("environment") or {}, sc.get("fog") or {}, sc.get("bloom") or {}
        return {"sun": [c * si for c in sc_], "sky": [c * hi for c in sky], "ground": [c * hi for c in ground],
                "zenith": linear(env, "zenith", [0.01, 0.02, 0.07]),
                "horizon": linear(env, "horizon", [0.05, 0.08, 0.17]),
                "env_ground": linear(env, "ground", [0.42, 0.45, 0.52]), "env": float(env.get("intensity", 0.8)),
                "fog_colour": linear(fog, "color", [0.01, 0.03, 0.12]), "fog_density": float(fog.get("density", 0.0)),
                "fog": "fog" in sc, "bloom": float(bloom.get("strength", 0.85)),
                "radius": float(bloom.get("radius", 0.5)),
                "threshold": float(bloom.get("threshold", 1.0)), "exposure": float(sc.get("exposure", 1.0)),
                "background": linear(sc, "background", [0.002, 0.004, 0.02])}

    # ---- targets

    def _shadow_map(self):
        gl, n = self.gl, self.shadow_size
        self.shadow_tex = t = self.objects.gen("Textures")
        gl.BindTexture(G.TEXTURE_2D, t)
        gl.TexImage2D(G.TEXTURE_2D, 0, G.DEPTH_COMPONENT24, n, n, 0, G.DEPTH_COMPONENT, G.UNSIGNED_INT, None)
        for k, v in ((G.TEXTURE_MIN_FILTER, G.LINEAR), (G.TEXTURE_MAG_FILTER, G.LINEAR),
                     (G.TEXTURE_WRAP_S, G.CLAMP_TO_EDGE), (G.TEXTURE_WRAP_T, G.CLAMP_TO_EDGE),
                     (G.TEXTURE_COMPARE_MODE, G.COMPARE_REF_TO_TEXTURE), (G.TEXTURE_COMPARE_FUNC, G.LEQUAL)):
            gl.TexParameteri(G.TEXTURE_2D, k, v)
        self.shadow_fbo = self.objects.gen("Framebuffers")
        gl.BindFramebuffer(G.FRAMEBUFFER, self.shadow_fbo)
        gl.FramebufferTexture2D(G.FRAMEBUFFER, G.DEPTH_ATTACHMENT, G.TEXTURE_2D, t, 0)
        none = C.c_uint(G.NONE)
        gl.DrawBuffers(1, C.byref(none))
        gl.ReadBuffer(G.NONE)

    def _targets(self):
        gl, o = self.gl, self.objects
        for kind, name in getattr(self, "_sized", []):
            o.forget(kind, name)
        sized = self._sized = []

        def gen(kind):
            n = o.gen(kind)
            sized.append((kind, n))
            return n
        rw, rh = self.rw, self.rh
        self.scene_tex = G.target_texture(gl, o, rw, rh, G.RGBA16F, G.RGBA, G.HALF_FLOAT)
        sized.append(("Textures", self.scene_tex))
        self.scene_fbo = G.framebuffer(gl, o, self.scene_tex)
        sized.append(("Framebuffers", self.scene_fbo))
        depth = gen("Renderbuffers")
        gl.BindRenderbuffer(G.RENDERBUFFER, depth)
        gl.RenderbufferStorage(G.RENDERBUFFER, G.DEPTH_COMPONENT24, rw, rh)
        gl.FramebufferRenderbuffer(G.FRAMEBUFFER, G.DEPTH_ATTACHMENT, G.RENDERBUFFER, depth)
        self.samples = 0 if self.software else min(int(self.scene.get("samples", 4)), G.integer(gl, G.MAX_SAMPLES))
        self.ms_fbo = 0
        if self.samples > 1:
            self.ms_fbo = gen("Framebuffers")
            gl.BindFramebuffer(G.FRAMEBUFFER, self.ms_fbo)
            for attach, fmt in ((G.COLOR_ATTACHMENT0, G.RGBA16F), (G.DEPTH_ATTACHMENT, G.DEPTH_COMPONENT24)):
                rb = gen("Renderbuffers")
                gl.BindRenderbuffer(G.RENDERBUFFER, rb)
                gl.RenderbufferStorageMultisample(G.RENDERBUFFER, self.samples, fmt, rw, rh)
                gl.FramebufferRenderbuffer(G.FRAMEBUFFER, attach, G.RENDERBUFFER, rb)
            if gl.CheckFramebufferStatus(G.FRAMEBUFFER) != G.FRAMEBUFFER_COMPLETE:
                self.samples, self.ms_fbo = 0, 0
        self.grab_fbo = self.grab_tex = 0
        if self.grab:
            self.grab_tex = G.target_texture(gl, o, rw, rh, G.RGBA16F, G.RGBA, G.HALF_FLOAT)
            self.grab_fbo = G.framebuffer(gl, o, self.grab_tex)
            sized += [("Textures", self.grab_tex), ("Framebuffers", self.grab_fbo)]
        self.bloom = []
        w, h = max(1, rw // 2), max(1, rh // 2)
        while len(self.bloom) < 6 and w >= 4 and h >= 4:
            t = G.target_texture(gl, o, w, h, G.RGBA16F, G.RGBA, G.HALF_FLOAT)
            f = G.framebuffer(gl, o, t)
            sized += [("Textures", t), ("Framebuffers", f)]
            self.bloom.append((t, f, w, h))
            w, h = w // 2, h // 2
        self.blur = []  # (the scene, halved and halved again: frosted glass's blur, read at its first)
        w, h = max(1, rw // 2), max(1, rh // 2)
        while len(self.blur) < 4 and w >= 4 and h >= 4:
            t = G.target_texture(gl, o, w, h, G.RGBA16F, G.RGBA, G.HALF_FLOAT)
            f = G.framebuffer(gl, o, t)
            sized += [("Textures", t), ("Framebuffers", f)]
            self.blur.append((t, f, w, h))
            w, h = w // 2, h // 2

    # ---- what the app asks for

    def set_items(self, items):
        """The things its slot's bound to, [(key, label, kind, picture)]: a chat, a Bot or an ask, its key, what its
        tag says, its kind ("chat", "bot", "ask": the slot's kinds may give each its own variants) and a picture for
        its tag (a Bot's: a Gdk.Texture, or None); kind and picture may be left out."""
        self.items = list(items)
        if self.ready:
            self._apply_items(self.items)

    def _apply_items(self, items):
        spec = self.slot_spec
        if spec is None:
            return
        want = items[:int(spec.get("max", 12))]
        keep = {s.key: s for s in self.slots}
        nxt = []
        for i, item in enumerate(want):
            key, label = item[0], item[1]
            kind = item[2] if len(item) > 2 else "chat"
            picture = item[3] if len(item) > 3 else None
            s = keep.get(key) or self._new_slot(spec, key, i, kind)
            if s.item != (label, id(picture)):
                s.item, s.label, s.picture = (label, id(picture)), label, picture
                self._tag(s, spec)
            nxt.append(s)
        for old in self.slots:
            if old not in nxt:
                for d in old.draws:
                    if d.tex:
                        self.objects.forget("Textures", d.tex)
                        d.tex = 0
                if old.body is not None and self.physics is not None and old.body in self.physics.bodies:
                    self.physics.bodies.remove(old.body)
        self.slots = nxt

    def _new_slot(self, spec, key, index, kind="chat"):
        s = Slot(key)
        variants = (spec.get("kinds") or {}).get(kind) or spec.get("variants") or []
        variant = variants[key_hash(key) % len(variants)] if variants else None
        template = self.templates.get(variant, [])
        box = [1e9, 1e9, 1e9, -1e9, -1e9, -1e9]
        for d in template:
            s.draws.append(Draw(d.prim, d.mat, list(d.model), d.inst_vbo, d.inst_count, d.node))
            s.local.append(list(d.model))
            if d.node.startswith("box") or d.node == variant or len(template) == 1:
                b = d.prim.bounds
                for cx in (0, 1):
                    for cy in (0, 1):
                        for cz in (0, 1):
                            p = transform(d.model, b[cx * 3], b[1 + cy * 3], b[2 + cz * 3])
                            for k in range(3):
                                box[k], box[k + 3] = min(box[k], p[k]), max(box[k + 3], p[k])
        if box[0] > box[3]:
            box = [-0.3, -0.3, -0.3, 0.3, 0.3, 0.3]
        c = [(box[k] + box[k + 3]) / 2 for k in range(3)]
        s.local = [mul(translate(-c[0], -c[1], -c[2]), m) for m in s.local]
        half = [(box[k + 3] - box[k]) / 2 for k in range(3)]
        layout = spec.get("layout") or {}
        at = self._scatter(index, layout) if layout.get("type") == "scatter" else None
        x, z, turn = (at[0], at[2], 0.0) if at else self._arcs(index, layout)
        if self.physics is not None:
            b = Body(half, float(spec.get("mass", 1.0)))
            b.p = [x, self.physics.ground + half[1] + (1.6 if self.ready and self.slots else 0.02), z]
            b.q = yaw(turn)
            if at and self.physics.hover is not None:
                # (a floating one's home is its place; a new one rises to it from the ground, the first ones are there)
                b.home, b.phase = list(at), (key_hash(key) % 1000) / 1000
                if not self.ready or not self.slots:
                    b.p[1] = at[1]
            elif at:
                b.p[1] = at[1]
            self.physics.bodies.append(b)
            s.body = b
        else:
            s.model = mul(translate(x, at[1] if at else half[1], z), rotate_y(turn))
        return s

    @staticmethod
    def _scatter(index, layout):
        """The index'th place scattered through layout's box ([x0, x1, y0, y1, z0, z1]), evenly (an R3 low-
        discrepancy sequence, from the front), so a chat keeps its place as others come and go after it."""
        b = layout.get("box") or [-3.0, 3.0, 1.0, 5.0, -1.0, 1.0]
        g = (0.8191725, 0.6710436, 0.5497005)
        return [b[k * 2] + (b[k * 2 + 1] - b[k * 2]) * ((0.5 + g[k] * (index + 1)) % 1.0) for k in range(3)]

    @staticmethod
    def _arcs(index, layout):
        """The index'th place in front-facing arcs round the tree (rings out from r0, dr apart)."""
        r0, dr, gap = float(layout.get("r0", 1.75)), float(layout.get("dr", 0.85)), float(layout.get("spacing", 0.95))
        left, ring = index, 0
        while True:
            r = r0 + dr * ring
            span = math.pi * max(0.8, 1.3 - 0.1 * ring)
            fits = max(3, int(math.floor(r * span / gap)))
            if left < fits:
                a = math.pi / 2 + ((left + 0.5) / fits - 0.5) * span
                return math.cos(a) * r, math.sin(a) * r, math.sin(index * 2.3) * 0.4
            left -= fits
            ring += 1

    def _tag(self, s, spec):
        """A thing's tag: its name written on the tag's paper (tag.paper, #aarrggbb or #rrggbb), a texture of its own:
        a hole for its string unless tag.hole is "none"; its words centred with align "center", a soft glow of
        tag.glow behind them, in up to tag.lines lines; a picture of its own (a Bot's), round, over its words, which
        then keep to one line under it."""
        t = spec.get("tag")
        if not t:
            return
        import cairo
        import gi
        gi.require_version("Pango", "1.0")
        gi.require_version("PangoCairo", "1.0")
        from gi.repository import Pango, PangoCairo
        node = t.get("node", "tag")
        w, h = int(t.get("width", 320)), int(t.get("height", 96))
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
        cr = cairo.Context(surf)
        r = h * 0.19
        cr.new_sub_path()
        cr.arc(w - r, r, r, -math.pi / 2, 0)
        cr.arc(w - r, h - r, r, 0, math.pi / 2)
        cr.arc(r, h - r, r, math.pi / 2, math.pi)
        cr.arc(r, r, r, math.pi, 3 * math.pi / 2)
        cr.close_path()
        cr.set_source_rgba(*argb(t.get("paper"), (0.97, 0.95, 0.89, 1.0)))
        cr.fill()
        hole = t.get("hole", "#c9b98f")
        left = h * 0.15 if hole == "none" else h * 0.44
        if hole != "none":
            cr.set_source_rgba(*argb(hole, (0.79, 0.73, 0.56, 1.0)))
            cr.arc(h * 0.23, h / 2, h * 0.075, 0, 2 * math.pi)
            cr.fill()
        lines = max(1, min(3, int(t.get("lines", 1))))
        centre = t.get("align") == "center"
        room = w - left - h * 0.15
        glow = argb(t["glow"], None) if t.get("glow") else None
        top, band = 0.0, float(h)
        pic = getattr(s, "picture", None)
        if pic is not None and centre:
            d = h * 0.6
            cx, cy = w / 2, h * 0.04 + d / 2
            if glow:
                cr.set_source_rgba(*glow)
                cr.arc(cx, cy, d / 2 + h * 0.02, 0, 2 * math.pi)
                cr.fill()
            picture = _cairo_picture(pic)
            if picture is not None:
                pw, ph = picture.get_width(), picture.get_height()
                sc = d / min(pw, ph)
                cr.save()
                cr.arc(cx, cy, d / 2, 0, 2 * math.pi)
                cr.clip()
                cr.translate(cx - pw * sc / 2, cy - ph * sc / 2)
                cr.scale(sc, sc)
                cr.set_source_surface(picture, 0, 0)
                cr.paint()
                cr.restore()
            top, band, lines = h * 0.64, h * 0.36, 1
        layout = PangoCairo.create_layout(cr)
        size = band * (0.78 if pic is not None and centre else 0.5) / min(lines, 2) * (1.25 if lines > 1 else 1)
        text = s.label or ""
        layout.set_width(int(room * Pango.SCALE))
        layout.set_alignment(Pango.Alignment.CENTER if centre else Pango.Alignment.LEFT)
        if lines > 1:
            layout.set_wrap(Pango.WrapMode.WORD_CHAR)
            layout.set_height(-lines)
        layout.set_ellipsize(Pango.EllipsizeMode.END)
        while True:  # (smaller till it fits its lines, down to a sixth of its band)
            fd = Pango.FontDescription.from_string(self.label_font or "Serif Bold")
            fd.set_absolute_size(size * Pango.SCALE)
            layout.set_font_description(fd)
            layout.set_text(text, -1)
            if not layout.is_ellipsized() and layout.get_line_count() <= lines or size <= band * 0.16:
                break
            size -= 1
        _tw, th = layout.get_pixel_size()
        y = top + (band - th) / 2
        if glow:  # (a soft glow behind the words: their shape drawn a few times about them, faint)
            cr.set_source_rgba(glow[0], glow[1], glow[2], glow[3] * 0.18)
            spread = max(1.0, band * 0.08 / lines)
            for dx, dy in ((-1, 0), (1, 0), (0, -1), (0, 1), (-0.7, -0.7), (0.7, 0.7), (-0.7, 0.7), (0.7, -0.7)):
                cr.move_to(left + dx * spread, y + dy * spread + band * 0.012)
                PangoCairo.show_layout(cr, layout)
        cr.set_source_rgba(*argb(t.get("ink"), (0.16, 0.11, 0.08, 1.0)))
        cr.move_to(left, y)
        PangoCairo.show_layout(cr, layout)
        surf.flush()
        data = bytes(surf.get_data())
        stride = surf.get_stride()
        if stride != w * 4:
            data = b"".join(data[y * stride:y * stride + w * 4] for y in range(h))
        fmt = G.BGRA if sys.byteorder == "little" else G.RGBA
        tex = G.texture(self.gl, self.objects, data, w, h, False, True, True, self.anisotropy, fmt)
        for d in s.draws:
            if d.node == node:
                if d.tex:
                    self.objects.forget("Textures", d.tex)
                d.tex = tex

    # ---- touches, in the widget's px: on a present it's held (a tap opens it, a drag pulls it on its string)

    def present_at(self, x, y):
        """The key of the present under (x, y) as last drawn, or None."""
        for l, t, r, b, s in reversed(self.hits):
            if l <= x <= r and t <= y <= b:
                return s.key
        return None

    def hop(self, key):
        """The present key hops (the pointer's come to it): a little kick up and a turn; a floating one bobs. Whether
        it could."""
        s = next((s for s in self.slots if s.key == key), None)
        b = s.body if s is not None else None
        if b is None or self.still:
            return False
        if b.home is not None:
            b.v[1] += 0.9
        else:
            b.v[1] += 1.7
            b.w[1] += 1.0 if key_hash(key) % 2 else -1.0  # (a little turn: its tag still to the front)
        b.wake()
        return True

    def press(self, x, y):
        o, d = self._ray(x, y)
        best, best_t, best_local = None, 1e30, None
        for s in self.slots:
            b = s.body
            if b is None:
                continue
            inv = [-b.q[0], -b.q[1], -b.q[2], b.q[3]]
            lo = rotate(inv, [o[0] - b.p[0], o[1] - b.p[1], o[2] - b.p[2]])
            ld = rotate(inv, d)
            t0, t1, hit = -1e30, 1e30, True
            for k in range(3):
                hk = b.half[k] * 1.15 + 0.05
                if abs(ld[k]) < 1e-6:
                    if abs(lo[k]) > hk:
                        hit = False
                    continue
                a, c = (-hk - lo[k]) / ld[k], (hk - lo[k]) / ld[k]
                if a > c:
                    a, c = c, a
                t0, t1 = max(t0, a), min(t1, c)
            if hit and t0 <= t1 and t1 > 0 and t0 < best_t:
                best_t, best = t0, s
                best_local = [lo[k] + ld[k] * t0 for k in range(3)]
        self.held, self.moved, self.down_at = best, False, (x, y)
        if best is not None:
            b = best.body
            self.plane_point = b.world(best_local)
            self.plane_normal = norm([self.cam_pos[0] - self.plane_point[0], 0.0,
                                      self.cam_pos[2] - self.plane_point[2]])
            pull = Pull(b, best_local)
            pull.target = list(self.plane_point)
            self.physics.pull = pull
            b.wake()
        return best is not None

    def drag(self, x, y):
        s = self.held
        if s is None:
            return
        if not self.moved and math.hypot(x - self.down_at[0], y - self.down_at[1]) < 6:
            return
        self.moved = True
        o, d = self._ray(x, y)
        n = self.plane_normal
        denom = d[0] * n[0] + d[1] * n[1] + d[2] * n[2]
        if abs(denom) < 1e-5:
            return
        p0 = self.plane_point
        t = ((p0[0] - o[0]) * n[0] + (p0[1] - o[1]) * n[1] + (p0[2] - o[2]) * n[2]) / denom
        pull = self.physics.pull if self.physics else None
        if pull is None or pull.body is not s.body:
            return
        pull.target = [o[0] + d[0] * t, max(o[1] + d[1] * t, self.physics.ground + 0.04), o[2] + d[2] * t]

    def release_press(self, cancel=False):
        s, self.held = self.held, None
        if self.physics is not None:
            self.physics.pull = None
        if not cancel and s is not None and not self.moved:
            if s.body is not None:
                s.body.v[1] += 2.2
                s.body.wake()
            if self.on_tap:
                self.on_tap(s.key)

    def _ray(self, x, y):
        inv = invert(self.view_proj)
        nx, ny = x / self.width * 2 - 1, 1 - y / self.height * 2
        a, b = transform(inv, nx, ny, -1.0), transform(inv, nx, ny, 1.0)
        p0 = [a[0] / a[3], a[1] / a[3], a[2] / a[3]]
        p1 = [b[0] / b[3], b[1] / b[3], b[2] / b[3]]
        return p0, norm([p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]])

    def busy(self):
        """Whether something's moving that a still frame wouldn't show (a present falling or held)."""
        return self.physics is not None and self.physics.moving()

    # ---- each frame

    def frame(self, out_fbo, dt):
        """A frame drawn into out_fbo (the GLArea's), dt seconds after the last."""
        gl = self.gl
        t0 = time.perf_counter()
        if not self.ready:
            return
        dt = min(max(dt, 0.0), 1 / 15)
        if self.still:
            self.time = float(self.scene.get("stillTime", 4.0))
        else:
            self.time += dt * self.time_scale
        t = self.time
        if self.physics is not None:
            if self.settle and self.physics.pull is None:
                for _ in range(90):
                    self.physics.step(1 / 60)
            elif not self.still or self.physics.pull is not None:
                self.physics.step(dt or 1 / 60)
            elif self.drawn_frames < 3:
                for _ in range(90):
                    self.physics.step(1 / 60)
        self._camera(dt)
        if self.physics is not None:
            self.physics.face = list(self.cam_pos)  # (floating things turn to the camera)
        self._animate(t)
        self._slots_frame()
        self.light_count = self._lights_now(t)
        if self.still or self.frame_no % 4 == 0 or self.busy():
            self._shadow_pass(t)
        self.frame_no += 1
        self._main_pass(t)
        self._post(out_fbo)
        if self.drawn_frames == 0:
            gl.resolve()
        self.drawn_frames += 1
        self.frame_ms.append((time.perf_counter() - t0) * 1000)
        del self.frame_ms[:-300]

    def _shot(self, jump):
        c = self.scene.get("camera") or {}
        sx, sy, sw, sh = self._stage()
        shots = c.get("shots") or {}
        # (the desktop's own shot for its stage, where the package gives one: its window is wider than a phone's)
        base = (shots.get("desktop") if self.shot == "home" else None) or shots.get(self.shot) or c
        s = base.get("portrait") or base if sh > sw else base
        p, a = s.get("position"), s.get("target")
        if not p or not a:
            return
        self.cam_fov = float(s.get("fov", c.get("fov", 40.0)))
        if jump:
            self.cam_pos, self.cam_at = [float(v) for v in p], [float(v) for v in a]
        self.goal_pos, self.goal_at = [float(v) for v in p], [float(v) for v in a]

    def _stage(self):
        return self.stage or (0.0, 0.0, float(self.width), float(self.height))

    def _camera(self, dt, jump=False):
        c = self.scene.get("camera") or {}
        self._shot(jump)
        if self.goal_pos:
            k = 1.0 if self.still or self.settle or jump else 1 - math.exp(-3.2 * dt)
            for i in range(3):
                self.cam_pos[i] += (self.goal_pos[i] - self.cam_pos[i]) * k
                self.cam_at[i] += (self.goal_at[i] - self.cam_at[i]) * k
        sx, sy, sw, sh = self._stage()
        aspect = self.width / self.height
        stage_aspect = max(sw, 1) / max(sh, 1)
        # (the shot framed in the stage: its fov the stage's height's, widened so the scene's width fits a tall
        # stage; the picture's centre moved to the stage's by a lens shift)
        half = math.tan(math.radians(self.cam_fov / 2)) * max(1.0, float(c.get("fitAspect", 1.55)) / stage_aspect)
        half *= self.height / max(sh, 1)
        fov = min(math.degrees(2 * math.atan(half)), 120.0)
        shift_x = (sx + sw / 2) / self.width * 2 - 1
        shift_y = 1 - (sy + sh / 2) / self.height * 2
        self.view = look_at(self.cam_pos, self.cam_at)
        self.proj = perspective(fov, aspect, float(c.get("near", 0.1)), float(c.get("far", 1200.0)), shift_x, shift_y)
        self.view_proj = mul(self.proj, self.view)
        v = self.view
        self.cam_right, self.cam_up = [v[0], v[4], v[8]], [v[1], v[5], v[9]]
        sun = self.scene.get("sun") or {}
        self.sun_dir = norm(sun.get("direction") or [-12.0, 18.0, 8.0])
        sh_ = self.scene.get("shadow") or {}
        centre = sh_.get("center") or [0.0, 2.0, 0.0]
        e = float(sh_.get("extent", 10.0))
        eye = [centre[k] + self.sun_dir[k] * 30 for k in range(3)]
        self.light_vp = mul(ortho(-e, e, -e, e, 1.0, 60.0), look_at(eye, centre))

    def _animate(self, t):
        for a in self.anims:
            o, p = a.o, a.pivot
            speed, amount = float(o.get("speed", 1.0)), float(o.get("amount", 0.0))
            if a.kind == "faceCamera":
                m = about(p, rotate_y(math.atan2(self.cam_pos[0] - p[0], self.cam_pos[2] - p[2]) +
                                      math.sin(t * speed) * amount))
            elif a.kind == "spin":
                m = about(p, rotate_y(t * speed))
            elif a.kind == "sway":
                m = about(p, rotate_y(math.sin(t * speed) * amount))
            elif a.kind == "bob":
                m = translate(0.0, math.sin(t * speed) * amount, 0.0)
            elif a.kind == "pulse":
                m = about(p, scale(1 + math.sin(t * speed) * amount))
            else:
                continue
            for d, base in zip(a.draws, a.base):
                d.model = mul(m, base)

    def _slots_frame(self):
        hits = []
        vp, w, h = self.view_proj, self.width, self.height
        for s in self.slots:
            m = s.body.matrix() if s.body is not None else s.model
            for d, local in zip(s.draws, s.local):
                d.model = mul(m, local)
            b = s.body
            if b is None:
                continue
            l = tp = 1e30
            r = bt = -1e30
            for cx in (-1, 1):
                for cy in (-1, 1):
                    for cz in (-1, 1):
                        wp = b.world([cx * b.half[0], cy * b.half[1], cz * b.half[2]])
                        c = transform(vp, wp[0], wp[1], wp[2])
                        if c[3] <= 0:
                            continue
                        px, py = (c[0] / c[3] * 0.5 + 0.5) * w, (0.5 - c[1] / c[3] * 0.5) * h
                        l, r, tp, bt = min(l, px), max(r, px), min(tp, py), max(bt, py)
            if l < r:
                hits.append((l, tp, r, bt, s))
        self.hits = hits

    def _all_draws(self):
        out = list(self.draws)
        for s in self.slots:
            out += s.draws
        return out

    def _bind(self, p, d):
        gl = self.gl
        p.m4("uModel", d.model)
        gl.BindVertexArray(d.prim.vao)
        has = d.prim.has
        if not has[0]:
            gl.VertexAttrib4f(1, 0.0, 1.0, 0.0, 0.0)
        if not has[1]:
            gl.VertexAttrib4f(2, 0.0, 0.0, 0.0, 0.0)
        if not has[2]:
            gl.VertexAttrib4f(3, 1.0, 1.0, 1.0, 1.0)
        if not has[3]:
            gl.VertexAttrib4f(4, 0.0, 0.0, 0.0, 0.0)
        if d.inst_vbo:
            gl.BindBuffer(G.ARRAY_BUFFER, d.inst_vbo)
            for k in range(5):
                gl.EnableVertexAttribArray(5 + k)
                gl.VertexAttribPointer(5 + k, 4, G.FLOAT, 0, 80, C.c_void_p(k * 16))
                gl.VertexAttribDivisor(5 + k, 1)
        else:
            for k in range(5):
                gl.DisableVertexAttribArray(5 + k)
            gl.VertexAttrib4f(5, 1.0, 0.0, 0.0, 0.0)
            gl.VertexAttrib4f(6, 0.0, 1.0, 0.0, 0.0)
            gl.VertexAttrib4f(7, 0.0, 0.0, 1.0, 0.0)
            gl.VertexAttrib4f(8, 0.0, 0.0, 0.0, 1.0)
            gl.VertexAttrib4f(9, 0.0, 0.0, 0.0, 0.0)

    def _submit(self, d):
        gl, prim = self.gl, d.prim
        if d.inst_vbo:
            if prim.indexed:
                gl.DrawElementsInstanced(G.TRIANGLES, prim.count, G.UNSIGNED_INT, None, d.inst_count)
            else:
                gl.DrawArraysInstanced(G.TRIANGLES, 0, prim.count, d.inst_count)
        elif prim.indexed:
            gl.DrawElements(G.TRIANGLES, prim.count, G.UNSIGNED_INT, None)
        else:
            gl.DrawArrays(G.TRIANGLES, 0, prim.count)
        self.draw_count += 1
        self.tri_count += prim.triangles * max(1, d.inst_count)

    def _common(self, p, t, mat):
        if self.stamped.get(p.id) != self.frame_no:
            self.stamped[p.id] = self.frame_no
            self._frame_uniforms(p, t)
        p.v4("uParams", mat.m.params)

    def _shadow_pass(self, t):
        gl = self.gl
        gl.BindFramebuffer(G.FRAMEBUFFER, self.shadow_fbo)
        gl.Viewport(0, 0, self.shadow_size, self.shadow_size)
        gl.Enable(G.DEPTH_TEST)
        gl.DepthMask(1)
        gl.Disable(G.BLEND)
        gl.Clear(G.DEPTH_BUFFER_BIT)
        gl.Enable(G.POLYGON_OFFSET_FILL)
        gl.PolygonOffset(1.5, 3.0)
        for d in self._all_draws():
            m = d.mat.m
            if not m.casts_shadow or m.blend or m.additive or m.unlit:
                continue
            p = self._program(d.mat.hook, True)
            p.use()
            self._common(p, t, d.mat)
            p.tex("uBaseTex", 0, d.tex or d.mat.base)
            p.v4("uBase", m.base_color)
            p.f("uCutoff", m.alpha_cutoff if m.alpha_cutoff is not None else -1.0)
            gl.Disable(G.CULL_FACE) if m.double_sided or m.alpha_cutoff is not None else gl.Enable(G.CULL_FACE)
            self._bind(p, d)
            self._submit(d)
        gl.Disable(G.POLYGON_OFFSET_FILL)

    def _main_pass(self, t):
        gl = self.gl
        gl.BindFramebuffer(G.FRAMEBUFFER, self.ms_fbo or self.scene_fbo)
        gl.Viewport(0, 0, self.rw, self.rh)
        bg = self.look["background"]
        gl.ClearColor(bg[0], bg[1], bg[2], 1.0)
        gl.DepthMask(1)
        gl.Clear(G.COLOR_BUFFER_BIT | G.DEPTH_BUFFER_BIT)
        gl.Enable(G.DEPTH_TEST)
        gl.DepthFunc(G.LEQUAL)
        self.draw_count = self.tri_count = 0
        opaque, blended = [], []
        cx, cy, cz = self.cam_pos
        for d in self._all_draws():
            m = d.mat.m
            if m.blend or m.additive:
                b = d.prim.bounds
                c = transform(d.model, (b[0] + b[3]) / 2, (b[1] + b[4]) / 2, (b[2] + b[5]) / 2)
                blended.append((m.order, -((c[0] - cx) ** 2 + (c[1] - cy) ** 2 + (c[2] - cz) ** 2), id(d), d))
            else:
                opaque.append((m.order, d.mat.hook or "", id(d), d))
        opaque.sort(key=lambda x: x[:2])
        blended.sort(key=lambda x: x[:2])
        gl.Disable(G.BLEND)
        current = None
        for *_k, d in opaque:
            current = self._surface(d, t, current)
        if self.grab_fbo and blended:  # (what's opaque copied (resolved, if multisampled) for the see-through to refract)
            target = self.ms_fbo or self.scene_fbo
            gl.BindFramebuffer(G.READ_FRAMEBUFFER, target)
            gl.BindFramebuffer(G.DRAW_FRAMEBUFFER, self.grab_fbo)
            gl.BlitFramebuffer(0, 0, self.rw, self.rh, 0, 0, self.rw, self.rh, G.COLOR_BUFFER_BIT, G.NEAREST)
            gl.BindFramebuffer(G.FRAMEBUFFER, target)
        gl.Enable(G.BLEND)
        for *_k, d in blended:
            gl.BlendFunc(G.ONE, G.ONE) if d.mat.m.additive else gl.BlendFunc(G.ONE, G.ONE_MINUS_SRC_ALPHA)
            current = self._surface(d, t, current)
        self._string()
        gl.Disable(G.BLEND)
        gl.DepthMask(1)
        if self.ms_fbo:
            gl.BindFramebuffer(G.READ_FRAMEBUFFER, self.ms_fbo)
            gl.BindFramebuffer(G.DRAW_FRAMEBUFFER, self.scene_fbo)
            gl.BlitFramebuffer(0, 0, self.rw, self.rh, 0, 0, self.rw, self.rh, G.COLOR_BUFFER_BIT, G.NEAREST)

    def _surface(self, d, t, was):
        gl, m = self.gl, d.mat.m
        p = self._program(d.mat.hook, False)
        if p is not was:
            p.use()
        self._common(p, t, d.mat)
        p.tex("uBaseTex", 0, d.tex or d.mat.base)
        p.tex("uMrTex", 1, d.mat.mr)
        p.tex("uNormalTex", 2, d.mat.normal)
        p.tex("uEmissiveTex", 3, d.mat.emissive)
        if self.grab:
            p.tex("uSceneColor", 5, self.grab_tex or self.black)
        p.v4("uBase", m.base_color)
        p.f("uMetallic", m.metallic)
        p.f("uRoughness", m.roughness)
        p.f("uNormalScale", m.normal_tex.scale if m.normal_tex else 1.0)
        p.f("uHasNormal", 1.0 if m.normal_tex else 0.0)
        p.v3("uEmissive", [1.0, 1.0, 1.0] if m.emissive_tex and not any(m.emissive) else m.emissive)
        p.f("uCutoff", m.alpha_cutoff if m.alpha_cutoff is not None else -1.0)
        p.f("uUnlit", 1.0 if m.unlit else 0.0)
        p.f("uFogOn", 1.0 if m.fog and self.look["fog"] else 0.0)
        gl.DepthMask(1 if m.depth_write else 0)
        if m.double_sided:
            gl.Disable(G.CULL_FACE)
        else:
            gl.Enable(G.CULL_FACE)
            gl.CullFace(G.BACK)
        self._bind(p, d)
        self._submit(d)
        return p

    def _string(self):
        """The string from where a present's held to the pointer, pinched in the middle as it's stretched."""
        ph = self.physics
        if ph is None or ph.pull is None:
            return
        gl, pl = self.gl, ph.pull
        a, b = pl.body.world(pl.local), pl.target
        d = [b[k] - a[k] for k in range(3)]
        length = math.sqrt(sum(x * x for x in d))
        if length < 1e-3:
            return
        taut = min(length / ph.stretch, 1.0)
        pinch = 0.85 * taut
        data = array.array("f")
        n = S.STRING_SEGMENTS
        for i in range(n):
            t = i / (n - 1)
            sag = (1 - taut) * 0.25 * length * 4 * t * (1 - t)
            p = [a[0] + d[0] * t, a[1] + d[1] * t - sag, a[2] + d[2] * t]
            side = norm(cross(d, [self.cam_pos[k] - p[k] for k in range(3)]))
            sp = math.sin(math.pi * t)
            r = 0.022 * (1 - pinch * sp * sp) + 0.004
            for sgn in (-1.0, 1.0):
                data.extend((p[0] + side[0] * r * sgn, p[1] + side[1] * r * sgn, p[2] + side[2] * r * sgn, sgn))
        gl.BindBuffer(G.ARRAY_BUFFER, self.string_vbo)
        gl.BufferSubData(G.ARRAY_BUFFER, 0, len(data) * 4, G.pointer(data))
        self.string_program.use()
        self.string_program.m4("uViewProj", self.view_proj)
        self.string_program.f("uTaut", taut)
        self.string_program.v3("uCalm", self.string_calm)
        self.string_program.v3("uTautColor", self.string_taut)
        gl.Enable(G.BLEND)
        gl.BlendFunc(G.ONE, G.ONE_MINUS_SRC_ALPHA)
        gl.DepthMask(0)
        gl.Disable(G.CULL_FACE)
        gl.BindVertexArray(self.string_vao)
        gl.DrawArrays(G.TRIANGLE_STRIP, 0, n * 2)
        gl.BindVertexArray(0)

    def _lights_now(self, t):
        n = 0
        for pos, col, intensity, rng, cycle in self.lights[:S.MAX_LIGHTS]:
            c = col
            if cycle:
                pal = cycle.get("colors") or ["#ffffff"]
                k = t / float(cycle.get("period", 0.8)) + float(cycle.get("phase", 0.0))
                step = math.floor(k)
                f = k - step
                a, b = colour(pal[int(step) % len(pal)]), colour(pal[int(step + 1) % len(pal)])
                x = min(1.0, max(0.0, (f - 0.82) / 0.18))
                x = x * x * (3 - 2 * x)
                c = [a[i] + (b[i] - a[i]) * x for i in range(3)]
            self.point_pos[n * 4:n * 4 + 4] = [float(pos[0]), float(pos[1]), float(pos[2]), rng]
            self.point_col[n * 4:n * 4 + 4] = [c[0] * intensity, c[1] * intensity, c[2] * intensity, 0.0]
            n += 1
        return n

    def _frame_uniforms(self, p, t):
        lk = self.look
        p.v3("uSunColor", lk["sun"])
        p.tex("uShadowMap", 4, self.shadow_tex)
        p.f("uShadowOn", 1.0)
        p.v2("uShadowTexel", 1 / self.shadow_size, 1 / self.shadow_size)
        p.v3("uSkyColor", lk["sky"])
        p.v3("uGroundColor", lk["ground"])
        p.v3("uEnvZenith", lk["zenith"])
        p.v3("uEnvHorizon", lk["horizon"])
        p.v3("uEnvGround", lk["env_ground"])
        p.f("uEnvIntensity", lk["env"])
        p.v3("uFogColor", lk["fog_colour"])
        p.f("uFogDensity", lk["fog_density"])
        p.i("uPointCount", self.light_count)
        p.v4a("uPointPos", self.point_pos, self.light_count)
        p.v4a("uPointColor", self.point_col, self.light_count)
        p.f("uTime", t)
        p.v3("uCamPos", self.cam_pos)
        p.v3("uCamRight", self.cam_right)
        p.v3("uCamUp", self.cam_up)
        p.m4("uView", self.view)
        p.m4("uViewProj", self.view_proj)
        p.m4("uProj", self.proj)
        p.v2("uViewport", float(self.rw), float(self.rh))
        p.v3("uLight", self.sun_dir)
        p.m4("uLightVP", self.light_vp)

    def _post(self, out_fbo):
        gl, lk = self.gl, self.look
        gl.Disable(G.DEPTH_TEST)
        gl.Disable(G.CULL_FACE)
        gl.Disable(G.BLEND)
        gl.BindVertexArray(self.quad)
        strength, levels = lk["bloom"], len(self.bloom)
        if levels and strength > 0:
            self.bright.use()
            t0, f0, w0, h0 = self.bloom[0]
            gl.BindFramebuffer(G.FRAMEBUFFER, f0)
            gl.Viewport(0, 0, w0, h0)
            self.bright.tex("uTex", 0, self.scene_tex)
            self.bright.v2("uTexel", 1 / self.rw, 1 / self.rh)
            self.bright.f("uThreshold", lk["threshold"])
            gl.DrawArrays(G.TRIANGLES, 0, 3)
            self.down.use()
            for i in range(1, levels):
                pt, _pf, pw, ph = self.bloom[i - 1]
                _t, f, w, h = self.bloom[i]
                gl.BindFramebuffer(G.FRAMEBUFFER, f)
                gl.Viewport(0, 0, w, h)
                self.down.tex("uTex", 0, pt)
                self.down.v2("uTexel", 1 / pw, 1 / ph)
                gl.DrawArrays(G.TRIANGLES, 0, 3)
            self.up.use()
            gl.Enable(G.BLEND)
            gl.BlendFunc(G.ONE, G.ONE)
            self.up.f("uRadius", 0.5 + lk["radius"] * 1.5)
            for i in range(levels - 1, 0, -1):
                t, _f, w, h = self.bloom[i]
                _t, pf, pw, ph = self.bloom[i - 1]
                gl.BindFramebuffer(G.FRAMEBUFFER, pf)
                gl.Viewport(0, 0, pw, ph)
                self.up.tex("uTex", 0, t)
                self.up.v2("uTexel", 1 / w, 1 / h)
                gl.DrawArrays(G.TRIANGLES, 0, 3)
            gl.Disable(G.BLEND)
        frost = self._frost_rects() if self.frost and len(self.blur) > 1 else []
        if frost:
            self.down.use()  # (down the chain from the scene, then back up, each level written over)
            src, sw, sh = self.scene_tex, self.rw, self.rh
            for t, f, w, h in self.blur:
                gl.BindFramebuffer(G.FRAMEBUFFER, f)
                gl.Viewport(0, 0, w, h)
                self.down.tex("uTex", 0, src)
                self.down.v2("uTexel", 1 / sw, 1 / sh)
                gl.DrawArrays(G.TRIANGLES, 0, 3)
                src, sw, sh = t, w, h
            self.up.use()
            self.up.f("uRadius", 1.5)
            for i in range(len(self.blur) - 1, 0, -1):
                t, _f, w, h = self.blur[i]
                _t, pf, pw, ph = self.blur[i - 1]
                gl.BindFramebuffer(G.FRAMEBUFFER, pf)
                gl.Viewport(0, 0, pw, ph)
                self.up.tex("uTex", 0, t)
                self.up.v2("uTexel", 1 / w, 1 / h)
                gl.DrawArrays(G.TRIANGLES, 0, 3)
        gl.BindFramebuffer(G.FRAMEBUFFER, out_fbo)
        gl.Viewport(0, 0, self.dw, self.dh)
        self.composite.use()
        self.composite.i("uFrostCount", len(frost))
        if frost:
            self.composite.tex("uFrost", 2, self.blur[0][0])
            rects = (C.c_float * 32)(*[v for r in frost for v in r[:4]] + [0.0] * (32 - 4 * len(frost)))
            radii = (C.c_float * 8)(*[r[4] for r in frost] + [0.0] * (8 - len(frost)))
            if (loc := self.composite.loc("uFrostRect")) >= 0:
                gl.Uniform4fv(loc, len(frost), rects)
            if (loc := self.composite.loc("uFrostRadius")) >= 0:
                gl.Uniform1fv(loc, len(frost), radii)
        self.composite.tex("uScene", 0, self.scene_tex)
        self.composite.tex("uBloom", 1, self.bloom[0][0] if levels else self.black)
        self.composite.f("uBloomStrength", strength / max(1, levels - 1) * 2 if levels else 0.0)
        self.composite.f("uExposure", lk["exposure"])
        gl.DrawArrays(G.TRIANGLES, 0, 3)
        gl.BindVertexArray(0)
        gl.ActiveTexture(G.TEXTURE0)

    def _frost_rects(self):
        """The glass panes' rects in the framebuffer's px, from its foot (GL's): (x0, y0, x1, y1, radius)."""
        sx, sy = self.dw / self.width, self.dh / self.height
        return [(x * sx, self.dh - (y + h) * sy, (x + w) * sx, self.dh - y * sy, r * sx)
                for x, y, w, h, r in self.frost[:8]]

    def stats(self):
        """How its frames have gone, of late: their count, the mean and worst time drawing one (ms), draws and
        triangles in the last, and its sizes."""
        f = self.frame_ms
        return {"frames": len(f), "mean_ms": round(sum(f) / len(f), 2) if f else 0.0,
                "worst_ms": round(max(f), 2) if f else 0.0,
                "draws": self.draw_count, "triangles": self.tri_count, "size": (self.rw, self.rh),
                "samples": self.samples}
