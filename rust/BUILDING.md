# Building Baude in Rust

Run Cargo from `rust/` in a Baude checkout. The build needs Rust 1.100 or
newer, a native C toolchain, and the checkout's `schema/` directory.

```sh
cargo build --locked --workspace
cargo test --locked --workspace
cargo fmt --all --check
```

The workspace builds the protocol, desktop client and theme libraries, and scaffold binaries. To compile
individual sets of optional integration dependencies, use these checks.

```sh
cargo check --locked -p baude-daemon --features integrations
cargo check --locked -p frontend-gpui --features gpui
```

The GPUI check on macOS uses Xcode's Metal shader tools. For a developer build with the macOS
Command Line Tools, select `--features runtime-shaders` on `frontend-gpui` to
compile shaders at runtime. See the [GPUI Linux build prerequisites] for
native dependencies on Linux.

## Workspace boundaries

| Area | Crate | Dependencies |
| --- | --- | --- |
| Shared protocol | `baude-wire` | Serde, serde_json and generated schema types |
| Design tokens | `baude-tokens` | Embedded token documents |
| Host executable | `baude-daemon` | Daemon core and feature-gated adapters |
| Daemon protocol and process lifecycle | `daemon-core` | Tokio, portable-pty, Jiff |
| Agent providers | `baude-providers` | Tokio, backon |
| Kubernetes | `baude-kube` | kube-rs, k8s-openapi |
| Git repositories and worktrees | `baude-git` | Gitoxide |
| Telemetry | `baude-telemetry` | tracing, OpenTelemetry, rusqlite, Jiff |
| MCP | `baude-mcp` | rmcp |
| Desktop protocol and view state | `client-core` | Tokio, tokio-util, backon, system OpenSSH |
| Shared theming | `baude-theme` | baude-tokens, zip, ttf-parser |
| GPUI desktop | `frontend-gpui` | Zed's GPUI and gpui-component |

The daemon and desktop client share `baude-wire`, which uses Baude's existing
newline-delimited JSON protocol over sockets, pipes and SSH. The frontends
(the desktop and its companion apps) share `client-core` and `baude-theme`. Enable an adapter's dependencies only
on the crate that uses it so switching between desktop and daemon work keeps
the native dependency builds separate.

## Desktop integration

Use `client_core::connection::DesktopSubscription` for one configured
endpoint. Its connected event provides the request client. Apply its update
events to the matching `HostState` in order. Call `AppState::disconnected`
on disconnect to keep the listings while clearing live attachments. A fresh
connection supplies a new client and refreshes the session and Inbox
snapshots. Use `ViewState` for per-window navigation and transcript anchors.

Use `baude_theme::Theme::load` for a package or `load_directory` for a host
theme with loose CSS or token overrides. Pass the caller's wire version to
choose whether to expose artwork. A package's theme.css is GTK CSS (its
`@define-color`, `shade()` and `mix()`); `gtk_stylesheet` prepends the resolved token overrides and
`stylesheet::Stylesheet` reads it for GPUI.
The GPUI adapter installs the palette and fonts in gpui-component. Renderers
can read scenes, skin properties, and both resolutions of 3-slice art from
the same package model.

To check packages against their bundled resolved colors, place
downloaded packages from the [published theme index] in a scratch directory
and run:

```sh
BAUDE_TEST_THEME_DIR=/path/to/packages cargo test --locked -p baude-theme
```

## Starting an app from a test

A test's app gets no icon on a Mac's Dock, no menu bar, and never comes in front of the one somebody's using. `--snapshot`
and `BAUDE_SNAPSHOT_RENDER=1` say it's a test's; a script that starts one with neither sets `BAUDE_NO_DOCK=1`. Every
app is made by `frontend_gpui::app_window::application`, which goes by them. To see that a script keeps to it:

```sh
python3 rust/scenes/dock_icons.py COMMAND…
```

## Schema

Edit `../schema/types`, `../schema/variables` or `../schema/tokens` and rebuild.
`baude-wire` generates structs and constants. `baude-tokens` indexes and embeds
the original token documents so the theme engine can read their aliases,
contexts and extensions from the same source as Kotlin. The theme
crate depends on the token crate. The frontends also use generated protocol
types through `client-core`.

Each generated message implements `baude_wire::Message`, which supplies its
operation and direction. Decode a message once its direction and operation are
known. The same operation can belong to both a request and its reply.
A generated optional nullable field uses `Option<Option<T>>` because absence
and JSON `null` are distinct values on the wire. Additional fields on open
objects, such as traces, are retained. The generated types check JSON shapes
and operation tags. Operation dispatch, semantic checks such as regex and
range constraints, and parity for wire refusals belong to the daemon contract.

## Development builds

The dev profile emits line tables for backtraces. The benchmark favored
keeping them in the linked outputs over unpacked split debuginfo. macOS uses
Apple's linker. On ARM64 Linux, use the mold alias with mold installed to
shorten clean and wire-edit builds.

