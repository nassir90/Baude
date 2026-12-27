"""Kubernetes (☰ → Kubernetes) on the rig's made-up clusters (fake_kubectl.py): harbour has two nodes and some 255 pods."""
from checks import *
from checks.docker import must, on_host, on_row, head, names


def open_it(p, page="Pods"):
    on_host(p, "Workshop")
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    p.press(p.any("=Kubernetes"))
    p.until(lambda f: f.has("harbour") and f.has("Requested"), "Home of the kubeconfig's own cluster", 25)
    if page:
        to_page(p, page)


def to_page(p, name):
    p.press(next(w.rect for w in p.now.texts if w.text == name and w.rect.x < 200 and w.rect.y > 46))
    p.rest(0.4)


def pick(p, was, to):
    """The context's list in the bar, and another picked."""
    p.press(next(w.rect for w in p.now.texts if w.text == was and w.rect.y < 46 and w.rect.x > 100))
    p.rest(0.4)
    p.press(p.now.find("=" + to, last=True))


@check("3-93", web=True)
def kube_home(p):
    "☰ → Kubernetes opens on Home: CPU and memory against what the nodes can give, and by namespace; a namespace pressed shows only its pods"
    open_it(p, "")
    p.show("Memory", 5)
    p.show("Limits", 3)
    row = lambda f: next((w for w in f.texts if w.text == "lantern" and w.rect.x > 240 and w.seen.h >= w.rect.h - 1), None)
    if not row(p.now):
        p.scroll((p.now.size[0] * 0.6, p.now.size[1] * 0.6), 2000)
    p.press(p.until(row, "a namespace's row", 3).rect)
    p.until(lambda f: not any(w.text == "kube-system" for w in f.texts) and any(w.text == "lantern" and w.rect.y < 46 for w in f.texts), "only its own", 12)
    to_page(p, "Pods")
    p.show("in lantern", 8)


@check("3-94", web=True)
def kube_pods(p):
    "Pods lists every pod by name; the box finds in it; a namespace pressed keeps to it, and All namespaces has all again"
    open_it(p)
    p.until(lambda f: any("pods" in w.text and w.rect.y > f.size[1] - 40 for w in f.texts), "how many there are", 12)
    must(names(p.now)[:12] == sorted(names(p.now)[:12]), "not by name")
    p.press("=Filter")
    p.type("ferry")
    p.until(lambda f: f.has("Crash") and f.has("1 pods of"), "the one that crashes", 5)
    p.press(next(w.rect for w in p.now.texts if w.text == "harbour" and w.rect.y > 80 and w.rect.x > 240))
    p.until(lambda f: f.has("in harbour"), "only that namespace's", 5)
    # (the cluster's called harbour too, and its list comes first)
    p.press(max((w.rect for w in p.now.texts if w.text == "harbour" and w.rect.y < 46), key=lambda r: r.x))
    p.rest(0.4)
    p.press("=All namespaces")
    p.until(lambda f: not f.has("in harbour"), "all of them again", 5)


@check("6-278", web=True)
def kube_details(p):
    "a pod pressed shows its YAML; a name in it goes to that object; Escape puts it away"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    p.until(lambda f: f.has("3 pods of"), "web's pods", 8)
    p.settle(0.3, 5)
    p.press("=" + next(n for n in names(p.now) if n.startswith("web-")), kind="text")      # (its row's middle is another name)
    p.show("apiVersion", 8)
    # (what owns it, underlined among the YAML)
    p.press(next(w.rect for w in p.now.texts if w.text.startswith("web-") and w.text.count("-") == 1 and w.rect.x > p.now.size[0] / 2))
    p.show("ReplicaSet web-", 12)
    p.key("esc")
    p.lack("apiVersion")


@check("2-72", "6-280", web=True)
def kube_logs(p):
    "a pod's log is followed in the dock; another of its containers, and its run before, are each a press away"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    p.until(lambda f: f.has("3 pods of"), "web's pods", 8)
    p.settle(0.3, 5)
    p.press(on_row(p, next(n for n in names(p.now) if n.startswith("web-")), 0).rect)
    # (in a narrow window that word gives way to the buttons)
    if p.now.size[0] > 1000: p.show("following", 8)
    line = lambda f: max((int(m.group(1)) for w in f.texts if (m := re.search(r"web: \w+ (\d+) came", w.text))), default=0)
    was = p.until(line, "its log", 8)
    p.until(lambda f: line(f) > was + 1, "more of it as it comes", 6)
    p.press(next(w.rect for w in reversed(p.now.texts) if w.text == "web" and w.rect.y > 200))
    p.rest(0.4)
    p.press(p.now.find("=proxy", last=True))
    p.until(lambda f: any(w.text == "proxy" and w.rect.y > 200 for w in f.texts), "the proxy's log", 8)
    p.press("=Previous")
    p.until(lambda f: f.has("its previous run") or f.has("kubectl:") or f.has("previous terminated container"), "the run before", 8)


