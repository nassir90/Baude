"""Android launcher and status bar artwork against the shared originals."""
from pathlib import Path
from xml.etree import ElementTree as xml

root = Path(__file__).resolve().parents[1]
res = root / "android/res"
apps = root / "schema/icons/apps"
a = "{http://schemas.android.com/apk/res/android}"
app = xml.parse(root / "android/AndroidManifest.xml").find("application")
assert app.get(a+"label") == "Baude"
assert app.get(a+"roundIcon") == app.get(a+"icon") == "@mipmap/ic_launcher"
tile, *paths = xml.parse(apps / "baude.svg").getroot()
glyph = xml.parse(apps / "baude-notification.svg").getroot()[0]
icon = xml.parse(res / "mipmap-anydpi-v26/ic_launcher.xml")
assert icon.find("background").get(a+"drawable") == "@color/brand"
assert xml.parse(res / "values/app.xml").find("color[@name='brand']").text.lower() == tile.get("fill")

def layer(name, width, offset, shapes):
    vector = xml.parse(res / "drawable" / (name+".xml")).getroot()
    for axis, side in zip("XY", ("Width", "Height")):
        assert float(vector.get(a+"viewport"+side)) == width
        if offset:
            assert float(vector[0].get(a+"translate"+axis)) == offset
    drawn = list(vector.iter("path"))
    assert [p.get(a+"pathData") for p in drawn] == [p.get("d") for p in shapes]
    for path, source in zip(drawn, shapes):
        for attr, prop in (("fill", "fillColor"), ("stroke", "strokeColor")):
            colour = source.get(attr)
            if colour and colour != "none":
                rgb = colour[1:].lower()
                if len(rgb) == 3:
                    rgb = "".join(c*2 for c in rgb)
                assert path.get(a+prop).lower() == "#ff"+rgb
        if source.get("stroke"):
            assert path.get(a+"strokeWidth") == source.get("stroke-width")
            assert path.get(a+"strokeLineCap") == source.get("stroke-linecap")
            assert path.get(a+"strokeLineJoin") == source.get("stroke-linejoin")
    if shapes == [glyph]:
        assert drawn[0].get(a+"fillType") == "evenOdd"

box = float(tile.get("width")) * 108 / 72
mono = box * 20 / 84
for kind, width, base, shapes in (("foreground", box, 128, paths), ("monochrome", mono, 24, [glyph])):
    layer(icon.find(kind).get(a+"drawable").split("/")[1], width, (width-base)/2, shapes)
layer("told", 24, 0, [glyph])
