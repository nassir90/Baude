"""Builds Lanterns.baudetheme, the small original theme the app's tests install: a still pond at dusk, three paper
lanterns bobbing over it (a GLSL hook: their glow and their bob), and a cube on the bank for each chat. It shows every
part of a package: a manifest, tokens and colours, a skin, a scene with a model, a hook, a light, a camera and a slot.

    python3 android/tools/themes/sample.py [out.baudetheme]

android/README-themes.md has the format."""
import json
import math
import os
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import glb  # noqa: E402
from geo import box, grid, sphere  # noqa: E402

HOOK = """// A paper lantern: it bobs on its own phase (custom.x) and glows warm, brighter at its middle.
#ifdef VERTEX_STAGE
#define VERTEX_HOOK
void vertexHook(inout Vertex v) {
    v.position.y += sin(uTime * 1.1 + v.custom.x * 6.2831) * 0.12;
}
#else
#define SURFACE_HOOK
void surfaceHook(inout Surface s, Frag f) {
    float band = 1.0 - abs(normalize(f.normal).y);
    s.emissive = vec3(1.0, 0.55, 0.2) * (1.5 + 2.5 * band) * uParams.x;
}
#endif
"""


def build(out):
    B = glb.Builder()
    water = B.material("water", color=[0.03, 0.06, 0.1, 1], roughness=0.15)
    bank = B.material("bank", color=[0.1, 0.16, 0.08, 1], roughness=0.9)
    paper = B.material("lantern", color=[0.9, 0.5, 0.25, 1], roughness=0.7, hook="lantern", params=[1, 0, 0, 0])
    B.node("pond", B.mesh("pond", [(grid(8, 8, 4, 4), water)]))
    B.node("bank", B.mesh("bank", [(grid(30, 30, 2, 2).transformed([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, -0.02, 0, 1]), bank)]))
    lanterns = {"TRANSLATION": [], "_CUSTOM": []}
    for i in range(3):
        a = i * math.tau / 3
        lanterns["TRANSLATION"] += [math.cos(a) * 1.5, 1.4 + 0.2 * i, math.sin(a) * 1.5]
        lanterns["_CUSTOM"] += [i / 3, 0, 0, 0]
    B.node("lanterns", B.mesh("lantern", [(sphere(0.25, 12, 8), paper)]), instances=lanterns)
    for i, col in enumerate([[0.7, 0.2, 0.2, 1], [0.2, 0.5, 0.3, 1]]):
        m = B.material(f"cube-{i}", color=col, roughness=0.6)
        B.node(f"cube{i}", children=[B.node("box", B.mesh(f"cube-{i}", [(box(0.4, 0.4, 0.4), m)]), root=False)])
    stage = {}
    path = os.path.join(os.path.dirname(out) or ".", ".lanterns.glb")
    B.write(path)
    stage["models/pond.glb"] = open(path, "rb").read()
    os.remove(path)
    stage["shaders/lantern.glsl"] = HOOK.encode()
    stage["scene.json"] = json.dumps({
        "models": {"pond": "models/pond.glb"}, "shaders": {"lantern": "shaders/lantern.glsl"},
        "place": [{"model": "pond"}],
        "camera": {"fov": 45, "shots": {"home": {"position": [0, 3, 7], "target": [0, 1, 0]}}},
        "sun": {"direction": [-4, 6, 3], "color": "#9fb0ff", "intensity": 0.6},
        "pointLights": [{"position": [0, 1.6, 0], "color": "#ffa040", "intensity": 2, "distance": 6}],
        "bloom": {"strength": 0.8, "threshold": 1.0}, "exposure": 1.0,
        "physics": {"ground": 0.0, "bounds": [-4, 4, -2, 4]},
        "slots": [{"bind": "chats", "max": 6, "model": "pond", "variants": ["cube0", "cube1"],
                   "layout": {"r0": 4.5, "dr": 0.6, "spacing": 0.7}, "tap": "open",
                   "drag": {"string": {"stretch": 1.2, "force": 30}}}]}, indent=1).encode()
    stage["skin.json"] = json.dumps({"ink": "#f3efe6", "surfaces": {"search": "glass"},
                                     "glass": {"fill": "#99101828", "edge": "#22ffffff", "radius": 12}}).encode()
    tokens = {"sets": {}, "modifiers": {"theme": {"contexts": {"light": [], "dark": [{"libadwaita": {"$type": "color",
              "accent_bg_color": {"$value": {"colorSpace": "srgb", "components": [0.85, 0.45, 0.2]}}}}]}}}}
    stage["tokens.json"] = json.dumps(tokens).encode()
    stage["colours.json"] = json.dumps({"light": {}, "dark": {"libadwaita.accent_bg_color": "#d97333"}}).encode()
    stage["manifest.json"] = json.dumps({"format": 1, "name": "Lanterns", "title": "Lanterns", "version": "1",
                                         "tokens": "tokens.json", "colours": "colours.json", "skin": "skin.json",
                                         "scene": "scene.json", "credits": []}, indent=1).encode()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name in sorted(stage):
            info = zipfile.ZipInfo(name, (2025, 1, 1, 0, 0, 0))
            z.writestr(info, stage[name], zipfile.ZIP_DEFLATED)


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "..", "..", "app", "src", "test", "resources",
                                                             "themes", "Lanterns.baudetheme")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    build(out)
    print(out, os.path.getsize(out), "bytes")
