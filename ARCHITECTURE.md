# How it fits together

Where things go, and what a part of it looks like.

## Packages

| Package | Holds | May use |
|---|---|---|
| `wire/` `words/` | Generated from Baude's schema: what hosts say, and every word on screen. Never edited: `tools/generate.py`. `wire/OPS.md` lists each op's type. | |
| `look/` | Colours, sizes, faces, icons (`look.Icon.X.glyph()`), text widths. `look.Look` is passed to everything that draws. | |
| `scene/` | A theme package's 3D scene: read, moved, and said frame by frame as a list of drawing commands. No window, no GPU. | |
| `kit/` | Widgets and text that know nothing of Baude: generic in `Msg`, given a `look.Look`. | look |
| `client/` | Hosts, chats, history, sending, drafts, settings. No drawing. Tested without a window. | wire |
| `views/` | The app: `views.Model`, a folder per area, `areas.blood` joining them. | all above |
| `desktop/` `web/` `android/` | Shells: a window, connections, and `client.Do` (what only the platform can do). | all |
| `daemon/` | The host itself, for Linux and the Mac: `daemon/README.md`. | wire, words, client (its rules, not its state) |
| `apps/` | Record, Emission, Multiplex: their own windows on the same kit, client and areas. | all |

Fixes belong in the lowest package where they hold for everyone. A second copy of anything is a bug.

## Where the shared rules are

What the host and the apps both work out is worked out once, in `client/`, in functions without state. Look here, and in the standard library
(`toolchain/share/skill/std.sig`), before writing one; add a line when you make one. `./sandboxed-blood lint --dead client` (or `daemon`) names what nothing calls: run it when a change
is done, since a rule that's made, tested and never called is usually the second copy of one that is.

