"""The made-up Codex (.tmp/reference-bins/fake-codex) with more it can be asked for, by a word in what's sent. No model, no account, no network.

  LOG        its own log goes to stderr as Codex's does, and that its model isn't one the account can use, twice
  LOOK       it reads a file, lists a folder, searches, runs a command its host can't parse, and one that's long
  PARAGRAPH  it thinks, then says a hundred words, a word at a time
  DRAWS      it changes a file, fails at another (its log says so too), looks at a picture (lamp.png), searches the web, compacts, and says a line of its own app's markup
  STRAY      its log says it wrote to a command that had ended, and the turn goes on
  SITEUP     it makes a ChatGPT Site and deploys it: pending at first, then up at an address its structured result has the title of
  CITE       a reply that cites a file as Codex's own app has it, a few letters at a time
  TAKEN      another Codex still writes to this thread: each layer of it says so, and the turn never starts
  `login` prints a page to sign in at, or with --device-auth a page and a code; signed in once a file `let-in` is beside its bin.
  RUN        a command it asks about first, in Manual. Interrupted there and gone on with, it tries the command again."""
import json, os, subprocess, sys, threading, time

WORDS = " ".join(f"word{i}" for i in range(1, 101))
LONG = "for f in *.py; do " + " && ".join(f"python3 -m compileall -q part{i}/$f" for i in range(1, 30)) + "; done"
CITED = "The lamp's hours are in :codex-file-citation{path=\"docs/hours.md\" purpose=\"output\"} now, by the week."
LOOKS = [("cat lamp.py", [{"type": "read", "name": "lamp.py", "path": "lamp.py", "command": "cat lamp.py"}]),
         ("ls docs", [{"type": "listFiles", "path": "docs", "command": "ls docs"}]),
         ("rg wick docs", [{"type": "search", "query": "wick", "path": "docs", "command": "rg wick docs"}]),
         ("/bin/zsh -lc 'make lamp'", [{"type": "unknown", "command": "/bin/zsh -lc 'make lamp'"}]),
         (LONG, [{"type": "unknown", "command": LONG}])]


SITE = "https://garden-planner-12.example-0001.chatgpt.site"
SITE_CALLS = [("create_site", {"title": "Garden planner", "slug": "garden-planner-12"}, "Site created.", {}),
              ("save_version_and_deploy_private", {}, "Deployment pending.", {"status": "pending"}),
              ("get_deployment_status", {}, f"Site URL: {SITE}", {"url": SITE, "title": "Garden  planner"})]

CHANGED = {"path": "lamp.py", "kind": {"type": "update"}, "diff": "@@ -1,2 +1,2 @@\n-oil = 0\n+oil = 1\n wick = 2\n"}
DRAWN = "It's changed.\n\n::browser-complete{title=\"Done\"}\n\nAnd looked at."


def login():
    """Codex's own sign-in: its words, and an account kept as it's let in. Nothing is opened or asked."""
    if "--device-auth" in sys.argv:
        print("Follow these steps to sign in with ChatGPT using device code authorization:\n\n1. Open this link in your browser and sign in to your account\n   https://auth.openai.com/codex/device\n\n2. Enter this one-time code (expires in 15 minutes)\n   LAMP-0127\n", flush=True)
    else:
        print("Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://auth.openai.com/oauth/authorize?response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&state=lamp", flush=True)
    let_in = os.path.join(os.path.dirname(os.environ["BAUDE_CODEX"]), "let-in")
    for _ in range(1200):
        if os.path.exists(let_in):
            with open(os.path.join(os.environ["CODEX_HOME"], "auth.json"), "w") as f: json.dump({"tokens": {"access_token": "pretend"}}, f)
            return print("Successfully logged in", flush=True)
        time.sleep(0.1)
    sys.exit("Error: nobody signed in")


