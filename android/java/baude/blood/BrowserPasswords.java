package baude.blood;

import android.content.Context;
import android.net.Uri;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The passwords of one Bot's browser here: a file only Android's keystore opens. No host and no Bot is ever given them. */
final class BrowserPasswords {
    private static final int MOST = 16 << 20;
    private final Context at;
    private final String alias;
    private final AtomicFile file;

    BrowserPasswords(Context at, String profile) {
        this.at = at;
        alias = "baude.blood.Emission." + profile;
        file = new AtomicFile(new File(at.getNoBackupFilesDir(), alias + ".vault"));
    }

    private SecretKey key() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.getKey(alias, null) instanceof SecretKey k) return k;
        // (a file whose key is gone can't be read, and isn't written over)
        if (file.getBaseFile().exists()) throw new IOException("its key is gone");
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build());
        return g.generateKey();
    }

    private JSONObject read() throws GeneralSecurityException, IOException, JSONException {
        if (!file.getBaseFile().exists()) return new JSONObject();
        byte[] b = file.readFully();
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(128, b, 0, 12));
        return new JSONObject(new String(c.doFinal(b, 12, b.length - 12), StandardCharsets.UTF_8));
    }

    /** How many were taken in from a browser's CSV, and how many left out. */
    synchronized int[] take(Uri from) throws GeneralSecurityException, IOException, JSONException {
        ByteArrayOutputStream all = new ByteArrayOutputStream();
        try (InputStream in = at.getContentResolver().openInputStream(from)) {
            if (in == null) throw new IOException("not there");
            byte[] some = new byte[16384];
            for (int n; (n = in.read(some)) >= 0;) {
                if (all.size() + n > MOST) throw new IOException("too big");
                all.write(some, 0, n);
            }
        }
        String text = new String(all.toByteArray(), StandardCharsets.UTF_8);
        List<List<String>> rows = rows(text.startsWith("\ufeff") ? text.substring(1) : text);
        if (rows.isEmpty()) throw new IOException("empty");
        int url = column(rows.get(0), "url"), user = column(rows.get(0), "username"), password = column(rows.get(0), "password");
        JSONObject vault = read();
        Set<List<String>> seen = new HashSet<>();
        int left = 0;
        for (List<String> r : rows.subList(1, rows.size())) {
            if (r.size() <= Math.max(url, Math.max(user, password))) throw new IOException("a row is short");
            String site = origin(r.get(url));
            if (site == null || r.get(password).isEmpty()) { left++; continue; }
            JSONObject its = vault.optJSONObject(site);
            if (its == null) vault.put(site, its = new JSONObject());
            its.put(r.get(user), r.get(password));
            if (!seen.add(List.of(site, r.get(user)))) left++;
        }
        if (seen.isEmpty()) return new int[] {0, left};
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, key());
        byte[] shut = c.doFinal(vault.toString().getBytes(StandardCharsets.UTF_8));
        FileOutputStream to = file.startWrite();
        try { to.write(c.getIV()); to.write(shut); file.finishWrite(to); } catch (IOException e) { file.failWrite(to); throw e; }
        return new int[] {seen.size(), left};
    }

    synchronized Map<String, String> accounts(String site) throws GeneralSecurityException, IOException, JSONException {
        Map<String, String> m = new LinkedHashMap<>();
        JSONObject its = read().optJSONObject(site);
        if (its != null) for (Iterator<String> i = its.keys(); i.hasNext();) { String k = i.next(); m.put(k, its.getString(k)); }
        return m;
    }

    /** What fills them in, in the page: `how` is Emission's own fill-password.js. */
    static String script(String how, String site, String user, String password) {
        return "(() => {const [site,user,password]=" + new JSONArray().put(site).put(user).put(password) + ";\n" + how + "\n})()";
    }

    /** The site an address is of, where that's one passwords are kept for: HTTPS, with nobody named in it. */
    static String origin(String url) {
        URI u;
        try { u = new URI(url == null ? "" : url); } catch (java.net.URISyntaxException e) { return null; }
        if (u.getHost() == null || !"https".equalsIgnoreCase(u.getScheme()) || u.getUserInfo() != null || u.getPort() > 65535) return null;
        return "https://" + u.getHost().toLowerCase(java.util.Locale.ROOT) + (u.getPort() == -1 || u.getPort() == 443 ? "" : ":" + u.getPort());
    }

    private static int column(List<String> head, String name) throws IOException {
        for (int i = 0; i < head.size(); i++) if (head.get(i).equalsIgnoreCase(name)) return i;
        throw new IOException("no " + name);
    }

    /** CSV as browsers write it: a value in quotes has commas, line ends and doubled quotes in it. An empty line is nothing. */
    static List<List<String>> rows(String s) throws IOException {
        List<List<String>> all = new ArrayList<>();
        List<String> row = new ArrayList<>();
        StringBuilder v = new StringBuilder();
        boolean in = false, was = false;
        for (int i = 0; i <= s.length(); i++) {
            char c = i < s.length() ? s.charAt(i) : '\n';
            if (in) {
                if (i == s.length()) throw new IOException("a quote isn't closed");
                if (c != '"') v.append(c);
                else if (i + 1 < s.length() && s.charAt(i + 1) == '"') { v.append(c); i++; }
                else in = false;
            } else if (c == '"' && v.length() == 0 && !was) in = was = true;
            else if (c == ',' || c == '\n' || c == '\r') {
                if (c == ',' || was || v.length() > 0 || !row.isEmpty()) row.add(v.toString());
                v.setLength(0);
                was = false;
                if (c != ',' && !row.isEmpty()) { all.add(row); row = new ArrayList<>(); }
            } else v.append(c);
        }
        return all;
    }
}
