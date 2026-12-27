"""The side panel's Tasks: a Bot's scripts, run by hand and on a clock, read as they run."""
from checks import *

SAYS = "import baudetask\nbaudetask.say('Looked at **both** lamps')\n"


def bot(p):
    """A Bot of this check's own, made of an idle chat; its session."""
    p.spare()
    me = p.rig.ids[p.key_of_chat]
    p.of = f"Keeper {me[:6]}"
    p.rig.host().ask("bot", session=me, bot={"name": p.of})
    return me


def made(p, script=SAYS, **more):
    """A task of the Bot's with a name of its own, made on its host."""
    name = p.fresh("Lamps")
    p.rig.host().ask("tasks", session=p.rig.ids[p.key_of_chat], set={"id": name.lower().replace(" ", "-"), "name": name, "runtime": "python", "script": script, **more})
    return name


def ran(p, name, s=15, **more):
    """It's run, to its end."""
    h, me, tid = p.rig.host(), p.rig.ids[p.key_of_chat], name.lower().replace(" ", "-")
    run = h.ask("run_task", session=me, id=tid, **more)["run"]
    end = time.time() + s * rigs.longer()
    while h.ask("task_run", session=me, run=run["id"])["run"]["status"] in ("running", "asking"):
        if time.time() > end:
            raise Wrong(f"{name} is still running")
        time.sleep(0.1)
    return run["id"]


def tasks(p):
    """The Bot's Tasks in the side panel; where they are."""
    p.go_to(p.of)
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 2)
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    p.press(p.need("Tasks", inside=Rect(x, 0, 2000, 130)))
    p.rest(0.4)
    return Rect(x, 100, p.now.size[0] - x, p.now.size[1] - 100)


def beside(f, at, what, words):
    """Its row's control of that name."""
    row = f.find(words, kind="text", inside=at)
    return row and next((c for c in f.controls if what in tidy(c.name + " " + str(c.value)) and c.seen.meets(at) and abs(c.rect.cy - row.rect.cy) < 14), None)


def opened(p, at, name):
    """A task's page, from the list."""
    p.press(p.need(name, kind="text", inside=at))
    p.until(lambda f: f.has("Triggers", at) and f.has("Runs", at), "the task's page", 4)
    p.settle(0.2, 2)


def back(p, at):
    """To the list, from a run's page by way of its task's."""
    p.press(min((c for c in p.now.controls if c.seen.meets(at) and c.rect.y > at.y and c.rect.w < 60), key=lambda c: (round(c.rect.y / 20), c.rect.x)).rect)
    p.until(lambda f: f.has("Triggers", at), "its task's page", 3)
    p.settle(0.2, 2)
    p.press(next(c for c in p.now.controls if c.role == "button" and "Tasks" in c.name + str(c.value) and c.rect.y > at.y).rect)
    p.until(lambda f: not f.has("Triggers", at) and f.has("Finished", at), "the list", 3)
    p.settle(0.2, 2)


@check("3-71", ways=(DARK, LIGHT_NARROW), s=60, web=True)
def run_by_hand(p):
    "Run starts one at once with a spinner, then says how it ended and when; a schedule says when it's next due"
    bot(p)
    name = made(p, "import baudetask, time\nbaudetask.say('Off I go')\ntime.sleep(3)\n", triggers=[{"id": "t1", "kind": "schedule", "every": 60}])
    at = tasks(p)
    p.need(name, kind="text", inside=at)
    p.press(beside(p.now, at, "Run", name).rect)
    p.until(lambda f: beside(f, at, ": running", name), "a spinner on its row", 1.5)
    opened(p, at, name)
    p.until(lambda f: buttons_of(f, at, ": running"), "its run, going", 2)
    p.until(lambda f: re.search(r"every hour.*next", f.words(at), re.S), "when it's next due", 3)
    w = p.watch()
    done = p.until(lambda f: buttons_of(f, at, ": done"), "it done", 8)
    expect(not buttons_of(p.now, at, ": running"), "it spins on")
    w.stop().still("Runs", inside=at, kind="text")
    p.press(done[0].rect)
    p.until(lambda f: any(int(n) >= 3 for n in re.findall(r"\b(\d+)s\b", f.words(at))) and f.has("Off I go", at), "how long it took, in its log", 3)


