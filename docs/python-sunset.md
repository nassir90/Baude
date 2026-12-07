# Python Sunset Inventory

Everything in the parts of the repository that will survive deleting the Python codebase (`rust/` on `origin/rust-next`, `android/`, `site/`, `schema/`, `.github/workflows/`, `pi-claude/`, `apple-claude/`, `tools/`) that still runs, reads, imports, or references a Python file or Python itself at build time or runtime.

> **Scope note:** Audited against `origin/main` (`e18e556c`) for surviving directories outside `rust/`, and `origin/rust-next` (`7e3c5677`) for `rust/` and `.github/workflows/`. `apple-claude/` and `tools/macos-sign.sh` have no Python dependencies. Items marked *(addressed in this PR)* are fixed in the companion commits of this branch (`fix/python-sunset-prep`).

## Summary

| Group | Count | Notes |
| --- | ---: | --- |
| **Blocks deletion** | 14 | 2 resolved in this PR (Android `emissioncontrol.py` JS, `site/build_shots.py`, now deleted); 12 remain before Python can be deleted |
| **Build-only** | 10 | CI, dev/screenshot/parity harnesses, schema/doc generators, and unit-test helpers |
| **Harmless** | 6 | Docs, user-facing copy, schema metadata, third-party Python package/LSP support |

---

## 1. Blocks deletion

Deleting root `*.py`, `baudelib/`, Python `tests/`, and `vendor/pygments/` breaks runtime behaviour or compilation at each of these sites.

