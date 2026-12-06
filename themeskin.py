"""themeskin — a theme package's skin (skin.json, android/README-themes.md) drawn by the desktop apps, as the phone
draws its surfaces, mapped onto the desktop's:
  - the sidebar's chats as cards by what's in them (skin.json's cards): a Bot on its own paper, trim and ornament
    (picked by its id), a chat with sub-chats on a postcard (its sub-chats down the one card), three or more on a
    ruled letter, a chat on its own on a short card (note, tag, kraft, ticket, airmail, evergreen: picked by its id, so it keeps it); folder names as titles in
    the skin's font, white over the scene; the sidebar's top (New session, Open folder, the Inbox, the search) on
    glass;
  - the Inbox's asks each on a card of the skin's set (its postcard, then its short cards; a blob Inbox's, a tint of
    its blob's), picked by its Bot's id, so a Bot's asks look alike;
  - the side panel's pages as presents on a wooden shelf (skin.json's shelf), each page's icon on a folded paper
    label on its present's front;
  - with a scene behind the window (themescene): the frame and sidebar see-through, the window's bar's words white
    over it, the inside on glass, or left clear over the stage while the chat's empty, its composer on glass;
  - Emission's address bar (skin.json's address) and the tabs of Emission's and Multiplex's windows (tabs) on the
    skin's 3-slice art: its ends as drawn, its middle repeated to any width, the picked tab on its own art.
One CssProvider at USER priority over themelook's (its colours), and a few pictures drawn once into the package's
cache folder (stamps, labels). None of it's made while no package with a skin is drawn."""
import math
import os
import sys
import time
import weakref
import zlib

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, Graphene, Gsk, Gtk  # noqa: E402

PRIORITY = Gtk.STYLE_PROVIDER_PRIORITY_USER + 10
LEAF = ["note", "tag", "kraft", "ticket", "airmail", "evergreen"]
DRESSES = ("surfaces", "cards", "address", "tabs")  # (a skin with none is of the window's chrome only: scrollbars)
_state = {"provider": None, "pkg": None, "skin": None}
_asks = weakref.WeakSet()  # (the Inbox's ask cards drawn: dressed again as the skin changes)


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
    card (Choice menus, Route to…, Dismiss) stay in the theme's popover palette. A Markdown table on it sits on that
    field's fill, ruled in the ink, its head a tint of it (BaudeInternal#555)."""
    tint = f"alpha({ink}, 0.06)"
    field = "rgba(255,255,255,0.55)"
    return f"""{card} list.boxed-list {{ background-color: {tint}; box-shadow: inset 0 0 0 1px alpha({ink}, 0.16); }}
{card} list.boxed-list > row {{ background-color: transparent; color: {ink}; }}
{card} list.boxed-list > row label {{ color: {ink}; }}
{card} list.boxed-list > row:hover {{ background-color: alpha({ink}, 0.05); }}
{card} entry, {card} spinbutton {{ background-color: {field}; color: {ink};
  box-shadow: inset 0 0 0 1px alpha({ink}, 0.18); }}
{card} .md-table {{ background-color: {field}; border-color: alpha({ink}, 0.18); }}
{card} .md-table .md-head {{ background-color: alpha({ink}, 0.07); border-bottom-color: alpha({ink}, 0.18); }}
{card} .md-table .md-cell {{ border-bottom-color: alpha({ink}, 0.09); }}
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


def plain(sk):
    """A skin naming neither surfaces nor cards: Baude's own surfaces, restyled only by its plain keys (fonts.ui and
    heading, welcome, working, buttons, avatars, shapes: README-themes.md's "A plain skin")."""
    return sk is not None and not sk.get("surfaces") and not sk.get("cards")


def paper_skin():
    """The skin drawn, if it puts its own looks (cards, glass, foil) on the app's surfaces; None for a plain one."""
    sk = _state["skin"]
    return None if plain(sk) else sk


def skin():
    return _state["skin"]


def apply(pkg):
    """pkg's skin drawn in every window here (None, or one without a skin: Baude's own surfaces again)."""
    display = Gdk.Display.get_default()
    if display is None:
        return
    sk = (pkg.skin if pkg is not None else None) or None
    scrollbars(sk)
    if sk is not None and not any(k in sk for k in DRESSES):  # (chrome only: the sidebar, the Inbox and the shelf
        sk = None  # left as Baude's own, its theme.css drawing them)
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
        dress_window(win)
        if (sb := getattr(win, "sidebar", None)) is not None and hasattr(sb, "list"):
            sb.card_kinds = {}  # (another skin's cards: none kept)
            dress_sidebar(sb)
        if (panel := getattr(win, "panel", None)) is not None and hasattr(panel, "switcher"):
            dress_shelf(panel.switcher)
        if (switcher := getattr(win, "right_switcher", None)) is not None:  # (Record's right bar's pages)
            dress_shelf(switcher)
    for card in list(_asks):
        dress_ask(card)


def pick(key, options):
    """One of options picked by key, the same every time and in every app (crc32, as the phone's Skin.pick): a chat's
    short card or tint by its id, an ask's card by its Bot's."""
    return options[zlib.crc32((key or "").encode()) % len(options)]


