#!/usr/bin/env python3
"""Compare 2x, 1100x720 pt macOS GPUI snapshots from the same fixtures.

Run 'python3 verify-previews.py BASE HEAD [FALLBACK_BASE FALLBACK_HEAD]' with two filename prefixes.
Requires ffmpeg. See preview-stripes.py for the linked pictures. Use the same
two small badges, missing local image, mixed gallery and tree scenes on both builds.
"""
import subprocess
import sys


def pixels(prefix, name, x, y, w, h):
    data = subprocess.check_output([
        'ffmpeg', '-v', 'error', '-threads', '1', '-i', f'{prefix}-{name}.png',
        '-vf', f'crop={w}:{h}:{x}:{y}', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-'
    ])
    assert len(data) == w * h * 3, name
    return list(zip(*[iter(data)] * 3))


def bounds(frame, width, colour):
    points = [(i % width, i // width) for i, rgb in enumerate(frame) if colour(*rgb)]
    assert len(points) > 400, 'missing coloured region'
    return tuple((min(axis), max(axis)) for axis in zip(*points))


def stripes(r, g, b):
    return r > 190 and g < 95 and b < 90


def cyan(r, g, b):
    return r < 65 and g > 155 and b > 165


def check(prefix):
    for name, axis in [('banner', 0), ('portrait', 1)]:
        tile = pixels(prefix, name, 575, 140, 1030, 445)
        lo, hi = bounds(tile, 1030, stripes)[axis]
        left, right = bounds(tile, 1030, cyan)[axis]
        ends = left - lo, hi - right
        assert min(ends) > 60 and abs(ends[0] - ends[1]) <= 5, (name, ends)
        print(name, ends)
    for name, rect, colour in [
        ('badges', (580, 146, 600, 60), lambda r, g, b: r < 50 and g > 110 and b < 150),
        ('badges', (580, 208, 600, 60), lambda r, g, b: r < 50 and g > 110 and b < 150),
        ('mixed', (1580, 300, 565, 230), cyan),
        ('mixed', (1580, 532, 565, 150), cyan),
    ]:
        yield bounds(pixels(prefix, name, *rect), rect[2], colour)
    # The second row's broken PNG must leave an actual icon (not a blank square).
    icon = pixels(prefix, 'tree3', 1614, 374, 40, 40)
    ink = sum(r > 80 for r, _, _ in icon)
    assert ink > 40, 'missing tree icon'
    assert max(r for r, _, _ in icon) >= 230, 'tree icon lost foreground ink'
    yield bounds(icon, 40, lambda r, g, b: r > 80)


base, head = sys.argv[1:3]
# The absent file is separate from the deliberately corrupt PNG fixture.
assert pixels(base, 'missing', 560, 132, 520, 190) == pixels(head, 'missing', 560, 132, 520, 190), 'inline alt changed'
before, after = list(check(base)), list(check(head))
print('badge and justified row bounds', before, after)
for a, b in zip(before, after):
    assert all(abs(m-n) <= 2 for u, v in zip(a, b) for m, n in zip(u, v)), (a, b)

# Additional paired fixtures exercise the actual Inbox and Files render paths.
if len(sys.argv) == 5:
    old, new = sys.argv[3:]
    for scene, rect in [
        ('fold', (1848, 205, 76, 80)),
        ('fold', (2008, 205, 76, 80)),
        ('inbox', (566, 458, 640, 78)),
        ('offline', (566, 458, 640, 78)),
        ('mixed', (1596, 319, 202, 190)),
        ('mixed', (1824, 319, 202, 190)),
    ]:
        expected = pixels(old, scene, *rect)
        assert sum(r > 100 for r, _, _ in expected) > 250, ('empty baseline', scene)
        assert pixels(new, scene, *rect) == expected, (scene, rect, 'fallback changed')
    for colour in [stripes, cyan]:
        def region(prefix):
            return bounds(pixels(prefix, 'step', 1580, 532, 565, 150), 565, colour)
        for u, v in zip(region(old), region(new)):
            assert all(abs(a-b) <= 2 for a, b in zip(u, v)), 'cached fallback changed'
    print('Inline Inbox text, gallery icons and cross-bucket picture verified')
