package baude.blood;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaCodec;
import android.media.MediaFormat;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.speech.tts.TextToSpeech;
import android.speech.tts.UtteranceProgressListener;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Locale;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The microphone and the voice, as client/shell.blood's `Speech` has them. Words are heard by Android's own recogniser; a call is a host's Codex's
 * (views/voice/codex.blood), and only its sound is made and played here: Opus, 20 ms at a time, 48 kHz and one channel.
 */
final class Speech {
    static final int ASKED = 5;
    private static final int RATE = 48000, PIECE = 960;
    private final Activity in;
    private final Wire wire;
    private final Handler main = new Handler(Looper.getMainLooper());
    private Runnable whenAllowed, whenNot;
    private JSONObject notice;
    private boolean closed;

    Speech(Activity in, Wire wire) {
        this.in = in;
        this.wire = wire;
        Wake.told = news -> wire.says("speech", news);
    }

    /** All of it on the main thread, which Android's recogniser wants. */
    void does(String tag, String data) {
        main.post(() -> {
            if (closed) return;
            try {
                JSONObject d = new JSONObject(data);
                switch (d.getString("do")) {
                    case "dictate": { long to = d.getLong("to"); allowed(tag, d.getJSONObject("notice"), () -> dictate(to)); return; }
                    case "route":
                        if (ears != null && !stopping) {
                            notice = d.getJSONObject("notice");
                            route(d.getLong("to"));
                            if (ears != null) VoiceService.keep(in, this, notice, muted);
                        }
                        break;
                    case "codex": allowed(tag, d.getJSONObject("notice"), this::call); return;
                    case "opus": if (call != null) call.plays(Base64.getDecoder().decode(d.getString("data"))); break;
                    case "chime": if (call != null) call.chime(); break;
                    case "hush": if (call != null) call.hush(); else if (talking) hush(); break;
                    case "say": if (talking) say(d.optLong("turn"), d.optString("text")); break;
                    case "cue": cue(d.optString("what"), d.optString("sound")); break;
                    case "mute":
                        muted = d.getBoolean("on");
                        if (ears != null && !stopping) {
                            if (muted) ears.cancel(); else listen();
                            if (ears != null) VoiceService.keep(in, this, notice, muted);
                        }
                        break;
                    case "stop": stop(); break;
                    case "leave": MainActivity.leave(); break;
                    // ("Hey Meta": the switch in Settings, with its notification's words; without `on`, only how it is; `over`, Android's page for Draw over other apps)
                    case "wake":
                        if (d.has("on") && in instanceof MainActivity) Wake.set((MainActivity) in, d.getBoolean("on"), d.optJSONObject("notice"));
                        else Wake.say(in);
                        break;
                    case "wake_over": if (in instanceof MainActivity) Wake.allowOver((MainActivity) in); break;
                    case "check": says(0, "checked", hears() ? "" : NONE); break;
                    case "models": wire.answer(tag, new JSONObject().put("rows", new org.json.JSONArray())); return;
                    case "call": { long to = d.getLong("to"); JSONObject n = d.optJSONObject("notice"); allowed(tag, n != null ? n : new JSONObject(), () -> talk(to)); return; }
                    default: break;
                }
                wire.answer(tag, new JSONObject());
            } catch (JSONException | RuntimeException e) { wire.refuse(tag, String.valueOf(e.getMessage())); }
        });
    }

    private interface Job { void run() throws IOException; }

    private void allowed(String tag, JSONObject labels, Job then) {
        Runnable go = () -> {
            if (closed || !MainActivity.inFront()) { wire.refuse(tag, labels.optString("denied")); return; }
            try {
                notice = labels;
                then.run();
                if (ears != null || call != null) VoiceService.keep(in, this, notice, muted);
                wire.answer(tag, new JSONObject());
            }
            catch (IOException | RuntimeException e) { stop(); wire.refuse(tag, String.valueOf(e.getMessage())); }
        };
        if (in.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) { go.run(); return; }
        if (whenNot != null) whenNot.run();
        whenAllowed = go;
        whenNot = () -> wire.refuse(tag, labels.optString("denied"));
        in.requestPermissions(new String[] { Manifest.permission.RECORD_AUDIO }, ASKED);
    }

