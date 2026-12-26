"""Blood's ButterBench. Use an opt-in rig and Baude's own judge."""
import os, pathlib, sys, subprocess, time, json
ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = ROOT / ".tmp/butterbench"
PROFILES = "slow steady fast varying fling wheel".split()
KINDS = "text pictures media mixed".split()

def profiles():
    return os.environ.get("PROFILES", " ".join(PROFILES)).split()

def kinds():
    return os.environ.get("KINDS", " ".join(KINDS)).split()

def rounds():
    count = int(os.environ.get("ROUNDS", "1"))
    if count < 1:
        sys.exit("ROUNDS must be positive")
    return range(1, count+1)

def output(app, kind, profile, lap):
    folder = OUT if len(rounds()) == 1 else OUT / f"round-{lap}"
    return folder / f"{app}-{kind}-{profile}.csv"

def start(app, kind, profile, lap):
    path = output(app,kind,profile,lap)
    path.parent.mkdir(exist_ok=True, parents=True)
    path.unlink(missing_ok=True)
    path.with_suffix(".load").write_text(subprocess.check_output(["uptime"],text=True))
    print(path.relative_to(OUT),flush=True)
    return path

def finish(path, csv):
    if not csv.startswith("kind,") or "\nR," not in csv:
        raise ValueError(f"No visible rows in {path}")
    path.write_text(csv)
    with path.with_suffix(".load").open("a") as out:
        subprocess.run(["uptime"], stdout=out)

def details(path):
    import re
    rows = [dict((k,int(v)) for k,v in re.findall(r"(\w+)=(\d+)", line))
            for line in path.read_text().splitlines() if line.startswith("# passes=")]
    if not rows:
        return 0,""
    extra = sum(r["passes"]>1 for r in rows)
    upload = max(r.get("upload_ns",0) for r in rows) / 1e6
    note = f" max upload {upload:.1f}ms" if upload else ""
    web = re.search(r"^# web (.+)$", path.read_text(),re.M)
    if web:
        note += " "+web[1]
    elif "decode_ns" in rows[0]:
        if path.stem.startswith("phone-"):
            worst = max((b["decode_ns"]-a["decode_ns"] for a,b in zip(rows,rows[1:])),default=0)
            note += f" max background decode {worst/1e6:.1f}ms decoded={rows[-1]['decoded']-rows[0]['decoded']}"
        for field in ("film","gif","stopped"):
            note += f" {field}={rows[-1][field]-rows[0][field]}"
    display = path.with_suffix(".display")
    if display.exists():
        rate = re.search(r"renderFrameRate ([0-9.]+)",display.read_text())
        if rate:
            note += f" {float(rate[1]):.1f}Hz"
    memory = path.with_suffix(".memory")
    if memory.is_file():
        value = re.search(r"TOTAL PSS:\s*([0-9,]+)", memory.read_text())
        if value:
            note += f" PSS {int(value[1].replace(',',''))/1024:.1f}MiB"
    return extra,note

def table(paths):
    import re
    tool = pathlib.Path(os.environ.get("BUTTER_JUDGE",ROOT/"test/butter_judge.py"))
    print(f"{'app-kind-profile':32} frames    p95    max err/px blind 2+steps load result")
    failed = False
    scores = {}
    for path in paths:
        if not path.exists():
            print(path.stem, "missing")
            failed = True
            continue
        result = subprocess.run([sys.executable,"-I",str(tool),str(path),"--json"],text=True,stdout=subprocess.PIPE)
        s = json.loads(result.stdout)
        extra,note = details(path)
        loads = [float(n) for n in re.findall(r"load averages?:\s*([0-9.]+)", path.with_suffix(".load").read_text())]
        load = max(loads) if len(loads)==2 else float("inf")
        verdict = "busy" if load > 15 else "fail" if result.returncode else "pass"
        if verdict == "pass" and path.stem == "phone-pictures-fling" and s["over_25ms"]:
            verdict = "over 25ms"
        if verdict != "busy" and path.stem.split("-")[1] in ("media","mixed"):
            for field in ("film","gif"):
                frames = re.search(rf" {field}=(\d+)", note)
                if not frames or int(frames[1]) < 2:
                    verdict = "missing playback"
            if path.stem.startswith("phone-") and path.stem.endswith(("-steady","-fast","-fling")):
                players = path.with_suffix(".players")
                if not players.exists() or "released film " not in players.read_text():
                    verdict = "no film release"
        failed |= verdict != "pass"
        if verdict in ("pass","fail"):
            scores.setdefault(path.stem, []).append(s["dt_p95"])
        print(f"{path.stem:32} {s['frames']:6} {s['dt_p95']:6} {s['dt_max']:6} {s['err_max_px']:6} {s['blind_frames']:5} {extra:7} {load:4.1f} {verdict}{note}")
    if len(rounds()) > 1:
        from statistics import median
        for name, times in scores.items():
            print(f"{name:32} p95 median {median(times):5.1f} ms from {len(times)}/{len(rounds())} quiet rounds")
    return failed

def other(app):
    sys.path.insert(0,str(ROOT/"test"))
    from person import Desktop, Web, rigs
    rigs.turn("butterbench "+app)
    rig = rigs.Rig(f"butter{os.getpid()}")
    try:
        rig.up(owner=os.getpid())
        for kind in kinds():
            name = f"{app}-{kind}"
            with (Desktop(rig,name=name) if app=="mac" else Web(rig,name=name)) as p:
                p.go("Harbour "+kind)
                if kind != "text":
                    p.press("Show more")
                    time.sleep(.8)
                    p.shot(f"butter-{app}-{kind}.png")
                for lap,profile in trials():
                    path = start(app,kind,profile,lap)
                    if app=="web":
                        csv = p.js(f"bloodButter({json.dumps(profile)})")
                    else:
                        log = rig.root/"apps"/name/"log"
                        # The test driver's full scene dumps serialize every row
                        # to a pipe. The benchmark already captures visible rows.
                        p.drawn_so_far(mute=36)
                        offset = log.stat().st_size
                        p.verb("call ButterBench "+profile)
                        end = time.time()+35
                        while time.time()<end:
                            with log.open("rb") as stream:
                                stream.seek(offset)
                                csv = stream.read().decode(errors="replace").partition("kind,t_ms,")[2]
                            if "\n\n" in csv:
                                break
                            time.sleep(.25)
                        csv = "kind,t_ms," + csv.partition("\n\n")[0]
                    finish(path,csv)
    finally:
        if rig.d:
            rig.down()

def trials():
    for lap in rounds():
        for profile in profiles():
            yield lap,profile

def main():
    os.environ["BAUDE_BUTTER"]="1"
    if not set(profiles())<=set(PROFILES) or not set(kinds())<=set(KINDS):
        sys.exit("Unknown profile or chat kind")
    apps = sys.argv[1:] or ["phone","mac","web"]
    failed = False
    for app in apps:
        if app not in ("phone","mac","web"):
            sys.exit("usage: python3 -I test/butterbench.py [phone] [mac] [web]")
        paths = [output(app,kind,profile,lap) for kind in kinds() for lap,profile in trials()]
        if not os.environ.get("REPORT_ONLY"):
            for path in paths:
                path.unlink(missing_ok=True)
            if app=="phone":
                avd = os.environ.get("BUTTER_AVD","blood-chats")
                failed |= subprocess.call([sys.executable,"-I",str(ROOT/"test/phone.py"),"butterbench","--avd",avd]) != 0
            else:
                other(app)
        failed |= table(paths)
    return int(failed)

if __name__=="__main__":
    sys.exit(main())
