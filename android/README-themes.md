# Theme packages (the phone)

A theme package is one file, `<name>.baudetheme`: a zip the phone installs and draws whole. It brings its
colours, a skin for the app's surfaces and a 3D scene with its own models, textures and shaders, drawn with OpenGL
ES 3 behind Home and the Inbox (`dev.baude.android.scene`). `tools/themes/sample.py` builds a small one, Lanterns,
the tests install it.

## Getting one onto the phone

- **From a file:** Settings → Theme → Install from File, or open a `.baudetheme` from a file manager or a download
  (Baude takes `VIEW` for `application/x-baudetheme`, or a name ending `.baudetheme`; not other zips). It's unpacked into `files/themes/<name>/` and drawn at once.
- **From a host:** put it in the host's themes folder, `python3 -m baudelib.themes install <file.baudetheme>`
  (it lands in `$XDG_DATA_HOME/baude/themes/<name>/package.baudetheme`). The host's `themes` listing then gives
  the theme a `package` (`{size, sha256, version}`); picking it in Settings → Theme fetches it with `theme_file`
  (a MiB a piece, base64), checks its sha256 and installs it. A newer one on the host is fetched again when the
  themes are next listed. The desktop apps draw the whole package too (below).

## Versions, Baude compatibility and updates

- A package's manifest gives its `version` (numbers compared in turn: `2026.11.29.1951` is newer than `2025.12.1`)
  and the Baude wire versions it works with, `"baude": {"wire_min": 55, "wire_max": 60}` (either left out: no
  limit; the wire version is `schema/variables/VERSION.json`'s, the one number the phone, desktop and hosts share).
  An app refuses a package made for another Baude and never takes an update it can't draw.
- `format` is the package format it's written in: `1`, the first; `2` adds refraction (`sceneColor`), floating
  slots and slot sources, and the `blob` and `orbs` skins; `3`, a plain skin and its keys (below: an older app would
  draw a plain skin's surfaces as paper). An app draws formats up to its own newest
  (`ThemePackage.FORMAT`) and refuses a newer one, whatever wire version it gives: a package using an engine feature
  says the format that brought it.
- **The site is the theme index.** `site/build_shots.py` publishes each `.baudetheme` in the folder
  `BAUDE_SITE_THEMES` names (default `~/projects/baude-site-themes`, kept off the repo) as
  `mpts.ie/apps/baude/themes/<name>-<version>.baudetheme`, listed in `themes.json` with its version, compat, size and
  sha256. Publishing a new version is: put the new build in that folder and deploy the site.
- **The phone** looks at the site (`SiteIndex`) for the app and its themes together: as it starts, comes back in front
  and every hour. Each theme installed here that the site has a newer version of, made for this Baude, is downloaded
  (on an unmetered network, unless Update on metered connections is on), checked and installed by itself; the one
  drawn is redrawn at once. Settings → Theme lists the site's themes beside the host's.
- **A host** keeps the packages in its themes folder up to date from the same index (`baudelib.themes.site_update`,
  at most hourly, as its themes are listed), so a desktop or phone attached to it gets updates through it too. The
  phone takes a host's package only if it's newer than the one it has (never an older one over it).

## What's in it

```
manifest.json     {"format": 1, "name", "title", "version", "description", "baude": {"wire_min", "wire_max"},
                   "tokens": "tokens.json", "colours": "colours.json", "skin": "skin.json", "scene": "scene.json",
                   "credits": [{"asset", "title", "author", "license", "url"?}],
                   "options": [{"id", "title", "choices": [{"id", "title", "css"?}], "default"?}]}
tokens.json       the colours, as a host theme's tokens.json (schema/tokens' resolver format)
colours.json      those colours worked out, {"light": {path: hex}, "dark": {...}} (baudelib.themes.colours):
                  what a phone that installs it from a file draws
skin.json         the app's surfaces' looks (below)
scene.json        the scene (below)
models/*.glb      glTF 2.0 binaries
shaders/*.glsl    hooks (below)
fonts/, skin/     the skin's fonts and pictures
```

## Options

A package may give options: choices each person makes for themselves about how it draws, as XP's Sidebar is Task
pane (a blue task pane, each folder a group under a white heading) or Folder list (a white list in a rim). Each is
`{"id", "title", "choices": [{"id", "title", "css"}], "default"}` in the manifest's `options`
(schema/types/ThemeOption.json): ids are lower-case letters, digits, `-` and `_` (32 at most), titles 40 characters,
8 options of 8 choices at most; `default` is drawn while nothing's picked (the first choice if it's left out).

```
"options": [{"id": "sidebar", "title": "Sidebar", "default": "pane",
             "choices": [{"id": "pane", "title": "Task pane", "css": "options/sidebar-pane.css"},
                         {"id": "tree", "title": "Folder list", "css": "options/sidebar-tree.css"}]}]
```

While the theme's picked, Settings shows a row for each option right under Theme, a drop-down of its choices. What's
picked is kept per person in settings.json's `theme_options` (`{"XP": {"sidebar": "tree"}}`), each theme its own,
shared by the apps on the machine, and drawn at once in every window. A choice's `css` is a GTK CSS file in the
package (as theme.css: at most 256 KB, pictures as data: URLs), drawn after theme.css; a choice without one draws
nothing more. The host lists a package's options, checked, in its ThemePackage's `options`.

## The scene

`scene.json` places glTF models and says how they're lit, seen and played with:

| key | what |
|---|---|
| `models` | name → `.glb` |
| `shaders` | hook name → `.glsl` (a material names its hook in its glTF `extras.hook`) |
| `place` | `[{model, node?, position, rotationY \| rotation, scale, offset?, hook?, animate?}]`; `offset` is applied before the rest (a model recentred); `hook` puts one on every material without its own |
| `animate` | on a place: `[{node?, type, speed, amount, pivot?}]`, type `faceCamera` (yaw to the camera, plus a sway of `amount`), `spin`, `sway`, `bob`, `pulse` |
| `camera` | `{fov, fitAspect, near, far, shots: {home, inbox, chat: {position, target, fov, portrait: {...}}}}`; a screen taller than `fitAspect` widens the view so the scene's width still fits; the camera eases between shots as the screen changes |
| `sun` | the directional light: `{direction, color, intensity}`; `shadow`: `{size, extent, center}` (soft shadows, a 12-tap Poisson PCF) |
| `hemisphere`, `environment` | the sky's and ground's light, and a sky gradient for reflections: `{zenith, horizon, ground, intensity}` |
| `pointLights` | `[{position, color, intensity, distance, cycle?: {colors, period, phase}}]` (up to 8; `cycle` steps through colours, cross-fading) |
| `fog` | `{color, density}` (exp²) |
| `exposure`, `bloom`, `samples`, `renderScale`, `background` | ACES-filmic exposure; bloom `{strength, radius, threshold}` over HDR; MSAA samples; the scene's resolution against the screen's |
| `stage` | how much of the screen's height Home leaves open at its top for the scene (0.45 if none) |
| `loading` | colours, top to bottom, shown while it loads (the theme's ground colour if none) |
| `physics` | `{ground, pillar: [x, z, r, top], bounds: [x0, x1, z0, z1], gravity?, shape?, hover?}`: `gravity` (9.8 if none; 0 floats), `shape: "ball"` (bodies push each other apart as balls, in 3D, not as boxes on the ground), `hover: {spring, damping, wander, upright}` (below) |
| `slots` | things bound to the app's data: `[{bind: "chats" \| ["bots", "asks", "recent"], take?, max, kinds?, model, variants: [node, ...], layout: {r0, dr, spacing} \| {type: "scatter", box}, tag: {node, paper, ink, hole, width, height, align?, lines?, glow?}, tap: "open", drag: {string: {stretch, force, damping, snap, color?, tautColor?}}}]` |

`bind` is `"chats"` (Bots and the newest chats, as Home lists them, up to 14) or a list of sources taken in turn,
each up to `take`'s count for it (`{"bots": 4, "asks": 4, "recent": 3}`), till `max`: `"bots"` (each with its picture,
or its initials on its avatar's colours, drawn over its tag's words), `"asks"` (what waits on you in the Inbox: a tap
opens the ask) and `"recent"` (the newest chats that aren't Bots). `kinds` gives each kind of thing its own variants
(`{"bot": [...], "ask": [...]}`; a chat's are `variants`), so a Bot's can be bigger than a chat's.

A slot makes one copy of a variant node for each chat (the variant picked by the chat's key), laid out in arcs
facing the camera, each a box that falls and rests on the ground. Its `tag` node gets a texture of its own with
the chat's name written on it in the skin's `label` font. A tap on one opens its chat; a drag pulls it about on a
string (a spring with damping that snaps when stretched too far), drawn from where it's held to the finger, in the
string's `color` when slack and `tautColor` as it's stretched (gold and red if none).

- **Floating things.** `layout: {"type": "scatter", "box": [x0, x1, y0, y1, z0, z1]}` spreads the slot's copies
  evenly through a box (a low-discrepancy sequence, so a chat keeps its place as others come and go after it) instead
  of the arcs on the ground. With `physics.hover` each copy floats at its place: no gravity on it, a damped spring
  (`spring` per s², `damping` per s) pulling it home past a point that wanders slowly about it (`wander` m), turned
  back upright and to the camera (`upright` per s). A new one rises to its place from the ground; one tapped bobs,
  one dragged springs back when it's let go. Floating ones never sleep, but they don't keep the shadows being drawn
  again.
- **Tags in the air.** A tag's `paper` may be see-through (`#00000000`), `hole: "none"` leaves its hole out, `align:
  "center"` centres its words, `lines` (1 to 3) wraps them, and `glow` puts a soft shadow of that colour behind them
  so they read over anything.

### Materials and hooks

glTF's metallic-roughness PBR: base colour, metallic-roughness and normal maps, emission (with
`KHR_materials_emissive_strength`), `KHR_materials_unlit`, alpha blend and mask, double-sided.
`EXT_mesh_gpu_instancing` draws a node's mesh many times in one call. A `_CUSTOM` vec4 (per vertex, per instance,
or both added) carries whatever a hook wants. A material's `extras` add `hook`, `params` (four numbers, `uParams`),
`blend: "add"`, `order` (draw order among its kind), `fog: false`, `shadow: false`, `depthWrite`.

A hook is GLSL ES 3.00 the engine puts into its shader. It may define either or both:

```glsl
#ifdef VERTEX_STAGE
#define VERTEX_HOOK
void vertexHook(inout Vertex v) { ... }        // v.position, v.normal (world), v.local, v.uv, v.color, v.custom
#else
#define SURFACE_HOOK
void surfaceHook(inout Surface s, Frag f) { ... }  // s.albedo, alpha, metallic, roughness, normal, emissive, occlusion
#endif
```

Both see `uTime`, `uParams`, `uCamPos`, `uCamRight`, `uCamUp`, `uView`, `uProj`, `uViewProj`, `uViewport` and
`uLight`, and the helpers `hash11`, `hash21` and `srgbToLinear`; a vertex hook sees `uModel` too (`uModel[3].xyz`:
where its node is, a phase of its own for each copy of a slot's model). `Frag` has `screen`, where the pixel is on
the screen (0 to 1).

**Refraction.** A surface hook may call `sceneColor(f.screen + offset)`: what's opaque behind it, in linear HDR (as
`emissive` is). The engine copies the opaque scene once a frame, after the opaque draws and before the see-through
ones, and only when one of the package's hooks names `sceneColor`; without one it makes no copy and no target. A
bubble bends what's behind it with the view-space normal (`mat3(uView) * n`): `sceneColor(f.screen - vn.xy * k)`,
set as `emissive` with `alpha` near 1 at its rim and lower in its middle (see-through things behind it still show). `SHADOW_PASS` is defined while the shadow map's drawn,
so a vertex hook moves the shadow with the mesh. The engine lights in linear HDR; bloom catches what's brighter than
the threshold.

**Why hooks and data, not a script runtime.** A package's custom behaviour is GLSL that runs on the GPU for each
vertex and pixel, plus the data-driven parts above: animations, colour cycles, slots, taps and the string. That's
enough to say all of the Christmas theme. Its snowfall, stars, sky, needles stirring, twinkling bulbs, glowing
filaments, chimney smoke and snow lying on roofs are each one hook; its tree, garland, candy canes and presents are
glTF made by the package's own build script. An embedded JS or Lua runtime would add a megabyte or so to the APK
and a per-frame bridge, for behaviour the GPU does better. The engine can take a runtime later, as one more
kind of slot behaviour, if a theme needs logic the data can't say.

## The skin

`skin.json` gives each surface a look the app draws with the skin's colours, papers and fonts:

```
"surfaces": {"bot": "postcard", "inbox": "foil", "toolCard": "postcard",
             "search": "glass", "bottomBar": "shelf", "header": "header"}
```

- `postcard`: card stock (`paper`, a tiled `texture`), a perforated stamp top right (`stamp`, `stampInk`), a
  postmark (`postmark`), a rule (`divider`); its content inked `ink`.
- `kraft`: brown paper (`paper`, `texture`, `twine`).
- `cards`: Home's chats over a scene, a card each, by what's in it: `bot` (a Bot; unless `blob`, each Bot on its
  own paper (greeting, evergreen, postcard, kraft), trim (a gold rule, a ribbon with a bow, a stamp) and ornament
  (a bauble, holly, a star, none), picked together by its id, in `gold` and the postcard's `stamp`), `group` (a chat with one or two sub-chats, down the one card; default `postcard`), `big` (three or
  more; default `letter`: ruled, a red margin), `leaf` (a chat on its own: a short card, one of these looks picked by
  its id; default `["note", "tag", "kraft", "ticket", "airmail", "evergreen"]`). Folder names are white titles over
  the scene, on no card. The Inbox's asks (`toolCard` a `postcard`) are each on the `group` card or one of the `leaf`
  ones, picked by its Bot's id (an ask no Bot raised, by its own), so a Bot's asks look alike; under a `blob` Inbox,
  a tint of the blob's picked so. Every pick by id is crc32 of it, the same in every app.
- `foil`: red foil with a gold rule (`from`, `to`, `rule`, `ruleDark`, `ink`).
- `glass`: see-through night (`fill`, `edge`, `radius`). `pane`: a full-screen pane's ground over the scene (a
  chat's pages and an opened ask on both; the desktop's Inbox pane too, the phone's Inbox list staying clear): the scene frosted under it, tinted with the theme's own inside this
  opaque (default 0.55; 0 leaves panes clear, the scene sharp behind them and its presents taking clicks in the Inbox).
- `shelf`: the bottom bar as a wooden shelf (`wood`, `tint`, `snow`) with a present for each page (`presents`:
  pictures, rendered in 3D and cropped to what's drawn). `faces` gives, for each picture, where a label sits on its
  box's front face: `plate`, its four corners (top left, top right, bottom right, bottom left) as shares of the
  picture's width and height, and `out`, where a point a tenth of the plate's side off the face toward the eye
  moves; the theme's renderer works them out with the camera it rendered with. The app draws the page's icon there:
  a square of white paper, a corner folded over, the icon standing off it, mapped onto those corners. Each present's name is on a
  gift tag (`tag`, `tagInk`, `twine`).
- `fonts`: `title` (bars, folder names, tags), `label` (the presents' tags in the scene).
- `header`: titles over the scene, `ink` with a `shadow`.
- `blob`: liquid glass, for any of `cards`' kinds and the `inbox`, `toolCard`, `search` and `inboxRow` surfaces: see-
  through `fill` (top to bottom colours), a tint per card picked by its chat from `tints`, a soft `shadow` under it, a
  `gloss` band over its top, a bright `rim` and a spark of light at its top left; its outline wobbles by `wobble` dp,
  slowly. `ink` and `dim` are its words'; `inbox` and `inboxInk` give the Inbox row its own fill and words, `bar` the
  orb bar's strip. A card's pieces (a chat and its sub-chats) wobble only at its rounded ends, so they meet.
- `orbs`: the bottom bar as glossy orbs, one for each page, its icon in it (`icon`), its name under it (`ink`): a
  body lit from inside low down (`colors`, rim to middle; `idle` for the pages not shown), a gloss over its top half,
  a rim and a soft `shadow`; the page shown is bigger and bobs by `bob` dp. `pictures` (one per page, like the
  shelf's presents) stand in for the drawn bodies. Over the scene it sits on a strip of the blob's glass; elsewhere on
  the frame.
- `accent`: the accent of what's drawn on its cards (Christmas's red if none); `fonts.titleScale`: how much bigger
  titles are in the title font than the app's (1.18 if none).
- `scrollbars` (the desktop's): `"classic"` puts every scrollbar beside what it scrolls, always shown (GTK's
  `gtk-overlay-scrolling` off), for the theme.css to bevel, as IceWM's are; else GTK's thin overlaid ones.
- A skin with none of `surfaces`, `cards`, `address` and `tabs` is of the desktop window's chrome only (`scrollbars`, say): the
  sidebar, the Inbox and the side panel aren't dressed, the theme.css draws them (IceWM's skin is
  `{"scrollbars": "classic"}`).
- `address` and `tabs` (the desktop's): Emission's address bar and the tabs of Emission's and Multiplex's windows on
  3-slice art: `art` (a picture at 1x; `art2x` at 2x) whose left and right `slice` (pixels at 1x) are its ends,
  drawn as they are, and whose middle repeats to the widget's width; `middle` (`middle2x`) is that middle's opaque
  part alone, laid under it to close a join drawn off a whole pixel. `height` is the widget's, `padding` (top, right,
  bottom, left) puts its words on the art's field, in `ink`; `tabs` gives the picked tab its own `selected`
  (`selected2x`, `selectedMiddle`, `selectedMiddle2x`) and `selectedInk`. Without `art`, they're drawn as the theme's
  colours have them.

### A plain skin: the app's own surfaces, restyled

A skin with neither `surfaces` nor `cards` puts none of the looks above (paper cards, foil, glass, the shelf) on the
app's surfaces: Baude's own are drawn, in the theme's colours, with only what these keys say, over no scene (a
package's scene is drawn only under a skin that names its surfaces). They work under any
skin, a paper one's too.

- `fonts.ui`, `fonts.heading`: font files of the package. The app's words in `ui`; titles (a page's and a dialog's,
  the greeting) in `heading`, at `fonts.headingWeight` (500 if none: a variable font's weight).
- `welcome`: `{"picture"?, "size"?}`: an empty chat greets you, "Good morning", "Good afternoon" or "Good evening"
  by the hour (`chat_greeting`'s copy), in the heading font at `size` (px on the desktop, sp on the phone; 40 if
  none), `picture` before it at the words' height. No greeting without the key.
- `working`: `{"picture", "motion"?, "period"?}`: a turn at work (the working dots, a running tool call's spinner)
  drawn as `picture`: `motion` `"spin"` turns it once a `period` (s, 2.4 if none), `"pulse"` breathes it (opacity 1
  to 0.55, size 1 to 0.88 and back, once a `period`), `"spin pulse"` both. Still while animations are off.
- `buttons`: `primary`, the suggested action: `"ink"` (drawn in the theme's text colour, its words in the window's:
  off-white on a dark theme, ink on a light one) or `{"fill", "ink", "hover"}`; `send`: `{"fill", "ink", "hover"}`,
  the composer's Send (not while it's Stop).
- `avatars`: `{"colors": [...], "ink"}`: a picture-less avatar (initials) on one of these flat colours, picked by its
  name as now (mod their count), its initials in `ink`.
- `shapes`: `{"control", "card", "composer"}`: corner radii (px, dp): buttons, fields and menu rows; cards, menus and
  popovers; the composer.

The desktop's theme.css (in the package, as a host theme's) does the rest of a desktop look: these keys are what the
phone, which has no CSS, draws too.

## How it behaves on the phone

- It draws only while Home or the Inbox is shown and the app's in front: the GL thread is paused otherwise.
- Battery Saver or Remove animations: a still frame, drawn till it's settled, then nothing until something
  changes (a present pulled about is drawn till it rests).
- A skin that moves (a `blob` with `wobble`, `orbs` with `bob`) has one clock, ticking at 30 fps only while Home or
  the Inbox is shown, the app's in front and motion's allowed (it stands still under Battery Saver and Remove
  animations); a tick redraws the glass, it never recomposes.
- At rest it's drawn at 30 fps, at 60 while a present's held. The shadow map is drawn again only while something
  moves (every 4th frame otherwise).
- It loads in a few seconds the first time: `loading`'s colours stand in for it until its first frame.
- Home's top scrolls with its list over a scene, under the stage, so the scene shows first and the cards ride up
  over it.
- Picking a theme without a scene takes the view away: its GL thread ends, and every GL object it made is deleted
  before its context goes (`Gl.release`).
- With no package picked nothing of this runs: no view, no GL, no wrappers round the rows, and the installed
  packages aren't read until Settings → Theme lists them.

## On the desktop

Baude and Record draw the same package: its colours (`tokens.json`, as any host theme's), its skin and its scene.
Settings → Theme lists this machine's host's themes, then those with a package that the mesh's other hosts keep
(Name on Host), made for this Baude: picking one of those fetches it with `theme_file`, checks its SHA-256 and keeps
it on this machine. A package made for another Baude (its manifest's `baude`) has its colours drawn and nothing more.
The package is unpacked once into `$XDG_CACHE_HOME/baude/theme-packages/<sha256>/` (`themepackage.py`).

- **The scene** (`scenerender.py`, with `scenegl.py`, `sceneglb.py`, `sceneshaders.py`, `scenephysics.py`) is
  the phone's renderer ported to Python and desktop OpenGL 3.3 core, called through libepoxy (GTK's own GL
  loader) by ctypes in a `Gtk.GLArea`: the same scene.json, glTF reading, shaders, hooks, slots, bloom and tone
  mapping, so a package looks the same in both. The engine's and the hooks' GLSL ES 3.00 is given to the desktop
  as GLSL 3.30 core (its `#version` line, no precision statements), so hooks are written once.
- **Behind the window** (`themescene.py`): the GLArea goes under everything in the window's top overlay, and the
  frame, the sidebar and the bar go see-through over it. The shot follows the window: `home` while the chat's
  empty (the inside left clear: the scene is its stage), `chat` once it has messages (the inside on glass),
  `inbox` while the Inbox is open (on glass too: the skin's `glass.pane`). A shot is framed in the chat's area (a lens shift), not behind the sidebar.
  Record takes `home` while no notebook's open, `chat` otherwise.
- **Its window's classes**: while the scene's drawn behind a window, the window has `scene-on` (taken off when it's
  taken away or can't be drawn; kept while paused), and `scene-home`, `scene-chat` or `scene-inbox` for the shot. A
  package's `theme.css` scopes a still picture of its scene (a fallback for desktops that don't draw it) to
  `window:not(.scene-on)`.
- **Presents**: the slot's chats are the sidebar's top-level chats (Bots first, as listed). A click on one, where
  nothing of the window's own is and the scene's clear (the stage, the Inbox), opens its chat; a drag pulls it on
  its string.
- **Running**: it draws only while its window is shown, in front and not minimised (paused otherwise, its last
  frame kept); 30 frames a second at rest, 60 while a present's held or falling; with animations off
  (`gtk-enable-animations`) a still frame, drawn again only when something changes.
- **The skin** (`themeskin.py`): the sidebar's chats as `cards` (a top-level chat and its sub-chats one card, in a
  row each), folder names in the `title` font, the sidebar's top on `glass`, the Inbox's asks on the `cards`' set (by their Bot), the
  side panel's pages as the `shelf`'s presents, Emission's address bar and Emission's and Multiplex's tabs on the
  `address` and `tabs` art. One CSS provider over the theme's colours; the few small pictures it
  needs (stamps, labels) are drawn into the package's cache folder.
- **Fonts**: every font in the package's `fonts/` is given to Pango as it's drawn, so its theme.css can name the
  family (`font-family: "DejaVu Sans"`) on a machine that doesn't have it.
- **Terminals**: Multiplex's (and the Terminal's) colours are the theme's window colours, or the theme.css's own
  `@define-color terminal_bg_color` and `terminal_fg_color` if it names them.
- **Off**: with no package picked, or one without a scene, none of it's loaded: no GLArea, no GL, no ticks, none of
  these modules imported. Picking another theme deletes every GL object the scene made.
