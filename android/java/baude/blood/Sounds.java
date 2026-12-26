package baude.blood;

import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.os.Handler;
import android.os.Looper;
import java.io.IOException;
import java.util.Base64;
import java.util.HashMap;
import java.util.Map;
import org.json.JSONException;
import org.json.JSONObject;

/** A sound in a chat, played (client/shell.blood's `Play`, of a whole one: what comes piece by piece is a call's, `Speech`). */
final class Sounds {
    private final Wire wire;
    private final Handler main = new Handler(Looper.getMainLooper());
    private boolean closed;
    private final Map<String, MediaPlayer> on = new HashMap<>();

    Sounds(Wire wire) { this.wire = wire; }

    void play(String tag, String data) {
        main.post(() -> {
            if (closed) return;
            try { does(tag, new JSONObject(data)); }
            catch (JSONException | IOException | RuntimeException e) { wire.refuse(tag, String.valueOf(e.getMessage())); }
        });
    }

    private void does(String tag, JSONObject d) throws JSONException, IOException {
        String id = d.getString("id");
        if (d.optBoolean("stop")) { end(id); wire.answer(tag, new JSONObject()); return; }
        MediaPlayer p = on.get(id);
        if (!d.has("sound")) {
            if (p == null) throw new IOException("that sound isn't there any more");
            if (d.has("at")) p.seekTo((long)(d.getDouble("at") * 1000), MediaPlayer.SEEK_CLOSEST);
            main.removeCallbacksAndMessages(p);
            if (d.optBoolean("pause")) p.pause();
            else { p.start(); follow(id, p); }
            says(id, p, !d.optBoolean("pause"));
            wire.answer(tag, length(p));
            return;
        }
        end(id);
        byte[] all = Base64.getMimeDecoder().decode(d.getString("sound"));
        MediaPlayer n = new MediaPlayer();
        on.put(id, n);
        try { prepare(tag, id, n, all); }
        catch (IOException | RuntimeException e) { end(id); throw e; }
    }

    private void prepare(String tag, String id, MediaPlayer n, byte[] all) throws IOException {
        n.setDataSource(new MediaDataSource() {
            @Override public int readAt(long at, byte[] to, int from, int size) {
                if (at >= all.length) return -1;
                int k = (int)Math.min(size, all.length - at);
                System.arraycopy(all, (int)at, to, from, k);
                return k;
            }
            @Override public long getSize() { return all.length; }
            @Override public void close() {}
        });
        n.setOnPreparedListener(x -> {
            if (on.get(id) != n) return;
            try {
                n.start();
                says(id, n, true);
                wire.answer(tag, length(n));
                follow(id, n);
            } catch (JSONException | RuntimeException e) { end(id); wire.refuse(tag, "this phone can't play it"); }
        });
        n.setOnCompletionListener(x -> {
            if (on.get(id) != n) return;
            end(id);
            try { wire.says("played", new JSONObject().put("id", id)); } catch (JSONException never) { }
        });
        n.setOnErrorListener((x, what, more) -> {
            boolean mine = on.get(id) == n;
            if (mine) { end(id); wire.refuse(tag, "this phone can't play it"); }
            return true;
        });
        n.prepareAsync();
    }

    private static JSONObject length(MediaPlayer p) throws JSONException { return new JSONObject().put("length", p.getDuration() / 1000.0); }

    private void says(String id, MediaPlayer p, boolean plays) throws JSONException {
        wire.says("playing", new JSONObject().put("id", id).put("at", p.getCurrentPosition() / 1000.0).put("length", p.getDuration() / 1000.0).put("on", plays));
    }

    private void follow(String id, MediaPlayer p) {
        main.postDelayed(() -> {
            if (on.get(id) != p) return;
            try { if (p.isPlaying()) says(id, p, true); }
            catch (IllegalStateException failed) { end(id); return; }
            catch (JSONException never) { }
            follow(id, p);
        }, p, 250);
    }

    private void end(String id) { MediaPlayer p = on.remove(id); if (p != null) { main.removeCallbacksAndMessages(p); p.release(); } }

    void close() { closed = true; main.removeCallbacksAndMessages(null); for (MediaPlayer p : on.values()) p.release(); on.clear(); }
}
