"""sceneglb — a glTF 2.0 binary (.glb) read into what a theme's scene draws (scenerender), as the phone's Glb.kt reads
it: its meshes' triangles (indexed or not) with POSITION, NORMAL, TEXCOORD_0, COLOR_0 and a vec4 _CUSTOM per vertex;
the core PBR material with KHR_materials_emissive_strength and KHR_materials_unlit, and the extras a hook reads
(hook, params, blend, order, fog, shadow, depthWrite); EXT_mesh_gpu_instancing (TRANSLATION, ROTATION, SCALE and a
vec4 _CUSTOM per instance); its nodes as a tree with their transforms, and its images' bytes. Sparse accessors, skins
and morph targets aren't read. No GTK: arrays of floats (array.array) GL takes as they are."""
import array
import json
import struct
import sys

from scenemath import compose

COMPONENTS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
SIZES = {5126: 4, 5125: 4, 5123: 2, 5122: 2, 5121: 1, 5120: 1}
CODES = {5126: "f", 5125: "I", 5123: "H", 5122: "h", 5121: "B", 5120: "b"}
NORMS = {5123: 65535.0, 5122: 32767.0, 5121: 255.0, 5120: 127.0}


class Primitive:
    __slots__ = ("positions", "normals", "uvs", "colors", "custom", "indices", "material", "_bounds")

    def __init__(self, positions, normals, uvs, colors, custom, indices, material):
        self.positions, self.normals, self.uvs, self.colors = positions, normals, uvs, colors
        self.custom, self.indices, self.material, self._bounds = custom, indices, material, None

    @property
    def vertex_count(self):
        return len(self.positions) // 3

    @property
    def bounds(self):
        """The box round it: min x, y, z, then max."""
        if self._bounds is None:
            p = self.positions
            xs, ys, zs = p[0::3], p[1::3], p[2::3]
            self._bounds = ([min(xs), min(ys), min(zs), max(xs), max(ys), max(zs)] if len(p)
                            else [0.0] * 6)
        return self._bounds


class TextureRef:
    __slots__ = ("image", "repeat", "scale")

    def __init__(self, image, repeat, scale=1.0):
        self.image, self.repeat, self.scale = image, repeat, scale


class Material:
    def __init__(self, **kw):
        self.__dict__.update(kw)


class Instances:
    __slots__ = ("count", "translation", "rotation", "scale", "custom")

    def __init__(self, count, translation, rotation, scale, custom):
        self.count, self.translation, self.rotation, self.scale, self.custom = \
            count, translation, rotation, scale, custom


class Node:
    __slots__ = ("name", "matrix", "mesh", "children", "instances", "extras")

    def __init__(self, name, matrix, mesh, children, instances, extras):
        self.name, self.matrix, self.mesh, self.children, self.instances, self.extras = \
            name, matrix, mesh, children, instances, extras


DEFAULT_MATERIAL = Material(name="default", base_color=[0.8, 0.8, 0.8, 1.0], base_color_tex=None, metallic=0.0,
                            roughness=0.8, metal_rough_tex=None, normal_tex=None, emissive=[0.0, 0.0, 0.0],
                            emissive_tex=None, blend=False, alpha_cutoff=None, double_sided=False, unlit=False,
                            hook=None, params=[0.0] * 4, casts_shadow=True, additive=False, depth_write=True, order=0,
                            fog=True)


