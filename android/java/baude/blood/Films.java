package baude.blood;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Movie;
import android.graphics.SurfaceTexture;
import android.media.AudioAttributes;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES11Ext;
import android.opengl.GLES20;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.view.Surface;
import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.util.Base64;
import java.util.HashMap;
import java.util.Map;
import org.json.JSONException;
import org.json.JSONObject;

/** Films, and GIFs that go round, as client/shell.blood's `Play` with a `film` asks for them: each frame is handed to the app, which draws it. */
final class Films {
    private static final int FRAME = 12, EVERY = 250, TURN = 33;

    private static final String PLACES = "attribute vec2 at; uniform mat4 turn; uniform vec2 part; varying vec2 from;"
        + "void main() { gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0); vec2 p = (at - 0.5) * part + 0.5; from = (turn * vec4(p.x, 1.0 - p.y, 0.0, 1.0)).xy; }";
    private static final String INKS = "#extension GL_OES_EGL_image_external : require\nprecision mediump float; varying vec2 from; uniform samplerExternalOES film;"
        + "void main() { gl_FragColor = vec4(texture2D(film, from).rgb, 1.0); }";

    private final Wire wire;
    private final HandlerThread thread = new HandlerThread("films");
    private final Handler on;
    private final Map<String, One> all = new HashMap<>();
    /** Another host's, played or having its first picture made, and the line what comes of them is handed over in: never `thread`, which waits in the
     * player's calls while the player itself waits for more of the film. */
    private final Map<String, FarFilm> fars = new java.util.concurrent.ConcurrentHashMap<>();
    private final java.util.concurrent.ExecutorService pieces = java.util.concurrent.Executors.newSingleThreadExecutor();
    /** The one line first pictures are made in. */
    private final java.util.concurrent.ExecutorService making = java.util.concurrent.Executors.newSingleThreadExecutor();
    private final File cache;
    private EGLDisplay display;
    private EGLContext context;
    private EGLSurface nowhere;
    private int program;

    Films(Wire wire, File cache) { this.wire = wire; this.cache = cache; thread.start(); on = new Handler(thread.getLooper()); }

    void close() {
        on.post(() -> {
            for (One f : all.values().toArray(new One[0])) f.gone();
            if (display != null) {
                EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
                EGL14.eglDestroySurface(display, nowhere);
                EGL14.eglDestroyContext(display, context);
            }
        });
        thread.quitSafely();
        making.shutdownNow();
        pieces.shutdown();
        for (FarFilm f : fars.values()) try { f.close(); } catch (IOException never) { }
    }

    /** {id, film: 0, face: how large at most, far: its name, size, kept: what it's kept by}: another host's film's first picture and how long it is, read as
     * far as that takes, once: what was made is in the app's cache. */
    private void face(String tag, JSONObject d) throws Exception {
        String id = d.getString("id");
        File at = new File(new File(cache, "faces"), named(d.getString("kept")));
        int most = d.getInt("face");
        long size = d.getLong("size");
        if (at.isFile()) { making.execute(() -> { try { made(tag, java.nio.file.Files.readAllBytes(at.toPath())); } catch (IOException | JSONException | RuntimeException e) { wire.refuse(tag, "there's no picture of it"); } }); return; }
        FarFilm f = new FarFilm(wire, cache, id, size, null);
        fars.put(id, f);
        making.execute(() -> {
            try {
                byte[] b = f.face(most);
                File half = new File(at.getPath() + ".new");
                if (at.getParentFile().isDirectory() || at.getParentFile().mkdirs()) { java.nio.file.Files.write(half.toPath(), b); half.renameTo(at); }
                made(tag, b);
            } catch (IOException | JSONException | RuntimeException | OutOfMemoryError e) { wire.refuse(tag, "there's no picture of it"); }
            finally { fars.remove(id, f); }
        });
    }

    /** Its length is before the picture. */
    private void made(String tag, byte[] b) throws JSONException {
        wire.answer(tag, new JSONObject().put("length", ByteBuffer.wrap(b).getDouble()).put("data", android.util.Base64.encodeToString(b, 8, b.length - 8, android.util.Base64.NO_WRAP)));
    }

    private static String named(String of) throws Exception {
        StringBuilder s = new StringBuilder();
        for (byte b : java.security.MessageDigest.getInstance("SHA-256").digest(of.getBytes("UTF-8"))) s.append(String.format("%02x", b));
        return s.toString();
    }

    /** Out of sight nothing goes on. */
    void away(boolean yes) { on.post(() -> { for (One f : all.values().toArray(new One[0])) f.away(yes); }); }

