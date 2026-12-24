//! A theme package's skin as GTK CSS, for the gtk-rs desktop (themeskin.py's css, bot_css, scene_css, plain_css and
//! chrome_css, ported as they are, so the same selectors dress the same widgets): the sidebar's chats on cards, folder
//! names as titles, the top box on glass, the Inbox row in foil, the Inbox's asks on cards, the side panel's pages as
//! presents on a shelf or as orbs, the window see-through over a scene, a plain skin's fonts, buttons, avatars and
//! corners, and the 3-slice art of Emission's address bar and the tabs.
//!
//! The CSS names files: the package's own pictures (written once into a cache folder the caller gives) and the small
//! pictures themeskin draws (stamps, the tag's hole, perforations, a Bot card's bow and ornaments: [`crate::pictures`],
//! with the `pictures` feature). Which card a chat or an ask is drawn on, and a Bot's look, are picked here too, by
//! the same crc32 as every app's.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

use crate::{Color, LEAF, Look, Theme, pick};

/// What a skin dresses; one with none of these is of the window's chrome only (scrollbars), its theme.css drawing the
/// rest (themeskin.DRESSES).
pub const DRESSES: [&str; 4] = ["surfaces", "cards", "address", "tabs"];
/// The card looks drawn (themeskin.KINDS); another's left as Baude's own.
pub const KINDS: [&str; 10] = [
    "note", "tag", "kraft", "ticket", "airmail", "evergreen", "greeting", "postcard", "letter", "blob",
];
/// A blob card's tints, at most.
pub const TINTS: usize = 8;
const BOT_PAPERS: [&str; 4] = ["greeting", "evergreen", "postcard", "kraft"];
const BOT_TRIMS: [&str; 3] = ["rule", "ribbon", "stamp"];
const BOT_ORNAMENTS: [&str; 4] = ["bauble", "holly", "star", "none"];

/// A Bot card's (paper, trim, ornament).
pub type BotLook = (&'static str, &'static str, &'static str);

/// Every Bot look, in themeskin.BOT_LOOKS's order (so a Bot's pick is the same in every app).
pub fn bot_looks() -> Vec<BotLook> {
    let mut out = Vec::new();
    for orn in BOT_ORNAMENTS {
        for trim in BOT_TRIMS {
            for paper in BOT_PAPERS {
                out.push((paper, trim, orn));
            }
        }
    }
    out
}

pub fn bot_class(look: BotLook) -> String {
    format!("botcard-{}-{}-{}", look.0, look.1, look.2)
}

/// Every class a sidebar row may be given (themeskin.CARD_CLASSES): taken off before it's dressed again.
pub fn card_classes() -> Vec<String> {
    let mut out: Vec<String> = [
        "skin-card",
        "card-top",
        "card-bottom",
        "skin-folder",
        "skin-glass",
        "skin-blob",
    ]
    .map(String::from)
    .to_vec();
    out.extend(KINDS.iter().map(|k| format!("card-{k}")));
    out.extend((0..TINTS).map(|i| format!("blob-tint-{i}")));
    out.extend(bot_looks().into_iter().map(bot_class));
    out
}

/// Every class an ask's card may be given (themeskin.ASK_CLASSES).
pub fn ask_classes() -> Vec<String> {
    KINDS
        .iter()
        .map(|k| format!("ask-look-{k}"))
        .chain((0..TINTS).map(|i| format!("ask-tint-{i}")))
        .collect()
}

impl Look {
    /// The skin's own looks are drawn on the app's surfaces (cards, glass, foil): it dresses something, and isn't
    /// plain (themeskin.paper_skin).
    pub fn paper(&self) -> bool {
        self.drawn && self.dressed()
    }

    /// A Bot's card look under this skin, by its id; None where Bots aren't on paper (a blob's liquid glass).
    pub fn bot_look(&self, key: &str) -> Option<BotLook> {
        let bot = self.cards.get("bot").map_or("greeting", String::as_str);
        (KINDS.contains(&bot) && bot != "blob").then(|| *pick(key, &bot_looks()))
    }

    /// The cards an ask may be drawn on: the sidebar's postcard, then its leaf cards, those drawn here.
    pub fn ask_cards(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let group = self
            .cards
            .get("group")
            .cloned()
            .unwrap_or_else(|| "postcard".into());
        let leaf: Vec<String> = if self.leaf.is_empty() {
            LEAF.map(String::from).to_vec()
        } else {
            self.leaf.clone()
        };
        for kind in std::iter::once(group).chain(leaf) {
            if KINDS.contains(&kind.as_str()) && kind != "blob" && !out.contains(&kind) {
                out.push(kind);
            }
        }
        if out.is_empty() {
            out.push("postcard".into());
        }
        out
    }

    /// (kind, tint): the card an ask is drawn on, picked by key (its Bot's chat's id, else its own: as the phone's
    /// Skin.askCard); under a blob Inbox, a blob and its tint. None without a paper skin.
    pub fn ask_card_for(&self, key: &str) -> Option<(String, Option<usize>)> {
        if !self.paper() {
            return None;
        }
        if self.surface("inbox") == Some("blob")
            && let Some(blob) = &self.blob
        {
            let n = blob.tints.len().min(TINTS);
            let tint = (n > 0).then(|| *pick(key, &(0..n).collect::<Vec<_>>()));
            return Some(("blob".into(), tint));
        }
        Some((pick(key, &self.ask_cards()).clone(), None))
    }

    /// The side panel's switcher: "shelf" (presents), "orbs", or None (Baude's own).
    pub fn switcher(&self) -> Option<&'static str> {
        if !self.drawn {
            return None;
        }
        if self.surface("bottomBar") == Some("orbs") && self.orbs.is_some() {
            Some("orbs")
        } else if self.shelf.is_some() {
            Some("shelf")
        } else {
            None
        }
    }
}

/// A colour as themeskin.rgba writes it: rgb(r,g,b), or rgba(r,g,b,a) with a in three places.
pub fn rgba(color: Color) -> String {
    let [r, g, b, a] = color.0;
    if a == 255 {
        format!("rgb({r},{g},{b})")
    } else {
        format!("rgba({r},{g},{b},{:.3})", f32::from(a) / 255.0)
    }
}