@check("3-72", ways=(DARK, LIGHT), s=60, web=True)
def running_with_inputs(p):
    "The form to run a task: a switch, a number, a choice; letters turn the number red and Run off; Return runs it"
    bot(p)
    name = made(p, "import baudetask\nbaudetask.say('Took ' + str(baudetask.inputs['litres']) + ' of ' + baudetask.inputs['kind'])\n",
                form=[{"name": "clean", "label": "Clean the glass first, if there's still light to do it by", "type": "bool"}, {"name": "litres", "label": "Litres", "type": "number", "default": 2},
                      {"name": "kind", "label": "Kind", "type": "choice", "choices": ["Lamp", "Olive"]}])
    at = tasks(p)
    p.need(name, kind="text", inside=at)
    p.press(beside(p.now, at, "Run", name).rect)
    p.show("Litres", 3)
    p.settle(0.2, 2)
    expect(p.now.has("still light to do it by"), "its long label is cut")
    whole = Rect(0, 0, *p.now.size)
    label = p.need("Litres", kind="text")
    p.press(next(c for c in p.now.controls if c.role == "field" and abs(c.rect.cy - label.rect.cy) < 30 and c.rect.x > label.rect.x).rect)
    p.key("cmd+a")
    p.type("two")
    p.rest(0.3)
    p.key("enter")
    p.rest(0.4)
    expect(p.now.has("Litres"), "it ran with letters for a number")
    p.key("cmd+a")
    p.type("7")
    p.key("enter")
    p.until(lambda f: beside(f, at, ": done", name), "it run", 8)
    p.press(max((l for l in p.now.lines if name in l.text and l.seen.meets(at)), key=lambda l: l.rect.y).rect)
    p.until(lambda f: f.has("Took 7", at), "its run with what was typed", 4)


@check("3-73", ways=(DARK,), s=60, web=True)
def told_as_flipped(p):
    "Notify is kept as it's flipped, and Change holds only the name"
    me = bot(p)
    name = made(p)
    tid = name.lower().replace(" ", "-")
    at = tasks(p)
    opened(p, at, name)
    p.press(beside(p.now, at, "Notify on failure", "Notify on failure").rect)
    end = time.time() + 4 * rigs.longer()
    while next(t for t in p.rig.host().ask("tasks", session=me)["tasks"] if t["id"] == tid).get("notify_failure") is not False:
        expect(time.time() < end, "the host never heard of it")
        time.sleep(0.1)
    p.press(p.need("Change", inside=at))
    p.rest(0.4)
    boxes = [c for c in p.now.controls if c.role == "field" and name in str(c.value)]
    expect(boxes, "Change has no box with its name")
    p.key("cmd+a")
    renamed = p.fresh("Oil")  # The title beside the three buttons truncates long names.
    p.type(renamed)
    p.key("enter")
    p.until(lambda f: f.has(renamed, at) and not any(c.role == "field" and renamed in str(c.value) for c in f.controls), "its new name on its page", 4)
    p.press(p.need("Tasks", inside=at))
    p.until(lambda f: f.has(renamed, at) and not f.has("Triggers", at), "its new name in the list", 4)


@check("3-74", "3-75", ways=(DARK,), s=60, web=True)
def rows_and_past_runs(p):
    "Rows are as tall as the app's other lists; a past run's only opens its log"
    bot(p)
    name = made(p, triggers=[{"id": "t1", "kind": "schedule", "every": 60}, {"id": "t2", "kind": "schedule", "at": "09:00"}])
    for _ in range(3):
        ran(p, name)
    at = tasks(p)
    names = [l.rect.y for l in p.now.lines if l.seen.meets(at) and re.match(r"Lamps \d", tidy(l.text))]
    opened(p, at, name)
    f = p.until(lambda f: len(re.findall(r"\d?\d:\d\d", f.words(at))) >= 4 and f, "its runs", 5)
    a, b = p.see("every hour", 5, kind="text", inside=at), p.see("every day a", 5, kind="text", inside=at)
    expect(b.rect.y - a.rect.y >= 36, f"triggers are {b.rect.y - a.rect.y:.0f} apart")
    under = f.find("Runs", kind="text", inside=at).rect.bottom
    runs = sorted(l.rect.y for l in f.lines if l.seen.meets(at) and l.rect.y > under and re.search(r"\d?\d:\d\d", l.text))
    expect(len(runs) >= 3, f"its page lists {len(runs)} runs of 3")
    expect(all(y - x >= 36 for x, y in zip(runs, runs[1:])), f"runs are at {runs}")
    expect(not any("Run" == tidy(c.name) and c.rect.y > under for c in f.controls if c.seen.meets(at)), "a past run has a play button")
    p.press((at.x + at.w / 2, runs[0] + 8))
    p.until(lambda f: f.has("lamps", at) and not f.has("Triggers", at), "its log", 3)


