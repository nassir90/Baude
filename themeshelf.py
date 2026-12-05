"""themeshelf — a theme's shelf presents as the desktop draws them (themeskin's side panel switcher), as the phone's
Skin.kt Present draws them: one of skin.json's shelf.presents (a picture of a present, rendered in 3D), and on its front
face a label (a square of white paper, its top right corner folded over, a shadow under it) with a page's icon standing
off it, each layer mapped in perspective onto shelf.faces' plate (its four corners in the picture) and moved toward
the eye by its out. Drawn once by GSK's GL renderer for each present and icon into the package's cache folder."""
import os

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gsk", "4.0")
gi.require_version("Graphene", "1.0")
from gi.repository import Gdk, Graphene, Gsk, Gtk  # noqa: E402

from baudelib import atomicfile  # noqa: E402

S = 100.0  # (the plate's own square, as the phone's: 0 to S)


def homography(src, dst):
    """The 3×3 projective map (row-major) taking four points src to four points dst."""
    rows, rhs = [], []
    for (x, y), (u, v) in zip(src, dst):
        rows.append([x, y, 1, 0, 0, 0, -u * x, -u * y])
        rhs.append(u)
        rows.append([0, 0, 0, x, y, 1, -v * x, -v * y])
        rhs.append(v)
    n = 8
    a = [r + [b] for r, b in zip(rows, rhs)]
    for c in range(n):  # (Gauss-Jordan, partial pivoting)
        p = max(range(c, n), key=lambda r: abs(a[r][c]))
        a[c], a[p] = a[p], a[c]
        for r in range(n):
            if r != c and a[c][c]:
                f = a[r][c] / a[c][c]
                a[r] = [x - f * y for x, y in zip(a[r], a[c])]
    h = [a[i][n] / a[i][i] for i in range(n)] + [1.0]
    return h


def _matrix(h):
    """The homography as GSK's 4×4 (it takes a point as a row, times the matrix)."""
    m = Graphene.Matrix()
    m.init_from_float([h[0], h[3], 0, h[6], h[1], h[4], 0, h[7], 0, 0, 1, 0, h[2], h[5], 0, h[8]])
    return Gsk.Transform.new().matrix(m)


def _rgba(r, g, b, a=1.0):
    c = Gdk.RGBA()
    c.red, c.green, c.blue, c.alpha = r, g, b, a
    return c


def _sheet(fold):
    b = Gsk.PathBuilder.new()
    b.move_to(0, 0)
    b.line_to(S - fold, 0)
    b.line_to(S, fold)
    b.line_to(S, S)
    b.line_to(0, S)
    b.close()
    return b.to_path()


def _tri(points):
    b = Gsk.PathBuilder.new()
    b.move_to(*points[0])
    for p in points[1:]:
        b.line_to(*p)
    b.close()
    return b.to_path()