pub(crate) fn rgb_f(c: Color) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(c.0[i]) / 255.0)
}

pub(crate) fn luminance(rgb: [f64; 3]) -> f64 {
    let lin = rgb.map(|c| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

/// fg as it reads on bg: itself if it's 4.5:1 against it, else moved toward ink only as far as that takes
/// (themeskin.readable: a gold link on a cream postcard was all but invisible).
pub fn readable(fg: Color, bg: Color, ink: Color) -> String {
    rgba(readable_color(fg, bg, ink))
}

/// The same contrast adjustment for native text and links without a CSS round trip.
pub fn readable_color(fg: Color, bg: Color, ink: Color) -> Color {
    readable_at(4.5, fg, bg, ink)
}

/// readable_color, to another contrast than 4.5:1 (`least`:1).
pub fn readable_at(least: f64, fg: Color, bg: Color, ink: Color) -> Color {
    let (f, b, k) = (rgb_f(fg), rgb_f(bg), rgb_f(ink));
    let lb = luminance(b);
    for step in 0..=10 {
        let t = f64::from(step) / 10.0;
        let c = [0, 1, 2].map(|i| f[i] + (k[i] - f[i]) * t);
        let lc = luminance(c);
        if (lc.max(lb) + 0.05) / (lc.min(lb) + 0.05) >= least {
            let [r, g, b] = c.map(|x| (x * 255.0).round() as u8);
            return Color([r, g, b, 255]);
        }
    }
    ink
}

/// What a form puts on a paper card (themeskin.on_paper).
fn on_paper(card: &str, ink: &str) -> String {
    let tint = format!("alpha({ink}, 0.06)");
    let field = "rgba(255,255,255,0.55)";
    format!(
        "{card} list.boxed-list {{ background-color: {tint}; box-shadow: inset 0 0 0 1px alpha({ink}, 0.16); }}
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
  background-color: alpha(@popover_fg_color, 0.08); box-shadow: none; }}"
    )
}

fn url(path: &Path) -> String {
    format!(
        "url(\"file://{}\")",
        path.to_string_lossy().replace('"', "\\\"")
    )
}

/// A float as Python's str() writes it (14.0, 1.45): CSS takes either, and the Python app's CSS reads the same.
fn num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

/// A theme's skin as CSS, its pictures written into dir (made if it isn't there).
pub struct SkinCss<'a> {
    theme: &'a Theme,
    look: Look,
    sk: Map<String, Value>,
    dir: PathBuf,
}

impl<'a> SkinCss<'a> {
    pub fn new(theme: &'a Theme, dir: &Path) -> Self {
        let sk = theme
            .artwork()
            .and_then(|a| a.skin.as_ref())
            .map(|s| s.properties.clone())
            .unwrap_or_default();
        Self {
            theme,
            look: theme.look(),
            sk,
            dir: dir.to_owned(),
        }
    }

    pub fn look(&self) -> &Look {
        &self.look
    }

    /// Whether a provider's drawn at all (themeskin.apply): a skin that dresses something, or a scene.
    pub fn wanted(&self) -> bool {
        self.look.drawn
            || self
                .theme
                .artwork()
                .is_some_and(|a| a.scene_for_window().is_some())
    }

    /// The CSS, all of it (themeskin.css): a plain skin's keys and the chrome's art only, for a plain skin.
    pub fn css(&self) -> String {
        if !self.look.dressed() {
            return [self.plain_css(), self.chrome_css()].join("\n");
        }
        self.dressed_css()
    }

    fn get(&self, key: &str) -> &Value {
        self.sk.get(key).unwrap_or(&Value::Null)
    }

    /// A package file as a file on disk (written once into dir/assets): None if the package hasn't it.
    pub fn file(&self, value: &Value) -> Option<PathBuf> {
        let path = value.as_str()?;
        let bytes = self.theme.artwork()?.asset(path)?;
        let out = self.dir.join("assets").join(path);
        if !out.is_file() {
            std::fs::create_dir_all(out.parent()?).ok()?;
            let tmp = out.with_extension("new");
            std::fs::write(&tmp, bytes).ok()?;
            std::fs::rename(&tmp, &out).ok()?;
        }
        Some(out)
    }

    fn tex(&self, value: &Value) -> String {
        self.file(value).map_or_else(|| "none".into(), |p| url(&p))
    }

    fn opt(value: &Value) -> Option<Color> {
        value.as_str().and_then(Color::from_skin)
    }

    fn color(value: &Value, fallback: &str) -> String {
        Self::opt(value).map_or_else(|| fallback.into(), rgba)
    }

    fn title_font(&self) -> (String, bool) {
        match self.look.fonts.get("title") {
            Some(title) => (
                format!("font-family: \"{title}\"; font-weight: normal;"),
                true,
            ),
            None => ("font-weight: bold;".into(), false),
        }
    }

    fn pic(&self, name: &str) -> String {
        url(&self.dir.join(format!("{name}.png")))
    }