    void play(String tag, JSONObject d) {
        if (pieces.isShutdown()) return;
        if (d.has("piece")) { pieces.execute(() -> piece(tag, d)); return; }
        // (at once: what's to end it may be behind a call that waits for more of it)
        FarFilm left = d.optBoolean("stop") ? fars.get(d.optString("id")) : null;
        if (left != null) pieces.execute(() -> { try { left.close(); } catch (IOException never) { } });
        on.post(() -> {
            try { does(tag, d); }
            catch (Exception | OutOfMemoryError e) { wire.refuse(tag, "can't be played"); }
        });
    }

    private void piece(String tag, JSONObject d) {
        try {
            FarFilm far = fars.get(d.getString("id"));
            if (far != null) far.given(d.getLong("piece"), d.optBoolean("failed") ? null : FarFilm.bytes(d, "data"));
            wire.answer(tag, new JSONObject());
        } catch (IOException | JSONException | RuntimeException | OutOfMemoryError e) { wire.refuse(tag, "can't be played"); }
    }

    private void does(String tag, JSONObject d) throws Exception {
        String id = d.getString("id");
        One f = all.get(id);
        if (d.has("face")) { face(tag, d); return; }
        if (d.has("far")) {
            if (f != null) f.gone();
            begin();
            FarFilm far = new FarFilm(wire, cache, id, d.getLong("size"), FarFilm.bytes(d, "first"));
            fars.put(id, far);
            try { far.begins(); all.put(id, new Film(id, tag, d, far)); }
            catch (Exception | OutOfMemoryError e) { fars.remove(id, far); far.close(); throw e; }
            return;
        }
        if (d.has("data")) {
            if (f != null) f.gone();
            byte[] b = Base64.getMimeDecoder().decode(d.getString("data"));
            if (b.length > 6 && b[0] == 'G' && b[1] == 'I' && b[2] == 'F') { all.put(id, new Gif(id, tag, d, b)); return; }
            begin();
            all.put(id, new Film(id, tag, d, held(b)));
            return;
        }
        // (a file is a computer's)
        if (d.has("file")) throw new IOException("can't be played");
        if (f != null) {
            if (d.optBoolean("stop")) {
                f.gone();
                if (wire.measuring && f.loops)
                    android.util.Log.i("ButterBench", "released " + (f instanceof Gif ? "GIF" : "film") + " slot=" + f.slot + " frames=" + f.delivered);
            } else f.goes(d);
        }
        wire.answer(tag, new JSONObject());
    }

    /** A film that's here whole. */
    private static MediaDataSource held(byte[] bytes) {
        return new MediaDataSource() {
            public int readAt(long at, byte[] to, int from, int n) {
                if (at >= bytes.length) return -1;
                int k = (int)Math.min(n, bytes.length - at);
                System.arraycopy(bytes, (int)at, to, from, k);
                return k;
            }
            public long getSize() { return bytes.length; }
            public void close() { }
        };
    }

    /** One that's played, and how large its frames are handed over: as large as they're drawn, or so much of their middle. */
    private abstract class One {
        final String id, tag;
        final int slot;
        final JSONObject asked;
        final boolean loops;
        boolean gone, away;
        int wide, tall, delivered;
        /** How much of it across and down that is. */
        float across = 1, down = 1;

        One(String id, String tag, JSONObject d) throws JSONException { this.id = id; this.tag = tag; asked = d; slot = d.getInt("film"); loops = d.optBoolean("loop"); }

        void fits(int w, int h) {
            double cw = asked.optDouble("w", 0), ch = asked.optDouble("h", 0);
            if (!asked.optBoolean("cut") || cw < 1 || ch < 1) {
                double most = cw >= 1 ? Math.max(cw, ch) : asked.optDouble("wide", 1920), k = Math.min(1, most / Math.max(w, h));
                wide = (int)Math.max(2, Math.round(w * k)); tall = (int)Math.max(2, Math.round(h * k));
                return;
            }
            double part = Math.min(w, h * cw / ch), k = Math.min(1, cw / part);
            wide = (int)Math.max(2, part * k); tall = (int)Math.max(2, part * ch / cw * k);
            across = (float)(part / w); down = (float)(part * ch / cw / h);
        }

        void hand(ByteBuffer pixels) {
            if (gone) return;
            delivered++;
            wire.tell(FRAME, "", ByteBuffer.allocate(12 + wide * tall * 4).order(ByteOrder.LITTLE_ENDIAN).putInt(slot).putInt(wide).putInt(tall).put(pixels).array());
        }

        void goes(JSONObject d) throws JSONException { }
        abstract void away(boolean yes);
        abstract void gone();
    }

    /** A GIF: Android's own `Movie` says which picture it's on at a time. */
    @SuppressWarnings("deprecation")
    private final class Gif extends One {
        final Movie from;
        final Bitmap sheet;
        final Canvas onto;
        final ByteBuffer out;
        final long began = SystemClock.uptimeMillis();
        final Runnable next = this::turns;
        boolean shown;