```sh
cargo build-mold
```

With sccache installed, this alias reuses dependency artifacts across fresh
target directories alongside Cargo's local incremental workspace cache.

```sh
cargo build-cached
```

## Measuring builds

Run `cargo build --locked --workspace` against a fresh `CARGO_TARGET_DIR` with
the registry cache already populated. Time three builds in that directory.

1. Build the unchanged workspace.
2. Replace `bytes.push(b'\n')` with `bytes.extend_from_slice(b"\n")` in
   `baude-wire::encode_line`.

Restore the edit and use a fresh target directory for each configuration.
To reproduce the Rust 1.99 baseline, use `--config 'profile.dev.debug="full"'`
on both platforms and `--config 'profile.dev.split-debuginfo="unpacked"'`
on macOS. Measure dependency-heavy feature sets separately as the adapters
gain code.

[GPUI Linux build prerequisites]: https://github.com/zed-industries/zed/blob/main/docs/src/development/linux.md

[published theme index]: https://mpts.ie/apps/baude/themes.json

## Record, Emission and Multiplex

Each app is its own binary, drawn by GPUI:

```sh
cargo build -p record --features gpui     # record-gpui
cargo build -p multiplex --features gpui  # multiplex-gpui
cargo build -p emission --features gpui   # emission-gpui
```

On Linux Emission shows pages through wry, which is WebKitGTK on GTK 3 (its system packages needed to build it). On
macOS add `runtime-shaders` to the builds when Xcode's Metal compiler isn't installed.

## Installing the daemon on a host

A host's host process is what `~/.local/bin/baude-headless` starts: ssh runs `baude-headless connect` there, and
Baude's desktop starts it when none is running. `baude-daemon install` writes that command.

From a checkout, so updates follow the checkout (fetched and fast-forwarded, or only followed when it's moved, then
built and restarted onto):

```sh
cd rust && cargo build --release -p baude-daemon --features integrations
target/release/baude-daemon install          # follows this checkout
```

The binary has to be in the checkout's own `rust/target` (not a `CARGO_TARGET_DIR` elsewhere) for `install` to see
which checkout it follows; `--follow checkout` says so outright.

From a release, so updates follow the Baude site as the Android app's do (its `baude-daemon.json`, published by
`site/build_shots.ts --daemon <release tag> --built DIR`: the daemon for this machine with a higher version code,
looked at as the daemon starts and every 5 minutes while auto-update is on, or when a head's Update asks; checked against
the size and sha256 the feed gives, tried with `--version` and a sandboxed `serve`, then put in place and restarted
onto, rolled back if it doesn't stay up):

```sh
tar xzf baude-daemon-<version>-<target>.tar.gz
baude-daemon-<version>-<target>/baude-daemon install --follow site --version-code <the feed's>
```

`install --follow site` copies the binary to `~/.local/share/baude/daemon/`, links `pi-claude` (local models' chats)
to it, and records what it did in `install.json` there (`--version-code`: the feed's for this binary; without it the
feed's is taken at the first look). `--checkout DIR` names a Baude checkout for what's still read from one: Bot
tasks' Python SDK (`sdk/python`) and pi's models list (`pi-claude/models.json`).

A running host process isn't stopped by installing: its sessions are kept, and the next head or ssh connection starts
the one installed. The state folder (`~/.local/share/baude/server`), socket and lock stay where they were, so chats,
Bots, tasks and settings carry over.

`baude-daemon uninstall` takes the command and `install.json` away (a `baude-headless` of yours that `install --force`
wrote over is put back). The released binary and the state folder are left.

Auto-update is off unless it's asked for: `--auto-update`, or Settings → Auto restart on update in this machine's
Baude. `BAUDE_UPDATE=0` turns it off. A head's Update (☰ → Mesh) asks for one look now.

## Voice

See [voice setup and tests](voice/README.md) for Codex and the optional local models.

## Bundled themes

Cargo builds Claude (7b4d5f3), IceWM (8fe0642) and XP (94d1c87) from
the editable package trees in `themes/`. These are the December 17
standalone builders’ outputs before compression. The manifest versions
use the source commit times in UTC. Edit those files directly and bump
the version when publishing a change. Keep the font notices with them.
The package builder sorts entries and fixes ZIP timestamps. No Python,
Pillow, GTK, external checkout or download is required for these assets.

In rust/, run `cargo run -p baude-bundled-themes --example colours` after
editing tokens, then `cargo test -p baude-bundled-themes`. The resulting
`*.baudetheme` files under `target/debug/build/baude-bundled-themes*/`
can also be opened individually. Desktop apps and the daemon embed them.
They materialize on demand under the themes directory in a hidden
`.bundled` cache by content hash. Installed packages and loose CSS or
token themes with the same name take precedence. Removing an override
reveals the bundled version. No theme is selected automatically.

Android gets these packages from a connected host via `themes` and
`theme_file`. The site index remains an independent update channel.
