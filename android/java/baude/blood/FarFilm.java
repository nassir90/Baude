package baude.blood;

import android.graphics.Bitmap;
import android.media.MediaDataSource;
import android.media.MediaMetadataRetriever;
import android.util.Base64;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.util.BitSet;
import org.json.JSONException;
import org.json.JSONObject;

/** A film on another host: read a piece at a time as it's played, by way of the app, which asks the host (`wants`, answered by `piece`). What has
 * come is kept in a file of the app's cache till the film's left, never in memory. */
final class FarFilm extends MediaDataSource {
    static final int PIECE = 512 * 1024;
    /** How many after the one that's read are asked for with it, and how often one that failed is asked for again, a second apart. */
    private static final int AHEAD = 2, TRIES = 20;

    private final Wire wire;
    private final String id;
    private final long size;
    private final File at;
    private final RandomAccessFile kept;
    private final BitSet here = new BitSet(), asked = new BitSet();
    private boolean closed;
    /** How often in a row a piece didn't come, and since when a reader has waited for one (0: none does). */
    private int failed;
    private long since;

    FarFilm(Wire wire, File cache, String id, long size, byte[] first) throws IOException {
        this.wire = wire; this.id = id; this.size = size;
        at = File.createTempFile("film", null, cache);
        kept = new RandomAccessFile(at, "rw");
        // (nobody else opens it: it goes with the app, however that ends)
        at.delete();
        if (first == null) return;
        if (first.length != Math.min(PIECE, size)) { close(); throw new IOException("its first piece is short"); }
        put(0, first);
    }

    /** A piece the app was asked for, or null: it couldn't be had. */
    synchronized void given(long from, byte[] b) throws IOException {
        int n = (int)(from / PIECE);
        asked.clear(n);
        if (closed) return;
        if (b != null && b.length == Math.min(PIECE, size - from)) { failed = 0; put(n, b); } else failed++;
        notifyAll();
    }

    private void put(int n, byte[] b) throws IOException { kept.seek((long)n * PIECE); kept.write(b); here.set(n); }

    @Override public synchronized int readAt(long from, byte[] to, int start, int n) throws IOException {
        if (from >= size || n <= 0) return n == 0 ? 0 : -1;
        int p = (int)(from / PIECE);
        want(p);
        try {
            while (!closed && !here.get(p)) {
                if (since == 0) since = System.currentTimeMillis();
                if (failed >= TRIES) throw new IOException("its host doesn't give it");
                int was = failed;
                wait();
                if (failed > was) { wait(1000); }
                if (!closed) want(p);
            }
        } catch (InterruptedException e) { throw new IOException(e); }
        finally { since = 0; }
        if (closed) throw new IOException("closed");
        int k = (int)Math.min(n, Math.min(size - from, PIECE - from % PIECE));
        kept.seek(from);
        kept.readFully(to, start, k);
        return k;
    }

    private void want(int p) throws IOException {
        for (int n = p; n <= p + AHEAD && (long)n * PIECE < size; n++) {
            if (here.get(n) || asked.get(n)) continue;
            asked.set(n);
            try { wire.says("wants", new JSONObject().put("id", id).put("at", (long)n * PIECE).put("most", PIECE)); }
            catch (JSONException e) { throw new IOException(e); }
        }
    }

    /** Whether what plays it has waited long enough for a piece to say so. */
    synchronized boolean waits() { return since != 0 && System.currentTimeMillis() - since > 300; }

    @Override public long getSize() { return size; }

    @Override public synchronized void close() throws IOException { if (closed) return; closed = true; notifyAll(); kept.close(); }

    /** How long it is, eight bytes, and its first picture, `most` across at most, as a JPEG. */
    byte[] face(int most) throws IOException {
        MediaMetadataRetriever r = new MediaMetadataRetriever();
        try {
            r.setDataSource(this);
            Bitmap b = r.getFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC);
            if (b == null) throw new IOException("it has no picture");
            float k = Math.min(1, most / (float)Math.max(b.getWidth(), b.getHeight()));
            Bitmap small = Bitmap.createScaledBitmap(b, Math.max(1, Math.round(b.getWidth() * k)), Math.max(1, Math.round(b.getHeight() * k)), true);
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            String ms = r.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION);
            out.write(java.nio.ByteBuffer.allocate(8).putDouble(ms == null ? 0 : Long.parseLong(ms) / 1000.0).array());
            small.compress(Bitmap.CompressFormat.JPEG, 88, out);
            return out.toByteArray();
        } catch (RuntimeException e) { throw new IOException("it has no picture"); }
        finally { close(); try { r.release(); } catch (IOException | RuntimeException never) { } }
    }

    static byte[] bytes(JSONObject d, String key) throws JSONException { return Base64.decode(d.getString(key), Base64.DEFAULT); }
}
