"""themeskin — a theme package's skin (skin.json, android/README-themes.md) drawn by the desktop apps, as the phone
draws its surfaces, mapped onto the desktop's:
  - the sidebar's chats as cards by what's in them (skin.json's cards): a Bot on a greeting card, a chat with sub-chats
    on a postcard (its sub-chats down the one card), three or more on a ruled letter, a chat on its own on a short
    card (note, tag, kraft, ticket, airmail, evergreen: picked by its id, so it keeps it); folder names as titles in
    the skin's font, white over the scene; the sidebar's top (New session, Open folder, the Inbox, the search) on
    glass;
  - the Inbox's asks as postcards;
  - the side panel's pages as presents on a wooden shelf (skin.json's shelf), each page's icon on a folded paper
    label on its present's front;
  - with a scene behind the window (themescene): the frame and sidebar see-through, the window's bar's words white
    over it, the inside on glass, or left clear over the stage while the chat's empty, its composer on glass.
One CssProvider at USER priority over themelook's (its colours), and a few pictures drawn once into the package's
cache folder (stamps, labels). None of it's made while no package with a skin is drawn."""
import math
import os
import zlib

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Gtk  # noqa: E402

PRIORITY = Gtk.STYLE_PROVIDER_PRIORITY_USER + 10
LEAF = ["note", "tag", "kraft", "ticket", "airmail", "evergreen"]
_state = {"provider": None, "pkg": None, "skin": None}


def rgba(value, fallback):
    """A skin's colour: #rrggbb, or #aarrggbb as the phone's (Android's) are: as CSS's rgba(), else fallback."""
    if isinstance(value, str) and value.startswith("#"):
        h = value[1:]
        try:
            if len(h) == 8:
                a, r, g, b = (int(h[i:i + 2], 16) for i in (0, 2, 4, 6))
                return f"rgba({r},{g},{b},{a / 255:.3f})"
            if len(h) == 6:
                r, g, b = (int(h[i:i + 2], 16) for i in (0, 2, 4))
                return f"rgb({r},{g},{b})"
        except ValueError:
            pass
    return fallback


def _rgb_tuple(value, fallback):
    css = value if isinstance(value, str) and value.startswith("rgb") else rgba(value, None)
    if css is None:
        return fallback
    nums = [float(x) for x in css[css.index("(") + 1:-1].split(",")]
    return tuple(n / 255 for n in nums[:3]) + ((nums[3],) if len(nums) == 4 else (1.0,))


def _luminance(rgb):
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb[:3]]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def readable(fg, bg, ink, ratio=4.5):
    """fg (a link's colour: #hex) as it reads on bg (a card's paper): itself if it's ratio:1 against it (WCAG's for
    text), else moved toward ink (the paper's own text colour) only as far as that takes; as CSS. A theme's gold link on
    its cream postcard was all but invisible (BaudeInternal#470)."""
    f, b, k = _rgb_tuple(fg, (1, 0.83, 0.42, 1)), _rgb_tuple(bg, (1, 1, 1, 1)), _rgb_tuple(ink, (0, 0, 0, 1))
    lb = _luminance(b)
    for step in range(11):
        t = step / 10
        c = tuple(f[i] + (k[i] - f[i]) * t for i in range(3))
        lc = _luminance(c)
        if (max(lc, lb) + 0.05) / (min(lc, lb) + 0.05) >= ratio:
            return "rgb({},{},{})".format(*(round(x * 255) for x in c))
    return rgba(ink, "black")


def on_paper(card, ink):
    """CSS for what a form puts on a paper card (card: its selector): its setting rows' list drawn on the paper, a
    hairline round it, their text in the paper's ink, an entry a light field on it; not the theme's own card colour,
    dark under a dark theme, its labels in the paper's dark ink on it (BaudeInternal#450). Popovers opened from the
    card (Choice menus, Route to…, Dismiss) stay in the theme's popover palette."""
    tint = f"alpha({ink}, 0.06)"
    return f"""{card} list.boxed-list {{ background-color: {tint}; box-shadow: inset 0 0 0 1px alpha({ink}, 0.16); }}
{card} list.boxed-list > row {{ background-color: transparent; color: {ink}; }}
{card} list.boxed-list > row label {{ color: {ink}; }}
{card} list.boxed-list > row:hover {{ background-color: alpha({ink}, 0.05); }}
{card} entry, {card} spinbutton {{ background-color: rgba(255,255,255,0.55); color: {ink};
  box-shadow: inset 0 0 0 1px alpha({ink}, 0.18); }}
{card} entry text, {card} spinbutton text {{ color: {ink}; }}
{card} dropdown > button {{ color: {ink}; background-color: alpha({ink}, 0.08); }}
{card} popover, {card} popover label, {card} popover text,
{card} list.boxed-list > row popover label, {card} list.boxed-list > row popover text {{ color: @popover_fg_color; }}
{card} popover .dim-label {{ color: @popover_fg_color; opacity: 0.6; }}
{card} popover button:not(.suggested-action) {{ color: @popover_fg_color; background-color: transparent; }}
{card} popover entry, {card} popover entry text {{ color: @popover_fg_color;
  background-color: alpha(@popover_fg_color, 0.08); box-shadow: none; }}"""


def active():
    return _state["skin"] is not None


def skin():
    return _state["skin"]


def apply(pkg):
    """pkg's skin drawn in every window here (None, or one without a skin: Baude's own surfaces again)."""
    display = Gdk.Display.get_default()
    if display is None:
        return
    sk = (pkg.skin if pkg is not None else None) or None
    _state["pkg"], _state["skin"] = (pkg, sk) if sk is not None or (pkg is not None and pkg.scene) else (None, None)
    if _state["pkg"] is None:
        if _state["provider"] is not None:
            Gtk.StyleContext.remove_provider_for_display(display, _state["provider"])
            _state["provider"] = None
    else:
        if _state["provider"] is None:
            _state["provider"] = Gtk.CssProvider()
            Gtk.StyleContext.add_provider_for_display(display, _state["provider"], PRIORITY)
        _state["provider"].load_from_string(css(pkg))
    for win in Gtk.Window.list_toplevels():
        if (sb := getattr(win, "sidebar", None)) is not None and hasattr(sb, "list"):
            sb.card_kinds = {}  # (another skin's cards: none kept)
            dress_sidebar(sb)
        if (panel := getattr(win, "panel", None)) is not None and hasattr(panel, "switcher"):
            dress_shelf(panel.switcher)
        if (socks := getattr(win, "right_switcher", None)) is not None and (kind := record_shelf()) is not None:
            dress_shelf(socks, kind)  # (Record's Meta, Files and Git, #462)


# ---- the sidebar

def card_for(sk, key, kids, bot):
    """The card a chat's drawn on (skin.json's cards): by whether it's a Bot and how many sub-chats it has."""
    cards = sk.get("cards") or {}
    if bot:
        return cards.get("bot", "greeting")
    if kids >= 3:
        return cards.get("big", "letter")
    if kids > 0:
        return cards.get("group", "postcard")
    leaf = cards.get("leaf") or LEAF
    return leaf[zlib.crc32((key or "").encode()) % len(leaf)]


KINDS = LEAF + ["greeting", "postcard", "letter", "blob"]  # (the card looks drawn here; another's left as Baude's own)
TINTS = 8  # (a blob card's tints, at most: skin.json's blob.tints)
CARD_CLASSES = ["skin-card", "card-top", "card-bottom", "skin-folder", "skin-glass", "skin-blob"] + \
    [f"card-{k}" for k in KINDS] + [f"blob-tint-{i}" for i in range(TINTS)]


# ---- a Bot's own card (BaudeInternal#455, a mockup behind BAUDE_BOT_CARD_VARIETY). a: its paper, trim and ornament
# picked from the skin's set (cards.botLooks, else BOT_LOOKS) by a stable hash of its id, so it keeps them; b: the
# same, its trim and ornament in its picture's dominant colour

BOT_LOOKS = {"paper": ["greeting", "evergreen", "postcard", "kraft"], "trim": ["rule", "ribbon", "stamp"],
             "ornament": ["bauble", "holly", "star", "none"]}


def cards_bot(sk):
    return (sk.get("cards") or {}).get("bot", "greeting")


def variety():
    v = os.environ.get("BAUDE_BOT_CARD_VARIETY", "").strip().lower()
    return v if v in ("a", "b") else None


def bot_look(sk, info):
    """A Bot's card look ({paper, trim, ornament, accent, cls}) by a stable hash of its id, or None (variety off)."""
    v = variety()
    if v is None:
        return None
    looks = {**BOT_LOOKS, **((sk.get("cards") or {}).get("botLooks") or {})}
    h = zlib.crc32((info.get("id") or "").encode())
    pick = {}
    for part in ("paper", "trim", "ornament"):
        pick[part] = looks[part][h % len(looks[part])]
        h //= len(looks[part])
    pick["accent"] = picture_accent(info) if v == "b" else None
    pick["cls"] = f"botcard-{pick['paper']}-{pick['trim']}-{pick['ornament']}-{(pick['accent'] or 'theme').lstrip('#')}"
    _state.setdefault("bot_looks", {})[pick["cls"]] = pick
    return pick


def picture_accent(info):
    """The dominant colour of a Bot's picture (as kept once fetched: sessionlist.BOT_PICTURES), #rrggbb; else None."""
    import sessionlist
    tex = sessionlist.BOT_PICTURES.get((info.get("id"), (info.get("bot") or {}).get("picture")))
    return dominant(tex) if tex is not None else None


def dominant(tex):
    """A texture's dominant colour: its pixels in coarse bins, each weighted by how coloured it is (greys, near-white
    and near-black count for little), the heaviest bin's mean, kept mid-dark and saturated enough to read as a trim."""
    import colorsys
    gi.require_version("GdkPixbuf", "2.0")
    from gi.repository import GdkPixbuf
    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
    loader.write(tex.save_to_png_bytes().get_data())
    loader.close()
    pb = loader.get_pixbuf().scale_simple(32, 32, GdkPixbuf.InterpType.BILINEAR)
    px, n, stride = pb.get_pixels(), pb.get_n_channels(), pb.get_rowstride()
    bins = {}
    for y in range(32):
        for x in range(32):
            i = y * stride + x * n
            if n == 4 and px[i + 3] < 128:
                continue
            r, g, b = px[i] / 255, px[i + 1] / 255, px[i + 2] / 255
            _h, li, sat = colorsys.rgb_to_hls(r, g, b)
            w = 0.05 + sat * (1 - abs(2 * li - 1))
            acc = bins.setdefault((int(r * 6), int(g * 6), int(b * 6)), [0, 0, 0, 0])
            acc[0] += w
            acc[1] += r * w
            acc[2] += g * w
            acc[3] += b * w
    if not bins:
        return None
    w, r, g, b = max(bins.values(), key=lambda a: a[0])
    h, li, sat = colorsys.rgb_to_hls(r / w, g / w, b / w)
    r, g, b = colorsys.hls_to_rgb(h, min(max(li, 0.3), 0.5), max(sat, 0.45))
    return "#{:02x}{:02x}{:02x}".format(*(round(c * 255) for c in (r, g, b)))