@check("3-76", ways=(DARK,), s=60, web=True)
def long_lines(p):
    "A log's long line wraps, or runs off to the right and is scrolled to, and the choice is kept for the next run"
    bot(p)
    one = made(p, "print('begin ' + 'wick ' * 100 + 'end')\n")
    two = made(p, "print('start ' + 'tallow ' * 90 + 'stop')\n")
    ran(p, one), ran(p, two)
    at = tasks(p)
    over = lambda name: next(l.rect for l in reversed(p.now.lines) if name in l.text and l.seen.meets(at))
    p.press(over(one))
    p.until(lambda f: f.has("begin", at), "its log", 4)
    p.settle(0.2, 2)
    wrapped = lambda word: len({round(l.rect.y) for l in p.now.lines if word in l.text and l.seen.meets(at)})
    p.until(lambda f: wrapped("wick") > 5, "its line wrapped, as it is till one says otherwise", 2)
    expect(all(l.rect.right <= at.right for l in p.now.lines if "wick" in l.text and l.seen.meets(at)), "a wrapped line runs past the page")
    p.press(p.need("Wrap long lines", inside=at))
    p.until(lambda f: wrapped("wick") == 1, "it on one line", 2)
    line = next(l for l in p.now.lines if "wick" in l.text and l.seen.meets(at))
    p.scroll((at.x + 60, line.rect.cy), 0, dx=9000)
    p.until(lambda f: any("end" in l.text and l.seen.meets(at) and l.rect.right <= at.right for l in f.lines), "its end, scrolled to", 3)
    back(p, at)
    p.press(over(two))
    p.until(lambda f: f.has("start", at), "the other's log", 4)
    p.settle(0.2, 2)
    expect(wrapped("tallow") == 1, "the choice wasn't kept")


@check("3-77", "6-251", ways=(DARK, LIGHT), s=60, web=True)
def waits_for_an_answer(p):
    "A run that's asked its Bot something says it's waiting, on its row, its run's and its page"
    me = bot(p)
    name = made(p, "import baudetask\nr = baudetask.ask('Which lamp is lit? WORK 45', form=[{'name': 'lamp', 'type': 'text'}])\nbaudetask.say('It was the ' + r['lamp'])\n", timeout_s=5)
    run = p.rig.host().ask("run_task", session=me, id=name.lower().replace(" ", "-"))["run"]["id"]
    at = tasks(p)
    p.until(lambda f: beside(f, at, ": waiting for input", name), "waiting for input on its row", 12)
    opened(p, at, name)
    p.until(lambda f: f.words(at).lower().count("waiting for input") or buttons_of(f, at, ": waiting for input"), "waiting on its run's row", 4)
    p.press(max((l for l in p.now.lines if l.seen.meets(at) and re.search(r"\d?\d:\d\d", l.text)), key=lambda l: l.rect.y).rect)
    p.until(lambda f: f.has("Which lamp is lit?", at) and "waiting for input" in f.words(at).lower(), "its page with what it asked", 4)
    p.rest(5.5)                                  # (past its own time)
    p.rig.host().ask("answer_task", session=me, run=run, answer={"lamp": "north one"})
    p.until(lambda f: f.has("It was the north one", at), "what it did with the answer", 6)


@check("3-78", ways=(DARK,), s=60, web=True)
def reminded_in_a_sentence(p):
    "A Bot that ends its turn without answering a run is reminded once, in one line that names the run, not with its fields again"
    me = bot(p)
    ask = p.fresh("Which lamp is lit")
    name = made(p, f"import baudetask\nr = baudetask.ask('{ask}', form=[{{'name': 'wick_colour', 'type': 'text'}}])\n", notify_failure=False)
    run = p.rig.host().ask("run_task", session=me, id=name.lower().replace(" ", "-"))["run"]["id"]
    told = lambda: [json.dumps(r["message"]) for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and run in json.dumps(r["message"])]
    p.until(lambda f: len(told()) == 2, "it asked, then reminded", 25)
    p.until(lambda f: p.rig.host().ask("task_run", session=me, run=run)["run"]["status"] not in ("running", "asking"), "the run given up", 25)
    first, second = told()
    expect(ask in first and "wick_colour" in first, f"its question hasn't its field: {first[:500]}")
    expect(ask not in second and "wick_colour" not in second and len(second.split("</baude-sender>")[-1]) < 200, f"reminded with more than a sentence: {second[:700]}")
    p.go_to(p.of)
    p.until(lambda f: f.has("haven't answered run", p.pane), "the reminder in its chat", 6)


