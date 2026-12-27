"""What's on the made-up hosts: chats as rough as real ones, written in the daemon's own formats. rig.py uses it.

write(root) puts the files of both hosts under root; settle(hosts) then has the running hosts do what only they can (asks,
tasks, reviewed docs, an account), once, for the template; live(hosts) starts what has to be going on now, at each `up`.
Chats are found by their keys (CHATS), never by what else is in the list.
"""
import shutil, base64, json, math, os, pathlib, random, struct, subprocess, sys, time, uuid, wave, zlib

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)] if str(HERE) not in sys.path else []
from people import ADA, MINA, SAM, head
MODEL = "claude-opus-5-6"
NOW = time.time()
FOLDERS = ["clock", "garden", "library", "lantern", "orchard", "harbour", "atlas", "weather", "kitchen", "post"]
WORDS = ("the lamp by the harbour wall needs new oil before the evening boats come in and nobody has asked the keeper why it goes out "
         "each time the wind turns north so we should read the log again and count the hours it stayed lit").split()
CHATS = {}  # key -> id, on the first host; "attic/KEY" on the second


def cid(key):
    CHATS[key] = str(uuid.uuid5(uuid.NAMESPACE_URL, "https://example.com/chats/" + key))
    return CHATS[key]


def prose(r, n):
    at, out = r.randrange(len(WORDS)), []
    for i in range(n):
        out.append(WORDS[(at + i * 7 + i // 5) % len(WORDS)])
    text = " ".join(out)
    return text[:1].upper() + text[1:] + "."


def png(w, h, a, b, stripes=0, target=False):
    rows = []
    for y in range(h):
        c = bytes(round(x + (z - x) * y / max(1, h - 1)) for x, z in zip(a, b))
        if target and h // 2 - 120 <= y < h // 2 + 120:
            left = w // 2 - 120
            rows.append(b"\0" + c * left + bytes((255, 0, 255)) * 240 + c * (w - left - 240))
            continue
        rows.append(b"\0" + (c * w if not stripes or y // stripes % 2 else bytes(255 - v for v in c) * w))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(b"".join(rows), 6)) + part(b"IEND", b"")


class Chat:
    """One transcript, written a row at a time as claude writes them."""

    def __init__(self, cwd, sid, ends):
        self.cwd, self.sid, self.rows, self.n, self.last, self.t = str(cwd), sid, [], 0, None, ends
        self.r = random.Random(sid)

    def row(self, kind, message=None, /, **more):
        self.n += 1
        uid = str(uuid.uuid5(uuid.NAMESPACE_URL, f"{self.sid}/{self.n}"))
        d = {"parentUuid": self.last, "isSidechain": False, "type": kind, "uuid": uid, "timestamp": None, "sessionId": self.sid, "cwd": self.cwd,
             "entrypoint": "sdk-cli", "version": "2.1.90", "gitBranch": "main"}
        if message is not None:
            d["message"] = message
        d.update(more)
        self.rows.append(d)
        self.last = uid
        return self

    def user(self, text, **more):
        return self.row("user", {"role": "user", "content": text}, **more)

    def pictures(self, text, datas, kind="image/png"):
        return self.user([{"type": "image", "source": {"type": "base64", "media_type": kind, "data": base64.b64encode(d).decode()}} for d in datas] + ([{"type": "text", "text": text}] if text else []))

    def blocks(self, *content, **more):
        return self.row("assistant", {"id": f"msg_{self.sid[:8]}{self.n}", "type": "message", "role": "assistant", "model": MODEL, "content": list(content),
                                      "usage": {"input_tokens": 900, "output_tokens": 60}}, **more)

    def says(self, text):
        return self.blocks({"type": "text", "text": text})

    def thinks(self, text):
        return self.blocks({"type": "thinking", "thinking": text, "signature": ""})

    def call(self, name, given, back="", failed=False):
        """back None: it never came back."""
        tid = f"toolu_{self.sid[:8]}{self.n}"
        self.blocks({"type": "tool_use", "id": tid, "name": name, "input": given})
        if back is not None:
            self.row("user", {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tid, "is_error": failed, "content": back}]})
        return tid

    def fixture(self, name):
        for line in (HERE / f"fixtures/{name}.jsonl").read_text().replace("@CWD@", self.cwd).splitlines():
            d = json.loads(line)
            if d.get("uuid"):
                more = {k: v for k, v in d.items() if k not in ("type", "message", "uuid", "parentUuid", "timestamp", "sessionId", "cwd", "isSidechain")}
                at = json.dumps(d.get("message")).replace('"toolu_', f'"toolu_{name}_') if name not in ("gallery", "pictures") else json.dumps(d.get("message"))
                self.row(d["type"], json.loads(at) if d.get("message") else None, **more)
        return self

    def write(self, projects, age):
        """Its rows' times spread up to age seconds ago."""
        folder = projects / "".join(c if c.isalnum() and c.isascii() else "-" for c in self.cwd)
        folder.mkdir(parents=True, exist_ok=True)
        end, step = NOW - age, min(40.0, 3000000 / max(1, len(self.rows)))
        with open(folder / f"{self.sid}.jsonl", "w") as f:
            for i, d in enumerate(self.rows):
                t = end - step * (len(self.rows) - 1 - i)
                d["timestamp"] = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(t)) + f".{i % 1000:03}Z"
                f.write(json.dumps(d, ensure_ascii=False, separators=(",", ":")) + "\n")
        os.utime(folder / f"{self.sid}.jsonl", (end, end))
        return (folder / f"{self.sid}.jsonl").stat().st_size


# The rough chats: each a function of its Chat.
def tall(c):
    for i in range(14):
        c.user(prose(c.r, 30) if i % 3 else "\n".join(f"line {n}: {prose(c.r, 9)}" for n in range(140)))
        c.says("\n\n".join([f"## Reading {i + 1}"] + [prose(c.r, 90) for _ in range(12)] + ["- " + prose(c.r, 12) + "\n- " + prose(c.r, 30)] + [prose(c.r, 70) for _ in range(6)]))
        if i % 4 == 1:
            c.call("Bash", {"command": "cat lamp.log", "description": "Read the log"}, "\n".join(f"{h:02}:00 lit {prose(c.r, 6)}" for h in range(400)))


def tables(c):
    row = lambda cells: "| " + " | ".join(cells) + " |"
    grid = lambda cols, rows: "\n".join([row([f"Reading {i + 1}" for i in range(cols)]), "|" + "---|" * cols] + [row([f"{(i * 7 + j * 13) % 97}.{j % 10}" for i in range(cols)]) for j in range(rows)])
    c.user("Every reading, all 40 lamps across.").says("All forty:\n\n" + grid(40, 12) + "\n\nThat's the lot.")
    c.user("And every night this year?").says("300 nights:\n\n" + grid(5, 300))
    c.user("With what went wrong.").says("| Night | What went wrong | Who saw it | Link |\n|:--|---|:-:|--:|\n" + "\n".join(
        f"| {i} | {prose(c.r, 6 + i * 6)} | **{['Robin', 'Wren', 'Ash'][i % 3]}** | [log {i}](https://example.com/log/{i}) |" for i in range(1, 9)))
    c.user("One with code and breaks in it?").says("| Setting | Value |\n|---|---|\n| `lamp.oil` | `0.5` |\n| a pipe | `a \\| b` |\n| two lines | one<br>two |\n| empty | |\n| one long word | " + "lamplighter" * 14 + " |")
    c.says("Tables from a file:\n\n" + (HERE / "fixtures/chat-tables.md").read_text())


CODE = {"python": "@dataclass\nclass Lamp:\n    \"\"\"A lamp.\"\"\"\n    oil: float = 0.5  # litres\n\n    def lit(self) -> bool:\n        return self.oil > 0 and not (self.wind := None)",
        "rust": "impl<'a> Lamp<'a> {\n    /// Whether it's lit.\n    pub fn lit(&self) -> Result<bool, Error> {\n        Ok(self.oil > 0.0 && matches!(self.wind, Some(Wind::North { .. })))\n    }\n}",
        "typescript": "export const lit = async ({ oil }: Lamp): Promise<boolean> => {\n  const wind = await fetch(`/wind/${oil}`)\n  return oil > 0 && wind?.ok\n}",
        "tsx": "export function Lamp({ oil }: Props) {\n  return <div className=\"lamp\">{oil > 0 ? <Flame /> : null}</div>\n}",
        "go": "func (l *Lamp) Lit() (bool, error) {\n\tif l.Oil <= 0 {\n\t\treturn false, fmt.Errorf(\"no oil: %w\", ErrDark)\n\t}\n\treturn true, nil\n}",
        "c": "#include <stdio.h>\nint main(void) {\n    for (int i = 0; i < 3; i++) printf(\"%d\\n\", i);\n    return 0;\n}",
        "java": "public record Lamp(double oil) {\n    public boolean lit() { return oil > 0; }\n}", "kotlin": "data class Lamp(val oil: Double) {\n    val lit get() = oil > 0\n}",
        "swift": "struct Lamp {\n    var oil = 0.5\n    var lit: Bool { oil > 0 }\n}", "ruby": "class Lamp\n  attr_reader :oil\n  def lit? = oil.positive?\nend",
        "bash": "for lamp in lamps/*.log; do\n  grep -c lit \"$lamp\" | awk '{ s += $1 } END { print s }'\ndone", "sql": "SELECT lamp, count(*) AS nights\nFROM readings\nWHERE lit AND oil > 0.5\nGROUP BY lamp\nORDER BY 2 DESC;",
        "json": "{\n  \"lamp\": \"north\",\n  \"oil\": 0.5,\n  \"lit\": [true, false, null]\n}", "yaml": "lamp:\n  name: north\n  oil: 0.5\n  nights:\n    - lit: true", "toml": "[lamp]\nname = \"north\"\noil = 0.5",
        "html": "<main class=\"lamp\">\n  <h1>North &amp; south</h1>\n</main>", "css": ".lamp > .flame {\n  color: oklch(80% 0.1 90);\n  transition: opacity 0.2s ease-in-out;\n}",
        "diff": "--- a/lamp.py\n+++ b/lamp.py\n@@ -1,3 +1,3 @@\n def lit():\n-    return False\n+    return oil > 0", "dockerfile": "FROM alpine:3\nRUN apk add --no-cache oil\nCMD [\"lamp\"]",
        "haskell": "lit :: Lamp -> Bool\nlit = (> 0) . oil", "lua": "local function lit(lamp)\n  return lamp.oil > 0\nend", "makefile": "lit: oil\n\t./lamp --light\n", "": "no language at all\n    four spaces\n\ta tab", "nosuchlanguage": "what is this"}


def code(c):
    c.user("The lamp in every language you know, please.")
    for lang, text in CODE.items():
        c.says(f"In {lang or 'nothing'}:\n\n```{lang}\n{text}\n```")
    c.user("```python\nprint('mine')\n```\nand `inline`, like that")
    c.says("A long line:\n\n```\n" + "lamp " * 120 + "\n```\n\nand a long file:\n\n```python\n" + "\n".join(f"reading_{i} = {i * i}  # {prose(c.r, 5)}" for i in range(400)) + "\n```")


def drawn(c, home):
    "A reply that names files it made: they show under what names them"
    at = home / "projects/clock/made"
    at.mkdir(parents=True, exist_ok=True)
    for name, w, h, colour in (("dawn.png", 640, 400, (200, 120, 60)), ("noon.png", 300, 600, (60, 120, 200)), ("dusk.png", 900, 300, (120, 60, 160)), ("last one.png", 500, 500, (60, 160, 90))):
        (at / name).write_bytes(png(w, h, colour, tuple(v // 3 for v in colour), 20))
    (at / "tour.mp4").write_bytes(b"\0\0\0\x18ftypmp42" + bytes(230000))
    (at / "plan.pdf").write_bytes(b"%PDF-1.4\n%%EOF\n")
    with wave.open(str(at / "bell.wav"), "wb") as f:
        f.setnchannels(1); f.setsampwidth(2); f.setframerate(8000)
        f.writeframes(b"".join(struct.pack("<h", int(9000 * math.sin(i / 3))) for i in range(8000 * 6)))
    c.user("Draw it for me")
    c.says("The dawn is in `made/dawn.png`, as you asked.\n\nThe others:\n\n- `made/noon.png`, tall\n- made/dusk.png, wide, and the dawn again: made/dawn.png\n- [the last](made/last%20one.png)\n\nThis one was never drawn: made/gone.png.\n\n"
           "There's a film, made/tour.mp4, a plan, made/plan.pdf, and the bell: made/bell.wav.\n\nThat's all of it.")


def linked(c, home):
    """Sixty pictures by their files, each under its own words, and after them twenty in one paragraph."""
    at = home / "projects/clock/plates"
    at.mkdir(parents=True, exist_ok=True)
    for i in range(80):
        (at / f"plate-{i}.png").write_bytes(png(480, 300, ((i * 37) % 256, (i * 91) % 256, (i * 53) % 256), (30, 40, 60), 20))
    c.user("Show me the plates.")
    c.says(" ".join(f"![Plate {i}](plates/plate-{i}.png)" for i in range(60, 80)))
    for k in range(0, 60, 5):
        c.user(f"And from {k} on?").says("\n\n".join(f"Plate {i} was made at night.\n\n![Plate {i}](plates/plate-{i}.png)" for i in range(k, k + 5)))
    c.says("Those are the plates.")


def pictures(c, home):
    docs = home / "projects/harbour/pictures"
    docs.mkdir(parents=True, exist_ok=True)
    odd = {}
    odd["still.jpg"] = made(docs / "still.jpg", "-f", "lavfi", "-i", "testsrc=s=800x500", "-frames:v", "1")
    odd["moving.gif"] = made(docs / "moving.gif", "-f", "lavfi", "-i", "testsrc=s=160x100:r=5", "-t", "1.2")
    (docs / "plain.png").write_bytes(png(800, 500, (90, 140, 90), (30, 60, 40)))
    if subprocess.run([shutil.which("cwebp"), "-quiet", docs / "plain.png", "-o", docs / "plain.webp"] if shutil.which("cwebp") else [shutil.which("ffmpeg") or "false", "-v", "error", "-y", "-i", docs / "plain.png", docs / "plain.webp"], stderr=subprocess.DEVNULL).returncode == 0:
        odd["plain.webp"] = (docs / "plain.webp").read_bytes()
    made(docs / "film.mp4", "-f", "lavfi", "-i", "testsrc=s=320x180:r=15", "-t", "4", "-c:v", "libx264", "-pix_fmt", "yuv420p")
    huge, broken = png(6000, 4500, (120, 80, 50), (20, 30, 60), 300), png(640, 420, (200, 60, 60), (90, 20, 20))
    (docs / "huge.png").write_bytes(huge)
    (docs / "broken.png").write_bytes(broken[: len(broken) // 2])
    (docs / "empty.png").write_bytes(b"")
    read = lambda name, data, kind="image/png": c.call("Read", {"file_path": str(docs / name)}, [{"type": "image", "source": {"type": "base64", "media_type": kind, "data": base64.b64encode(data).decode()}}])
    c.user("Go through every picture of the harbour.")
    for i in range(280):
        w, h = [(320, 200), (200, 320), (640, 420), (64, 64), (900, 120)][i % 5]
        data = png(w, h, ((i * 37) % 256, (i * 91) % 256, (i * 53) % 256), ((i * 11) % 256, (i * 29) % 256, (i * 71) % 256), 0 if i % 3 else 20)
        if i % 9 == 4:
            c.pictures(f"Number {i}, as I took it", [data] if i % 2 else [data, png(300, 300, (i % 256, 90, 120), (20, 40, 60)), data])
        else:
            read(f"harbour-{i}.png", data)
        if i % 12 == 11:
            c.says(f"That's {i + 1}. {prose(c.r, 20)}")
            c.user("Go on.")
    c.says("Now the odd ones.")
    for name, data in odd.items():
        if data:
            read(name, data, {"jpg": "image/jpeg", "gif": "image/gif", "webp": "image/webp"}[name.split(".")[1]])
    read("huge.png", huge)
    read("broken.png", broken[: len(broken) // 2])
    c.call("Read", {"file_path": str(docs / "empty.png")}, "File is empty", True)
    c.says(f"In the text too:\n\n![The harbour]({docs}/plain.png)\n\n![Moving]({docs}/moving.gif)\n\n![Gone]({docs}/nowhere.png)\n\nand a film: {docs}/film.mp4")
    c.pictures("", [png(4000, 3000, (60, 90, 160), (20, 30, 60), target=True)])
    c.says("The last one is the best.")


def made(path, *how):
    """(nothing where there's no ffmpeg: the chat goes without that picture)"""
    ffmpeg = shutil.which("ffmpeg", path=f"{os.environ.get('PATH', '')}:/opt/homebrew/bin")
    if not ffmpeg:
        return None
    r = subprocess.run([ffmpeg, "-v", "error", "-y", *how, str(path)], stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return path.read_bytes() if r.returncode == 0 else None


def tools(c):
    here = c.cwd
    for f in ("tools", "tool-states", "git", "antigravity"):
        c.fixture(f)
    given = {"NotebookEdit": {"notebook_path": f"{here}/oil.ipynb", "new_source": "oil.plot()", "cell_type": "code"}, "MultiEdit": {"file_path": f"{here}/lamp.py", "edits": [
                {"old_string": "oil = 0", "new_string": "oil = 1"}, {"old_string": "wind = None", "new_string": "wind = \"north\"\nhours = 12"}]},
             "BashOutput": {"bash_id": "b1"}, "KillShell": {"shell_id": "b1"}, "Skill": {"skill": "release-notes", "args": "2.4"}, "ToolSearch": {"query": "select:mcp__mesh__chats,WebFetch"},
             "WebSearch": {"query": "lamp oil \"north wind\""}, "ExitPlanMode": {"plan": "# The plan\n\n1. Buy oil\n2. Light it"}, "Agent": {"description": "Ask the keeper", "prompt": "Ask why it goes out."},
             "mcp__mesh__search_chats": {"query": "lamp", "limit": 5}, "mcp__mesh__message_chat": {"chat": "Fern", "text": "Is it lit?"}, "mcp__chat__read_ask": {"ask": "a1"},
             "mcp__emission__navigate": {"url": "https://example.com"}, "mcp__plugin_lamp-kit_lamps__light_all": {"force": True, "lamps": ["north", "south"]}, "SomethingNew": {"a": 1, "b": {"c": [1, 2, 3]}}, "Monitor": {"command": "tail -f lamp.log", "description": "Watch the lamp"}}
    c.user("One of everything else.")
    for name, g in given.items():
        c.call(name, g, f"{name} came back:\n{prose(c.r, 14)}")
    c.says("And all of them failing:")
    for name, g in given.items():
        c.call(name, g, f"Error: {prose(c.r, 8)}", True)
    c.says("One that says far too much:")
    c.call("Bash", {"command": "for i in $(seq 3000); do echo \"reading $i\"; done" + " # and a comment that goes on" * 12}, "\n".join(f"reading {i} \x1b[32mok\x1b[0m" for i in range(3000)))
    c.says("One alone.")
    c.call("Read", {"file_path": f"{here}/lamp.py"}, "     1\toil = 1")
    c.user("Stop there")
    c.call("Bash", {"command": "sleep 600", "description": "Wait for the tide"}, None)
    c.call("Edit", {"file_path": f"{here}/lamp.py", "old_string": "a", "new_string": "b"}, None)
    c.user([{"type": "text", "text": "[Request interrupted by user for tool use]"}])


def named(c):
    """Files it names, there and not, and addresses."""
    c.user("What did you change?")
    c.says("I changed clock.py:3 and `docs/tower.png`, but not missing.rs. It's in docs/ as page.html says; ./README.md too.\n\n[The notes](notes.md:12) say why.\n\n[Read the log](https://example.com/log/9).")
    c.user("Show me the tower.").says("Here:\n\n![The tower](docs/tower.png)\n\nThat's lamp.py's work.")


def published(c):
    """Pages it put on the web, by their titles; lines of a file, more ways than one; and a long result at its end."""
    c.user("Put the rota on a page.").says("It'll be at https://claude.ai/artifact/rota-1, beside https://claude.ai/artifact/unheard-of.")
    c.call("Artifact", {"file_path": f"{c.cwd}/rota.html", "title": "Harbour rota", "description": "Who minds the lamp"}, f'Published {c.cwd}/rota.html at https://claude.ai/artifact/rota-1 (Version 1, version id v1)')
    c.says(f"It's [up here](https://claude.ai/artifact/rota-1), not `https://claude.ai/artifact/rota-1` in code.\n\nThe hands are at clock.py:2-3, or [their lines](file://localhost{c.cwd}/clock.py#L2-L3).")
    c.user("Who reads it?").says(f"{prose(c.r, 90)}\n\n{prose(c.r, 110)}\n\n{prose(c.r, 90)}")
    c.user("And the log?")
    c.call("Bash", {"command": "cat lamp.log", "description": "Read the log"}, "\n".join(f"{i:03} the lamp was lit" for i in range(120)))


def helpers(c, ids):
    """Chats it started and wrote to, in every state one's card has."""
    start = lambda title, got, bad=False, **more: c.call("mcp__mesh__start_session", {"prompt": f"{title}: look at it and tell me what you find.\n\n1. Read the log\n2. Say what's wrong", "title": title, "host": "Workshop", "model": "claude-sonnet-5-5", **more}, got if isinstance(got, (str, type(None))) else json.dumps(got), bad)
    tell = lambda to, text, got, bad=False, **more: c.call("mcp__mesh__message_chat", {"session": to, "text": text, **more}, got if isinstance(got, (str, type(None))) else json.dumps(got), bad)
    c.user("Get others to help.").says("I'll ask around.")
    start("Read the harbour log", {"session": ids["scratch"], "host_name": "Workshop", "answer": "It went out at **three**, when the wind turned.\n\n| Hour | Lamp |\n|---|---|\n| 02:00 | lit |\n| 03:00 | out |\n\n```sh\ngrep out lamp.log\n```"})
    start("Count the barrels", {"session": "gone", "host_name": "Attic", "said_so_far": "Eleven so far", "still_working": True})
    start("Ask the keeper", {"session": "gone-2", "host_name": "Attic", "exited": 1})
    start("One nobody could start", "Error: no host is called Cellar", True, host="Cellar")
    c.says("Two of them I'll write to.")
    tell(ids["juniper"], "Is the **oil** here yet?", {"session": ids["juniper"], "host_name": "Workshop", "answer": "Two barrels, by the wall."})
    tell(ids["bulbs"], "The order can wait till spring.\n\n" + prose(c.r, 220), {"session": ids["bulbs"], "host_name": "Workshop", "sent": True}, wait=False)
    tell("0f1e2d3c-gone", "Are you there?", {"session": "0f1e2d3c-gone", "error": "no chat here is called that"})
    c.says("That's all of them.")


def voices(c, host, bot, other):
    tag = lambda kind, name, more="": f"<baude-sender name=\"{name}\" host=\"{host}\" host_name=\"Workshop\"{more} kind=\"{kind}\">A message from {name}, not from your user</baude-sender>\n\n"
    c.user("Keep the lamp lit, and tell me what others say.").says("I will.")
    c.user(tag("bot", "Juniper", f" session=\"{bot}\"") + "The oil's come. **Two barrels**, by the wall:\n\n- north\n- south").says("Thank you, Juniper.")
    c.user(tag("chat", "Order bulbs for spring", f" session=\"{other}\"") + prose(c.r, 60)).says("Noted.")
    c.user(tag("subagent", "Read the log") + "It went out at 03:00.").says("As I thought.")
    c.user(tag("subagent", "Nightly", f" session=\"{bot}\" bot=\"{bot}\" task=\"nightly\" task_name=\"Nightly check\" run=\"r1\" over=\"failed\"") + "The run failed: no oil.").says("I'll look.")
    c.user(tag("host", "Workshop") + "Your usage limit has reset: carry on.").says("Carrying on.")
    c.user("<baude-inbox ask=\"a1\" title=\"Light it early? Don&#x27;t wait\" task=\"Nightly check\">\n<pressed index=\"0\">Light it</pressed>\n<field label=\"Lamp\">north &amp; south</field>\n<ask>Shall I light it early?\n\n1. Yes\n2. No</ask>\n</baude-inbox>").says("Lit.")
    c.user("<baude-inbox ask=\"a2\" title=\"Which oil?\">\n<wrote>The cheap one, but **not** the green tin.\n\nAnd ask me again in spring.</wrote>\n<ask>Which oil shall I buy?</ask>\n</baude-inbox>").says("The cheap one.")
    c.user("<baude-inbox ask=\"a3\" title=\"Paint the door\">\n<dismissed></dismissed>\n<ask>Shall I paint the door?</ask>\n</baude-inbox>").says("Left as it is.")
    c.user("<ci-monitor-event>Watching garden-dev/lamp PR #12\n\n2 CI checks failed on garden-dev/lamp PR #12 at head commit 1a2b3c4. lint, build\n</ci-monitor-event>").says("I'll fix the lint.")
    for status, code_ in (("completed", "completed (exit code 0)"), ("failed", "failed with exit code 2"), ("killed", "was stopped")):
        c.user(f"<task-notification>\n<task-id>b7{status[0]}</task-id>\n<tool-use-id>gone</tool-use-id>\n<output-file>/tmp/b7.output</output-file>\n<status>{status}</status>\n<summary>Background command \"Watch the {status} lamp\" {code_}</summary>\n</task-notification>")
    c.says("Three told at once.")
    c.user("<system-reminder>\nThe date changed.\n</system-reminder>\nWhat day is it?").says("Friday.")
    c.user("<command-name>/code-review</command-name>\n<command-message>code-review</command-message>\n<command-args>lamp.py</command-args>").says("Nothing wrong.")
    c.user("<local-command-stdout>Set model to Opus</local-command-stdout>", isMeta=True)
    c.user("Caveat: the messages below were made by the person while running local commands.", isMeta=True)
    c.user("Here's the log:\n\n<pasted_content id=\"1\">\n03:00 out\n04:00 lit\n</pasted_content>\n\nSee?").says("I see.")
    c.row("attachment", attachment={"type": "queued_command", "prompt": "And one I sent while you worked", "commandMode": "prompt", "source_uuid": "q1"}).says("Taken in.")
    c.row("system", subtype="vcs_state_changed", kind="commit", branch="fix/oil").row("system", subtype="vcs_state_changed", kind="push", branch="fix/oil")
    c.row("system", subtype="agents_killed").row("system", subtype="something_new", level="warning", content="The lamp's settings file is old")
    c.fixture("compaction").fixture("agents").fixture("chat-extras")
    c.user("Go on").row("system", subtype="api_retry", attempt=1, max_retries=10, error_status=529)
    c.blocks({"type": "text", "text": "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}"}, isApiErrorMessage=True)
    c.user("Again?").blocks({"type": "text", "text": "You've hit your 5-hour limit · resets 3:20pm (Europe/Dublin)"}, isApiErrorMessage=True)
    c.user("Now?").says("Half an ans").user([{"type": "text", "text": "[Request interrupted by user]"}])
    c.user("Is it lit?").says("It's lit.")


def together(c):
    """Ada's chat, with Sam and Mina in it (test/operators.py)."""
    sam, mina = head(SAM, ADA), head(MINA, ADA)
    c.user("The festival's on the 14th. Can you work out how many lanterns we need for the harbour wall?")
    c.says("The wall is 180 m. With a lantern every 4 m that's **46**, counting both ends.\n\n| Stretch | Length | Lanterns |\n|---|---|---|\n| Steps to the crane | 72 m | 19 |\n| Crane to the light | 108 m | 27 |")
    c.user(sam + "The crane's being painted that week, so nothing can hang on it. Could you leave a 6 m gap there?")
    c.says("Yes. With the gap it's 44: 18 up to the crane and 26 after it.")
    c.user(mina + "I've 40 in the shed from last year, all of them tested.\n\nThe box says:\n\n- 32 amber\n- 8 blue")
    c.says("Then four are missing. If the blue ones go by the steps, amber is enough for the rest.")
    c.user("Good. Four more amber, please.")
    c.says("Noted: four amber lanterns to buy.")


def sams(c):
    """Sam's chat on Ada's machine: his own messages carry no line, Ada's do."""
    c.user("Why does the light turn more slowly when it rains?")
    c.says("The drive belt is leather, and it stretches when it's damp.")
    c.user(head(ADA, SAM) + "There's a rubber one in the store, on the top shelf.")
    c.says("That one fits. It's 2 cm shorter, so the tension wheel moves in by one notch.")


def scripts(c):
    c.user("One line\nand the next\n\nand a paragraph   with   spaces")
    c.says("**Bold**, *slanted*, ***both***, ~~gone~~, `code  with  spaces`, <b>not bold</b>, 2 * 3 * 4, a_b_c, \\*escaped\\*, https://example.com/a_b_(c), <https://example.com> and robin@example.com.\nA single break.  \nA hard one.")
    c.user("長い文章はどこで折り返しますか。灯台の油が足りないので、夜の船が来る前に買ってきてください。風が北に変わるたびに消えてしまいます。" * 4)
    c.says("### 灯台\n\n- 油を**買う**\n- 火を`つける`\n\n한국어도 됩니다. 中文也可以：灯塔的油不够了。" * 3)
    c.user("مرحبا، هل المصباح مضاء؟ اسأل الحارس عن الزيت (oil) قبل الساعة 18:30.")
    c.says("نعم، المصباح مضاء.\n\n1. الزيت في **المخزن**\n2. الريح من الشمال\n\nובעברית: המנורה דולקת.")
    c.user("🏮🕯️👩🏽‍🔧👨‍👩‍👧‍👦🇮🇪 ❤️‍🔥 é ñ ﷽ 𝔏𝔞𝔪𝔭 " * 6).says("🎉")
    c.user("lamplighter" * 60).says("https://example.com/" + "a-very-long-path/" * 40 + "\n\n`" + "x" * 700 + "`")
    c.says("> quoted\n>> twice\n>\n> - and a list\n\n---\n\n- [ ] to do\n- [x] done\n\n1. one\n   ```sh\n   echo in a list\n   ```\n2. two\n\n   a paragraph of two\n\n10. ten\n\nTerm[^1]\n\n[^1]: A note.\n\n$$E = mc^2$$ and $x_1$\n\n<details><summary>More</summary>\n\nhidden\n\n</details>")
    for broken in ("It's **nearly bold and `nearly code and [nearly](https://example.com/a", "```python\ndef never_closed():\n    pass\n\nand on", "| a | b |\n|---|\n| 1 |", "| a | b |\n|---|---|\n| only one", "# ", "- \n- \n-", "****", "```", "[]()", "![](", "\u200b", "   "):
        c.user("Say something broken").says(broken)
    c.user("#" * 7 + " seven\n" + "=" * 200)
    c.says("\n".join(f"{'  ' * i}- level {i}" for i in range(12)))
    c.user(" ".join(["/not-a-command", "@not-a-file", "#12", "$HOME", "C:\\lamp", "<script>alert(1)</script>", "&amp;", "&lt;b&gt;", "\u202eback to front\u202c"]))
    c.says("Good.")


def agents(c, projects):
    c.user("Have three of them look.")
    folder = projects / "".join(ch if ch.isalnum() and ch.isascii() else "-" for ch in c.cwd) / c.sid / "subagents"
    folder.mkdir(parents=True, exist_ok=True)
    for i, (about, end) in enumerate((("Read the log", "It went out at three."), ("Ask the keeper", None), ("Count the oil", "Error: no oil"), ("Walk the wall " + prose(c.r, 20), "Dry."))):
        aid = f"a{i}b2c3d"
        tid = c.call("Task" if i % 2 else "Agent", {"description": about, "subagent_type": "general-purpose", "prompt": f"{about}, please.\n\n{prose(c.r, 60)}"},
                     f"Async agent launched successfully.\nagentId: {aid}" if i == 1 else end and [{"type": "text", "text": end}], i == 2)
        s = Chat(c.cwd, c.sid, 0)
        s.n = 1000 * (i + 1)
        s.user(f"{about}, please.")
        for k in range(12):
            s.thinks(prose(c.r, 12))
            s.call("Read", {"file_path": f"{c.cwd}/log-{k}.txt"}, prose(c.r, 30))
        s.says(end or "Still asking.")
        t0 = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(NOW - 9000))
        (folder / f"agent-{aid}.jsonl").write_text("".join(json.dumps({**d, "isSidechain": True, "agentId": aid, "timestamp": t0}) + "\n" for d in s.rows))
        (folder / f"agent-{aid}.meta.json").write_text(json.dumps({"agentType": "general-purpose", "description": about, "toolUseId": tid}))
    c.says("Two of them are back.")


def plain(c, turns):
    r = c.r
    for i in range(turns):
        c.user(prose(r, r.randint(4, 40)))
        if r.random() < 0.3:
            c.thinks(prose(r, 25))
        for k in range(r.choice([0, 0, 1, 3, 5])):
            c.call(*r.choice([("Read", {"file_path": f"{c.cwd}/lamp.py"}, "     1\toil = 1"), ("Bash", {"command": "make light", "description": "Light the lamp"}, "lit"),
                              ("Grep", {"pattern": "oil", "path": c.cwd}, "lamp.py:1:oil = 1"), ("Edit", {"file_path": f"{c.cwd}/lamp.py", "old_string": "oil = 1", "new_string": "oil = 2"}, "Updated."),
                              ("Bash", {"command": "ls /nowhere"}, "ls: /nowhere: No such file or directory", True)]))
        c.says(r.choice([prose(r, 12), prose(r, 60) + "\n\n" + prose(r, 40), f"## {prose(r, 4)}\n\n- {prose(r, 9)}\n- **{prose(r, 3)}** {prose(r, 12)}\n\n```python\noil = {i}\n```",
                         f"| Lamp | Oil |\n|---|---|\n| north | {i} |\n| south | 2 |\n\n{prose(r, 20)}"]))


def many(c, turns):
    """Quick to make: a turn or two of every shape, over and over, each numbered."""
    for i in range(turns):
        c.user(f"Turn {i + 1}: is the lamp lit?" + ("" if i % 9 else "\n" + prose(c.r, 50)))
        if i % 3 == 0:
            c.call("Bash", {"command": f"lamp --night {i}", "description": f"Look at night {i}"}, "lit" if i % 6 else "out", i % 12 == 0)
        if i % 15 == 0:
            c.call("Read", {"file_path": f"{c.cwd}/night-{i}.log"}, "     1\tlit")
        if i % 400 == 399:
            c.row("system", subtype="compact_boundary", content="Conversation compacted", compactMetadata={"trigger": "auto", "preTokens": 167000, "postTokens": 18000, "durationMs": 41000})
            c.user("This session is being continued. The lamp was lit.", isCompactSummary=True, isVisibleInTranscriptOnly=True)
        c.says(f"Night {i + 1}: lit." if i % 5 else f"### Night {i + 1}\n\n{prose(c.r, 30)}\n\n- lit\n- **dry**\n\n```sh\nlamp --night {i}\n```")


def repos(home):
    """Git repositories: changes of every kind, branches, a merge stopped at a conflict, a remote."""
    env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null", "HOME": str(home), "GIT_AUTHOR_NAME": "Robin", "GIT_AUTHOR_EMAIL": "robin@example.com",
           "GIT_COMMITTER_NAME": "Robin", "GIT_COMMITTER_EMAIL": "robin@example.com"}
    day = [NOW - 40 * 86400]

    def git(at, *a, ok=True):
        day[0] += 7200
        when = f"{int(day[0])} +0000"
        subprocess.run(["git", "-C", str(at), *a], env={**env, "GIT_AUTHOR_DATE": when, "GIT_COMMITTER_DATE": when}, check=ok, capture_output=True)

    (home / ".gitconfig").write_text("[user]\n\tname = Robin\n\temail = robin@example.com\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n")
    at = home / "projects/lantern"
    (at / "src").mkdir(parents=True, exist_ok=True)
    git(at, "init", "-q", "-b", "main")
    lines = [f"reading_{i} = {i}" for i in range(120)]
    for i in range(45):
        lines[i * 2] = f"reading_{i * 2} = {i * 3}  # night {i}"
        (at / "src/readings.py").write_text("\n".join(lines) + "\n")
        (at / f"src/part{i % 7}.py").write_text(f"part = {i}\n")
        (at / "README.md").write_text(f"# Lantern\n\nNight {i}.\n")
        git(at, "add", "-A")
        git(at, "commit", "-q", "-m", f"Night {i}: {prose(random.Random(i), 6)}" + ("\n\n" + prose(random.Random(i), 40) if i % 4 == 0 else ""))
    for b, base in (("fix/oil", "main~3"), ("feature/a-very-long-branch-name-that-goes-on-and-on", "main~9"), ("robin/try", "main~20")):
        git(at, "checkout", "-q", "-b", b, base)
        (at / "src/oil.py").write_text(f"oil = '{b}'\n")
        git(at, "add", "-A")
        git(at, "commit", "-q", "-m", f"Work on {b}")
    git(at, "checkout", "-q", "main")
    git(at, "tag", "v2.3")
    bare = home / "projects/lantern-remote.git"
    git(home, "init", "-q", "--bare", str(bare))
    git(at, "remote", "add", "origin", str(bare))
    git(at, "push", "-q", "-u", "origin", "main~2:refs/heads/main", "fix/oil", ok=False)
    git(at, "branch", "-q", "-u", "origin/main", ok=False)
    (at / "src/readings.py").write_text("\n".join(lines[:40] + ["# a new line", "added = True"] + lines[47:]) + "\n")
    (at / "src/part1.py").unlink()
    (at / "src/new file with spaces.py").write_text("new = 1\n" * 30)
    (at / "src/part2.py").rename(at / "src/part2_moved.py")
    (at / "picture.png").write_bytes(png(320, 200, (200, 160, 90), (60, 40, 20)))
    (at / "src/part3.py").write_text("part = 'staged'\n")
    git(at, "add", "src/part3.py")
    at = home / "projects/orchard"
    at.mkdir(parents=True, exist_ok=True)
    git(at, "init", "-q", "-b", "main")
    (at / "trees.txt").write_text("apple\npear\nplum\n")
    git(at, "add", "-A")
    git(at, "commit", "-q", "-m", "Trees")
    git(at, "checkout", "-q", "-b", "cherry")
    (at / "trees.txt").write_text("apple\ncherry\nplum\n")
    git(at, "commit", "-q", "-am", "A cherry")
    git(at, "checkout", "-q", "main")
    (at / "trees.txt").write_text("apple\nquince\nplum\n")
    git(at, "commit", "-q", "-am", "A quince")
    git(at, "merge", "cherry", ok=False)


def files(home):
    for f in FOLDERS:
        d = home / "projects" / f
        d.mkdir(parents=True, exist_ok=True)
        (d / "README.md").write_text(f"# {f.capitalize()}\n\nWhat's in **{f}**.\n\n- [notes](notes.md)\n")
        (d / "notes.md").write_text(f"# Notes\n\n{prose(random.Random(f), 80)}\n")
        (d / "lamp.py").write_text(CODE["python"] + "\n")
    deep = home / "projects/atlas"
    for i in range(60):
        p = deep / f"region-{i % 6}" / f"sheet-{i % 10}"
        p.mkdir(parents=True, exist_ok=True)
        (p / f"map-{i}.ts").write_text(CODE["typescript"] + "\n")
    (deep / "a name far longer than any list has room for, with spaces, and it goes on.txt").write_text("long\n")
    (deep / "big.log").write_text("".join(f"{i} {prose(random.Random(i % 50), 10)}\n" for i in range(30000)))
    (home / "projects/clock/clock.py").write_text("import time\n\ndef now():\n    return time.time()\n")
    (home / "projects/clock/page.html").write_text("<h1>The clock</h1>\n")
    (home / "projects/clock/docs").mkdir(exist_ok=True)
    (home / "projects/clock/docs/tower.png").write_bytes(png(640, 420, (52, 101, 164), (26, 50, 90)))


def books(folder):
    """Record's notebooks."""
    folder.mkdir(parents=True, exist_ok=True)
    r = random.Random(3)
    pages = {"Home": "Recipes and shopping, for the **harbour kitchen**.\n\n- [Recipes](Recipes)\n- [the shop](https://example.com/shop)\n\n| Dish | Page |\n|---|---|\n| Bread | [Recipes:Bread](Recipes:Bread) |\n| Soup | https://example.com/soup |",
             "Recipes": "What we cook.", "Recipes:Bread": "# Bread\n\n1. Flour, water, salt\n2. Wait\n\n> It takes a night.\n\n```\n500 g flour\n350 g water\n```\n\n- [ ] buy flour\n- [x] salt",
             "Recipes:Bread:Rye": prose(r, 200), "Recipes:Soup": "Leeks.\n\n" + prose(r, 90), "A page with a title so long that no tree has the room to show the whole of it at once": prose(r, 30), "Shopping": "\n".join(f"- {prose(r, 3)}" for _ in range(80)), "Empty": ""}
    out = [{"id": "book0000001", "name": "Kitchen", "pages": pages},
           {"id": "book0000002", "name": "Harbour log", "pages": {"Home": prose(r, 60), **{f"Week {i}": "\n\n".join(prose(r, 60) for _ in range(8)) for i in range(1, 30)}}},
           {"id": "book0000003", "name": "Meetings", "pages": {"Home": "", "2026-12-01": "## Said\n\n**Robin**: is it lit?\n\n**Wren**: it is.", "2026-12-08": prose(r, 300)}}]
    (folder / "records.json").write_text(json.dumps({"records": out, "open": "book0000001"}))


DOCS = {"Home.md": "# Juniper\n\nI look after the lamps.\n\n- [How the lamps work](Lamps.md)\n- [People](People.md)\n\n## Standing orders\n\n1. Oil before dusk\n2. Tell the keeper when the wind turns\n",
        "Lamps.md": "# Lamps\n\n| Lamp | Oil | Where |\n|---|---|---|\n| North | 2 l | the wall |\n| South | 1 l | [the gate](Lamps/South.md) |\n\nThe **north** lamp goes out first.\n",
        "Lamps/South.md": "# South\n\nIt leans.\n", "Lamps/North.md": "# North\n\nOn the wall, by the steps.\n\n" + prose(random.Random(5), 160) + "\n", "People.md": "# People\n\n- Robin keeps the gate\n- Wren rows\n",
        "Old/Winter.md": "# Winter\n\nIt froze.\n", "SKILL-lighting.md": "---\nname: lighting\ndescription: How to light a lamp\n---\n\nStrike, then wait.\n"}


def fifty(c):
    """50 MB: what a chat that reads whole files all day comes to."""
    log = "\n".join(f"{i:6}\t{prose(c.r, 14)}" for i in range(220))
    for i in range(2500):
        c.user(f"Turn {i + 1}: read it again.")
        c.call("Read", {"file_path": f"{c.cwd}/log-{i}.txt"}, log)
        c.says(f"Read {i + 1}: {prose(c.r, 12)}")


def messages(c):
    """5,000 messages, the last turn with 200 calls."""
    for i in range(2499):
        c.user(f"{i + 1}. {prose(c.r, 12)}")
        c.says(f"{prose(c.r, 30)}\n\n- {prose(c.r, 8)}\n- **{prose(c.r, 3)}**" if i % 4 else f"{prose(c.r, 40)}\n\n```python\noil = {i}\n```")
    c.user("Now all of the lamps.")
    for i in range(200):
        c.call("Bash", {"command": f"lamp --check {i}", "description": f"Check lamp {i}"}, prose(c.r, 20))
    c.says("All two hundred are lit.")


def write(root, small=False, crowd=False):
    """The files of both hosts. small: a few tame chats only. crowd: with what someone who uses it all day has: 1,500 chats, a transcript of 50 MB, one of 5,000 messages."""
    CHATS.clear()
    home = root / "home"
    (home / "projects").mkdir(parents=True, exist_ok=True)
    (home / ".zshrc").write_text("PROMPT='%1~ %% '\n")
    host_id = "workshop"
    files(home)
    one = lambda name: home / "projects" / name if name else home
    projects, server = root / "claude/projects", root / "data/baude/server"
    kept = server / "sessions"
    kept.mkdir(parents=True, exist_ok=True)

    def chat(key, title, folder, age, fill, attic=False, **meta):
        base, sessions, proj = (root / "attic", root / "attic/data/baude/server/sessions", root / "attic/claude/projects") if attic else (root, kept, projects)
        cwd = (base / "home/projects" / folder) if folder else base / "home"
        cwd.mkdir(parents=True, exist_ok=True)
        sessions.mkdir(parents=True, exist_ok=True)
        sid = cid(("attic/" if attic else "") + key)
        c = Chat(cwd, sid, 0)
        fill(c)
        if not attic and key in ASKED:
            # (the ask's id is put in by `settle`, once there's a host to give it one)
            asked, about = ASKED[key]
            c.call("mcp__chat__ask_user", {"title": asked, "body": about}, json.dumps({"ask": UNGIVEN}))
        size = c.write(proj, age)
        end = {"uuid": c.last or "none", "size": size}
        unseen = meta.pop("unseen", False)
        d = {"id": sid, "cwd": str(cwd), "model": meta.pop("model", MODEL), "effort": "high", "mode": "default", "title": title, "prompt": title, "created": NOW - age - 40 * len(c.rows),
             "said": NOW - age, "options": {}, "ask_default": "deny", "written": size, "ended": end, "seen": None if unseen else end,
             "context_usage": {"totalTokens": 24000 + 900 * min(180, len(c.rows)), "maxTokens": 200000, "percentage": min(93, 12 + len(c.rows) // 2),
                               "categories": [{"name": "Messages", "tokens": 4000 + 900 * min(180, len(c.rows)), "kind": "used"}]}}
        if meta.get("spawned_by"):
            d["spawned_by"] = CHATS[meta.pop("spawned_by")]
        if meta.get("bot"):
            d["bot"] = {"name": meta.pop("bot"), "since": NOW - 30 * 86400}
        if meta.get("bot_of"):
            b = meta.pop("bot_of")
            d["bot_of"] = {"id": CHATS[b[0]], "name": b[1]}
        d.update(meta)
        (sessions / f"{sid}.json").write_text(json.dumps(d))
        return sid

    H, D = 3600, 86400
    if small:
        for i in range(6):
            chat(f"plain-{i}", f"Shelve the returns, part {i + 1}", "library", H * (i + 1), lambda c: plain(c, 3))
        (root / "attic/data/baude/server/sessions").mkdir(parents=True, exist_ok=True)
        return
    # Those at the top: what each `live` works in, and what's just been used.
    chat("clock", "Fix the slow clock", "clock", 0.2 * H, lambda c: (c.fixture("tools"), c.fixture("gallery")))
    chat("scratch", "Repaint the hands", "clock", 0.3 * H, lambda c: plain(c, 3))
    for i, name in enumerate(["Working away", "May I list the files?", "Where should they go?", "Streaming slowly", "Agents at work", "Three things in the background"]):
        chat(["working", "asking", "question", "streaming", "agents-live", "background"][i], name, ["clock", "garden", "library", "clock", "lantern", "lantern"][i], 0.4 * H + i * 60, lambda c: plain(c, 2))
    # Bots, their sub-Bots, and children four deep.
    chat("juniper", "Juniper", "garden", 0.5 * H, lambda c: plain(c, 12), bot="Juniper")
    chat("fern", "Fern", "garden", 0.6 * H, lambda c: plain(c, 5), bot="Fern", spawned_by="juniper", bot_of=("juniper", "Juniper"))
    chat("moss", "Moss", "garden", 0.7 * H, lambda c: plain(c, 4), bot="Moss", spawned_by="fern", bot_of=("fern", "Fern"))
    chat("bulbs", "Order bulbs for spring", "garden", 0.8 * H, lambda c: plain(c, 3), spawned_by="moss", bot_of=("moss", "Moss"))
    chat("bulbs-deep", "Compare the two catalogues", "garden", 0.9 * H, lambda c: plain(c, 2), spawned_by="bulbs", bot_of=("moss", "Moss"))
    for i, t in enumerate(["Water the seedlings", "Ask about the frost", "A child with a title that goes on far past the end of any left bar there is"]):
        chat(f"juniper-{i}", t, "garden", H + i * 300, lambda c: plain(c, 2), spawned_by="juniper", bot_of=("juniper", "Juniper"), unseen=i == 1)
    for i, b in enumerate(["Sorrel", "Bracken", "Édith Ó Néill", "木村"]):
        chat(f"bot-{i}", b, FOLDERS[i + 3], (2 + i) * H, lambda c: plain(c, 6), bot=b, unseen=i == 0)
    chat("shelves", "Count the shelves", "library", 1.1 * H, lambda c: plain(c, 3))
    chat("shelves-1", "Count the top shelf", "library", 1.2 * H, lambda c: plain(c, 2), spawned_by="shelves")
    chat("shelves-2", "Count the books on it", "library", 1.3 * H, lambda c: plain(c, 2), spawned_by="shelves-1")
    # The rough ones.
    bot, other = CHATS["juniper"], CHATS["bulbs"]
    for i, (key, title, folder, fill) in enumerate([
            ("tall", "Messages taller than the window", "lantern", tall), ("tables", "Forty columns, three hundred rows", "weather", tables), ("code", "The lamp in every language", "lantern", code),
            ("pictures", "Three hundred pictures", "harbour", lambda c: pictures(c, home)), ("tools", "One of every tool", "lantern", tools),
            ("voices", "Who said what", "harbour", lambda c: voices(c, host_id, bot, other)), ("scripts", "漢字, عربي, 🏮 and broken Markdown", "post", scripts),
            ("helpers", "Others asked to help", "harbour", lambda c: helpers(c, CHATS)),
            ("agents", "Four of them looking", "harbour", lambda c: agents(c, projects)), ("long", "Ten thousand turns", "atlas", lambda c: many(c, 10000)), ("compacted", "Compacted, then stopped", "harbour", lambda c: (c.fixture("compaction"), c.fixture("compaction-lone")))]):
        chat(key, title, folder, 1.4 * H + i * 600, fill)
    # States a chat's left in.
    failed = lambda c: (plain(c, 2), c.user("And now?"), c.blocks({"type": "text", "text": "API Error: 500 {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"Internal server error\"}}"}, isApiErrorMessage=True))
    chat("failed", "It failed last night", "post", 5 * H, failed, unseen=True)
    chat("limited", "Stopped by a limit", "post", 5.1 * H, lambda c: (plain(c, 2), c.user("Go on"), c.blocks({"type": "text", "text": "You've hit your 5-hour limit · resets 3:20pm (Europe/Dublin)"}, isApiErrorMessage=True)))
    chat("cut", "Cut off as the host stopped", "post", 5.2 * H, lambda c: (plain(c, 2), c.user("Read all of it"), c.call("Bash", {"command": "make all"}, None)), cut=NOW - 5.2 * H)
    chat("resuming", "Goes on when the limit resets", "post", 5.3 * H, lambda c: (plain(c, 2), c.user("And the rest"), c.blocks({"type": "text", "text": "You've hit your 5-hour limit · resets 3:20pm (Europe/Dublin)"}, isApiErrorMessage=True)))
    chat("draft", "Half a message written", "post", 5.3 * H, lambda c: plain(c, 2), composer={"text": "Before you light it,\nask Robin", "rev": 3, "epoch": 0, "at": NOW - 5 * H})
    chat("queued", "Two messages waiting", "post", 5.4 * H, lambda c: plain(c, 2))
    chat("held", "A message held for it", "post", 5.5 * H, lambda c: plain(c, 2), held=[{"id": "h1", "text": "<baude-sender kind=\"subagent\" name=\"Read the log\">A message from Read the log, not from your user</baude-sender>\n\nThe log's read: it went out at three.", "shown": "It went out at three.", "sender": {"kind": "subagent", "name": "Read the log"}, "at": NOW - 5 * H}])
    chat("resumes", "Waiting for its limit", "post", 5.55 * H, lambda c: plain(c, 2), resume_at=float(int(NOW) + 5 * H))
    chat("named", "Files by their names", "clock", 5.57 * H, named)
    chat("published", "Pages it published", "clock", 5.575 * H, published)
    chat("made", "Pictures, films and sounds by name", "clock", 5.58 * H, lambda c: drawn(c, home))
    if os.environ.get("BAUDE_BUTTER"):
        # Our own copy of the prepared rig only. Every file here lives in it.
        media = home / "projects/clock/reel"
        media.mkdir(exist_ok=True)
        for name in ("film.mp4", "moving.gif", "huge.png", "broken.png"):
            shutil.copyfile(home / "projects/harbour/pictures" / name, media/name)
        shutil.copyfile(home / "projects/clock/made/bell.wav", media/"bell.wav")
        for i in range(24):
            w, h = ((480, 300), (240, 450), (720, 230))[i%3]
            (media/f"{i}.png").write_bytes(png(w, h, (i*9, 120, 200), (80, 90, 110), 12))

        def bench(c, kind):
            # A wide desktop wraps less. Leave room for the full 8000-point fast sweep.
            for i in range(128 if kind == "text" else 72):
                c.user(f"Harbour study {i+1}")
                if kind in ("text", "mixed"):
                    c.says(prose(c.r, 55))
                if kind == "mixed":
                    c.call("Read", {"file_path": "clock.txt"}, f"Frame {i}")
                    c.says(f"```python\nangle = {i} * 6\n```\n\n| Hand | Angle |\n|---|---|\n| Minute | {6*i} |")
                if kind in ("pictures", "mixed"):
                    if i%4 == 2:
                        c.pictures("Three views", [(media/f"{j%24}.png").read_bytes() for j in range(i,i+3)])
                    name = {0:"huge.png", 2:"missing.png", 4:"broken.png"}.get(i%8, f"{i%24}.png")
                    c.says(f"![Plate {i}](reel/{name})")
                if kind in ("media", "mixed"):
                    c.says(f"![Clock {i}](reel/film.mp4)\n\n![Motion {i}](reel/moving.gif)\n\nBell {i}: reel/bell.wav")

        for i, kind in enumerate(("text","pictures","media","mixed")):
            chat("bench-"+kind, "Harbour "+kind, "clock", (0.10+i*0.01)*H, lambda c: bench(c,kind))
    chat("linked", "Eighty plates by name", "clock", 5.585 * H, lambda c: linked(c, home))
    chat("together", "Lanterns for the festival", "harbour", 4.5 * H, together)
    chat("sams", "The light turns slowly", "lantern", 4.6 * H, sams)
    chat("empty", "Nothing said yet", "post", 5.6 * H, lambda c: None)
    chat("one-word", "Hi", "", 5.7 * H, lambda c: c.user("Hi").says("Hello."))
    # Groups, archived, and the rest, up to 150 or so.
    for g, (group, n) in enumerate((("Release 2.4", 7), ("Night shift", 5), ("A group whose name is much too long for it", 3))):
        for i in range(n):
            chat(f"group-{g}-{i}", f"{prose(random.Random(g * 100 + i), 4 + i).rstrip('.')}", FOLDERS[(g * 3 + i) % 10], (6 + g * 4 + i) * H, lambda c: plain(c, 1 + i % 4), group=group, unseen=i == 2)
    for i in range(16):
        chat(f"archived-{i}", f"Archived: {prose(random.Random(900 + i), 4).rstrip('.')}", FOLDERS[i % 10], (20 + i) * D, lambda c: plain(c, 2), archived=True)
    titles = ["Why does the lamp go out", "Rewrite the timetable", "Tide tables for March", "The gate squeaks", "Move the post earlier", "Read the old log", "What the keeper said", "Spare wicks", "Paint, and what colour", "A map of the wall", "Rota", "Glass for the south lamp"]
    for i in range(84):
        r = random.Random(i)
        chat(f"rest-{i}", titles[i % 12] + (f", part {i // 12 + 1}" if i >= 12 else ""), FOLDERS[r.randrange(10)], D * 0.4 + i * 0.35 * D, lambda c: plain(c, r.randint(1, 14)), unseen=i in (3, 17, 40), model=["claude-opus-5-6", "claude-sonnet-5-5", "claude-haiku-4-5"][i % 3])
    if os.environ.get("BAUDE_BUTTER"):
        for i in range(260):
            chat(f"light-{i}", f"{titles[i%12]}, watch {i+1}", f"station-{i%31+1}", (1+i*.12)*H,
                 lambda c: plain(c, 1), attic=i%4==3, unseen=i%5==1,
                 group=f"Watch {i%9+1}" if i%3==0 else None)
        for i in range(6):
            name = f"Beacon {i+1}"
            sid = chat(f"beacon-{i}", name, "clock", (2+i)*H, lambda c: plain(c, 1), bot=name, unseen=i%2==0)
            folder = server / "bots" / sid
            folder.mkdir(parents=True, exist_ok=True)
            (folder/"picture").write_bytes(png(256,256,(50+i*30,110,140),(140,180,80),16))
    if crowd:
        chat("fifty", "Fifty megabytes of it", "atlas", 0.35 * D, fifty)
        chat("messages", "Five thousand messages", "atlas", 0.36 * D, messages)
        for i in range(1500 - len(CHATS)):
            r = random.Random(5000 + i)
            chat(f"crowd-{i}", f"{titles[r.randrange(12)]}, {prose(r, 2).rstrip('.')} {i}", FOLDERS[r.randrange(10)], (0.5 + i * 0.05) * D, lambda c: plain(c, 1 + i % 3), group=f"Shift {i % 12 + 1}" if i % 5 == 0 else None)
    repos(home)
    books(home / "Library/Application Support/Record")
    for key, colour in (("juniper", (90, 160, 90)), ("bot-0", (170, 90, 60))):
        d = server / "bots" / CHATS[key]
        d.mkdir(parents=True, exist_ok=True)
        (d / "picture").write_bytes(png(256, 256, colour, tuple(v // 3 for v in colour), 32))
    for path, text in DOCS.items():
        p = server / "bots" / CHATS["juniper"] / "docs" / path
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    # The second host.
    for i in range(26):
        r = random.Random(500 + i)
        chat(f"rest-{i}", f"{titles[(i * 5) % 12]}, upstairs {i + 1}", FOLDERS[r.randrange(10)], (0.35 + i * 1.7) * H, lambda c: plain(c, r.randint(1, 8)), attic=True, unseen=i == 4)
    chat("willow", "Willow", "garden", 0.25 * H, lambda c: plain(c, 6), attic=True, bot="Willow")
    chat("willow-1", "Sweep the attic stairs", "garden", 0.3 * H, lambda c: plain(c, 2), attic=True, spawned_by="attic/willow", bot_of=("attic/willow", "Willow"))
    chat("scratch", "Mend the attic window", "clock", 0.28 * H, lambda c: plain(c, 3), attic=True)
    chat("long", "Four hundred turns upstairs", "atlas", 0.5 * H, lambda c: many(c, 400), attic=True)
    chat("tall", "Tall ones upstairs", "atlas", 0.6 * H, tall, attic=True)


# What chats asked the person with their own tool: the call's in the transcript, the ask in the Inbox.
ASKED = {"clock": ("Light it an hour early?", "The boats come at **five** on Sundays.\n\nShall I light it at four?"), "shelves": ("What shall the sign say?", "There's room for about six words.")}
if os.environ.get("BAUDE_BUTTER"):
    ASKED["bench-pictures"] = ("Two plates", "![Landscape](0.png) ![Portrait](1.png)")
    for kind in ("media","mixed"):
        ASKED["bench-"+kind] = ("Compare these clips", "![Film](film.mp4)\n\n![Loop](moving.gif)")
UNGIVEN = "?" * 60


TASK = """import baudetask, time
baudetask.say("Looking at the lamps")
for lamp in ("north", "south"):
    print(lamp, "lit")
"""


def settle(hosts, root, crowd=False):
    """Once, for the template: what the running host itself makes."""
    w, ids = hosts["workshop"], CHATS
    pic = lambda *a: base64.b64encode(png(*a)).decode()
    blue, amber = pic(320, 200, (52, 101, 164), (26, 50, 90)), pic(320, 200, (245, 190, 70), (200, 110, 30))
    asks = {}

    def ask(key, chat, title, body, buttons=(), **more):
        with w.as_(ids[chat]) as h:
            asks[key] = h.ask("inbox_raise", session=ids[chat], title=title, body=body, buttons=[b if isinstance(b, dict) else {"label": b} for b in buttons], **more)["ask"]
        if chat in ASKED:
            for f in (root / "claude/projects").glob(f"*/{ids[chat]}.jsonl"):
                was, text = f.stat(), f.read_text()
                f.write_text(text.replace(UNGIVEN + '\\"', asks[key] + '\\"' + " " * (len(UNGIVEN) - len(asks[key]))))
                os.utime(f, (was.st_atime, was.st_mtime))

    if os.environ.get("BAUDE_BUTTER"):
        reel = root / "home/projects/clock/reel"
        for kind in ("media", "mixed", "pictures"):
            names = ("0.png", "1.png") if kind=="pictures" else ("film.mp4", "moving.gif")
            key = "bench-"+kind
            ask(key, key, *ASKED[key], ["Keep"], pictures=[
                {"name": name, "data": base64.b64encode((reel/name).read_bytes()).decode()} for name in names])
    ask("plain", "clock", *ASKED["clock"], ["Yes, at four", "No"])
    ask("words", "shelves", *ASKED["shelves"], ["Leave it blank"])
    ask("long", "juniper", "Release notes for 2.4", "The notes are drafted. A few things to settle:\n\n" + "\n".join(f"{i}. **{t}.** {prose(random.Random(i), 40)}" for i, t in enumerate(["Headline", "Settings", "Known faults", "Thanks", "Pictures", "Upgrades", "Date", "Price"], 1)) + "\n\nPick a headline, or say what to change.",
        [{"label": "Faster sync", "style": "primary"}, "Offline first", {"label": "Neither", "style": "red"}])
    ask("pictures", "fern", "Which poster for the launch?", "Two of them:\n\n![The blue one](blue.png)\n\n| Blue | Amber |\n|---|---|\n| ![b](blue.png) | ![a](amber.png) |", [{"label": "Blue", "picture": "blue.png"}, {"label": "Amber", "picture": "amber.png"}],
        pictures=[{"name": "blue.png", "data": blue}, {"name": "amber.png", "data": amber}, {"name": "sketch.png", "data": pic(200, 320, (120, 180, 120), (40, 90, 60))}])
    ask("form", "moss", "Settings for the nightly build", "Choose, then build.", ["Build", "Cancel"], form=[{"name": "tests", "label": "Run the tests", "type": "bool", "default": True}, {"name": "target", "label": "Where", "type": "choice", "choices": ["Harbour", "Gate", "Wall"]},
        {"name": "jobs", "label": "Workers", "type": "number", "default": 2}, {"name": "notes", "label": "Notes", "type": "text"}])
    ask("colours", "bot-1", "Every colour of button", "One of each.", [{"label": s.capitalize(), "style": s} for s in ("primary", "secondary", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate")])
    ask("versions", "bot-0", "The door's colour", "Green?", ["Green", "Red"])
    with w.as_(ids["bot-0"]) as h:
        h.ask("inbox_revise", ask=asks["versions"], body="Not green after all: **blue**, as the gate is.", buttons=[{"label": "Blue"}, {"label": "Red"}])
        h.ask("inbox_revise", ask=asks["versions"], title="The door's colour, once more", body="Blue, or the red that was there?\n\n```\nblue  #1a5fb4\nred   #a51d2d\n```", buttons=[{"label": "Blue"}, {"label": "Red"}, {"label": "Leave it"}])
    for i in range(9):
        ask(f"more-{i}", f"rest-{i}", f"{prose(random.Random(70 + i), 5 + i * 2).rstrip('.')}?", prose(random.Random(80 + i), 15 + i * 25), ["Yes", "No"])
    for i in range(45 if crowd else 0):
        ask(f"crowd-{i}", f"crowd-{i}", f"{prose(random.Random(170 + i), 5 + i % 9).rstrip('.')}?", prose(random.Random(180 + i), 15 + i * 9 % 200), ["Yes", "No"])
    for i in range(5):
        ask(f"dismissed-{i}", f"rest-{20 + i}", f"An old question, number {i + 1}", prose(random.Random(i), 30), ["Yes", "No"])
        w.ask("inbox_dismiss", ask=asks[f"dismissed-{i}"], quiet=True)
    with hosts["attic"].as_(ids["attic/willow"]) as h:
        asks["attic"] = h.ask("inbox_raise", session=ids["attic/willow"], title="Open the attic window?", body="It's warm up here.", buttons=[{"label": "Open it"}, {"label": "Leave it"}])["ask"]
    # Juniper's pages: read once, then changed.
    docs = root / "data/baude/server/bots/Juniper/docs"  # (its host's name for it, once it's running)
    seen = {p: w.ask("bot_docs", session=ids["juniper"], action="read", path=p, review=True) for p in DOCS}
    (docs.parent / "docs.seen.json").write_text(json.dumps({p: t for p, t in DOCS.items() if p != "Home.md"}))
    (docs.parent / "memory.seen.md").write_text(DOCS["Home.md"].replace("2. Tell the keeper when the wind turns\n", ""))
    (docs / "Lamps.md").write_text(DOCS["Lamps.md"].replace("| South | 1 l |", "| South | 3 l |").replace("goes out first.", "goes out last, now it's been mended.\n\n## Since then\n\nBoth stayed lit all week."))
    (docs / "Wicks.md").write_text("# Wicks\n\nNew: cotton, a hand long.\n")
    (docs / "Old/Winter.md").unlink()
    # Tasks and their runs.
    for i, (tid, name, script, trigger) in enumerate((("nightly", "Nightly check", TASK, [{"id": "t1", "kind": "schedule", "at": "03:00"}]), ("hourly", "Count the oil", TASK + "raise SystemExit('no oil')\n", [{"id": "t1", "kind": "schedule", "every": 60}]),
                                                    ("form", "Order oil", TASK, None), ("push", "When the notes change", TASK, [{"id": "t1", "kind": "git_push", "repo": str(root / "home/projects/lantern"), "branch": "main"}]))):
        w.ask("tasks", session=ids["juniper"], set={"id": tid, "name": name, "runtime": "python", "script": script, **({"triggers": trigger, "paused": True} if trigger else {}),
              **({"form": [{"name": "litres", "label": "Litres", "type": "number", "default": 2}, {"name": "kind", "label": "Kind", "type": "choice", "choices": ["Lamp", "Olive"]}]} if tid == "form" else {})})
        if tid in ("nightly", "hourly"):
            w.ask("run_task", session=ids["juniper"], id=tid)
    # A subscription that's run out, and the chat that was on it.
    w.ask("accounts", what="add", provider="claude", name="Harbour", token="sk-ant-oat01-made-up-for-the-tests")
    account = next(a["id"] for a in w.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
    w.ask("accounts", what="auto_resume", id=account, on=True)
    return {"asks": asks, "account": account}


def rest(root, made):
    """With the hosts stopped again: what they'd only read as they start."""
    server = root / "data/baude/server"
    week = {"percent": 61.0, "resets": NOW + 3 * 86400, "seen": NOW}
    (server / "usage_seen.json").write_text(json.dumps({made["account"]: {"five_hour": {"percent": 100.0, "resets": NOW + 40 * 86400, "seen": NOW}, "seven_day": week}}))
    for key, more in (("limited", {}), ("resuming", {"resume_at": NOW + 2 * 86400})):
        p = server / "sessions" / f"{CHATS[key]}.json"
        d = json.loads(p.read_text())
        d.update(profiles={"claude": made["account"]}, account_picked=True, **more)
        p.write_text(json.dumps(d))


# What's to be going on as someone opens the app: chat key -> what it's told.
LIVE = {"working": "Go on through the night. WORK 3000", "queued": "Look at every lamp. WORK 3000", "asking": "What's in the folder? ASK", "question": "Where should they go? QUESTION", "streaming": "Tell me slowly. SLOW 30000"}


def live(hosts, ids):
    w = hosts["workshop"]
    for key, text in LIVE.items():
        w.ask("input", session=ids[key], msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": text}})
    waiting = ["Then the south lamp", prose(random.Random(1), 60)]
    w.ask("queue", session=ids["queued"], add=[{"id": str(uuid.uuid4()), "text": t, "content": t} for t in waiting])
