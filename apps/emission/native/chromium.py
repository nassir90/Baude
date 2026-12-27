"""Linux page backend for Emission. Only the parent has the profile's tool socket."""
import asyncio
import base64
import contextlib
import hashlib
import html
import json
import os
from pathlib import Path
import shutil
import socket
import sys
import uuid
from urllib.parse import urlsplit

MISSING = "Install Chromium or Google Chrome to use Emission on Linux."
LIMIT = 64 * 1024 * 1024


def executable():
    override = os.getenv("BAUDE_CHROMIUM")
    if override:
        return override if os.path.isabs(override) and os.access(override, os.X_OK) else None
    for name in ("chromium", "chromium-browser", "google-chrome-stable", "google-chrome"):
        found = shutil.which(name)
        if found and os.path.isabs(found):
            return found


def profile(key):
    # The profile lock in main.blood is held throughout the driver's life.
    data = os.getenv("XDG_DATA_HOME") or str(Path.home() / ".local/share")
    root = Path(data) / "baude/emission-blood/chromium"
    if not root.is_absolute() or str(uuid.UUID(key)) != key:
        raise ValueError("Invalid browser profile")
    for p in (root, root / key):
        p.mkdir(mode=0o700, exist_ok=True)
        if p.is_symlink() or p.stat().st_uid != os.getuid() or p.stat().st_mode & 0o077:
            raise ValueError("The browser profile needs a private directory")
    # No desktop keyring, browser profile or password manager is shared.
    default = p / "user-data/Default"
    for folder in (default.parent, default):
        if folder.is_symlink():
            raise ValueError("The Bot browser cannot use a linked profile.")
        folder.mkdir(mode=0o700, exist_ok=True)
    with contextlib.suppress(FileExistsError):
        with (default / "Preferences").open("x") as f:
            json.dump({"credentials_enable_service": False, "profile": {"password_manager_enabled": False}}, f)
    return p


async def launch(browser, home, flags):
    # Child remaps its inherited pipe ends before exec, leaving asyncio's fds intact.
    read, send = os.pipe()
    recv, write = os.pipe()
    args = [browser, "--headless", "--remote-debugging-pipe", "--no-first-run",
            "--no-default-browser-check", "--disable-background-networking", "--disable-sync",
            "--disable-extensions", "--disable-component-update", "--disable-default-apps",
            "--disable-background-timer-throttling", "--disable-renderer-backgrounding",
            "--disable-backgrounding-occluded-windows", "--disable-features=PasswordManagerOnboarding",
            "--user-data-dir=" + str(home / "user-data"), *flags, "about:blank"]
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8",
           "XDG_CONFIG_HOME": str(home / "config"), "XDG_CACHE_HOME": str(home / "cache")}
    try:
        proc = await asyncio.create_subprocess_exec(
            sys.executable, "-I", __file__, str(read), str(write), *args,
            pass_fds=(read, write), env=env, cwd=home, stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.DEVNULL)
    except BaseException:
        os.close(send)
        os.close(recv)
        raise
    finally:
        os.close(read)
        os.close(write)
    loop = asyncio.get_running_loop()
    reader = asyncio.StreamReader(limit=LIMIT)
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), os.fdopen(recv, "rb"))
    tx, proto = await loop.connect_write_pipe(asyncio.streams.FlowControlMixin, os.fdopen(send, "wb"))
    return proc, reader, asyncio.StreamWriter(tx, proto, None, loop)


