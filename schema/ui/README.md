# schema/ui: what the apps show and do

One JSON file per surface a user sees, beside `types/` (the wire), `tokens/` (design tokens) and `copy/` (wording).
The desktop apps (Baude, Record) are the reference: another app (the phone) does what an entry says, with the same
structure and wording, unless the entry carries an override for it. A fix is briefed and reviewed against its entries;
`tests/parity/` renders the same scenes on both apps to check.

## Names

`<Name>.<kind>.json`, `<Name>` in UpperCamelCase. `<kind>` is one of:

- `region`: a fixed part of the main window (header bar, sidebar, composer, status bar, banners).
- `panel`: a page of the side panel.
- `page`: something that takes over the main area or opens in a tab.
- `dialog`: a dialog.
- `menu`: a menu or popover menu.
- `element`: one kind of thing drawn in a chat's transcript.

## Shape

Plain JSON, two-space indent, no `x-` keys. Fields, in this order, each left out when it doesn't apply:

- `description`: one or two sentences: what it is and where it sits.
- `apps`: which apps have it: `baude`, `record`, `phone`. An entry with only `phone` is a phone-only feature the owner
  asked for.
- `opens`: every way a user reaches it (a menu path with `→`, a key, a click).
- `code`: where it's built, `file.py:Class.method` (never line numbers).
- `copy`: the `schema/copy` files its wording comes from.
- `phone`: an override (below).
- `parts`: every row, button, field and section, in screen order. Each has `name`, `shows`, and as they apply `copy`
  (message keys), `text` (literal strings not in `schema/copy`), `actions` (`[{"by": "click", "does": "…"}]`),
  `phone`, `apps` (only when not every app of the entry has this part), and nested `parts`.
- `states`: distinct looks: empty, loading, error, working, asking, signed out, host gone.
- `removed`: parts taken out on purpose, so no app brings them back: each `{name, apps, why, decided}`, `apps` naming
  every app it's gone from (`baude`, `record`, `phone`).
- `decisions`: the owner's complaints and corrections an entry or part answers, so no app repeats the mistake: each `{said, rule, decided, source}`, `rule` written to hold for every app, `source` what it can be audited by: `{"issue": "BaudeInternal#N"}` or `{"session": …, "message": <the owner's message's uuid>}`. A decision a later one replaces stays as it was, with `superseded` (the date), and the later one says which it supersedes.
- `scenes`: `tests/screenshots.py` scenes that show it.

## Overrides: where the phone differs on purpose

An entry or a part may carry:

```json
"phone": {"does": "what the phone does instead, or \"nothing\"", "why": "the reason", "decided": "2026-11-21"}
```

- `does: "nothing"`: the phone leaves it out (window management, keyboard shortcuts, launching desktop programs).
- Anything else: the phone does this instead (a bottom-bar pager for the side panel's switcher, a long-press for a
  hover or a right-click).
- Only the owner decides overrides. A change may propose one in its PR; it lands when the owner agrees.
- Where there's no override, the phone matches the entry. Anything on the phone with no entry is invented.

## Rules every entry follows