def picture(present_path, face, icon_name, ink, out_path, display=None):
    """present_path's picture with icon_name's label on its face (face: shelf.faces' {plate, out}) in ink (r, g, b),
    saved as out_path (once): out_path, or None if it couldn't be drawn (the present alone is drawn instead)."""
    if os.path.exists(out_path):
        return out_path
    display = display or Gdk.Display.get_default()
    try:
        tex = Gdk.Texture.new_from_filename(present_path)
    except Exception:  # noqa: BLE001
        return None
    w, h = tex.get_width(), tex.get_height()
    snap = Gtk.Snapshot()
    snap.append_texture(tex, Graphene.Rect().init(0, 0, w, h))
    plate = (face or {}).get("plate")
    paintable = Gtk.IconTheme.get_for_display(display).lookup_icon(icon_name, None, 64, 2, Gtk.TextDirection.NONE, 0) \
        if icon_name else None
    if plate and len(plate) == 4 and paintable is not None:
        dst = [(p[0] * w, p[1] * h) for p in plate]
        out = (face.get("out") or [0, 0])
        ox, oy = out[0] * w, out[1] * h
        t = _matrix(homography([(0, 0), (S, 0), (S, S), (0, S)], dst))

        def layer(k, draw):
            snap.save()
            snap.translate(Graphene.Point().init(ox * k, oy * k))
            snap.transform(t)
            draw()
            snap.restore()
        fold = S * 0.26
        sheet = _sheet(fold)
        bounds = Graphene.Rect().init(0, 0, S, S)
        layer(0.12, lambda: snap.append_fill(sheet, Gsk.FillRule.WINDING, _rgba(0, 0, 0, 0.25)))

        def paper():
            snap.push_fill(sheet, Gsk.FillRule.WINDING)
            snap.append_linear_gradient(bounds, Graphene.Point().init(0, 0), Graphene.Point().init(S, S),
                                        _stops(
                                        [(0.0, _rgba(1, 0.996, 0.98)), (1.0, _rgba(0.937, 0.918, 0.875))]))
            snap.pop()
            snap.append_stroke(sheet, Gsk.Stroke.new(0.8), _rgba(0, 0, 0, 0.13))
            snap.append_fill(_tri([(S - fold, 0), (S, fold), (S - fold - 4, fold + 4)]), Gsk.FillRule.WINDING,
                             _rgba(0, 0, 0, 0.19))
            flap = _tri([(S - fold, 0), (S, fold), (S - fold, fold)])
            snap.push_fill(flap, Gsk.FillRule.WINDING)
            snap.append_linear_gradient(Graphene.Rect().init(S - fold, 0, fold, fold),
                                        Graphene.Point().init(S - fold, fold), Graphene.Point().init(S - fold / 2, fold / 2),
                                        _stops([(0.0, _rgba(0.863, 0.835, 0.776)), (1.0, _rgba(0.969, 0.953, 0.918))]))
            snap.pop()
            snap.append_stroke(flap, Gsk.Stroke.new(0.8), _rgba(0, 0, 0, 0.15))
        layer(0.3, paper)
        iw = S * 0.76
        at = (S - iw) / 2
        side = _rgba(ink[0] * 0.5, ink[1] * 0.5, ink[2] * 0.5)
        front = _rgba(*ink)

        def icon(colour):
            def draw():
                snap.translate(Graphene.Point().init(at, at))
                paintable.snapshot_symbolic(snap, iw, iw, [colour])
            return draw
        k = 0.3
        while k < 1.2:
            layer(k, icon(side))
            k += 0.15
        layer(1.25, icon(front))
    node = snap.to_node()
    renderer = Gsk.GLRenderer()
    try:
        renderer.realize_for_display(display)
    except Exception:  # noqa: BLE001 (no GL: the present alone)
        return None
    try:
        png = renderer.render_texture(node, Graphene.Rect().init(0, 0, w, h)).save_to_png_bytes().get_data()
    finally:
        renderer.unrealize()
    atomicfile.write(out_path, png, strict=True)
    return out_path


def emblem(base_path, layers, out_path, display=None):
    """base_path's picture with pages' icons put on it, flat (Record's baubles, tags and Advent doors, #462): each
    layer (icon_name, cx, cy, size, (r, g, b, a), degrees turned about its centre) in the picture's pixels, drawn by
    GSK's GL renderer as picture()'s labels and saved as out_path: out_path, or None if it couldn't be drawn."""
    display = display or Gdk.Display.get_default()
    try:
        tex = Gdk.Texture.new_from_filename(base_path)
    except Exception:  # noqa: BLE001
        return None
    w, h = tex.get_width(), tex.get_height()
    snap = Gtk.Snapshot()
    snap.append_texture(tex, Graphene.Rect().init(0, 0, w, h))
    theme = Gtk.IconTheme.get_for_display(display)
    for name, cx, cy, size, colour, turn in layers:
        if not name:
            continue
        paintable = theme.lookup_icon(name, None, 64, 2, Gtk.TextDirection.NONE, 0)
        snap.save()
        snap.translate(Graphene.Point().init(cx, cy))
        if turn:
            snap.rotate(turn)
        snap.translate(Graphene.Point().init(-size / 2, -size / 2))
        paintable.snapshot_symbolic(snap, size, size, [_rgba(*colour)])
        snap.restore()
    renderer = Gsk.GLRenderer()
    try:
        renderer.realize_for_display(display)
    except Exception:  # noqa: BLE001 (no GL: the picture alone)
        return None
    try:
        png = renderer.render_texture(snap.to_node(), Graphene.Rect().init(0, 0, w, h)).save_to_png_bytes().get_data()
    finally:
        renderer.unrealize()
    atomicfile.write(out_path, png, strict=True)
    return out_path


def _stops(pairs):
    out = []
    for offset, colour in pairs:
        s = Gsk.ColorStop()
        s.offset, s.color = offset, colour
        out.append(s)
    return out