class Browser:
    def __init__(self, config):
        self.config = config
        self.size = [config["w"], config["h"]]
        self.tabs = {}
        self.front = ""
        self.prompts = {}
        self.waiting = {}
        self.serial = 0
        self.tasks = set()
        self.closed = False
        self.proc = None
        self.downloads = {}
        self.saving = {}

    def background(self, coroutine):
        task = asyncio.create_task(coroutine)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)
        return task

    async def start(self, flags=()):
        exe = executable()
        if not exe:
            raise RuntimeError(MISSING)
        self.home = profile(self.config["profile"])
        if self.config["quiet"]:
            flags = [*flags, "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1"]
        self.proc, self.reader, self.writer = await launch(exe, self.home, flags)
        self.background(self.read())
        save = os.getenv("BAUDE_SAVE") or str(Path.home() / "Downloads")
        await self.call("Browser.setDownloadBehavior", behavior="allow", downloadPath=save, eventsEnabled=True)
        await self.call("Target.setDiscoverTargets", discover=True)
        self.blank = next((t["targetId"] for t in (await self.call("Target.getTargets"))["targetInfos"]
                           if t["type"] == "page" and t["url"] == "about:blank"), None)

    async def end(self):
        if self.proc:
            if not self.closed:
                with contextlib.suppress(Exception):
                    await asyncio.wait_for(self.call("Browser.close"), 2)
            self.writer.close()
            try:
                await asyncio.wait_for(self.proc.wait(), 4)
            except asyncio.TimeoutError:
                self.proc.kill()
                await self.proc.wait()
        for task in self.tasks:
            task.cancel()

    async def call(self, method, session=None, **params):
        if self.closed:
            raise RuntimeError("Chromium stopped. Check that its sandbox can run on this computer.")
        self.serial += 1
        key = self.serial
        packet = dict(id=key, method=method, params=params)
        if session:
            packet["sessionId"] = session
        future = asyncio.get_running_loop().create_future()
        self.waiting[key] = (future, session, method)
        try:
            self.writer.write(json.dumps(packet).encode() + b"\0")
            await self.writer.drain()
            return await asyncio.wait_for(future, 115 if method == "Runtime.evaluate" else 45)
        finally:
            self.waiting.pop(key, None)

    async def read(self):
        try:
            while True:
                data = await self.reader.readuntil(b"\0")
                event = json.loads(data[:-1])
                if "id" not in event:
                    self.event(event["method"], event.get("sessionId"), event["params"])
                    continue
                pending = self.waiting.get(event["id"])
                if pending and not pending[0].done():
                    if "error" in event:
                        pending[0].set_exception(RuntimeError(event["error"]["message"]))
                    else:
                        pending[0].set_result(event["result"])
        except (asyncio.IncompleteReadError, ConnectionError):
            pass
        finally:
            self.closed = True
            for future, _, _ in self.waiting.values():
                if not future.done():
                    future.set_exception(RuntimeError("Chromium stopped. Check that its sandbox can run on this computer."))

    def event(self, method, session, p):
        if method == "Browser.downloadWillBegin":
            self.saving[p["guid"]] = p["suggestedFilename"]
        elif method == "Browser.downloadProgress" and p["state"] != "inProgress":
            key = p["guid"]
            item = dict(name=self.saving.pop(key, ""), path=p.get("filePath"))
            if p["state"] != "completed":
                item["error"] = "The download stopped."
            self.downloads[key] = item
            if len(self.downloads) > 10:
                del self.downloads[next(iter(self.downloads))]
        if method == "Target.targetInfoChanged":
            info = p["targetInfo"]
            for t in self.tabs.values():
                if t.target == info["targetId"] and not t.failed:
                    t.state.update(url=info["url"], title=info["title"])
        tab = next((t for t in self.tabs.values() if t.session == session), None)
        if not tab:
            return
        if method == "Page.frameNavigated" and "parentId" not in p["frame"]:
            tab.frame = p["frame"]["id"]
            tab.context = None
        elif method in ("Page.frameStartedLoading", "Page.frameStoppedLoading") and p["frameId"] == tab.frame:
            loading = method == "Page.frameStartedLoading"
            tab.state.update(loading=loading, progress=0 if loading else 1)
        elif method == "Fetch.requestPaused":
            self.background(tab.resume(p["requestId"], p["request"]["url"]))
        elif method in ("Page.javascriptDialogOpening", "Page.fileChooserOpened", "Fetch.authRequired"):
            key = "prompt" + uuid.uuid4().hex
            prompt = dict(id=key, tab=tab.id, kind=p.get("type", "files"))
            if method == "Fetch.authRequired":
                auth = p["authChallenge"]
                prompt.update(kind="sign_in", host=urlsplit(auth["origin"]).hostname,
                              realm=auth["realm"], failed_before=p["requestId"] in tab.tried)
                tab.tried.add(p["requestId"])
            elif method == "Page.fileChooserOpened":
                prompt.update(multiple=p["mode"]=="selectMultiple", folders=False)
            else:
                prompt.update(message=p["message"], default=p.get("defaultPrompt",""))
            self.prompts[key] = (tab, p, prompt)
            for future, sid, what in self.waiting.values():
                if sid == session and not future.done():
                    if what.startswith("Input."):
                        future.set_result({})
                    elif what == "Runtime.evaluate":
                        future.set_exception(RuntimeError("Answer the page's prompt first."))

    async def request(self, d):
        op = d["op"]
        if op in ("load","open") and d["url"] != "about:blank" and urlsplit(d["url"]).scheme not in ("http","https","data"):
            raise ValueError("Open a web address in this browser.")
        if self.closed:
            raise RuntimeError("The browser closed.")
        if op == "now":
            # Target events can arrive before the document sets its title.
            for t in list(self.tabs.values()):
                if not t.failed and not t.state["loading"] and not any(x[0] == t for x in self.prompts.values()):
                    with contextlib.suppress(RuntimeError, asyncio.TimeoutError):
                        h = await asyncio.wait_for(t.call("Page.getNavigationHistory"), .15)
                        i = h["currentIndex"]
                        t.state.update(title=h["entries"][i]["title"], back=i>0, forward=i+1<len(h["entries"]))
            return dict(tabs=[t.state for t in self.tabs.values()], selected=self.front,
                        prompts=[q[2] for q in self.prompts.values()], downloads=list(self.downloads.values()), view=self.size)
        if op == "open":
            target = self.blank or (await self.call("Target.createTarget", url="about:blank"))["targetId"]
            self.blank = None
            session = (await self.call("Target.attachToTarget", targetId=target, flatten=True))["sessionId"]
            tab = Tab(self, target, session)
            await tab.setup()
            self.tabs[tab.id] = tab
            self.front = tab.id
            if d["url"] != "about:blank":
                tab.load(d["url"])
            return dict(tab=tab.id)
        if op == "size":
            self.size = [int(d["w"]), int(d["h"])]
            for tab in self.tabs.values():
                await tab.resize()
            return {}
        if op == "seen":
            return {}
        if op == "cookies":
            if "add" in d:
                await self.call("Storage.setCookies", cookies=d["add"])
                return dict(added=len(d["add"]))
            cookies = (await self.call("Storage.getCookies"))["cookies"]
            return dict(domains=list({c["domain"] for c in cookies}))
        if op == "reply":
            key = d.get("id") or (next(iter(self.prompts)) if len(self.prompts) == 1 else "")
            if key not in self.prompts:
                raise ValueError("No such prompt waiting")
            tab, q, _ = self.prompts[key]
            if "authChallenge" in q:
                credentials = dict(response="CancelAuth")
                if d["ok"]:
                    credentials = dict(response="ProvideCredentials", username=d["user"], password=d["password"])
                await tab.call("Fetch.continueWithAuth", requestId=q["requestId"], authChallengeResponse=credentials)
            elif "backendNodeId" in q:
                await tab.call("DOM.setFileInputFiles", backendNodeId=q["backendNodeId"], files=d["files"])
            else:
                await tab.call("Page.handleJavaScriptDialog", accept=d["ok"], promptText=d.get("text") or "")
            del self.prompts[key]
            return {}
        tab = self.tabs.get(d.get("tab"))
        if not tab:
            raise ValueError("Its tab is closed")
        if op == "close":
            await self.call("Target.closeTarget", targetId=tab.target)
            del self.tabs[tab.id]
            self.prompts = {k:v for k,v in self.prompts.items() if v[0] != tab}
            if self.front == tab.id:
                self.front = next(reversed(self.tabs), "")
        elif op == "select":
            await tab.call("Page.bringToFront")
            self.front = tab.id
        else:
            return await tab.request(d)
        return {}