def scrollbars(sk):
    """skin.json's scrollbars: "classic" puts every scrollbar beside what it scrolls, always shown, as an older
    desktop's are (GTK's gtk-overlay-scrolling off), for a theme.css to bevel; anything
    else, GTK's own again (thin, over what they scroll, shown while the pointer moves)."""
    settings = Gtk.Settings.get_default()
    if settings is None:
        return
    classic = (sk or {}).get("scrollbars") == "classic"
    if classic and "overlay" not in _state:
        _state["overlay"] = settings.get_property("gtk-overlay-scrolling")
        settings.set_property("gtk-overlay-scrolling", False)
    elif not classic and "overlay" in _state:
        settings.set_property("gtk-overlay-scrolling", _state.pop("overlay"))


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
    return pick(key, cards.get("leaf") or LEAF)


# (a Bot's own card: its paper, trim and ornament, one of these picked by its id, so it keeps them, as the phone's
# Skin.botLook; the trim a gold rule inset round it, a ribbon down it with a bow on top, or a stamp past a perforated
# rule; the ornament a bauble hung from its top, a sprig of holly or a star, in the skin's gold or red)
BOT_PAPERS = ["greeting", "evergreen", "postcard", "kraft"]
BOT_TRIMS = ["rule", "ribbon", "stamp"]
BOT_ORNAMENTS = ["bauble", "holly", "star", "none"]
BOT_LOOKS = [(paper, trim, orn) for orn in BOT_ORNAMENTS for trim in BOT_TRIMS for paper in BOT_PAPERS]


def bot_look(sk, key):
    """(paper, trim, ornament) a Bot's card is drawn with under sk, picked by its id; None where sk's Bots aren't on
    paper (a blob's liquid glass)."""
    bot = (sk.get("cards") or {}).get("bot", "greeting")
    return pick(key, BOT_LOOKS) if bot in KINDS and bot != "blob" else None


def bot_class(look):
    return "botcard-" + "-".join(look)


KINDS = LEAF + ["greeting", "postcard", "letter", "blob"]  # (the card looks drawn here; another's left as Baude's own)
TINTS = 8  # (a blob card's tints, at most: skin.json's blob.tints)
CARD_CLASSES = ["skin-card", "card-top", "card-bottom", "skin-folder", "skin-glass", "skin-blob"] + \
    [f"card-{k}" for k in KINDS] + [f"blob-tint-{i}" for i in range(TINTS)] + [bot_class(look) for look in BOT_LOOKS]


def dress_sidebar(sb):
    """sb's rows (SessionSidebar's, just filled) drawn as the skin's cards and titles, or as Baude's own again.
    Each top-level chat and the sub-chats under it are one card, in pieces (a row each)."""
    sk = paper_skin()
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
        for c in CARD_CLASSES:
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
        bot = bool(info.get("bot")) and not info.get("dead")
        kind = card_for(sk, info.get("id") or "", len(g) - 1, bot)
        look = bot_look(sk, info.get("id") or "") if bot else None
        if searching:
            kind, look = kept.get(info.get("id") or "", (kind, look))
        else:
            for row in g:
                kept[(getattr(row, "info", None) or {}).get("id") or ""] = (kind, look)
        if look is not None:  # (a Bot: on its own paper, with its own trim and ornament)
            kind = look[0]
        if kind not in KINDS or kind == "blob" and not sk.get("blob"):
            continue
        tints = (sk.get("blob") or {}).get("tints") or []
        for n, row in enumerate(g):
            if look is not None:
                row.add_css_class(bot_class(look))
            row.add_css_class("skin-card")
            row.add_css_class(f"card-{kind}")
            if kind == "blob" and tints:  # (a tint per card, picked by its chat)
                row.add_css_class(f"blob-tint-{pick(info.get('id'), range(min(len(tints), TINTS)))}")
            if n == 0:
                row.add_css_class("card-top")
            if n == len(g) - 1:
                row.add_css_class("card-bottom")


# ---- the Inbox's asks: a card of the theme's set each, by its Bot

def ask_cards(sk):
    """The cards an ask may be drawn on under sk: the sidebar's postcard (what every ask was on), then its leaf cards,
    those drawn here."""
    cards = sk.get("cards") or {}
    out = []
    for kind in [cards.get("group", "postcard"), *(cards.get("leaf") or LEAF)]:
        if kind in KINDS and kind != "blob" and kind not in out:
            out.append(kind)
    return out or ["postcard"]


def ask_key(ask):
    """What picks an ask's card: its Bot's id (the Bot's chat's: a task's ask, or a Bot chat's own), so a Bot's asks
    look alike; an ask from a chat that isn't a Bot, its own id."""
    if (ask.get("bot") or ask.get("run")) and ask.get("session"):
        return str(ask["session"])
    return str(ask.get("id") or "")


def ask_card_for(sk, ask):
    """(kind, tint): the card ask's drawn on under sk, picked by ask_key (as the phone's Skin.askCard, so an ask's on
    one card in every app); under a blob Inbox, a blob, its tint (blob.tints) picked so. None without a skin."""
    if sk is None or plain(sk):
        return None
    key = ask_key(ask)
    if (sk.get("surfaces") or {}).get("inbox") == "blob" and sk.get("blob"):
        tints = (sk.get("blob") or {}).get("tints") or []
        return "blob", pick(key, range(min(len(tints), TINTS))) if tints else None
    return pick(key, ask_cards(sk)), None


ASK_CLASSES = [f"ask-look-{k}" for k in KINDS] + [f"ask-tint-{i}" for i in range(TINTS)]