def _bot_rules():
    """Each Bot look in use, as CSS over its paper's card (a provider over the skin's)."""
    looks, pkg, display = _state.get("bot_looks") or {}, _state["pkg"], Gdk.Display.get_default()
    if not looks or pkg is None or display is None:
        return
    if _state.get("bots") is None:
        _state["bots"] = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(display, _state["bots"], PRIORITY + 1)
    _state["bots"].load_from_string("\n".join(bot_css(pkg, look) for look in looks.values()))


def bot_css(pkg, look):
    """A Bot look's card pieces: its trim (a gold rule inset round it, a ribbon down it with a bow on top, or a stamp
    and a perforated rule) and its ornament (a bauble hung from its top, a sprig of holly, a star) over its paper."""
    sk = pkg.skin or {}
    R = ".session-sidebar list.navigation-sidebar > row"
    paper, trim, orn = look["paper"], look["trim"], look["ornament"]
    pc = sk.get("postcard") or {}
    gold_hex, red_hex = sk.get("gold") or "#ffd36b", pc.get("stamp") or "#c8261d"
    dark = paper in ("greeting", "evergreen")
    accent = look["accent"] or (gold_hex if dark and trim == "ribbon" else red_hex)
    orn_colour = look["accent"] or (gold_hex if dark else red_hex)
    pics = _bot_pictures(pkg, accent, orn_colour)
    texture = pkg.file((sk.get(paper if paper in ("greeting", "evergreen", "kraft") else "postcard") or {}).get("texture"))
    gold, acc = rgba(gold_hex, "rgb(255,211,107)"), rgba(accent, "rgb(200,38,29)")
    tex_size = "auto"
    if texture:  # (its own size, said: "auto" among the other layers' sizes ran past the card under GSK's cairo)
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        _fmt, tw, th = GdkPixbuf.Pixbuf.get_file_info(texture)
        tex_size = f"{tw}px {th}px" if tw and th else "auto"

    def layers(top, bottom):
        out = []
        if orn != "none" and top:
            out.append((_url(pics[orn]), {"bauble": "calc(100% - 46px) 0", "holly": "calc(100% - 44px) 4px",
                                          "star": "calc(100% - 46px) 6px"}[orn],
                        {"bauble": "18px 32px", "holly": "24px 20px", "star": "20px 20px"}[orn], "no-repeat"))
        if trim == "stamp":
            if top:
                out.append((_url(pics["stamp"]), "calc(100% - 4px) 2px", "34px 34px", "no-repeat"))
            out.append((_url(pics["perforation"]), "calc(100% - 40px) 0", "1px 6px", "repeat-y"))
        elif trim == "ribbon":
            if top:
                out.append((_url(pics["bow"]), "calc(100% - 4px) 0", "38px 26px", "no-repeat"))
            out.append((f"linear-gradient(to right, rgba(0,0,0,0.25) 0, rgba(0,0,0,0.25) 1px, {acc} 1px, {acc} 9px, "
                        f"rgba(0,0,0,0.25) 9px)", "calc(100% - 18px) 0", "10px 100%", "no-repeat"))
        else:  # (rule)
            line = f"linear-gradient({gold}, {gold})"
            y0 = "4px" if top else "0"
            h = ("calc(100% - 8px)" if top else "calc(100% - 4px)") if bottom else "100%"
            out += [(line, f"4px {y0}", f"1px {h}", "no-repeat"), (line, f"calc(100% - 4px) {y0}", f"1px {h}", "no-repeat")]
            if top:
                out.append((line, "4px 4px", "calc(100% - 8px) 1px", "no-repeat"))
            if bottom:
                out.append((line, "4px calc(100% - 4px)", "calc(100% - 8px) 1px", "no-repeat"))
        if texture:
            out.append((_url(texture), "0 0", tex_size, "repeat"))
        return out

    rules = []
    for sel, top, bottom in (("", False, False), (".card-top", True, False), (".card-bottom", False, True),
                             (".card-top.card-bottom", True, True)):
        ls = layers(top, bottom)
        rules.append(f"{R}.{look['cls']}{sel} {{ padding-right: 66px;"
                     f" background-image: {', '.join(x[0] for x in ls) or 'none'};"
                     f" background-position: {', '.join(x[1] for x in ls) or '0 0'};"
                     f" background-size: {', '.join(x[2] for x in ls) or 'auto'};"
                     f" background-repeat: {', '.join(x[3] for x in ls) or 'repeat'}; }}")
    return "\n".join(rules)


def _bot_pictures(pkg, accent, orn_colour):
    """The trim's and ornament's pictures in these colours, drawn once into the package's cache folder: {name: path}."""
    import cairo
    sk = pkg.skin or {}
    pc = sk.get("postcard") or {}
    where = os.path.join(pkg.dir, ".desktop")
    os.makedirs(where, exist_ok=True)
    a, o = _rgb_tuple(accent, (0.78, 0.15, 0.11, 1)), _rgb_tuple(orn_colour, (1, 0.83, 0.42, 1))
    gold = _rgb_tuple(sk.get("gold"), (1, 0.83, 0.42, 1))
    out = {"perforation": _pictures(pkg)["perforation"]}

    def make(name, w, h, draw):
        path = os.path.join(where, name + ".png")
        if not os.path.exists(path):
            surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, w * 2, h * 2)
            cr = cairo.Context(surf)
            cr.scale(2, 2)
            draw(cr)
            surf.write_to_png(path + ".new")
            os.replace(path + ".new", path)
        return path

    ta, to = accent.lstrip("#"), orn_colour.lstrip("#")
    out["stamp"] = make(f"botstamp-{ta}", 34, 34, lambda cr: _draw_stamp(
        cr, a, _rgb_tuple(pc.get("stampInk"), (1, 0.91, 0.69, 1)), _rgb_tuple(pc.get("paper"), (0.96, 0.93, 0.86, 1)),
        _rgb_tuple(pc.get("postmark"), (0.16, 0.16, 0.63, 0.4)), True))

    def bow(cr):
        dk = tuple(c * 0.7 for c in a[:3])
        for side in (-1, 1):  # (two loops and two tails, a knot over them)
            cr.move_to(19, 9)
            cr.curve_to(19 + side * 6, 0, 19 + side * 17, 1, 19 + side * 15, 9)
            cr.curve_to(19 + side * 14, 15, 19 + side * 6, 14, 19, 9)
            cr.set_source_rgba(*a[:3], 1)
            cr.fill_preserve()
            cr.set_source_rgba(*dk, 1)
            cr.set_line_width(0.8)
            cr.stroke()
            cr.move_to(19, 10)
            cr.line_to(19 + side * 7, 25)
            cr.line_to(19 + side * 3, 23)
            cr.line_to(19 + side * 1, 25)
            cr.close_path()
            cr.set_source_rgba(*a[:3], 1)
            cr.fill()
        cr.arc(19, 9.5, 3.2, 0, 2 * math.pi)
        cr.set_source_rgba(*dk, 1)
        cr.fill()
    out["bow"] = make(f"bow-{ta}", 38, 26, bow)

    def bauble(cr):
        cr.set_source_rgba(*gold[:3], 0.9)
        cr.set_line_width(0.8)
        cr.move_to(9, 0)
        cr.line_to(9, 10)
        cr.stroke()
        cr.rectangle(6.5, 9, 5, 3.5)
        cr.fill()
        g = cairo.RadialGradient(6.5, 17, 1, 9, 21, 9)
        g.add_color_stop_rgba(0, min(o[0] + 0.45, 1), min(o[1] + 0.45, 1), min(o[2] + 0.45, 1), 1)
        g.add_color_stop_rgba(1, o[0] * 0.6, o[1] * 0.6, o[2] * 0.6, 1)
        cr.arc(9, 21.5, 8, 0, 2 * math.pi)
        cr.set_source(g)
        cr.fill()
    out["bauble"] = make(f"bauble-{to}", 18, 32, bauble)

    def holly(cr):
        cr.set_source_rgba(0.12, 0.42, 0.22, 1)
        for cx, cy, turn in ((8, 9, -0.5), (16, 9, 0.5)):
            cr.save()
            cr.translate(cx, cy)
            cr.rotate(turn)
            cr.move_to(-7, 0)
            for k in range(4):  # (a holly leaf's points)
                cr.curve_to(-6 + k * 3.5, -4, -4.5 + k * 3.5, -1.5, -3.5 + k * 3.5, -3)
            for k in range(4):
                cr.curve_to(6 - k * 3.5, 4, 4.5 - k * 3.5, 1.5, 3.5 - k * 3.5, 3)
            cr.close_path()
            cr.fill()
            cr.restore()
        for bx, by in ((10.5, 13), (13.5, 13), (12, 15.5)):
            cr.set_source_rgba(*o[:3], 1)
            cr.arc(bx, by, 2.4, 0, 2 * math.pi)
            cr.fill()
            cr.set_source_rgba(1, 1, 1, 0.6)
            cr.arc(bx - 0.8, by - 0.8, 0.7, 0, 2 * math.pi)
            cr.fill()
    out["holly"] = make(f"holly-{to}", 24, 20, holly)

    def star(cr):
        cr.set_source_rgba(*o[:3], 1)
        _star(cr, 10, 10.5, 9.5)
        cr.set_source_rgba(1, 1, 1, 0.35)
        _star(cr, 9, 9, 3)
    out["star"] = make(f"star-{to}", 20, 20, star)
    return out


