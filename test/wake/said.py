"""What test/phone.py's hey_meta part plays to the rig build's microphone, made on this Mac: macOS's own voices under road noise made
by ffmpeg. hey-meta-garden-road.wav: "Hey Meta bring me to the garden chat". talk-road.wav: five minutes of talk without the phrase.
    python3 -I test/wake/said.py OUT"""
import os, pathlib, subprocess, sys

OUT = pathlib.Path(sys.argv[1]).resolve()
ROOT = pathlib.Path(__file__).resolve().parents[2]
OUT.mkdir(parents=True, exist_ok=True)

def run(*a): subprocess.run([str(x) for x in a], check=True, capture_output=True)

def say(voice, text, path): run("say", "-v", voice, "-o", path, "--data-format=LEI16@16000", text)

def under_road(src, dst, seconds, level):
    run("ffmpeg", "-y", "-i", src, "-f", "lavfi", "-i", f"anoisesrc=color=brown:amplitude=0.6:duration={seconds}:sample_rate=16000:seed=3",
        "-f", "lavfi", "-i", f"sine=frequency=48:duration={seconds}:sample_rate=16000",
        "-filter_complex", f"[1]lowpass=f=500[a];[2]volume=0.08,tremolo=f=0.3:d=0.5[c];[a][c]amix=inputs=2:normalize=0,volume={level}[n];[0]apad=whole_dur={seconds}[s];[s][n]amix=inputs=2:duration=first:normalize=0",
        "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", dst)

if not (OUT / "hey-meta-garden-road.wav").exists():
    say("Daniel", "Hey Meta bring me to the garden chat.", OUT / "garden.wav")
    under_road(OUT / "garden.wav", OUT / "hey-meta-garden-road.wav", 6, 0.12)
if not (OUT / "talk-road.wav").exists():
    # (the project's own prose, read by several voices, none of it the phrase)
    text = " ".join(l.strip() for l in (ROOT / "DAILY.md").read_text().splitlines() if l.strip() and not l.startswith(("#", "|", "-")) and "meta" not in l.lower())
    parts = []
    for i, voice in enumerate(["Daniel", "Moira", "Karen", "Samantha", "Tessa"]):
        piece = text[i * 900:(i + 1) * 900]
        say(voice, piece, OUT / f"talk{i}.wav")
        parts.append(OUT / f"talk{i}.wav")
    (OUT / "talk.txt").write_text("".join(f"file '{p}'\n" for p in parts))
    run("ffmpeg", "-y", "-f", "concat", "-safe", "0", "-i", OUT / "talk.txt", "-t", "300", "-c:a", "pcm_s16le", OUT / "talk.wav")
    under_road(OUT / "talk.wav", OUT / "talk-road.wav", 300, 0.12)