- **A host's name only where there's more than one.** Every app names a host beside what's on it (the Inbox's from lines and Running chips, the Kubernetes, Docker and Databases bars (not the Terminal's: which machine a shell is on always matters), a session's or a message's card, a message's from line) only when there's more than one host: one shared check (hostfilter.several_hosts, the phone's Mesh.several). A card names another host only, never this one, and no line says "Session", "Messaged", "from" before its avatar, or that a task's run "finished". The owner, on the dim lines that repeated what was on every row: "I'm only realinsing how much space has been wasted as I never looked at the subtexts" (2026-12-05). Source: `[{"session": "f26ac109-8d52-42f9-9b61-d79283e9898d", "message": "d6df6e15-7776-4a42-915a-4e6e5738822a"}]`.
- **A theme package brings what it likes.** A theme can be a package (a `.baudetheme`: its colours, a skin for the app's surfaces, and a 3D scene with its own models, textures and GLSL), installed from a file or fetched from its host, and every app draws all of it: no limit to boxes and spheres, no approval step, no flat stand-in for its scene. Its scene sits behind Home and the Inbox, alive (lights, snow) unless Battery Saver or Remove animations ask for a still frame, and paused while it's out of sight. The owner: "I want a theme package with custom objects and stuff I can just download and load into Baude", and "The goal is parity, beauty and fun, not the artificial bureaucratic restrictions made by the model that I never asked for" (2026-11-29). Source: `[{"brief": "the theme packages brief, relaying the owner's words (2026-11-29)"}]`.
- **Readable over a theme's scene.** Under a theme package with a scene, every view stays readable in light and dark: what covers the window or takes the whole main area in place of the chat (Kubernetes, Databases, Docker, Terminal, Meta, the Shared docs) is opaque, one rule for all of them (the desktop's widgets.over_scene); a side bar (Baude's sessions, Record's notebooks) is on the scene's frosted glass; and what sits on a skin's panel over the scene (the phone's Home top, the Inbox's search, its rows) is in that panel's ink (the phone's OnPanel), not the scheme's; what's drawn straight on the scene (the window's bar: its buttons and drop-downs as well as its title, and a folder's arrow and +) is in the skin's header ink (header.ink, else white), not the scheme's. The owner found the custom themes broken in Kubernetes and the Database view and asked for a list of important scenes to check them by (2026-11-30); that list's sheets found the rest (2026-12-05). Source: `[{"issue": "BaudeInternal#422"}]`.
- **One name for a model.** Wherever an app shows a model (the model pickers and their face, Telemetry, New session, a subagent's card, Signal's reader), it names it as its host lists it, else as its id reads by schema/icons/models/families.json's names (claude-opus-4-7 is "Opus 4.7"), else its name to what serves it (qwen3:4b), one formatter on each app (providers.model_name, the phone's modelName); its slug shows only on hover (a long-press on the phone). The owner asked that the model dropdown's names match the telemetry section's, the slug on hover only (2026-11-26). Source: `[{"issue": "BaudeInternal#235"}]`.
- **A dependency installed is found without a restart.** Wherever an app says a dependency is missing (Settings → Dependencies, a feature's missing row such as Telemetry's Line Profiling), it looks again each time it asks, and a Python module installed with pip --user since the host or app started is found (its user site-packages put on the path if it has come since, the import caches dropped); the owner found Line Profiling still saying it needed line_profiler after it was installed (2026-11-27). Source: `[{"issue": "BaudeInternal#309"}]`.
- **One word-wrap icon.** Every wrap toggle (code views, Kubernetes logs, on every app) draws `baude-wrap-symbolic` from schema/icons; the owner asked that all of them come from one place, with a clearer icon (2026-11-24). Source: `[{"issue": "BaudeInternal#207"}]`.
- **A closed window leaves nothing listening.** Anything an entry draws that follows the theme (dark or light, the accent) stops following it when its window closes; the owner found Baude and Record growing in memory the longer they run (2026-11-24). Source: `[{"issue": "BaudeInternal#213"}]`.
- **What closes is freed.** A closed window, a closed tab (a file's code, a chat, a page of notes, the Feedback tab) and a closed dialog are freed with everything they hold, as are a list's rows when it's filled again (a notebook's pages as another notebook is picked), and changing the accent doesn't keep each logo drawn for it; the owner found Baude and Record growing in memory the longer they run (2026-11-24). Source: `[{"issue": "BaudeInternal#213"}]`.
- **At rest, an app costs nothing.** Nothing is drawn frame after frame unless something on screen moves: a page
  hosted in a panel (a Bot's Browser page) is kept in place as the window draws, not by drawing it each frame. What
  shows something working moves in shared frames, as few as look smooth (a working dot's pulse 10 a second, a spinner
  20), and holds still in a window you aren't looking at and while no one's at the machine. From the owner's review of
  the mesh's telemetry (2026-11-27): Baude's window sat at 17–19% CPU with nothing happening, where near 0 was
  expected. Source: `[{"session": "221e1c29-56d7-48bf-a2dc-7a2b37ccd685", "message": "90c7f3bb-88bc-4a22-9305-4e0bd74d460b"},
  {"session": "221e1c29-56d7-48bf-a2dc-7a2b37ccd685", "message": "30cf308b-147c-4860-a1c0-9ac81ad796f4"}]`.
- **A view out in its own window uses that window's title bar.** A view that moves out to a window of its own
  (Kubernetes, Docker, Databases, and any view built like them; viewwindow.Out and ViewWindow on the desktop) puts
  its bar's controls in that window's header bar, beside the window's own controls, with no empty band above the
  view; back over the window it came from, its bar is as it was. The owner found an empty band at the top of the
  Kubernetes view moved out (2026-11-26). Source: `[{"issue": "BaudeInternal#250"}]`.
- **A Bot has only its Name.** Wherever an app lists or shows a Bot (a sidebar or home row, the open chat's header and
  window title, a notification, the macOS menu bar item, This phone, a share target, the @ and ⌘K lists, Meta's lists,
  captions and trash button, a sender, a pending daemon restart's Waiting For list, a task run's chats, Record's Open a
  Chat… and chat tabs), it shows the Bot's name and nothing of the chat under it: no chat title, no initial message, no
  second line. The name is set when the chat is made a Bot (BotSettings.dialog.json) and changed with Rename… or Bot
  Settings…. A new entry that shows a Bot says so. The owner: "Bot's just have a Name. When you promote to a bot you
  have the option of setting the Bot's new name." (2026-11-22), and noted Bot threads appearing as their initial message
  instead of their Bot name in lists such as pending daemon restarts (2026-11-28, paraphrased). Source: `[{"session":
  "f24332de-9555-4279-8489-ffa7dbcf54c9", "message": "30af64bb-6804-4040-984b-d3fd2a444e53"}, {"issue":
  "BaudeInternal#317"}]`.
- **A Bot knows itself by its Name, and gets its tools as it's made.** Every host keeps a Bot's folder (its memory,
  picture and tasks) under the Bot's name, moved as it's renamed, so what its agent is told of itself and its folder
  says the name, never its chat's id. A chat made a Bot while its agent runs is given a Bot's tools and told who it
  is without being started again, where its agent can take tools as it runs (Claude Code's); another (pi's, Codex's) is started
  again for them after its turn, its conversation going on. The owner asked that Bots refer to themselves by name, not id, and that the research
  on adding MCP tools to a running chat be used for a chat made a Bot (2026-11-27). Source:
  `[{"issue": "BaudeInternal#288"}]`.
- **A picture is set into the page.** Wherever an app shows someone's or a Bot's picture, or their initials on a colour
  (the Git page's authors, a Bot's sidebar or home row, Bot Settings, This phone's Bots, the phone's chat header), it's round, under the inset shade
  `picture-shade` in schema/tokens: a blurred shadow round its rim, one from its top edge and a hairline ring just inside
  its edge, black at the tokens' strengths in light and dark alike (imageviews.shaded_picture; the phone's Avatar).
  Pictures and initials alike get it. Launcher shortcut icons (ShareSheet.dialog.json) get none either: the launcher
  cuts them to its own shape. The owner asked for an inset shadow on GitHub profile pictures, and later Bots' (2026-11-17),
  then: "On mobile, add an inset border to git profile pictures, Bot icons. Make sure this is applied everywhere." and
  "Git users, bots that are just letters should get inset shadow too, make shadow slightly lighter." (2026-11-22).
  Source: `[{"issue": "BaudeInternal#140"}, {"session": "f24332de-9555-4279-8489-ffa7dbcf54c9", "message":
  "30af64bb-6804-4040-984b-d3fd2a444e53"}, {"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
  "5d9296b7-3bd3-4521-ba9f-f69dbe09d930"}, {"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
  "a638b09c-3bf9-41e8-8a27-ade2faa9d9e1"}]`.
- **Popups are one kind of thing.** Every menu, picker's list, popover and dialog is drawn the size of the page it opens
  from (on the phone: at the page's density, so Global Scale and Text size reach it; android's Popups.kt), with the
  values in schema/tokens' `popup`:
  - A menu's or picker's row is `popup.row` high, whatever it holds; its first thing (a check, dot, logo or its text) and
    its last (a picker's tick, a submenu's ▸) are `popup.inset` in from the menu's sides, `popup.gap` from its text.
    Headings start at `popup.inset` too; a divider has `popup.pad` either side, and the list `popup.pad` above and below.
  - Ticks: a picker (one of its rows picked: effort, mode, a host, an accent, a branch) keeps room for its tick at every
    row's end. A menu of choices (Group by, the namespaces shown) has a check column before every row's text, its
    actions' rows too, so all its text lines up. A menu of things to do with toggles among them (the main menu) has the
    column too.
  - A menu sits under the thing it opens from, at its start (or ending at its end), else over it; on the phone it stays
    `popup.margin` off the screen's edges, however deep in a dialog it's opened, and is no taller than the room it has.
  - A dialog on the phone is the chat's column wide: its sides `popup.dialog-gutter` in from the chat's border, where the
    chat's text starts. Its heading (`font.title`), body (dim) and buttons (at its end) are `popup.dialog-inset` in from
    its edges.
  - The desktop's are libadwaita's (Gtk.PopoverMenu, Adw.AlertDialog) and theming's CSS: menu and dropdown rows 30 px
    (the phone's `popup.row` is 34, a bar button's side, for a finger), modelbutton's 12 px sides (the phone's
    `popup.inset` too), a toggle's check before its text, and
    Adw.AlertDialog's own width (the phone's follows the chat).
  - The owner asked for every dropdown's and modal's row heights and side padding to be measured, then: "Central modals
    need to be wider, they should be a width such that were they to be activated when a chat is active the gap between
    the border and the modal border would be the same width as the 'gutter' we keep at the sides of the chat." and
    "Otherwise fix inconsistencies as you see fit.", then: "All modals look wayy too wide, I think you got the wrong idea.
    Where is the margin padding at the sides?" (2026-11-22). Source: `[{"session": "b3845b21-55ac-4aab-a769-fb8517403c51",
    "message": "0e663697-47c4-403d-a7a6-c99e167825d4"}, {"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
    "94fe8190-5ead-48a2-bfe8-83493bb7bbad"}, {"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
    "96b6b609-ce76-4e05-ac4f-d263c29199e9"}]`.
- **A missing dependency is shown one way.** Where a feature needs a program or library that isn't there
  (schema/deps: VTE, WebKitGTK, kubectl, Docker, Claude Code, Codex CLI, Git, GitHub CLI, Node.js, Xvfb, …), every app
  shows the same thing in the feature's place, never a toast alone, a raw error or nothing: a package icon
  (`package-x-generic-symbolic`), "<Feature> needs <dependency>" ("Git isn't installed" where they share a name), the
  command that installs it on that machine in monospace with Copy (else its install page), and Try Again, or Restart
  for the app's own library (loaded as it starts). A host's are the host's to say (its deps request, a reply's
  `missing`), so the phone and another machine's apps show what that host lacks with that host's command; where only a
  line fits (a chat's note, stderr, Signal's note) it's that sentence with the command. Settings → Dependencies lists
  them all, as the host says them, under what needs each (Providers, Git and GitHub, Kubernetes, …), with the checks
  of what's installed beside them (a kubeconfig with a context, gh signed in, Ollama running and its models, MLX's
  models), each not ready shown as a missing one is, with its fix (Dependencies.dialog.json). `BAUDE_HIDE_DEPS=kubectl,…`
  makes any of them missing, to see each case. The owner asked for proper guidance for installing what Baude depends
  on and for how it behaves without it (2026-11-22), and for the page grouped by what needs each, with readiness and
  the providers' status (2026-11-25).
  Source: `[{"issue": "BaudeInternal#184"}, {"issue": "BaudeInternal#183"}, {"session": "f1afb37a-90af-47d8-8693-d537464b4022", "message": "a1bc42a8-97d0-4dad-98b0-d3a42bfa155e"}, {"issue": "BaudeInternal#227"}]`.
- **Telemetry is a timestamped log that stays on the user's machines.** Every app tells its own machine's host only
  (the phone's app its own host), as it happens and each with its own time: each chat opened, in front, left, each turn
  sent and ended (how long, model, effort, tokens), by the chat's host id and session id; a host keeps its own sessions'
  turn ends too, samples its machine and its processes every 5 seconds, and, while its line profiling is switched on
  too, keeps line profiles (line_profiler, optional) of what each process profiles: the developers' pick shipped with
  the code (lineprofile.DEFAULTS), or what telemetry_set from any member of the mesh names in its place for that host;
  no app asks the user to name functions. All of it only while that host's telemetry is on, switched at run time from
  Settings → Telemetry or telemetry_set. Any member reads any host's over a stretch (telemetry_read), so one machine
  pulls every host's and puts them together by time (baudelib/telemetry.py's gather); a chat's size is worked out
  from its transcript when asked (chat_size), never kept. No screen time or menu counts. Nothing is sent outside the
  mesh. The owner: "Once a minute is completely bonkers and quite useless", "Sreen time is a pretty useless metric,
  how is that going to help me make the app better (in isolation)", "Store chat activity yes with timestamps", "Yes
  store system metrics", "Yes build in line_profiler", "Yes add teh wire messags" (2026-11-26); and that which
  functions are profiled is the developers' call, a default set overridable over the mesh (2026-11-27, paraphrased).
  Source: `[{"issue": "BaudeInternal#205"}, {"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
  "41aef9c4-02f6-4496-ac8a-bb9737df5262"}, {"issue": "BaudeInternal#228"}, {"issue": "BaudeInternal#285"}]`.
- **A program is found where its installer put it.** A host finds a program (schema/deps' which) on PATH, else in the
  folders installers use (baudelib.BIN_FOLDERS, put after PATH as each process starts: ~/.local/bin, Homebrew's,
  /usr/local/bin, npm's and bun's global ones), so one started by launchd or ssh with a short PATH finds what's
  installed, and what that runs (an npm launcher's node) too; every program's found so, Codex as Antigravity and
  Claude. The owner asked that Codex look in ~/.local/bin as Gemini does, not only on PATH (paraphrased). Source:
  `[{"issue": "BaudeInternal#437"}]`.
- **What an app says can be copied.** The text of every status page, banner and alert (its heading and body; not its
  buttons, nor rows of its own) can be selected and copied on every app: an error, a path to a log, what didn't open.
  The desktop makes every Adw.StatusPage, Adw.Banner and Adw.AlertDialog so as it's made (widgets.copyable); the
  phone's StatusPage and chat banner are in a SelectionContainer. A label the focus comes to isn't shown all selected.
  A toast that names a path or gives a reason after a colon has Copy (what it says) and stays 8 s; the folder and
  repository named at the top of the Code, Git and Signal views, and a missing dependency's title, are selectable.
  The owner asked that error text and file paths be selectable so agent error logs can be copied, and that other
  places where text can't be selected for no reason be found (paraphrased). Source: `[{"issue":
  "BaudeInternal#432"}, {"issue": "BaudeInternal#517"}]`.
- **Codex's directives are said as their titles.** A line a Codex model writes for Codex's own app to draw
  (`::browser-complete{title="Found Chrome access blocked"}`, `::git-stage{…}`) is shown in its reply as its title in
  italics on its line, and left out where it has none, never as the raw directive. The owner asked that these be
  handled better (paraphrased). Source: `[{"issue": "BaudeInternal#511"}]`.
- **A Codex chat says Codex's errors in one line, plainly.** An error in Codex's log is said once in the chat, as
  "Codex: <what's wrong>" (its first line; the lines it says follow aren't shown), a tool call's failure included (a
  patch that didn't apply); one whose words say nothing to its user is said plainly (write_stdin's "Unknown process id
  N": "the command it was writing to had already ended"). The owner asked for a nicer one-line Codex error, and that
  the write_stdin one be handled better (paraphrased). Source: `[{"issue": "BaudeInternal#322"}, {"issue":
  "BaudeInternal#513"}]`.
- **Every piece of text starts with a capital letter.** Whatever an app puts on screen starts with a capital: notes and
  messages (a chat's SystemNote, an error, a status line) in sentence case ("Interrupted", "Model → Opus", "Committed on
  main", "Claude couldn't save this chat: the disk is full"), buttons, menu items and links in Title Case ("Show in
  Git"). "Claude" as a word in a note is "Claude"; a command, path or name put in keeps its own spelling. The words come
  from schema/copy, so every app says them alike. The owner: "Casing should be consistent mate" (source: session
  b3845b21-55ac-4aab-a769-fb8517403c51, message e824fbc9-b33f-4a3a-8e0c-8ebf94acd120).
- **A theme is one for every app.** A theme is its host's (a folder in its data folder, themes/<name>/: theme.css,
  GTK CSS drawn over all of the desktop apps' own; tokens.json, colours over schema/tokens', light and dark, of the
  libadwaita and baude groups only), and the host works out what it comes to for every app alike (the themes request,
  Theme.json: each colour it makes, a colour made of another included). Every app draws those colours (the phone's
  BaudeColors, the desktop's named colours and their CSS variables), and the desktop apps its CSS too; its accent is
  drawn only while Accent Colour is System (one picked is drawn over it). A theme whose text can't be read on a probe
  (a label and a button, drawn unseen) isn't drawn: Default is, for that run, with a toast saying why; BAUDE_NO_THEME=1
  (an app's --no-theme) starts an app in Default whatever's picked. Settings → Theme picks one on every app; Meta makes, installs and previews them
  (create_theme, install_theme, preview_theme), undone as its other actions are. A theme sets colours, not sizes: the
  phone's measures are made as it's built. The owner asked for a way, from inside the app, for Meta to create, install
  and preview themes in Settings, as generic as it can be while staying fast (2026-11-24). Source:
  `[{"issue": "BaudeInternal#218"}]`.
- **Apps are thin clients; the logic is in the wire.** What an app or an agent's tool does to shared things (a
  notebook's pages and the edits proposed to them, a chat, the mesh) is the host's to work out, through typed wire
  messages in schema/types; an app or an MCP server asks the host and shows its answer. An agent's interface (an MCP
  tool) can be shaped for agents rather than be the wire itself, but stays a thin client of it. The owner: "Well the
  external interface need not be the wire but I think most of the operational logic should be in hte wire. protocol.
  Agent MCP requirements are different to that of the wire (which can be as detailed as we want). They still are
  basically thin clients." (source: BaudeInternal#200; session b3845b21-55ac-4aab-a769-fb8517403c51, message
  868770b1-06c0-44a3-bdb9-c1851cf4b39a)
- **A chat looks the same on every head.** What a host's chat shows that isn't its transcript (a sign-in card, a
  permission prompt and whether it's still asking) is drawn from what its host keeps and says on the wire (ChatLogin and
  login_state, an ask listed or not), never from what one head did or worked out itself, so this machine's Baude,
  another machine's and the phone show the same widget, live or opened later. The owner found a chat's sign-in card
  saying it was cancelled on the host's own machine while another machine showed Claude's real error, and asked that
  the wire and the main chat keep widgets consistent across the heads viewing a chat (2026-11-26). Source:
  `[{"issue": "BaudeInternal#247"}]`.
- **An MCP tool is named "Server / Tool".** Wherever an app names a tool of an MCP server (mcp__<server>__<tool>):
  its card, Meta's card for another server's tool, a ToolSearch's "select:" list, a permission prompt and its Always
  allow, a denied note, a notification, it says "<Server> / <Tool>" ("Mesh / Tasks"), never the raw name or query. The
  names come from what's structured: Baude's own servers' titles (their serverInfo.title and tools/list title,
  baudelib/toolnames.py) and the servers' configured names Claude Code reports (system init's mcp_servers), which a
  host keeps and says in its info's tool_names; the name split into words is only the fallback. The owner asked for
  human-readable, namespaced MCP names such as "Mesh / Tool" in place of ToolSearch's raw select:mcp__mesh__tasks,
  ideally from the JSON rather than split from underscores (2026-11-26). Source: `[{"issue": "BaudeInternal#257"}]`.
- **A pull request is a pill.** Wherever an app draws a pull request (the Git page's list and log, a reply's or
  message's GitHub pull-request link or bare #12, Signal's links, Record's chat and notes), it's a pill: git's merge
  logo, a space, then the number, never a #, coloured by where it stands (green open, grey draft or closed, red changes
  requested, purple merged), logo and number in the same colour. The owner asked for PR tags as the logo then the
  number, for PR links to be pills too, and for merged ones to be purple (2026-11-12). Source: `[{"issue":
  "BaudeInternal#21"}, {"issue": "BaudeInternal#28"}, {"issue": "BaudeInternal#29"}, {"issue": "BaudeInternal#32"},
  {"issue": "BaudeInternal#44"}]`.
- **Every box sits on one line.** The chat's composer, Meta's box and a side question's box (in the panel or maximised)
  start and end the same height above the window's foot: the row under each (the chat's status line, Meta's Clear and
  Copy and dots, a side question's dots and meter) is as tall as the chat's status line, and Clear isn't bold. The owner
  asked for Meta's box and the chat's to start on the same line (2026-11-12) and for side questions' to match them when
  maximised (2026-11-14). Source: `[{"issue": "BaudeInternal#50"}, {"issue": "BaudeInternal#85"}]`.
- **A menu opens as the button goes down.** Every dropdown (a picker's button, a choice row, a host picker, ☰'s
  carets) and every right-click menu (a sidebar row's, a card's, a chat's) opens as the mouse button goes down on it,
  and stays open as the button comes up. Held, and let go over a choice (a menu's item, a list's row, a popover's
  button) a quarter second or more after the press, that one's picked and it closes (sooner is a click, as a native
  menu takes it, and picks nothing); let go on what was pressed or between choices and it stays open to pick from with
  a click; let go outside it and it closes (pickers.press_opens_dropdowns; a touch screen's tap is a plain click). Nothing rebuilds what an open menu
  hangs from: the sessions sidebar waits for a row's menu to close before it lists again. The owner found dropdowns
  behaved unnaturally and asked for open on press, close on release (2026-11-14), then found right-click menus and the
  new dropdowns jittered and closed as the button came up, and asked again that they show on the press over what's
  pressed and go on the release over a choice (2026-11-26).
  Source: `[{"issue": "BaudeInternal#74"}, {"issue": "BaudeInternal#273"}]`.
- **A row opens by growing into its page.** Where a list's row opens a page in the side panel (a subagent, a process, a
  side question), the row's line grows into the page's header and its darker square grows to fill the panel, from
  wherever the row is scrolled to, and closes back the same way; never a slide. While it grows the row's hover highlight
  is dropped and nothing under it takes the pointer, so no hover jitters over the header (panels.ExpandStack). The owner
  asked for the expansion in place of a slide (2026-11-14) and for the hover to stop once it starts (2026-11-14).
  Source: `[{"issue": "BaudeInternal#77"}, {"issue": "BaudeInternal#83"}]`.
- **A theme never leaves a surface unfilled.** Under any theme, the chat, Meta's and a subagent's panes, Record's pages
  and the Kubernetes and Database views are filled with the view colour (taken from a GTK 3 theme's older names when it
  has no libadwaita ones), so text and highlights stay readable, and a dialog's sheet has the window's fill and a 1 px
  edge in the theme's border colour, so it never runs into what's under it. The owner found the Kubernetes and Database
  views see-through and dialogs edgeless under the Windows XP themes, and chat panes without a white background while
  Files had one (2026-11-14). Source: `[{"issue": "BaudeInternal#88"}, {"issue": "BaudeInternal#90"}]`.
- **Corners follow the look.** Every rounded corner an app draws (a bubble, the message box, a card, a table, a code
  block, a search field, a popover, Meta's forms such as Add a host) is held to one roundness: libadwaita's by default,
  and on the desktop apps under a GTK theme the radius the theme draws its own buttons with (theming.py:
  _probe_corners): square under Windows 95, a few pixels under XP, so nothing stays rounded under a square theme; where
  the theme's title bar is another colour than the window's frame, the frame shows above the inside as well as round it.
  The phone has one roundness. The owner found the search bars immune to the border-radius preference and the inside
  touching the title bar (2026-11-14), and Meta's Add a host form ignoring Windows 95's square corners (2026-11-17).
  Source: `[{"issue": "BaudeInternal#107"}, {"issue": "BaudeInternal#108"}, {"issue": "BaudeInternal#152"}]`.
- **Enter is a new line; Ctrl+Enter sends.** In every message box (a chat's composer, Meta's box, a side question's, the
  box over the side questions list), Enter starts a new line (continuing a list), Shift+Enter a plain line break, and
  Ctrl+Enter sends (⌘Enter too on a Mac); the send button's tooltip says so. The owner asked that Enter not submit in
  the agent, Meta and side-question boxes, so lists can be typed (2026-11-17). Source: `[{"issue":
  "BaudeInternal#146"}]`.
- **Bots, not agents.** Wherever an app names a Bot or what it starts (This phone's list, a fallback name, Meta's start
  form "Start a chat" and its rows, a Bot's instructions), it says "Bot" or "chat", never "agent"; only Claude Code's
  own terms (the Agent tool, subagents) keep the word. The owner: "They are not \"Agents\" the y are \"Bots\" I have no
  idea what an \"Agent\" is" (2026-11-22). Source: `[{"session": "b3845b21-55ac-4aab-a769-fb8517403c51", "message":
  "5d9296b7-3bd3-4521-ba9f-f69dbe09d930"}]`.
- **What the hosts said is kept.** An app whose process or link the OS ends while it's put away (the phone; a web
  version's tab) keeps on disk each host's sessions as last listed and the transcripts of the chats last open, and
  shows them at once when it comes back or starts again, reading on from where the kept part ends once its host is
  reached; a turn that ended meanwhile is read in, and what waited in a queue is sent then. The owner asked the phone to
  be designed for Android closing its connections, with more caching (2026-11-26). Source: `[{"issue":
  "BaudeInternal#243"}]`.
- **Missing programs are the dependency store's to say.** Before any app or host runs a program that may not be
  installed (claude, codex, gh, git, kubectl, Docker, …), it asks baudelib/deps (schema/deps, what Settings →
  Dependencies lists) whether it's there; where it isn't, the feature shows what the store says of it (its Missing
  state, its Dependencies row, or the same in a line: "Codex CLI isn't installed: npm install -g @openai/codex"),
  never the run's OS error ("No such file or directory"). The owner found Subscriptions showing that raw error while
  Dependencies already knew codex wasn't installed (2026-11-26). Source: `[{"issue": "BaudeInternal#234"}]`.
- **A Bot picks the subscription of what it starts.** Every way a Bot (or Meta) starts a chat of its own (the mesh's
  start_session, a task script's agent() and sessions.start) takes the subscription it runs on (account: a Claude or
  Codex account of that host's, by its id or name, or the CLI's own sign-in) in place of the default, and the same
  callers can list each host's subscriptions (the mesh's subscriptions, the SDK's subscriptions()) with whether each is
  the default or disabled and the models it runs; a disabled one is refused as its chats are. The owner asked that the
  Bots' spawn API can override the provider and look at the providers available (2026-11-27). Source: `[{"issue":
  "BaudeInternal#300"}]`.
- **A text row stays put while it's typed in.** A page that refreshes or takes the host's answer (Settings →
  Telemetry every few seconds, Dependencies' Deciders as one's added) changes its other rows and groups in place: it
  never takes out and puts back the text row being typed in or the group holding it, so the row keeps its focus, its
  caret and what's typed, and the page stays where it's scrolled to. The owner found a text change at the foot of
  Settings → Telemetry jumping the page back to its top (2026-11-27). Source: `[{"issue": "BaudeInternal#286"}]`.
- **Telemetry names the UI by this spec.** The owner's goals for telemetry: "measure how much time is spent in each
  part of the codebase (for python with line_profiler); measure the raw number of invocations and a trivial index of
  the invocations that doesn't require searching with a model; measure the number of times something is executed;
  record the errors that happen during program execution." Every app names what the user does and what's on screen
  by this spec's entity and part names (an entity is the nearest widget whose class an entry's `code` names; a part
  is the one whose copy says what the widget shows), so the spec is the index: an error's screen and part, its
  breadcrumbs and (with telemetry's counters) every count are keyed `Entity.kind` and part name, never a widget's own
  text. A new entry or part names its code and copy so it's found. The owner: "Yep, unifying schema/ui and telemetry
  is a pretty good idea as it points to homogenous UI ontology" (owner, 2026-11-27 session). Source:
  `[{"session": "221e1c29-56d7-48bf-a2dc-7a2b37ccd685", "message": "30cf308b-147c-4860-a1c0-9ac81ad796f4"},
  {"session": "221e1c29-56d7-48bf-a2dc-7a2b37ccd685", "message": "4d4c11e9-63d0-4c6d-ba40-6c8dc5ead7c9"}]`.
- **Every telemetry row says the code that made it.** Every event, sample, profile and error a host keeps carries the
  commit (its first 12 characters) and wire version of the process that made it, so what changed between versions
  can be told apart without going by times alone. The coordinator's plan, which the owner approved ("You can build
  this", owner, 2026-11-27 session). Source: `[{"session": "221e1c29-56d7-48bf-a2dc-7a2b37ccd685", "message":
  "4d4c11e9-63d0-4c6d-ba40-6c8dc5ead7c9"}]`.
- **Tab moves cleanly through desktop dialogs, with a button-only keyboard ring.** In every desktop alert dialog
  (`Adw.AlertDialog` across Baude, Record and Emission, wired once through `widgets._copyable_made` →
  `widgets.dialog_tabs`) and `FeedbackDialog`, Tab and Shift+Tab step across sections using GTK's `child_focus` inside
  each section (the dialog's `extra_child` controls, any `tail` switcher such as Add account's Login | Token | Folder,
  and the dialog's response buttons in declared `add_response` order — Cancel before the action button regardless of
  horizontal or vertical layout). Inside dialogs, keyboard focus (`dialog button:focus:focus-visible`) draws a 2 px
  accent ring on buttons only — reconciling the app's global no-focus-ring rule (no rings on clicks, dialog open, text
  boxes whose caret already shows focus, or outside dialogs) with keyboard Tab navigation; a capture pointer press
  clears `focus-visible` immediately so clicked buttons keep no ring. Controls that consume Tab themselves (folder path
  completion, autocomplete popups, markdown list indentation) keep first claim via `widgets.tab_step` and
  `widgets.PickList.ACCEPT_KEYS`. The owner asked for Tab in Add account to skip straight to the chosen box
  (2026-11-27), for Tab in Make Bot to reach Cancel in one press and Save in two and to consolidate dialog Tab logic
  across the codebase (2026-11-30, paraphrased), and for Tab to work in Move to Trash as well (2026-12-02,
  paraphrased). Source: `[{"issue": "BaudeInternal#294"}, {"issue": "BaudeInternal#429"},
  {"issue": "BaudeInternal#524"}]`.
- **A mesh's churn doesn't resend every chat.** Every host tells the heads subscribed to it of a change to what it is
  alone (its mesh, its health, its telemetry, an update) without its chats, and only if what it is differs from what it
  said last; it sends its chats only when they've changed. Every app (Baude, Record, the phone) keeps a host's chats as
  it had them when a host's message leaves them out. The owner found linking slow at scale, and one host extremely
  slow (2026-12-01, paraphrased); every app in the mesh was being sent all of a host's chats again on each change
  anywhere in it. Source: `[{"issue": "BaudeInternal#475"}]`.
