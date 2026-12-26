"""PLAN.json ([[codepoint, name, svg path, part]…]) OUT.ttf: every SVG as a glyph a whole em square, one colour. `part` is all of it, or "strong" or
"faint": what's drawn in full, and what's drawn through."""
import json, re, sys, math
import xml.etree.ElementTree as ET
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import RecordingPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.misc.transform import Transform
from fontTools.svgLib.path import parse_path
from fontTools.svgLib.path.shapes import PathBuilder
import pathops

EM = 2048
def num(s, d=0.0):
    m = re.match(r'\s*(-?[\d.]+(?:e-?\d+)?)', s or '')
    return float(m[1]) if m else d
def transform(s):
    t = Transform()
    for name, a in re.findall(r'(\w+)\(([^)]*)\)', s or ''):
        v = [float(x) for x in re.findall(r'-?[\d.]+(?:e-?\d+)?', a)]
        if name == 'translate': t = t.translate(*v)
        elif name == 'scale': t = t.scale(*v)
        elif name == 'matrix': t = t.transform(v)
        elif name == 'rotate':
            if len(v) == 3: t = t.translate(v[1], v[2]).rotate(math.radians(v[0])).translate(-v[1], -v[2])
            else: t = t.rotate(math.radians(v[0]))
        else: raise SystemExit(f'transform {name}')
    return t
def look(el, up):
    st = dict(up)
    css = dict(p.split(':', 1) for p in (el.get('style') or '').split(';') if ':' in p)
    for k in ('fill', 'stroke', 'stroke-width', 'stroke-linecap', 'stroke-linejoin', 'fill-rule', 'opacity', 'fill-opacity', 'display'):
        v = css.get(k, el.get(k))
        if v is not None: st[k] = v.strip()
    return st
def shapes(el, t, st, out, part=''):
    tag = el.tag.split('}')[-1]
    if tag in ('defs', 'title', 'desc', 'metadata', 'clipPath', 'mask', 'style', 'namedview'): return
    st = look(el, st)
    if st.get('display') == 'none': return
    t = t.transform(transform(el.get('transform')))
    d = None
    if tag == 'path': d = el.get('d')
    elif tag in ('rect', 'circle', 'ellipse', 'polygon', 'polyline', 'line'):
        el = ET.Element(el.tag, {k: v for k, v in el.attrib.items() if k != 'transform'}); b = PathBuilder(); b.add_path_from_element(el); d = b.paths[0] if b.paths else None
    faint = min(num(st.get('opacity'), 1), num(st.get('fill-opacity'), 1)) < 1
    if d and (not part or faint == (part == 'faint')):
        path = pathops.Path()
        rec = RecordingPen(); parse_path(d, rec)
        pen = TransformPen(path.getPen(glyphSet=None), t)
        for op, a in rec.value:
            getattr(pen, op)(*a)
        path.fillType = pathops.FillType.EVEN_ODD if st.get('fill-rule') == 'evenodd' else pathops.FillType.WINDING
        if st.get('fill', '#000') != 'none': out.append(path)
        if st.get('stroke', 'none') != 'none' and num(st.get('stroke-width'), 1) > 0:
            line = pathops.Path(path)
            caps = dict(butt=pathops.LineCap.BUTT_CAP, round=pathops.LineCap.ROUND_CAP, square=pathops.LineCap.SQUARE_CAP)
            joins = dict(miter=pathops.LineJoin.MITER_JOIN, round=pathops.LineJoin.ROUND_JOIN, bevel=pathops.LineJoin.BEVEL_JOIN)
            line.stroke(num(st.get('stroke-width'), 1) * math.sqrt(abs(t[0] * t[3] - t[1] * t[2])), caps[st.get('stroke-linecap', 'butt')], joins[st.get('stroke-linejoin', 'miter')], 4)
            line.convertConicsToQuads()
            out.append(line)
    for k in el: shapes(k, t, st, out, part)

glyphs, cmap, widths = {}, {}, {}
def blank():
    return TTGlyphPen(None).glyph()
order = ['.notdef', 'space']
glyphs['.notdef'] = glyphs['space'] = blank()
widths['.notdef'] = widths['space'] = (EM, 0)
cmap[32] = 'space'
for code, name, path, part in json.load(open(sys.argv[1])):
    root = ET.parse(path).getroot()
    box = [float(x) for x in re.split(r'[ ,]+', (root.get('viewBox') or f"0 0 {num(root.get('width'), 16)} {num(root.get('height'), 16)}").strip())]
    s = EM / max(box[2], box[3])
    at = Transform(s, 0, 0, -s, (EM - box[2] * s) / 2 - box[0] * s, EM - (EM - box[3] * s) / 2 + box[1] * s)
    out = []
    shapes(root, at, {}, out, part)
    acc = None
    for p in out:
        p.convertConicsToQuads()
        acc = pathops.op(p, pathops.Path(), pathops.PathOp.UNION, fix_winding=False) if acc is None else pathops.op(acc, p, pathops.PathOp.UNION, fix_winding=False)
        acc.convertConicsToQuads()
        # (what it gives is even-odd, and says it isn't: a hole would be filled)
        acc.fillType = pathops.FillType.EVEN_ODD
    pen = TTGlyphPen(None)
    if acc is not None:
        # (what's drawn past the picture's edges isn't seen of an SVG, and would be of a letter: some have another picture under their own)
        x, y, right, top = acc.bounds
        if min(x, y) < -EM / 16 or max(right, top) > EM * 17 / 16:
            frame = pathops.Path(); edge = frame.getPen()
            edge.moveTo((0, 0)); edge.lineTo((0, EM)); edge.lineTo((EM, EM)); edge.lineTo((EM, 0)); edge.closePath()
            acc = pathops.op(acc, frame, pathops.PathOp.INTERSECTION, fix_winding=False)
            acc.convertConicsToQuads()
        acc.simplify(fix_winding=True)
        acc.convertConicsToQuads()
        acc.draw(Cu2QuPen(pen, 1.0, reverse_direction=True))
    order.append(name); glyphs[name] = pen.glyph(); cmap[code] = name
for n in order:
    g = glyphs[n]
    if n not in widths:
        g.recalcBounds(None) if g.numberOfContours else None
        widths[n] = (EM, getattr(g, 'xMin', 0) or 0)
fb = FontBuilder(EM, isTTF=True)
fb.setupGlyphOrder(order); fb.setupCharacterMap(cmap); fb.setupGlyf(glyphs); fb.setupHorizontalMetrics(widths)
fb.setupHorizontalHeader(ascent=EM, descent=0, lineGap=0)
fb.setupNameTable(dict(familyName='Baude Icons', styleName='Regular', uniqueFontIdentifier='BaudeIcons-1', fullName='Baude Icons', psName='BaudeIcons', version='Version 1.0'))
fb.setupOS2(sTypoAscender=EM, sTypoDescender=0, sTypoLineGap=0, usWinAscent=EM, usWinDescent=0, sxHeight=EM, sCapHeight=EM)
fb.setupPost()
fb.font['head'].created = fb.font['head'].modified = 3849984000
fb.save(sys.argv[2])