        Gif(String id, String tag, JSONObject d, byte[] b) throws Exception {
            super(id, tag, d);
            from = Movie.decodeByteArray(b, 0, b.length);
            if (from == null || from.duration() <= 0 || from.width() < 1) throw new IOException("it doesn't move");
            fits(from.width(), from.height());
            sheet = Bitmap.createBitmap(wide, tall, Bitmap.Config.ARGB_8888);
            onto = new Canvas(sheet);
            float k = wide / (from.width() * across);
            onto.translate(wide / 2f, tall / 2f);
            onto.scale(k, k);
            onto.translate(-from.width() / 2f, -from.height() / 2f);
            out = ByteBuffer.allocate(wide * tall * 4);
            wire.answer(tag, new JSONObject().put("w", from.width()).put("h", from.height()));
            turns();
        }

        void turns() {
            if (gone || away) return;
            if (from.setTime((int)((SystemClock.uptimeMillis() - began) % from.duration())) || !shown) {
                shown = true;
                sheet.eraseColor(0);
                from.draw(onto, 0, 0);
                out.position(0);
                sheet.copyPixelsToBuffer(out);
                out.position(0);
                hand(out);
            }
            on.postDelayed(next, TURN);
        }

        void away(boolean yes) { away = yes; on.removeCallbacks(next); if (!yes) turns(); }
        void gone() { gone = true; on.removeCallbacks(next); all.remove(id, this); }
    }