@check("3-79", ways=(DARK, LIGHT), own=True, s=80, web=True)
def tasks_from_the_start(p):
    "A chat begun under a Bot on another host has the Bot's Tasks before anything's typed, and runs one when it's asked"
    host = p.rig.host("attic")
    willow = next(c["id"] for c in host.chats().values() if (c.get("bot") or {}).get("name") == "Willow")
    host.ask("tasks", session=willow, set={"id": "sweep-up", "name": "Sweep up", "runtime": "python", "script": "import baudetask\nbaudetask.say('Swept the attic twice')\n"})
    p.right(p.row("Willow"))
    p.press(p.any("=New session", "=New chat", kind="text", last=True))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "its box", 4)
    p.settle(0.3, 4)
    if p.box.rect.right > p.now.size[0] - 200:
        p.key("ctrl+opt+b")
        p.settle(0.4, 4)
    x = p.box.rect.right + 14
    at = Rect(x, 100, p.now.size[0] - x, p.now.size[1] - 100)
    p.need("Memory", inside=Rect(x, 0, 2000, 130))
    p.press(p.need("Tasks", inside=Rect(x, 0, 2000, 130)))
    p.show("Sweep up", 6, at)
    p.press(p.box)
    p.type('TOOL mesh run_task {"id": "sweep-up"}')
    p.key("cmd+enter")
    p.until(lambda f: any((t.get("last") or {}).get("status") == "done" for t in p.rig.host("attic").ask("tasks", session=willow)["tasks"]), "it run", 25)
    p.until(lambda f: f.words(at).count("Sweep up") > 1 and f.has("Finished", at), "its run beside the chat", 6)


def buttons_of(f, at, what):
    return [c for c in f.controls if what in tidy(c.name + " " + str(c.value)) and c.seen.meets(at)]


@check("5-83", ways=(DARK, LIGHT), s=60, web=True)
def a_run_reads_as_work(p):
    "A run's page: what it said, formatted, and its output folded to one line; one that fails has it open"
    bot(p)
    good = made(p, "import baudetask\nbaudetask.say('Looked at **both** lamps')\nfor i in range(200): print('drop', i)\nbaudetask.say('Then went home')\n")
    bad = made(p, "import sys\nprint('trimming')\nprint('no oil left', file=sys.stderr)\nsys.exit(3)\n", notify_failure=False)
    ran(p, good), ran(p, bad)
    at = tasks(p)
    over = lambda name: next(l.rect for l in reversed(p.now.lines) if name in l.text and l.seen.meets(at))
    p.press(over(good))
    p.until(lambda f: f.has("Then went home", at) and f.has("200 lines", at), "its page", 4)
    words = p.now.words(at)
    expect("**" not in words and "drop 7" not in words, "it isn't formatted, or its output is open")
    p.press(p.need("200 lines", kind="text", inside=at))
    p.until(lambda f: f.has("drop 7", at), "its output opened", 2)
    back(p, at)
    p.press(over(bad))
    p.until(lambda f: f.has("no oil left", at) and f.has("exited with 3", at), "the failed one's output, open", 4)


@check("6-250", "7-79", ways=(DARK,), s=60, web=True)
def scripts_run_once(p):
    "A script run once is with the tasks while it runs, then under Finished, newest first, with the way back to its chat"
    me = bot(p)
    saved = made(p)
    asked = p.spare()
    chat = p.rig.ids[p.key_of_chat]
    h = p.rig.host()
    what = p.fresh("Trim")                    # (short: a finished one's row cuts what has no room beside its time)
    at = tasks(p)
    h.ask("run_task", session=me, script="import time\ntime.sleep(7)\n", description=what, **{"from": chat})
    row = p.until(lambda f: f.find(what, kind="text", inside=at), "it with the tasks", 6)
    done = p.now.find("Finished", kind="text", inside=at)
    expect(not done or row.rect.y < done.rect.y, "it's under Finished as it runs")
    h.ask("run_task", session=me, id=saved.lower().replace(" ", "-"))
    p.until(lambda f: (x := f.find(what, kind="text", inside=at)) and (d := f.find("Finished", kind="text", inside=at)) and x.rect.y > d.rect.y, "it under Finished", 12)
    p.rest(0.4)
    f = p.now
    mine, other = f.find(what, kind="text", inside=at), max((l for l in f.lines if saved in l.text and l.seen.meets(at)), key=lambda l: l.rect.y)
    expect(mine.rect.y < other.rect.y, "the newest isn't first")
    b = min((c for c in f.controls if c.seen.meets(at) and abs(c.rect.cy - mine.rect.cy) < 14 and "Open the chat" in c.name + str(c.value)), key=lambda c: -c.rect.x, default=None)
    expect(b, "no way back to its chat")
    p.press(b.rect)
    p.until(lambda f: f.has(asked, Rect(p.edge, 0, 2000, 44)), "the chat that ran it", 4)


