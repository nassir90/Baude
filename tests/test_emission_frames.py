#!/usr/bin/env python3
"""Drive a Bot's Emission through pages with frames in them (nothing real is touched: a Bot's Emission of the run's
own, out of sight, its profile and sockets in throwaway folders, its pages served from this process): read_page and
find over a page holding frames, then each frame tool aimed at a frame of the page's site, one inside it, and one of
another site (another port), by selector, by ref and by a ref from inside a frame. Fuzzing: what each answered is
printed, a screenshot of each state kept, and the run fails only if Emission stops answering.

    python3 tests/test_emission_frames.py            # shots in a temp folder (printed)
    python3 tests/test_emission_frames.py --out DIR
"""
import argparse
import base64
import glob
import http.server
import json
import os
import shutil
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
TMP = os.path.realpath(tempfile.mkdtemp(prefix="emission-frames-"))
for name in ("XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):  # (never the real profiles, nor Baude's settings)
    os.environ[name] = os.path.join(TMP, name.lower())
os.environ["BAUDE_LAUNCHERS"] = os.path.join(TMP, "applications")
os.environ["BAUDE_BINS"] = os.path.join(TMP, "bin")
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="ef-", dir="/tmp")
sys.path.insert(0, ROOT)
from baudelib import emissionlink  # noqa: E402

BOT = "frames-fuzz"
STYLE = "<style>body{font:15px sans-serif;margin:12px} iframe{border:2px solid #888;padding:4px}</style>"


def pages(other):
    return {
        "/": f"<!doctype html><title>Harbour</title>{STYLE}<h1>Harbour office</h1>"
             "<p>Berths for the spring.</p>"
             "<iframe id='lab' title='App Lab' src='/lab' width=520 height=330></iframe>"
             f"<iframe id='away' title='Elsewhere' src='{other}/away' width=360 height=200></iframe>"
             "<iframe id='boxed' sandbox src='/away' width=200 height=80></iframe>"
             "<div style='transform:scale(0.5);transform-origin:0 0;width:400px'>"
             "<iframe id='small' title='Small' src='/deep' width=300 height=70></iframe></div>"
             "<div style='height:1800px'></div>"
             "<iframe id='low' title='Low' src='/deep' width=300 height=70></iframe>"
             f"<iframe id='awaylow' title='Low elsewhere' src='{other}/away' width=360 height=200></iframe>"
             "<div style='height:1200px'></div>",
        "/lab": f"<!doctype html><title>App Lab</title>{STYLE}<h2>App Lab</h2>"
                "<input id='name' placeholder='Vessel name'> <select id='pick'><option>one<option>two</select> "
                "<button onclick=\"document.querySelector('#said').textContent = 'Saved ' + "
                "document.querySelector('#name').value\">Save</button><p id='said'></p>"
                "<div id='list' style='height:60px;overflow:auto'>" +
                "".join(f"<p>Berth {i}</p>" for i in range(30)) + "</div>"
                "<iframe id='deep' title='Deeper' src='/deep' width=300 height=70></iframe>",
        "/deep": f"<!doctype html><title>Deep</title>{STYLE}<button onclick=\"this.textContent='Rung'\">Ring</button>",
        "/away": f"<!doctype html><title>Away</title>{STYLE}<h3>Another site</h3>"
                 "<button onclick=\"this.textContent='Pressed away'\">Press here</button>"
                 "<input placeholder='Away field'>",
    }