def dress_sidebar(sb):
    """sb's rows (SessionSidebar's, just filled) drawn as the skin's cards and titles, or as Baude's own again.
    Each top-level chat and the sub-chats under it are one card, in pieces (a row each)."""
    sk = _state["skin"]
    row = getattr(sb, "inbox_row", None)  # (the Inbox row: red foil, or a blob, as the skin's inbox and inboxRow say)
    if row is not None:
        surfaces = (sk or {}).get("surfaces") or {}
        row.remove_css_class("skin-foil")
        row.remove_css_class("skin-blob-row")
        if sk is not None and surfaces.get("inboxRow", surfaces.get("inbox")) == "blob" and sk.get("blob"):
            row.add_css_class("skin-blob-row")
        elif sk is not None and surfaces.get("inbox") == "foil":
            row.add_css_class("skin-foil")
    top = getattr(sb, "top_box", None)  # (the search's surface: glass, or a blob of liquid glass)
    if top is not None:
        look = ((sk or {}).get("surfaces") or {}).get("search") if sk is not None else None
        top.remove_css_class("skin-glass")
        top.remove_css_class("skin-blob")
        if sk is not None:
            top.add_css_class("skin-blob" if look == "blob" and sk.get("blob") else "skin-glass")
    rows, i = [], 0
    while (row := sb.list.get_row_at_index(i)) is not None:
        rows.append(row)
        i += 1
    for row in rows:
        for c in CARD_CLASSES + [c for c in row.get_css_classes() if c.startswith("botcard-")]:
            row.remove_css_class(c)
    if sk is None:
        return
    groups = []
    for row in rows:
        if getattr(row, "info", None) is None:
            if getattr(row, "folder", None) is not None or hasattr(row, "key"):
                row.add_css_class("skin-folder")
            groups.append(None)
            continue
        if getattr(row, "depth", 0) and groups and groups[-1] is not None:
            groups[-1].append(row)
        else:
            groups.append([row])
    # (searching: a chat found is on the card its family's on unfiltered, kept as the list was last drawn whole)
    search = getattr(sb, "search", None)
    searching = search is not None and bool(search.get_text().strip())
    if getattr(sb, "card_kinds", None) is None:
        sb.card_kinds = {}
    kept = sb.card_kinds
    for g in groups:
        if not g:
            continue
        head = g[0]
        info = head.info or {}
        kind = card_for(sk, info.get("id") or "", len(g) - 1, bool(info.get("bot")) and not info.get("dead"))
        if searching:
            kind = kept.get(info.get("id") or "", kind)
        else:
            for row in g:
                kept[(getattr(row, "info", None) or {}).get("id") or ""] = kind
        if kind not in KINDS or kind == "blob" and not sk.get("blob"):
            continue
        tints = (sk.get("blob") or {}).get("tints") or []
        look = bot_look(sk, info) if bool(info.get("bot")) and not info.get("dead") and kind == cards_bot(sk) else None
        if look is not None:  # (BAUDE_BOT_CARD_VARIETY: the Bot's own paper, trim and ornament, #455)
            kind = look["paper"]
        for n, row in enumerate(g):
            if look is not None:
                row.add_css_class(look["cls"])
            row.add_css_class("skin-card")
            row.add_css_class(f"card-{kind}")
            if kind == "blob" and tints:  # (a tint per card, picked by its chat)
                row.add_css_class(f"blob-tint-{zlib.crc32((info.get('id') or '').encode()) % min(len(tints), TINTS)}")
            if n == 0:
                row.add_css_class("card-top")
            if n == len(g) - 1:
                row.add_css_class("card-bottom")
    _bot_rules()


# ---- the side panel's pages: a shelf of presents

def dress_shelf(switcher, kind="presents"):
    """The side panel's switcher as the skin's shelf: each page a present (shelf.presents, in turn) with its icon on a
    folded paper label on its front, in perspective (themeshelf), its name on a gift tag; or Baude's own again.
    kind "socks" (Record's Meta, Files and Git, BaudeInternal#462): each a Christmas sock instead, shelf.socks and
    shelf.sockFaces if the skin has them, else socks drawn in its colours (_socks), the label on each one's cuff."""
    sk = _state["skin"]
    look = ((sk or {}).get("surfaces") or {}).get("bottomBar") if sk is not None else None
    orbs = look == "orbs" and bool(sk.get("orbs"))
    on = not orbs and sk is not None and bool((sk.get("shelf") or {}).get("presents"))
    (switcher.add_css_class if on else switcher.remove_css_class)("skin-shelf")
    (switcher.add_css_class if orbs else switcher.remove_css_class)("skin-orbs")
    (switcher.add_css_class if on and kind != "presents" else switcher.remove_css_class)(f"shelf-{kind}")
    switcher.set_halign(Gtk.Align.FILL if on else Gtk.Align.CENTER)  # (the board the panel's width; the pages centred)
    stack = switcher.get_stack()
    if stack is None:
        return
    if not getattr(switcher, "shelf_watched", False):  # (pages added later: their presents too)
        switcher.shelf_watched = True
        stack.get_pages().connect("items-changed", lambda *_: dress_shelf(switcher, kind))
    if not on:
        return
    if kind in HUNG:
        _dress_hung(switcher, kind)
        return
    import themeshelf
    pkg, shelf = _state["pkg"], sk.get("shelf") or {}
    if kind == "socks" and not shelf.get("socks"):
        presents, faces = _socks(pkg)
    else:
        presents = [pkg.file(p) for p in shelf.get(kind) or []]
        faces = shelf.get("faces" if kind == "presents" else "sockFaces") or []
    if not presents:
        return
    scope = "viewswitcher.skin-shelf" + ("" if kind == "presents" else f".shelf-{kind}")
    ink = _rgb_tuple(shelf.get("tagInk"), (0.64, 0.08, 0.11, 1))[:3]
    where = os.path.join(pkg.dir, ".desktop")
    rules, pages = [], stack.get_pages()
    for i in range(pages.get_n_items()):
        k = i % len(presents)
        if not presents[k]:
            continue
        icon = pages.get_item(i).get_icon_name() or ""
        out = os.path.join(where, f"{kind[:-1]}-{k}-{icon or 'none'}.png")
        pic = themeshelf.picture(presents[k], faces[k] if k < len(faces) else None, icon, ink, out,
                                 switcher.get_display()) or presents[k]
        rules.append(f"{scope} > button:nth-child({i + 1}) {{ background-image: {_url(pic)}; }}")
    key = "shelf" if kind == "presents" else f"shelf-{kind}"
    if _state.get(key) is None:
        _state[key] = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(switcher.get_display(), _state[key], PRIORITY + 1)
    _state[key].load_from_string("\n".join(rules))


# ---- Record's Meta, Files and Git as other Christmas things than socks (BaudeInternal#462, mockups behind
# BAUDE_RECORD_SHELF): baubles hung from a pine garland, gift tags hung from a red ribbon, or an Advent calendar's
# doors (the page picked: its door open), each drawn with cairo in the skin's colours, the page's icon put on by GSK
# (themeshelf.emblem), its name the switcher's own label; presents: dress_shelf's own shelf of presents

RECORD_SHELVES = ("socks", "baubles", "tags", "advent", "presents")
HUNG = ("baubles", "tags", "advent")
HUNG_V = 2  # (the drawings' version, in their cache names)


def record_shelf():
    """Record's switcher's kind: BAUDE_RECORD_SHELF's, else socks; None with BAUDE_RECORD_SOCKS=0 (as before #462)."""
    if os.environ.get("BAUDE_RECORD_SOCKS", "1") == "0":
        return None
    kind = os.environ.get("BAUDE_RECORD_SHELF", "").strip().lower()
    return kind if kind in RECORD_SHELVES else "socks"


def _palette(sk):
    pc, shelf = sk.get("postcard") or {}, sk.get("shelf") or {}
    return {"red": _rgb_tuple(((sk.get("button") or {}).get("fill") or [None])[0] or (sk.get("greeting") or {}).get("paper"),
                              (0.72, 0.1, 0.13, 1)),
            "green": _rgb_tuple((sk.get("evergreen") or {}).get("paper"), (0.118, 0.275, 0.204, 1)),
            "gold": _rgb_tuple(sk.get("gold"), (1, 0.83, 0.42, 1)),
            "paper": _rgb_tuple(pc.get("paper"), (0.965, 0.933, 0.859, 1)),
            "ink": _rgb_tuple(pc.get("ink"), (0.165, 0.114, 0.078, 1)),
            "tagInk": _rgb_tuple(shelf.get("tagInk"), (0.64, 0.08, 0.11, 1)),
            "twine": _rgb_tuple(shelf.get("twine"), (0.847, 0.753, 0.541, 1)),
            "cream": _rgb_tuple(pc.get("stampInk"), (1, 0.914, 0.69, 1)),
            "snow": _rgb_tuple(shelf.get("snow"), (0.95, 0.96, 1, 1))}


def _mix(c, k):
    """c lightened toward white (k > 0) or darkened toward black (k < 0) by |k|: (r, g, b)."""
    return tuple(x + (1 - x) * k if k > 0 else x * (1 + k) for x in c[:3])


def _hex(c):
    return "#{:02x}{:02x}{:02x}".format(*(round(x * 255) for x in c[:3]))


def _cairo_png(path, w, h, draw):
    """draw(cr) on a w×h (logical px) picture at 2×, saved as path once: path."""
    import cairo
    if not os.path.exists(path):
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, w * 2, h * 2)
        cr = cairo.Context(surf)
        cr.scale(2, 2)
        draw(cr)
        surf.write_to_png(path + ".new")
        os.replace(path + ".new", path)
    return path


BAUBLE_W, BAUBLE_H, BAUBLE_R = 72, 70, 21
BAUBLE_THREAD = [17, 24, 20]  # (each one's thread, from the garland's top: hung at different heights)
TAG_W, TAG_H = 78, 88
TAG_TURN = [-4, 3, -3]  # (each tag's swing, degrees, about its hole)
TAG_HOLE = (39, 25)
DOOR_W, DOOR_H = 78, 62
DOOR = (18, 5, 46, 50)  # (the door's x, y, w, h in its picture)


