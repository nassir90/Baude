# Baude

Baude is a desktop app for [Claude Code](https://claude.com/claude-code) and other agents. It runs the `claude` CLI and shows the chat, its tool
calls and every session on the machine, and on your other machines. It's written in [Blood](https://blood-lang.org), one codebase for the Mac, Linux, the
web, Android and the host, the process each machine runs that keeps the chats. Three more apps come with it: Record (notebooks), Emission (a browser)
and Multiplex (a terminal).

| | |
|---|---|
| ![A chat, dark](docs/screenshots/chat-dark.png)<br>A chat, with Git beside it | ![A chat, light](docs/screenshots/chat-light.png)<br>The same, light |
| ![The Inbox, dark](docs/screenshots/inbox-dark.png)<br>The Inbox: what Bots and chats ask you | ![The Inbox, light](docs/screenshots/inbox-light.png)<br>The same, light |
| ![Record, dark](docs/screenshots/record-dark.png)<br>Record | ![Record, light](docs/screenshots/record-light.png)<br>The same, light |

## Install

On an Apple silicon Mac with macOS 14 or later or x86-64 Linux, run this as your own user.

```sh
curl -fsSL https://raw.githubusercontent.com/nassir90/Baude/main/install.sh | sh
```

This installs the host, Baude, Record and Multiplex. A Mac also gets Emission. On Linux the host includes the Emission agent for Bots. It uses Python 3.10 or later and an installed Chromium or Google Chrome, with its own profile per Bot. Set `BAUDE_CHROMIUM` to the browser’s absolute executable path if it is outside PATH. An existing Emission window app stays in place. On Linux without a display or a Mac over SSH without a display, the default is the host alone. To choose exactly which parts to install, use `--parts`. For example, this installs Baude and Record without a local host. The `baude` command still works, and you can add the host later with `baude install host`.

```sh
curl -fsSL https://raw.githubusercontent.com/nassir90/Baude/main/install.sh | sh -s -- --parts baude,record
```

The installer needs curl, tar, Perl with JSON::PP, and shasum or sha256sum. It checks the host download against the HTTPS feed. The host checks signed entries and downloads before installing. You can run the command again. If it cannot inspect an installation folder, it names that folder and stops. Unrecognized commands and bundles are kept beside the new ones with a `.before-baude` suffix.

Open Baude Blood from Applications on macOS or the application menu on Linux. For the command line, open a new terminal or use `~/.local/bin/baude` in this one. If needed, the installer adds `~/.local/bin` to your shell startup file.

```sh
baude list
baude update
baude install record
baude remove record
```

## Where things are

| Folder | What it is |
|---|---|
| `schema/` | What hosts and apps say to each other, every word, icon and colour, and what each page does. `wire/`, `words/` and parts of `look/` and `daemon/` are generated from it: `tools/generate.py`, `tools/generate_daemon.py`. |
| `client/` | Hosts, chats, history and Markdown. No drawing. |
| `look/` `kit/` `scene/` `term/` `termview/` | Colours and icons, widgets and text, a theme's scene, the terminal. |
| `views/` | Every page and control, the same in each app. |
| `desktop/` `web/` `android/` | The window, page or phone app it's drawn in. |
| `daemon/` | The host. |
| `apps/` | Record, Emission, Multiplex. |
| `themes/` `sdk/` `apple-claude/` `site/` | The themes that come with it, the SDK of Bots' tasks, Apple's on-device model as an agent, the download page. |

[ARCHITECTURE.md](ARCHITECTURE.md) says how it fits together.

## Build

First the compiler, once: Blood 0.0.26 from [its release](https://github.com/anomalyco/blood/releases/tag/v0.0.26), checked against the sha256 in the
script, and its library's source (about 1 GB with it unpacked), all into `.toolchain`.

```bash
sh tools/get-blood.sh
```

`./sandboxed-blood` runs it with no network, and with writes only in this folder (`sandbox-exec` on a Mac, `bwrap` on Linux with user namespaces enabled). One build at a time.

| | | Needs |
|---|---|---|
| The host | `./sandboxed-blood build daemon --release -o out/baude-daemon` | a C compiler |
| Mac apps | `sh desktop/bundle.sh`: `out/Baude Blood.app` and the three others | macOS 14 on Apple silicon, Xcode's command line tools |
| Web page | `sh web/build.sh`: `web/dist` | `wasm-ld`: `brew install lld`, or `lld` on Linux (`WASM_LD` names another) |
| Android app | `sh android/build.sh`: `android/baude.apk`, signed with a debug key made there | JDK 17, the SDK's platform 35, build tools 35.0.0, NDK 28.2.13676358 (`ANDROID_HOME`, `JAVA_HOME`) |
| Linux apps | below | x86-64 |

For Linux, the headers of dbus, fontconfig, freetype, harfbuzz, wayland-client, xkbcommon, xcb, xcb-randr and zlib, clang, and wgpu-native, which the script fetches and checks:

```bash
sh tools/linux_wgpu.sh .toolchain/wgpu
BLOOD_CC=$PWD/tools/linux-cc.sh ./sandboxed-blood build desktop --release -o out/baude-blood
sh desktop/linux/bundle.sh out/baude-blood        # out/baude-blood-linux-x86_64.tar.gz
```

Dictation on the Mac needs sherpa-onnx's library: `desktop/speech/build.sh` says which. Without it the app is built and says it can't listen.

## Run

The `claude` CLI has to be installed and signed in.

```bash
out/baude-daemon install                  # this machine's host: ~/.local/bin/baude-headless
open "out/Baude Blood.app"
```

`install` leaves an older Baude's host alone unless it's told `--force`; `out/baude-daemon uninstall` takes it out and puts back what was there.
Another machine is added as a host by where ssh goes: install the host there too.

The phone's app reaches a host by ssh, with a key of its own. The web page talks to a Baude server, which keeps accounts and joins them to your hosts (the phone can too). It isn't written in Blood yet: it's `baude-server`
of the Rust Baude, the last commit before this one's (`git checkout rust-v0.1.247`, then `cargo build --release -p baude-server` in `rust/`), run as
`baude-server serve --web web/dist …`. There's no app for Windows.

## Test

```bash
sh tools/check.sh                         # every package type-checked
./sandboxed-blood test client             # what the apps know, with no window
./sandboxed-blood test daemon             # the host
```

[test/README.md](test/README.md) has the tests that work the apps as a person does.

## License

[MIT](LICENSE). What comes from others, and its licences: [THIRD-PARTY.md](THIRD-PARTY.md).