| # | Location | What it needs | How to remove the need / Rust replacement status |
| --- | --- | --- | --- |
| 1 | `rust/client-core/src/record_launch.rs:127-128` *(rust-next)* | Spawns `python3 <checkout>/record.py` (or `~/.local/bin/record`, which execs `record.py`) when opening Record from Baude. | Finish Rust Record (partial in PR #970 / `fix/BaudeInternal-599`), package it, and launch the Rust `record` binary instead. |
| 2 | `rust/daemon-core/src/emission.rs:391-393` *(rust-next)* | Spawns `python3 <checkout>/emission.py` to open/drive Emission for browser tools and `browser_open`. | Finish Rust Emission (partial in PR #970 / `fix/BaudeInternal-599`), package it, and launch the Rust `emission` binary instead. |
| 3 | `rust/daemon-core/src/multiplex.rs:228-231` *(rust-next)* | Spawns `python3 <checkout>/multiplex.py --empty` when the `multiplex` op starts Multiplex. | Finish Rust Multiplex (partial in PR #970 / `fix/BaudeInternal-599`), package it, and launch the Rust `multiplex` binary instead. |
| 4 | `rust/daemon-core/src/install.rs:36-50,86,143-150,242,291,365-401` *(rust-next)* | Wrapper `~/.local/bin/baude-headless` delegates 13 `PYTHON_ONLY` subcommands (`list`, `models`, `stop`, `archive`, `unarchive`, `delete`, `link`, `unlink`, `deactivate`, `activate`, `mesh`, `tools`, `mcp-relay`) to `python3 <checkout>/baude_headless.py`; `is_checkout()` and `--follow site` check for `baude_headless.py`; install/uninstall backs up and restores `baude-headless.python` / runs `baude_headless.py install`. | `tools` is already implemented in `rust/daemon-core/src/tools/mod.rs:64` (just drop it from `PYTHON_ONLY`). Port `mcp-relay` and the 11 CLI subcommands into `baude-daemon`, switch checkout detection to `schema/` + `rust/Cargo.toml` (or drop checkout requirement), and remove the Python fallback/restore path. |
| 5 | `rust/daemon-core/src/agentproxy.rs:225-235` *(rust-next)* | Configures remote agent MCP relay servers as `python3 <checkout>/baude_headless.py mcp-relay --socket ...`. | Port `mcp-relay` into `baude-daemon` and invoke `std::env::current_exe()` (the same way `agenttools.rs:138` already spawns `chat-tools`/`mesh-tools`/`emission-tools`/`multiplex-tools`). |
| 6 | `rust/client-core/src/app_list.rs:86-94,290-335` *(rust-next)* | `install_bins()` writes `~/.local/bin/{baude,record,emission,multiplex,baude-headless,baude-oneshot,baude-mcp}` shell wrappers that `exec python3 "$root/{module}.py"`. | Point app-list/bin installation at the installed Rust binaries. Note: `baude-oneshot` and `baude-mcp` have no Rust CLI binaries yet (decide whether to port or retire them). |
| 7 | `rust/client-core/src/prefs.rs:257` *(rust-next)* | `is_checkout` checks `dir.join("schema").is_dir() && dir.join("baude.py").exists()`. | Check for `schema/` and `rust/Cargo.toml` (or `.git`) instead of `baude.py`. |
| 8 | `rust/daemon-core/src/tasks.rs:84,860,1484,2356-2391` *(rust-next)* | Runs Bot tasks with `runtime: "python"` (the default) via `python3 -u <script>` and sets `PYTHONPATH=<checkout>/baudelib/script` so scripts can `import baudetask` (`baudelib/script/baudetask.py` + `baudetask_sdk/`). | Move `baudelib/script/` (`baudetask` SDK) out of `baudelib/` into a surviving standalone directory (e.g. `sdk/python/` or embedded/extracted by `baude-daemon`) and ensure it has zero imports from `baudelib`. Note: running user Python task scripts still requires system `python3` on the host. |
| 9 | `rust/daemon-core/src/terminal.rs:342-355` *(rust-next)* | Wraps PTY commands with `python3 -I -S <checkout>/baudelib/clearrelay.py -- <argv...>` when `clearrelay.py` exists (falls back to running `argv` directly without clean-clear handling). | Port `baudelib/clearrelay.py`'s clear-screen handling into Rust (in `daemon-core/src/terminal.rs` or a `baude-daemon` subcommand). |
| 10 | `rust/daemon-core/src/fixes.rs:724-730` *(rust-next)* | Spawns `python3 <checkout>/fixes.py fix <key> [--reply=...]` to execute the background feedback auto-fix worker. | Port `fixes.py`'s `fix` runner into `rust/daemon-core/src/fixes.rs` (issue listing, filing, and state handling are already ported there). |
| 11 | `pi-claude/pi-claude:1,49-50,372` *(main)* | Python 3 executable used by `daemon-core/src/models.rs` and `agent.rs` for MLX, Ollama, and OpenAI-compatible agent chats; adds repo root to `sys.path` and imports `baudelib.{mlxserver, paths, providers, telemetry}`. | No Rust replacement yet. Port `pi-claude` to Rust (or Node/TypeScript alongside `pi-claude/{ask,revert,session}.ts`) reusing `baude-providers` / `daemon-core` logic, or decouple it from `baudelib`. |
| 12 | `rust/baude-wire/tests/roundtrip.rs:7-8` *(rust-next)* | Compile-time `include_str!("../../../tests/parity/fixtures/sessions.json")` and `tools.jsonl` — breaks `cargo test -p baude-wire` if `tests/` is deleted. | Move those two fixture files into `rust/baude-wire/tests/fixtures/` (or `schema/`). |
| 13 | `android/app/build.gradle.kts:26,104-142` *(main — **addressed in this PR**)* | Extracted `PAGE_JS`, `REPL_RUN`, `FRAME_RUN`, `FRAME_PAGE` via regex from `../emissioncontrol.py` and tracked `emission.py`/`emissioncontrol.py` in `APP_PATHS`. | Moved into `schema/emission/*.js` in this PR; both `emissioncontrol.py` and Gradle now read the `.js` files directly. |
| 14 | `site/package.json:7`, `site/build_shots.py:1,263` *(main — **addressed in this PR**)* | `npm run build:shots` ran `python3 build_shots.py`, which used Pillow and imported `from baudelib import themes as host_themes` (`read_manifest`) to validate `.baudetheme` packages for `themes.json`. | Ported to TypeScript/Node (`site/build_shots.ts` with `sharp` and `fflate`) in this PR. |

---

## 2. Build-only

CI, dev, screenshot, fuzzing, and test tools that depend on Python files or `python3`, but do not affect end-user runtime.

| # | Location | What it needs | How to remove the need / Rust replacement status |
| --- | --- | --- | --- |
| 1 | `.github/workflows/rust-release.yml:93,222`, `rust/packaging/release_notes.py:1,16`, `rust/parity/coverage.py:1` *(rust-next)* | Release workflow installs `python3` and runs `release_notes.py` → `coverage.py`. Both are stdlib-only (no `baudelib` or root `*.py` imports). | Won't break when Baude's Python codebase is deleted; port to Rust/Node/shell only if removing `python3` from CI entirely. |
| 2 | `rust/daemon-core/tools/generate.py:1-18` *(rust-next)* | Imports `from baudelib import chattools, emissiontools, meshtools, multiplextools, toolnames` to regenerate `rust/daemon-core/tools/{chat,emission,mesh,multiplex}.json`. | Once Python is deleted, treat `rust/daemon-core/tools/*.json` as the source of truth and remove `generate.py`. |
| 3 | `android/app/src/test/java/dev/baude/android/screenshots/Parity.kt:76,316,330,1211`, `Screens.kt:2156,2192` *(main)* | Robolectric parity/screenshot tests read `../../tests/parity/{scenes.json,popups.json,fixtures/}` and spawn `python3 -I tests/parity/host.py` for `fixes`, `kube`, and `databases` fixture answers. | Move the needed JSON fixtures into `android/app/src/test/resources/` and replace `tests/parity/host.py` calls with static JSON fixtures or `baude-daemon`. |
| 4 | `rust/frontend-gtk/scenes/scenes.sh:37,45,53,57,58,76,97,105,108,114,121`, `python_shot.py:31,42,52`, `seed.py:15`, `keys.py`, `nudge.py`, `pair.py`, `rust/frontend-gtk/src/app.rs:1538` *(rust-next)* | Scene comparison harness runs `baude_headless.py`, `tests/fake_claude.py`, `baude.py` (`python_shot.py` imports `baudelib.{themes,wording}`), `seed.py` (imports `baudelib.wire`), and `PIL.ImageGrab` (`app.rs:1538` under `BAUDE_GRAB_SCREEN`). | Retire Python-vs-Rust comparison (`python_shot.py`, `pair.py`) after sunset; point `scenes.sh`/`seed.py` at `baude-daemon` (using plain JSON over Unix socket instead of `baudelib.wire`) and replace `fake_claude.py` / `ImageGrab` if keeping scene renders. |
| 5 | `rust/web/fuzz/src/rig.rs:211,233-235,266`, `rust/web/fuzz/desktop_shots.py:103` *(rust-next)* | Web fuzz rig spawns `python3 baude_headless.py` with `tests/fake_claude.py`; `desktop_shots.py` imports `baudelib.wire` and `tests/screenshots.py`. | Point `rig.rs` at `baude-daemon` and a non-`tests/` fake Claude; retire `desktop_shots.py` (or drive Rust Baude). |
| 6 | `rust/contract/*` *(branch `fix/BaudeInternal-586` / PR #961)* | Contract runner replays recorded traffic against `baude_headless.py` by default and uses `tests/fake_{claude,kubectl,docker,gh}.py`. | After Python deletion, retire `record.py` against Python (or keep recorded JSON cases as regression fixtures against `baude-daemon` and move the fake CLIs out of `tests/`). |
| 7 | `site/docs/tasks.md:3` *(main)* | Generated by `python3 -m baudelib.tasksdk` from `schema/types` and `baudelib/{emission,multiplex}tools.py`. | Generate from `schema/types` + `rust/daemon-core/tools/*.json` (or edit `site/docs/tasks.md` directly). |
| 8 | `rust/tools/file_lines.py:1` *(rust-next)*, `android/tools/screens_viewer.py:1`, `android/tools/themes/{geo.py,sample.py}` *(main)* | Standalone stdlib-only Python developer utilities (no imports from `baudelib` or root `*.py`). | Won't break when Baude's Python codebase is deleted; only requires system `python3` if invoked. |
| 9 | `rust/daemon-core/src/release.rs:485` *(rust-next)* | Unit test embeds `python3 -c 'import socket...'` in a fake daemon shell script to listen on a Unix socket. | Replace with a tiny Rust test helper or `nc` if eliminating `python3` from `cargo test`. |
| 10 | `rust/theme/tests/packages.rs:36` *(rust-next)* | Test `published_packages_match_their_python_resolved_colors` reads `colours.json` inside `.baudetheme` archives (does not invoke Python). | Rename test/comment once Python is gone; no code dependency. |

---

## 3. Harmless

Documentation, user-facing strings, schema metadata, or Python language support for users' own projects that do not execute or import Baude's Python codebase.

| # | Location | What it references | Follow-up |
| --- | --- | --- | --- |
| 1 | `schema/copy/hosts.json:26`, `site/page.html:94`, `android/README.md:5`, `android/README-themes.md:12,29,37,48,253`, `rust/BUILDING.md:134-180` | User-facing copy (`run python3 baude_headless.py install`), site blurb ("plain Python whose only dependency is PyGObject"), and README docs referencing Python commands. | Update copy and docs when switching default install/distribution to the Rust suite. |
| 2 | `schema/ui/*.json`, `schema/types/McpRelay.request.json:4`, `schema/copy/*.json` descriptions | `"code"` arrays and description fields name Python symbols (`baude.py:BaudeApp...`, `baudelib.usagealerts`, etc.) for UI-index/documentation mapping. | Gradually update `"code"` entries to Rust symbols; harmless at runtime. |
| 3 | `rust/daemon-core/src/telemetry.rs:203-216`, `rust/daemon-core/src/deps.rs:165-170,433-445`, `schema/deps/line_profiler.json:8-15` *(rust-next / main)* | Telemetry default profiling list names `baudelib.*` modules; `deps.rs` probes user-installed third-party Python packages (`way["python"]`, e.g. `line_profiler`) via `python3 -c`. | Remove `baudelib.*` profiling defaults / `line_profiler` dep once Rust daemon profiling replaces Python's. |
| 4 | `rust/client-core/src/side_panel/signal/lsp.rs:39-40,187,877-883`, `names.rs:237`, `android/.../{Highlight,Calls,MetaCards,Tasks}.kt` | Syntax highlighting, pyright LSP, Meta `run_python` tool card display, and Bot task `runtime: "python"` UI for users' own Python code/scripts. | Keep — this is user-facing Python language support, not a dependency on Baude's Python codebase. |
| 5 | `rust/baude-wire/src/py.rs`, `rust/daemon-core/src/{atomic,difflib}.rs`, etc. *(rust-next)* | Pure Rust code mimicking Python formatting/behaviour (no dependency on Python files). | Already being removed in BaudeInternal#614 (PR #997). |
| 6 | `tools/notifier/main.swift:3` *(main)* | Comment notes it was built by `baudelib/notifier.py` and signed by `tools/macos-sign.sh` (`macos-sign.sh` itself is pure POSIX shell). | If Rust desktop builds the macOS notifier app bundle, port the `swiftc` invocation from `baudelib/notifier.py` into Rust; otherwise harmless. |