def _garland(cr, p, w=48, h=26):
    """A tile of pine garland, its needles wrapping round so it repeats across."""
    import random
    rng = random.Random(462)
    g = p["green"]
    for shade, n, width in ((-0.5, 120, 1.6), (-0.1, 110, 1.3), (0.25, 80, 1.0)):
        cr.set_source_rgba(*_mix(g, shade), 1)
        cr.set_line_width(width)
        cr.set_line_cap(1)
        for _ in range(n):
            x, y = rng.uniform(0, w), h / 2 + rng.uniform(-1.5, 1.5)
            a, length = rng.uniform(0, 2 * math.pi), rng.uniform(5, 10.5)
            for dx in (-w, 0, w):
                cr.move_to(x + dx, y)
                cr.line_to(x + dx + math.cos(a) * length, y + math.sin(a) * length * 0.85)
            cr.stroke()
    cr.set_source_rgba(*p["snow"][:3], 0.75)  # (a dusting of snow on its top)
    for _ in range(14):
        x, y = rng.uniform(0, w), rng.uniform(h / 2 - 7, h / 2 - 2)
        for dx in (-w, 0, w):
            cr.arc(x + dx, y, rng.uniform(0.5, 1.1), 0, 2 * math.pi)
            cr.fill()
    for x, y, c, r in ((w * 0.28, h / 2 + 2, p["red"], 2.3), (w * 0.34, h / 2 + 4, p["red"], 2.0),
                       (w * 0.78, h / 2 - 1, p["gold"], 1.9)):  # (holly berries, a gold bead)
        cr.set_source_rgba(*c[:3], 1)
        cr.arc(x, y, r, 0, 2 * math.pi)
        cr.fill()
        cr.set_source_rgba(1, 1, 1, 0.55)
        cr.arc(x - r * 0.35, y - r * 0.35, r * 0.35, 0, 2 * math.pi)
        cr.fill()


def _bauble(cr, p, k, lit):
    import cairo
    glass = [p["red"], p["green"], p["gold"]][k % 3]
    cx, t = BAUBLE_W / 2, BAUBLE_THREAD[k % 3]
    r = BAUBLE_R
    cy = t + 5 + r - 2
    cr.set_source_rgba(*p["gold"][:3], 0.95)  # (its thread, from the garland)
    cr.set_line_width(0.9)
    cr.move_to(cx, 12)
    cr.line_to(cx, t + 1)
    cr.stroke()
    if lit:  # (the page picked: its bauble aglow)
        g = cairo.RadialGradient(cx, cy, r * 0.6, cx, cy, r + 10)
        g.add_color_stop_rgba(0, *p["gold"][:3], 0.55)
        g.add_color_stop_rgba(1, *p["gold"][:3], 0)
        cr.set_source(g)
        cr.arc(cx, cy, r + 10, 0, 2 * math.pi)
        cr.fill()
    cr.set_source_rgba(0, 0, 0, 0.3)  # (its shadow)
    cr.arc(cx + 1.5, cy + 2, r, 0, 2 * math.pi)
    cr.fill()
    g = cairo.RadialGradient(cx - r * 0.35, cy - r * 0.4, r * 0.08, cx, cy, r)
    g.add_color_stop_rgb(0, *_mix(glass, 0.55))
    g.add_color_stop_rgb(0.45, *glass[:3])
    g.add_color_stop_rgb(1, *_mix(glass, -0.5))
    cr.set_source(g)
    cr.arc(cx, cy, r, 0, 2 * math.pi)
    cr.fill()
    band = p["red"] if k % 3 == 2 else p["gold"]  # (a band of dots round it, under the icon)
    cr.set_source_rgba(*band[:3], 0.85)
    for i in range(-5, 6):
        a = i * 0.24
        cr.arc(cx + math.sin(a) * r * 0.86, cy + r * 0.58 - math.cos(a) * 2.5 + abs(i) * 0.15, 0.95, 0, 2 * math.pi)
        cr.fill()
    cr.save()  # (its gloss)
    cr.translate(cx - r * 0.42, cy - r * 0.48)
    cr.rotate(-0.65)
    cr.scale(r * 0.36, r * 0.18)
    cr.arc(0, 0, 1, 0, 2 * math.pi)
    cr.restore()
    cr.set_source_rgba(1, 1, 1, 0.55)
    cr.fill()
    cr.set_source_rgba(1, 1, 1, 0.18)
    cr.set_line_width(1.2)
    cr.arc(cx, cy, r - 2, 0.15 * math.pi, 0.55 * math.pi)
    cr.stroke()
    g = cairo.LinearGradient(cx - 5, 0, cx + 5, 0)  # (its cap, ribbed, and the loop the thread's tied to)
    g.add_color_stop_rgb(0, *_mix(p["gold"], -0.35))
    g.add_color_stop_rgb(0.4, *_mix(p["gold"], 0.4))
    g.add_color_stop_rgb(1, *_mix(p["gold"], -0.4))
    cr.set_source(g)
    cr.rectangle(cx - 5, t + 2, 10, 5)
    cr.fill()
    cr.set_source_rgba(*_mix(p["gold"], -0.5), 0.6)
    cr.set_line_width(0.5)
    for x in (cx - 2.5, cx, cx + 2.5):
        cr.move_to(x, t + 2)
        cr.line_to(x, t + 7)
    cr.stroke()
    cr.set_source_rgba(*p["gold"][:3], 1)
    cr.set_line_width(0.9)
    cr.arc(cx, t + 0.8, 1.6, 0, 2 * math.pi)
    cr.stroke()
    return cx, cy


def _tag_path(cr):
    cr.move_to(26, 16)
    cr.line_to(52, 16)
    cr.line_to(68, 32)
    cr.line_to(68, 81)
    cr.curve_to(68, 84, 67, 85, 64, 85)
    cr.line_to(14, 85)
    cr.curve_to(11, 85, 10, 84, 10, 81)
    cr.line_to(10, 32)
    cr.close_path()


def _tag(cr, p, k, lit):
    import cairo
    paper, ink = [(p["paper"], p["tagInk"]), (p["green"], p["gold"]), (p["red"], p["cream"])][k % 3]
    hx, hy = TAG_HOLE
    cr.save()
    cr.translate(hx, hy)
    cr.rotate(math.radians(TAG_TURN[k % 3]))
    cr.translate(-hx, -hy)
    cr.save()  # (its shadow)
    cr.translate(1.5, 2.5)
    _tag_path(cr)
    cr.set_source_rgba(0, 0, 0, 0.35)
    cr.fill()
    cr.restore()
    if lit:  # (the page picked: a gold edge round its tag)
        _tag_path(cr)
        cr.set_source_rgba(*p["gold"][:3], 1)
        cr.set_line_width(3)
        cr.stroke()
    _tag_path(cr)
    g = cairo.LinearGradient(0, 16, 0, 85)
    g.add_color_stop_rgb(0, *_mix(paper, 0.08))
    g.add_color_stop_rgb(1, *_mix(paper, -0.1))
    cr.set_source(g)
    cr.fill()
    cr.save()  # (a rule inset round it, in its ink)
    cr.translate(39, 50.5)
    cr.scale(0.86, 0.88)
    cr.translate(-39, -50.5)
    _tag_path(cr)
    cr.restore()
    cr.set_source_rgba(*ink[:3], 0.55)
    cr.set_line_width(0.7)
    cr.set_dash([2.2, 1.6])
    cr.stroke()
    cr.set_dash([])
    ring = p["tagInk"] if k % 3 == 0 else p["gold"]  # (its hole, a ring round it)
    cr.set_source_rgba(*ring[:3], 1)
    cr.arc(hx, hy, 4.6, 0, 2 * math.pi)
    cr.fill()
    cr.set_operator(cairo.OPERATOR_CLEAR)
    cr.arc(hx, hy, 2.2, 0, 2 * math.pi)
    cr.fill()
    cr.set_operator(cairo.OPERATOR_OVER)
    cr.restore()
    tw = p["twine"]  # (its twine, looped through the hole and over the ribbon, knotted on it)
    cr.set_line_width(1.1)
    cr.set_source_rgba(*_mix(tw, -0.3), 1)
    cr.move_to(hx - 3.5, 7)
    cr.curve_to(hx - 4, 14, hx - 1.5, 20, hx, hy)
    cr.move_to(hx + 3.5, 7)
    cr.curve_to(hx + 4, 14, hx + 1.5, 20, hx, hy)
    cr.stroke()
    cr.set_source_rgba(*tw[:3], 1)
    cr.save()
    cr.translate(hx, 7)
    cr.scale(5, 3)
    cr.arc(0, 0, 1, 0, 2 * math.pi)
    cr.restore()
    cr.fill()
    cr.set_source_rgba(*_mix(tw, -0.4), 1)
    cr.set_line_width(0.5)
    cr.move_to(hx - 3, 6)
    cr.line_to(hx + 3, 8)
    cr.stroke()


def _ribbon(cr, p, w=32, h=16):
    import cairo
    red = p["red"]
    cr.set_source_rgba(0, 0, 0, 0.3)
    cr.rectangle(0, 4, w, 10)
    cr.fill()
    g = cairo.LinearGradient(0, 2, 0, 12)
    for at, k in ((0, -0.4), (0.25, 0), (0.45, 0.28), (0.6, 0.05), (1, -0.45)):
        g.add_color_stop_rgb(at, *_mix(red, k))
    cr.set_source(g)
    cr.rectangle(0, 2, w, 10)
    cr.fill()
    cr.set_source_rgba(*p["gold"][:3], 0.8)  # (a gold thread along each edge)
    cr.set_line_width(0.6)
    for y in (3.2, 10.8):
        cr.move_to(0, y)
        cr.line_to(w, y)
    cr.stroke()


def _stars(cr, p, w=56, h=40):
    import random
    rng = random.Random(1225)
    for _ in range(5):
        cr.set_source_rgba(*p["gold"][:3], rng.uniform(0.35, 0.7))
        _star(cr, rng.uniform(3, w - 3), rng.uniform(3, h - 3), rng.uniform(1.4, 2.6))
    cr.set_source_rgba(*p["snow"][:3], 0.35)
    for _ in range(8):
        cr.arc(rng.uniform(0, w), rng.uniform(0, h), rng.uniform(0.4, 0.9), 0, 2 * math.pi)
        cr.fill()