| What | Where |
|---|---|
| Web and file addresses: `%20` written and read, a path's address and the way back | `client/address.blood`: `percented`, `percented_path`, `unpercented`, `file_url`, `file_named` |
| A path: made whole from a folder or a home, its `.` and `..` taken out, its name, its folder | `client/files.blood`: `whole_path`, `normpath`, `parent_path`; `client/telemetry.blood`: `leaf_of` |
| What runs a model (Claude Code, Codex, Antigravity, pi, Apple's), from its name, and that program's own name | `client/models.blood`: `runs_on`, `runner_title`; whose modes and efforts it has: `program`, `mode_label` |
| Updates: what may be fetched and from where, a package's signature, which version is later | `client/update.blood`: `may_fetch`, `beside`, `verified`, `later_version` |
| A message's own words, apart from what Claude Code, a client and the host put before or beside them, and whom it's from | `client/said.blood`: `put_beside`, `not_typed`, `unreminded`, `command_text`; `client/sender.blood`: `said_by` |
| Git and GitHub: a commit's title and id, whose account an email is, a repository's owner/name | `client/git_text.blood`: `commit_title`, `is_commit`, `sha_like`, `github_login`, `github_of`, `repo_like` |
| Numbers as they're said: counts in full and in short; whether a text is one | `client/numbers.blood`: `in_threes`, `fmt_tokens`, `all_digits`; one somebody typed, as JSON: `number_json`; a size ("1.2 MB") `client/filesend.blood`: `file_size` |
| A text cut to so many characters: its first, its last, its middle put out; its first letter large | `client/cut.blood`: `shorten`, `last_chars`, `cut_middle`, `capital` |
| A text in small letters with every letter where it was, to look for words in and mark them in the text itself | `client/cut.blood`: `small`; `client/search.blood`: `find_in` (`kit/text/find.blood` has its own `small`, as kit knows nothing of the client) |
| The protocol's numbers: its version, how long and how much | `schema/variables`, as `daemon.constants` |
| What a file is and how large its picture, by its first bytes | `client/picture_head.blood`: `media_of`, `picture_size` (`kit` has its own for what it has decoded) |
| Two texts compared by lines, and two changes of one text put together (words by both kept, one side first, or none) | `client/merge.blood`: `line_runs`, `merge3`, `clean_merge`; `client/docs.blood`: `merge_texts`, `merge_over` |
| Which of a subscription's limits stop a chat, by its model; whether what's sent to it waits | `client/limits.blood`: `limits_stopping`, `model_family`; `client/accounts.blood`: `asleep` |
| Who may do what: the levels on a host and the shares of a chat, as they're written, ranked and named | `client/levels.blood`: `Level`, `Lent`, `lower`, `higher` |
| What may be an id, a place ssh can go, and what a member's provider is called on another host | `client/numbers.blood`: `is_an_id`; `client/hosts.blood`: `is_ssh_dest`; `client/models.blood`: `endpoint_id` |
| What stands in a tag an agent reads (`&lt;`), written and read | `client/sender.blood`: `escaped`, `escaped_in`, `unescape`, `attr_of` |
| A terminal's colours, titles and links taken out of its text | `daemon/base/text.blood`: `without_escapes` |
| A background task's or subagent's end, as the transcript has it (`<task-notification>`) | `client/talk.blood`: `told_of` |
| Where the suite and its host are installed, and whether a program is an installed host | `daemon/base/files.blood`: `suite_home`, `suite_host`, `is_installed` |
| The program that runs pi | `daemon/codex/local_start.blood`: `pi_claude` |
| git, run so that nothing a repository names is | `daemon/base/git.blood`: `run_git`, never `run(["git", …])`; in a shell's script `client.git_exports` |
| A program found by its name | `daemon/chats/claude.blood`: `executable` |
| Text as one word of a shell's | `client/signal/finder.blood`: `client.signal.shell_word` |

A slice that begins or ends within a letter ends the program, host or app. Compare with `std.text.matches_at(text, at, what)`, take with `text.get_view(a, b)`, and look for
places in `std.text.ascii_lower_str(text)`, never in `text.lower()`, whose letters can be longer or shorter.

## An area

`views/<area>/<area>.blood` holds these; every stub has them all, with what each is for. `views/areas.blood` joins them.

| | |
|---|---|
| `State` | Kept once for the app, `s.areas.git`: what hosts said, by host and chat. |
| `Seat` | Kept for each place the area is drawn in, `s.seats[s.seat(at)].git`: scroll, what's picked, open or typed there. |
| `Msg`, `on(s, at, m, cmds)` | What the person did, and in which place. Sent as `views.Msg.In(at, .Git(x))`. |
| `replied(s, r)` `heard(s, h)` | The answer to `s.app.ask(host, .Git, at.tag("status"), body)` (`views.asked(r.tag)` gives both back, `s.seated(at)` whether the place is still there); and what a host said unasked. |
| `draw(s, at, page, room, v)` | Its page, in exactly `room`: fill it, clipped. |
| `over(s, o, room, v)` `closed(s, o)` | The inside of a menu or dialog it opened, and that it's closed, whatever closed it. |
| `shown(s, at, page, here)` | The page came into sight (read, follow) or went from it (stop). |
| `focused(s, at, page)` | It was opened or brought forward: `s.focus(at.window, id)` its box. |
| `pressed(s, at, page, key) -> bool` | Escape, Find, Shut, zoom, Back, Forward, Up: the page's before the window's. True if taken. |
| `after(s, at, page, scene, t) -> bool` | After it's laid out: the only place that knows where things are, and that scrolls. |
| `titled(s, page)` | Its name and icon on a tab, a pane's bar, the window. |
| `keep(s, at)` `kept(s, at, text)` | What a place keeps over a restart. |

**Places.** `At { window, pane }`. A pane is a tile or a tab of the main area, each with a number of its own; pane 0 is the
window itself: left bar, side panel, dialogs. The same chat can be open in two tiles, so nothing about scrolling, picking or
typing goes in `State`, and nothing hosts said goes in `Seat`. A `Page { area, what, host, id }` says what's shown there: a chat is
`Page.chat(host, id)`, with id "" a new session's; the side panel's Files is `Page.of(.Files)`. `s.here(at)` is the chat a
place is about: ask that, not `s.app.open`.

| Drawn in | Whose |
|---|---|
| The left bar, on a phone's width the first page | `.Sidebar` |
| A tile, or a tab over them | `.Chat`, `.Inbox`, `.Meta`, `.Files` (code), `.Terminal`, `.Browser`, `.Settings`, `.Resources`, … |
| The side panel under its switcher, on a phone's width a page | `.Work`, `.Files`, `.Git`, `.Memory`, `.Signal`, `.Tasks`, `.Browser` |

The composer is drawn by the chat, at the foot of its page: `v.col("composer", …)` holding `views.composer.draw(s, at, page, room, v)`.

**Ids.** `views.place(at, .Git).child("list")` is the node `v.scroll("list", …)` makes at the top of its `draw`;
`views.place_over(o).child("box")` one in `over`. For `focus`, `after` and tests.

**Drawing nothing.** A page or dialog whose area draws nothing when it's opened is put away before it's seen, and a notice says "… isn't
in this version yet" (the side panel says so in its place). One that's still loading draws something: `kit.empty`, a spinner.

**The keys.** `s.focus(window, id)`, any time: `views.after` gives them once `id` is drawn. A box has them back by itself after a button's
pressed, a menu or dialog closes, or another app was in front.

**Showing.** `s.show(at, page)` in the main area (a chat in the chat's tile, others in a tab, the one they have already),
`s.show_side(at, page)`, `s.split(at, page, down)` in a tile beside, `s.close(at)`.

**Over the window.** `s.open(at, Over { area: .Git, kind: .Menu, what: "branch", by: id, from: ev.rect, w: 240.0 })`, or `s.flip` for a
button, which closes its own menu. `.Menu` and `.Popover` hang from `from` with a tail, `.Dialog` stands over a shade, `.Full` fills the window; the
frame draws those, the shade and the motion, the area only the inside. One menu at a time; dialogs stack. Escape, ⌘W and a
press beside close the innermost, and what had the keys has them again. Close it yourself with `s.shut(at)`. `s.toast(at, text, …)` says something.

**A phone's width** (under 700 points) shows one page at a time, with back: draw from `room.w` and `look.touch`, not from which app it is.

**Menus.** `kit.menu_button` and `kit.opens` take a name: `views.menu(at, .Git, "branch", id)`. The area's `menu(s, at, what, id, m)` puts
in what's in it each time it's drawn, `row(s, at, what, id, row, v)` draws a row of its own kind. A pick is a message like any other.
The state is `s.kit`, the frame's; its events are `Msg.Kit`, and `ui.App` needs nothing more from an area. Closing by its button, Escape,
a press beside and giving the keys back are done.

**What the frame has for an area.** `Over.h` a dialog's fixed height, `shade: false` for one without a shade. `s.toast(at, text, button, does,
ms, same)`: `same` takes the place of the last with that name. `s.note(host, chat, text, wrong)` a quiet line in a chat. `s.list` what the
left bar keeps beyond its hosts' word. `views.frame.shut_shell(s, at)` puts Meta's shell away, `views.meta.shell_tall` says how tall it is.
Escape, Find, Back go to the side panel's page first once it's been pressed in or opened, till a press in the main area.
A handler that comes and goes on a node takes the keys from the box in it: put it there always and let it `.Pass`. A layer
of `overlay: true` puts everything under it to sleep unless it says `blocks_input: false`.

**A press.** Where it lands is what was drawn; what it does is up to the handler, by how things are when it hears it. So:
- What can't be done now keeps its key and its `on_click`: it's drawn at half strength with `kit.shape(.Default)` for its `caret_ink` and
  `kit.unlit(v, name)` put on it last. `kit.Button`'s `disabled` and `busy`, and `disabled` on a switch or a tick, do that themselves. Never
  `ui.DISABLED`, and never `if ready { v.on_click(…) }`: on a slow machine a press comes before the frame that lights it.
- Every handler asks whether it can be done, and whether it has been already. A menu whose button is off says `m.off`.
- A layer on its way out is only a picture: `blocks_input: false` and `kit.leaves(v)`. (What fades by `fade_exit` is that already.)
- Keys wait for no clock. `kit.layer` is drawn always, also with no menu open: a menu has the keys from the press that opens it, and what's
  typed before its search is drawn is put in it.

**What pages are made of.** Cards, rows, switches, drop-downs, chips, meters, words over several lines, dialogs and their answers are `kit`'s
(`parts.blood`, `over.blood`), once each. What several pages share that knows the app (the Hosts filter, find's bar)
is `views.parts`. A line to type in is a `kit.Field` and a larger box a `kit.Edit`, which has the clock its caret blinks by (`next`, `tick`); what's done in
either goes through `s.clip(…)`, which sees to copying, cutting and pasting, and the clipboard's answer is read with `views.pasted`. Files
picked, pasted, dropped or shared, for any box, are read by `views/given.blood`, which also keeps them in the order they were given. A list's
lit row goes by `kit.lit_by`. Words too wide are cut by `kit.cut` in a view and by `kit.text.cut_end`, `cut_start`, `cut_middle` while laying out; `kit.wrap` and `kit.clamp` put them in lines. A window's shade, its dialogs' places and its notices are the frame's.

One area asks another by calling its `on` or a public function, never by changing its state.
`s.app.call(.Area, tag, .Pick, data)` asks the shell (`client/shell.blood` says what each takes).

Drawing is a pure function of the model. What it costs: a frame may take 4 ms. So: heights, widths and parsed Markdown
are kept and only remade for what changed; lists draw what's in sight (`kit` has the list); nothing is parsed, sorted or
measured in `draw` that could have been when the news came. An idle app draws nothing and wakes for nothing but news.
What pulses, blinks or turns by itself is marked (`views.beating`, `views.stepping`, a canvas with a drift) and moved by the shell in what is
already drawn (`views/beat.blood`); no view is drawn again for it.

## A theme's scene

A package's 3D scene (`scene.json`, its models and hooks) is worked out in one place, `scene/`, in plain Blood: camera, animations, physics, which
thing is under the pointer. It draws nothing itself. Each frame it writes a **list of passes** in bytes, in the shape Metal and WebGPU have them
(`scene/list.blood` says each command; `scene/blocks.blood` the numbers a pass and a thing in it get): shadows, the scene in light brighter than white
with four samples, its bloom, then what's shown. A model's bytes and pictures aren't copied into it: a command names the package's file and where in it.

A shell has a **player** that does what the list says and holds the shaders, and nothing else:
- **Mac**, `desktop/native/scene.m`: Metal on a queue of its own, into an `IOSurface` the window has as an external image under everything else
  (`ui.Window.bind_external`) and only presents again: no view is drawn or laid out for it, as with what beats.
- **Web**, `web/page/scene.js`: WebGPU on a canvas behind the page's, which is see-through where the scene shows. A browser without it shows the
  theme's colours and skin.
- **Linux** and the phone have none yet, and say so (`native_scene_drawn`): the theme is its colours and skin there.

The two players' shaders are the same code twice, and have to be changed together. A package's hooks are written in GLSL: `COMMON` in scene.m names
GLSL's types and words in Metal's language, so a hook is compiled as it stands; `web/page/hook.js` turns one into WGSL.

A frame is asked for when the last one is shown, thirty a second at most; none while its window can't be seen, and one still one with animations off or
where frames are slow. Glass over it is blurred in the scene's own last pass: `views.scene` says where the panes are. What's see-through, frosted or
opaque over it is decided in `views/scene.blood` alone; an area asks that for its ground and never whether there's a scene.

## How it must look

Baude's own look: `look.Colors` by token name, `look.CONSTANTS` for sizes, `schema/ui/*.json` for each
page's parts, order, words and rules, and the Rust app's drawing (`rust/frontend-gpui`, `client-core`)
for how. Pictures of it: `test/reference.py SCENE`. Match it to the point: the owner sees one pixel.

- **Round pictures** (every one, everywhere): a vertical gradient `avatar.N` top → bottom, N from GLib's string hash of
  the name mod 14; initials bold at 0.42 × size; then, over pictures and initials alike, three inner shadows: 4 pt blur at
  20 % black, 2 pt blur 1 pt down at 28 %, a 1 pt ring at 11 %. `kit.face` is the only place that draws one.
- **Motion**: ease in and out, the same path back as there, one clock for things that move together, one step at a time.
  Nothing moves because something loaded.
- **Words**: `words` only. No headings that repeat what's shown, no hints, no explaining. No sentence of our own.
- **Alignment**: icons centred on their text's line, left edges equal, equal padding. Buttons in a row one height.

## Blood

0.0.26, compiler and library source in `.toolchain/src`: guides in `docs/guide` (`language.md`,
`ownership.md`, `traps.md`, `ui.md`), the UI in `pkg/ui`. Read `traps.md` before writing. Learned here:

- Build only through `./sandboxed-blood` (no network, writes only here). One build at a time per folder.
- `@derive(Clone)` is refused: cloning is automatic. `$$` for a dollar in a string. No raw control characters in strings.
- No stored closures. Get style ids into locals before passing `mut v`. A handler takes `move m`, and `match move m`.
- `on_input` on a node is found by drawing again, so a handler may not depend on `v.node_count()`.
- Text widths come from `look.Look.width`, or `wide` with no view at hand, never `measure_text`: the web page has no measuring of its
  own. Both add up `look.ruler`'s numbers, which a shell measures once (`Ruler.measure`) and keeps in a file. Text of more than one
  line, look or link is laid by `kit.text.lay`, when it comes and not in `draw`.
- `v.icon` is SF Symbols and files only, on a Mac only: use `look.Icon` glyphs in `look.ICONS`.
- Only the Mac's left button arrives by itself; the native helper supplies right, and scroll phases.
- Loops that build strings by `+` are quadratic: `std.text.Builder`, or bytes.

