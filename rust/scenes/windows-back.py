"""windows-back.sh's: the windows its apps start with, the mouse and keys of each case, and what's compared."""
import json
import sys
from pathlib import Path

TEA = "\n\n".join(f"{n}. Steep the leaves for {n} minutes, then taste" for n in range(1, 41))


def write(path, value):
    Path(path).write_text(json.dumps(value))


def record(state, records, chat, bot, case):
    chat = str(Path(chat).resolve())
    pages = {"Home": "Green tea", "Bread": "Rye and wheat", "Tea": TEA}
    write(records, {
        "records": [{"id": "scene0000001", "name": "Kitchen", "pages": pages, "open": ["Tea", "Bread"], "page": "Bread"},
                    {"id": "scene0000002", "name": "Garden", "pages": {"Home": "Tomatoes"}}],
        "open": "scene0000001", "chats": [{"path": chat, "title": "Login", "cwd": ""}],
    })
    write(state, {
        "size": [1250, 800], "position": [60, 50], "maximized": False, "host": "here", "notebook": "scene0000001",
        "tabs": [{"page": {"page": "Tea", "caret": 12, "blank": False}}, {"chat": {"path": chat}}, {"page": {"page": "Bread", "caret": 3, "blank": False}}],
        "shown": 0, "page_scroll": -240.0, "side": True, "panel": {"open": True, "page": "meta", "width": 420.0},
        "keys": "meta", "meta": {"draft": {"text": "Which tea is best?", "passages": {} if bot else {"picks": ["Steep the leaves"], "page": "Tea"}},
                                 "caret": 9, "unsent": [{"text": "And with milk?", "notebook": "scene0000001"}],
                                 "forms": [{"id": "f1", "name": "new_notebook", "values": {"host": "here", "name": "Cellar"}}] if case == "without" else []},
        **({"notebook": bot, "tabs": [{"chat": {"path": chat}}, {"page": {"page": "Home", "caret": 0, "blank": True}}], "shown": 1,
            "page_scroll": 0.0} if bot else {}),
        **({"keys": "page"} if case == "late" else {}),
    })


def baude(state, folder, first, second):
    window = {"cwd": folder, "panel": False}
    write(state, {"windows": [
        {**window, "session": first, "size": [1250, 800], "position": [60, 50], "panel": True},
        {**window, "session": second, "size": [940, 620], "position": [220, 140]},
    ], "drafts": []})


TYPED = " or pot"
LATE = " or a cup"
META = "1050:764"


def pointer(app, case):
    """The first start's, then the second's (and record-late's third; windows of 1250 by 800)."""
    menu, restart, font, button = {
        "baude": ("1229:23", "1000:686", "950:442", "856:446"),
        "record": ("1227:23", "1018:752", "950:493", "856:497"),
    }[app]
    click = "left@{} up wait={}".format
    # (the usage row it reads as it opens moves what's under it)
    again = f"{click(menu, 1500)} {click(restart, 1500)}"
    # (a font of the list that lies over the row below's own drop-down)
    if case == "late":
        alone = again.replace(restart, "1018:687")
        print(alone, alone, f"{click(META, 300)} type={TYPED.replace(' ', '+')} wait=12000 type={LATE.replace(' ', '+')} wait=500 {again}", sep="\n")
        return
    first = again if case in ("menu", "meta", "bot") else " ".join([
        "key=cmd-, wait=1000", click(font, 300), click("950:536", 500), click(button, 1500)])
    pressed = {"update": click("745:470", 1500), "without": click("504:470", 1500)}.get(case, "")
    said = "key=cmd-enter wait=6000 type=Sencha? wait=500 " if case == "meta" else ""
    print(f"type={TYPED.replace(' ', '+')} wait=1000 {said}{first} {pressed}")
    print(again)


def check(name, out, here):
    app, case = name.split("-")
    handed = []
    for n in range(4 if case == "late" else 3):
        file = Path(out, f"{name}-{n}.json")
        if not file.is_file():
            sys.exit(f"{name}: NOT OK: it didn't restart {'at all' if n == 1 else 'again'}")
        handed.append(json.loads(file.read_text()))
    was, first, second = handed[:3]
    wrong = []

    def same(what, a, b):
        if a != b:
            wrong.append(f"{what} was {json.dumps(a)}, then {json.dumps(b)}")

    if app == "baude":
        same("how many windows", len(was["windows"]), len(first["windows"]))
        for n, (a, b) in enumerate(zip(was["windows"], first["windows"])):
            for key in a:
                same(f"window {n + 1}'s {key}", a[key], b.get(key))
        same("what every window was handed", first["windows"], second["windows"])
        same("the drafts", first["drafts"], second["drafts"])
        if not any(TYPED.strip() in text for _, text in first["drafts"]):
            wrong.append(f"what was typed isn't among the drafts: {first['drafts']}")
        said = f"{len(first['windows'])} windows"
    elif case == "late":
        # (what was typed before its host answered and after, in Meta's box, none of it in the page)
        third = handed[3]
        asked, typed = third["meta"]["draft"]["text"], TYPED + LATE
        if typed not in asked or asked.replace(typed, "", 1) != was["meta"]["draft"]["text"]:
            wrong.append(f"Meta's box was {was['meta']['draft']['text']!r}, and with {typed!r} typed is {asked!r}")
        same("what has the keys", "meta", third.pop("keys"))
        same("the first start's window", {k: v for k, v in was.items() if k != "meta"}, {k: first.get(k) for k in was if k != "meta"})
        same("the window", first, second)
        for key in third:
            if key != "meta":
                same(f"with its host there again, {key}", second[key], third[key])
        said = f"{len(third['tabs'])} tabs, Meta's box \"{asked}\""
    else:
        meta = was.pop("meta")
        at = meta["caret"]
        text = meta["draft"]["text"][:at] + TYPED + meta["draft"]["text"][at:]
        if case == "meta":
            text, at = "Sencha?", len("Sencha?") - len(TYPED)
            if not first["meta"]["chat"]:
                wrong.append("Meta's conversation wasn't kept")
        elif was["notebook"] == "scene0000001":
            same("what's quoted", meta["draft"]["passages"]["picks"], first["meta"]["draft"]["passages"]["picks"])
        same("what wasn't sent", [d["text"] for d in meta["unsent"]], [d["text"] for d in first["meta"]["unsent"]])
        same("Meta's forms", meta["forms"], first["meta"]["forms"])
        same("Meta's box", text, first["meta"]["draft"]["text"])
        same("its caret", at + len(TYPED), first["meta"]["caret"])
        for key in was:
            same(key, was[key], first.get(key))
        same("the window", first, second)
        said = f"{len(first['tabs'])} tabs, Meta's box \"{first['meta']['draft']['text']}\""
    settings = json.loads(Path(here, "config/baude/settings.json").read_text())
    if case in ("font", "update", "without"):
        same("the code font", "Fira Code", settings.get("code_font"))
    version = {"update": "1002"}.get(case, "1001")
    log = Path(out, f"{name}.log").read_text()
    if f"/gpui/{version}/" not in next((line for line in log.splitlines() if line.startswith("restart 1:")), ""):
        wrong.append(f"it didn't restart onto {version}")
    if not Path(out, f"{name}.png").is_file():
        wrong.append("it wasn't up after the second restart")
    print(f"{name}: " + (f"NOT OK: {'; '.join(wrong)}" if wrong else f"ok: {'three times' if case == 'late' else 'twice'} onto itself, {said} as before"))
    sys.exit(bool(wrong))


if __name__ == "__main__":
    globals()[sys.argv[1]](*sys.argv[2:])