def _door(cr, p, k, opened, font):
    import cairo
    paper, number = [(p["red"], p["gold"]), (p["paper"], p["tagInk"]), (p["gold"], p["red"])][k % 3]
    x, y, w, h = DOOR
    cr.set_source_rgba(0, 0, 0, 0.45)  # (its cut, round it in the board)
    cr.set_line_width(0.8)
    cr.set_dash([2, 1.5])
    cr.rectangle(x - 1, y - 1, w + 2, h + 2)
    cr.stroke()
    cr.set_dash([])
    if opened:  # (the page picked: the door open on its left hinge, light behind it)
        cr.set_source_rgb(*_mix(p["green"], -0.6))
        cr.rectangle(x, y, w, h)
        cr.fill()
        g = cairo.RadialGradient(x + w / 2, y + h / 2, 2, x + w / 2, y + h / 2, w * 0.7)
        g.add_color_stop_rgba(0, *_mix(p["gold"], 0.3), 0.95)
        g.add_color_stop_rgba(0.55, *p["gold"][:3], 0.45)
        g.add_color_stop_rgba(1, *p["gold"][:3], 0)
        cr.set_source(g)
        cr.rectangle(x, y, w, h)
        cr.fill()
        for edge in (cairo.LinearGradient(x, 0, x + 7, 0), cairo.LinearGradient(0, y, 0, y + 6)):  # (its depth)
            edge.add_color_stop_rgba(0, 0, 0, 0, 0.55)
            edge.add_color_stop_rgba(1, 0, 0, 0, 0)
            cr.set_source(edge)
            cr.rectangle(x, y, w, h)
            cr.fill()
        cr.move_to(x, y)  # (the door, swung toward us: its back, plain card)
        cr.line_to(x - 15, y - 4)
        cr.line_to(x - 15, y + h + 4)
        cr.line_to(x, y + h)
        cr.close_path()
        g = cairo.LinearGradient(x - 15, 0, x, 0)
        g.add_color_stop_rgb(0, *_mix(p["paper"], -0.05))
        g.add_color_stop_rgb(1, *_mix(p["paper"], -0.3))
        cr.set_source(g)
        cr.fill_preserve()
        cr.set_source_rgba(*_mix(paper, -0.3), 1)
        cr.set_line_width(0.8)
        cr.stroke()
        cr.set_source_rgba(*_mix(paper, 0), 1)  # (its front's edge, seen)
        cr.move_to(x - 15, y - 4)
        cr.line_to(x - 15, y + h + 4)
        cr.set_line_width(1.6)
        cr.stroke()
        return
    cr.set_source_rgba(0, 0, 0, 0.35)
    cr.rectangle(x + 1, y + 1.5, w, h)
    cr.fill()
    g = cairo.LinearGradient(x, y, x + w, y + h)
    g.add_color_stop_rgb(0, *_mix(paper, 0.12))
    g.add_color_stop_rgb(1, *_mix(paper, -0.15))
    cr.set_source(g)
    cr.rectangle(x, y, w, h)
    cr.fill()
    cr.set_source_rgba(*number[:3], 0.7)  # (a rule inset round it)
    cr.set_line_width(0.7)
    cr.rectangle(x + 3, y + 3, w - 6, h - 6)
    cr.stroke()
    cr.select_font_face(font, cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)  # (its number, as a calendar's)
    cr.set_font_size(17)
    cr.set_source_rgba(*number[:3], 1)
    cr.move_to(x + 6, y + 18)
    cr.show_text(str(k + 1))
    cr.set_source_rgba(*_mix(p["gold"], -0.2), 1)  # (a knob to open it by)
    cr.arc(x + w - 5, y + h / 2, 1.8, 0, 2 * math.pi)
    cr.fill()


def _dress_hung(switcher, kind):
    """Record's switcher (skin-shelf, shelf-<kind>) as kind's Christmas things: each page's pictures (idle, and
    picked) and the CSS that hangs them, with its name in the switcher's own label under or on each."""
    import themeshelf
    pkg, sk = _state["pkg"], _state["skin"]
    p = _palette(sk)
    stack = switcher.get_stack()
    pages = stack.get_pages()
    where = os.path.join(pkg.dir, ".desktop")
    os.makedirs(where, exist_ok=True)
    display = switcher.get_display()
    scope = f"viewswitcher.skin-shelf.shelf-{kind}"
    title = pkg.font("title")
    font = f'font-family: "{title}"; font-weight: normal;' if title else "font-weight: bold;"
    v = f"v{HUNG_V}"
    rules = []

    def put(base, layers, name):
        return themeshelf.emblem(base, layers, os.path.join(where, name), display) or base

    for i in range(pages.get_n_items()):
        k, icon = i % 3, pages.get_item(i).get_icon_name() or ""
        pics = []
        for lit in (False, True):
            tag = f"{kind}-{v}-{k}-{'lit' if lit else 'idle'}"
            if kind == "baubles":
                base = _cairo_png(os.path.join(where, tag + ".png"), BAUBLE_W, BAUBLE_H,
                                  lambda cr, k=k, lit=lit: _bauble(cr, p, k, lit))
                cy = BAUBLE_THREAD[k] + 5 + BAUBLE_R - 2
                ink = [p["cream"], p["gold"], _mix(p["red"], -0.35)][k]
                layers = [(icon, BAUBLE_W, cy * 2 + 1.5, 52, (0, 0, 0, 0.35), 0),
                          (icon, BAUBLE_W, cy * 2, 52, (*ink[:3], 1), 0)]
            elif kind == "tags":
                base = _cairo_png(os.path.join(where, tag + ".png"), TAG_W, TAG_H,
                                  lambda cr, k=k, lit=lit: _tag(cr, p, k, lit))
                turn = TAG_TURN[k]
                hx, hy = TAG_HOLE
                a = math.radians(turn)
                cx, cy = hx - math.sin(a) * 18, hy + math.cos(a) * 18  # (18px under the hole, swung with it)
                ink = [p["tagInk"], p["gold"], p["cream"]][k]
                layers = [(icon, cx * 2, cy * 2, 40, (*ink[:3], 1), turn)]
            else:
                base = _cairo_png(os.path.join(where, tag + ".png"), DOOR_W, DOOR_H,
                                  lambda cr, k=k, lit=lit: _door(cr, p, k, lit, title or "serif"))
                x, y, w, h = DOOR
                if lit:
                    layers = [(icon, (x + w / 2) * 2, (y + h / 2) * 2, 52, (*_mix(p["red"], -0.5), 0.6), 0),
                              (icon, (x + w / 2) * 2 - 1.5, (y + h / 2) * 2 - 1.5, 52, (*_mix(p["gold"], -0.6), 1), 0)]
                else:
                    ink = [p["paper"], p["green"], _mix(p["red"], -0.3)][k]
                    layers = [(icon, (x + w / 2 + 4) * 2, (y + h / 2 + 5) * 2, 44, (*ink[:3], 1), 0)]
            pics.append(put(base, layers, f"{tag}-{icon or 'none'}.png"))
        rules.append(f"{scope} > button:nth-child({i + 1}) {{ background-image: {_url(pics[0])}; }}")
        rules.append(f"{scope} > button:nth-child({i + 1}):checked {{ background-image: {_url(pics[1])}; }}")
        if kind == "tags":
            ink = [p["tagInk"], p["gold"], p["cream"]][k]
            rules.append(f"{scope} > button:nth-child({i + 1}) label {{ color: alpha({_hex(ink)}, 0.8);"
                         f" transform: rotate({TAG_TURN[k]}deg); }}")
            rules.append(f"{scope} > button:nth-child({i + 1}):checked label {{ color: {_hex(ink)}; }}")
    plain = "background: none; border: none; padding: 0; transform: none; box-shadow: none;"
    shadow = "text-shadow: 0 1px 2px rgba(0,0,0,0.85), 0 0 6px rgba(0,0,0,0.5);"
    if kind == "baubles":
        garland = _cairo_png(os.path.join(where, f"garland-{v}.png"), 48, 26, lambda cr: _garland(cr, p))
        rules.insert(0, f"""
{scope} {{ background-image: {_url(garland)}; background-position: 0 0; background-size: 48px 26px;
  background-repeat: repeat-x; padding: 0 6px 4px; }}
{scope} > button {{ background-position: center 0; background-size: {BAUBLE_W}px {BAUBLE_H}px; min-width: 78px;
  padding: 0 0 2px; }}
{scope} > button:checked {{ background-position: center 0; background-size: {BAUBLE_W}px {BAUBLE_H}px; }}
{scope} > button image {{ -gtk-icon-size: {BAUBLE_H - 4}px; margin-bottom: 0; }}
{scope} > button label, {scope} > button:nth-child(even) label {{ {font} {plain} {shadow} font-size: 1.1em;
  color: alpha({_hex(p['paper'])}, 0.8); }}
{scope} > button:checked label {{ color: {_hex(p['gold'])}; }}""")
    elif kind == "tags":
        ribbon = _cairo_png(os.path.join(where, f"ribbon-{v}.png"), 32, 16, lambda cr: _ribbon(cr, p))
        rules.insert(0, f"""
{scope} {{ background-image: {_url(ribbon)}; background-position: 0 0; background-size: 32px 16px;
  background-repeat: repeat-x; padding: 0 6px 4px; }}
{scope} > button {{ background-position: center 0; background-size: {TAG_W}px {TAG_H}px; min-width: 82px;
  padding: 0; }}
{scope} > button:checked {{ background-position: center 0; background-size: {TAG_W}px {TAG_H}px; }}
{scope} > button image {{ -gtk-icon-size: 56px; margin-bottom: 0; }}
{scope} > button label, {scope} > button:nth-child(even) label {{ {font} {plain} font-size: 1.1em;
  margin-bottom: 14px; }}""")
    else:
        stars = _cairo_png(os.path.join(where, f"stars-{v}.png"), 56, 40, lambda cr: _stars(cr, p))
        rules.insert(0, f"""
{scope} {{ background-color: {_hex(p['green'])}; background-image: {_url(stars)}; background-position: 0 0;
  background-size: 56px 40px; background-repeat: repeat; border: 1px solid alpha({_hex(p['gold'])}, 0.9);
  border-radius: 6px; box-shadow: inset 0 0 0 3px {_hex(p['green'])}, inset 0 0 0 4px alpha({_hex(p['gold'])}, 0.45),
  0 2px 8px rgba(0,0,0,0.55); padding: 4px 8px 4px; margin: 0 10px; }}
{scope} > button {{ background-position: center 0; background-size: {DOOR_W}px {DOOR_H}px; min-width: 82px;
  padding: 0 0 2px; }}
{scope} > button:checked {{ background-position: center 0; background-size: {DOOR_W}px {DOOR_H}px; }}
{scope} > button image {{ -gtk-icon-size: {DOOR_H - 2}px; margin-bottom: 0; }}
{scope} > button label, {scope} > button:nth-child(even) label {{ {font} {plain} {shadow} font-size: 1.1em;
  color: alpha({_hex(p['paper'])}, 0.8); }}
{scope} > button:checked label {{ color: {_hex(p['gold'])}; }}""")
    key = f"shelf-{kind}"
    if _state.get(key) is None:
        _state[key] = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(display, _state[key], PRIORITY + 1)
    _state[key].load_from_string("\n".join(rules))


# ---- pictures, drawn once into the package's cache folder

