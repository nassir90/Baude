package baude.blood;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.ArrayDeque;
import java.util.ArrayList;

/** The microphone from the moment the power button is held: what's said while Baude comes up is kept, and given to the recogniser Meta
 * listens with as its first sound (RecognizerIntent.EXTRA_AUDIO_SOURCE), then the microphone as it goes on: one microphone, this one,
 * while Meta listens. Nothing is kept once it's given, and nothing at all if Meta doesn't listen within a few seconds (or, held on a
 * locked phone, within a minute of the press, as it's unlocked). */
final class Early {
    static final int RATE = 16000;
    private static final int PIECE = RATE / 10, MOST = RATE * 30;
    /** Not listened with this long after the press: let go. */
    private static final long UNTAKEN_MS = 8000;

    private static Early now;

    private final Object lock = new Object();
    private final ArrayList<short[]> kept = new ArrayList<>();
    private int keptN;
    private Pipe pipe;
    private volatile boolean over;
    private final long began = SystemClock.elapsedRealtime();
    private boolean taken;
    private long untaken = UNTAKEN_MS;
    private AudioRecord mic;

    private Early() {}

    /** The press: the microphone's on from now, if Baude may use it and isn't already. */
    static void start(Context in) { start(in, UNTAKEN_MS); }

    /** Held on a locked phone: what's said is kept for as long as it takes to unlock it, and only given to Meta then. */
    static final long LOCKED_MS = 60000;

    static synchronized void start(Context in, long waits) {
        if (Build.VERSION.SDK_INT < 33 || now != null) return;
        if (in.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return;
        Early e = new Early();
        e.untaken = waits;
        int least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        try {
            e.mic = new AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, Math.max(least, PIECE * 2 * 8));
            if (e.mic.getState() != AudioRecord.STATE_INITIALIZED) { e.mic.release(); return; }
            e.mic.startRecording();
        } catch (RuntimeException refused) { android.util.Log.w("BaudeAssist", "no early microphone", refused); return; }
        now = e;
        android.util.Log.i("BaudeAssist", "microphone on from the press");
        new Thread(e::hear, "early microphone").start();
    }

    /** A recogniser's about to listen: its sound, as a pipe of 16-bit 16 kHz mono, beginning with what was kept since the press. Null when
     * the microphone isn't on from a press (the recogniser then opens its own). */
    static synchronized ParcelFileDescriptor lend() {
        Early e = now;
        if (e == null) return null;
        try {
            ParcelFileDescriptor[] p = ParcelFileDescriptor.createPipe();
            synchronized (e.lock) {
                if (e.pipe != null) e.pipe.close();
                e.pipe = new Pipe(p[1]);
                for (short[] k : e.kept) e.pipe.give(k);
                e.kept.clear();
                e.keptN = 0;
                e.taken = true;
            }
            return p[0];
        } catch (IOException failed) { return null; }
    }

    /** Meta's done listening (or its recogniser can't take sound from us): the microphone's off. */
    static synchronized void stop() {
        Early e = now;
        now = null;
        if (e == null) return;
        e.over = true;
        synchronized (e.lock) { if (e.pipe != null) e.pipe.close(); e.pipe = null; e.kept.clear(); }
    }

    static synchronized boolean on() { return now != null; }

    private void hear() {
        try {
            while (!over) {
                short[] piece = new short[PIECE];
                int got = 0;
                while (got < PIECE && !over) {
                    int k = mic.read(piece, got, PIECE - got);
                    if (k < 0) { over = true; break; }
                    got += k;
                }
                if (over) break;
                synchronized (lock) {
                    if (pipe != null) pipe.give(piece);
                    else if (keptN < MOST) { kept.add(piece); keptN += PIECE; }
                    if (!taken && SystemClock.elapsedRealtime() - began > untaken) over = true;
                }
            }
        } finally {
            try { mic.stop(); } catch (IllegalStateException e) { }
            mic.release();
            synchronized (Early.class) { if (now == this) now = null; }
            synchronized (lock) { if (pipe != null) pipe.close(); pipe = null; kept.clear(); }
        }
    }

    /** The write end of one recogniser's pipe, written by a thread of its own so the microphone never waits on the recogniser. */
    private static final class Pipe {
        private final ParcelFileDescriptor end;
        private final ArrayDeque<short[]> queue = new ArrayDeque<>();
        private boolean closed;

        Pipe(ParcelFileDescriptor end) {
            this.end = end;
            new Thread(this::write, "early microphone pipe").start();
        }

        synchronized void give(short[] piece) {
            if (closed) return;
            if (queue.size() > 400) queue.poll();
            queue.add(piece);
            notifyAll();
        }

        synchronized void close() { closed = true; notifyAll(); }

        private void write() {
            try (FileOutputStream out = new FileOutputStream(end.getFileDescriptor())) {
                byte[] b = new byte[PIECE * 2];
                while (true) {
                    short[] p;
                    synchronized (this) {
                        while (queue.isEmpty() && !closed) wait();
                        if (queue.isEmpty()) break;
                        p = queue.poll();
                    }
                    for (int i = 0; i < p.length; i++) { b[2 * i] = (byte) p[i]; b[2 * i + 1] = (byte) (p[i] >> 8); }
                    out.write(b, 0, p.length * 2);
                }
            } catch (IOException | InterruptedException gone) {
            } finally {
                try { end.close(); } catch (IOException e) { }
            }
        }
    }
}