def dress_ask(card):
    """An ask's card (inboxview.AskCard) given its look's classes (ask-look-<kind>, ask-tint-<n>), or none."""
    _asks.add(card)
    for c in ASK_CLASSES:
        card.remove_css_class(c)
    picked = ask_card_for(_state["skin"], getattr(card, "ask", None) or {})
    if picked is None:
        return
    kind, tint = picked
    card.add_css_class(f"ask-look-{kind}")
    if tint is not None:
        card.add_css_class(f"ask-tint-{tint}")


# ---- the side panel's pages: a shelf of presents

def dress_shelf(switcher):
    """The side panel's switcher as the skin's shelf: each page a present (shelf.presents, in turn) with its icon on a
    folded paper label on its front, in perspective (themeshelf), its name on a gift tag; or Baude's own again."""
    sk = _state["skin"]
    look = ((sk or {}).get("surfaces") or {}).get("bottomBar") if sk is not None else None
    orbs = look == "orbs" and bool(sk.get("orbs"))
    on = not orbs and sk is not None and bool((sk.get("shelf") or {}).get("presents"))
    (switcher.add_css_class if on else switcher.remove_css_class)("skin-shelf")
    (switcher.add_css_class if orbs else switcher.remove_css_class)("skin-orbs")
    (switcher.add_css_class if sk is not None else switcher.remove_css_class)("skin-switcher")  # (on the scene)
    switcher.set_halign(Gtk.Align.FILL if on else Gtk.Align.CENTER)  # (the board the panel's width; the pages centred)
    stack = switcher.get_stack()
    if stack is None:
        return
    pages = stack.get_pages()
    if not getattr(switcher, "shelf_watched", False):  # (pages added later: their presents too)
        switcher.shelf_watched = True
        switcher.shelf_pages = set()
        pages.connect("items-changed", lambda *_: dress_shelf(switcher))
    for i in range(pages.get_n_items()):  # (a page hidden or shown: the presents follow the pages shown)
        page = pages.get_item(i)
        if page not in switcher.shelf_pages:
            switcher.shelf_pages.add(page)
            page.connect("notify::visible", lambda *_: dress_shelf(switcher))
    mine = getattr(switcher, "shelf_class", None)
    if mine is None:  # (each switcher its own rules: two windows' panels can show different pages)
        mine = switcher.shelf_class = f"skin-shelf-{id(switcher)}"
        switcher.add_css_class(mine)
        switcher.connect("unrealize", lambda *_: _drop_shelf(mine))  # (its window closed: its rules go too;
        switcher.connect("realize", lambda *_: dress_shelf(switcher))  # back if it's shown again)
    rules = []
    if on:
        import themeshelf
        pkg, shelf = _state["pkg"], sk.get("shelf") or {}
        presents = [pkg.file(p) for p in shelf.get("presents") or []]
        faces = shelf.get("faces") or []
        ink = _rgb_tuple(shelf.get("tagInk"), (0.64, 0.08, 0.11, 1))[:3]
        where = os.path.join(pkg.dir, ".desktop")
        # the pages shown, in order: a hidden page has no button, and nth-child counts only the buttons shown
        shown = [p for p in (pages.get_item(i) for i in range(pages.get_n_items())) if p.get_visible()]
        for n, page in enumerate(shown):
            k = n % len(presents)
            if not presents[k]:
                continue
            icon = page.get_icon_name() or ""
            out = os.path.join(where, f"present-{k}-{icon or 'none'}.png")
            pic = themeshelf.picture(presents[k], faces[k] if k < len(faces) else None, icon, ink, out,
                                     switcher.get_display()) or presents[k]
            rules.append(f"viewswitcher.skin-shelf.{mine} > button:nth-child({n + 1}) {{ background-image: {_url(pic)}; }}")
    sheets = _state.setdefault("shelf_rules", {})
    if not rules and mine not in sheets:
        return
    sheets[mine] = "\n".join(rules)
    if _state.get("shelf") is None:
        _state["shelf"] = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(switcher.get_display(), _state["shelf"], PRIORITY + 1)
    _state["shelf"].load_from_string("\n".join(v for v in sheets.values() if v))


def _drop_shelf(mine):
    sheets = _state.get("shelf_rules") or {}
    if sheets.pop(mine, None) is not None and _state.get("shelf") is not None:
        _state["shelf"].load_from_string("\n".join(v for v in sheets.values() if v))


# ---- pictures, drawn once into the package's cache folder

def _star(cr, cx, cy, r):
    for i in range(10):
        a = -math.pi / 2 + i * math.pi / 5
        rr = r if i % 2 == 0 else r * 0.42
        (cr.move_to if i == 0 else cr.line_to)(cx + math.cos(a) * rr, cy + math.sin(a) * rr)
    cr.close_path()
    cr.fill()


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

    gold = _rgb_tuple(sk.get("gold"), (1, 0.83, 0.42, 1))
    for tone, a in (("gold", gold), ("red", stamp)):  # (a Bot card's bow and ornament, in either: bot_css)
        dk = tuple(c * 0.7 for c in a[:3])

        def bow(cr, a=a, dk=dk):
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
        make(f"bow-{tone}", 38, 26, bow)

        def bauble(cr, o=a):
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
        make(f"bauble-{tone}", 18, 32, bauble)

        def holly(cr, o=a):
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
        make(f"holly-{tone}", 24, 20, holly)

        def star(cr, o=a):
            cr.set_source_rgba(*o[:3], 1)
            _star(cr, 10, 10.5, 9.5)
            cr.set_source_rgba(1, 1, 1, 0.35)
            _star(cr, 9, 9, 3)
        make(f"star-{tone}", 20, 20, star)
    return out