    fn dressed_css(&self) -> String {
        #[cfg(feature = "pictures")]
        let _ = crate::pictures::draw(&self.look, &self.sk, &self.dir);
        let look = &self.look;
        let paper = |key: &str| {
            let p = look.papers.get(key).expect("every paper's resolved");
            let raw = self.get(key);
            (
                p.paper,
                p.ink,
                p.dim,
                self.tex(&raw["texture"]),
                f64::from(p.radius),
            )
        };
        let (pc_paper, pc_ink, pc_dim, pc_tex, pc_r) = paper("postcard");
        let (kr_paper, kr_ink, kr_dim, kr_tex, _) = paper("kraft");
        let (ev_paper, ev_ink, ev_dim, ev_tex, _) = paper("evergreen");
        let (gr_paper, gr_ink, gr_dim, gr_tex, _) = paper("greeting");
        let gold_c = look
            .gold
            .unwrap_or_else(|| Color::from_skin("#ffd36b").unwrap());
        let gold = look.gold.map_or_else(|| "rgb(255,211,107)".into(), rgba);
        let link = gold_c;
        let glass = self.get("glass");
        let g_fill = Self::color(&glass["fill"], "rgba(9,20,48,0.58)");
        let g_edge = Self::color(&glass["edge"], "rgba(255,255,255,0.14)");
        let g_r = glass["radius"].as_f64().unwrap_or(14.0);
        let header = self.get("header");
        let h_ink = Self::color(&header["ink"], "white");
        let h_shadow = Self::color(&header["shadow"], "rgba(0,0,0,0.45)");
        let (title_font, has_title) = self.title_font();
        let r = ".session-sidebar list.navigation-sidebar > row";
        let mut parts: Vec<String> = Vec::new();
        let (p_paper, p_ink) = (rgba(pc_paper), rgba(pc_ink));

        parts.push(format!(
            "
.session-sidebar list.navigation-sidebar {{ background: none; }}
{r}.skin-card {{
  margin: 0 8px; padding: 5px 10px; border-radius: 0; min-height: 26px;
  background-color: {p_paper}; color: {p_ink}; box-shadow: none; }}
{r}.skin-card.card-top {{ margin-top: 8px; border-top-left-radius: 4px;
  border-top-right-radius: 4px; padding-top: 7px; }}
{r}.skin-card.card-bottom {{ border-bottom-left-radius: 4px;
  border-bottom-right-radius: 4px; padding-bottom: 7px; box-shadow: 0 3px 5px -1px rgba(0,0,0,0.45); }}
{r}.skin-card label {{ color: inherit; }}
{r}.skin-card .dim-label {{ opacity: 0.6; }}
{r}.skin-card:hover {{ filter: brightness(1.04); }}
{r}.skin-card:selected {{
  box-shadow: inset 0 0 0 2px {gold}, 0 3px 6px rgba(0,0,0,0.5); }}
{r}.skin-card .bot-name {{ {title_font} font-size: 1.25em; }}
"
        ));
        for (kind, fill, ink, tex) in [
            ("postcard", pc_paper, pc_ink, &pc_tex),
            ("note", pc_paper, pc_ink, &pc_tex),
            ("ticket", pc_paper, pc_ink, &pc_tex),
            ("airmail", pc_paper, pc_ink, &pc_tex),
            ("letter", pc_paper, pc_ink, &pc_tex),
            ("kraft", kr_paper, kr_ink, &kr_tex),
            ("tag", kr_paper, kr_ink, &kr_tex),
            ("evergreen", ev_paper, ev_ink, &ev_tex),
            ("greeting", gr_paper, gr_ink, &gr_tex),
        ] {
            parts.push(format!(
                "{r}.card-{kind} {{ background-color: {}; color: {}; background-image: {tex}; background-repeat: repeat; }}",
                rgba(fill),
                rgba(ink)
            ));
            parts.push(format!(
                "{r}.card-{kind} label link {{ color: {}; }}",
                readable(link, fill, ink)
            ));
        }
        let (perf, stamp_pm, stub, hole) = (
            self.pic("perforation"),
            self.pic("stamp-postmarked"),
            self.pic("stub"),
            self.pic("tag-hole"),
        );
        parts.push(format!("
{r}.card-postcard {{ padding-right: 44px;
  background-image: {perf}, {pc_tex};
  background-position: calc(100% - 40px) 0, 0 0; background-repeat: repeat-y, repeat; background-size: 1px 6px, auto; }}
{r}.card-postcard.card-top {{
  background-image: {stamp_pm}, {perf}, {pc_tex};
  background-position: calc(100% - 4px) 2px, calc(100% - 40px) 0, 0 0; background-repeat: no-repeat, repeat-y, repeat;
  background-size: 34px 34px, 1px 6px, auto; min-height: 30px; }}
{r}.card-note {{ border-left: 4px solid {gold}; padding-left: 8px; }}
{r}.card-ticket {{ padding-right: 40px;
  background-image: {stub}, {perf}, {pc_tex};
  background-position: calc(100% - 12px) center, calc(100% - 34px) 0, 0 0;
  background-repeat: no-repeat, repeat-y, repeat;
  background-size: 10px 10px, 1px 6px, auto; }}
{r}.card-airmail {{ border: 4px solid transparent;
  border-image: repeating-linear-gradient(-45deg, #c8261d 0, #c8261d 6px, transparent 6px, transparent 12px,
    #2b4c9a 12px, #2b4c9a 18px, transparent 18px, transparent 24px) 4; padding: 3px 7px; }}
{r}.card-tag {{ padding-left: 24px;
  background-image: {hole}, {kr_tex}; background-position: 0 center, 0 0;
  background-repeat: no-repeat, repeat; background-size: 20px 24px, auto; }}
{r}.card-letter {{ padding-left: 24px;
  background-image: linear-gradient(rgba(200,38,29,0.47), rgba(200,38,29,0.47)),
    repeating-linear-gradient(to bottom, transparent 0, transparent 18px, rgba(43,76,154,0.2) 18px,
    rgba(43,76,154,0.2) 19px), {pc_tex};
  background-position: 16px 0, 0 4px, 0 0; background-size: 1px 100%, 100% 19px, auto;
  background-repeat: repeat-y, repeat, repeat; }}
{r}.card-evergreen, {r}.card-greeting {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), none;
  background-position: 4px 0, calc(100% - 4px) 0, 0 0; background-size: 1px 100%, 1px 100%, auto;
  background-repeat: no-repeat; }}
{r}.card-evergreen.card-top, {r}.card-greeting.card-top {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold});
  background-position: 4px 4px, calc(100% - 4px) 4px, 4px 4px;
  background-size: 1px 100%, 1px 100%, calc(100% - 8px) 1px; }}
{r}.card-evergreen.card-bottom, {r}.card-greeting.card-bottom {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold});
  background-position: 4px calc(100% - 4px), calc(100% - 4px) calc(100% - 4px), 4px calc(100% - 4px);
  background-size: 1px 100%, 1px 100%, calc(100% - 8px) 1px; }}
{r}.card-evergreen.card-top.card-bottom, {r}.card-greeting.card-top.card-bottom {{
  background-image: linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}), linear-gradient({gold}, {gold}),
    linear-gradient({gold}, {gold});
  background-position: 4px 4px, calc(100% - 4px) 4px, 4px 4px, 4px calc(100% - 4px);
  background-size: 1px calc(100% - 8px), 1px calc(100% - 8px), calc(100% - 8px) 1px, calc(100% - 8px) 1px; }}