@check("3-71", ways=(DARK, LIGHT), s=60, web=True)
def stopped_and_bound(p):
    "A run going on is stopped from its page and says so; a variable is bound to what's typed, to one of the host's, and cleared"
    bot(p)
    name = made(p, "import time\nfor i in range(600): print('drop', i, flush=True); time.sleep(0.2)\n",
                variables=[{"name": "Lamp oil", "type": "text", "description": "Which can to use"}, {"name": "Reader", "type": "host"}])
    at = tasks(p)
    p.need(name, kind="text", inside=at)
    p.press(beside(p.now, at, "Run", name).rect)
    p.until(lambda f: beside(f, at, ": running", name), "it going", 3)
    opened(p, at, name)
    p.press(p.until(lambda f: buttons_of(f, at, ": running"), "its run", 3)[0].rect)
    p.press(p.until(lambda f: [c for c in buttons_of(f, at, "Stop") if c.role == "button"], "Stop on its page", 4)[0].rect)
    p.until(lambda f: "stopped" in f.words(at).lower() or buttons_of(f, at, "stopped"), "that it was stopped", 5)
    expect(not [c for c in buttons_of(p.now, at, "Stop") if c.role == "button" and c.name == "Stop"], "Stop is still there")
    p.press(min((c for c in p.now.controls if c.seen.meets(at) and c.rect.y > at.y and c.rect.w < 60), key=lambda c: (round(c.rect.y / 20), c.rect.x)).rect)
    p.until(lambda f: f.has("Not bound", at), "its task's page, nothing bound", 4)

    def bound(variable, what):
        p.until(lambda f: any(what in l.text and abs(l.rect.cy - v.rect.cy) < 14 for l in f.lines for v in [f.find(variable, kind="text", inside=at)] if v), f"{variable} bound to {what}", 5)

    p.press(p.need("Lamp oil", kind="text", inside=at))
    p.show("Bind Lamp oil", 3)
    p.type("the green can")
    p.key("enter")
    bound("Lamp oil", "the green can")
    p.press(p.need("Reader", kind="text", inside=at))
    p.show("This host", 5)
    p.settle(0.2, 2)
    p.shot("bind.png")
    p.press("This host")
    p.press("=Save")
    p.until(lambda f: not f.has("Bind Reader"), "it shut", 3)
    p.until(lambda f: not re.search(r"Reader\s*Not bound", f.words(at)), "Reader bound", 5)
    p.press(p.need("Lamp oil", kind="text", inside=at))
    p.show("Bind Lamp oil", 3)
    p.press("=Clear")
    bound("Lamp oil", "Not bound")


@check("3-71", ways=(DARK,), s=60, web=True)
def fires_at_a_time(p):
    "A trigger is added at a time of day and says what fires it, whole; it's taken away with one press"
    bot(p)
    name = made(p)
    at = tasks(p)
    opened(p, at, name)
    p.need("By hand", inside=at)
    p.press(p.need("Add trigger", inside=at))
    p.show("Add Trigger", 3)
    p.settle(0.2, 2)
    p.shot("trigger.png")
    p.press("=Every")
    p.press(p.see("At a time of day", 2))
    p.rest(0.4)
    p.shot("trigger-time.png")
    p.press("=Save")
    p.until(lambda f: f.has("weekdays at 09:00", at), "what fires it, whole", 5)
    p.press(p.need("Remove trigger", inside=at))
    p.until(lambda f: f.has("By hand", at), "none again", 5)


@check("3-71", ways=(DARK,), s=60, web=True)
def fires_at_a_push(p):
    "A trigger on a push to a branch says so on its task's page, whole"
    bot(p)
    name = made(p)
    at = tasks(p)
    opened(p, at, name)
    p.press(p.need("Add trigger", inside=at))
    p.show("Add Trigger", 3)
    p.settle(0.2, 2)
    p.press("=Schedule")
    p.press(p.see("Git push", 2))
    p.press(p.see("Repository folder", 2, kind="text", last=True))   # (in the empty field; the branch is main already)
    p.type("~/projects/garden")
    p.shot("trigger-push.png")
    p.press("=Save")
    p.until(lambda f: re.search(r"push to main in ~/projects/", tidy(f.words(at))), "what fires it", 6)