def bot_css(sk, pics, look, textures):
    """A Bot look's card (bot_look's (paper, trim, ornament)): its trim and, on its top piece, its ornament over its
    paper's texture (textures: {paper: path or None}), gold on the dark papers and the stamp's red on the light."""
    R = ".session-sidebar list.navigation-sidebar > row"
    paper, trim, orn = look
    tone = "gold" if paper in ("greeting", "evergreen") else "red"
    gold = rgba(sk.get("gold"), "rgb(255,211,107)")
    ribbon = gold if tone == "gold" else rgba((sk.get("postcard") or {}).get("stamp"), "rgb(200,38,29)")
    texture = textures.get(paper)

    def layers(top, bottom):
        out = []
        if orn != "none" and top:
            out.append((_url(pics[f"{orn}-{tone}"]), {"bauble": "calc(100% - 46px) 0", "holly": "calc(100% - 44px) 4px",
                                                     "star": "calc(100% - 46px) 6px"}[orn],
                        {"bauble": "18px 32px", "holly": "24px 20px", "star": "20px 20px"}[orn], "no-repeat"))
        if trim == "stamp":
            if top:
                out.append((_url(pics["stamp-postmarked"]), "calc(100% - 4px) 2px", "34px 34px", "no-repeat"))
            out.append((_url(pics["perforation"]), "calc(100% - 40px) 0", "1px 6px", "repeat-y"))
        elif trim == "ribbon":
            if top:
                out.append((_url(pics[f"bow-{tone}"]), "calc(100% - 4px) 0", "38px 26px", "no-repeat"))
            out.append((f"linear-gradient(to right, rgba(0,0,0,0.25) 0, rgba(0,0,0,0.25) 1px, {ribbon} 1px, "
                        f"{ribbon} 9px, rgba(0,0,0,0.25) 9px)", "calc(100% - 18px) 0", "10px 100%", "no-repeat"))
        else:  # (rule)
            line = f"linear-gradient({gold}, {gold})"
            y0 = "4px" if top else "0"
            h = ("calc(100% - 8px)" if top else "calc(100% - 4px)") if bottom else "100%"
            out += [(line, f"4px {y0}", f"1px {h}", "no-repeat"),
                    (line, f"calc(100% - 4px) {y0}", f"1px {h}", "no-repeat")]
            if top:
                out.append((line, "4px 4px", "calc(100% - 8px) 1px", "no-repeat"))
            if bottom:
                out.append((line, "4px calc(100% - 4px)", "calc(100% - 8px) 1px", "no-repeat"))
        if texture:
            out.append((_url(texture), "0 0", "auto", "repeat"))
        return out

    rules = []
    for sel, top, bottom in (("", False, False), (".card-top", True, False), (".card-bottom", False, True),
                             (".card-top.card-bottom", True, True)):
        ls = layers(top, bottom)
        rules.append(f"{R}.skin-card.{bot_class(look)}{sel} {{ padding-right: 66px;"
                     f" background-image: {', '.join(x[0] for x in ls)};"
                     f" background-position: {', '.join(x[1] for x in ls)};"
                     f" background-size: {', '.join(x[2] for x in ls)};"
                     f" background-repeat: {', '.join(x[3] for x in ls)}; }}")
    return "\n".join(rules)


def _url(path):
    return 'url("file://' + path.replace('"', '\\"') + '")'


def pane_tint(skin):
    """A full-screen pane's ground over the scene (a chat, the Inbox): the scene frosted under it, tinted with the
    theme's own inside this opaque (skin.json's glass.pane; 0.55 if none; 0: left clear, the scene sharp behind it)."""
    try:
        return min(max(float(((skin or {}).get("glass") or {}).get("pane", 0.55)), 0.0), 1.0)
    except (TypeError, ValueError):
        return 0.55


def _scaled(pkg, spec, key):
    """spec[key] (a picture at 1x) with spec[key + "2x"] at 2x, as CSS's image; None without it."""
    one = pkg.file(spec.get(key))
    if one is None:
        return None
    two = pkg.file(spec.get(key + "2x"))
    return f"-gtk-scaled({_url(one)}, {_url(two)})" if two else _url(one)


def three_slice(sel, pkg, spec, art="art", middle="middle", ink="ink"):
    """CSS putting sel (a widget's selector) on a skin's 3-slice art (spec: skin.json's address or tabs; art: which of
    its pictures): its left and right caps (slice, pixels at 1x) drawn as they are, the middle between them repeated
    a whole number of times, as tall as height (padding and all: GTK's min-height is the content's; GTK draws no
    border-image's centre: the art's whole height is its top edge, its caps the top corners); under it, its middle's
    opaque part (spec[middle]) stretched a pixel past each join, so a join drawn off a whole pixel (a fractional
    scale) shows no hairline; what's written in it in spec[ink], padding putting it on the art's field. "" without
    the picture: sel as it is."""
    source = _scaled(pkg, spec, art)
    if source is None:
        return ""
    try:
        left, right = (int(v) for v in spec.get("slice") or (0, 0))
        top, pr, bottom, pl = (int(v) for v in spec.get("padding") or (0, 0, 0, 0))
        height = int(spec.get("height") or 0)
    except (TypeError, ValueError):
        return ""
    under = _scaled(pkg, spec, middle)
    ground = (f"background-image: {under}; background-repeat: no-repeat; background-position: {left - 1}px 0; "
              f"background-size: calc(100% - {left + right - 2}px) 100%;") if under else "background: none;"
    return f"""{sel} {{ background-color: transparent; {ground} box-shadow: none; outline: none; border: none;
  border-radius: 0; border-image-source: {source}; border-image-slice: {height} {right} 0 {left};
  border-image-width: {height}px {right}px 0 {left}px; border-image-repeat: round stretch;
  min-height: {max(0, height - top - bottom)}px; padding: {top}px {pr}px {bottom}px {pl}px;
  color: {rgba(spec.get(ink), "inherit")}; }}"""