def modifiers(d):
    mods = set(d.get("mods", []))
    return int("alt" in mods) + 2 * bool({"ctrl", "cmd"} & mods) + 8 * ("shift" in mods)


class Tab:
    def __init__(self, browser, target, session):
        self.browser, self.target, self.session = browser, target, session
        self.id = "tab" + target
        self.tried = set()
        self.frame = target
        self.context = None
        self.failed = False
        self.state = dict(tab=self.id, title="", url="about:blank", loading=False, progress=1, back=False, forward=False)

    async def call(self, method, **params):
        return await self.browser.call(method, self.session, **params)

    async def setup(self):
        await self.call("Page.enable")
        await self.call("Fetch.enable", handleAuthRequests=True)
        await self.call("Page.setInterceptFileChooserDialog", enabled=True)
        await self.call("Network.enable")
        await self.call("Network.setBlockedURLs", urls=["file:*", "chrome:*", "devtools:*"])
        for script in self.browser.config["scripts"]:
            await self.call("Page.addScriptToEvaluateOnNewDocument", source=script["code"])
        await self.resize()
        await self.call("Page.bringToFront")

    async def resize(self):
        w,h = self.browser.size
        await self.call("Emulation.setDeviceMetricsOverride", width=w, height=h, deviceScaleFactor=1, mobile=False)

    async def resume(self, request, url):
        with contextlib.suppress(RuntimeError, asyncio.TimeoutError):
            if self.browser.config["quiet"] and urlsplit(url).hostname not in ("127.0.0.1", "localhost", "::1"):
                await self.call("Fetch.failRequest", requestId=request, errorReason="BlockedByClient")
            else:
                await self.call("Fetch.continueRequest", requestId=request)

    def load(self, url):
        self.failed = False
        self.state.update(url=url, loading=True, progress=0)
        self.browser.background(self.navigate(url))

    async def navigate(self, url):
        try:
            result = await self.call("Page.navigate", url=url)
            if result.get("errorText") and result["errorText"] != "net::ERR_ABORTED":
                self.failed = True
                self.state.update(title="Couldn't open this page", loading=False, progress=1)
                page = self.browser.config["failure"].replace("{url}", html.escape(url)).replace("{why}", html.escape(result["errorText"]))
                await self.call("Page.setDocumentContent", frameId=self.frame, html=page)
        except (RuntimeError, asyncio.TimeoutError):
            self.state.update(loading=False)

    async def evaluate(self, d):
        if any(t == self for t,_,_ in self.browser.prompts.values()):
            raise ValueError("Answer the page's prompt first.")
        args = {}
        if d["world"] != "page":
            if self.context is None:
                result = await self.call("Page.createIsolatedWorld", frameId=self.frame, worldName="Emission")
                self.context = result["executionContextId"]
            args["contextId"] = self.context
        result = await self.call("Runtime.evaluate", expression="(async()=>{" + d["code"] + "\n})()",
                                 awaitPromise=True, returnByValue=True, userGesture=True, **args)
        if "exceptionDetails" in result:
            e = result["exceptionDetails"]
            raise ValueError(e.get("exception", {}).get("description", e["text"]))
        return dict(value=result["result"].get("value", "null"))

    async def shot(self, d):
        x,y,w,h = d.get("part", [0,0,*self.browser.size])
        if "size" in d:
            scale = d["size"][0] / w
        else:
            width, height = d["within"]
            scale = min(1, width/w, height/h)
        metrics = (await self.call("Page.getLayoutMetrics"))["cssVisualViewport"]
        clip = dict(x=x+metrics["pageX"], y=y+metrics["pageY"], width=w, height=h, scale=scale)
        image = (await self.call("Page.captureScreenshot", format="jpeg", quality=int(d["quality"]), clip=clip,
                                 captureBeyondViewport=True))["data"]
        mark = hashlib.sha256(image.encode()).hexdigest()
        if d.get("same") == mark:
            return dict(same=True)
        return {"image":image, "is":mark, "w":round(w*scale), "h":round(h*scale)}

    async def key(self, d):
        name, mods = d["name"], modifiers(d)
        codes = dict(Enter=13, Escape=27, Tab=9, Backspace=8, Delete=46, Space=32,
                     Left=37, Up=38, Right=39, Down=40, Home=36, End=35, PageUp=33, PageDown=34)
        key = "Arrow"+name if name in ("Up","Down","Left","Right") else " " if name=="Space" else name
        vk = codes.get(name, 0)
        code = name if name=="Space" else key
        if len(name) == 1:
            vk = ord(name.upper()) if name.isascii() else 0
            code = "Key"+name.upper() if name.isalpha() else "Digit"+name if name.isdigit() else ""
            if mods & 8:
                key = key.upper()
        text = "" if mods & 3 else "\r" if name=="Enter" else key if len(key)==1 else ""
        args = dict(key=key, code=code, modifiers=mods, windowsVirtualKeyCode=vk)
        await self.call("Input.dispatchKeyEvent", type="keyDown" if text else "rawKeyDown", text=text, **args)
        await self.call("Input.dispatchKeyEvent", type="keyUp", **args)

    async def mouse(self, d):
        path = d["path"] if d["op"]=="drag" else [(d["x"], d["y"])]
        button = d.get("button","left")
        async def event(kind, point, held=False, count=0):
            await self.call("Input.dispatchMouseEvent", type=kind, x=point[0], y=point[1],
                            button=button if held or count else "none", clickCount=count,
                            buttons=(4 if button=="middle" else 1) if held else 0, modifiers=modifiers(d))
        await event("mouseMoved", path[0])
        if d["op"]=="move":
            return
        for n in range(1, min(3,int(d.get("count",1)))+1):
            await event("mousePressed", path[0], True, n)
            await asyncio.sleep(min(5, max(0,d.get("press",0)/1000)))
            for p in path[1:]:
                await event("mouseMoved", p, True)
            await event("mouseReleased", path[-1], False, n)

    async def request(self, d):
        op = d["op"]
        if op == "load":
            self.load(d["url"])
        elif op == "reload":
            await self.call("Page.reload")
        elif op in ("back", "forward"):
            history = await self.call("Page.getNavigationHistory")
            i = history["currentIndex"] + (-1 if op=="back" else 1)
            if 0 <= i < len(history["entries"]):
                await self.call("Page.navigateToHistoryEntry", entryId=history["entries"][i]["id"])
        elif op == "eval":
            return await self.evaluate(d)
        elif op == "shot":
            return await self.shot(d)
        elif op == "pdf":
            result = await self.call("Page.printToPDF", printBackground=True)
            data = base64.b64decode(result["data"])
            if d["data"]:
                return dict(bytes=len(data), data=result["data"])
            dest = Path(d["path"])
            dest.parent.mkdir(parents=True, exist_ok=True)
            with dest.open("xb") as f:
                f.write(data)
            return dict(bytes=len(data))
        elif op == "key":
            await self.key(d)
        elif op == "char":
            await self.call("Input.insertText", text=d["text"])
        elif op in ("move","click","drag"):
            await self.mouse(d)
        else:
            raise ValueError("Unknown page request: " + op)
        return {}


