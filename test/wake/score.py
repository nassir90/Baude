"""How many it hears and how many false starts, by threshold: python3 -I score.py BENCH MODEL KEYWORDS DATA "T,S T,S ..." """
import collections, concurrent.futures as cf, glob, subprocess, sys

BENCH, MODEL, KW, DATA, PAIRS = sys.argv[1:6]

def run(t, s, files):
    out = subprocess.run([BENCH, MODEL, KW, t, s] + files, capture_output=True, text=True).stdout.splitlines()
    hits = [l.split("\t") for l in out if "\t" in l]
    audio, cpu = (float(x) for x in out[-1].split()[1::2])
    return hits, audio, cpu

def one(pair):
    t, s = pair.split(",")
    pos, neg = sorted(glob.glob(f"{DATA}/pos/*.wav")), sorted(glob.glob(f"{DATA}/neg/*.wav"))
    ph, _, _ = run(t, s, pos)
    nh, _, _ = run(t, s, neg)
    heard = {h[0] for h in ph}
    by = collections.Counter()
    for f in pos:
        cond = f.rsplit("-", 1)[1][:-4]
        by[cond, f in heard] += 1
    line = [f"t={t} s={s}", f"heard {len(heard)}/{len(pos)}"]
    for cond in ("clean", "road10", "road3"):
        line.append(f"{cond} {by[cond, True]}/{by[cond, True] + by[cond, False]}")
    line.append(f"near-miss {len({h[0] for h in nh})}/{len(neg)}")
    for long in ("talk", "talk-road"):
        lh, audio, cpu = run(t, s, [f"{DATA}/{long}.wav"])
        line.append(f"{long} {len(lh) / (audio / 3600):.2f}/h ({len(lh)} in {audio / 3600:.1f} h, cpu {100 * cpu / audio:.2f}%)")
    return " | ".join(line), ph, nh

with cf.ThreadPoolExecutor(6) as ex:
    for line, ph, nh in ex.map(one, PAIRS.split()):
        print(line, flush=True)