def serve(other=""):
    class Pages(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = (pages(other).get(self.path.split("?")[0]) or "<p>none").encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def refs_in(text, word):
    """The refs on lines of text that have word in them."""
    out = []
    for line in str(text).splitlines():
        if word in line and "[ref_" in line:
            out.append(line.split("[", 1)[1].split("]", 1)[0])
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", help="where the screenshots go")
    a = ap.parse_args()
    out = a.out or os.path.join(TMP, "shots")
    os.makedirs(out, exist_ok=True)
    away = serve()
    other = f"http://localhost:{away.server_address[1]}"  # (another origin: another host name and port)
    srv = serve(other)
    base = f"http://127.0.0.1:{srv.server_address[1]}"
    n = [0]

    def ask(op, **more):
        t0 = time.monotonic()
        try:
            got = emissionlink.call_bot(BOT, "Frames", {"op": op, **more}, 60)
        except ValueError as e:  # (the op's own error: said, as an agent would be told it)
            got = {"error": str(e)}
        shown = {k: (v[:60] + "…" if isinstance(v, str) and len(v) > 60 and k == "image" else v)
                 for k, v in got.items() if k not in ("tab", "title", "url", "loading", "selected", "acted")}
        print(f"\n## {op} {json.dumps(more)} ({time.monotonic() - t0:.1f} s)\n{json.dumps(shown, indent=1, ensure_ascii=False)[:1800]}", flush=True)
        return got

    def shot(name):
        got = emissionlink.call_bot(BOT, "Frames", {"op": "screenshot"}, 60)
        n[0] += 1
        path = os.path.join(out, f"{n[0]:02d}-{name}.jpg")
        with open(path, "wb") as f:
            f.write(base64.b64decode(got["image"]))
    try:
        ask("navigate", url=base + "/")
        time.sleep(1)
        top = ask("read_page")
        shot("page")
        ask("find", query="iframe")
        lab = refs_in(top.get("page"), "App Lab")[0]
        inside = ask("read_page", frame="#lab")
        ask("read_page", frame=lab, filter="all")
        name = refs_in(inside.get("page"), "Vessel")[0]
        save = refs_in(inside.get("page"), "Save")[0]
        pick = refs_in(inside.get("page"), "combobox")[0]
        ask("find", query="save", frame="iframe[title='App Lab']")
        ask("click", ref=name)
        ask("type", text="Kittiwake")
        ask("type", ref=name, text=" II")
        ask("form_input", ref=pick, value="two")
        ask("click", ref=save)
        ask("get_text", frame="#lab")
        shot("typed-and-saved")
        ask("javascript", text="[document.title, location.pathname, innerWidth]", frame="#lab")
        ask("javascript", text="document.querySelector('#said').textContent", frame=lab)
        ask("scroll", dy=200, frame="#lab")
        ask("scroll", dy=300, ref=name)
        ask("scroll", dy=-200, x=200, y=200)
        deep = ask("read_page", frame="#lab >> #deep")
        ring = refs_in(deep.get("page"), "Ring")
        if ring:
            ask("click", ref=ring[0])
            ask("find", query="rung", frame=ring[0].rsplit(".", 1)[0])
            ask("wait", text="Rung", frame="#lab >> #deep")
        ask("wait", selector="#said", frame="#lab")
        ask("wait", selector="#nope", timeout=1, frame="#lab")
        shot("deep")
        # (another site's frame: run in it where the engine can, else said plainly)
        ask("read_page", frame="#away")
        got = ask("find", query="press", frame="#away")
        press = refs_in("\n".join(got.get("found") or []), "Press")
        if press:
            ask("click", ref=press[0])
            ask("get_text", frame="#away")
            ask("javascript", text="[document.title, location.origin]", frame="#away")
            ask("wait", text="Pressed away", frame="#away")
            ask("type", ref=refs_in("\n".join(ask("find", query="away field", frame="#away").get("found") or []),
                                    "Away")[0], text="hello")
        shot("away")
        # (frames off screen and scaled: a click lands on what it names, its frame's text says so)
        for spot in ("#low", "#small"):
            ask("navigate", url=base + "/")
            ring = refs_in(ask("read_page", frame=spot).get("page"), "Ring")
            if ring:
                ask("click", ref=ring[0])
                landed = "Rung" in str(ask("get_text", frame=spot).get("text"))
                print(f"(a click in {spot}: {'landed' if landed else 'MISSED'})", flush=True)
                shot("clicked-" + spot.strip("#"))
        ask("navigate", url=base + "/")
        ring = refs_in(ask("read_page", frame="#low").get("page"), "Ring")
        if ring:
            ask("scroll", ref=ring[0], dy=100)
        press = refs_in("\n".join(ask("find", query="press", frame="#awaylow").get("found") or []), "Press")
        if press:
            ask("click", ref=press[0])
            landed = "Pressed away" in str(ask("get_text", frame="#awaylow").get("text"))
            print(f"(a click in #awaylow: {'landed' if landed else 'MISSED'})", flush=True)
            shot("clicked-awaylow")
        ask("read_page", frame="#lab", ref="ref_1")  # (a ref of the page's own, with a frame)
        # (what can't be: each said)
        ask("read_page", frame="#boxed")
        ask("read_page", frame="#nothing")
        ask("read_page", frame="h1")
        ask("read_page", frame="!!")
        ask("click", ref="ref_999.1")
        ask("navigate", url=base + "/")  # (refs from the page before: gone)
        ask("click", ref=name)
        shot("after")
        print(f"\nshots: {out}", flush=True)
    except Exception:
        for log in glob.glob(os.path.join(TMP, "**", "agent-*.log"), recursive=True):  # (what Emission said)
            with open(log, encoding="utf-8", errors="replace") as f:
                print(f"\n{log}:\n" + f.read()[-4000:], flush=True)
        raise
    finally:
        try:
            emissionlink.call(emissionlink.bot_profile(BOT, None), {"op": "quit"}, 10)
        except (OSError, ValueError):
            pass
        time.sleep(1)
        srv.shutdown()
        away.shutdown()
        if sys.platform == "darwin":  # (the made-up profile's WebKit store, and only it)
            for path in glob.glob(os.path.expanduser(
                    f"~/Library/WebKit/*/WebsiteDataStore/{emissionlink.bot_profile_id(BOT).lower()}")):
                shutil.rmtree(path, ignore_errors=True)
        shutil.rmtree(os.environ["BAUDE_RUNTIME_DIR"], ignore_errors=True)
        if not a.out:
            print("(shots left in the temp folder above)", flush=True)


if __name__ == "__main__":
    main()
