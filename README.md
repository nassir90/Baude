# Baude

Baude is a desktop app for [Claude Code](https://claude.com/claude-code) and other agents, written in Rust
([rust/](rust/BUILDING.md)): a GTK4 / libadwaita desktop and a GPUI one, the host process every machine runs (the
daemon), and three companion apps, Record, Emission and Multiplex. It runs the `claude` CLI and shows the chat, its tool
calls and every session on the machine.

![Baude desktop with Markdown tables, syntax-highlighted code, Signal links, and live Git history](docs/screenshots/desktop-hero-dark.png)

## Desktop (GPUI & GTK)

Baude ships two native Rust desktop frontends — a hardware-accelerated **GPUI** app and a **GTK4 / libadwaita** app — sharing the same core, host daemon, themes, and companion apps.

| | |
|---|---|
| ![GPUI desktop (light)](docs/screenshots/desktop-gpui-light.png)<br>GPUI desktop with Files panel | ![GTK4 desktop (dark)](docs/screenshots/desktop-gtk-dark.png)<br>GTK4 / libadwaita desktop |

## Panes and browser use

Split the main workspace into any combination of chats, live Multiplex terminals, and embedded Emission browsers — drag panes to rearrange or ask Meta to lay them out. Every chat pane is a full independent session with its own folder, model, and composer; active browser and terminal panes glow in the accent colour while a Bot drives them.

| | |
|---|---|
| ![Chat and terminal split](docs/screenshots/panes-chat-terminal.png)<br>Two-pane split: chat beside a live Multiplex terminal | ![Chat and Emission browser in panes](docs/screenshots/panes-chat-browser.png)<br>Browser use in panes: live Emission browser beside the chat |
| ![Multi-chat workspace](docs/screenshots/panes-multi-chat.png)<br>Multi-chat layout: two independent sessions side by side | ![Four-pane workspace](docs/screenshots/panes-quad-activity.png)<br>Four-pane grid: chat, live browser, and two terminals with active-pane glow |

## Themes

Install `.baudetheme` packages from **Settings → General → Theme** (including 3D backdrops, glass chrome, classic desktop skins, and custom palettes). Themes apply live across Baude, Record, Emission, and Multiplex.

| | |
|---|---|
| ![Christmas theme](docs/screenshots/theme-christmas.png)<br>Christmas (3D snowy backdrop, gift-card sidebar, frosted panes) | ![Frutiger Aero theme](docs/screenshots/theme-aero.png)<br>Frutiger Aero (sunny meadow backdrop and glass surfaces) |
| ![Windows XP theme](docs/screenshots/theme-xp.png)<br>Windows XP Luna (classic glossy chrome) | ![Claude theme](docs/screenshots/theme-claude.png)<br>Claude (warm editorial dark palette) |

## Voice mode

Talk to any chat or Bot hands-free with real-time voice mode and push-to-talk dictation. While a call is active, a draggable floating voice mini-widget stays within reach across chats with live audio level bars, mute, jump-to-chat, and end-call controls.

![Voice mode with floating mini-widget](docs/screenshots/voice-widget-dark.png)

## Chat and navigation

| | |
|---|---|
| ![Command palette](docs/screenshots/palette-dark.png)<br>Command palette (`⌘K` / `Ctrl+K`) across chats and files | ![Markdown](docs/screenshots/30-markdown-gallery-light.png)<br>Markdown |
| ![Signal links](docs/screenshots/37b-signal-link-kinds-light.png)<br>Signal links | ![Compaction](docs/screenshots/compaction-light.png)<br>Where Claude compacted the chat |
| ![Mesh subagents](docs/screenshots/mesh-subagents-light.png)<br>Subagents and messages across the mesh | ![Attachments](docs/screenshots/42-composer-attachments-light.png)<br>Attachments |

Code is set in JetBrains Mono, at the size that matches the text around it. Settings → Code Font picks another:
the open fonts in [fonts/](fonts/README.md) (SIL Open Font License), or macOS's SF Mono and Menlo.

## Tools and permissions

| | |
|---|---|
| ![Tool calls](docs/screenshots/29-tool-group-open-light.png)<br>Tool calls | ![Command prompt](docs/screenshots/10-permission-bash-light.png)<br>Command approval |
| ![Edit prompt](docs/screenshots/11-permission-edit-dark.png)<br>Edit approval | ![MCP prompt](docs/screenshots/14-permission-mcp-light.png)<br>MCP tool approval |

## Git, Kubernetes, Docker and Databases

Inspect repository history, Kubernetes pods and logs, Docker containers, and interactive database entity-relationship diagrams on any host of the mesh without leaving Baude or Record.

| | |
|---|---|
| ![Databases](docs/screenshots/databases-dark.png)<br>Interactive database schema diagram with foreign keys and minimap | ![Git](docs/screenshots/38f-git-light.png)<br>Git history |
| ![Kubernetes](docs/screenshots/38e-kubernetes-logs-light.png)<br>Kubernetes pods and logs | ![Slash commands](docs/screenshots/43-slash-completer-light.png)<br>Slash commands |

## Feedback

| | |
|---|---|
| ![Send Feedback](docs/screenshots/92-feedback-with-capture-light.png)<br>Send Feedback with live window capture | ![Ongoing Feedback](docs/screenshots/96-feedback-ready-light.png)<br>Ongoing Feedback |

## Inbox and Shared docs

Bots and background tasks send structured decisions to your **Inbox** — with Markdown tables, inline images, form inputs, and action buttons — synced across every desktop and phone. **Shared** keeps a cross-host team notebook with `[[wiki]]` links that every agent can read and propose edits to.

| | |
|---|---|
| ![Inbox ask](docs/screenshots/inbox-ask-light.png)<br>Inbox ask with Markdown table, form inputs, and action buttons | ![Shared docs](docs/screenshots/shared-docs-light.png)<br>Shared cross-host notebook |

## Meta

Meta (the spanner, first in the right bar of Baude and of Record) is a helper that operates the app: ask it to move
chats into a group, archive or rename them, list only some hosts or groups, or, in Record, move, add or delete pages
and propose edits to them. Every change it makes with the app's own tools shows under its reply with undo, and is
marked in the left bar (green added, red removed, blue moved) until you keep or undo it. Asked about a setting, it
changes it and puts the setting's own row in the chat for you to adjust. It runs on Haiku unless Settings → Meta says
another model: any model your claude lists, or any in the mesh that can call tools (Settings → Meta → Provider says
where it runs, and picks another host's copy), each given Meta's tools. On Claude's models it also runs shell
commands, edits files and looks things up on the web, in Claude Code's Auto mode, so it checks things for itself (a
file's path, what a host has, over ssh) rather than asking you; what Auto mode holds back it asks you about, Allow or
Deny, and commands and file edits have no undo. In Record it never edits the pages' own files. Settings → Meta → Run
commands turns that off; other models only read. It sets models up too: it says what runs them here, checks Ollama's
models and removes those that don't load (asking you first), adds an MLX model you've downloaded or an
OpenAI-compatible server, and builds `apple-claude` (asking first). It installs or downloads nothing you didn't ask
for. When a conversation is more than the model's context window holds (another model picked, or the conversation
grown), "Context Exhausted" shows over its box, the box off, and the context bar shows it full, the tokens used over
the window's, till a model with a bigger window is picked or the chat's cleared; Baude's chats do the same. Ctrl+M (Control on macOS too),
from anywhere in the window, shows it and puts the focus in its box; pressed again while it's open, it closes it.

![Meta operating the app with inline form](docs/screenshots/meta-panel-light.png)

## Bots

A chat on a host made a Bot (right-click → Promote…) gets a name and a picture, and is listed at the top of the
sidebar. Its agent is given its name and its memory each time it starts; the Memory page shows the Bot's changes to
its memory, to accept or reject. Its tasks are scripts its host runs, by hand or as a schedule or a git push fires
them, asking the Bot when they can't decide or fail (docs/tasks-design.md); and it has a browser of its own (see
Emission).

