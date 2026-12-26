package baude.blood;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.net.ConnectivityManager;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.widget.Toast;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONObject;

/** A newer version of this app: fetched and handed to Android. Where from, which one, whose signature and when are the app's to decide (client/update.blood). */
final class Updates {
    static final String KEPT = "update";
    private static final int FEED = 4 << 20;
    private final Activity in;
    private final Wire wire;
    private final SharedPreferences kept;
    private File waiting;
    /** When Android's page for allowing installs from this app was opened. */
    private long allowing;

    Updates(Activity in, Wire wire) { this.in = in; this.wire = wire; kept = in.getSharedPreferences(KEPT, Context.MODE_PRIVATE); }

    /** Back in front: once installs from this app are allowed, what was pressed goes on. */
    void back() {
        Hourly.takeBack(in);
        if (allowing == 0) return;
        if (System.currentTimeMillis() - allowing < 600_000 && in.getPackageManager().canRequestPackageInstalls()) go();
        allowing = 0;
    }

    /** Update pressed, outside the app's own pages. */
    void go() { try { wire.says("update", new JSONObject().put("go", true)); } catch (org.json.JSONException never) { } }

    JSONObject take(JSONObject o) throws Exception {
        switch (o.getString("do")) {
            case "mine": return mine();
            case "feed": Hourly.from(in, o.getString("url"), o.optString("key"), o.optBoolean("metered")); return new JSONObject().put("text", feed(o.getString("url")));
            case "none": Hourly.none(in); return new JSONObject();
            case "get": return get(o);
            case "unpack": waiting = check(in, o.getLong("code")); return new JSONObject();
            case "place": return place(o);
            default: throw new IOException("Baude can't do this on a phone");
        }
    }

    private JSONObject mine() throws Exception {
        PackageInfo p = in.getPackageManager().getPackageInfo(in.getPackageName(), 0);
        JSONObject o = new JSONObject().put("code", p.getLongVersionCode()).put("name", p.versionName).put("release", true).put("given", given()).put("bundled", true).put("installs", true)
                .put("app", in.getPackageName()).put("target", "android-arm64").put("runs", "Android " + Build.VERSION.RELEASE + " (" + Build.MODEL + ")");
        if (kept.contains("to")) {
            o.put("went", new JSONObject().put("code", kept.getLong("code", 0)).put("to", kept.getString("to", "")));
            // (one that Android is still asking about hasn't gone yet)
            if (p.getLongVersionCode() == kept.getLong("code", 0)) { kept.edit().clear().commit(); empty(in); } else o.remove("went");
        }
        return o;
    }

    /** One made to be given out (android/build.sh, GIVEN=1): it knows where to look of itself. */
    private boolean given() { try (InputStream x = in.getAssets().open("given")) { return true; } catch (IOException none) { return false; } }

    /** Where it's sent on to is asked too (a release's files lie elsewhere than their address), five times at most. */
    private static HttpURLConnection open(String url) throws IOException {
        for (int sent = 0; ; sent++) {
            HttpURLConnection c = ask(url);
            int code = c.getResponseCode();
            if (code == 200) return c;
            String to = code == 301 || code == 302 || code == 303 || code == 307 || code == 308 ? c.getHeaderField("Location") : null;
            c.disconnect();
            if (to == null || sent == 5) throw new IOException("the site answered " + code);
            String next = new URL(new URL(url), to).toString();
            // (only https, or this computer itself, is ever asked for; and from https never back to http)
            if (!Release.mayFetch(next) || url.startsWith("https:") && !next.startsWith("https:")) throw new IOException("sent on to an address that isn't asked");
            url = next;
        }
    }

    private static HttpURLConnection ask(String url) throws IOException {
        HttpURLConnection c = (HttpURLConnection)new URL(url).openConnection();
        c.setConnectTimeout(15000);
        c.setReadTimeout(30000);
        c.setInstanceFollowRedirects(false);
        c.setRequestProperty("Cache-Control", "no-cache");
        return c;
    }

