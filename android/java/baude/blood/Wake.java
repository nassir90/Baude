package baude.blood;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioRecordingConfiguration;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.PowerManager;
import android.provider.Settings;
import com.k2fsa.sherpa.onnx.KeywordSpotter;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.List;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.function.Consumer;
import java.util.zip.GZIPInputStream;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * "Hey Meta" said aloud: Baude comes up with Meta listening (MainActivity.assist, the power button's way in). A foreground service of
 * type microphone, so Android shows the microphone's in use the whole time, with its notification to turn it off. A small keyword model
 * on the phone (sherpa-onnx's, in assets/wake) hears only the phrase. Of what it hears, only the last seconds are kept, in memory; nothing
 * is written or sent anywhere. Once the phrase is heard, what's said straight after it (with no pause, "Hey Meta bring me to the garden
 * chat") is given to the recogniser Meta listens with, followed by the microphone as it goes on: one microphone, this one, while Meta
 * listens (Speech asks for it with `lend`), and spotting again after (`back`).
 *
 * Android lets an app open the microphone in the background only from a service started while it's in front (or from its notification):
 * so it's started by the switch in Settings and each time Baude comes to the front, and after the phone restarts a notification says so
 * and starts it with a tap. It's on until it's turned off, in Settings or the notification. On a call, or while another app records, it
 * waits.
 */
public final class Wake extends Service {
    static final int RATE = 16000, PIECE = 1600, KEPT = RATE * 4, GIVEN_MOST = RATE * 30;
    private static final String CHANNEL = "wake", HEARD_CHANNEL = "wake-heard", OFF = "baude.blood.WAKE_OFF", AGAIN = "baude.blood.WAKE_AGAIN";
    private static final int NOTE = 7, HEARD_NOTE = 8, AGAIN_NOTE = 9;
    // (the model's thresholds, from test/wake: 0.1 and 1.5 heard 79% of natural voices' "Hey Meta" with no false start in 10.8 h of speech)
    static final float THRESHOLD = 0.1f, SCORE = 1.5f;
    /** "Hey Meta" as the model's tokens: how it's heard from US voices ("Meda"), an Irish one ("Measure"), and "hey metal", which counts. */
    static final String KEYWORDS;
    static {
        StringBuilder k = new StringBuilder();
        for (String hey : new String[] { "▁HE Y", "▁HA Y" })
            for (String meta : new String[] { "▁ME TA", "▁ME T TA", "▁ME D A", "▁ME T ▁A", "▁ME D ▁A", "▁ME TA L", "▁ME T AL", "▁ME AS URE", "▁ME T A" })
                k.append(hey).append(' ').append(meta).append(" @HEY_META\n");
        KEYWORDS = k.toString();
    }

    private static final Handler main = new Handler(Looper.getMainLooper());
    private static Wake running;
    /** Told how it is: {on, text}, text saying what's missing. Speech passes it to the app. */
    static Consumer<JSONObject> told;
    /** A test build's (test/wake/rig.py): no microphone; each say.wav put in this folder (16 kHz, mono, 16-bit) is heard, then silence. */
    static String rig;

    // ---- the switch

    static SharedPreferences kept(Context c) { return c.getSharedPreferences("wake", Context.MODE_PRIVATE); }
    static boolean wanted(Context c) { return kept(c).getBoolean("on", false); }

    /** The switch in Settings, with the notification's words. On: asked for what it needs, then started (the app's in front). */
    static void set(MainActivity in, boolean on, JSONObject words) {
        SharedPreferences.Editor e = kept(in).edit().putBoolean("on", on);
        if (words != null) e.putString("words", words.toString());
        e.apply();
        if (!on) { stop(in); say(in); return; }
        String[] need = needs(in);
        if (need.length > 0) { in.requestPermissions(need, ASKED); return; }
        start(in);
    }

    /** What the switch needs that isn't allowed yet: the microphone, and notifications (its notification is how it's turned off). */
    static String[] needs(Context c) {
        java.util.ArrayList<String> all = new java.util.ArrayList<>();
        if (c.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) all.add(Manifest.permission.RECORD_AUDIO);
        if (Build.VERSION.SDK_INT >= 33 && c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) all.add(Manifest.permission.POST_NOTIFICATIONS);
        return all.toArray(new String[0]);
    }

    static final int ASKED = 6;

    /** Android's answer to `needs`. */
    static void answered(MainActivity in) {
        if (wanted(in) && needs(in).length == 0) start(in);
        say(in);
    }

    /** Baude is in front: on, if it's wanted and isn't. Also what clears the notification a restart left. */
    static void resumed(MainActivity in) {
        if (wanted(in) && running == null && needs(in).length == 0) start(in);
        else say(in);
    }

    /** Draw over other apps: what lets it bring Baude up over another app. Android's own page for it. */
    static void allowOver(MainActivity in) {
        try { in.startActivity(new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, android.net.Uri.parse("package:" + in.getPackageName()))); }
        catch (RuntimeException none) { in.startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.parse("package:" + in.getPackageName()))); }
    }

    private static void start(Context in) {
        if (running != null) { say(in); return; }
        try {
            in.startForegroundService(new Intent(in, Wake.class));
        } catch (RuntimeException refused) {
            android.util.Log.w("Baude", "wake", refused);
        }
        main.postDelayed(() -> say(in), 300);
    }

    private static void stop(Context in) {
        Wake w = running;
        if (w != null) w.end();
        else in.stopService(new Intent(in, Wake.class));
        in.getSystemService(NotificationManager.class).cancel(AGAIN_NOTE);
    }

    /** Tells the app how it is: on, listening, whether the microphone and notifications are allowed, whether it may come up over other
     * apps, and why it couldn't start. The app has the words for it. */
    static void say(Context in) {
        Consumer<JSONObject> t = told;
        if (t == null) return;
        boolean notes = (Build.VERSION.SDK_INT < 33 || in.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
            && in.getSystemService(NotificationManager.class).areNotificationsEnabled();
        try {
            t.accept(new JSONObject().put("what", "wake").put("on", wanted(in)).put("listening", running != null)
                .put("mic", in.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED).put("notes", notes)
                .put("over", Settings.canDrawOverlays(in)).put("failed", running == null && failed != null ? failed : ""));
        } catch (JSONException never) { }
    }

    private static String failed;

    private static JSONObject words(Context c) {
        try { return new JSONObject(kept(c).getString("words", "{}")); } catch (JSONException e) { return new JSONObject(); }
    }

    // ---- the service

    private final Object lock = new Object();
    private AudioRecord mic;
    private Thread thread;
    private volatile boolean over, waiting;
    private KeywordSpotter ears;
    /** The last seconds, a ring; `at` where the next sample goes. */
    private final short[] ring = new short[KEPT];
    private long at;
    /** The spotter's to start again from nothing before it hears more (it's been away). */
    private volatile boolean fresh;
    /** How far back from the moment it's heard the phrase ended: the spotter says so 0.28 to 0.48 s after the end (test/wake, four voices),
     * and up to 0.1 s more fed 100 ms at a time. Cut early rather than late: a trace of "-ta" is better than losing "bring". */
    static final int LATE = RATE * 65 / 100;
    /** Heard: the samples from the phrase's end on, for whoever asks within the time. */
    private short[] given;
    private int givenN;
    private Runnable forget;
    /** Lent: the recogniser's pipe, and what's still to be written to it. */
    private Lent lent;
    private int pausedBy;

    @Override public IBinder onBind(Intent i) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (intent != null && OFF.equals(intent.getAction())) {
            kept(this).edit().putBoolean("on", false).apply();
            end();
            say(this);
            return START_NOT_STICKY;
        }
        if (running == this) return START_STICKY;
        try {
            startForeground(NOTE, note(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
        } catch (RuntimeException refused) {
            // (started where Android doesn't let the microphone be: after a restart by itself, say; a tap on this starts it)
            failed = String.valueOf(refused.getMessage());
            again(this);
            stopSelf();
            return START_NOT_STICKY;
        }
        running = this;
        failed = null;
        getSystemService(NotificationManager.class).cancel(AGAIN_NOTE);
        thread = new Thread(this::listen, "hey meta");
        thread.start();
        AudioManager audio = getSystemService(AudioManager.class);
        audio.registerAudioRecordingCallback(others, main);
        if (Build.VERSION.SDK_INT >= 31) audio.addOnModeChangedListener(getMainExecutor(), modes);
        say(this);
        return START_STICKY;
    }

    private Notification note() {
        JSONObject w = words(this);
        NotificationManager all = getSystemService(NotificationManager.class);
        if (all.getNotificationChannel(CHANNEL) == null)
            all.createNotificationChannel(new NotificationChannel(CHANNEL, w.optString("channel", "Hey Meta"), NotificationManager.IMPORTANCE_LOW));
        Intent open = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
        PendingIntent off = PendingIntent.getService(this, 1, new Intent(this, Wake.class).setAction(OFF), PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.told).setContentTitle(w.optString("title", "Hey Meta"))
            .setContentText(w.optString("body"))
            .setContentIntent(PendingIntent.getActivity(this, NOTE, open, PendingIntent.FLAG_IMMUTABLE))
            .addAction(new Notification.Action.Builder(null, w.optString("off", "Turn off"), off).build())
            .setOngoing(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PUBLIC)
            .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE).build();
    }

    /** The phone restarted, or this app was updated: started again if Android lets it (it doesn't let a microphone be opened then, from
     * Android 14 on: so the notification asks for a tap). */
    static void restart(Context in) {
        if (!wanted(in) || running != null) return;
        try { in.startForegroundService(new Intent(in, Wake.class)); }
        catch (RuntimeException refused) { again(in); }
    }

    /** It couldn't start by itself (the phone restarted, or Android stopped it): a tap starts it again, which Android allows. */
    static void again(Context in) {
        if (!wanted(in)) return;
        JSONObject w = words(in);
        NotificationManager all = in.getSystemService(NotificationManager.class);
        if (all.getNotificationChannel(CHANNEL) == null)
            all.createNotificationChannel(new NotificationChannel(CHANNEL, w.optString("channel", "Hey Meta"), NotificationManager.IMPORTANCE_LOW));
        PendingIntent go = PendingIntent.getForegroundService(in, 2, new Intent(in, Wake.class).setAction(AGAIN), PendingIntent.FLAG_IMMUTABLE);
        PendingIntent off = PendingIntent.getService(in, 1, new Intent(in, Wake.class).setAction(OFF), PendingIntent.FLAG_IMMUTABLE);
        all.notify(AGAIN_NOTE, new Notification.Builder(in, CHANNEL)
            .setSmallIcon(R.drawable.told).setContentTitle(w.optString("name", "Hey Meta"))
            .setContentText(w.optString("again", "Tap to listen for Hey Meta again"))
            .setContentIntent(go).setAutoCancel(true)
            .addAction(new Notification.Action.Builder(null, w.optString("off", "Turn off"), off).build()).build());
    }

    private void end() {
        if (over) return;
        over = true;
        if (running == this) running = null;
        AudioManager audio = getSystemService(AudioManager.class);
        audio.unregisterAudioRecordingCallback(others);
        if (Build.VERSION.SDK_INT >= 31) audio.removeOnModeChangedListener(modes);
        synchronized (lock) { if (lent != null) { lent.close(); lent = null; } given = null; }
        if (thread != null) thread.interrupt();
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override public void onDestroy() {
        end();
        super.onDestroy();
    }

    // ---- waiting: on a call, or while another app has the microphone (Android gives it to that one; this would hear silence)

    private final AudioManager.AudioRecordingCallback others = new AudioManager.AudioRecordingCallback() {
        @Override public void onRecordingConfigChanged(List<AudioRecordingConfiguration> all) { look(all); }
    };
    private final AudioManager.OnModeChangedListener modes = Build.VERSION.SDK_INT >= 31 ? mode -> look(null) : null;

    private void look(List<AudioRecordingConfiguration> all) {
        AudioManager audio = getSystemService(AudioManager.class);
        boolean call = audio.getMode() != AudioManager.MODE_NORMAL;
        boolean silenced = false;
        AudioRecord m = mic;
        if (all == null) all = audio.getActiveRecordingConfigurations();
        if (m != null) for (AudioRecordingConfiguration c : all) if (c.getClientAudioSessionId() == m.getAudioSessionId() && c.isClientSilenced()) silenced = true;
        if (waiting != (call || silenced)) android.util.Log.i("Baude", "Hey Meta " + (call || silenced ? "waits (call " + call + ")" : "listens again"));
        waiting = call || silenced;
    }

    /** Another part of Baude opens the microphone itself (a Codex call, a recogniser that can't take this sound): this one's let go meanwhile. */
    static void pause() { Wake w = running; if (w != null) synchronized (w.lock) { w.pausedBy++; } }
    static void unpause() { Wake w = running; if (w != null) synchronized (w.lock) { if (w.pausedBy > 0) w.pausedBy--; w.lock.notifyAll(); } }

    // ---- the microphone and the spotter

    private void listen() {
        try {
            ears = spotter(this);
        } catch (IOException | RuntimeException | UnsatisfiedLinkError e) {
            android.util.Log.w("Baude", "wake", e);
            failed = String.valueOf(e.getMessage());
            main.post(() -> { say(this); end(); });
            return;
        }
        short[] piece = new short[PIECE];
        float[] sound = new float[PIECE];
        InputStream file = null;
        try {
            while (!over) {
                synchronized (lock) { while (pausedBy > 0 && !over) { closeMic(); lock.wait(); } }
                if (over) break;
                if (rig != null) {
                    File said = new File(rig, "say.wav");
                    if (file == null && said.exists()) { File now = new File(rig, "saying.wav"); said.renameTo(now); file = new java.io.FileInputStream(now); file.skip(44); android.util.Log.i("Baude", "rig: playing, waiting " + waiting + ", lent " + (lent != null) + ", given " + (given != null) + ", paused " + pausedBy); }
                    boolean more = fromFile(file, piece);
                    if (file != null && !more) { file.close(); file = null; new File(rig, "saying.wav").delete(); }
                    hear(piece, sound);
                    continue;
                }
                if (mic == null && !openMic()) { Thread.sleep(1000); continue; }
                int got = read(piece);
                if (got < 0) { closeMic(); Thread.sleep(500); continue; }
                hear(piece, sound);
            }
        } catch (InterruptedException | IOException stopped) {
        } finally {
            closeMic();
            if (ears != null) ears.release();
        }
    }

    private boolean openMic() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return false;
        int least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        try {
            AudioRecord m = new AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, Math.max(least, PIECE * 2 * 4));
            if (m.getState() != AudioRecord.STATE_INITIALIZED) { m.release(); return false; }
            m.startRecording();
            mic = m;
            main.post(() -> look(null));
            return true;
        } catch (RuntimeException refused) { return false; }
    }

    private void closeMic() {
        AudioRecord m = mic;
        mic = null;
        if (m != null) { try { m.stop(); } catch (IllegalStateException e) { } m.release(); }
    }

    private int read(short[] piece) {
        int got = 0;
        while (got < piece.length && !over) {
            int k = mic.read(piece, got, piece.length - got);
            if (k < 0) return k;
            got += k;
        }
        return got;
    }

    /** The test build's sound: a file at the microphone's pace (false once it's all been heard), silence between files. */
    private boolean fromFile(InputStream in, short[] piece) throws IOException, InterruptedException {
        byte[] b = new byte[piece.length * 2];
        int n = 0, k;
        if (in != null) while (n < b.length && (k = in.read(b, n, b.length - n)) > 0) n += k;
        // (a quiet microphone's hiss, as a real one has)
        for (int i = 0; i < piece.length; i++) piece[i] = (short) ((i * 2 + 1 < n ? (short) (b[2 * i] & 255 | b[2 * i + 1] << 8) : 0) + (int) (Math.random() * 20 - 10));
        Thread.sleep(piece.length * 1000L / RATE);
        return n > 0;
    }

    private void hear(short[] piece, float[] sound) {
        synchronized (lock) {
            for (short s : piece) ring[(int) (at++ % KEPT)] = s;
            if (lent != null) { lent.give(piece, piece.length); return; }
            if (given != null) { keep(piece, piece.length); return; }
        }
        if (waiting) { fresh = true; return; }
        if (fresh) { fresh = false; ears.reset(); }
        for (int i = 0; i < piece.length; i++) sound[i] = piece[i] / 32768f;
        String heard = ears.hear(sound, RATE);
        if (heard == null) return;
        // (what came after the phrase's end is what's said after it)
        long from = at - LATE;
        synchronized (lock) {
            given = new short[RATE * 4];
            givenN = 0;
            for (long i = from; i < at; i++) keep1(ring[(int) (i % KEPT)]);
        }
        android.util.Log.i("Baude", "Hey Meta heard");
        main.post(this::heard);
    }

    private void keep(short[] p, int n) { for (int i = 0; i < n; i++) keep1(p[i]); }
    private void keep1(short s) {
        if (givenN == given.length) {
            if (given.length >= GIVEN_MOST) return;
            given = java.util.Arrays.copyOf(given, Math.min(GIVEN_MOST, given.length * 2));
        }
        given[givenN++] = s;
    }

    /** Heard: Baude up, over whatever's in front, with Meta listening; the screen on if it was off; past the lock, as the power button. */
    private void heard() {
        if (over) return;
        PowerManager power = getSystemService(PowerManager.class);
        if (!power.isInteractive()) {
            @SuppressWarnings("deprecation")
            PowerManager.WakeLock on = power.newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK | PowerManager.ACQUIRE_CAUSES_WAKEUP, "baude:hey-meta");
            on.acquire(5000);
        }
        if (Settings.canDrawOverlays(this) || MainActivity.inFront()) MainActivity.assist(this, "wake");
        else ask();
        // (nobody took it: forgotten, and listened for again)
        if (forget != null) main.removeCallbacks(forget);
        forget = () -> { synchronized (lock) { if (lent == null && given != null) { given = null; fresh = true; } } };
        main.postDelayed(forget, 30_000);
    }

    /** Without Draw over other apps, Android lets it come up only from a press: a notification that's pressed, or full screen where that's allowed. */
    private void ask() {
        JSONObject w = words(this);
        NotificationManager all = getSystemService(NotificationManager.class);
        if (all.getNotificationChannel(HEARD_CHANNEL) == null)
            all.createNotificationChannel(new NotificationChannel(HEARD_CHANNEL, w.optString("heard_channel", "Hey Meta heard"), NotificationManager.IMPORTANCE_HIGH));
        Intent go = new Intent(this, MainActivity.class).setAction(Intent.ACTION_ASSIST).putExtra(MainActivity.WHY, "wake").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        PendingIntent open = PendingIntent.getActivity(this, HEARD_NOTE, go, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        all.notify(HEARD_NOTE, new Notification.Builder(this, HEARD_CHANNEL)
            .setSmallIcon(R.drawable.told).setContentTitle(w.optString("heard", "Hey Meta"))
            .setContentText(w.optString("heard_body", "Tap to talk to Meta"))
            .setContentIntent(open).setFullScreenIntent(open, true).setAutoCancel(true).setTimeoutAfter(30_000)
            .setCategory(Notification.CATEGORY_CALL).build());
    }

    // ---- lending the microphone to the recogniser

    /** A recogniser's about to listen: the sound it's to hear, as a pipe of 16-bit 16 kHz mono (RecognizerIntent.EXTRA_AUDIO_SOURCE),
     * beginning with what was said after "Hey Meta" if that's just been heard. Null: not running, or this phone's too old for it. */
    static ParcelFileDescriptor lend() {
        Wake w = running;
        if (w == null || Build.VERSION.SDK_INT < 33 || w.pausedBy > 0) return null;
        synchronized (w.lock) {
            try {
                ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
                // (what the last one didn't read isn't carried over: it may be the phone reading Meta's reply aloud, which isn't to be heard)
                if (w.lent != null) w.lent.close();
                w.lent = new Lent(pipe[1]);
                if (w.rig != null) android.util.Log.i("Baude", "rig: lent");
                if (w.given != null) { w.lent.give(w.given, w.givenN); w.given = null; }
                w.main().getSystemService(NotificationManager.class).cancel(HEARD_NOTE);
                return pipe[0];
            } catch (IOException e) { return null; }
        }
    }

    /** The recogniser's done: back to listening for "Hey Meta", from nothing. */
    static void back() {
        Wake w = running;
        if (w == null) return;
        synchronized (w.lock) {
            if (w.rig != null) android.util.Log.i("Baude", "rig: back");
            if (w.lent != null) { w.lent.close(); w.lent = null; }
            w.given = null;
            w.fresh = true;
        }
    }

    private Context main() { return this; }

    /** One pipe to a recogniser: written on a thread of its own, so a recogniser that's slow to read never holds up the microphone. */
    private static final class Lent {
        private final ParcelFileDescriptor to;
        private final LinkedBlockingQueue<byte[]> queue = new LinkedBlockingQueue<>();
        private volatile boolean closed;
        private static final byte[] END = new byte[0];

        Lent(ParcelFileDescriptor to) {
            this.to = to;
            new Thread(() -> {
                try (OutputStream out = new ParcelFileDescriptor.AutoCloseOutputStream(to)) {
                    for (byte[] b; (b = queue.take()) != END;) out.write(b);
                } catch (IOException | InterruptedException gone) { }
            }, "hey meta lent").start();
        }

        void give(short[] s, int n) {
            if (closed || n == 0) return;
            // (a recogniser that's stopped reading without saying so: the oldest goes, past 10 s)
            while (queue.size() > 100) queue.poll();
            byte[] b = new byte[n * 2];
            for (int i = 0; i < n; i++) { b[2 * i] = (byte) s[i]; b[2 * i + 1] = (byte) (s[i] >> 8); }
            queue.add(b);
        }


        void close() { if (!closed) { closed = true; queue.add(END); } }
    }

    // ---- the model's files, from the APK the first time

    private static KeywordSpotter spotter(Context c) throws IOException {
        File dir = new File(c.getNoBackupFilesDir(), "wake/" + version(c));
        if (!new File(dir, "done").exists()) {
            File[] old = new File(c.getNoBackupFilesDir(), "wake").listFiles();
            if (old != null) for (File o : old) wipe(o);
            dir.mkdirs();
            for (String name : new String[] { "libsherpa-onnx-jni.so", "encoder.int8.onnx", "decoder.onnx", "joiner.int8.onnx", "tokens.txt" }) {
                File to = new File(dir, name);
                try (InputStream in = new GZIPInputStream(c.getAssets().open("wake/" + name + ".gz")); OutputStream out = new FileOutputStream(to)) {
                    byte[] b = new byte[1 << 16];
                    for (int k; (k = in.read(b)) > 0;) out.write(b, 0, k);
                }
                to.setReadOnly();
            }
            try (OutputStream out = new FileOutputStream(new File(dir, "keywords.txt"))) { out.write(KEYWORDS.getBytes(java.nio.charset.StandardCharsets.UTF_8)); }
            new File(dir, "done").createNewFile();
        }
        System.load(new File(dir, "libsherpa-onnx-jni.so").getAbsolutePath());
        return new KeywordSpotter(dir.getAbsolutePath(), new File(dir, "keywords.txt").getAbsolutePath(), THRESHOLD, SCORE);
    }

    private static String version(Context c) {
        try { return String.valueOf(c.getPackageManager().getPackageInfo(c.getPackageName(), 0).getLongVersionCode()) + "-" + KEYWORDS.hashCode(); }
        catch (PackageManager.NameNotFoundException e) { return "0"; }
    }

    private static void wipe(File f) {
        File[] in = f.listFiles();
        if (in != null) for (File g : in) wipe(g);
        f.setWritable(true);
        f.delete();
    }
}
