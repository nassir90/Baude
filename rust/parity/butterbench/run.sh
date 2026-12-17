#!/bin/bash
# ButterBench: every input profile played on a chat from a cold start, each judged and graphed.
#   run.sh <frontend binary> <session id> <out dir> [profiles...]
# The binary takes --session ID --scene butterbench:PROFILE --snapshot PATH and writes $BAUDE_SCROLL_PROBE
# (frontend-gpui does; any head that does is judged the same way). Frame times swing with what else the machine is
# doing, so each profile's played RUNS times (3) and its median run, by frames over 25 ms, is the one reported and
# graphed. Needs python3 with matplotlib (PYTHON=...).
set -u
bin=$1 session=$2 out=$3; shift 3
profiles=${*:-"slow steady fast varying fling wheel"}
py=${PYTHON:-python3}
runs=${RUNS:-3}
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out"
printf '| profile | pass | p95 frame | worst frame | frames >25 ms | rows off >2 px | worst px | runs |\n|---|---|---|---|---|---|---|---|\n' > "$out/summary.md"
for p in $profiles; do
  for r in $(seq 1 "$runs"); do
    for try in 1 2; do  # (a run whose chat didn't open in time writes nothing: once more)
      rm -f "$out/$p-$r.csv"
      BAUDE_SCROLL_PROBE="$out/$p-$r.csv" "$bin" --session "$session" --scene "butterbench:$p" --size 1100x800 \
        --snapshot "$out/$p-shot.png" >/dev/null 2>&1
      # (finished: its last line's past its input; a crashed run's half a file is tried again)
      [ -s "$out/$p-$r.csv" ] && [ "$(tail -c 200 "$out/$p-$r.csv" | grep -c '^F,')" -gt 0 ] && break
    done
  done
  "$py" - "$here/analyze.py" "$out" "$p" "$runs" >> "$out/summary.md" <<'PY'
import importlib.util, json, os, sys
path, out, p, runs = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
spec = importlib.util.spec_from_file_location("analyze", path)
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
done = []
for r in range(1, runs + 1):
    csv = f"{out}/{p}-{r}.csv"
    if os.path.getsize(csv) if os.path.exists(csv) else 0:
        per = A.judge(A.read(csv))
        done.append((A.summary(per), per))
if not done:
    print(f"| {p} | NO RUN | | | | | | 0 |")
    sys.exit()
done.sort(key=lambda d: d[0]["over_25ms"])
s, per = done[len(done) // 2]
A.plot(per, s, f"{out}/{p}.png", f"ButterBench: {p} (cold start, median of {len(done)} runs)")
json.dump(s, open(f"{out}/{p}.json", "w"))
print(f"| {p} | {'PASS' if s['pass'] else 'FAIL'} | {s['dt_p95']} ms | {s['dt_max']} ms | {s['over_25ms']} | "
      f"{s['err_frames_over_2px']} | {s['err_max_px']} | {len(done)} |")
PY
done
cat "$out/summary.md"