def chrome_css(pkg):
    """Emission's address bar (entry.skin-address) and Emission's and Multiplex's tabs (.skin-tabs tabbar) on the
    skin's art (address, tabs), the picked tab on its own; a skin without it leaves them as they are."""
    sk = pkg.skin or {}
    address, tabs = sk.get("address") or {}, sk.get("tabs") or {}
    parts = []
    if (rule := three_slice("entry.skin-address, entry.skin-address:focus-within", pkg, address)):
        ink = rgba(address.get("ink"), "currentColor")
        parts.append(rule + f"""
entry.skin-address > text {{ color: {ink}; caret-color: {ink}; }}
entry.skin-address > text > placeholder {{ color: alpha({ink}, 0.6); }}
entry.skin-address > text > selection {{ background-color: alpha({ink}, 0.22); color: {ink}; }}
entry.skin-address > image {{ color: {ink}; }}""")
    tab = ".skin-tabs tabbar tab"
    if (rule := three_slice(f"{tab}, {tab}:hover", pkg, tabs)):
        parts.append(rule)
        parts.append(three_slice(f"{tab}:selected, {tab}:selected:hover", pkg, tabs, "selected", "selectedMiddle",
                                 "selectedInk")
                     if tabs.get("selected") else "")
        parts.append(f"""{tab}:hover {{ filter: brightness(1.04); }}
{tab} label, {tab} button {{ color: inherit; }}
{tab} button {{ background: none; box-shadow: none; }}
{tab} button:hover {{ background-color: alpha(currentColor, 0.12); }}
.skin-tabs tabbar tabbox > separator {{ opacity: 0; }}""")
    return "\n".join(p for p in parts if p)