    static String feed(String url) throws IOException {
        HttpURLConnection c = open(url);
        try (InputStream from = c.getInputStream()) {
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] some = new byte[8192];
            for (int n; (n = from.read(some)) > 0; ) { all.write(some, 0, n); if (all.size() > FEED) throw new IOException("the list of versions is too long"); }
            return all.toString("UTF-8");
        } finally { c.disconnect(); }
    }

    private static File folder(Context in) { File d = new File(in.getCacheDir(), "updates"); d.mkdirs(); return d; }
    static File part(Context in, long code) { return new File(folder(in), code + ".part"); }
    /** One that came whole, and is this app's. */
    static File whole(Context in, long code) { return new File(folder(in), code + ".apk"); }

    static void empty(Context in) { File[] all = folder(in).listFiles(); if (all != null) for (File f : all) f.delete(); }

    static final class Came { long size; String sha256; }
    interface Coming { void part(double of); }

    private JSONObject get(JSONObject o) throws Exception {
        long code = o.getLong("code"), size = o.getLong("size");
        // (fetched while the app was away: read again all the same, for what's in it is what counts)
        File have = whole(in, code);
        Came c;
        if (have.length() == size) {
            waiting = null;
            if (!have.renameTo(part(in, code))) throw new IOException("unwritable");
            c = new Came();
            MessageDigest sum = MessageDigest.getInstance("SHA-256");
            try (InputStream from = new FileInputStream(part(in, code))) { byte[] some = new byte[65536]; for (int n; (n = from.read(some)) > 0; ) { sum.update(some, 0, n); c.size += n; } }
            c.sha256 = hex(sum);
        } else {
            if (!o.optBoolean("metered") && in.getSystemService(ConnectivityManager.class).isActiveNetworkMetered()) throw new IOException("metered");
            waiting = null;
            c = fetch(in, o.getString("url"), code, size, at -> { try { wire.says("update", new JSONObject().put("part", at)); } catch (org.json.JSONException never) { } });
        }
        return new JSONObject().put("size", c.size).put("sha256", c.sha256);
    }

    private static String hex(MessageDigest sum) { StringBuilder hex = new StringBuilder(); for (byte b : sum.digest()) hex.append(String.format("%02x", b)); return hex.toString(); }

    /** Into its .part, everything of others gone first; no more of it than it's said to be. */
    static synchronized Came fetch(Context in, String url, long code, long most, Coming coming) throws IOException, java.security.NoSuchAlgorithmException {
        Came came = new Came();
        long said = 0;
        empty(in);
        MessageDigest sum = MessageDigest.getInstance("SHA-256");
        HttpURLConnection c = open(url);
        try (InputStream from = c.getInputStream(); OutputStream out = new FileOutputStream(part(in, code))) {
            byte[] some = new byte[65536];
            for (int n; came.size <= most && (n = from.read(some)) > 0; ) {
                out.write(some, 0, n);
                sum.update(some, 0, n);
                came.size += n;
                if (coming != null && came.size - said > 262144) { said = came.size; coming.part((double)said / most); }
            }
        } finally { c.disconnect(); }
        came.sha256 = hex(sum);
        return came;
    }

    /** This app, at that version, signed by who signed the one that runs: anything else Android would refuse, or put beside it. */
    static File check(Context in, long code) throws IOException, PackageManager.NameNotFoundException {
        File at = part(in, code), apk = whole(in, code);
        PackageManager pm = in.getPackageManager();
        PackageInfo it = pm.getPackageArchiveInfo(at.getPath(), PackageManager.GET_SIGNING_CERTIFICATES);
        String wrong = it == null || it.signingInfo == null ? "unreadable" : !in.getPackageName().equals(it.packageName) || it.getLongVersionCode() != code ? "other app"
                : !signers(it).equals(signers(pm.getPackageInfo(in.getPackageName(), PackageManager.GET_SIGNING_CERTIFICATES))) ? "other key" : "";
        if (wrong.isEmpty() && !at.renameTo(apk)) wrong = "unreadable";
        if (!wrong.isEmpty()) { at.delete(); throw new IOException(wrong); }
        return apk;
    }

    private static Set<Signature> signers(PackageInfo p) { return new HashSet<>(Arrays.asList(p.signingInfo.getApkContentsSigners())); }

    /** Handed to Android, which ends the app and puts the new one in its place. The first time, its person allows installs from this app on Android's own page. */
    /** A link pressed in a chat: only an upgrade of this app by its signer. Android always asks before installing. */
    JSONObject fromChat(byte[] bytes) throws Exception {
        File file = File.createTempFile("update-", ".apk", in.getCacheDir());
        try {
            java.nio.file.Files.write(file.toPath(), bytes);
            PackageManager pm = in.getPackageManager();
            PackageInfo it = pm.getPackageArchiveInfo(file.getPath(), PackageManager.GET_SIGNING_CERTIFICATES);
            PackageInfo mine = pm.getPackageInfo(in.getPackageName(), PackageManager.GET_SIGNING_CERTIFICATES);
            if (it == null || it.signingInfo == null || !mine.packageName.equals(it.packageName)
                    || it.getLongVersionCode() <= mine.getLongVersionCode() || !signers(mine).equals(signers(it)))
                throw new IOException("Not a newer version of Baude signed with the same key");
            JSONObject version = new JSONObject().put("code", it.getLongVersionCode()).put("to", it.versionName);
            return install(file, version, true);
        } finally { file.delete(); }
    }

    private JSONObject place(JSONObject o) throws Exception {
        File apk = waiting;
        if (apk == null || !apk.exists()) throw new IOException("it's gone");
        return install(apk, o, false);
    }

    private JSONObject install(File apk, JSONObject o, boolean chat) throws Exception {
        if (!chat && !in.getPackageManager().canRequestPackageInstalls()) {
            allowing = System.currentTimeMillis();
            in.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + in.getPackageName())));
            return new JSONObject();
        }
        PackageInstaller installer = in.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams how = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        how.setAppPackageName(in.getPackageName());
        how.setSize(apk.length());
        // (its person has just pressed Update: Android needn't ask them again)
        if (Build.VERSION.SDK_INT >= 31) how.setRequireUserAction(chat ? PackageInstaller.SessionParams.USER_ACTION_REQUIRED : PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        int id = installer.createSession(how);
        try (PackageInstaller.Session s = installer.openSession(id)) {
            try (OutputStream out = s.openWrite("baude.apk", 0, apk.length()); InputStream from = new FileInputStream(apk)) {
                byte[] some = new byte[65536];
                for (int n; (n = from.read(some)) > 0; ) out.write(some, 0, n);
                s.fsync(out);
            }
            if (!Hourly.may(in)) in.runOnUiThread(() -> Toast.makeText(in, "Baude closes to update: open it again once it has", Toast.LENGTH_LONG).show());
            kept.edit().putLong("at", System.currentTimeMillis()).putLong("from", in.getPackageManager().getPackageInfo(in.getPackageName(), 0).getLongVersionCode()).putLong("code", o.getLong("code")).putString("to", o.getString("to")).commit();
            s.commit(PendingIntent.getBroadcast(in, id, new Intent(in, Installed.class).setAction(Installed.SAID),
                    PendingIntent.FLAG_UPDATE_CURRENT | (Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0)).getIntentSender());
        } catch (IOException | RuntimeException e) { installer.abandonSession(id); throw e; }
        return new JSONObject();
    }
}
