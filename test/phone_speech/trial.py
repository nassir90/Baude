"""Only in a disposable, non-owner build. Use canned recognition and a 500 Hz tone after AudioRecord.read."""
from pathlib import Path
src = Path("java/baude/blood/Speech.java").read_text()
recognizer = "near() ? SpeechRecognizer.createOnDeviceSpeechRecognizer(in) : SpeechRecognizer.createSpeechRecognizer(in)"
assert recognizer in src
src = src.replace(recognizer, 'SpeechRecognizer.createSpeechRecognizer(in, new android.content.ComponentName("test.speech", "test.speech.Words"))')
before = "if (muted) java.util.Arrays.fill(piece,"
assert before in src
src = src.replace(before, """for (int f = 0; f < PIECE; f++) {
                        short v = (short)(5000 * Math.sin(f * Math.PI / 48));
                        piece[2*f] = (byte)v;
                        piece[2*f+1] = (byte)(v >> 8);
                    }
                    """ + before)
Path("out/Speech.java").write_text(src)
