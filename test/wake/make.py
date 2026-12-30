"""Recordings to measure the "Hey Meta" spotter on: macOS's own voices, road noise made here, LibriSpeech for speech without it.
   python3 -I make.py OUT LIBRISPEECH_DIR"""
import array, math, os, random, subprocess, sys, wave

OUT, LIBRI = sys.argv[1], sys.argv[2]
RATE = 16000
random.seed(7)
VOICES = ["Moira (English (Ireland))", "Daniel (English (UK))", "Eddy (English (UK))", "Flo (English (UK))", "Reed (English (UK))",
          "Sandy (English (UK))", "Shelley (English (UK))", "Grandpa (English (UK))", "Karen", "Tessa", "Rishi", "Aman", "Tara",
          "Samantha (English (US))", "Eddy (English (US))", "Fred", "Kathy", "Ralph", "Albert", "Junior"]
SAID = ["Hey Meta.", "Hey Meta bring me to the garden chat.", "Hey Meta, open the scratch pad.", "Hey Meta put this on screen.",
        "Haymetta, take this away from screen.", "Hey Metta, what's new in the inbox?", "Hey metal, start a new session.",
        "So anyway. Hey Meta, call the garden chat."]
NEAR = ["Hey, I met a man at the station.", "Hey Megan, the metal is ready.", "The metadata is wrong again.", "Hey mate, how are you?",
        "Hey, that's better.", "We met a friend of yours.", "Meta announced new glasses today.", "Hey Martha, is it raining?",
        "I hate heavy metal music.", "Hey, never mind.", "A metaphor is not a fact.", "Hey Siri, play some music.",
        "OK Google, navigate home.", "That doesn't matter, hey.", "Hey, me too.", "Give me ten metres more."]

def read(path):
    with wave.open(path) as w:
        assert w.getframerate() == RATE and w.getnchannels() == 1
        a = array.array("h"); a.frombytes(w.readframes(w.getnframes())); return a

def write(path, a):
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(RATE); w.writeframes(a.tobytes())

def say(voice, rate, text, path):
    subprocess.run(["say", "-v", voice, "-r", str(rate), "-o", path, "--data-format=LEI16@16000", text], check=True)

def rms(a): return math.sqrt(sum(x * x for x in a) / max(len(a), 1)) or 1.0

def road(seconds, path):
    # engine hum, tyres and wind: brown noise low-passed, a 40-110 Hz drone that wanders, a little pink hiss
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"anoisesrc=color=brown:amplitude=0.6:duration={seconds}:sample_rate={RATE}:seed=3",
        "-f", "lavfi", "-i", f"anoisesrc=color=pink:amplitude=0.05:duration={seconds}:sample_rate={RATE}:seed=4",
        "-f", "lavfi", "-i", f"sine=frequency=48:duration={seconds}:sample_rate={RATE}",
        "-f", "lavfi", "-i", f"sine=frequency=96:duration={seconds}:sample_rate={RATE}",
        "-filter_complex", "[0]lowpass=f=500,volume=1.0[a];[1]highpass=f=1500,volume=0.5[b];[2]volume=0.08,tremolo=f=0.3:d=0.5[c];[3]volume=0.05,tremolo=f=0.17:d=0.6[d];[a][b][c][d]amix=inputs=4:normalize=0,alimiter=limit=0.9",
        "-ac", "1", "-ar", str(RATE), "-c:a", "pcm_s16le", path], check=True)

def mix(speech, noise, snr, at):
    s, n = rms(speech), rms(noise[at:at + len(speech)])
    g = s / (n * 10 ** (snr / 20))
    return array.array("h", (max(-32768, min(32767, int(x + g * noise[at + i]))) for i, x in enumerate(speech)))

def pad(a, before, after):
    return array.array("h", [0] * int(before * RATE)) + a + array.array("h", [0] * int(after * RATE))

os.makedirs(f"{OUT}/raw", exist_ok=True)
road(3700, f"{OUT}/road.wav")
noise = read(f"{OUT}/road.wav")
for kind, lines in (("pos", SAID), ("neg", NEAR)):
    os.makedirs(f"{OUT}/{kind}", exist_ok=True)
    for v, voice in enumerate(VOICES):
        for rate in (175, 225):
            for i, text in enumerate(lines):
                raw = f"{OUT}/raw/{kind}-{v}-{rate}-{i}.wav"
                if not os.path.exists(raw): say(voice, rate, text, raw)
                clean = pad(read(raw), 1.0, 1.0)
                name = f"{v:02d}-{voice.split()[0]}-{rate}-{i}"
                write(f"{OUT}/{kind}/{name}-clean.wav", clean)
                for snr in (10, 3):
                    write(f"{OUT}/{kind}/{name}-road{snr}.wav", mix(clean, noise, snr, random.randrange(len(noise) - len(clean))))
# speech without the phrase: LibriSpeech test-clean, read aloud by 40 people, put end to end, as it is and under road noise
files = sorted(os.path.join(d, f) for d, _, fs in os.walk(LIBRI) for f in fs if f.endswith(".flac"))
with open(f"{OUT}/libri.txt", "w") as l:
    for f in files: l.write(f"file '{os.path.abspath(f)}'\n")
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", f"{OUT}/libri.txt", "-ac", "1", "-ar", str(RATE), "-c:a", "pcm_s16le", f"{OUT}/talk.wav"], check=True)
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", f"{OUT}/talk.wav", "-stream_loop", "-1", "-i", f"{OUT}/road.wav",
    "-filter_complex", "[1]volume=0.35[n];[0][n]amix=inputs=2:duration=first:normalize=0", "-c:a", "pcm_s16le", f"{OUT}/talk-road.wav"], check=True)