def _star(cr, cx, cy, r):
    for i in range(10):
        a = -math.pi / 2 + i * math.pi / 5
        rr = r if i % 2 == 0 else r * 0.42
        (cr.move_to if i == 0 else cr.line_to)(cx + math.cos(a) * rr, cy + math.sin(a) * rr)
    cr.close_path()
    cr.fill()


def _draw_stamp(cr, stamp, ink, paper, postmark, postmarked):
    x, y, sw, sh = 6, 4, 22, 26
    cr.set_source_rgba(1, 1, 1, 0.92)
    cr.rectangle(x - 3, y - 3, sw + 6, sh + 6)
    cr.fill()
    cr.set_source_rgba(*stamp)
    cr.rectangle(x, y, sw, sh)
    cr.fill()
    cr.set_source_rgba(*paper)
    step, hole = 4.5, 1.5
    t = x - 3 + step / 2
    while t < x + sw + 3:
        for yy in (y - 3, y + sh + 3):
            cr.arc(t, yy, hole, 0, 2 * math.pi)
            cr.fill()
        t += step
    t = y - 3 + step / 2
    while t < y + sh + 3:
        for xx in (x - 3, x + sw + 3):
            cr.arc(xx, t, hole, 0, 2 * math.pi)
            cr.fill()
        t += step
    cr.set_source_rgba(*ink)
    _star(cr, x + sw / 2, y + sh / 2, sw * 0.26)
    if postmarked:
        cx, cy, r = x - 1, y + sh * 0.72, 10
        cr.set_source_rgba(*postmark)
        cr.set_line_width(1.4)
        cr.arc(cx, cy, r, 0, 2 * math.pi)
        cr.stroke()
        cr.set_line_width(0.9)
        cr.arc(cx, cy, r * 0.72, 0, 2 * math.pi)
        cr.stroke()


SOCK_WIDE = 1.5  # (drawn this much wider than tall-proportioned socks: the owner found them too narrow, #462)
SOCK_W, SOCK_H = round(100 * SOCK_WIDE), 130
SOCK_PLATE = [(26 * SOCK_WIDE, 7), (70 * SOCK_WIDE, 7), (70 * SOCK_WIDE, 47), (26 * SOCK_WIDE, 47)]  # (the cuff's
# square, where the page's label goes)


def _socks(pkg):
    """Christmas socks for a shelf whose skin brings none (BaudeInternal#462): four, each its own in the skin's
    colours (a body, a cuff, stripes or a heel and toe), drawn once: ([path], [face]) as shelf.presents and faces."""
    import cairo
    sk = pkg.skin or {}
    red = _rgb_tuple(((sk.get("button") or {}).get("fill") or [None])[0], (0.72, 0.1, 0.13, 1))
    green = _rgb_tuple((sk.get("evergreen") or {}).get("paper"), (0.12, 0.27, 0.2, 1))
    cream = _rgb_tuple((sk.get("postcard") or {}).get("paper"), (0.96, 0.93, 0.86, 1))
    snow = _rgb_tuple((sk.get("shelf") or {}).get("snow"), (0.95, 0.96, 1, 1))
    gold = _rgb_tuple(sk.get("gold"), (1, 0.83, 0.42, 1))
    designs = [(red, snow, None, snow), (green, snow, red, None), (cream, red, green, red), (red, gold, snow, None)]
    where = os.path.join(pkg.dir, ".desktop")
    os.makedirs(where, exist_ok=True)

    def body(cr):
        cr.move_to(28, 40)
        cr.line_to(28, 92)
        cr.curve_to(28, 114, 42, 124, 60, 124)
        cr.line_to(80, 124)
        cr.curve_to(98, 124, 99, 98, 82, 96)
        cr.line_to(68, 92)
        cr.line_to(68, 40)
        cr.close_path()

    paths = []
    for n, (fill, cuff, stripe, patch) in enumerate(designs):
        path = os.path.join(where, f"sock-wide-{n}.png")
        paths.append(path)
        if os.path.exists(path):
            continue
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, SOCK_W * 2, SOCK_H * 2)
        cr = cairo.Context(surf)
        cr.scale(2 * SOCK_WIDE, 2)  # (drawn on a 100-wide grid, stretched)
        cr.save()  # (its shadow on the shelf)
        cr.translate(2, 3)
        body(cr)
        cr.set_source_rgba(0, 0, 0, 0.3)
        cr.fill()
        cr.restore()
        body(cr)
        cr.set_source_rgba(*fill[:3], 1)
        cr.fill_preserve()
        cr.save()
        cr.clip()
        if stripe is not None:
            cr.set_source_rgba(*stripe[:3], 1)
            for y in range(50, 128, 14):
                cr.rectangle(0, y, 100, 6)
            cr.fill()
        if patch is not None:  # (a heel and a toe)
            cr.set_source_rgba(*patch[:3], 1)
            cr.arc(32, 120, 16, 0, 2 * math.pi)
            cr.fill()
            cr.arc(92, 112, 14, 0, 2 * math.pi)
            cr.fill()
        g = cairo.LinearGradient(28, 0, 98, 0)  # (rounded: lit from the left)
        g.add_color_stop_rgba(0, 1, 1, 1, 0.18)
        g.add_color_stop_rgba(0.5, 1, 1, 1, 0)
        g.add_color_stop_rgba(1, 0, 0, 0, 0.22)
        cr.set_source(g)
        cr.paint()
        cr.restore()
        cr.set_source_rgba(*cuff[:3], 1)  # (the cuff: fluffy, its edges in bumps)
        cr.rectangle(22, 6, 52, 42)
        cr.fill()
        for x in range(22, 76, 8):
            cr.arc(x + 4, 6, 4.5, 0, 2 * math.pi)
            cr.arc(x + 4, 48, 4.5, 0, 2 * math.pi)
            cr.fill()
        cr.set_source_rgba(0, 0, 0, 0.12)
        cr.rectangle(22, 44, 52, 4)
        cr.fill()
        cr.set_source_rgba(*gold[:3], 1)  # (its loop, to hang it by)
        cr.set_line_width(2)
        cr.arc(28, 2, 5, math.pi * 0.2, math.pi * 1.1)
        cr.stroke()
        surf.write_to_png(path + ".new")
        os.replace(path + ".new", path)
    face = {"plate": [[x / SOCK_W, y / SOCK_H] for x, y in SOCK_PLATE], "out": [-0.01, 0.02]}
    return paths, [face] * len(paths)


def _pictures(pkg):
    """{name: path}: the small pictures the CSS puts on cards (2× their size in px), drawn if they aren't yet."""
    import cairo
    sk = pkg.skin or {}
    where = os.path.join(pkg.dir, ".desktop")
    os.makedirs(where, exist_ok=True)
    pc = sk.get("postcard") or {}
    out = {}

    def make(name, w, h, draw):
        path = os.path.join(where, name + ".png")
        if not os.path.exists(path):
            surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, w * 2, h * 2)
            cr = cairo.Context(surf)
            cr.scale(2, 2)
            draw(cr)
            surf.write_to_png(path + ".new")
            os.replace(path + ".new", path)
        out[name] = path

    stamp, ink = _rgb_tuple(pc.get("stamp"), (0.78, 0.15, 0.11, 1)), _rgb_tuple(pc.get("stampInk"), (1, 0.91, 0.69, 1))
    paper = _rgb_tuple(pc.get("paper"), (0.96, 0.93, 0.86, 1))
    postmark = _rgb_tuple(pc.get("postmark"), (0.16, 0.16, 0.63, 0.4))

    def draw_stamp(cr, postmarked):
        _draw_stamp(cr, stamp, ink, paper, postmark, postmarked)
    make("stamp", 34, 34, lambda cr: draw_stamp(cr, False))
    make("stamp-postmarked", 34, 34, lambda cr: draw_stamp(cr, True))

    twine = _rgb_tuple((sk.get("kraft") or {}).get("twine"), (0.89, 0.79, 0.6, 1))

    def draw_hole(cr):
        cr.set_source_rgba(0, 0, 0, 0.4)
        cr.arc(12.5, 13, 4, 0, 2 * math.pi)
        cr.fill()
        cr.set_source_rgba(*twine)
        cr.set_line_width(1.6)
        cr.arc(12, 12, 4.5, 0, 2 * math.pi)
        cr.stroke()
        cr.move_to(8, 12)
        cr.line_to(0, 6)
        cr.stroke()
    make("tag-hole", 20, 24, draw_hole)

    divider = _rgb_tuple(pc.get("divider"), (0.24, 0.12, 0.35, 0.28))

    def draw_perf(cr):
        cr.set_source_rgba(*divider)
        cr.rectangle(0, 0, 1.2, 3)
        cr.fill()
    make("perforation", 2, 6, draw_perf)

    def draw_stub(cr):
        cr.set_source_rgba(*stamp)
        cr.arc(5, 5, 3.5, 0, 2 * math.pi)
        cr.fill()
    make("stub", 10, 10, draw_stub)
    return out


def _url(path):
    return 'url("file://' + path.replace('"', '\\"') + '")'


def pane_tint(skin):
    """A full-screen pane's ground over the scene (a chat, the Inbox): the scene frosted under it, tinted with the
    theme's own inside this opaque (skin.json's glass.pane; 0.55 if none; 0: left clear, the scene sharp behind it)."""
    try:
        return min(max(float(((skin or {}).get("glass") or {}).get("pane", 0.55)), 0.0), 1.0)
    except (TypeError, ValueError):
        return 0.55


