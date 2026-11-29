"""A small glTF 2.0 binary writer (and a reader for bounds), enough for a Baude theme's models: meshes with
positions, normals, uvs, colours and a vec4 _CUSTOM; EXT_mesh_gpu_instancing; PBR materials with textures (PNG/JPEG
embedded), KHR_materials_emissive_strength, KHR_materials_unlit and extras (hook, params, blend, order, fog)."""
import json
import math
import struct


class Builder:
    def __init__(self):
        self.bin = bytearray()
        self.gltf = {"asset": {"version": "2.0", "generator": "baude android/tools/themes"}, "scene": 0,
                     "scenes": [{"nodes": []}], "nodes": [], "meshes": [], "materials": [], "accessors": [],
                     "bufferViews": [], "buffers": [], "textures": [], "images": [], "samplers": []}
        self.used = set()
        self._images = {}

    def _view(self, data, target=None):
        while len(self.bin) % 4:
            self.bin.append(0)
        off = len(self.bin)
        self.bin += data
        v = {"buffer": 0, "byteOffset": off, "byteLength": len(data)}
        if target:
            v["target"] = target
        self.gltf["bufferViews"].append(v)
        return len(self.gltf["bufferViews"]) - 1

    def floats(self, values, n, minmax=False):
        """An accessor of n-component floats from a flat list."""
        data = struct.pack(f"<{len(values)}f", *values)
        view = self._view(data, 34962)
        typ = {1: "SCALAR", 2: "VEC2", 3: "VEC3", 4: "VEC4"}[n]
        acc = {"bufferView": view, "componentType": 5126, "count": len(values) // n, "type": typ}
        if minmax and values:
            acc["min"] = [min(values[i::n]) for i in range(n)]
            acc["max"] = [max(values[i::n]) for i in range(n)]
        self.gltf["accessors"].append(acc)
        return len(self.gltf["accessors"]) - 1

    def indices(self, idx):
        big = max(idx) > 65535 if idx else False
        data = struct.pack(f"<{len(idx)}{'I' if big else 'H'}", *idx)
        view = self._view(data, 34963)
        self.gltf["accessors"].append({"bufferView": view, "componentType": 5125 if big else 5123,
                                       "count": len(idx), "type": "SCALAR"})
        return len(self.gltf["accessors"]) - 1

    def image(self, data, mime, repeat=True):
        """A texture of an image's bytes (PNG or JPEG), kept once per bytes."""
        key = (hash(data), repeat)
        if key in self._images:
            return self._images[key]
        view = self._view(data)
        self.gltf["images"].append({"bufferView": view, "mimeType": mime})
        wrap = 10497 if repeat else 33071
        self.gltf["samplers"].append({"magFilter": 9729, "minFilter": 9987, "wrapS": wrap, "wrapT": wrap})
        self.gltf["textures"].append({"source": len(self.gltf["images"]) - 1, "sampler": len(self.gltf["samplers"]) - 1})
        self._images[key] = len(self.gltf["textures"]) - 1
        return self._images[key]

    def material(self, name, color=(1, 1, 1, 1), metallic=0.0, roughness=0.8, base_tex=None, mr_tex=None,
                 normal_tex=None, normal_scale=1.0, emissive=None, emissive_strength=1.0, emissive_tex=None,
                 mode="OPAQUE", cutoff=0.5, double=False, unlit=False, **extras):
        m = {"name": name, "pbrMetallicRoughness": {"baseColorFactor": list(color), "metallicFactor": metallic,
                                                    "roughnessFactor": roughness}}
        if base_tex is not None:
            m["pbrMetallicRoughness"]["baseColorTexture"] = {"index": base_tex}
        if mr_tex is not None:
            m["pbrMetallicRoughness"]["metallicRoughnessTexture"] = {"index": mr_tex}
        if normal_tex is not None:
            m["normalTexture"] = {"index": normal_tex, "scale": normal_scale}
        ext = {}
        if emissive:
            m["emissiveFactor"] = list(emissive)
            if emissive_strength != 1.0:
                ext["KHR_materials_emissive_strength"] = {"emissiveStrength": emissive_strength}
        if emissive_tex is not None:
            m["emissiveTexture"] = {"index": emissive_tex}
        if unlit:
            ext["KHR_materials_unlit"] = {}
        for e in ext:
            self.used.add(e)
        if ext:
            m["extensions"] = ext
        if mode != "OPAQUE":
            m["alphaMode"] = mode
            if mode == "MASK":
                m["alphaCutoff"] = cutoff
        if double:
            m["doubleSided"] = True
        if extras:
            m["extras"] = extras
        self.gltf["materials"].append(m)
        return len(self.gltf["materials"]) - 1

    def mesh(self, name, prims):
        """prims: [(Geo, material)]."""
        out = []
        for g, mat in prims:
            attrs = {"POSITION": self.floats(g.pos, 3, True)}
            if g.nrm:
                attrs["NORMAL"] = self.floats(g.nrm, 3)
            if g.uv:
                attrs["TEXCOORD_0"] = self.floats(g.uv, 2)
            if g.col:
                attrs["COLOR_0"] = self.floats(g.col, 4)
            if g.custom:
                attrs["_CUSTOM"] = self.floats(g.custom, 4)
            p = {"attributes": attrs, "material": mat}
            if g.idx:
                p["indices"] = self.indices(g.idx)
            out.append(p)
        self.gltf["meshes"].append({"name": name, "primitives": out})
        return len(self.gltf["meshes"]) - 1

    def node(self, name, mesh=None, t=None, r=None, s=None, children=None, instances=None, root=True, extras=None):
        """instances: dict of TRANSLATION, ROTATION, SCALE, _CUSTOM flat lists."""
        n = {"name": name}
        if mesh is not None:
            n["mesh"] = mesh
        if t:
            n["translation"] = list(t)
        if r:
            n["rotation"] = list(r)
        if s:
            n["scale"] = list(s)
        if children:
            n["children"] = children
        if extras:
            n["extras"] = extras
        if instances:
            at = {}
            for k, comp in (("TRANSLATION", 3), ("ROTATION", 4), ("SCALE", 3), ("_CUSTOM", 4)):
                if instances.get(k):
                    at[k] = self.floats(instances[k], comp)
            n["extensions"] = {"EXT_mesh_gpu_instancing": {"attributes": at}}
            self.used.add("EXT_mesh_gpu_instancing")
        self.gltf["nodes"].append(n)
        i = len(self.gltf["nodes"]) - 1
        if root:
            self.gltf["scenes"][0]["nodes"].append(i)
        return i

    def write(self, path):
        while len(self.bin) % 4:
            self.bin.append(0)
        g = dict(self.gltf)
        g["buffers"] = [{"byteLength": len(self.bin)}]
        if self.used:
            g["extensionsUsed"] = sorted(self.used)
        for k in ("textures", "images", "samplers", "materials"):
            if not g[k]:
                del g[k]
        js = json.dumps(g, separators=(",", ":")).encode()
        while len(js) % 4:
            js += b" "
        total = 12 + 8 + len(js) + 8 + len(self.bin)
        with open(path, "wb") as f:
            f.write(struct.pack("<III", 0x46546C67, 2, total))
            f.write(struct.pack("<II", len(js), 0x4E4F534A) + js)
            f.write(struct.pack("<II", len(self.bin), 0x004E4942) + self.bin)


def bounds(path):
    """A glb's box (min, max) in its scene's space: each mesh's POSITION min/max through its nodes' transforms."""
    data = open(path, "rb").read()
    jl = struct.unpack_from("<I", data, 12)[0]
    g = json.loads(data[20:20 + jl])
    lo, hi = [1e9] * 3, [-1e9] * 3

    def mat(n):
        if "matrix" in n:
            return n["matrix"]
        t = n.get("translation", [0, 0, 0]); q = n.get("rotation", [0, 0, 0, 1]); s = n.get("scale", [1, 1, 1])
        x, y, z, w = q
        return [(1 - 2 * (y * y + z * z)) * s[0], 2 * (x * y + w * z) * s[0], 2 * (x * z - w * y) * s[0], 0,
                2 * (x * y - w * z) * s[1], (1 - 2 * (x * x + z * z)) * s[1], 2 * (y * z + w * x) * s[1], 0,
                2 * (x * z + w * y) * s[2], 2 * (y * z - w * x) * s[2], (1 - 2 * (x * x + y * y)) * s[2], 0,
                t[0], t[1], t[2], 1]

    def mul(a, b):
        return [sum(a[k * 4 + r] * b[c * 4 + k] for k in range(4)) for c in range(4) for r in range(4)]

    def walk(i, m):
        n = g["nodes"][i]
        m = mul(m, mat(n))
        if "mesh" in n:
            for p in g["meshes"][n["mesh"]]["primitives"]:
                a = g["accessors"][p["attributes"]["POSITION"]]
                for cx in (a["min"][0], a["max"][0]):
                    for cy in (a["min"][1], a["max"][1]):
                        for cz in (a["min"][2], a["max"][2]):
                            v = [m[0] * cx + m[4] * cy + m[8] * cz + m[12], m[1] * cx + m[5] * cy + m[9] * cz + m[13],
                                 m[2] * cx + m[6] * cy + m[10] * cz + m[14]]
                            for k in range(3):
                                lo[k] = min(lo[k], v[k]); hi[k] = max(hi[k], v[k])
        for c in n.get("children", []):
            walk(c, m)

    ident = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
    for r in g["scenes"][g.get("scene", 0)]["nodes"]:
        walk(r, ident)
    return lo, hi