    void answered(boolean yes) {
        Runnable then = yes ? whenAllowed : whenNot;
        whenAllowed = whenNot = null;
        if (then != null) then.run();
    }

    private void says(long to, String what, String text) {
        try { wire.says("speech", new JSONObject().put("to", to).put("what", what).put("text", text)); } catch (JSONException e) { throw new IllegalStateException(e); }
    }
    private void turns(String what, boolean on) {
        try { wire.says("speech", new JSONObject().put("what", what).put("on", on)); } catch (JSONException e) { throw new IllegalStateException(e); }
    }

    void stop() {
        whenAllowed = whenNot = null;
        quiet();
        talking = false;
        Call c = call;
        call = null;
        if (c != null) c.end();
        if (c != null && ears == null) giveBack();
        VoiceService.drop(in, this);
        muted = false;
        if (ears == null || stopping) return;
        stopping = true;
        long to = heard;
        SpeechRecognizer ending = ears;
        try { ears.stopListening(); } catch (RuntimeException e) { done(to); return; }
        // (some recognisers never say they've ended)
        main.postDelayed(() -> { if (stopping && ears == ending && heard == to) done(to); }, 1500);
    }

    void away() {
        if (!VoiceService.keeps(this) && (ears != null || call != null)) endFromOutside();
    }

    void endFromOutside() {
        try { wire.says("speech", new JSONObject().put("what", "card").put("press", "end")); }
        catch (JSONException impossible) { throw new IllegalStateException(impossible); }
        stop();
        if (ears != null) done(heard);
    }

    void close() {
        closed = true;
        stop();
        if (voice != null) { voice.shutdown(); voice = null; voiceReady = false; }
        if (ears != null) done(heard);
    }

    // ---- words

    private static final String NONE = "No speech recognizer on this phone";
    private SpeechRecognizer ears;
    private long heard;
    private boolean stopping, begun;
    private volatile boolean muted;
    private int busy;

    private boolean near() { return Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(in); }
    private boolean hears() { return near() || SpeechRecognizer.isRecognitionAvailable(in); }

    private void dictate(long to) throws IOException {
        if (!hears()) throw new IOException(NONE);
        if (ears != null) done(heard);
        quiet();
        talking = false;
        // (on the phone itself wherever it can be: what's said is sent nowhere)
        anew();
        heard = to;
        stopping = muted = begun = false;
        busy = 0;
        listen();
    }

    /** Another recogniser, in the place of one that failed. */
    private void anew() {
        SpeechRecognizer old = ears;
        ears = near() ? SpeechRecognizer.createOnDeviceSpeechRecognizer(in) : SpeechRecognizer.createSpeechRecognizer(in);
        ears.setRecognitionListener(new Heard());
        if (old != null) old.destroy();
    }

    /** What's said from here on is another's; the phrase being said stays with the one it began for. */
    private void route(long to) {
        if (ears == null) return;
        long before = heard;
        ears.cancel();
        if (!last.isEmpty()) { says(before, "said", last); last = ""; }
        says(before, "cut", "");
        says(before, "done", "");
        heard = to;
        begun = false;
        listen();
    }