def css(pkg):
    sk = pkg.skin or {}
    pics = _pictures(pkg)

    def paper(key, fill, ink):
        p = sk.get(key) or {}
        return (rgba(p.get("paper"), fill), rgba(p.get("ink"), ink), rgba(p.get("dim"), None),
                pkg.file(p.get("texture")), float(p.get("radius", 4)))
    pc_paper, pc_ink, pc_dim, pc_tex, pc_r = paper("postcard", "#f6eedb", "#2a1d14")
    kr_paper, kr_ink, kr_dim, kr_tex, kr_r = paper("kraft", "#c4a074", "#3a2614")
    ev_paper, ev_ink, ev_dim, ev_tex, ev_r = paper("evergreen", "#1e4634", "#f6eedb")
    gr_paper, gr_ink, gr_dim, gr_tex, gr_r = paper("greeting", "#8e1520", "#fbefd5")
    gold = rgba(sk.get("gold"), "rgb(255,211,107)")
    link = sk.get("gold") or "#ffd36b"  # (a link's colour on the theme's dark; on a paper, readable's)
    glass = sk.get("glass") or {}
    g_fill, g_edge = rgba(glass.get("fill"), "rgba(9,20,48,0.58)"), rgba(glass.get("edge"), "rgba(255,255,255,0.14)")
    g_r = float(glass.get("radius", 14))
    pane = pane_tint(sk)
    header = sk.get("header") or {}
    h_ink, h_shadow = rgba(header.get("ink"), "white"), rgba(header.get("shadow"), "rgba(0,0,0,0.45)")
    divider = rgba((sk.get("postcard") or {}).get("divider"), "rgba(60,30,90,0.28)")
    title = pkg.font("title")
    title_font = f'font-family: "{title}"; font-weight: normal;' if title else "font-weight: bold;"
    tex = lambda path, alpha: f"{_url(path)}" if path else "none"  # noqa: E731
    R = ".session-sidebar list.navigation-sidebar > row"  # (a row of the sidebar's list)
    parts = []
    add = parts.append

    # (the cards: a piece a row; a card's rows meet with no gap, its first and last rounded)
    add(f"""
.session-sidebar list.navigation-sidebar {{ background: none; }}
{R}.skin-card {{
  margin: 0 8px; padding: 5px 10px; border-radius: 0; min-height: 26px;
  background-color: {pc_paper}; color: {pc_ink}; box-shadow: none; }}
{R}.skin-card.card-top {{ margin-top: 8px; border-top-left-radius: 4px;
  border-top-right-radius: 4px; padding-top: 7px; }}
{R}.skin-card.card-bottom {{ border-bottom-left-radius: 4px;
  border-bottom-right-radius: 4px; padding-bottom: 7px; box-shadow: 0 3px 5px -1px rgba(0,0,0,0.45); }}
{R}.skin-card label {{ color: inherit; }}
{R}.skin-card .dim-label {{ opacity: 0.6; }}
{R}.skin-card:hover {{ filter: brightness(1.04); }}
{R}.skin-card:selected {{
  box-shadow: inset 0 0 0 2px {gold}, 0 3px 6px rgba(0,0,0,0.5); }}
{R}.skin-card .bot-name {{ {title_font} font-size: 1.25em; }}
""")
    for kind, fill, ink, texture, alpha in (
            ("postcard", pc_paper, pc_ink, pc_tex, 0.55), ("note", pc_paper, pc_ink, pc_tex, 0.55),
            ("ticket", pc_paper, pc_ink, pc_tex, 0.55), ("airmail", pc_paper, pc_ink, pc_tex, 0.55),
            ("letter", pc_paper, pc_ink, pc_tex, 0.55), ("kraft", kr_paper, kr_ink, kr_tex, 0.9),
            ("tag", kr_paper, kr_ink, kr_tex, 0.9), ("evergreen", ev_paper, ev_ink, ev_tex, 0.25),
            ("greeting", gr_paper, gr_ink, gr_tex, 0.25)):
        add(f"{R}.card-{kind} {{ background-color: {fill}; color: {ink}; "
            f"background-image: {tex(texture, alpha)}; background-repeat: repeat; }}")
        add(f"{R}.card-{kind} label link {{ color: {readable(link, fill, ink)}; }}")
    # postcard: a rule down near its right edge, the stamp at its top right, the postmark over its edge
    add(f"""
{R}.card-postcard {{ padding-right: 44px;
  background-image: {_url(pics['perforation'])}, {tex(pc_tex, 1)};
  background-position: calc(100% - 40px) 0, 0 0; background-repeat: repeat-y, repeat; background-size: 1px 6px, auto; }}
{R}.card-postcard.card-top {{
  background-image: {_url(pics['stamp-postmarked'])}, {_url(pics['perforation'])}, {tex(pc_tex, 1)};
  background-position: calc(100% - 4px) 2px, calc(100% - 40px) 0, 0 0; background-repeat: no-repeat, repeat-y, repeat;
  background-size: 34px 34px, 1px 6px, auto; min-height: 30px; }}
{R}.card-note {{ border-left: 4px solid {gold}; padding-left: 8px; }}
{R}.card-ticket {{ padding-right: 40px;
  background-image: {_url(pics['stub'])}, {_url(pics['perforation'])}, {tex(pc_tex, 1)};
  background-position: calc(100% - 12px) center, calc(100% - 34px) 0, 0 0;
  background-repeat: no-repeat, repeat-y, repeat;
  background-size: 10px 10px, 1px 6px, auto; }}
{R}.card-airmail {{ border: 4px solid transparent;
  border-image: repeating-linear-gradient(-45deg, #c8261d 0, #c8261d 6px, transparent 6px, transparent 12px,
    #2b4c9a 12px, #2b4c9a 18px, transparent 18px, transparent 24px) 4; padding: 3px 7px; }}
{R}.card-tag {{ padding-left: 24px;
  background-image: {_url(pics['tag-hole'])}, {tex(kr_tex, 1)}; background-position: 0 center, 0 0;
  background-repeat: no-repeat, repeat; background-size: 20px 24px, auto; }}
{R}.card-letter {{ padding-left: 24px;
  background-image: linear-gradient(rgba(200,38,29,0.47), rgba(200,38,29,0.47)),
    repeating-linear-gradient(to bottom, transparent 0, transparent 18px, rgba(43,76,154,0.2) 18px,
    rgba(43,76,154,0.2) 19px), {tex(pc_tex, 1)};
  background-position: 16px 0, 0 4px, 0 0; background-size: 1px 100%, 100% 19px, auto;
  background-repeat: repeat-y, repeat, repeat; }}
{R}.card-evergreen, {R}.card-greeting {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), none;
  background-position: 4px 0, calc(100% - 4px) 0, 0 0; background-size: 1px 100%, 1px 100%, auto;
  background-repeat: no-repeat; }}
{R}.card-evergreen.card-top, {R}.card-greeting.card-top {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold});
  background-position: 4px 4px, calc(100% - 4px) 4px, 4px 4px;
  background-size: 1px 100%, 1px 100%, calc(100% - 8px) 1px; }}
{R}.card-evergreen.card-bottom, {R}.card-greeting.card-bottom {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold});
  background-position: 4px calc(100% - 4px), calc(100% - 4px) calc(100% - 4px), 4px calc(100% - 4px);
  background-size: 1px 100%, 1px 100%, calc(100% - 8px) 1px; }}
{R}.card-evergreen.card-top.card-bottom, {R}.card-greeting.card-top.card-bottom {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}),
    linear-gradient({gold}, {gold});
  background-position: 4px 4px, calc(100% - 4px) 4px, 4px 4px, 4px calc(100% - 4px);
  background-size: 1px calc(100% - 8px), 1px calc(100% - 8px), calc(100% - 8px) 1px, calc(100% - 8px) 1px; }}
""")
    # folder names: titles in the skin's font, white, a shadow
    add(f"""
{R}.skin-folder {{ background: none; box-shadow: none; margin-top: 10px; }}
.session-sidebar row.skin-folder .sidebar-folder, window.scene-on .session-sidebar .sidebar-folder {{ {title_font}
  font-size: {1.45 if title else 1.2}em; opacity: 1; color: {h_ink}; text-shadow: 0 2px 8px {h_shadow}; }}
.session-sidebar row.skin-folder .sidebar-folder.current {{ color: {gold}; }}
.session-sidebar row.skin-folder button {{ color: {h_ink}; -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
.session-sidebar .skin-glass {{ background-color: {g_fill}; border: 1px solid {g_edge}; border-radius: {g_r}px;
  padding: 6px; color: white; }}
.session-sidebar .skin-glass entry {{ background-color: rgba(255,255,255,0.1); }}
.session-sidebar .skin-glass entry text {{ background: none; }}
""")
    # the Inbox row: red foil with a gold rule inset, as the phone's (skin.json's foil)
    foil = sk.get("foil") or {}
    add(f"""
.session-sidebar button.skin-foil {{ background-image: radial-gradient(circle at 20% 0%, {rgba(foil.get('from'), '#a3141c')},
    {rgba(foil.get('to'), '#5e0b10')} 120%); border-radius: {float(foil.get('radius', 6))}px;
  outline: 1.5px solid {rgba(foil.get('rule'), '#e6bd5a')}; outline-offset: -5px;
  box-shadow: inset 0 0 0 7px transparent, 0 3px 6px rgba(0,0,0,0.45); min-height: 34px; margin: 2px 0; }}
.session-sidebar button.skin-foil label, .session-sidebar button.skin-foil image {{ color: {rgba(foil.get('ink'), '#f7dc8a')}; }}
.session-sidebar button.skin-foil label {{ {title_font} font-size: {1.2 if title else 1}em; }}
.session-sidebar button.skin-foil:hover {{ filter: brightness(1.08); }}
""")
    # the Inbox's asks: postcards (or blobs, below)
    if ((sk.get("surfaces") or {}).get("inbox") != "blob" or not sk.get("blob")):
        add(f"""
.ask-card.card {{ background-color: {pc_paper}; color: {pc_ink}; border-radius: {pc_r}px;
  background-image: {_url(pics['stamp-postmarked'])}, {_url(pics['perforation'])}, {tex(pc_tex, 1)};
  background-position: calc(100% - 8px) 6px, calc(100% - 50px) 0, 0 0; background-repeat: no-repeat, repeat-y, repeat;
  background-size: 34px 34px, 1px 6px, auto; padding-right: 58px;
  box-shadow: 0 4px 10px rgba(0,0,0,0.45); border: none; }}
.ask-card.card label, .ask-card.card .heading {{ color: {pc_ink}; }}
.ask-card.card .heading {{ {title_font} font-size: 1.3em; }}
.ask-card.card .dim-label {{ color: {pc_dim or pc_ink}; opacity: 0.8; }}
.ask-card.card label link {{ color: {readable(link, pc_paper, pc_ink)}; }}
.ask-card.card .sender-from link {{ color: inherit; }}
.ask-card.card button:not(.suggested-action) {{ color: {pc_ink}; background-color: rgba(60,30,20,0.08); }}
.ask-card.card button.suggested-action {{ background-color: #b81a22; color: #fff8ec; }}
{on_paper(".ask-card.card", pc_ink)}
""")
    # blob: liquid glass (format 2): cards, the Inbox's asks, the search's box; orbs: the side panel's pages
    blob = sk.get("blob")
    if blob:
        fill = blob.get("fill") or ["#e0ffffff", "#bfe9f8ff"]
        f0, f1 = rgba(fill[0], "rgba(255,255,255,0.88)"), rgba(fill[-1], "rgba(233,248,255,0.75)")
        rim, gloss = rgba(blob.get("rim"), "rgba(255,255,255,0.95)"), rgba(blob.get("gloss"), "rgba(255,255,255,0.75)")
        shadow = rgba(blob.get("shadow"), "rgba(6,61,112,0.18)")
        b_ink, b_dim = rgba(blob.get("ink"), "#0b2a57"), rgba(blob.get("dim"), "#46658a")
        b_r = float(blob.get("radius", 20))
        look = f"""background-color: transparent;
  background-image: radial-gradient(circle at 16px 9px, rgba(255,255,255,0.95) 0, rgba(255,255,255,0) 6px),
    linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 45%), linear-gradient(to bottom, {f0}, {f1});
  box-shadow: inset 0 1px 0 {rim}, inset 0 0 0 1px alpha({rim}, 0.55), 0 6px 14px -4px {shadow};
  color: {b_ink};"""
        add(f"""
{R}.card-blob {{ {look} margin-left: 8px; margin-right: 8px; }}
{R}.card-blob.card-top {{ border-top-left-radius: {b_r}px; border-top-right-radius: {b_r}px; }}
{R}.card-blob.card-bottom {{ border-bottom-left-radius: {b_r}px; border-bottom-right-radius: {b_r}px;
  box-shadow: inset 0 1px 0 {rim}, inset 0 0 0 1px alpha({rim}, 0.55), 0 6px 14px -4px {shadow}; }}
{R}.card-blob .dim-label {{ color: {b_dim}; opacity: 1; }}
{R}.card-blob label link {{ color: {readable(link, f0, b_ink)}; }}
.session-sidebar .skin-blob {{ {look} border-radius: {b_r}px; padding: 6px; }}
.session-sidebar .skin-blob label, .session-sidebar .skin-blob image {{ color: {b_ink}; }}
.session-sidebar .skin-blob entry {{ background-color: rgba(255,255,255,0.45); color: {b_ink}; }}
""")
        row_fill = blob.get("inbox") or fill
        add(f"""
.session-sidebar button.skin-blob-row {{ {look} border-radius: {b_r}px; min-height: 32px; margin: 2px 0;
  background-image: linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 45%),
    linear-gradient(to bottom, {rgba(row_fill[0], f0)}, {rgba(row_fill[-1], f1)}); }}
.session-sidebar button.skin-blob-row label, .session-sidebar button.skin-blob-row image {{
  color: {rgba(blob.get('inboxInk'), b_ink)}; }}
""")
        for i, tint in enumerate((blob.get("tints") or [])[:TINTS]):
            add(f"{R}.card-blob.blob-tint-{i} {{ background-image: radial-gradient(circle at 16px 9px, "
                f"rgba(255,255,255,0.95) 0, rgba(255,255,255,0) 6px), linear-gradient(to bottom, {gloss} 0, "
                f"rgba(255,255,255,0) 45%), linear-gradient({rgba(tint, 'transparent')}, {rgba(tint, 'transparent')}), "
                f"linear-gradient(to bottom, {f0}, {f1}); }}")
        if (sk.get("surfaces") or {}).get("inbox") == "blob":
            inbox = blob.get("inbox") or fill
            i0, i1 = rgba(inbox[0], f0), rgba(inbox[-1], f1)
            add(f"""
.ask-card.card {{ {look} border-radius: {b_r}px; border: none;
  background-image: linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 30%), linear-gradient(to bottom, {i0}, {i1}); }}
.ask-card.card label, .ask-card.card .heading {{ color: {rgba(blob.get("inboxInk"), b_ink)}; }}
.ask-card.card .heading {{ {title_font} }}
.ask-card.card .dim-label {{ color: {b_dim}; opacity: 1; }}
.ask-card.card label link {{ color: {readable(link, i1, rgba(blob.get("inboxInk"), b_ink))}; }}
{on_paper(".ask-card.card", rgba(blob.get("inboxInk"), b_ink))}
.ask-card.card .sender-from link {{ color: inherit; }}
""")
    orbs = sk.get("orbs")
    if orbs:
        cols = orbs.get("colors") or ["#0a4fc0", "#2a9be8", "#9debff"]
        idle = orbs.get("idle") or cols
        bar = (blob or {}).get("bar") or ["#8cffffff", "#66d2f1ff"]

        def orb(c):
            return (f"radial-gradient(circle at 50% 78%, {rgba(c[-1], 'white')} 0, {rgba(c[len(c) // 2], 'white')} 45%, "
                    f"{rgba(c[0], 'white')} 100%)")
        add(f"""
viewswitcher.skin-orbs {{ background-image: linear-gradient(to bottom, {rgba(bar[0], 'white')}, {rgba(bar[-1], 'white')});
  border-radius: 26px; padding: 4px 8px; box-shadow: inset 0 1px 0 rgba(255,255,255,0.9), 0 4px 12px -4px rgba(0,40,90,0.3); }}
viewswitcher.skin-orbs > button {{ background: none; box-shadow: none; min-width: 52px; padding: 2px 2px 0; }}
viewswitcher.skin-orbs > button image {{ -gtk-icon-size: 18px; padding: 9px; border-radius: 999px;
  color: {rgba(orbs.get('icon'), 'white')}; background-image: linear-gradient(to bottom, rgba(255,255,255,0.75) 0,
  rgba(255,255,255,0) 48%), {orb(idle)}; box-shadow: inset 0 0 0 1px rgba(255,255,255,0.6),
  0 3px 6px {rgba(orbs.get('shadow'), 'rgba(0,60,140,0.33)')}; }}
viewswitcher.skin-orbs > button:checked image {{ padding: 12px; background-image: linear-gradient(to bottom,
  rgba(255,255,255,0.8) 0, rgba(255,255,255,0) 48%), {orb(cols)}; }}
viewswitcher.skin-orbs > button label {{ color: {rgba(orbs.get('ink'), '#0b2a57')}; font-size: 0.8em; }}
""")
    # the side panel's pages: presents on a shelf
    shelf = sk.get("shelf") or {}
    presents = [pkg.file(p) for p in shelf.get("presents") or []]
    presents = [p for p in presents if p]
    wood = pkg.file(shelf.get("wood"))
    tag, tag_ink = rgba(shelf.get("tag"), "rgb(251,245,230)"), rgba(shelf.get("tagInk"), "rgb(163,20,28)")
    twine = rgba(shelf.get("twine"), "rgb(216,192,138)")
    if presents:
        add(f"""
viewswitcher.skin-shelf {{ background-image: linear-gradient(to bottom, transparent calc(100% - 24px),
    {rgba(shelf.get('snow'), '#f2f6ff')} calc(100% - 24px), {rgba(shelf.get('snow'), '#f2f6ff')} calc(100% - 20px),
    transparent calc(100% - 20px), transparent calc(100% - 4px), rgba(0,0,0,0.35) calc(100% - 4px)), {tex(wood, 1)};
  background-position: 0 0, 0 calc(100% - 4px); background-size: 100% 100%, auto 16px;
  background-repeat: no-repeat, repeat-x; padding: 0 6px 6px; }}
viewswitcher.skin-shelf > button {{ background-color: transparent; background-repeat: no-repeat;
  background-position: center 7px; background-size: auto 46px; min-width: 62px; padding: 0 2px 2px;
  box-shadow: none; }}
viewswitcher.skin-shelf > button:checked {{ background-position: center 0; background-size: auto 50px; }}
viewswitcher.skin-shelf > button image {{ opacity: 0; -gtk-icon-size: 50px; margin-bottom: 2px; }}
viewswitcher.skin-shelf > button label {{ {title_font} font-size: 1em; color: alpha({tag_ink}, 0.75);
  background-color: {tag}; border: 1px solid {twine}; border-radius: 3px; padding: 0 4px; transform: rotate(-3deg); }}
viewswitcher.skin-shelf > button:nth-child(even) label {{ transform: rotate(3deg); }}
viewswitcher.skin-shelf > button:checked label {{ color: {tag_ink}; }}
""")
    # the scene behind the window: the frame see-through, the inside on glass (clear over the stage); a full-screen
    # pane (a chat, the Inbox) on the skin's frosted pane, or clear where glass.pane is 0
    if pkg.scene:
        inbox_clear = ", window.scene-on.scene-inbox .baude-inside" if pane <= 0 else ""
        add(f"""
window.scene-on, window.scene-on .baude-frame, window.scene-on .baude-frame headerbar,
window.scene-on paned.main-split, window.scene-on paned.main-split > separator,
window.scene-on .session-sidebar, window.scene-on .side-panel {{ background: none; background-color: transparent; }}
window.scene-on .baude-frame.over-window {{ background-color: @baude_frame; }}
window.scene-on .baude-frame.over-window .baude-inside {{ background-color: @baude_inside; }}
window.scene-on .baude-frame headerbar .title {{ color: {h_ink}; text-shadow: 0 1px 6px {h_shadow}; }}
window.scene-on .baude-frame headerbar, window.scene-on .baude-frame headerbar > windowhandle,
window.scene-on .baude-frame headerbar > windowhandle > box {{ background: none; box-shadow: none; border: none; }}
window.scene-on .baude-frame headerbar .title {{ {title_font} font-size: {1.5 if title else 1.1}em; }}
window.scene-on .baude-inside tabbar tab label {{ {title_font} font-size: {1.25 if title else 1}em; }}
window.scene-on .baude-inside {{ background-color: alpha(@view_bg_color, {pane}); border-color: {g_edge}; }}
window.scene-on .baude-sidebar, window.scene-on .side-panel > stack {{ background-color: alpha(@view_bg_color, {pane});
  box-shadow: inset 0 0 0 1px {g_edge}; }}
window.scene-on.scene-home .baude-inside{inbox_clear} {{ background-color: transparent; border-color: transparent; }}
window.scene-on .baude-inside tabbar, window.scene-on .baude-inside tabbar .box,
window.scene-on .baude-frame tabbar, window.scene-on .baude-frame tabbar .box {{ background: none;
  box-shadow: none; }}
window.scene-on.scene-home .composer-box {{ background-color: {g_fill}; box-shadow: 0 0 0 1px {g_edge}; }}
window.scene-on.scene-home .composer-head, window.scene-on.scene-home .composer-box textview,
window.scene-on.scene-home .composer-box text {{ background-color: transparent; }}
window.scene-on.scene-home .status-bar {{ text-shadow: 0 1px 4px {h_shadow}; }}
""")
    return "\n".join(parts)
