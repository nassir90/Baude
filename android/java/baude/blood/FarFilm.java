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
    /** (small: nothing of one is of use till all of it has come) */
    static final int PIECE = 128 * 1024;
    /** How far on from what's read it's read ahead, how many are asked for with the one that's waited for, and how often one that failed is asked for
     * again, a second apart. */
    private static final int AHEAD = 48, NEXT = 3, TRIES = 20;

    private final Wire wire;
    private final String id;
    private final long size;
    /** One that's looked at for its picture, and not played, isn't read ahead. */
    private final int ahead;
    private final File at;
    private final RandomAccessFile kept;
    private final BitSet here = new BitSet();
    /** When each that's on its way was asked for. */
    private final java.util.Map<Integer, Long> asked = new java.util.HashMap<>();
    /** How many are asked for at once: as many as come soon, so that what's asked for where it's put doesn't wait behind many others. */
    private int wide = 4;
    /** Where what says where everything is begins, if it's after the rest, as cameras write it: nothing plays without it, so it comes first. 0: it isn't. */
    private long tail;
    /** The one that was read last. */
    private int last;
    private boolean closed;
    /** How often in a row a piece didn't come, and since when a reader has waited for one (0: none does). */
    private int failed;
    private long since;

    FarFilm(Wire wire, File cache, String id, long size, byte[] first) throws IOException {
        this.wire = wire; this.id = id; this.size = size; ahead = first == null ? NEXT : AHEAD;
        at = File.createTempFile("film", null, cache);
        kept = new RandomAccessFile(at, "rw");
        // (nobody else opens it: it goes with the app, however that ends)
        at.delete();
        if (first == null) return;
        // (an ask's is more than a piece of it)
        for (int from = 0; from < first.length; from += PIECE) {
            int n = Math.min(PIECE, first.length - from);
            if (n == PIECE || from + n == size) put(from / PIECE, java.util.Arrays.copyOfRange(first, from, from + n));
        }
        if (!here.get(0)) { close(); throw new IOException("its first piece is short"); }
        tail = index(first);
    }

    /** Its first pieces are asked for: once whoever hands them over knows it. */
    synchronized void begins() throws IOException { more(0); }

    /** Where its index is, if it's beyond these first bytes; 0: it's among them, or can't be told. */
    private long index(byte[] b) {
        java.nio.ByteBuffer in = java.nio.ByteBuffer.wrap(b);
        long at = 0;
        while (at + 16 <= b.length) {
            int i = (int)at;
            long n = in.getInt(i) & 0xffffffffL;
            if (in.getInt(i + 4) == 0x6d6f6f76) return 0;       // moov
            if (n == 1) n = in.getLong(i + 8);
            if (n < 8 || n >= size - at) return 0;
            at += n;
        }
        return at >= b.length ? at : 0;
    }

    /** A piece the app was asked for, or null: it couldn't be had. */
    synchronized void given(long from, byte[] b) throws IOException {
        int n = (int)(from / PIECE);
        Long when = asked.remove(n);
        if (closed) return;
        if (when != null) {
            long took = System.currentTimeMillis() - when;
            wide = took < 400 ? Math.min(16, wide + 1) : took > 1000 ? Math.max(2, wide - 1) : wide;
        }
        if (b != null && b.length == Math.min(PIECE, size - from)) { failed = 0; put(n, b); more(last); } else failed++;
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

    /** What's read, with the few after it: it waits for none of the others. */
    private void want(int p) throws IOException {
        last = p;
        for (int n = p; n <= p + NEXT; n++) if (!here.get(p) || asked.size() < wide) ask(n);
        more(p);
    }

    /** On from there, as many at once as there may be. Its index comes before the rest. */
    private void more(int p) throws IOException {
        if (tail > 0) {
            int from = (int)(tail / PIECE), most = (int)((size - 1) / PIECE);
            if (here.nextClearBit(from) > most) tail = 0;
            else { for (int n = from; n <= most && asked.size() < 8; n++) ask(n); return; }
        }
        for (int n = here.nextClearBit(p); n <= p + ahead && (long)n * PIECE < size && asked.size() < wide; n = here.nextClearBit(n + 1)) ask(n);
    }

    private void ask(int n) throws IOException {
        if ((long)n * PIECE >= size || here.get(n) || asked.containsKey(n)) return;
        asked.put(n, System.currentTimeMillis());
        try { wire.says("wants", new JSONObject().put("id", id).put("at", (long)n * PIECE).put("most", PIECE)); }
        catch (JSONException e) { throw new IOException(e); }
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
