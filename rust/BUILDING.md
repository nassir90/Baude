# Building Baude in Rust

Run Cargo from `rust/` in a Baude checkout. The build needs Rust 1.99 or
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
cargo check --locked -p frontend-gtk --features gtk
cargo check --locked -p frontend-gpui --features gpui
```

The GTK check requires GTK 4, libadwaita, and pkg-config. The GPUI check on
macOS uses Xcode's Metal shader tools. For a developer build with the macOS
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
| GTK desktop | `frontend-gtk` | gtk-rs and libadwaita |
| GPUI desktop | `frontend-gpui` | Zed's GPUI and gpui-component |

The daemon and desktop client share `baude-wire`, which uses Baude's existing
newline-delimited JSON protocol over sockets, pipes and SSH. The frontends
share `client-core` and `baude-theme`. Enable an adapter's dependencies only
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
choose whether to expose artwork. The raw stylesheet and asset bytes are
available to GTK, and `gtk_stylesheet` prepends the resolved token overrides.
The GPUI adapter installs the palette and fonts in gpui-component. Renderers
can read scenes, skin properties, and both resolutions of 3-slice art from
the same package model.

To check packages against their bundled Python-resolved colors, place
downloaded packages from the [published theme index] in a scratch directory
and run:

```sh
BAUDE_TEST_THEME_DIR=/path/to/packages cargo test --locked -p baude-theme
```

## Schema

Edit `../schema/types`, `../schema/variables` or `../schema/tokens` and rebuild.
`baude-wire` generates structs and constants. `baude-tokens` indexes and embeds
the original token documents so the theme engine can read their aliases,
contexts and extensions from the same source as Python and Kotlin. The theme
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
2. Change `under development` to `under active development` in the GTK stub.
3. Replace `bytes.push(b'\n')` with `bytes.extend_from_slice(b"\n")` in
   `baude-wire::encode_line`.

Restore both edits and use a fresh target directory for each configuration.
To reproduce the Rust 1.99 baseline, use `--config 'profile.dev.debug="full"'`
on both platforms and `--config 'profile.dev.split-debuginfo="unpacked"'`
on macOS. Measure dependency-heavy feature sets separately as the adapters
gain code.

[GPUI Linux build prerequisites]: https://github.com/zed-industries/zed/blob/main/docs/src/development/linux.md

[published theme index]: https://mpts.ie/apps/baude/themes.json

## Record, Emission and Multiplex

Each app is its own binary, drawn by gtk-rs, GPUI or both (`--frontend gtk|gpui` picks one when both are built):

```sh
cargo build -p record --features gtk,gpui
cargo build -p multiplex --features gtk,gpui
cargo build -p emission --features gtk     # Linux: one frontend per build
cargo build -p emission --features gpui
```

On Linux Emission's GPUI frontend shows pages through wry, which is WebKitGTK on GTK 3, and GTK 4 won't start in a
process that has GTK 3 in it, so its two frontends are built one at a time there. On macOS add `runtime-shaders` to
the GPUI builds when Xcode's Metal compiler isn't installed.

## Switching a host to the Rust daemon, and back

A host's host process is what `~/.local/bin/baude-headless` starts: ssh runs `baude-headless connect` there, and
Baude's desktop app starts it when none is running (`baudelib/hosts.py`). `baude_headless.py install` writes that
command for the Python daemon. `baude-daemon install` writes it for the Rust one, and keeps Python's to put back.

From a checkout, so updates follow the checkout (fetched and fast-forwarded, or only followed when Baude's own
updater moves it, then built and restarted onto, as Python's restarts onto what it imports):

```sh
cd rust && cargo build --release -p baude-daemon --features integrations
target/release/baude-daemon install          # follows this checkout
baude-headless quit                          # the running host process goes; the next start is the Rust one
```

The binary has to be in the checkout's own `rust/target` (not a `CARGO_TARGET_DIR` elsewhere) for `install` to see
which checkout it follows; `--follow checkout` says so outright.

From a release, so updates follow the Baude site as the Android app's do (its `baude-daemon.json`, published by
`site/build_shots.py --daemon rust-v0.1.N`: the daemon for this machine with a higher version code, looked at as
the daemon starts and every hour while Settings → Auto restart on update is on, or when a head's Update asks;
checked against the size and sha256 the feed gives, tried with `--version` and a sandboxed `serve`, then put in
place and restarted onto, rolled back if it doesn't stay up). Settings → Rust daemon in Baude does this for you:

```sh
tar xzf baude-daemon-0.1.N-<target>.tar.gz
baude-daemon-0.1.N-<target>/baude-daemon install --follow site --version-code <the feed's> --checkout ~/projects/Baude
baude-headless quit
```

`install --follow site` copies the binary to `~/.local/share/baude/daemon/` and records what it did in
`install.json` there (`--version-code`: the feed's for this binary; without it the feed's is taken at the first look).
`--checkout DIR` names a Baude checkout for what the Rust daemon still runs from one: the
subcommands only Python's `baude-headless` has (`list`, `models`, `link`, `mesh`, `tools`, `mcp-relay` and the
rest go on to its `baude_headless.py`), and the Python parts of tasks and agent runs. Without one, those say they
need a checkout.

Switching back:

```sh
baude-daemon uninstall        # Python's baude-headless put back (or written again by baude_headless.py install)
baude-headless quit
```

Neither command stops a running host process: its sessions are kept either way, as a quit always keeps them, and
the next head or ssh connection starts whichever is installed. Both daemons keep the same state folder
(`~/.local/share/baude/server`), socket and lock, so the chats, Bots, tasks and settings carry over both ways.

Auto-update is off unless it's asked for, as Python's is: `--auto-update`, or Settings → Auto restart on update in
this machine's Baude. `BAUDE_UPDATE=0` turns it off. A head's Update (☰ → Mesh) asks for one look now.
