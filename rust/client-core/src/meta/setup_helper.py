# Meta's model-setup tools for the Rust app (client_core::meta::setup): run as
#   python3 -I -c <this> <repo> <tool> <args json>
# with Baude's own model code (baudelib.providers, models, modelfiles), so what they find and do is the Python app's.
# It writes JSON lines: {"ask": text, "yes": label} (the user's asked: "y" or "n" comes back on stdin),
# {"text"} / {"error"} / {"data"} (the tool's answer), then, for what goes on in the background (fetch_model,
# build_apple_adapter), {"progress": done, "total"} and {"note"} till it's over.
import json
import os
import re
import sys
import urllib.parse

sys.path.insert(0, sys.argv[1])
from baudelib import modelfiles, providers as providerslib, wording  # noqa: E402
from baudelib import models as modelslib  # noqa: E402

tool, args = sys.argv[2], json.loads(sys.argv[3])
FETCHES = json.loads(os.environ.get("BAUDE_META_FETCHES") or "[]")


def out(**kw):
    sys.stdout.write(json.dumps(kw) + "\n")
    sys.stdout.flush()


def confirm(text, yes):
    out(ask=text, yes=yes)
    return sys.stdin.readline().strip() == "y"


def settings():
    path = os.path.join(os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config"), "baude", "settings.json")
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return {}


def files_report(where, kind, host):
    gb = wording.format_bytes(where["size"], "decimal")
    if kind == "ollama":
        lines = [f"Ollama model {where['name']} on {host}, {gb}: Ollama's models folder {where['dir']}",
                 f"  manifest: {where['manifest']}"]
        lines += [f"  blob: {b['path']}" + (f" ({b['size']:,} bytes)" if b["size"] is not None else " (missing)")
                  for b in where["blobs"]]
        lines.append("  (copied to the same places under another Ollama's models folder, that Ollama lists it)")
    else:
        lines = [f"MLX model {where['repo']} on {host}, {gb}: snapshot {where['dir']}"]
        lines += [f"  {f['name']} ({f['size']:,} bytes)" for f in where["files"]]
        lines.append("  (copied to models--<org>--<name>/snapshots/<revision>/ in another Hugging Face cache, with "
                     "refs/main naming the revision, it's found there)")
    return "\n".join(lines)


def models_report():
    found = {p["id"]: p for p in providerslib.found(wait=providerslib.TIMEOUT * 3 + 2, max_age=0)}
    lines = []
    o, where = found.get("ollama") or {}, providerslib.ollama_install()
    installed = ", ".join(x for x in (where["exe"], where["app"]) if x)
    if o and not o.get("error"):
        lines.append(f"Ollama {o.get('version') or ''}: running at {o['url']}" + (f" (installed: {installed})"
                                                                                  if installed else "") +
                     f"; {len(o['models'])} models" + (":" if o["models"] else ""))
        for m in o["models"]:
            notes = [f"window {m['window']:,}" + (" (too small for pi's tools: raise Ollama's context length)"
                                                   if m["window"] < 8192 else ""),
                     "tools" if m.get("tools") else "no tools", *(["thinks"] if m.get("thinking") else []),
                     *(["sees images"] if "image" in (m.get("input") or ()) else [])]
            size = f"{wording.format_bytes(m['size'], 'decimal')}, " if m.get("size") else ""
            lines.append(f"  {m['resolvedModel']}: {size}{', '.join(notes)}")
    elif installed:
        lines.append(f"Ollama: installed ({installed}) but {(o or {}).get('error') or 'not running'}: the user opens "
                     "it (or runs ollama serve)")
    else:
        lines.append("Ollama: not installed (ollama.com/download: the user installs it)")
    mlx = found.get("mlx") or {}
    have = {m["value"] for m in mlx.get("models") or []}
    lines.append("MLX (pi-claude): " + (f"can't run yet: {mlx['error']}; " if mlx.get("error") else "") +
                 (", ".join(f"{m['displayName']} ({'downloaded' if m['value'] in have else 'not downloaded'})"
                            for m in modelslib.MLX_OWN + modelslib.mlx_added()) or "no models named"))
    extra = [m for m in providerslib.mlx_downloaded() if not m["added"]]
    if extra:
        lines.append("  also downloaded, listed as found (add_mlx_model names one, or says it thinks): " + ", ".join(
            f"{m['repo']} ({m['where']}, {wording.format_bytes(m['size'], 'decimal')}{', sees images' if m['vision'] else ''})"
            for m in extra))
    lines.append("  looked for in: the Hugging Face cache (" + modelslib.hf_hub() + ")" +
                 "".join(f", {d}" for d in modelslib.mlx_dirs()) + " (settings.json's mlx_dirs adds folders)")
    if sys.platform == "darwin":
        st = providerslib.apple_status()
        state = "built" if st["built"] else {"building": "building now", "failed": "its build failed"}.get(
            st["build"], "not built")
        need = ".".join(map(str, providerslib.APPLE_NEEDS))
        lines.append(f"Apple's on-device model (apple-claude): {state}; macOS {st['macos']}" +
                     ("" if st["fits"] else f", it needs {need}") +
                     ("" if st["swift"] else "; no swift (Xcode's command line tools)") +
                     ("" if st["built"] or st["build"] else " (build_apple_adapter)"))
        if st["build"] == "failed" and st["log"]:
            lines.append("  its build's last lines: " + " | ".join(st["log"][-6:]))
    for f in FETCHES:
        lines.append(f"Fetching {f['model']} from {f['host']}: " + (
            f"{wording.format_bytes(f['done'], 'decimal')} of {wording.format_bytes(f['total'], 'decimal')}"
            if f["state"] == "copying" and f["total"] else f["state"]) +
            (f" ({f['error']})" if f.get("error") else ""))
    if hosts := modelfiles.hosts():
        lines.append("Other hosts with models (fetch_model copies one here; model_files says where its files are): " +
                     ", ".join(sorted(hosts)))
    for pid, p in found.items():
        if pid.startswith("openai/"):
            lines.append(f"{p['name']} ({p['url']}): " + (p["error"] or f"{len(p['models'])} models: " +
                                                           ", ".join(m["resolvedModel"] for m in p["models"][:10])))
    if not any(pid.startswith("openai/") for pid in found):
        lines.append("OpenAI-compatible servers: none added (add_endpoint)")
    return "\n".join(lines)


def ollama_names():
    p = providerslib.ollama()
    if p["error"]:
        raise ValueError(f"Ollama {p['error']}.")
    try:
        tags = providerslib.fetch(p["url"] + "/api/tags") or {}
    except (OSError, ValueError) as e:
        raise ValueError(f"Ollama didn't list its models: {e}")
    return {m.get("name"): m.get("size") or 0 for m in tags.get("models") or [] if isinstance(m, dict)}


def ollama_named(asked, have):
    return list(dict.fromkeys(m if m in have or f"{m}:latest" not in have else f"{m}:latest" for m in asked))


def local_models():
    out(text=models_report())


def check_models():
    asked = [str(m) for m in args.get("models") or []]
    have = ollama_names()
    names = ollama_named(asked, have)
    if missing := [m for m in names if m not in have]:
        raise ValueError(f"Ollama has no {', '.join(missing)}: it has {', '.join(have) or 'none'}.")
    lines, bad = [], 0
    for name in names or list(have):
        verdict, said = providerslib.ollama_check(name)
        bad += verdict == "unhealthy"
        lines.append(f"{name}: {verdict}" + (f": {said}" if said else ""))
    out(text="\n".join(lines) + (f"\n{bad} unhealthy: prune_models removes them (the user's asked). "
                                 "An unsure one may be fine: say so, don't prune it." if bad else ""))


def prune_models():
    names = list(dict.fromkeys(str(m) for m in args.get("models") or []))
    if not names:
        raise ValueError("Name the models to remove.")
    have = ollama_names()
    names = ollama_named(names, have)
    if missing := [m for m in names if m not in have]:
        raise ValueError(f"Ollama has no {', '.join(missing)}: nothing was removed.")
    listed = ", ".join(f"{m} ({wording.format_bytes(have[m], 'decimal')})" if have[m] else m for m in names)
    if not confirm(wording.say("meta_asks.remove_models", n=len(names), models=listed), wording.say("common.remove")):
        return out(text="The user said no: nothing was removed.")
    done, failed = [], []
    for m in names:
        try:
            providerslib.ollama_delete(m)
            done.append(m)
        except OSError as e:
            failed.append(f"{m} ({e})")
    providerslib.found(max_age=0)
    out(text=(f"Removed {', '.join(done)}." if done else "Nothing was removed.") +
        (f" Not removed: {'; '.join(failed)}." if failed else ""))


def add_mlx_model():
    repo = str(args.get("repo") or "").strip()
    found = {m["repo"]: m for m in providerslib.mlx_downloaded()}
    if repo not in found:
        raise ValueError(f"No MLX model {repo!r} is downloaded: local_models lists those that are.")
    if found[repo]["added"]:
        raise ValueError(f"{repo} is one of MLX's models already.")
    listed = modelslib.mlx_list()
    was = next((x["value"] for x in listed if x["repo"] == repo and x.get("found")), None)
    taken = {x["value"] for x in listed if x["value"] != was}
    value = base = was or "mlx-" + re.sub(r"[^a-z0-9.]+", "-", repo.split("/")[-1].lower()).strip("-")
    n = 2
    while value in taken:
        value, n = f"{base}-{n}", n + 1
    shown = str(args.get("name") or "").strip() or repo.split("/")[-1]
    entry = {"value": value, "repo": repo, "displayName": shown,
             "input": ["text", "image"] if found[repo]["vision"] else ["text"]} | \
        ({"thinking": True} if args.get("thinking") else {})
    out(data={"entry": entry, "shown": shown})


def add_endpoint():
    name, url = str(args.get("name") or "").strip(), str(args.get("url") or "").strip().rstrip("/")
    key_env = str(args.get("key_env") or "").strip().lstrip("$")
    window = args.get("window") if isinstance(args.get("window"), int) and args["window"] > 0 else None
    parts = urllib.parse.urlsplit(url)
    if not name or parts.scheme not in ("http", "https") or not parts.hostname:
        raise ValueError("An endpoint needs a name, and its URL (http:// or https://, to its /v1).")
    if parts.username or parts.password or parts.query or parts.fragment:
        raise ValueError("Give the URL with no name, password or query in it: a key goes in key_env.")
    if key_env and (not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", key_env) or key_env not in os.environ):
        raise ValueError("key_env is the name of an environment variable here that holds the key (not the key): "
                         f"there's no {key_env!r}.")
    base = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")[:24] or "server"
    taken = {e.get("id") for e in settings().get("endpoints") or [] if isinstance(e, dict)}
    eid, n = base, 2
    while eid in taken:
        eid, n = f"{base}-{n}", n + 1
    ep = {"id": eid, "name": name, "url": url} | ({"key": f"${key_env}"} if key_env else {}) | \
        ({"window": window} if window else {})
    if key_env or not providerslib.local_url(url):
        where = parts.hostname + (f":{parts.port}" if parts.port else "")
        asked = wording.say("meta_asks.add_server_key", name=name, where=where, variable=key_env) if key_env else \
            wording.say("meta_asks.add_server", name=name, where=where)
        if not confirm(asked, wording.say("common.add")):
            return out(text="The user said no: nothing was added.")
    there = None
    for try_url in [url] + ([url + "/v1"] if not url.endswith("/v1") else []):
        there = providerslib.endpoint(providerslib.endpoints({"endpoints": [ep | {"url": try_url}]})[0])
        if not there["error"]:
            return out(data={"entry": ep | {"url": try_url}, "models": [m["resolvedModel"] for m in there["models"]]})
    raise ValueError(f"{name} {there['error']}: not added.")


def model_files():
    model, host, kind = str(args.get("model") or "").strip(), str(args.get("host") or "").strip(), args.get("kind")
    if modelfiles.is_here(host):
        errors = []
        for k in [kind] if kind else ["ollama", "mlx"]:
            try:
                where = modelfiles.ollama_where(model) if k == "ollama" else modelfiles.mlx_where(model)
                return out(text=files_report(where, k, "this machine"))
            except ValueError as e:
                errors.append(str(e))
        raise ValueError("; ".join(errors))
    k, where = modelfiles.remote_where(modelfiles.member_of(host), model, kind)
    out(text=files_report(where, k, host))


def fetch_model():
    model, host, kind = str(args.get("model") or "").strip(), str(args.get("host") or "").strip(), args.get("kind")
    member = modelfiles.member_of(host)
    k, where = modelfiles.remote_where(member, model, kind)
    if any(f["host"] == host and f["model"] == model and f["state"] in ("starting", "copying") for f in FETCHES):
        return out(text=f"{model} is being fetched from {host} already: local_models says how it's going.")
    if k == "ollama" and providerslib.ollama()["error"]:
        raise ValueError("Ollama isn't running here: the user opens it (or runs ollama serve) first.")
    mine = k == "ollama" and where["name"] in ollama_names()
    size = f"{where['size'] / 1e9:.1f}"
    asked = wording.say("meta_asks.copy_mlx", model=model, size=size, host=host, hub=modelslib.hf_hub()) \
        if k != "ollama" else \
        wording.say("meta_asks.copy_ollama_replacing", model=model, size=size, host=host, name=where["name"]) \
        if mine else wording.say("meta_asks.copy_ollama", model=model, size=size, host=host)
    if not confirm(asked, wording.say("common.copy")):
        return out(text="The user said no: nothing was copied.")
    out(text=f"Copying {model} from {host} in the background; you're told when it's done "
             "(local_models says how it's going).", fetch={"host": host, "model": model, "kind": k,
                                                           "total": where["size"]})
    try:
        got = modelfiles.ollama_fetch(member, model, lambda done, _t, _w: out(progress=done)) if k == "ollama" else \
            modelfiles.mlx_fetch(member, model, lambda done, _t, _w: out(progress=done))
        providerslib.found(max_age=0)
        out(state="done", note=f"(fetched {model} from {host}: " + (f"Ollama has it as {got}.)" if k == "ollama" else
                                                                    f"in {got}; it's listed among MLX's models.)"))
    except Exception as e:  # noqa: BLE001 (any way it ends: said, never left "copying")
        out(state="failed", error=str(e) or type(e).__name__,
            note=f"(fetching {model} from {host} failed: {str(e) or type(e).__name__})")


def build_apple_adapter():
    st = providerslib.apple_status()
    if sys.platform != "darwin":
        raise ValueError("apple-claude runs on macOS only.")
    if st["built"]:
        return out(text=f"apple-claude is built already ({st['exe']}).")
    if st["build"] == "building":
        return out(text="It's building already: local_models says how it's going.")
    if not st["fits"]:
        raise ValueError(f"Apple's on-device model needs macOS {'.'.join(map(str, providerslib.APPLE_NEEDS))} "
                         f"or later; this is {st['macos'] or 'older'}.")
    if not st["swift"]:
        raise ValueError("There's no swift here: the user installs Xcode, or its command line tools "
                         "(xcode-select --install), first.")
    if not confirm(wording.say("meta_asks.build_apple"), wording.say("meta_asks.build")):
        return out(text="The user said no: nothing was built.")
    import threading
    over = threading.Event()
    result = []

    def built(ok):
        result.append(ok)
        over.set()
    if not providerslib.apple_build(built):
        raise ValueError("It couldn't be started: local_models says why.")
    out(text="Building apple-claude in the background; you're told when it's done.")
    over.wait()
    out(note="(apple-claude " + ("built: Apple's model is in the pickers.)" if result and result[0] else
                                 "didn't build: local_models has its last lines.)"))


try:
    globals()[tool]()
except ValueError as e:
    out(error=str(e))
except Exception as e:  # noqa: BLE001
    out(error=f"{type(e).__name__}: {e}")