@check("2-72", "6-280", web=True)
def kube_shell(p):
    "a shell in a pod is typed in at once"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    p.until(lambda f: f.has("3 pods of"), "web's pods", 8)
    p.settle(0.3, 5)
    p.press(on_row(p, next(n for n in names(p.now) if n.startswith("web-")), 1).rect)
    p.show("made-up shell", 12)
    p.type("echo tide$((40+2))\n")
    p.show("tide42", 8)


@check("6-281", web=True)
def kube_delete(p):
    "⋮ → Delete asks first, saying what may start another; the pod goes, and what controls it makes one more"
    open_it(p)
    p.press("=Filter")
    p.type("api")
    p.until(lambda f: any(n.startswith("api-") for n in names(f)), "api's pods", 8)
    one = next(n for n in names(p.now) if n.startswith("api-"))
    p.press(on_row(p, one, 2).rect)
    p.rest(0.4)
    p.press(p.any("=Delete"))
    p.show(f"Delete pod {one}?", 5)
    p.show("which may start another in its place", 3)
    p.press(p.now.find("=Delete", last=True))
    p.until(lambda f: one not in names(f) and any(n.startswith("api-") for n in names(f)), "it's gone and another's there", 15)


@check("2-73", "2-70", web=True)
def kube_away(p):
    "a cluster that refuses says so with Try Again; one of a single node has no Nodes page; a host without kubectl says how it's installed"
    open_it(p, "")
    pick(p, "harbour", "fogbound")
    p.show("Try Again", 20)
    pick(p, "fogbound", "cliff")
    p.until(lambda f: f.has("no metrics API"), "a cluster without metrics", 20)
    must(not any(w.text == "Nodes" and w.rect.x < 200 for w in p.now.texts), "Nodes on a cluster of one")
    p.key("esc")
    p.rest(0.5)
    on_host(p, "Attic")
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    p.press(p.any("=Kubernetes"))
    p.show("kubectl", 12)
    p.show("brew install kubectl" if rigs.MAC else "sudo pacman -S kubectl", 5)


@check("P360-1", web=True, own=True, s=60)
def phone_chat_host(p):
    "On a phone's width ☰ → Kubernetes from another machine's chat is that machine's"
    h = p.rig.host("attic")
    chat = next(c for c in h.chats().values() if c.get("title") and not c.get("bot") and not c.get("archived") and not c.get("spawned_by"))
    p.see("New session", 20)
    p.press("=Search sessions")
    p.type(chat["title"])
    p.press(p.see("=" + chat["title"], 8, kind="text", inside=Rect(0, 290, p.edge, 460)))
    p.rest(0.8)
    p.resize(420, 800)
    p.settle(0.5, 5)
    p.press(p.any("=Menu", "=Main menu", "open-menu"))
    p.rest(0.4)
    p.press(p.any("=Kubernetes"))
    p.show("kubectl", 12)
    p.until(lambda f: any(w.text == "Attic" and w.rect.y < 60 for w in f.texts), "Attic's", 4)


@check("P370-1")
def phone_pages(p):
    "On a phone's width the page's menu has every category with its picture, its kinds under it; one pressed is shown"
    open_it(p)
    p.resize(420, 800)
    p.until(lambda f: f.has("255 pods") or f.has("harbour"), "its pods", 8)
    p.press(next(w.rect for w in p.now.texts if w.text == "Pods" and w.rect.y < 110))
    p.rest(0.6)
    f = p.until(lambda f: f.find("=Workloads", kind="text") and f.find("=Deployments", kind="text"), "the pages", 5) and p.now
    p.shot("phone-kube-pages.png")
    at, bare = p.pixels(), []
    for name in ("Workloads", "Config", "Network"):
        w = next((w for w in f.texts if w.text == name), None)
        if not w: continue
        y = int(w.rect.y + w.rect.h / 2)
        ground = at(int(w.rect.x) - 4, y)
        if not any(sum(abs(a - b) for a, b in zip(at(x, yy), ground)) > 60 for x in range(int(w.rect.x) - 24, int(w.rect.x) - 6) for yy in range(y - 7, y + 8)): bare.append(name)
    expect(not bare, f"no picture before {bare}")
    p.press(next(w.rect for w in f.texts if w.text == "Deployments"))
    p.until(lambda f: any(w.text == "Deployments" and w.rect.y < 110 for w in f.texts), "Deployments", 8)