    /** A place to draw that's never seen. */
    private void begin() throws IOException {
        if (program != 0) return;
        display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] v = new int[2], n = new int[1];
        EGLConfig[] c = new EGLConfig[1];
        boolean ok = EGL14.eglInitialize(display, v, 0, v, 1) && EGL14.eglChooseConfig(display, new int[] { EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
            EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT, EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8, EGL14.EGL_ALPHA_SIZE, 8, EGL14.EGL_NONE }, 0, c, 0, 1, n, 0) && n[0] > 0;
        if (!ok) throw new IOException("Videos can't be drawn here");
        context = EGL14.eglCreateContext(display, c[0], EGL14.EGL_NO_CONTEXT, new int[] { EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE }, 0);
        nowhere = EGL14.eglCreatePbufferSurface(display, c[0], new int[] { EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE }, 0);
        if (!EGL14.eglMakeCurrent(display, nowhere, nowhere, context)) throw new IOException("Videos can't be drawn here");
        int p = GLES20.glCreateProgram();
        GLES20.glAttachShader(p, shader(GLES20.GL_VERTEX_SHADER, PLACES));
        GLES20.glAttachShader(p, shader(GLES20.GL_FRAGMENT_SHADER, INKS));
        GLES20.glLinkProgram(p);
        GLES20.glGetProgramiv(p, GLES20.GL_LINK_STATUS, n, 0);
        if (n[0] == 0) throw new IOException("Videos can't be drawn here");
        program = p;
    }

    private static int shader(int kind, String code) {
        int s = GLES20.glCreateShader(kind);
        GLES20.glShaderSource(s, code);
        GLES20.glCompileShader(s);
        return s;
    }

    private final class Film extends One {
        final MediaPlayer player = new MediaPlayer();
        /** Another host's, which comes as it's played. */
        final FarFilm far;
        final int[] film = new int[1], sheet = new int[1], target = new int[1];
        final SurfaceTexture frames;
        final Surface surface;
        final float[] turn = new float[16];
        boolean ready, wanted, over;
        float speed = 1, runsAt = 1;
        ByteBuffer out;
        final Runnable tell = this::tells;

        Film(String id, String tag, JSONObject d, MediaDataSource from) throws Exception {
            super(id, tag, d);
            far = from instanceof FarFilm ? (FarFilm)from : null;
            wanted = !d.optBoolean("pause");
            GLES20.glGenTextures(1, film, 0);
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, film[0]);
            GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR);
            GLES20.glTexParameteri(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR);
            frames = new SurfaceTexture(film[0]);
            frames.setOnFrameAvailableListener(t -> frame(), on);
            surface = new Surface(frames);
            player.setSurface(surface);
            player.setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build());
            player.setLooping(loops);
            mute(d.optBoolean("mute"));
            player.setOnPreparedListener(p -> begun());
            player.setOnCompletionListener(p -> { wanted = false; over = true; on.removeCallbacks(tell); says(); });
            player.setOnErrorListener((p, a, b) -> {
                if (!ready) wire.refuse(tag, "can't be played");
                else try { wire.says("played", new JSONObject().put("id", id).put("failed", true)); } catch (JSONException never) { }
                gone();
                return true;
            });
            player.setDataSource(from);
            player.prepareAsync();
        }

        void begun() {
            if (gone) return;
            int w = player.getVideoWidth(), h = player.getVideoHeight();
            if (w < 1 || h < 1) { wire.refuse(tag, "can't be played"); gone(); return; }
            ready = true;
            fits(w, h);
            GLES20.glGenTextures(1, sheet, 0);
            GLES20.glGenFramebuffers(1, target, 0);
            GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, sheet[0]);
            GLES20.glTexParameteri(GLES20.GL_TEXTURE_2D, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR);
            GLES20.glTexImage2D(GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGBA, wide, tall, 0, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, null);
            out = ByteBuffer.allocateDirect(wide * tall * 4).order(ByteOrder.nativeOrder());
            try { wire.answer(tag, new JSONObject().put("length", length()).put("w", w).put("h", h)); } catch (JSONException never) { }
            if (wanted && !away) runs(); else player.seekTo(0, MediaPlayer.SEEK_CLOSEST);
        }

        /** Drawn upside down, as what's read back begins at the foot. */
        void frame() {
            if (gone) return;
            frames.updateTexImage();
            if (out == null) return;
            frames.getTransformMatrix(turn);
            GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, target[0]);
            GLES20.glFramebufferTexture2D(GLES20.GL_FRAMEBUFFER, GLES20.GL_COLOR_ATTACHMENT0, GLES20.GL_TEXTURE_2D, sheet[0], 0);
            GLES20.glViewport(0, 0, wide, tall);
            GLES20.glUseProgram(program);
            GLES20.glActiveTexture(GLES20.GL_TEXTURE0);
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, film[0]);
            GLES20.glUniform1i(GLES20.glGetUniformLocation(program, "film"), 0);
            GLES20.glUniform2f(GLES20.glGetUniformLocation(program, "part"), across, down);
            GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(program, "turn"), 1, false, turn, 0);
            FloatBuffer square = ByteBuffer.allocateDirect(32).order(ByteOrder.nativeOrder()).asFloatBuffer().put(new float[] { 0, 0, 1, 0, 0, 1, 1, 1 });
            square.position(0);
            int at = GLES20.glGetAttribLocation(program, "at");
            GLES20.glEnableVertexAttribArray(at);
            GLES20.glVertexAttribPointer(at, 2, GLES20.GL_FLOAT, false, 0, square);
            GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4);
            out.position(0);
            GLES20.glReadPixels(0, 0, wide, tall, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, out);
            out.position(0);
            hand(out);
        }

        double length() { return Math.max(0, player.getDuration()) / 1000.0; }

        void runs() { over = false; player.start(); paced(); on.removeCallbacks(tell); on.postDelayed(tell, EVERY); }

        /** Only of one that's going: a player that's told how fast goes by that alone. */
        void paced() {
            if (speed == runsAt) return;
            try { player.setPlaybackParams(new android.media.PlaybackParams().setSpeed(speed).setPitch(1)); runsAt = speed; }
            catch (IllegalArgumentException | IllegalStateException tooFast) { }
        }

        @Override void goes(JSONObject d) throws JSONException {
            if (d.has("speed")) speed = (float)d.getDouble("speed");
            if (d.has("mute")) mute(d.getBoolean("mute"));
            if (d.has("pause")) wanted = !d.getBoolean("pause");
            if (!ready) return;
            // (put somewhere once it has come to its end, it goes on from there)
            if (d.has("at")) { if (over) wanted = true; over = false; player.seekTo((long)(d.getDouble("at") * 1000), MediaPlayer.SEEK_CLOSEST); }
            if (wanted && !away) runs(); else if (player.isPlaying()) player.pause();
            says();
        }

        void mute(boolean yes) { player.setVolume(yes ? 0 : 1, yes ? 0 : 1); }

        void tells() { if (gone || !wanted || away) return; says(); on.postDelayed(tell, EVERY); }

        void says() {
            if (loops || gone) return;
            try { wire.says("playing", new JSONObject().put("id", id).put("at", over ? length() : player.getCurrentPosition() / 1000.0).put("length", length()).put("on", wanted).put("waits", far != null && wanted && far.waits())); }
            catch (JSONException | IllegalStateException never) { }
        }

        /** One that's watched stays paused as its person comes back; one that goes round goes on. */
        @Override void away(boolean yes) {
            away = yes;
            if (!ready) return;
            if (yes) { if (player.isPlaying()) player.pause(); if (!loops && wanted) { wanted = false; says(); } }
            else if (wanted) runs();
        }

        @Override void gone() {
            if (gone) return;
            gone = true;
            on.removeCallbacks(tell);
            all.remove(id, this);
            // (first: the player ends only once nothing waits for more of it)
            if (far != null) { fars.remove(id, far); try { far.close(); } catch (IOException never) { } }
            player.release();
            surface.release();
            frames.release();
            GLES20.glDeleteTextures(1, film, 0);
            GLES20.glDeleteTextures(1, sheet, 0);
            GLES20.glDeleteFramebuffers(1, target, 0);
        }
    }
}
