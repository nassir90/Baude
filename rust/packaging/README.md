# Releases of the Rust suite

`.github/workflows/rust-release.yml` builds every binary of the suite on each push to `rust-next` and on each PR into
it, and each push to `rust-next` publishes a GitHub pre-release, `rust-v0.1.N` (one more than the highest so far; never
marked latest).

| App | Crate | macOS arm64, x86_64 | Linux x86_64, arm64 | Windows x86_64 |
|---|---|---|---|---|
| Daemon | `baude-daemon --features integrations` | tarball | tarball | zip |
| Baude (gtk-rs) | `frontend-gtk --features gtk` | `Baude GTK.app`, GTK inside | tarball (needs GTK 4.16, libadwaita 1.6) | zip, GTK inside |
| Baude (GPUI) | `frontend-gpui --features gpui` | `Baude GPUI.app` | tarball | zip |

A new app (Record, Emission, Multiplex) joins by adding its rows to the workflow's matrix and a case to
`package.sh`.

- `package.sh` packages one built binary into `rust/dist/`. The `.app` bundles are made by
  [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) from each frontend's
  `[package.metadata.packager]`.
- `macos-gtk-runtime.sh` copies Homebrew's GTK into the `.app` with
  [dylibbundler](https://github.com/auriamg/macdylibbundler), plus GSettings schemas and icon themes, and fails if
  anything still loads from Homebrew.
- `windows-gtk-runtime.sh` copies the GTK runtime of [gvsbuild](https://github.com/wingtk/gvsbuild)'s latest release
  beside the exe.
- `release_notes.py` writes the notes: the PRs merged since the previous release, the builds that made it and the
  ones that didn't, and `rust/parity/coverage.py --summary`. The final parity version is the first whose coverage has
  every live row ticked; its title ends in "parity".

A build that fails doesn't stop the others or the release: the notes list it as not built, with a link to the run.
A known gap goes in the matrix row as `gap: <reason>`; its failure then leaves the run green and the notes give the
reason.

## Windows and the daemon

Windows runs a native Rust daemon (`baude-daemon.exe`), listening on a per-user named pipe
(`\\.\pipe\baude-<user>-host`, with state under `%LOCALAPPDATA%\Baude`). Both Windows desktop apps (`frontend-gtk` and
`frontend-gpui`) connect to it over that named pipe through `client-core`.

## Not done

No package is signed or notarised.