    private void listen() {
        if (ears == null || stopping || muted || saying > 0) return;
        last = "";
        try {
            Intent asked = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true);
            // ("Hey Meta"'s microphone, where it's listening: one microphone, and what was said straight after the words first)
            // (our copy of the last one's end is let go of here: the recogniser has had it, startListening passes it on later)
            closeLent();
            lent = !ownMic && Build.VERSION.SDK_INT >= 33 ? Wake.lend() : null;
            if (lent != null) {
                asked.putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, lent)
                    .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT, 1)
                    .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                    .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE, Wake.RATE);
                ready = false;
            } else if (!ownMic && !pausedWake) { Wake.pause(); pausedWake = true; }
            ears.startListening(asked);
        } catch (RuntimeException failed) {
            fail(failed instanceof SecurityException ? notice.optString("denied") : String.valueOf(failed.getMessage()));
        }
    }

    private void listenIn(long ms) { SpeechRecognizer now = ears; main.postDelayed(() -> { if (ears == now) listen(); }, ms); }

    private void fail(String why) {
        VoiceService.drop(in, this);
        giveBack();
        SpeechRecognizer old = ears;
        ears = null;
        old.destroy();
        says(heard, "failed", why);
        turns("receiving", false);
    }

    private void done(long to) {
        if (ears == null) return;
        VoiceService.drop(in, this);
        giveBack();
        SpeechRecognizer old = ears;
        ears = null;
        old.destroy();
        stopping = false;
        if (!last.isEmpty()) says(to, "said", last);
        last = "";
        says(to, "cut", "");
        says(to, "done", "");
        turns("receiving", false);
    }

    /** The phrase so far. */
    private String last = "";

    /** Lent by "Hey Meta" for this phrase; whether the recogniser has said it's ready with it; whether it can't take sound from us (its own
     * microphone then, with "Hey Meta"'s let go meanwhile). */
    private ParcelFileDescriptor lent;
    private boolean ready, ownMic, pausedWake;

    private void closeLent() {
        if (lent == null) return;
        try { lent.close(); } catch (IOException e) { }
        lent = null;
    }

    private void giveBack() {
        closeLent();
        Wake.back();
        if (pausedWake) { pausedWake = false; Wake.unpause(); }
    }

    private final class Heard implements RecognitionListener {
        private final SpeechRecognizer owner = ears;
        private String words(Bundle b) {
            ArrayList<String> all = b == null ? null : b.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
            return all == null || all.isEmpty() || all.get(0) == null ? "" : all.get(0).trim();
        }
        private void began() { if (!begun) { begun = true; turn++; says(heard, "onset", ""); } }
        @Override public void onReadyForSpeech(Bundle b) { if (ears == owner) { ready = true; turns("receiving", true); } }
        @Override public void onBeginningOfSpeech() { if (ears == owner) began(); }
        @Override public void onPartialResults(Bundle b) {
            String s = words(b);
            if (ears != owner || s.isEmpty()) return;
            began();
            last = s;
            busy = 0;
            says(heard, "partial", s);
        }
        @Override public void onResults(Bundle b) {
            if (ears != owner) return;
            String s = words(b);
            if (begun || !s.isEmpty()) { began(); says(heard, "said", s.isEmpty() ? last : s); }
            begun = false;
            last = "";
            // (back to listening for "Hey Meta" between phrases: Meta may answer aloud before it listens again, a while)
            closeLent();
            Wake.back();
            if (stopping) done(heard); else listen();
        }
        @Override public void onError(int e) {
            if (ears != owner) return;
            // (a recogniser that won't take sound it's given: its own microphone from now on)
            if (lent != null && !ready && !begun && !ownMic && e != SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS) {
                android.util.Log.w("Baude", "the recogniser won't take Hey Meta's sound (" + e + ")");
                ownMic = true;
                closeLent();
                Wake.back();
                anew();
                listen();
                return;
            }
            if (begun) { says(heard, "said", last); begun = false; }
            last = "";
            if (stopping) { done(heard); return; }
            if (e == SpeechRecognizer.ERROR_SPEECH_TIMEOUT || e == SpeechRecognizer.ERROR_NO_MATCH) { busy = 0; listenIn(200); return; }
            // (what passes: its service was cut off or still at the last phrase, the network or the microphone away for a moment)
            if (e >= SpeechRecognizer.ERROR_NETWORK_TIMEOUT && e != SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS && e <= 11 && ++busy <= 6) { anew(); listenIn(300L * busy); return; }
            fail(e == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS ? notice.optString("denied") : "Android speech recognition failed (" + e + ")");
        }
        @Override public void onRmsChanged(float v) {}
        @Override public void onBufferReceived(byte[] b) {}
        @Override public void onEndOfSpeech() {}
        @Override public void onEvent(int e, Bundle b) {}
    }

    // ---- talking with Meta in the phone's own voice: its recogniser hears, its speech engine reads the replies. While it reads
    // nothing's heard (it would hear itself), so it can't be spoken over; it listens again once it's done.

    /** What a test reads of it in the log: no words of what's said. */
    private static final String TALK = "BaudeTalk";
    private TextToSpeech voice;
    private boolean voiceReady, talking;
    /** One more at each onset and each hush: what's to be said in a turn that's gone isn't. */
    private long turn;
    /** Sentences given to the engine and not yet said. */
    private int saying;
    private final ArrayList<String[]> waiting = new ArrayList<>();
    private int said;

    private void talk(long to) throws IOException {
        dictate(to);
        talking = true;
        android.util.Log.i(TALK, "call");
        turn = 0;
        if (voice == null) {
            voice = new TextToSpeech(in, status -> main.post(() -> {
                voiceReady = status == TextToSpeech.SUCCESS;
                android.util.Log.i(TALK, voiceReady ? "voice ready" : "no voice: " + status);
                if (!voiceReady) { waiting.clear(); return; }
                voice.setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build());
                voice.setOnUtteranceProgressListener(new UtteranceProgressListener() {
                    @Override public void onStart(String id) {}
                    @Override public void onDone(String id) { main.post(() -> spoke()); }
                    @Override public void onError(String id) { main.post(() -> spoke()); }
                    @Override public void onStop(String id, boolean interrupted) {}
                });
                for (String[] w : waiting) speak(w[1]);
                waiting.clear();
            }));
        }
    }

    /** A sound that says how the call is: a WAV of plain 16-bit sound, one channel (client/turns.blood). */
    private void cue(String what, String wav) {
        android.util.Log.i(TALK, "cue " + what);
        if (wav.isEmpty()) return;
        byte[] all = Base64.getDecoder().decode(wav);
        if (all.length <= 44) return;
        ByteBuffer head = ByteBuffer.wrap(all).order(ByteOrder.LITTLE_ENDIAN);
        int rate = head.getInt(24);
        AudioTrack t = new AudioTrack.Builder()
            .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
            .setAudioFormat(new AudioFormat.Builder().setSampleRate(rate).setEncoding(AudioFormat.ENCODING_PCM_16BIT).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setTransferMode(AudioTrack.MODE_STATIC).setBufferSizeInBytes(all.length - 44).build();
        t.write(all, 44, all.length - 44);
        t.play();
        main.postDelayed(t::release, (all.length - 44) * 1000L / (rate * 2) + 300);
    }

    private void say(long of, String text) {
        if (of != turn || text.isEmpty()) return;
        if (!voiceReady) { waiting.add(new String[] { String.valueOf(of), text }); return; }
        speak(text);
    }

    private void speak(String text) {
        if (voice == null || !talking) return;
        android.util.Log.i(TALK, "speaks " + text.length());
        if (saying++ == 0) {
            // (it would hear itself)
            if (ears != null) { ears.cancel(); if (begun && !last.isEmpty()) says(heard, "said", last); begun = false; last = ""; }
            turns("speaking", true);
        }
        voice.speak(text, TextToSpeech.QUEUE_ADD, null, "say" + (++said));
    }

    private void spoke() {
        if (saying == 0) return;
        if (--saying > 0) return;
        android.util.Log.i(TALK, "spoke; listens");
        turns("speaking", false);
        listen();
    }

    private void hush() {
        turn++;
        waiting.clear();
        if (saying == 0) return;
        quiet();
        listen();
    }

    /** Nothing more's read aloud. */
    private void quiet() {
        boolean was = saying > 0;
        saying = 0;
        waiting.clear();
        if (voice != null) voice.stop();
        if (was) turns("speaking", false);
    }

    // ---- a call

    private Call call;

    private void call() throws IOException {
        if (ears != null) done(heard);
        if (call != null) call.end();
        muted = false;
        call = new Call();
        if (!pausedWake) { Wake.pause(); pausedWake = true; }
        call.begin();
    }

    private static MediaFormat opus(boolean packs) {
        MediaFormat f = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, RATE, 1);
        if (packs) {
            f.setInteger(MediaFormat.KEY_BIT_RATE, 32000);
            f.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, PIECE * 2);
            return f;
        }
        // (what an Opus file opens with, which the codec asks for before any packet: one channel, no gain, nothing skipped but 80 ms of roll)
        byte[] head = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN).put("OpusHead".getBytes(java.nio.charset.StandardCharsets.US_ASCII))
            .put((byte) 1).put((byte) 1).putShort((short) 0).putInt(RATE).putShort((short) 0).put((byte) 0).array();
        f.setByteBuffer("csd-0", ByteBuffer.wrap(head));
        f.setByteBuffer("csd-1", ByteBuffer.wrap(ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(0).array()));
        f.setByteBuffer("csd-2", ByteBuffer.wrap(ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(80_000_000L).array()));
        return f;
    }

    private final class Call {
        private final HandlerThread thread = new HandlerThread("voice");
        private Handler plays;
        private AudioRecord mic;
        private AudioTrack out;
        private MediaCodec packs, opens;
        private volatile boolean over;
        private boolean recording;
        private boolean speaking;
        private long until, at;
        private int written;

        void begin() throws IOException {
            packs = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS);
            packs.configure(opus(true), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            packs.start();
            opens = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS);
            opens.configure(opus(false), null, null, 0);
            opens.start();
            // (the voice's own echo is taken out of what's heard, by the phone)
            AudioManager audio = in.getSystemService(AudioManager.class);
            audio.setMode(AudioManager.MODE_IN_COMMUNICATION);
            int least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT);
            out = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                .setAudioFormat(new AudioFormat.Builder().setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
                .setBufferSizeInBytes(Math.max(least, RATE)).build();
            out.play();
            int heard = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
            mic = new AudioRecord(MediaRecorder.AudioSource.VOICE_COMMUNICATION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, Math.max(heard, PIECE * 8));
            if (mic.getState() != AudioRecord.STATE_INITIALIZED) throw new IOException("The microphone can't be opened");
            thread.start();
            plays = new Handler(thread.getLooper());
            mic.startRecording();
            new Thread(this::hear, "microphone").start();
            recording = true;
        }

        /** The microphone's sound, a packet for every 20 ms of it. */
        private void hear() {
            byte[] piece = new byte[PIECE * 2];
            MediaCodec.BufferInfo is = new MediaCodec.BufferInfo();
            boolean given = false;
            long n = 0;
            try {
                while (!over) {
                    int got = 0;
                    while (got < piece.length && !over) {
                        int k = mic.read(piece, got, piece.length - got);
                        if (k < 0) throw new IllegalStateException("The microphone stopped (" + k + ")");
                        got += k;
                    }
                    if (over) break;
                    if (!given) { given = true; turns("receiving", true); }
                    if (muted) java.util.Arrays.fill(piece, (byte) 0);
                    int i = packs.dequeueInputBuffer(20_000);
                    if (i >= 0) {
                        packs.getInputBuffer(i).put(piece);
                        packs.queueInputBuffer(i, 0, piece.length, n * 20_000, 0);
                        n++;
                    }
                    for (int o; (o = packs.dequeueOutputBuffer(is, 0)) != MediaCodec.INFO_TRY_AGAIN_LATER;) {
                        if (o < 0) continue;
                        if (is.size > 0 && (is.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                            byte[] p = new byte[is.size];
                            ByteBuffer b = packs.getOutputBuffer(o);
                            b.position(is.offset);
                            b.get(p);
                            says(0, "opus", Base64.getEncoder().encodeToString(p));
                        }
                        packs.releaseOutputBuffer(o, false);
                    }
                }
            } catch (RuntimeException e) {
                if (!over) main.post(() -> { if (call == this) { VoiceService.drop(in, Speech.this); call = null; end(); says(0, "failed", String.valueOf(e.getMessage())); } });
            }
            mic.release();
            packs.release();
        }

        private void on(Runnable r) { if (!over) plays.post(() -> { if (!over) try { r.run(); } catch (RuntimeException e) { android.util.Log.w("Baude", "voice", e); } }); }

        void plays(byte[] packet) {
            on(() -> {
                MediaCodec.BufferInfo is = new MediaCodec.BufferInfo();
                int i = opens.dequeueInputBuffer(20_000);
                if (i >= 0) {
                    opens.getInputBuffer(i).put(packet);
                    opens.queueInputBuffer(i, 0, packet.length, at, 0);
                    at += 20_000;
                }
                for (int o; (o = opens.dequeueOutputBuffer(is, 5_000)) != MediaCodec.INFO_TRY_AGAIN_LATER;) {
                    if (o < 0) continue;
                    byte[] pcm = new byte[is.size];
                    ByteBuffer b = opens.getOutputBuffer(o);
                    b.position(is.offset);
                    b.get(pcm);
                    opens.releaseOutputBuffer(o, false);
                    sound(pcm);
                    if (is.size > 0) break;
                }
            });
        }

        private void sound(byte[] pcm) {
            // (more than 10 s of it waiting is a speaker that's stopped taking it: what's said now is heard next)
            if (written - out.getPlaybackHeadPosition() > RATE * 10) quiet();
            int n = out.write(pcm, 0, pcm.length, AudioTrack.WRITE_NON_BLOCKING);
            // (what doesn't fit is waited for a little: the buffer holds half a second)
            for (int tries = 0; n >= 0 && n < pcm.length && tries < 50 && !over; tries++) {
                android.os.SystemClock.sleep(10);
                int more = out.write(pcm, n, pcm.length - n, AudioTrack.WRITE_NON_BLOCKING);
                if (more < 0) break;
                n += more;
            }
            if (n > 0) written += n / 2;
            // (silence comes too, between the words)
            boolean loud = false;
            for (int i = 0; i + 1 < pcm.length && !loud; i += 2) loud = Math.abs((short) (pcm[i] & 255 | pcm[i + 1] << 8)) > 262;
            if (!loud) return;
            until = android.os.SystemClock.uptimeMillis() + 350;
            if (!speaking) { speaking = true; turns("speaking", true); plays.post(this::still); }
        }

        private void still() {
            if (over || !speaking) return;
            long left = until - android.os.SystemClock.uptimeMillis();
            if (left > 0) plays.postDelayed(this::still, left); else { speaking = false; turns("speaking", false); }
        }

        private void quiet() { out.pause(); out.flush(); written = 0; out.play(); }

        void hush() { on(() -> { quiet(); until = 0; still(); }); }

        /** Two notes: it's connected. */
        void chime() {
            on(() -> {
                ByteBuffer b = ByteBuffer.allocate(8640 * 2).order(ByteOrder.LITTLE_ENDIAN);
                for (int i = 0; i < 8640; i++) {
                    double t = i / (double) RATE, sum = 0;
                    for (int k = 0; k < 2; k++) { double s = Math.max(t - k * 0.047, 0); sum += Math.sin(2 * Math.PI * (k == 1 ? 990 : 660) * s) * Math.min(s * 200, 1) * Math.exp(-30 * s) * Math.min((0.18 - t) * 100, 1); }
                    b.putShort((short) (32767 * 0.085 * sum));
                }
                sound(b.array());
            });
        }

        void end() {
            if (over) return;
            boolean was = speaking;
            over = true;
            in.getSystemService(AudioManager.class).setMode(AudioManager.MODE_NORMAL);
            if (recording) {
                try { mic.stop(); } catch (IllegalStateException alreadyEnded) { }
            }
            // startRecording can fail after playback started, before hear owns these.
            if (!recording) {
                if (mic != null) mic.release();
                if (packs != null) packs.release();
            }
            if (plays != null) plays.post(() -> { opens.release(); out.release(); thread.quitSafely(); });
            else { if (opens != null) opens.release(); if (out != null) out.release(); }
            turns("receiving", false);
            if (was) turns("speaking", false);
        }
    }
}