"));
        let textures = [
            ("greeting", gr_tex.clone()),
            ("evergreen", ev_tex.clone()),
            ("postcard", pc_tex.clone()),
            ("kraft", kr_tex.clone()),
        ];
        parts.push(
            bot_looks()
                .into_iter()
                .map(|bl| self.bot_css(bl, &textures))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let folder_size = if has_title { "1.45" } else { "1.2" };
        parts.push(format!("
{r}.skin-folder {{ background: none; box-shadow: none; margin-top: 10px; }}
.session-sidebar row.skin-folder .sidebar-folder, window.scene-on .session-sidebar .sidebar-folder {{ {title_font}
  font-size: {folder_size}em; opacity: 1; color: {h_ink}; text-shadow: 0 2px 8px {h_shadow}; }}
.session-sidebar row.skin-folder .sidebar-folder.current {{ color: {gold}; }}
.session-sidebar row.skin-folder button {{ color: {h_ink}; -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .session-sidebar .sidebar-header button {{ text-shadow: 0 1px 4px {h_shadow};
  -gtk-icon-shadow: 0 1px 4px {h_shadow}; }}
window.scene-on .session-sidebar button.books-tab:not(.active) {{ opacity: 0.85; }}
.session-sidebar .skin-glass {{ background-color: {g_fill}; border: 1px solid {g_edge}; border-radius: {}px;
  padding: 6px; color: white; }}
.session-sidebar .skin-glass entry {{ background-color: rgba(255,255,255,0.1); }}
.session-sidebar .skin-glass entry text {{ background: none; }}
", num(g_r)));
        let foil = self.get("foil");
        let foil_size = if has_title { "1.2" } else { "1" };
        parts.push(format!("
.session-sidebar button.skin-foil {{ background-image: radial-gradient(circle at 20% 0%, {},
    {} 120%); border-radius: {}px;
  outline: 1.5px solid {}; outline-offset: -5px;
  box-shadow: inset 0 0 0 7px transparent, 0 3px 6px rgba(0,0,0,0.45); min-height: 34px; margin: 2px 0; }}
.session-sidebar button.skin-foil label, .session-sidebar button.skin-foil image {{ color: {}; }}
.session-sidebar button.skin-foil label {{ {title_font} font-size: {foil_size}em; }}
.session-sidebar button.skin-foil:hover {{ filter: brightness(1.08); }}
",
            Self::color(&foil["from"], "#a3141c"), Self::color(&foil["to"], "#5e0b10"),
            num(foil["radius"].as_f64().unwrap_or(6.0)), Self::color(&foil["rule"], "#e6bd5a"),
            Self::color(&foil["ink"], "#f7dc8a")));
        let blob_inbox = look.surface("inbox") == Some("blob") && look.blob.is_some();
        if !blob_inbox {
            let pc_dim_s = pc_dim.map_or_else(|| p_ink.clone(), rgba);
            parts.push(format!("
.ask-card.card {{ background-color: {p_paper}; color: {p_ink}; border-radius: {}px;
  background-image: {stamp_pm}, {perf}, {pc_tex};
  background-position: calc(100% - 8px) 6px, calc(100% - 50px) 0, 0 0; background-repeat: no-repeat, repeat-y, repeat;
  background-size: 34px 34px, 1px 6px, auto; padding-right: 58px;
  box-shadow: 0 4px 10px rgba(0,0,0,0.45); border: none; }}
.ask-card.card label, .ask-card.card .heading {{ color: {p_ink}; }}
.ask-card.card .heading {{ {title_font} font-size: 1.3em; }}
.ask-card.card .dim-label {{ color: {pc_dim_s}; opacity: 0.8; }}
.ask-card.card label link {{ color: {}; }}
.ask-card.card .sender-from link {{ color: inherit; }}
.ask-card.card button:not(.suggested-action) {{ color: {p_ink}; background-color: rgba(60,30,20,0.08); }}
.ask-card.card button.suggested-action {{ background-color: #b81a22; color: #fff8ec; }}
{}
", num(pc_r), readable(link, pc_paper, pc_ink), on_paper(".ask-card.card", &p_ink)));
            let looks: Vec<(&str, Color, Color, Option<Color>, String)> = vec![
                ("note", pc_paper, pc_ink, pc_dim, format!("background-image: {pc_tex}; border-left: 6px solid {gold}; padding-left: 12px; padding-right: 16px;")),
                ("ticket", pc_paper, pc_ink, pc_dim, format!("padding-right: 52px;
  background-image: {stub}, {perf}, {pc_tex};
  background-position: calc(100% - 14px) center, calc(100% - 40px) 0, 0 0;
  background-repeat: no-repeat, repeat-y, repeat; background-size: 12px 12px, 1px 6px, auto;")),
                ("airmail", pc_paper, pc_ink, pc_dim, format!("background-image: {pc_tex}; padding: 10px 12px 12px 12px;
  border: 6px solid transparent; border-image: repeating-linear-gradient(-45deg, #c8261d 0, #c8261d 8px,
    transparent 8px, transparent 16px, #2b4c9a 16px, #2b4c9a 24px, transparent 24px, transparent 32px) 6;")),
                ("letter", pc_paper, pc_ink, pc_dim, format!("padding-left: 32px; padding-right: 16px;
  background-image: linear-gradient(rgba(200,38,29,0.47), rgba(200,38,29,0.47)),
    repeating-linear-gradient(to bottom, transparent 0, transparent 21px, rgba(43,76,154,0.2) 21px,
    rgba(43,76,154,0.2) 22px), {pc_tex};
  background-position: 20px 0, 0 6px, 0 0; background-size: 1px 100%, 100% 22px, auto;
  background-repeat: repeat-y, repeat, repeat;")),
                ("kraft", kr_paper, kr_ink, kr_dim, format!("background-image: {kr_tex}; padding-right: 16px;")),
                ("tag", kr_paper, kr_ink, kr_dim, format!("padding-left: 34px; padding-right: 16px;
  background-image: {hole}, {kr_tex}; background-position: 4px 18px, 0 0;
  background-repeat: no-repeat, repeat; background-size: 20px 24px, auto;")),
                ("evergreen", ev_paper, ev_ink, ev_dim, format!("background-image: {ev_tex}; padding-right: 16px; outline: 1px solid {gold}; outline-offset: -6px;")),
                ("greeting", gr_paper, gr_ink, gr_dim, format!("background-image: {gr_tex}; padding-right: 16px; outline: 1px solid {gold}; outline-offset: -6px;")),
            ];
            for (kind, fill, ink, dim, extra) in looks {
                let sel = format!(".ask-card.card.ask-look-{kind}");
                let dark = luminance(rgb_f(fill)) < 0.2;
                let (f, i) = (rgba(fill), rgba(ink));
                let d = dim.map_or_else(|| i.clone(), rgba);
                let (btn, btn_ink) = if dark {
                    (gold.clone(), f.clone())
                } else {
                    ("#b81a22".into(), "#fff8ec".to_string())
                };
                parts.push(format!("
{sel} {{ background-color: {f}; color: {i}; {extra} }}
{sel} label, {sel} .heading {{ color: {i}; }}
{sel} .dim-label {{ color: {d}; opacity: 0.8; }}
{sel} label link {{ color: {}; }}
{sel} button:not(.suggested-action) {{ color: {i}; background-color: alpha({i}, 0.10); }}
{sel} button.suggested-action, {sel} button.suggested-action label {{
  background-color: {btn}; color: {btn_ink}; }}
{sel} button.suggested-action label {{ background: none; }}
{}
", readable(link, fill, ink), on_paper(&sel, &i)));
                if dark {
                    parts.push(format!("{sel} entry, {sel} spinbutton {{ background-color: alpha({i}, 0.12); color: {i}; }}"));
                }
            }
        }
        if let Some(blob) = &look.blob {
            let (f0, f1) = (rgba(blob.fill[0]), rgba(blob.fill[1]));
            let (rim, gloss, shadow) = (rgba(blob.rim), rgba(blob.gloss), rgba(blob.shadow));
            let (b_ink, b_dim) = (rgba(blob.ink), rgba(blob.dim));
            let b_r = num(f64::from(blob.radius));
            let blook = format!("background-color: transparent;
  background-image: radial-gradient(circle at 16px 9px, rgba(255,255,255,0.95) 0, rgba(255,255,255,0) 6px),
    linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 45%), linear-gradient(to bottom, {f0}, {f1});
  box-shadow: inset 0 1px 0 {rim}, inset 0 0 0 1px alpha({rim}, 0.55), 0 6px 14px -4px {shadow};
  color: {b_ink};");
            parts.push(format!("
{r}.card-blob {{ {blook} margin-left: 8px; margin-right: 8px; }}
{r}.card-blob.card-top {{ border-top-left-radius: {b_r}px; border-top-right-radius: {b_r}px; }}
{r}.card-blob.card-bottom {{ border-bottom-left-radius: {b_r}px; border-bottom-right-radius: {b_r}px;
  box-shadow: inset 0 1px 0 {rim}, inset 0 0 0 1px alpha({rim}, 0.55), 0 6px 14px -4px {shadow}; }}
{r}.card-blob .dim-label {{ color: {b_dim}; opacity: 1; }}
{r}.card-blob label link {{ color: {}; }}
.session-sidebar .skin-blob {{ {blook} border-radius: {b_r}px; padding: 6px; }}
.session-sidebar .skin-blob label, .session-sidebar .skin-blob image {{ color: {b_ink}; }}
.session-sidebar .skin-blob entry {{ background-color: rgba(255,255,255,0.45); color: {b_ink}; }}
", readable(link, blob.fill[0], blob.ink)));
            let (i0, i1) = (rgba(blob.inbox[0]), rgba(blob.inbox[1]));
            let inbox_ink = rgba(blob.inbox_ink);
            parts.push(format!("
.session-sidebar button.skin-blob-row {{ {blook} border-radius: {b_r}px; min-height: 32px; margin: 2px 0;
  background-image: linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 45%),
    linear-gradient(to bottom, {i0}, {i1}); }}
.session-sidebar button.skin-blob-row label, .session-sidebar button.skin-blob-row image {{
  color: {inbox_ink}; }}
"));
            for (i, tint) in blob.tints.iter().take(TINTS).enumerate() {
                let t = rgba(*tint);
                parts.push(format!("{r}.card-blob.blob-tint-{i} {{ background-image: radial-gradient(circle at 16px 9px, rgba(255,255,255,0.95) 0, rgba(255,255,255,0) 6px), linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 45%), linear-gradient({t}, {t}), linear-gradient(to bottom, {f0}, {f1}); }}"));
            }
            if look.surface("inbox") == Some("blob") {
                parts.push(format!("
.ask-card.card {{ {blook} border-radius: {b_r}px; border: none;
  background-image: linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 30%), linear-gradient(to bottom, {i0}, {i1}); }}
.ask-card.card label, .ask-card.card .heading {{ color: {inbox_ink}; }}
.ask-card.card .heading {{ {title_font} }}
.ask-card.card .dim-label {{ color: {b_dim}; opacity: 1; }}
.ask-card.card label link {{ color: {}; }}
{}
.ask-card.card .sender-from link {{ color: inherit; }}
", readable(link, blob.inbox[1], blob.inbox_ink), on_paper(".ask-card.card", &inbox_ink)));
                for (i, tint) in blob.tints.iter().take(TINTS).enumerate() {
                    let t = rgba(*tint);
                    parts.push(format!(".ask-card.card.ask-tint-{i} {{ background-image: linear-gradient(to bottom, {gloss} 0, rgba(255,255,255,0) 30%), linear-gradient({t}, {t}), linear-gradient(to bottom, {i0}, {i1}); }}"));
                }
            }
        }
        if let Some(orbs) = &look.orbs {
            let bar = look.blob.as_ref().map_or_else(
                || [Color::from_skin("#8cffffff").unwrap(), Color::from_skin("#66d2f1ff").unwrap()],
                |b| b.bar,
            );
            let orb = |c: &[Color]| {
                format!(
                    "radial-gradient(circle at 50% 78%, {} 0, {} 45%, {} 100%)",
                    rgba(c[c.len() - 1]),
                    rgba(c[c.len() / 2]),
                    rgba(c[0])
                )
            };
            parts.push(format!("
viewswitcher.skin-orbs {{ background-image: linear-gradient(to bottom, {}, {});
  border-radius: 26px; padding: 4px 8px; box-shadow: inset 0 1px 0 rgba(255,255,255,0.9), 0 4px 12px -4px rgba(0,40,90,0.3); }}
viewswitcher.skin-orbs > button {{ background: none; box-shadow: none; min-width: 52px; padding: 2px 2px 0; }}
viewswitcher.skin-orbs > button image {{ -gtk-icon-size: 18px; padding: 9px; border-radius: 999px;
  color: {}; background-image: linear-gradient(to bottom, rgba(255,255,255,0.75) 0,
  rgba(255,255,255,0) 48%), {}; box-shadow: inset 0 0 0 1px rgba(255,255,255,0.6),
  0 3px 6px {}; }}
viewswitcher.skin-orbs > button:checked image {{ padding: 12px; background-image: linear-gradient(to bottom,
  rgba(255,255,255,0.8) 0, rgba(255,255,255,0) 48%), {}; }}
viewswitcher.skin-orbs > button label {{ color: {}; font-size: 0.8em; }}
", rgba(bar[0]), rgba(bar[1]), rgba(orbs.icon), orb(&orbs.idle), rgba(orbs.shadow), orb(&orbs.colors), rgba(orbs.ink)));
        }
        if let Some(shelf) = &look.shelf {
            let raw = self.get("shelf");
            let wood = self.tex(&raw["wood"]);
            let snow = rgba(shelf.snow);
            let (tag, tag_ink, twine) = (rgba(shelf.tag), rgba(shelf.tag_ink), rgba(shelf.twine));
            parts.push(format!("
viewswitcher.skin-shelf {{ background-image: linear-gradient(to bottom, transparent calc(100% - 24px),
    {snow} calc(100% - 24px), {snow} calc(100% - 20px),
    transparent calc(100% - 20px), transparent calc(100% - 4px), rgba(0,0,0,0.35) calc(100% - 4px)), {wood};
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
"));
        }
        parts.push(self.chrome_css());
        parts.push(self.scene_css());
        parts.push(self.plain_css());
        parts.join("\n")
    }

    /// A Bot look's card: its trim and, on its top piece, its ornament over its paper's texture (themeskin.bot_css).
    fn bot_css(&self, look: BotLook, textures: &[(&str, String)]) -> String {
        let r = ".session-sidebar list.navigation-sidebar > row";
        let (paper, trim, orn) = look;
        let tone = if matches!(paper, "greeting" | "evergreen") {
            "gold"
        } else {
            "red"
        };
        let gold = self
            .look
            .gold
            .map_or_else(|| "rgb(255,211,107)".into(), rgba);
        let ribbon = if tone == "gold" {
            gold.clone()
        } else {
            Self::color(&self.get("postcard")["stamp"], "rgb(200,38,29)")
        };
        let texture = textures
            .iter()
            .find(|(p, _)| *p == paper)
            .map(|(_, t)| t.clone())
            .filter(|t| t != "none");
        let layers = |top: bool, bottom: bool| {
            let mut out: Vec<(String, String, String, &str)> = Vec::new();
            if orn != "none" && top {
                let (pos, size) = match orn {
                    "bauble" => ("calc(100% - 46px) 0", "18px 32px"),
                    "holly" => ("calc(100% - 44px) 4px", "24px 20px"),
                    _ => ("calc(100% - 46px) 6px", "20px 20px"),
                };
                out.push((
                    self.pic(&format!("{orn}-{tone}")),
                    pos.into(),
                    size.into(),
                    "no-repeat",
                ));
            }
            match trim {
                "stamp" => {
                    if top {
                        out.push((
                            self.pic("stamp-postmarked"),
                            "calc(100% - 4px) 2px".into(),
                            "34px 34px".into(),
                            "no-repeat",
                        ));
                    }
                    out.push((
                        self.pic("perforation"),
                        "calc(100% - 40px) 0".into(),
                        "1px 6px".into(),
                        "repeat-y",
                    ));
                }
                "ribbon" => {
                    if top {
                        out.push((
                            self.pic(&format!("bow-{tone}")),
                            "calc(100% - 4px) 0".into(),
                            "38px 26px".into(),
                            "no-repeat",
                        ));
                    }
                    out.push((format!("linear-gradient(to right, rgba(0,0,0,0.25) 0, rgba(0,0,0,0.25) 1px, {ribbon} 1px, {ribbon} 9px, rgba(0,0,0,0.25) 9px)"),
                              "calc(100% - 18px) 0".into(), "10px 100%".into(), "no-repeat"));
                }
                _ => {
                    let line = format!("linear-gradient({gold}, {gold})");
                    let y0 = if top { "4px" } else { "0" };
                    let h = if bottom {
                        if top {
                            "calc(100% - 8px)"
                        } else {
                            "calc(100% - 4px)"
                        }
                    } else {
                        "100%"
                    };
                    out.push((line.clone(), format!("4px {y0}"), format!("1px {h}"), "no-repeat"));
                    out.push((
                        line.clone(),
                        format!("calc(100% - 4px) {y0}"),
                        format!("1px {h}"),
                        "no-repeat",
                    ));
                    if top {
                        out.push((
                            line.clone(),
                            "4px 4px".into(),
                            "calc(100% - 8px) 1px".into(),
                            "no-repeat",
                        ));
                    }
                    if bottom {
                        out.push((
                            line,
                            "4px calc(100% - 4px)".into(),
                            "calc(100% - 8px) 1px".into(),
                            "no-repeat",
                        ));
                    }
                }
            }
            if let Some(t) = &texture {
                out.push((t.clone(), "0 0".into(), "auto".into(), "repeat"));
            }
            out
        };
        let class = bot_class(look);
        let mut rules = Vec::new();
        for (sel, top, bottom) in [
            ("", false, false),
            (".card-top", true, false),
            (".card-bottom", false, true),
            (".card-top.card-bottom", true, true),
        ] {
            let ls = layers(top, bottom);
            let join = |f: &dyn Fn(&(String, String, String, &str)) -> String| {
                ls.iter().map(f).collect::<Vec<_>>().join(", ")
            };
            rules.push(format!(
                "{r}.skin-card.{class}{sel} {{ padding-right: 66px; background-image: {}; background-position: {}; background-size: {}; background-repeat: {}; }}",
                join(&|x| x.0.clone()),
                join(&|x| x.1.clone()),
                join(&|x| x.2.clone()),
                join(&|x| x.3.to_string())
            ));
        }
        rules.join("\n")
    }

    /// A picture at 1x with its 2x, as CSS's image (themeskin._scaled).
    fn scaled(&self, spec: &Value, key: &str) -> Option<String> {
        let one = self.file(&spec[key])?;
        Some(match self.file(&spec[format!("{key}2x")]) {
            Some(two) => format!("-gtk-scaled({}, {})", url(&one), url(&two)),
            None => url(&one),
        })
    }

    /// sel on a skin's 3-slice art (themeskin.three_slice).
    fn three_slice(&self, sel: &str, spec: &Value, art: &str, middle: &str, ink: &str) -> String {
        let Some(source) = self.scaled(spec, art) else {
            return String::new();
        };
        let ints = |v: &Value, n: usize| -> Option<Vec<i64>> {
            match v {
                Value::Null => Some(vec![0; n]),
                Value::Array(a) if a.len() == n => a.iter().map(Value::as_i64).collect(),
                _ => None,
            }
        };
        let (Some(slice), Some(pad)) = (ints(&spec["slice"], 2), ints(&spec["padding"], 4)) else {
            return String::new();
        };
        let (left, right) = (slice[0], slice[1]);
        let (top, pr, bottom, pl) = (pad[0], pad[1], pad[2], pad[3]);
        let height = spec["height"].as_i64().unwrap_or(0);
        let ground = match self.scaled(spec, middle) {
            Some(under) => format!(
                "background-image: {under}; background-repeat: no-repeat; background-position: {}px 0; background-size: calc(100% - {}px) 100%;",
                left - 1,
                left + right - 2
            ),
            None => "background: none;".into(),
        };
        format!(
            "{sel} {{ background-color: transparent; {ground} box-shadow: none; outline: none; border: none;
  border-radius: 0; border-image-source: {source}; border-image-slice: {height} {right} 0 {left};
  border-image-width: {height}px {right}px 0 {left}px; border-image-repeat: round stretch;
  min-height: {}px; padding: {top}px {pr}px {bottom}px {pl}px;
  color: {}; }}",
            (height - top - bottom).max(0),
            Self::color(&spec[ink], "inherit")
        )
    }

    /// Emission's address bar and the tabs on the skin's art (themeskin.chrome_css).
    pub fn chrome_css(&self) -> String {
        let (address, tabs) = (self.get("address"), self.get("tabs"));
        let mut parts = Vec::new();
        let rule = self.three_slice(
            "entry.skin-address, entry.skin-address:focus-within",
            address,
            "art",
            "middle",
            "ink",
        );
        if !rule.is_empty() {
            let ink = Self::color(&address["ink"], "currentColor");
            parts.push(format!(
                "{rule}
entry.skin-address > text {{ color: {ink}; caret-color: {ink}; }}
entry.skin-address > text > placeholder {{ color: alpha({ink}, 0.6); }}
entry.skin-address > text > selection {{ background-color: alpha({ink}, 0.22); color: {ink}; }}
entry.skin-address > image {{ color: {ink}; }}"
            ));
        }
        let tab = ".skin-tabs tabbar tab";
        let rule = self.three_slice(&format!("{tab}, {tab}:hover"), tabs, "art", "middle", "ink");
        if !rule.is_empty() {
            parts.push(rule);
            if tabs.get("selected").is_some() {
                parts.push(self.three_slice(
                    &format!("{tab}:selected, {tab}:selected:hover"),
                    tabs,
                    "selected",
                    "selectedMiddle",
                    "selectedInk",
                ));
            }
            parts.push(format!(
                "{tab}:hover {{ filter: brightness(1.04); }}
{tab} label, {tab} button {{ color: inherit; }}
{tab} button {{ background: none; box-shadow: none; }}
{tab} button:hover {{ background-color: alpha(currentColor, 0.12); }}
.skin-tabs tabbar tabbox > separator {{ opacity: 0; }}"
            ));
        }
        parts.retain(|p| !p.is_empty());
        parts.join("\n")
    }

    /// With a scene behind the window: the frame see-through, the inside on glass (themeskin.scene_css).
    pub fn scene_css(&self) -> String {
        if self
            .theme
            .artwork()
            .and_then(|a| a.scene_for_window())
            .is_none()
        {
            return String::new();
        }
        let glass = self.get("glass");
        let g_fill = Self::color(&glass["fill"], "rgba(9,20,48,0.58)");
        let g_edge = Self::color(&glass["edge"], "rgba(255,255,255,0.14)");
        let pane = self.look.glass.map_or(0.55, |g| g.pane);
        let pane_s = num(f64::from(pane));
        let header = self.get("header");
        let h_ink = Self::color(&header["ink"], "white");
        let h_shadow = Self::color(&header["shadow"], "rgba(0,0,0,0.45)");
        let (title_font, has_title) = self.title_font();
        let (t1, t2) = if has_title {
            ("1.5", "1.25")
        } else {
            ("1.1", "1")
        };
        // (a skin that draws the chats on cards of their own stands them on the scene itself: the sidebar's not on the
        // pane, which behind them was a slab; the side panel's pages still are)
        let sidebar_pane = if self.look.paper() {
            ""
        } else {
            ".baude-sidebar, window.scene-on "
        };
        let inbox_clear = if pane <= 0.0 {
            ", window.scene-on.scene-inbox .baude-inside"
        } else {
            ""
        };
        format!("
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
window.scene-on .baude-frame headerbar .title {{ {title_font} font-size: {t1}em; }}
window.scene-on .baude-inside tabbar tab label {{ {title_font} font-size: {t2}em; }}
window.scene-on .baude-inside {{ background-color: alpha(@view_bg_color, {pane_s}); border-color: {g_edge}; }}
window.scene-on {sidebar_pane}.side-pages {{ background-color: alpha(@view_bg_color, {pane_s});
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
")
    }

    /// A plain skin's keys, any skin's, on Baude's own surfaces (themeskin.plain_css).
    pub fn plain_css(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let fonts = self.get("fonts");
        if let Some(ui) = self.look.fonts.get("ui") {
            parts.push(format!(
                "window, popover, tooltip {{ font-family: \"{ui}\", sans-serif; }}"
            ));
        }
        let weight = fonts["headingWeight"].as_f64().map_or(500, |w| w.max(0.0) as i64);
        if let Some(heading) = self.look.fonts.get("heading") {
            parts.push(format!(".title-1, .title-2, .chat-greeting, window.dialog .title, dialog .title-2 {{ font-family: \"{heading}\", serif; font-weight: {weight}; letter-spacing: -0.02em; }}"));
        }
        let buttons = self.get("buttons");
        let primary = &buttons["primary"];
        let fill = if primary.as_str() == Some("ink") {
            Some((
                "@window_fg_color".to_string(),
                "@window_bg_color".to_string(),
                "mix(@window_fg_color, @window_bg_color, 0.14)".to_string(),
            ))
        } else if primary.is_object() {
            let fill = Self::color(&primary["fill"], "@accent_bg_color");
            let ink = Self::color(&primary["ink"], "@accent_fg_color");
            let hover = Self::color(&primary["hover"], &fill);
            Some((fill, ink, hover))
        } else {
            None
        };
        if let Some((fill, ink, hover)) = fill {
            parts.push(format!("button.suggested-action, button.suggested-action.flat {{ background-color: {fill}; color: {ink}; }}
button.suggested-action:hover {{ background-color: {hover}; }}
button.suggested-action:active {{ background-color: {hover}; }}
button.suggested-action:disabled {{ background-color: alpha({fill}, 0.4); color: alpha({ink}, 0.7); }}"));
        }
        let send = &buttons["send"];
        if send.is_object() {
            let s_fill = Self::color(&send["fill"], "@accent_bg_color");
            let s_ink = Self::color(&send["ink"], "#ffffff");
            let s_hover = Self::color(&send["hover"], &s_fill);
            parts.push(format!("button.composer-send:not(.destructive-action) {{ background-color: {s_fill}; color: {s_ink}; }}
button.composer-send:not(.destructive-action):hover, button.composer-send:not(.destructive-action):active {{
  background-color: {s_hover}; }}
button.composer-send:disabled:not(.destructive-action) {{ background-color: alpha({s_fill}, 0.45); color: alpha({s_ink}, 0.8); }}"));
        }
        let avatars = self.get("avatars");
        let colors: Vec<String> = avatars["colors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c.is_string())
            .map(|c| Self::color(c, "grey"))
            .collect();
        if !colors.is_empty() {
            let a_ink = Self::color(&avatars["ink"], "#ffffff");
            let mut s = String::new();
            for i in 1..=14 {
                let _ = writeln!(s, "avatar.color{i} {{ background-image: none; background-color: {}; color: {a_ink}; }}", colors[(i - 1) % colors.len()]);
            }
            parts.push(s.trim_end().into());
        }
        let shapes = self.get("shapes");
        let px = |v: &Value, fallback: f64| {
            v.as_f64()
                .map(|x| x.max(0.0))
                .unwrap_or(fallback)
        };
        if !shapes["control"].is_null() {
            parts.push(format!("button:not(.circular):not(.pill):not(.osd), entry, spinbutton, dropdown > button, combobox > box > button,
popover modelbutton, popover contents > list > row, .navigation-sidebar > row {{ border-radius: {}px; }}", num(px(&shapes["control"], 8.0))));
        }
        if !shapes["card"].is_null() {
            parts.push(format!(".card:not(.composer-box), list.boxed-list, popover > contents, popover.menu > contents {{ border-radius: {}px; }}", num(px(&shapes["card"], 12.0))));
        }
        if !shapes["composer"].is_null() {
            parts.push(format!(
                ".composer-box {{ border-radius: {}px; }}",
                num(px(&shapes["composer"], 16.0))
            ));
        }
        let welcome = self.get("welcome");
        if welcome.is_object() {
            parts.push(format!(
                ".chat-greeting {{ font-size: {}px; }}",
                num(px(&welcome["size"], 40.0))
            ));
        }
        parts.join("\n")
    }
}

/// Where a theme's skin pictures go: $XDG_CACHE_HOME/baude/theme-skins/<name>-<crc of its skin> (the folder's
/// made as they're written).
pub fn cache_dir(theme: &Theme) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    let skin = theme
        .artwork()
        .and_then(|a| a.skin.as_ref())
        .map(|s| serde_json::to_string(&s.properties).unwrap_or_default())
        .unwrap_or_default();
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(skin.as_bytes());
    for (path, bytes) in theme.artwork().into_iter().flat_map(|a| a.assets()) {
        hasher.update(path.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
    }
    Some(base.join("baude").join("theme-skins").join(format!(
        "{}-{:08x}",
        theme.name.replace(['/', ' '], "_"),
        hasher.finalize()
    )))
}