@check("6-279", "6-283", web=True)
def kube_bar(p):
    "a list in the bar open, a press on the next one closes it and opens that; a press on the table only closes it; contexts are in the order people read names"
    open_it(p)
    p.until(lambda f: f.has("255 pods"), "its pods", 12)
    bar = lambda t: next(w.rect for w in p.now.texts if w.text == t and w.rect.y < 46 and w.rect.x > 100)
    p.press(bar("All namespaces"))
    p.until(lambda f: any(w.text == "default" for w in f.texts), "the namespaces", 4)
    p.press(bar("harbour"))
    p.until(lambda f: any(w.text == "fogbound" for w in f.texts) and not any(w.text == "default" for w in f.texts), "the contexts alone", 4)
    has = ("cliff", "fogbound", "Prod", "slice-2", "slice-10")
    seen = [w.text for w in sorted((w for w in p.now.texts if w.text in has), key=lambda w: w.rect.y)]
    must(seen == list(has), f"contexts in the order {seen}")
    p.press((700, 500))
    p.until(lambda f: not any(w.text == "fogbound" for w in f.texts), "the list closed", 4)
    must(not p.now.has("apiVersion"), "the press outside went on to a row")


@check("2-72", "6-280", "6-281", web=True)
def kube_dock(p):
    "two logs and a shell are three tabs, each with its text kept; × closes only its own; Delete's Cancel sends nothing"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    webs = lambda f: [n for n in names(f) if n.startswith("web-")]
    p.until(lambda f: len(webs(f)) == 3, "web's pods", 8)
    pods = webs(p.now)
    for pod, what in ((pods[0], 0), (pods[1], 0), (pods[2], 1)):
        p.press(on_row(p, pod, what).rect)
        p.rest(0.6)
    p.show("made-up shell", 12)
    p.type("echo keep$((1+1))\n")
    p.show("keep2", 8)
    # (by its tip: where there's no room its words are cut)
    tab = lambda n: next((c.rect for c in p.now.controls if pods[n] in c.value and c.rect.y > 300 and 20 < c.rect.h < 40), None)
    if not tab(0):
        p.scroll(tab(2), 0, dx=-1000)
        p.until(lambda f: tab(0), "first tab", 3)
    p.press(tab(0))
    p.until(lambda f: any(" INFO " in w.text for w in f.texts), "its log", 8)
    must(not p.now.has("keep2"), "the shell's still shown")
    if not tab(2):
        p.scroll(tab(0), 0, dx=1000)
        p.until(lambda f: tab(2), "shell tab", 3)
    p.press(tab(2))
    p.show("keep2", 5)
    row = tab(1)
    # (lit as one: with the pointer on its × as on its name)
    ground = lambda: p.pixels()(row.x + 5, row.cy)
    p.move((row.x + row.w + 300, 200))
    p.rest(0.4)
    unlit = ground()
    p.move((row.x + 40, row.cy))
    p.rest(0.4)
    named = ground()
    p.move((row.x + row.w - 12, row.cy))
    p.rest(0.4)
    must(unlit != named and ground() == named, f"a tab unlit {unlit}, lit {named}, on its × {ground()}")
    p.press(min((c for c in p.now.controls if row.holds(c.rect.cx, c.rect.cy) and c.rect.w < 30), key=lambda c: c.rect.x).rect)
    p.rest(0.5)
    must(tab(1) is None and tab(0) and tab(2) and p.now.has("keep2"), "× closed another, or picked one")
    p.press(on_row(p, pods[1], 2).rect)
    p.rest(0.4)
    p.press(p.any("=Delete"))
    p.show(f"Delete pod {pods[1]}?", 5)
    p.show("In namespace harbour, on harbour.", 3)
    p.press("=Cancel")
    p.rest(1.5)
    must(pods[1] in names(p.now), "Cancel deleted it")


@check("2-72", web=True, s=60)
def kube_follows_each(p):
    "each pod's log is followed by itself: one scrolled up stays there, and the other, come back to, is at its newest line with Follow lit"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    webs = lambda f: [n for n in names(f) if n.startswith("web-")]
    p.until(lambda f: len(webs(f)) == 3, "web's pods", 8)
    pods = webs(p.now)
    tab = lambda n: next((c.rect for c in p.now.controls if pods[n] in c.value and c.rect.y > 300 and 20 < c.rect.h < 40), None)
    lines = lambda f: [w for w in f.texts if " INFO " in w.text and w.rect.y > 300]

    def lit():
        p.move((300, 200))
        p.settle(0.3, 3)
        r = p.see("Follow: keep to the newest line (scrolling up stops it, scrolling to the end again goes on)", 4).rect
        return p.pixels()(r.x + 4, r.cy)
    p.press(on_row(p, pods[0], 0).rect)
    p.until(lines, "the first log", 10)
    p.rest(1)
    on = lit()
    p.press(on_row(p, pods[1], 0).rect)
    p.until(lines, "the second log", 10)
    p.rest(1)
    at = p.until(lines, "its lines", 5)[0].rect
    p.scroll((at.x + 60, at.y + 20), -2000)
    p.rest(0.5)
    off = lit()
    must(off != on, f"scrolled up, Follow is as it was: {off}")
    p.press(tab(0))
    p.rest(1.5)
    must(lit() == on, f"the first log isn't followed any more: Follow is {lit()}, it was {on}")
    p.press(tab(1))
    p.rest(1)
    must(lit() == off, "the second log is followed, though it was scrolled up")


