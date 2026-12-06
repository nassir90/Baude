# Building Baude in Rust

Run Cargo from `rust/` in a Baude checkout. The build needs Rust 1.99 or
newer, a native C toolchain, and the checkout's `schema/` directory.

```sh
cargo build --locked --workspace
cargo test --locked --workspace
cargo fmt --all --check
```

The workspace builds the protocol library and scaffold binaries. To compile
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
| Shared protocol | `baude-wire` | Serde and serde_json |
| Host executable | `baude-daemon` | Daemon core and feature-gated adapters |
| Daemon protocol and process lifecycle | `daemon-core` | Tokio, portable-pty, Jiff |
| Agent providers | `baude-providers` | Tokio, backon |
| Kubernetes | `baude-kube` | kube-rs, k8s-openapi |
| Git repositories and worktrees | `baude-git` | Gitoxide |
| Telemetry | `baude-telemetry` | tracing, OpenTelemetry, rusqlite, Jiff |
| MCP | `baude-mcp` | rmcp |
| Desktop protocol and view state | `client-core` | Tokio, backon |
| Shared theming | `baude-theme` | Shared design tokens |
| GTK desktop | `frontend-gtk` | gtk-rs and libadwaita |
| GPUI desktop | `frontend-gpui` | Zed's GPUI and gpui-component |

The daemon and desktop client share `baude-wire`, which uses Baude's existing
newline-delimited JSON protocol over sockets, pipes and SSH. The frontends
share `client-core` and `baude-theme`. Enable an adapter's dependencies only
on the crate that uses it so switching between desktop and daemon work keeps
the native dependency builds separate.

## Schema

Edit `../schema/types`, `../schema/variables` or `../schema/tokens` and rebuild.
Cargo regenerates the Rust structs, constants and token document index into
`OUT_DIR`. The build embeds the original token documents so the theme engine
can read their aliases, contexts and extensions from the same source as
Python and Kotlin.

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