def main():
    if "login" in sys.argv[2:]: return login()
    codex = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    now = {"said": "", "model": "", "stopped": False, "asking": False}

    def goes_in():
        for line in sys.stdin:
            m = json.loads(line)
            p = m.get("params") or {}
            if p.get("model"): now["model"] = p["model"]
            if m.get("method") == "turn/interrupt": now["stopped"] = now["asking"]
            if m.get("method") == "turn/start":
                texts = [i for i in p.get("input", []) if i.get("text")]
                if now["stopped"] and texts: texts[-1]["text"] += "\nRUN"
                now["stopped"] = now["asking"] = False
                now["said"] = "\n".join(i["text"] for i in texts)
                if "TAKEN" in now["said"]:
                    why = f"thread-store conflict: thread {p.get('threadId')} already has an active writer"
                    for target in ("codex_core::rollout", "codex_app_server"): log("ERROR", target, why)
                    print(json.dumps({"id": m["id"], "error": {"code": -32603, "message": f"failed to start turn: {why}"}}), flush=True)
                    continue
                line = json.dumps(m) + "\n"
            codex.stdin.write(line)
            codex.stdin.flush()
        codex.stdin.close()

    def out(method, **params): print(json.dumps({"method": method, "params": params}), flush=True)

    def log(level, target, message): print(json.dumps({"timestamp": "2026-12-25T10:00:00Z", "level": level, "target": target, "fields": {"message": message}}), file=sys.stderr, flush=True)

    threading.Thread(target=goes_in, daemon=True).start()
    for line in codex.stdout:
        m = json.loads(line)
        what, p = m.get("method", ""), m.get("params") or {}
        item, at = p.get("item") or {}, {k: p[k] for k in ("threadId", "turnId") if k in p}
        if what == "item/commandExecution/requestApproval": now["asking"] = True
        if "CITE" in now["said"] and (what == "item/agentMessage/delta" or item.get("type") == "agentMessage"):
            if what == "item/agentMessage/delta": continue
            if what == "item/started":
                print(line, end="", flush=True)
                for n in range(0, len(CITED), 4):
                    out("item/agentMessage/delta", **at, itemId=item["id"], delta=CITED[n:n + 4])
                    time.sleep(0.08)
                continue
            item["text"] = CITED
            line = json.dumps(m) + "\n"
        if "PARAGRAPH" in now["said"] and (what == "item/agentMessage/delta" or item.get("type") == "agentMessage"):
            if what == "item/agentMessage/delta": continue
            if what == "item/started":
                think = {"type": "reasoning", "id": item["id"] + "t", "summary": [], "content": []}
                out("item/started", **at, item=think)
                out("item/completed", **at, item=dict(think, summary=["Counting the words"]))
                print(line, end="", flush=True)
                for w in WORDS.split(" "):
                    out("item/agentMessage/delta", **at, itemId=item["id"], delta=w if w == "word1" else " " + w)
                    time.sleep(0.02)
                continue
            item["text"] = WORDS
            line = json.dumps(m) + "\n"
        print(line, end="", flush=True)
        if what != "turn/started": continue
        at = {"threadId": p["threadId"], "turnId": p["turn"]["id"]}
        if "STRAY" in now["said"]: log("ERROR", "codex_core::tools::router", "error=write_stdin failed: Unknown process id 4242")
        if "LOG" in now["said"]:
            log("WARN", "codex_core::models_manager", "Unknown model lampwick-1 is used. This will use fallback model metadata.")
            log("ERROR", "codex_otel::events", "failed to send analytics: connection refused")
            for _ in range(2): log("WARN", "codex_core::client", f"The '{now['model']}' model is not supported when using Codex with a ChatGPT account")
        if "DRAWS" in now["said"]:
            def item(id, **it):
                out("item/started", **at, item={"id": f"{p['turn']['id']}-{id}", "status": "inProgress", **{k: v for k, v in it.items() if k not in ("status", "results")}})
                out("item/completed", **at, item={"id": f"{p['turn']['id']}-{id}", **it})
            item("d1", type="fileChange", changes=[CHANGED], status="completed")
            print("2026-12-25T10:00:00.022626Z ERROR codex_core::tools::router: error=apply_patch verification failed: Failed to find expected lines in gate.py", file=sys.stderr, flush=True)
            item("d2", type="fileChange", changes=[dict(CHANGED, path="gate.py")], status="failed")
            item("d3", type="imageView", path=os.path.join(os.getcwd(), "lamp.png"))
            item("d4", type="webSearch", query='"tower clock" OR "station clock"', results=[{"url": "https://example.com/escapement", "title": "The **escapement**"}])
            item("d5", type="contextCompaction")
            item("d6", type="agentMessage", text=DRAWN)
        if "SITEUP" in now["said"]:
            for n, (tool, given, text, more) in enumerate(SITE_CALLS):
                it = {"type": "mcpToolCall", "id": f"{p['turn']['id']}-s{n}", "server": "codex_apps", "tool": f"sites.{tool}", "arguments": given, "status": "inProgress"}
                out("item/started", **at, item=it)
                out("item/completed", **at, item=dict(it, status="completed", result={"content": [{"type": "text", "text": text}], "structuredContent": more}))
            out("item/completed", **at, item=dict(type="agentMessage", id=f"{p['turn']['id']}-s9", text=f"It's up at {SITE}/. The beds are at {SITE}/beds.html, the rest [in the garden]({SITE})."))
        if "LOOK" in now["said"]:
            for n, (command, parts) in enumerate(LOOKS):
                it = {"type": "commandExecution", "id": f"{p['turn']['id']}-{n}", "command": command, "cwd": "/", "commandActions": parts, "status": "inProgress"}
                out("item/started", **at, item=it)
                out("item/completed", **at, item=dict(it, status="completed", aggregatedOutput="done\n", exitCode=0))


main()