def css(pkg):
    sk = pkg.skin or {}
    if plain(sk):  # (Baude's own surfaces: the plain keys and the chrome's art, over no scene)
        return "\n".join([plain_css(pkg), chrome_css(pkg)])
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
    # a Bot's card: its own paper, trim and ornament (bot_look's)
    textures = {"greeting": gr_tex, "evergreen": ev_tex, "postcard": pc_tex, "kraft": kr_tex}
    add("\n".join(bot_css(sk, pics, look, textures) for look in BOT_LOOKS))
    # folder names: titles in the skin's font, white, a shadow
    add(f"""
{R}.skin-folder {{ background: none; box-shadow: none; margin-top: 10px; }}
.session-sidebar row.skin-folder .sidebar-folder, window.scene-on .session-sidebar .sidebar-folder {{ {title_font}
  font-size: {1.45 if title else 1.2}em; opacity: 1; color: {h_ink}; text-shadow: 0 2px 8px {h_shadow}; }}
.session-sidebar row.skin-folder .sidebar-folder.current {{ color: {gold}; }}
.session-sidebar row.skin-folder button {{ color: {h_ink}; -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .session-sidebar .sidebar-header button {{ text-shadow: 0 1px 4px {h_shadow};
  -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .session-sidebar button.books-tab:not(.active) {{ opacity: 0.85; }}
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
        # (each ask on a card of the set, ask_card_for's; a postcard's above)
        looks = {
            "note": (pc_paper, pc_ink, pc_dim, f"background-image: {tex(pc_tex, 1)}; border-left: 6px solid {gold}; "
                     "padding-left: 12px; padding-right: 16px;"),
            "ticket": (pc_paper, pc_ink, pc_dim, f"""padding-right: 52px;
  background-image: {_url(pics['stub'])}, {_url(pics['perforation'])}, {tex(pc_tex, 1)};
  background-position: calc(100% - 14px) center, calc(100% - 40px) 0, 0 0;
  background-repeat: no-repeat, repeat-y, repeat; background-size: 12px 12px, 1px 6px, auto;"""),
            "airmail": (pc_paper, pc_ink, pc_dim, f"""background-image: {tex(pc_tex, 1)}; padding: 10px 12px 12px 12px;
  border: 6px solid transparent; border-image: repeating-linear-gradient(-45deg, #c8261d 0, #c8261d 8px,
    transparent 8px, transparent 16px, #2b4c9a 16px, #2b4c9a 24px, transparent 24px, transparent 32px) 6;"""),
            "letter": (pc_paper, pc_ink, pc_dim, f"""padding-left: 32px; padding-right: 16px;
  background-image: linear-gradient(rgba(200,38,29,0.47), rgba(200,38,29,0.47)),
    repeating-linear-gradient(to bottom, transparent 0, transparent 21px, rgba(43,76,154,0.2) 21px,
    rgba(43,76,154,0.2) 22px), {tex(pc_tex, 1)};
  background-position: 20px 0, 0 6px, 0 0; background-size: 1px 100%, 100% 22px, auto;
  background-repeat: repeat-y, repeat, repeat;"""),
            "kraft": (kr_paper, kr_ink, kr_dim, f"background-image: {tex(kr_tex, 1)}; padding-right: 16px;"),
            "tag": (kr_paper, kr_ink, kr_dim, f"""padding-left: 34px; padding-right: 16px;
  background-image: {_url(pics['tag-hole'])}, {tex(kr_tex, 1)}; background-position: 4px 18px, 0 0;
  background-repeat: no-repeat, repeat; background-size: 20px 24px, auto;"""),
            "evergreen": (ev_paper, ev_ink, ev_dim, f"background-image: {tex(ev_tex, 1)}; padding-right: 16px; "
                          f"outline: 1px solid {gold}; outline-offset: -6px;"),
            "greeting": (gr_paper, gr_ink, gr_dim, f"background-image: {tex(gr_tex, 1)}; padding-right: 16px; "
                         f"outline: 1px solid {gold}; outline-offset: -6px;"),
        }
        for kind, (fill, ink, dim, extra) in looks.items():
            sel = f".ask-card.card.ask-look-{kind}"
            dark = _luminance(_rgb_tuple(fill, (1, 1, 1, 1))) < 0.2  # (evergreen, greeting: a light button on them)
            add(f"""
{sel} {{ background-color: {fill}; color: {ink}; {extra} }}
{sel} label, {sel} .heading {{ color: {ink}; }}
{sel} .dim-label {{ color: {dim or ink}; opacity: 0.8; }}
{sel} label link {{ color: {readable(link, fill, ink)}; }}
{sel} button:not(.suggested-action) {{ color: {ink}; background-color: alpha({ink}, 0.10); }}
{sel} button.suggested-action, {sel} button.suggested-action label {{
  background-color: {gold if dark else '#b81a22'}; color: {fill if dark else '#fff8ec'}; }}
{sel} button.suggested-action label {{ background: none; }}
{on_paper(sel, ink)}
""")
            if dark:  # (on_paper's light field under a light ink: unreadable; a field of the ink's tint instead)
                add(f"{sel} entry, {sel} spinbutton {{ background-color: alpha({ink}, 0.12); color: {ink}; }}")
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
            # (each ask's drop tinted as the sidebar's chats are, ask_card_for's)
            for i, tint in enumerate((blob.get("tints") or [])[:TINTS]):
                add(f".ask-card.card.ask-tint-{i} {{ background-image: linear-gradient(to bottom, {gloss} 0, "
                    f"rgba(255,255,255,0) 30%), linear-gradient({rgba(tint, 'transparent')}, "
                    f"{rgba(tint, 'transparent')}), linear-gradient(to bottom, {i0}, {i1}); }}")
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
    add(chrome_css(pkg))
    add(scene_css(pkg))
    add(plain_css(pkg))
    return "\n".join(parts)


def scene_css(pkg):
    """With a scene behind the window: the frame see-through, the inside on glass (clear over the stage)."""
    sk = pkg.skin or {}
    glass = sk.get("glass") or {}
    g_fill, g_edge = rgba(glass.get("fill"), "rgba(9,20,48,0.58)"), rgba(glass.get("edge"), "rgba(255,255,255,0.14)")
    pane = pane_tint(sk)
    header = sk.get("header") or {}
    h_ink, h_shadow = rgba(header.get("ink"), "white"), rgba(header.get("shadow"), "rgba(0,0,0,0.45)")
    title = pkg.font("title")
    title_font = f'font-family: "{title}"; font-weight: normal;' if title else "font-weight: bold;"
    parts = []
    add = parts.append
    # the scene behind the window: the frame see-through, the inside on glass (clear over the stage); a full-screen
    # pane (a chat, the Inbox) on the skin's frosted pane, or clear where glass.pane is 0; the bar's words in the header
    # ink, a field on it (Emission's address) in its own background's
    if pkg.scene:
        inbox_clear = ", window.scene-on.scene-inbox .baude-inside" if pane <= 0 else ""
        add(f"""
window.scene-on, window.scene-on .baude-frame, window.scene-on .baude-frame headerbar,
window.scene-on paned.main-split, window.scene-on paned.main-split > separator,
window.scene-on .session-sidebar, window.scene-on .side-panel {{ background: none; background-color: transparent; }}
window.scene-on .baude-frame headerbar .title, window.scene-on .baude-frame headerbar .subtitle {{ color: {h_ink};
  text-shadow: 0 1px 6px {h_shadow}; }}
window.scene-on .baude-frame headerbar .subtitle {{ opacity: 1; }}
window.scene-on .baude-frame headerbar {{ color: {h_ink}; }}
window.scene-on .baude-frame headerbar entry {{ color: @window_fg_color; }}
window.scene-on .baude-frame headerbar button {{ -gtk-icon-shadow: 0 1px 4px {h_shadow}; text-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .baude-frame headerbar popover,
window.scene-on .baude-frame headerbar popover button {{ -gtk-icon-shadow: none; text-shadow: none; }}
window.scene-on viewswitcher.skin-switcher:not(.skin-shelf):not(.skin-orbs) > button {{ color: {h_ink};
  -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .baude-frame headerbar, window.scene-on .baude-frame headerbar > windowhandle,
window.scene-on .baude-frame headerbar > windowhandle > box {{ background: none; box-shadow: none; border: none; }}
window.scene-on .baude-frame headerbar .title {{ {title_font} font-size: {1.5 if title else 1.1}em; }}
window.scene-on .baude-inside tabbar tab label {{ {title_font} font-size: {1.25 if title else 1}em; }}
window.scene-on .baude-inside {{ background-color: alpha(@view_bg_color, {pane}); border-color: {g_edge}; }}
window.scene-on .baude-sidebar, window.scene-on .side-pages {{ background-color: alpha(@view_bg_color, {pane});
  box-shadow: inset 0 0 0 1px {g_edge}; }}
window.scene-on.scene-home .baude-inside{inbox_clear} {{ background-color: transparent; border-color: transparent; }}
window.scene-on .baude-inside tabbar, window.scene-on .baude-inside tabbar .box,
window.scene-on .baude-frame tabbar, window.scene-on .baude-frame tabbar .box {{ background: none;
  box-shadow: none; }}
window.scene-on.scene-home .composer-box {{ background-color: {g_fill}; box-shadow: 0 0 0 1px {g_edge}; }}
window.scene-on.scene-home .composer-head, window.scene-on.scene-home .composer-box textview,
window.scene-on.scene-home .composer-box text {{ background-color: transparent; }}
window.scene-on.scene-home .status-bar {{ text-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .over-scene {{ background-color: @baude_frame; }}
window.scene-on .over-scene .baude-inside, window.scene-on .baude-inside.over-scene {{
  background-color: @baude_inside; }}
""")
    return "\n".join(parts)


# ---- a plain skin's keys (README-themes.md's "A plain skin"): any skin's, drawn on Baude's own surfaces

def _px(value, fallback):
    try:
        return max(0.0, float(value))
    except (TypeError, ValueError):
        return fallback


def plain_css(pkg):
    """The fonts (fonts.ui, fonts.heading), the buttons (buttons.primary, buttons.send), the picture-less avatars
    (avatars), the corners (shapes) and the empty chat's greeting (welcome), each only where the skin has it."""
    sk = pkg.skin or {}
    parts = []
    add = parts.append
    fonts = sk.get("fonts") or {}
    if (ui := pkg.font("ui")) is not None:  # (inherited: code's own font-family: monospace stays its own)
        add(f'window, popover, tooltip {{ font-family: "{ui}", sans-serif; }}')
    weight = int(_px(fonts.get("headingWeight"), 500))
    if (heading := pkg.font("heading")) is not None:
        add(f'.title-1, .title-2, .chat-greeting, window.dialog .title, dialog .title-2 {{ font-family: "{heading}", serif; '
            f'font-weight: {weight}; letter-spacing: -0.02em; }}')
    buttons = sk.get("buttons") or {}
    primary = buttons.get("primary")
    if primary == "ink":  # (the theme's text colour, its words the window's: off-white on dark, ink on light)
        fill, ink, hover = "@window_fg_color", "@window_bg_color", "mix(@window_fg_color, @window_bg_color, 0.14)"
    elif isinstance(primary, dict):
        fill, ink = rgba(primary.get("fill"), "@accent_bg_color"), rgba(primary.get("ink"), "@accent_fg_color")
        hover = rgba(primary.get("hover"), fill)
    else:
        fill = None
    if fill is not None:
        add(f"""button.suggested-action, button.suggested-action.flat {{ background-color: {fill}; color: {ink}; }}
button.suggested-action:hover {{ background-color: {hover}; }}
button.suggested-action:active {{ background-color: {hover}; }}
button.suggested-action:disabled {{ background-color: alpha({fill}, 0.4); color: alpha({ink}, 0.7); }}""")
    if isinstance(send := buttons.get("send"), dict):
        s_fill, s_ink = rgba(send.get("fill"), "@accent_bg_color"), rgba(send.get("ink"), "#ffffff")
        add(f"""button.composer-send:not(.destructive-action) {{ background-color: {s_fill}; color: {s_ink}; }}
button.composer-send:not(.destructive-action):hover, button.composer-send:not(.destructive-action):active {{
  background-color: {rgba(send.get("hover"), s_fill)}; }}
button.composer-send:disabled:not(.destructive-action) {{ background-color: alpha({s_fill}, 0.45); color: alpha({s_ink}, 0.8); }}""")
    avatars = sk.get("avatars") or {}
    colors = [c for c in (avatars.get("colors") or []) if isinstance(c, str)]
    if colors:  # (libadwaita's .color1 to .color14, picked by the name's hash: mapped onto these, as the phone)
        a_ink = rgba(avatars.get("ink"), "#ffffff")
        add("\n".join(f"avatar.color{i} {{ background-image: none; background-color: {rgba(colors[(i - 1) % len(colors)], 'grey')}; "
                      f"color: {a_ink}; }}" for i in range(1, 15)))
    shapes = sk.get("shapes") or {}
    if (r := shapes.get("control")) is not None:
        r = _px(r, 8)
        add(f"""button:not(.circular):not(.pill):not(.osd), entry, spinbutton, dropdown > button, combobox > box > button,
popover modelbutton, popover contents > list > row, .navigation-sidebar > row {{ border-radius: {r}px; }}""")
    if (r := shapes.get("card")) is not None:
        r = _px(r, 12)
        add(f".card:not(.composer-box), list.boxed-list, popover > contents, popover.menu > contents {{ border-radius: {r}px; }}")
    if (r := shapes.get("composer")) is not None:
        add(f".composer-box {{ border-radius: {_px(r, 16)}px; }}")
    if isinstance(welcome := sk.get("welcome"), dict):
        add(f".chat-greeting {{ font-size: {_px(welcome.get('size'), 40)}px; }}")
    return "\n".join(parts)


_textures = {}  # (a picture of the package's: its Gdk.Texture, once)


def texture(path):
    """A picture of the drawn package's (its path in skin.json) as a Gdk.Texture, read once; None if it can't be."""
    pkg = _state["pkg"]
    full = pkg.file(path) if pkg is not None and isinstance(path, str) else None
    if full is None:
        return None
    if full not in _textures:
        try:
            _textures[full] = Gdk.Texture.new_from_filename(full)
        except Exception as e:  # noqa: BLE001 (a picture that can't be read: Baude's own drawn instead)
            print(f"baude: a theme's picture {path}: {e}", file=sys.stderr)
            _textures[full] = None
    return _textures[full]


def working():
    """skin.json's working: (its picture's texture, spins, pulses, period in s), or None (Baude's own dots and
    spinner)."""
    spec = (_state["skin"] or {}).get("working")
    if not isinstance(spec, dict) or (tex := texture(spec.get("picture"))) is None:
        return None
    motion = str(spec.get("motion") or "spin").split()
    return tex, "spin" in motion, "pulse" in motion, _px(spec.get("period"), 2.4) or 2.4


def draw_working(widget, snapshot, size, now, left=False):
    """The working picture drawn in widget (a square of size px, centred, or at its left), turned and breathing by
    now as skin.json's working says; still with animations off. False without one (the caller draws its own)."""
    look = working()
    if look is None:
        return False
    tex, spins, pulses, period = look
    w, h = widget.get_width(), widget.get_height()
    moving = widget.get_settings().get_property("gtk-enable-animations")
    phase = (now / period) % 1.0 if moving else 0.0
    scale = 1 - 0.12 * (1 - math.cos(2 * math.pi * phase)) / 2 if pulses else 1.0
    alpha = 1 - 0.45 * (1 - math.cos(2 * math.pi * phase)) / 2 if pulses else 1.0
    cx, cy = (size / 2 if left else w / 2), h / 2
    snapshot.save()
    snapshot.translate(Graphene.Point().init(cx, cy))
    if spins:
        snapshot.rotate(360 * phase)
    snapshot.scale(scale, scale)
    if alpha < 1:
        snapshot.push_opacity(alpha)
    rect = Graphene.Rect().init(-size / 2, -size / 2, size, size)
    snapshot.append_scaled_texture(tex, Gsk.ScalingFilter.TRILINEAR, rect)
    if alpha < 1:
        snapshot.pop()
    snapshot.restore()
    return True


class Greeting(Gtk.Box):
    """An empty chat's greeting (skin.json's welcome): the hour's "Good morning" in the heading font, the picture
    before it at the words' height, over the middle of the chat while it has nothing in it."""

    def __init__(self):
        super().__init__(spacing=14, halign=Gtk.Align.CENTER, valign=Gtk.Align.CENTER, can_target=False,
                         visible=False)
        self.add_css_class("chat-greeting-box")
        self.picture = Gtk.Image(valign=Gtk.Align.CENTER)
        self.label = Gtk.Label()
        self.label.add_css_class("chat-greeting")
        self.append(self.picture)
        self.append(self.label)

    def set_look(self, spec):
        tex = texture(spec.get("picture"))
        self.picture.set_from_paintable(tex)
        self.picture.set_visible(tex is not None)
        self.picture.set_pixel_size(round(_px(spec.get("size"), 40) * 1.05))  # (the words' height)

    def follow(self, empty):
        """Shown while the chat's empty, its words the hour's as it's shown."""
        if empty and not self.get_visible():
            from baudelib import wording
            hour = time.localtime().tm_hour
            self.label.set_label(wording.say("chat_greeting." + ("morning" if hour < 12 else
                                                                 "afternoon" if hour < 18 else "evening")))
        if empty != self.get_visible():
            self.set_visible(empty)


def dress_window(win):
    """A Baude window's empty chat greeted (skin.json's welcome) over its chat, or not: added the first time a skin
    with one is drawn, hidden under one without."""
    scroller, transcript = getattr(win, "scroller", None), getattr(win, "transcript", None)
    if scroller is None or transcript is None or not isinstance(scroller.get_parent(), Gtk.Overlay):
        return
    spec = (_state["skin"] or {}).get("welcome")
    greeting = getattr(win, "skin_greeting", None)
    if not isinstance(spec, dict):
        if greeting is not None:
            greeting.follow(False)
        return
    if greeting is None:
        greeting = win.skin_greeting = Greeting()
        scroller.get_parent().add_overlay(greeting)
        ref = weakref.ref(win)

        def check(*_):
            w = ref()
            if w is None or w.skin_greeting is None:
                return
            on = isinstance((_state["skin"] or {}).get("welcome"), dict)
            w.skin_greeting.follow(on and w.transcript.get_first_child() is None)
        win.connect("realize", lambda w: w.get_frame_clock().connect_after("layout", check))
        if win.get_realized():
            win.get_frame_clock().connect_after("layout", check)
    greeting.set_look(spec)
    greeting.follow(transcript.get_first_child() is None)