LOCAL = "This device"


class Driver:
    """Only the person's pane can request a network change (control.blood).
    A new browser process uses the same Bot profile with the chosen proxy.
    No debugging endpoint is involved in the SSH connection.
    """
    def __init__(self, config):
        self.config = config
        self.browser = None
        self.route = LOCAL
        self.tunnel = None
        self.changing = False

    def nodes(self):
        at = os.getenv("BAUDE_HOSTS_HOME")
        choices = {}
        if at or not self.config["quiet"]:
            path = Path(at or Path.home()/".config/baude-blood")/"hosts.json"
            with contextlib.suppress(OSError, ValueError):
                for h in json.loads(path.read_text()).get("hosts", []):
                    w = h.get("where", {})
                    dest = w.get("dest")
                    if w.get("via")=="ssh" and not h.get("off") and dest and not dest.startswith("-"):
                        choices.setdefault(dest, h.get("alias") or h.get("name") or dest)
        return [[LOCAL,LOCAL], *sorted(choices.items(), key=lambda item:item[1].casefold())]

    async def end(self):
        if self.browser:
            await self.browser.end()
        if self.tunnel:
            self.tunnel.stdin.close()
            try:
                await asyncio.wait_for(self.tunnel.wait(), 2)
            except asyncio.TimeoutError:
                self.tunnel.kill()
                await self.tunnel.wait()
            self.tunnel = None

    async def connect(self, node):
        if self.config["quiet"] and not os.getenv("BAUDE_SSH"):
            raise ValueError("A test reaches no host")
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            address = "127.0.0.1:%d" % sock.getsockname()[1]
        self.tunnel = await asyncio.create_subprocess_exec(
            os.getenv("BAUDE_SSH") or "/usr/bin/ssh", "-T", "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes", "-oExitOnForwardFailure=yes",
            "-oConnectTimeout=10", "-oControlMaster=no", "-oControlPath=none",
            "-D", address, "--", node, "printf R; cat >/dev/null",
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
        ready = await asyncio.wait_for(self.tunnel.stdout.read(1), 12)
        if ready != b"R":
            raise ValueError("Could not connect to that Exit Node.")
        return ["--proxy-server=socks5://" + address, "--proxy-bypass-list=<-loopback>",
                "--disable-quic", "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"]

    async def switch(self, node):
        self.changing = True
        try:
            old = self.browser
            await self.end()
            flags = await self.connect(node) if node != LOCAL else []
            new = Browser(self.config)
            self.browser = new
            await new.start(flags)
            self.route = node
            if old:
                new.size = old.size
                for tab in old.tabs.values():
                    ident = (await new.request(dict(op="open", url=tab.state["url"])))["tab"]
                    restored = new.tabs.pop(ident)
                    restored.state["tab"] = restored.id = tab.id
                    new.tabs[tab.id] = restored
                if old.front in new.tabs:
                    await new.request(dict(op="select", tab=old.front))
        finally:
            self.changing = False

    async def request(self, d):
        if self.changing:
            raise RuntimeError("The browser is changing networks.")
        if d["op"] == "exit":
            choices = self.nodes()
            node = d.get("node")
            if node:
                if node not in [n for n,_ in choices]:
                    raise ValueError("Unknown Exit Node")
                await self.switch(node)
            return dict(exit_node=self.route, exit_nodes=choices)
        if self.tunnel and self.tunnel.returncode is not None:
            raise RuntimeError("SSH route disconnected. Choose a network to reconnect.")
        return await self.browser.request(d)


async def main():
    os.umask(0o077)
    reader, writer = await asyncio.open_unix_connection(sock=socket.socket(fileno=0), limit=LIMIT)
    init = await reader.readline()
    config = json.loads(init.split(b" ",1)[1])
    browser = Driver(config)
    error = ""
    try:
        try:
            if config["far"]:
                raise RuntimeError("Linux Emission needs its own Bot profile.")
            await browser.switch(LOCAL)
        except Exception as e:
            error = str(e) or "Chromium could not start."
        async def answer(key, data):
            try:
                reply = {"error": error} if error else await browser.request(json.loads(data))
            except Exception as e:
                reply = {"error": str(e) or "Chromium did not answer."}
            writer.write(key + b" " + json.dumps(reply).encode() + b"\n")
            await writer.drain()
        tasks = set()
        while line := await reader.readline():
            task = asyncio.create_task(answer(*line.split(b" ", 1)))
            tasks.add(task)
            task.add_done_callback(tasks.discard)
        for task in tasks:
            task.cancel()
    finally:
        await browser.end()
        writer.close()


if __name__ == "__main__":
    if len(sys.argv) > 1:
        read, write = map(int, sys.argv[1:3])
        os.dup2(read, 3)
        os.dup2(write, 4)
        os.closerange(5, max(read,write)+1)
        os.execv(sys.argv[3], sys.argv[3:])
    asyncio.run(main())
