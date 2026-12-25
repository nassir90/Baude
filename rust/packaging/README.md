# Releases of the Rust suite

`.github/workflows/rust-release.yml` builds every binary of the suite on each push to `main` and on each PR into
it, and each push to `main` publishes a GitHub pre-release, `rust-v0.1.N` (one more than the highest so far; never
marked latest).

| App | Crate | macOS arm64, x86_64 | Linux x86_64, arm64 | Windows x86_64 |
|---|---|---|---|---|
| Daemon | `baude-daemon --features integrations` | tarball | tarball | zip |
| Baude (GPUI) | `frontend-gpui --features gpui` | `Baude GPUI.app` | tarball | zip |

The Linux packages are built in an `ubuntu:22.04` container, so they start wherever glibc is 2.35 or later (a program
needs the glibc it was built with, or a newer one). `package.sh` fails if anything in one needs a newer glibc,
so a package made by hand is made in that container too.

A new app (Record, Emission, Multiplex) joins by adding its rows to the workflow's matrix and a case to
`package.sh`.

- `package.sh` packages one built binary into `rust/dist/`. The `.app` bundles are made by
  [cargo-packager](https://github.com/crabnebula-dev/cargo-packager) from each frontend's
  `[package.metadata.packager]`.
- `release_notes.py` writes the notes: the PRs merged since the previous release, the builds that made it and the
  ones that didn't, and `rust/parity/coverage.py --summary`. The final parity version is the first whose coverage has
  every live row ticked; its title ends in "parity".

A build that fails doesn't stop the others or the release: the notes list it as not built, with a link to the run.
A known gap goes in the matrix row as `gap: <reason>`; its failure then leaves the run green and the notes give the
reason.

## Windows and the daemon

Windows runs a native Rust daemon (`baude-daemon.exe`), listening on a per-user named pipe
(`\\.\pipe\baude-<user>-host`, with state under `%LOCALAPPDATA%\Baude`). The desktop app (`frontend-gpui`) connects to it
over that named pipe through `client-core`.

A Windows program holds no function names, as macOS's and Linux's do, so the daemon's zip has them beside it:
`baude_daemon.pdb`, its public names alone (`/PDBSTRIPPED`; about 4 MB zipped, the full one 30). The daemon's profile
of itself is by them.

## Not done

No package is signed or notarised.
