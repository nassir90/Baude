# Hot patching the GTK frontend

Dioxus's [subsecond](https://crates.io/crates/subsecond) patches an edit into the running app: no restart, the window
keeps its state and draws again.

```sh
cargo install dioxus-cli --locked          # dx, once (0.7.11 tried)
cd rust
dx serve --hot-patch --package frontend-gtk --features hotpatch
```

Save a change to the drawing code (anything `Shell::refresh` reaches: the header, sidebar, transcript, status line) and
the app patches itself, then redraws everything from scratch. It prints `baude: patched, drawn in …`.

## How it's wired

- The `hotpatch` feature adds `subsecond` and `dioxus-devtools`. Without it the build is the same as before.
- `Shell::refresh` goes through `subsecond::call`, so the patched version is the one that runs.
- `Shell::watch_patches` connects to dx (`dioxus_devtools::connect_subsecond`). After each patch it forgets what each
  part was last drawn from and redraws them all.
- No `thread_local!` in this crate. A crate with thread-locals can't be patched: `rust-lld` refuses their TLS
  relocations in a shared object (`R_X86_64_TPOFF32 … cannot be used with -shared`). Use an atomic or keep the state
  on `Shell`.

## Measured (Linux, Xvfb, debug build)

| Step | Time |
| --- | --- |
| First `dx serve` build (fresh target dir) | 46 s |
| Later `dx serve` start (warm) | 38 s |
| Leaf edit (a status-line string in `app.rs`), save → patch built and loaded | 660 ms (dx: `Hot-patching: frontend-gtk/src/app.rs took 660ms`) |
| Patch loaded → window redrawn | 36 ms |
| Save → redrawn, as a script timed it | 1.06 s |

Only code reached through `refresh` is patched. A change to a struct's layout, to `Shell::new`, or to client-core
needs a restart (dx's `r`).
