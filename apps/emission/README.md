# Emission

A browser, and the one Claude drives. Two programs, one body of page code:

- **`apps/emission`** (this package), `emission-blood-agent --agent --bot ID [--name NAME]`: the browser out of sight that a host starts for a Bot's or its
  chats' browser tools. It answers one JSON line a request on the profile's socket, in the Rust one's words; Baude's Browser panel watches the same socket through the host. Its names are
  ours alone, for the present app's browsers are never to be reached or started by ours: the sockets are in `<run>/emission-blood`, the profiles in
  `~/.local/share/baude/emission-blood` (theirs: `emission`), and the program isn't `emission-blood` because that command is the person's app. On the Mac its pages are the desktop shell's own (`desktop/native/web.m` and `driven.m`, included by
  `native/agent.m`), in one window nobody sees.
  With `--pages` its pages are another program's, the one that started it, which has them drawn: Baude's panel for a Bot of this Mac's own (Baude listens at the
  `home` socket, where a host asks first; a browser that's running is taken once it has rested 5 s, or by Restart as Native), and the person's window for a panel on
  another host (`--own`). It asks for them on its input, a line at a time (`desktop/native/lent.m`), and goes when they do. One started from Baude's bundle keeps
  its cookies where Baude's own pages do, so a Bot stays signed in as its browser goes from one to the other.
- **A person's Emission**: `desktop/baude` under another name, as Record is: `BAUDE_APP=emission`, or a bundle whose id begins with
  `dev.baude.Emission` (`desktop/bundle.sh` makes `Emission Blood.app`). The same pages (`desktop/native/web.m`), kit and client. Its settings are
  in `~/.config/emission-blood`, its cookies in WebKit's own stores by the profile's id: never the Rust one's files.
  - `client/own_browser.blood` a window's tabs, where it's been, what's offered as an address is typed, what a page asks; no drawing, tested alone.
  - `client/address.blood` what's typed as an address, a page's site.
  - `views/browser/own.blood` what each press does; `views/browser/own_draw.blood` how it's drawn.
  - `views/browser/own_lists.blood` History, Bookmarks and Downloads, tabs of its own (`emission:history`); `views/browser/own_signs.blood` Import
    Credentials, passwords filled in, sign-ins copied to a Bot, the Exit Node.
  - `desktop/native/sign_ins.m` the passwords' vault (a file only a key in the Mac's keychain opens) and other browsers' files; `route.m` a
    profile's pages by another host's network, over ssh; `bots.m` a Bot's browser given sign-ins.
  - `desktop/menu.blood` (`own_menus`) its menu bar.

Baude opens it from ☰ → Browser on this computer, and from Open in Internal Browser on a link: the app beside its own; without one the host is
asked, or the link opens in the panel.

This package's files: `profiles.blood` profiles, their files and sockets; `page.blood` how a page's script is asked;
`control.blood` the tools; `main.blood` the socket, watchers and when it goes; `scripts.blood` what runs in a page.

## What's there

1. Baude's panel: a page beside a chat, its address, back, forward, reload, tabs, what it asks, and Claude's pointer in it; or in a window of its own.
2. Claude's tools on such a page, through this package.
3. A person's: windows and tabs, address with what's been opened offered, find, zoom, downloads, history, profiles, a page's questions, sign-in,
   Prevent Cross-Site Tracking, PDF, passwords and sign-ins from other browsers, Exit Node. Not in the Rust one, and in the Mac's usual words: bookmarks,
   private windows (`private-N`: nothing of one is written down), lists of history and downloads, printing, asking before the camera. 

## What WKWebView can't do of what the Rust one did

- Reach into a frame from another site. The Rust one can't either on a Mac; the tools say so and give the frame's address.
- Take a real wheel in a window nobody sees: pages are scrolled by script, and the answer says `by: script`.
- Cut, copy and paste by Claude's keys: they'd go through the person's clipboard, so they do nothing.

## Linux agent

Run `sh apps/emission/linux.sh`. Keep `out/emission-blood-agent` and `out/chromium.py` together. The host starts the executable with
`--agent --bot ID`. It needs Python 3.10+ at `/usr/bin/python3` and an installed Chromium or Google Chrome on PATH.
`BAUDE_CHROMIUM` can name an absolute executable for a nonstandard installation. The agent downloads nothing.

Blood owns the socket, profile lock, request ordering, page scripts and watch protocol. The native bridge sends page requests
to the Python driver over a private socket pair. The driver launches headless Chromium with its sandbox and inherited debugging pipes.
The Bot's UUID selects its private directory under `$XDG_DATA_HOME/baude/emission-blood/chromium` (data defaults to `~/.local/share`).
It has its own HOME, preferences, cookies and storage across restarts. A network change from a person's pane restarts the browser
and reloads its tabs, so unsaved edits can be lost. There is no Linux window or borrowed-page mode.

On Linux, `python3 -I test/emission.py` runs the agent, exit-node, profile isolation and missing-browser tests. They use local pages,
temporary homes, a stand-in SSH program and no display.

## Mac tests

`python3 -I test/emission.py [agent|person|quick|lists|signs|exits|away]`: `out/emission` by its socket, and `desktop/baude` as a person's, worked with keys and presses in
windows nobody sees; `./sandboxed-blood test client` and `test apps/emission` for what has no drawing. Pages come from 127.0.0.1, in stores that aren't
kept, and a page of a quiet run is refused anything else (`web.m`). `BAUDE_RUNTIME_DIR` must be set for the agent: without it this program refuses to
start, so it can't take the place of a person's own Emission.