class Glb:
    def __init__(self, data):
        if len(data) < 20 or struct.unpack_from("<I", data, 0)[0] != 0x46546C67:
            raise ValueError("not a glb")
        at, doc, self.bin = 12, None, None
        while at + 8 <= len(data):
            length, kind = struct.unpack_from("<II", data, at)
            if kind == 0x4E4F534A:
                doc = json.loads(bytes(data[at + 8:at + 8 + length]).decode("utf-8"))
            elif kind == 0x004E4942:
                self.bin = memoryview(data)[at + 8:at + 8 + length]
            at += 8 + length
        if doc is None:
            raise ValueError("the glb has no JSON chunk")
        self.json = doc
        self.materials = [self._material(m) for m in doc.get("materials") or []]
        self.meshes = [(m.get("name", f"mesh{i}"), [p for p in map(self._primitive, m.get("primitives") or []) if p])
                       for i, m in enumerate(doc.get("meshes") or [])]
        self.nodes = [self._node(i, n) for i, n in enumerate(doc.get("nodes") or [])]
        self.images = doc.get("images") or []
        scenes = doc.get("scenes") or []
        scene = scenes[doc.get("scene", 0)] if scenes and doc.get("scene", 0) < len(scenes) else None
        if scene is not None and "nodes" in scene:
            self.roots = list(scene["nodes"])
        else:
            kids = {c for n in self.nodes for c in n.children}
            self.roots = [i for i in range(len(self.nodes)) if i not in kids]

    def image_bytes(self, i):
        """An image's bytes from the binary chunk; None if it's elsewhere (image_uri)."""
        if i >= len(self.images) or "bufferView" not in self.images[i]:
            return None
        view, _stride = self._view(self.images[i]["bufferView"])
        return bytes(view)

    def image_uri(self, i):
        uri = self.images[i].get("uri", "") if i < len(self.images) else ""
        return uri if uri and not uri.startswith("data:") else None

    def node_named(self, name):
        return next((i for i, n in enumerate(self.nodes) if n.name == name), None)

    def _tex(self, o):
        if not o:
            return None
        textures = self.json.get("textures") or []
        idx = o.get("index", -1)
        if not 0 <= idx < len(textures) or textures[idx].get("source", -1) < 0:
            return None
        tex = textures[idx]
        samplers = self.json.get("samplers") or []
        s = tex.get("sampler", -1)
        repeat = samplers[s].get("wrapS", 10497) == 10497 if 0 <= s < len(samplers) else True
        return TextureRef(tex["source"], repeat, float(o.get("scale", 1.0)))

    def _material(self, m):
        pbr = m.get("pbrMetallicRoughness") or {}
        ext = m.get("extensions") or {}
        strength = float((ext.get("KHR_materials_emissive_strength") or {}).get("emissiveStrength", 1.0))
        extras = m.get("extras") if isinstance(m.get("extras"), dict) else {}
        mode = m.get("alphaMode", "OPAQUE")
        additive = extras.get("blend") == "add"
        params = [float(x) for x in (extras.get("params") or [])][:4]
        return Material(
            name=m.get("name", ""),
            base_color=[float(x) for x in pbr.get("baseColorFactor", [1, 1, 1, 1])],
            base_color_tex=self._tex(pbr.get("baseColorTexture")),
            metallic=float(pbr.get("metallicFactor", 1.0)), roughness=float(pbr.get("roughnessFactor", 1.0)),
            metal_rough_tex=self._tex(pbr.get("metallicRoughnessTexture")),
            normal_tex=self._tex(m.get("normalTexture")),
            emissive=[float(x) * strength for x in m.get("emissiveFactor", [0, 0, 0])],
            emissive_tex=self._tex(m.get("emissiveTexture")),
            blend=mode == "BLEND", alpha_cutoff=float(m.get("alphaCutoff", 0.5)) if mode == "MASK" else None,
            double_sided=bool(m.get("doubleSided", False)), unlit="KHR_materials_unlit" in ext,
            hook=extras.get("hook") or None, params=params + [0.0] * (4 - len(params)),
            casts_shadow=bool(extras.get("shadow", mode != "BLEND")), additive=additive,
            depth_write=bool(extras.get("depthWrite", mode != "BLEND" and not additive)),
            order=int(extras.get("order", 0)), fog=bool(extras.get("fog", True)))

    def _primitive(self, p):
        if p.get("mode", 4) != 4:
            return None
        a = p.get("attributes") or {}
        pos = self._accessor(a.get("POSITION", -1))
        if pos is None:
            return None
        colors = None
        if a.get("COLOR_0", -1) >= 0:
            c = self._accessor(a["COLOR_0"])
            if c is not None and self._components(a["COLOR_0"]) == 3:
                out = array.array("f", bytes(4 * (len(c) // 3 * 4)))
                out[0::4], out[1::4], out[2::4] = c[0::3], c[1::3], c[2::3]
                out[3::4] = array.array("f", [1.0]) * (len(c) // 3)
                c = out
            colors = c
        idx = p.get("indices", -1)
        return Primitive(pos, self._accessor(a.get("NORMAL", -1)), self._accessor(a.get("TEXCOORD_0", -1)), colors,
                         self._accessor(a.get("_CUSTOM", -1)), self._indices(idx) if idx >= 0 else None,
                         p.get("material", -1))

    def _node(self, i, n):
        if "matrix" in n:
            m = [float(x) for x in n["matrix"]]
        else:
            m = compose(n.get("translation", [0, 0, 0]), n.get("rotation", [0, 0, 0, 1]), n.get("scale", [1, 1, 1]))
        inst = None
        at = ((n.get("extensions") or {}).get("EXT_mesh_gpu_instancing") or {}).get("attributes")
        if at:
            t, r = self._accessor(at.get("TRANSLATION", -1)), self._accessor(at.get("ROTATION", -1))
            s, c = self._accessor(at.get("SCALE", -1)), self._accessor(at.get("_CUSTOM", -1))
            count = (len(t) // 3 if t is not None else len(r) // 4 if r is not None else
                     len(s) // 3 if s is not None else len(c) // 4 if c is not None else 0)
            inst = Instances(count, t, r, s, c)
        return Node(n.get("name", f"node{i}"), m, n.get("mesh"), list(n.get("children") or []), inst,
                    n.get("extras") if isinstance(n.get("extras"), dict) else None)

    def _view(self, index):
        if self.bin is None:
            raise ValueError("the glb has no binary chunk")
        v = self.json["bufferViews"][index]
        off = v.get("byteOffset", 0)
        return self.bin[off:off + v["byteLength"]], v.get("byteStride", 0)

    def _components(self, index):
        return COMPONENTS.get(self.json["accessors"][index]["type"], 1)

    def _accessor(self, index):
        """An accessor read as floats (normalised integers made 0..1 or -1..1); None if there's none."""
        if index is None or index < 0:
            return None
        a = self.json["accessors"][index]
        count, n, kind = a["count"], self._components(index), a["componentType"]
        if "bufferView" not in a:
            return array.array("f", bytes(4 * count * n))
        view, stride = self._view(a["bufferView"])
        size = SIZES.get(kind, 1)
        base = a.get("byteOffset", 0)
        tight = size * n
        if not stride or stride == tight:
            raw = array.array(CODES[kind], bytes(view[base:base + count * tight]))
        else:
            raw = array.array(CODES[kind])
            for i in range(count):
                raw.frombytes(bytes(view[base + i * stride:base + i * stride + tight]))
        if sys.byteorder != "little":
            raw.byteswap()
        if kind == 5126:
            return raw
        if a.get("normalized") and kind in NORMS:
            d = NORMS[kind]
            return array.array("f", (max(x / d, -1.0) for x in raw))
        return array.array("f", raw)

    def _indices(self, index):
        a = self.json["accessors"][index]
        view, _stride = self._view(a["bufferView"])
        base, count, kind = a.get("byteOffset", 0), a["count"], a["componentType"]
        raw = array.array(CODES.get(kind, "B"), bytes(view[base:base + count * SIZES.get(kind, 1)]))
        if sys.byteorder != "little":
            raw.byteswap()
        return raw if kind == 5125 else array.array("I", raw)