| | |
|---|---|
| ![Bots](docs/screenshots/bots-memory-light.png)<br>Bots, and a Bot's memory | ![Tasks](docs/screenshots/bot-tasks-light.png)<br>A Bot's tasks |

## Codex backend (draft)

Install and sign into the Codex CLI on the machine hosting the session. Baude looks for
`codex` on the host process's PATH. Set `BAUDE_CODEX` to the executable path if needed,
then restart the Baude host process. The model picker lists the GPT-6, GPT-6.1,
and GPT-5.6 variants that Codex offers on that host, with each model's reasoning
effort options. Meta's Intelligence picker uses the local host's Codex catalog
and gives Codex access to Meta's app tools. You can also choose a model from the
headless entry point:

```bash
baude-oneshot --model codex/gpt-6.1-sol --cwd . "Describe this repository"
```

Codex chats start in **Manual** (Codex's Ask for Approval). **Auto** routes
requests to Codex's automatic reviewer with the same workspace sandbox.
**Bypass Permissions** runs without the sandbox or approval prompts. Changes apply on the next turn. The
headless equivalents are `--mode default`, `--mode auto`, and `--mode bypassPermissions`.

The headless entry point also accepts `codex/<model-id>`. Codex App Server runs the
turns using the selected permission mode. Baude stores a display
history for chats started through Baude, and resumes the native Codex thread by ID.
Move to Trash moves Baude's transcript and leaves Codex's own copy in Codex.
Existing standalone Codex threads are outside the draft's scope. The draft supports
streaming text, command and file-change results, MCP tool results, basic approval
prompts, and interruption. Claude slash commands, conversation forks and rewinds,
and Codex-specific approval requests without a Baude UI are outside its scope.

## Google Antigravity backend

Baude can run Google's official Antigravity ACP agent through the `agy` CLI, as T3 Code does.
Install Antigravity CLI 1.5.1 or later using Settings → Dependencies. Baude finds `agy`
on the chat host's `PATH` or in standard locations such as `~/.local/bin`; set
`BAUDE_ANTIGRAVITY` to its executable path if needed, then
restart `baude-headless`. In Settings → Subscriptions, add an Antigravity account with
Google sign-in or an existing signed-in Gemini directory on that host. Each added login
uses its own directory, and a chat can select its account in the provider picker. The
CLI default uses the host's existing Antigravity sign-in; you can sign in to it with
`agy acp --login` on the host. `BAUDE_ANTIGRAVITY_HOME` optionally selects a directory
for that CLI default.

The picker shows **Antigravity (default model)** as soon as `agy` is found. It discovers
the account's available models from ACP and adds them to the picker after sign-in. The
headless command also accepts `--model antigravity/default` or `antigravity/<model-id>`.
Baude keeps display history and resumes the native Antigravity session by ID. Text,
tool calls, permission requests, usage, cancellation, and image prompts are supported.
Subscriptions shows five-hour and weekly quota bars when a running Antigravity local
server exposes them. It also shows the latest ACP context tokens and reported cost per
account. Until a local quota server is available, the context and cost appear after a turn.
Manual and Bypass Permissions work; Auto is available when the Antigravity agent reports
its native Auto mode. The CLI remains responsible for its own authentication, downloads,
files, terminal, and model availability. Baude does not install or update `agy`.

## Subscriptions and local models

| | |
|---|---|
| ![Model picker](docs/screenshots/model-picker-dark.png)<br>Unified searchable model picker (Claude, Antigravity/Gemini, Codex, Apple, Ollama, MLX, OpenRouter) | ![Settings and Subscriptions](docs/screenshots/settings-subscriptions-dark.png)<br>Settings → Subscriptions, Dependencies, Telemetry, and Access |

In Baude or Record, open **Settings → Providers** to add named subscriptions on this machine.
For Claude, paste a token from `claude setup-token`. For Codex, link an existing file-backed
`CODEX_HOME` signed in with ChatGPT or sign in with a device code to create a separate profile.
Select the account before creating a chat. Hosted sessions keep their account when resumed.
Each mesh host uses its own profiles. Claude tokens are stored in an owner-only local database
under Baude’s configuration directory. Codex manages its credentials inside each profile.
Subscriptions reads Codex plan limits from the signed-in account's usage endpoint without
sending a chat turn; if its access token expires, Codex refreshes the sign-in.

Besides Claude's, a chat can run a model one of this machine's inference providers serves: Apple's on-device model
(`apple-claude`, once it's built), MLX (`pi-claude`'s own server, on the models in `pi-claude/models.json`, or
added in `settings.json`'s `mlx_models`, that you've downloaded), [Ollama](https://ollama.com) (`settings.json`'s `ollama_url`, else `OLLAMA_HOST`, else 127.0.0.1:11434), or any OpenAI-compatible server
listed in `settings.json`:

```json
"endpoints": [{"id": "lmstudio", "name": "LM Studio", "url": "http://127.0.0.1:1234/v1", "key": "$LMSTUDIO_KEY"}]
```

All but Apple's run in [pi](https://pi.dev), which speaks their API, through `pi-claude` (pi installed in
`$XDG_DATA_HOME/baude/pi`, by default `~/.local/share/baude/pi`). The model picker lists Claude's models, then every
model of the chat's host and of the
other members of the mesh, each once however many hosts have it, each with its family's icon and under its
family's name (Claude, Qwen, Gemma…), with a search box on top: type to narrow, ↑ ↓ and Enter to pick. A model
picked runs on the first provider that has it:
the chat's host's, else the mesh's. The picker left of it says where the chat's model runs (local / MLX, studio /
Ollama), listing each provider that has it, by host: picking another moves the chat's model there. With one it's
greyed; on Claude's models it's gone, as Claude isn't a provider: `claude` runs Claude's models on the machine it's
on. The chat stays on its host either way: another member's Ollama or OpenAI-compatible server runs for it through
the mesh's proxy, so Meta can use it too, and its Apple or MLX model runs there as an agent whose tools are the
chat's host's. An Ollama model gets the context window Ollama loads it with (4k
unless its context length is raised), which is too small for pi's instructions and tools: the chat says so.

## Running it

Download a release (GitHub's `rust-v0.1.N` pre-releases: the desktop for your system, and the daemon for a host with no
desktop), or build it from `rust/` ([rust/BUILDING.md](rust/BUILDING.md)): Rust 1.99+, GTK 4 and libadwaita 1.7+ for
the gtk-rs desktop, and the `claude` CLI, signed in.

Installed, the desktop writes `~/.local/bin/baude`, `record`, `emission`, `multiplex`, `baude-oneshot` and `baude-mcp`,
and `baude-daemon install` writes `~/.local/bin/baude-headless`, the host process. Another machine (Baude, the phone,
the mesh) runs `~/.local/bin/baude-headless connect` over ssh, so every machine you add as a host needs the daemon
installed. Add `~/.local/bin` to your `PATH` to type them:

```bash
baude             # in the current folder
record            # Record
```

On macOS, Baude and Record post their notifications through a small notifier app each, with their own name and logo,
an Open button and a Bot's picture. Run `tools/macos-sign.sh` once: it makes a code-signing certificate that stays on
your Mac, so the notifiers keep the same signature from one build to the next and macOS keeps your permission for them. [docs/macos-signing.md](docs/macos-signing.md) says what it makes,
how to check and remove it, and how to sign with your own Apple Developer ID instead. Until then notifications come
from Script Editor.

## Record

Record, the second app, keeps notebooks of wiki pages in your own words (with `[[Page]]` links, sub-pages, `@`/`+`/`#` references, `⌘K` search, and bookmarks), with Meta beside them, and reads a Claude Code chat beside your notes.

| | |
|---|---|
| ![Record (dark)](docs/screenshots/record-notes-dark.png)<br>Record GPUI: nested pages, wiki links, tabs, and Meta/Files/Git bar | ![Record (light)](docs/screenshots/record-light.png)<br>Record with chat reader beside notes |

## Mobile (Android)

[android/](android/README.md) is Baude for your phone: all of your hosts, chats, Bots, Meta, Inbox asks, and streamed Bot browsers over ssh or Tailscale.

| | | | |
|---|---|---|---|
| ![Android hosts and Bots](docs/screenshots/android/home-dark.png)<br>Hosts & Bots | ![Android chat](docs/screenshots/android/chat-light.png)<br>Chat & subagents | ![Android Meta](docs/screenshots/android/meta-light.png)<br>Meta with undo | ![Android Bot browser](docs/screenshots/android/phone-use-light.png)<br>Bot browser on phone |

## Emission

Emission is Baude's browser, a window of its own for now: tabs, back and forward, an address bar that searches
too, and profiles (made, renamed and removed from the profile menu). Each profile keeps its own cookies and logins, so
a site signed in to once stays signed in there. A profile is open in one Emission at a time: start another on it,
and its page opens as a tab in the one already there. Downloads go to your
Downloads folder. Pages are WebKit's: Apple's WKWebView on macOS 14 or later, and WebKitGTK 6.0 on Linux
(`gir1.2-webkit-6.0` on Debian and Ubuntu, `webkitgtk-6.0` on Arch). On a Linux host with no display it starts a
virtual one of its own, with `xvfb-run` installed (package `xvfb`).

```bash
emission [URL] [--profile NAME]
```

| | |
|---|---|
| ![Emission](docs/screenshots/emission-browser-dark.png)<br>Emission standalone browser with profiles and Exit Node | ![A Bot's browser](docs/screenshots/bot-browser-window-light.png)<br>A Bot's browser in its own window, with pointer and accent glow |

A Bot has a browser of its own: its tools (`mcp__emission__…`) drive its own Emission profile, on any host of the
mesh. On each host its profile is its own there, made when it's first used and named after the Bot. The host process
starts Emission for it out of sight (no window on screen, no Dock icon; on Linux, a virtual display of its own), and
it goes after half an hour unused. Where a tool does what one of Claude in Chrome's does, it has that tool's name, and
its arguments' names where they mean the same (the tab tools without its _mcp; the mouse and keys as tools of their
own, not one computer tool): tabs_context, tabs_create, tabs_close, navigate, read_page and find (the page's elements,
with refs; find ranks them against a description, words in any order; read_page lists what's on screen and a screen
above and below), get_page_text, screenshot (768 px on its long side, or the width asked for) and zoom (a region of it
at full detail), click, hover, drag, type (into a field by ref or description, focused for it), key, scroll,
form_input (click, type, key, form_input and navigate say what changed on screen, with refs; scroll what came into
view), wait (a time, or until text or an element shows or goes), javascript_tool, read_console_messages,
read_network_requests, resize_window,
save_pdf (the page as a PDF on its host; Save as PDF… in Emission's menu does the same), browser_batch (several of
them in one call), and prompts and answer_prompt for what a page asks (an alert, a confirm, a site's sign-in, files to
upload). Clicks and keys are real input: the pointer is moved to a place and pressed, and
keys go one at a time. A Bot only ever reaches its own profile, never yours or another Bot's.

To sign a Bot in to a site, open its profile from Emission's profile menu (its Emission steps aside) and sign in
there, or choose Copy Sign-ins to a Bot… in your own profile to copy your sign-ins for the sites you pick. Pages say
the browser is Safari (as its engine is); `EMISSION_USER_AGENT` sets another.

## Multiplex

Multiplex is Baude's terminal, a window of tabs, each a terminal (VTE's GTK 4 widget, or GPUI's own). The Kubernetes view's shell button opens one
in a pod (`kubectl exec -it`), docked under the table where the pod's logs go.

```bash
multiplex [--cwd DIR] [--title TITLE] [COMMAND ...]
```

![Multiplex standalone multi-tab terminal](docs/screenshots/multiplex-standalone-dark.png)

A Bot's terminal tools (`mcp__multiplex__…`) reach every terminal on any host of the mesh, yours and its own:
`list_terminals` (a query finds one by its title, folder, command or text), `open_terminal` (a new tab in Multiplex,
its window started if it isn't), `read_terminal`, `send_text`, `send_keys`, `wait_for` and `close_terminal`. While a Bot
is at them, the terminal's edges glow in the accent, as a Bot's browser page does. Each process with terminals (a
Multiplex window, Baude's or Record's Kubernetes view) listens on a socket of its own beside the host process's, and the
host process takes a Bot's requests to the one that has the terminal.

☰ → Terminal (Baude and Record) opens a terminal over the window, as the Kubernetes view opens, on the host picked
in the window's host dropdown: its host process runs it (the `terminal` op, any host of the mesh) and its bytes are
drawn here, so it survives the view closing and comes back when it opens again. Its window button moves its tabs out
to a window of their own; closing that window puts them back.

## Sessions on the network

`baude-headless` is a machine's host process for Claude Code sessions: one for each user, which owns that user's
sessions there and their claude processes, for Baude to start, watch and steer from that machine or another. It needs
no GTK, and runs any model Baude can that its machine has: Claude's with `claude`, Apple's with
`apple-claude` once built, and MLX's, Ollama's and an OpenAI-compatible server's with `pi-claude` (`baude-headless
models` lists them). It listens only on a Unix
socket in a folder of its user's own, with no port on the network. Baude on the same machine uses the socket, and reads
its sessions' transcripts where they are; Baude on another reaches it over ssh, as `ssh HOST
~/.local/bin/baude-headless connect`, which carries the protocol between ssh and the socket and starts the host process
if it isn't running. So ssh decides who may: Baude never asks for a password (`BatchMode`), and uses your keys or agent
as `~/.ssh/config` has them, with the host already in `known_hosts`. Install Baude on each host (Running it, above).

Adding a host also links this machine's host process to that host's, and the link works both ways: that host, and every
host it's linked to, can then start, watch and steer chats here and run this machine's models, as this machine can on
them. The hosts linked like this form one mesh. A host reached only through another (build-box, linked to lab-mac, which
is linked here) is listed under Hosts as "through lab-mac", and everything said to it goes through lab-mac. Each host
tells the mesh its model providers. One that serves an OpenAI-compatible API, such as Ollama, can be run from any member
through a proxy on 127.0.0.1 that the member's own host process runs; Apple's model and pi's run where they are, in a
chat started on that host. From the command line, `baude-headless link DEST`, `unlink DEST` and `mesh` do the same,
and `--member ID` reaches a member of the mesh in place of `--host`. Right-click a host → Deactivate, and it's left out:
it isn't reached from here, nor let reach here, and it's grayed with its chats, till you Activate it (or
`baude-headless deactivate DEST`, `activate DEST`).

![A message from another host's Bot](docs/screenshots/mesh-message-from-bot-dark.png)

Heads start the host process when they need it, so there's nothing to run by hand. With no head attached and no link to
another host it does nothing: no timers, a session's claude stopped once it's been idle half an hour, and the process
itself gone after four hours with nothing running and no link to another host (`--idle-minutes`, `--exit-after-hours`).
On macOS, at the screen, it's an item in the menu bar, with no Dock icon: how many sessions it has and which are
running, and Quit. Quitting it (or `baude-headless quit`, or SIGTERM) stops its claudes, keeping their transcripts,
so their sessions are resumed next time.

`baude-oneshot` starts one session in a host process, attaches, and streams what its claude says to stdout as JSON
lines, as `claude -p --output-format stream-json` does. The session goes on in the host process, so Baude lists it,
under its host and group, and can be opened there.

```bash
baude-oneshot --cwd ~/src/app --model opus --effort high "Run the benchmarks"
baude-oneshot --host lab@lab-mac.local --group Lab "Bisect the flaky login test"
baude-oneshot --resume SESSION "Now fix it"   # its id: the first line's session.id
baude-headless list --host lab@lab-mac.local
baude-headless archive SESSION   # or unarchive, or delete (its transcript to the trash)
```

Its first line is `{"type": "baude", "event": "started", "session": {...}}`, with the session's `id`; then claude's
lines, till its turn's `result`. With `--input`, each line on stdin is a stream-json message for claude, a user message
or a `control_response` answering a permission it asks for, and `--follow` keeps it going till stdin closes; without
`--input`, what it asks is denied, or, with `--ask-timeout`, left to the host process to answer then. It takes
claude's per-session options too: `--system`, `--add-dir`, `--allow`, `--deny`, `--fork-from`. It exits 0, 1 if the
turn ended in an error or claude ended before it did, 2 if the host or the session couldn't be had, and 3 if the host
process went mid-turn.

The sidebar lists one host's sessions: the host picked beside New session, where a new session is made (`local`: this
machine's own chats, Claude Code's and Claude Desktop's, and its host process's), kept across restarts. A host that's
gone or deactivated stays picked, its chats as they were last seen, and says so over them. Right-click the host (or
press and hold it) for Add Host…, and for another machine's, Deactivate or Activate. ⋮ beside its search → Groups
picks which groups are listed: a click lists only that one, and Shift or Ctrl
(⌘) and a click adds or takes away one, as the Git page's branch list does. A group is the label a session was started with.

Baude doesn't look for hosts on the network. This machine's host process it finds by its socket. Another machine's
you give it by where ssh goes: right-click New session's host → Add Host… (or `BAUDE_HOSTS=dest,…`) takes an ssh
alias, a host or `user@host` (`user@name.local` on the local network, a Tailscale name on a tailnet), and it's kept
from then on.

Each host shares one ssh connection among Baude's sessions there (`ControlMaster`), so sshd's `MaxSessions` (10 by
default) is how many can be open at once. A host process started over ssh, by `connect`, has that ssh session's
environment (its `PATH`, and on macOS no keychain, so `claude` there may need signing in another way); one started at
the screen, by Baude there, has the screen's. A home folder shared between machines (NFS) shares their host processes'
state, which isn't supported.

## License

[MIT](LICENSE). The Kubernetes sidebar icons are Freelens' (MIT) and Material Icons (Apache-2.0).
[Pygments](https://pygments.org), which colours code, is in `vendor/` under its own BSD-2-Clause licence (see
[vendor/README.md](vendor/README.md)).
