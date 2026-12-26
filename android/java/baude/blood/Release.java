package baude.blood;

import java.math.BigInteger;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Base64;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** A package a feed offers, read and judged as client/update.blood does, for while the app isn't there to do it. */
final class Release {
    long code, size;
    String name, file, sha256, commit, published, page, notes, sig;

    /** The newest for this app, whoever signed it; null for none. */
    static Release newest(String feed, String app) throws JSONException {
        JSONArray all = new JSONObject(feed).getJSONArray("apps");
        Release best = null;
        for (int i = 0; i < all.length(); i++) {
            JSONObject p = all.getJSONObject(i);
            if (!app.equals(p.optString("app")) || !"android-arm64".equals(p.optString("target"))) continue;
            Release r = new Release();
            r.code = p.optLong("versionCode"); r.size = p.optLong("size");
            r.name = p.optString("versionName"); r.file = p.optString("file"); r.sha256 = p.optString("sha256").toLowerCase(java.util.Locale.ROOT);
            r.commit = p.optString("commit"); r.published = p.optString("publishedAt"); r.page = p.optString("releaseUrl"); r.notes = p.optString("notes"); r.sig = p.optString("sig");
            if (r.code < 1 || r.size < 1 || r.file.isEmpty() || !r.sha256.matches("[0-9a-f]{64}")) continue;
            if (best == null || r.code > best.code) best = r;
        }
        return best;
    }

    static boolean mayFetch(String url) { return url.startsWith("http://127.0.0.1:") || url.startsWith("http://localhost:") || url.startsWith("https://") && url.length() > 8; }

    /** Its own address, or beside the feed's; "" for one that isn't to be fetched. */
    String beside(String feed) {
        if (file.contains("://")) return mayFetch(file) ? file : "";
        if (file.startsWith("/") || file.contains("..") || !mayFetch(feed)) return "";
        int end = feed.indexOf('?') < 0 ? feed.length() : feed.indexOf('?');
        return feed.substring(0, feed.lastIndexOf('/', end - 1) + 1) + file;
    }

    boolean signedBy(String key, String app) throws GeneralSecurityException {
        for (String x : new String[] { name, file, commit, published, page }) if (x.contains("\n")) return false;
        String text = "baude app 1\n" + app + "\nandroid-arm64\n" + code + "\n" + name + "\n" + file + "\n" + size + "\n" + sha256 + "\n" + commit + "\n" + published + "\n" + page + "\n" + notes;
        try { return verify(Base64.getDecoder().decode(key), text.getBytes(StandardCharsets.UTF_8), Base64.getDecoder().decode(sig)); }
        catch (IllegalArgumentException notBase64) { return false; }
    }

    // Ed25519 (RFC 8032, 5.1.7). Android has it for keys of its own from 13 on, and for one that's given on none of those this app runs on for certain.
    // Nothing here is secret, so it needn't take the same time whatever it's given.
    private static final BigInteger ONE = BigInteger.ONE, TWO = BigInteger.valueOf(2), P = ONE.shiftLeft(255).subtract(BigInteger.valueOf(19)),
        L = ONE.shiftLeft(252).add(new BigInteger("27742317777372353535851937790883648493")),
        D = BigInteger.valueOf(-121665).multiply(BigInteger.valueOf(121666).modInverse(P)).mod(P), ROOT = TWO.modPow(P.subtract(ONE).shiftRight(2), P);

    /** A point: x, y, z and x*y, as X/Z and Y/Z. */
    private static BigInteger[] add(BigInteger[] a, BigInteger[] b) {
        BigInteger t = a[0].multiply(b[0]).mod(P), u = a[1].multiply(b[1]).mod(P), zz = a[2].multiply(b[2]).mod(P), e = D.multiply(t).multiply(u).mod(P), z2 = zz.multiply(zz).mod(P);
        BigInteger cross = a[0].add(a[1]).multiply(b[0].add(b[1])).subtract(t).subtract(u).mod(P), f = z2.subtract(e), g = z2.add(e);
        return new BigInteger[] { zz.multiply(f).multiply(cross).mod(P), zz.multiply(g).multiply(u.add(t)).mod(P), f.multiply(g).mod(P) };
    }

    private static BigInteger[] times(BigInteger n, BigInteger[] p) {
        BigInteger[] out = { BigInteger.ZERO, ONE, ONE };
        for (int i = n.bitLength() - 1; i >= 0; i--) { out = add(out, out); if (n.testBit(i)) out = add(out, p); }
        return out;
    }

    private static BigInteger number(byte[] little) {
        byte[] big = new byte[little.length];
        for (int i = 0; i < big.length; i++) big[i] = little[big.length - 1 - i];
        return new BigInteger(1, big);
    }

    /** null: no point of the curve. */
    private static BigInteger[] point(byte[] from) {
        BigInteger all = number(from), y = all.clearBit(255), yy = y.multiply(y).mod(P);
        if (y.compareTo(P) >= 0) return null;
        BigInteger xx = yy.subtract(ONE).multiply(D.multiply(yy).add(ONE).modInverse(P)).mod(P), x = xx.modPow(P.add(BigInteger.valueOf(3)).shiftRight(3), P);
        if (!x.multiply(x).mod(P).equals(xx)) x = x.multiply(ROOT).mod(P);
        if (!x.multiply(x).mod(P).equals(xx) || x.signum() == 0 && all.testBit(255)) return null;
        return new BigInteger[] { x.testBit(0) == all.testBit(255) ? x : P.subtract(x), y, ONE };
    }

    private static byte[] written(BigInteger[] p) {
        BigInteger z = p[2].modInverse(P), x = p[0].multiply(z).mod(P), y = p[1].multiply(z).mod(P);
        if (x.testBit(0)) y = y.setBit(255);
        byte[] out = new byte[32];
        for (int i = 0; i < 32; i++) out[i] = y.shiftRight(8 * i).byteValue();
        return out;
    }

    static boolean verify(byte[] key, byte[] text, byte[] sig) throws GeneralSecurityException {
        if (key.length != 32 || sig.length != 64) return false;
        byte[] r = Arrays.copyOf(sig, 32), base = new byte[32];
        BigInteger s = number(Arrays.copyOfRange(sig, 32, 64));
        BigInteger[] a = point(key);
        if (a == null || s.compareTo(L) >= 0) return false;
        Arrays.fill(base, (byte)0x66);
        base[0] = 0x58;
        MessageDigest sha = MessageDigest.getInstance("SHA-512");
        sha.update(r); sha.update(key);
        BigInteger k = number(sha.digest(text)).mod(L);
        BigInteger[] less = { P.subtract(a[0]), a[1], a[2] };
        return Arrays.equals(r, written(add(times(s, point(base)), times(k, less))));
    }
}