@check("6-278", web=True, own=True)
def kube_removed(p):
    "a cluster deleted while it's shown is said to be removed, and no other is picked for the person; one picked opens"
    import json
    open_it(p, "Pods")
    at = p.rig.root / "kubeconfig"
    was = at.read_text()
    d = json.loads(was)
    for kind in ("clusters", "contexts"):
        d[kind] = [x for x in d[kind] if x["name"] != "harbour"]
    d["current-context"] = "cliff"
    try:
        at.write_text(json.dumps(d))
        p.show("This cluster was removed", 15)
        must(not names(p.now), "its pods are still there")
        p.press(p.any("=Choose a context", "=Choose a Context", "=cliff"))
        p.rest(0.5)
        p.press(p.now.find("=cliff", last=True))
        p.until(lambda f: not f.has("This cluster was removed") and f.has("no metrics API"), "cliff's page", 15)
    finally:
        at.write_text(was)


@check("6-281", web=True)
def kube_spaces(p):
    "All namespaces, or any number of them at once; Force delete asks in stronger words"
    open_it(p)
    p.until(lambda f: f.has("255 pods"), "all the pods", 12)
    bar = lambda *t: next(w.rect for w in p.now.texts if w.text in t and w.rect.y < 46 and w.rect.x > 235)
    p.press(bar("All namespaces"))
    p.rest(0.4)
    p.press(p.now.find("=lantern", last=True))
    p.show("in lantern", 8)
    p.press(bar("lantern"))
    p.rest(0.4)
    p.press(p.now.find("=harbour", last=True), mods="cmd")
    p.rest(0.4)
    p.key("esc")
    p.until(lambda f: {w.text for w in f.texts if w.text in ("harbour", "lantern", "kube-system") and 380 < w.rect.x < 560} == {"harbour", "lantern"}, "the pods of both", 8)
    p.press("=Filter")
    p.type("api")
    p.rest(0.6)
    one = next(n for n in names(p.now) if n.startswith("api-"))
    p.press(on_row(p, one, 2).rect)
    p.rest(0.4)
    p.press(p.any("=Force delete"))
    p.show(f"Force delete pod {one}?", 5)
    p.press("=Cancel")
    p.rest(1)
    must(one in names(p.now), "Cancel deleted it")


@check("6-278", "P433-1", own=True, ways=(DARK,))
def kube_moved_out(p):
    "Moved out, the pods are in a window of their own with the filter as it was, and the first window has its chat again"
    p.mine()
    open_it(p)
    p.press("=Filter")
    p.type("web")
    webs = lambda f: [n for n in names(f) if n.startswith("web-")]
    p.until(lambda f: len(webs(f)) == 3, "web's pods", 8)
    p.press(p.need("Move to Its Own Window"))
    p.until(lambda f: len(p.windows) == 2, "a second window", 5)
    p.until(lambda f: p.box and not webs(f), "the chat in the first", 5)
    p.window(1)
    p.until(lambda f: len(webs(f)) == 3, "the same pods in the second", 6)
    p.settle(0.4, 5)
    p.shot("kube-out.png")


@check("2-72", "6-280")
def kube_strip(p):
    "On a narrow dock the picked pod is legible and the other tabs can be reached by scrolling"
    open_it(p)
    p.press("=Filter")
    p.type("web")
    webs = lambda f: [n for n in names(f) if n.startswith("web-")]
    p.until(lambda f: len(webs(f)) == 3, "three pods", 8)
    pods = webs(p.now)
    for pod in pods:
        p.press(on_row(p, pod, 0).rect)
        p.rest(0.6)
    p.resize(440, 800)
    p.rest(0.8)
    def title(name):
        return next((w.rect for w in p.now.texts if 350 < w.rect.y < 520 and (w.text.startswith(name) or w.text.endswith(name[-5:])) and w.seen.w >= w.rect.w - 1), None)
    must(title(pods[-1]), "last pod's tab unreadable")
    p.scroll(title(pods[-1]), 0, dx=-1000)
    p.until(lambda f: title(pods[0]), "scroll back to the first pod", 3)
    p.scroll(title(pods[0]), 0, dx=1000)
    p.until(lambda f: title(pods[-1]), "scroll to the last pod", 3)
