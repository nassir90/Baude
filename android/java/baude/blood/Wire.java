package baude.blood;

import android.content.SharedPreferences;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URI;
import java.net.URLEncoder;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.bloodlang.ui.BloodView;

/** The app's wire over WebSockets, and its sign-in. What to connect to and send, and when, is the app's (main.blood). */
final class Wire implements BloodView.Outbox {
    private static final int OPENED = 0, CLOSED = 1, LINE = 2, SIGNED_IN = 3, SIGNED_OUT = 4, LOOK = 6, SERVER = 7, ANSWER = 8, REFUSED = 9, SAID = 10, HEARING = 11, TICK = 100, RULER = 101, WAKE = 103, SHARED = 105, BOTS = 106, CODE = 107;
    /** What it asks of the phone is numbered from here (views/bridge.blood's `next_out`). */
    private static final int ASKS = 6;
    private static final String LISTING = "hosts";
    private static final byte[] NONE = new byte[0];
    private final BloodView view;
    private final SharedPreferences kept;
    private final java.io.File ruler;
    private final Map<String, WebSocket> sockets = new ConcurrentHashMap<>();
    private final Map<String, Ssh> direct = new ConcurrentHashMap<>();
    /** The hosts' keys that were said yes to (Ssh). */
    private final SharedPreferences trusted;
    private final ExecutorService images = Executors.newSingleThreadExecutor();
    private final ExecutorService web = Executors.newSingleThreadExecutor();
    private final android.os.Handler clock = new android.os.Handler(android.os.Looper.getMainLooper());
    private final Runnable tick = this::tick;
    private volatile Shell shell;

    Wire(BloodView view, SharedPreferences kept, SharedPreferences trusted, java.io.File ruler) {
        this.trusted = trusted;
        this.view = view;
        this.kept = kept;
        this.ruler = ruler;
    }

    void shell(Shell s) { shell = s; }

    /** This phone as a host of its own: its lines go to it, not over the network. */
    static final String PHONE = "phone";
    private volatile PhoneHost phone;
    private volatile PhoneHost.Head head;

    void phone(PhoneHost p) { phone = p; }

    private volatile Runnable taken, dropped;

    /** What was shared is in its chat, or was let go of. */
    void onShared(Runnable taken, Runnable dropped) { this.dropped = dropped; this.taken = taken; }

    volatile boolean measuring;

    void tell(int what, String host, byte[] text) {
        if (what == 110) measuring = true;
        tell(what, host, text, () -> true);
    }

    private void tell(int what, String host, byte[] text, java.util.function.BooleanSupplier current) {
        byte[] h = host.getBytes(StandardCharsets.UTF_8);
        view.postEvent(what, ByteBuffer.allocate(4 + h.length + text.length).order(ByteOrder.LITTLE_ENDIAN).putInt(h.length).put(h).put(text).array(), current);
    }

    private void tell(int what, String text) { tell(what, "", text.getBytes(StandardCharsets.UTF_8)); }

    void answer(String tag, org.json.JSONObject o) { tell(ANSWER, tag, o.toString().getBytes(StandardCharsets.UTF_8)); }

    void refuse(String tag, String why) { tell(REFUSED, tag, why.getBytes(StandardCharsets.UTF_8)); }

    /** What Android says unasked: client/shell.blood has what there is. */
    void says(String what, org.json.JSONObject o) { tell(SAID, what, o.toString().getBytes(StandardCharsets.UTF_8)); }

    void look(boolean dark) {
        String accent = android.os.Build.VERSION.SDK_INT >= 31
                ? String.format(java.util.Locale.ROOT, "#%06x", view.getContext().getColor(android.R.color.system_accent1_500) & 0xffffff)
                : "";
        tell(LOOK, accent, (dark ? "dark" : "light").getBytes(StandardCharsets.UTF_8));
    }

    void server() { tell(SERVER, kept.getString("server", "")); }

    /** How wide the letters are, as an earlier run measured them. */
    void ruler() {
        try { tell(RULER, "", java.nio.file.Files.readAllBytes(ruler.toPath())); } catch (IOException none) { }
    }

    /** The code font picked in its settings (settings.json's code_font). */
    void code(java.io.File settings) {
        try { tell(CODE, new org.json.JSONObject(new String(java.nio.file.Files.readAllBytes(settings.toPath()), StandardCharsets.UTF_8)).optString("code_font")); } catch (IOException | org.json.JSONException none) { }
    }

    private void keepRuler(byte[] data) {
        java.io.File half = new java.io.File(ruler.getPath() + ".new");
        try { java.nio.file.Files.write(half.toPath(), data); } catch (IOException e) { return; }
        half.renameTo(ruler);
    }

    void tick() {
        long seed = new java.security.SecureRandom().nextLong();
        view.postEvent(TICK, ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN).putLong(System.currentTimeMillis()).putLong(seed).array());
    }

    void close() {
        clock.removeCallbacks(tick);
        drop(PHONE);
        for (WebSocket s : sockets.values()) s.close();
        sockets.clear();
        for (Ssh s : direct.values()) s.close();
        direct.clear();
        images.shutdown();
        web.shutdown();
    }

    @Override public void take(byte[] m) {
        int split = 5 + ByteBuffer.wrap(m).order(ByteOrder.LITTLE_ENDIAN).getInt(1);
        String host = new String(m, 5, split - 5, StandardCharsets.UTF_8);
        if (m[0] == ASKS + Shell.KEEP) {
            Shell s = shell;
            if (s != null) s.keep(host, m, split);
            return;
        }
        byte[] data = java.util.Arrays.copyOfRange(m, split, m.length);
        switch (m[0]) {
            case 0: open(host, data); break;
            case 1: drop(host); break;
            case 2: {
                PhoneHost.Head h = head;
                if (host.equals(PHONE)) { if (h != null) try { phone.take(h, new org.json.JSONObject(new String(data, StandardCharsets.UTF_8))); } catch (org.json.JSONException never) { } break; }
                WebSocket s = sockets.get(host);
                if (s != null) { s.send(data); break; }
                Ssh d = direct.get(host);
                if (d != null) d.send(data);
                break;
            }
            case 3: web.execute(this::who); break;
            case 4: web.execute(() -> signIn(host, data)); break;
            case 5: web.execute(this::signOut); break;
            case 115: images.execute(() -> {
                try {
                    byte[] answer = PictureRegion.decode(data);
                    if (answer != null && !images.isShutdown()) tell(115, "", answer);
                } catch (IOException | RuntimeException unsupported) {
                    // Keep the overview if the format cannot supply a region.
                }
            }); break;
            case 111: images.execute(() -> decodePicture(data)); break;
            case 110: measuring = false; web.execute(() -> {
                try { java.nio.file.Files.write(new java.io.File(ruler.getParentFile(), "butterbench.csv").toPath(), data); }
                catch (IOException e) { android.util.Log.e("ButterBench", "CSV", e); }
            }); break;
            case RULER: web.execute(() -> keepRuler(data)); break;
            case BOTS: { Shell s = shell; if (s != null) s.bots(new String(data, StandardCharsets.UTF_8)); break; }
            case SHARED: { Runnable r = taken; if (r != null) clock.post(data[0] == 0 ? r : dropped); break; }
            // (it has something to do before the next half second's over)
            case WAKE: clock.removeCallbacks(tick); clock.postDelayed(tick, Math.max(0, ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN).getLong() - System.currentTimeMillis())); break;
            default: { Shell s = shell; if (m[0] >= ASKS && s != null) s.take(m[0] - ASKS, host, new String(data, StandardCharsets.UTF_8)); }
        }
    }

    static byte[] rgba(android.graphics.Bitmap bitmap, int w, int h, int header) {
        // getPixels returns straight ARGB even for premultiplied and padded bitmaps.
        int[] row = new int[w];
        byte[] rgba = new byte[header + 4 * w * h];
        int i = header;
        for (int y = 0; y < h; y++) {
            bitmap.getPixels(row, 0, w, 0, y, w, 1);
            for (int pixel : row) {
                rgba[i++] = (byte)(pixel >>> 16);
                rgba[i++] = (byte)(pixel >>> 8);
                rgba[i++] = (byte)pixel;
                rgba[i++] = (byte)(pixel >>> 24);
            }
        }
        return rgba;
    }

    private void decodePicture(byte[] data) {
        long start = System.nanoTime();
        android.graphics.Bitmap bitmap = null;
        byte[] answer = new byte[8];
        try {
            ByteBuffer request = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
            int w = request.getInt(), h = request.getInt();
            boolean crop = request.get() != 0;
            if (w <= 0 || h <= 0 || (long)w * h > 2000000) return;
            bitmap = android.graphics.ImageDecoder.decodeBitmap(
                    android.graphics.ImageDecoder.createSource(request.slice()), (decoder, info, source) -> {
                        decoder.setAllocator(android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE);
                        decoder.setTargetColorSpace(android.graphics.ColorSpace.get(android.graphics.ColorSpace.Named.SRGB));
                        if (!crop) {
                            decoder.setTargetSize(w, h);
                            return;
                        }
                        // ImageDecoder crops after scaling. Fill the target and
                        // take its centre, matching kit's gallery thumbnails.
                        int iw = info.getSize().getWidth(), ih = info.getSize().getHeight();
                        double scale = Math.max((double)w / iw, (double)h / ih);
                        int sw = Math.max(w, (int)Math.round(scale * iw));
                        int sh = Math.max(h, (int)Math.round(scale * ih));
                        if ((long)sw * sh > 8000000) throw new IllegalArgumentException("extreme aspect ratio");
                        int x = (sw - w) / 2, y = (sh - h) / 2;
                        decoder.setTargetSize(sw, sh);
                        decoder.setCrop(new android.graphics.Rect(x, y, x + w, y + h));
                    });
            answer = rgba(bitmap, w, h, 8);
        } catch (IOException | RuntimeException bad) {
            // The common decoder handles unsupported formats on the next request.
        } finally {
            if (bitmap != null) bitmap.recycle();
            ByteBuffer.wrap(answer).order(ByteOrder.LITTLE_ENDIAN).putLong(System.nanoTime() - start);
            if (!images.isShutdown()) tell(111, "", answer);
        }
    }

    private void drop(String host) {
        if (host.equals(PHONE)) { PhoneHost.Head h = head; head = null; if (h != null) phone.take(h, null); return; }
        WebSocket s = sockets.remove(host);
        if (s != null) { s.close(); linked(host, "let_go", ""); }
        Ssh d = direct.remove(host);
        if (d != null) { d.close(); linked(host, "let_go", ""); }
    }

    /** A host's connection is there, or it went, or a try at it failed: the phone's own telemetry has it, by the host's id once that's known. */
    private void linked(String key, String reason, String why) {
        PhoneHost p = phone;
        if (p == null || key.equals(LISTING)) return;
        String id = key, name = key;
        for (Reach.Host h : p.reach.hosts()) if (h.key.equals(key)) { id = h.id; name = h.name; }
        if (reason == null) p.telemetry.up(key, id, name); else p.telemetry.down(key, id, name, reason, why, "");
    }

    private static String path(String host) throws java.io.UnsupportedEncodingException { return "/api/hosts/" + URLEncoder.encode(host.split(" ")[0], "UTF-8").replace("+", "%20") + "/connect"; }

    /** A connection to a host of this phone's agents' own, besides the app's. */
    static Reach.Line channel(SharedPreferences kept, SharedPreferences trusted, String host, Reach.Heard heard) {
        try {
            WebSocket.Listener to = new WebSocket.Listener() {
                @Override public void opened() { heard.opened(); }
                @Override public void text(byte[] line) { try { heard.line(new org.json.JSONObject(new String(line, StandardCharsets.UTF_8))); } catch (org.json.JSONException odd) { } }
                @Override public void closed(int code, String why) { heard.closed(why); }
            };
            if (host.startsWith(SSH)) {
                // (the app has asked about its key: this one doesn't)
                Ssh d = new Ssh(trusted, host.substring(SSH.length()), to, (address, kind, fingerprint) -> { });
                return new Reach.Line() {
                    @Override public void send(org.json.JSONObject o) { d.send(o.toString().getBytes(StandardCharsets.UTF_8)); }
                    @Override public void close() { d.close(); }
                };
            }
            WebSocket s = new WebSocket(new URI(kept.getString("server", "")), path(host), kept.getString("cookie", ""), to);
            return new Reach.Line() {
                @Override public void send(org.json.JSONObject o) { s.send(o.toString().getBytes(StandardCharsets.UTF_8)); }
                @Override public void close() { s.close(); }
            };
        } catch (Exception e) {
            heard.closed(String.valueOf(e.getMessage()));
            return new Reach.Line() { @Override public void send(org.json.JSONObject o) { } @Override public void close() { } };
        }
    }

    /** `where`: for what goes by ssh, where that goes. */
    private void open(String host, byte[] where) {
        drop(host);
        if (host.equals(PHONE)) {
            if (phone == null) { tell(CLOSED, host, NONE); return; }
            head = new PhoneHost.Head(o -> tell(LINE, PHONE, o.toString().getBytes(StandardCharsets.UTF_8)));
            tell(OPENED, host, NONE);
            return;
        }
        if (host.startsWith(SSH)) { ssh(host, null); return; }
        if (where.length > 0) try { ssh(host, SSH + new org.json.JSONObject(new String(where, StandardCharsets.UTF_8)).getString("dest")); return; } catch (org.json.JSONException never) { }
        String path;
        URI server;
        try {
            path = host.equals(LISTING) ? "/api/hosts" : path(host);
            server = new URI(kept.getString("server", ""));
        } catch (Exception e) { tell(CLOSED, host, String.valueOf(e.getMessage()).getBytes(StandardCharsets.UTF_8)); return; }
        WebSocket[] own = new WebSocket[1];
        synchronized (own) {
            own[0] = new WebSocket(server, path, kept.getString("cookie", ""), new WebSocket.Listener() {
                private boolean mine() { synchronized (own) { return sockets.get(host) == own[0]; } }
                @Override public void opened() { if (mine()) { linked(host, null, null); tell(OPENED, host, NONE, this::mine); } }
                @Override public void text(byte[] line) { if (mine()) tell(LINE, host, line, this::mine); }
                @Override public void progress() { if (mine()) tell(HEARING, host, NONE, this::mine); }
                @Override public void closed(int code, String why) {
                    if (!mine()) return;
                    Exception e = own[0].error;
                    linked(host, code == 4000 ? "auth" : e != null ? Telemetry.reason(e) : why.isEmpty() ? "eof" : "server_closed", e != null ? e.getClass().getName() + ": " + why : why);
                    tell(CLOSED, host, (why.isEmpty() ? "the connection ended" : why).getBytes(StandardCharsets.UTF_8),
                            () -> sockets.remove(host, own[0]));
                    if (host.equals(LISTING) || code == 4000) try { web.execute(Wire.this::stillIn); } catch (java.util.concurrent.RejectedExecutionException closing) { }
                }
            });
            sockets.put(host, own[0]);
        }
    }

    private static final String SSH = "ssh:";

    /** By ssh, with this phone's own key: no server between. `on`: on the connection that's there by that name, not one of its own. */
    private void ssh(String host, String on) {
        Ssh[] own = new Ssh[1];
        synchronized (own) {
            WebSocket.Listener to = new WebSocket.Listener() {
                private boolean mine() { synchronized (own) { return direct.get(host) == own[0]; } }
                @Override public void opened() {
                    if (!mine()) return;
                    linked(host, null, null);
                    tell(OPENED, host, NONE, this::mine);
                    Shell s = shell;
                    if (on == null && s != null) s.signedIn();
                }
                @Override public void text(byte[] line) { if (mine()) tell(LINE, host, line, this::mine); }
                @Override public void progress() { if (mine()) tell(HEARING, host, NONE, this::mine); }
                @Override public void closed(int code, String why) {
                    if (!mine()) return;
                    linked(host, why.isEmpty() ? "eof" : "server_closed", why);
                    tell(CLOSED, host, (why.isEmpty() ? "the connection ended" : why).getBytes(StandardCharsets.UTF_8),
                            () -> direct.remove(host, own[0]));
                }
            };
            own[0] = on != null ? new Ssh(direct.get(on), to) : new Ssh(trusted, host.substring(SSH.length()), to, (address, kind, fingerprint) -> {
                try { says("host_key", new org.json.JSONObject().put("key", host).put("address", address).put("kind", kind).put("fingerprint", fingerprint)); } catch (org.json.JSONException never) { }
            }, this::password);
            direct.put(host, own[0]);
        }
    }

    /** Asked by JSch after host verification, only if public key authentication failed and password login is offered. */
    private String password(String dest) {
        java.util.concurrent.CountDownLatch done = new java.util.concurrent.CountDownLatch(1);
        String[] answer = {null};
        android.app.AlertDialog[] dialog = {null};
        clock.post(() -> {
            if (!view.hasWindowFocus() || done.getCount() == 0) { done.countDown(); return; }
            android.widget.EditText field = new android.widget.EditText(view.getContext());
            field.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
            field.setImportantForAutofill(android.view.View.IMPORTANT_FOR_AUTOFILL_NO);
            field.setHint("Password");
            dialog[0] = new android.app.AlertDialog.Builder(view.getContext())
                .setTitle("Add this phone’s key?")
                .setMessage("Use the password for " + dest + " once to add this phone’s public key to ~/.ssh/authorized_keys.")
                .setView(field)
                .setPositiveButton("Add Key", (d, which) -> answer[0] = field.getText().toString())
                .setNegativeButton(android.R.string.cancel, null)
                .setOnDismissListener(d -> { field.getText().clear(); done.countDown(); })
                .create();
            dialog[0].getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE);
            dialog[0].show();
        });
        try {
            if (done.await(25, java.util.concurrent.TimeUnit.SECONDS)) return answer[0];
        } catch (InterruptedException stopped) { Thread.currentThread().interrupt(); }
        done.countDown();
        clock.post(() -> { if (dialog[0] != null) dialog[0].dismiss(); });
        return null;
    }

    /** The address as typed, whole. Plain http is only for a server on this network: a password would be readable on the way. */
    private static URI address(String typed) throws IOException {
        String at = typed.trim().replaceAll("/+$", "");
        if (!at.contains("://")) at = "https://" + at;
        URI u;
        try { u = new URI(at); } catch (java.net.URISyntaxException e) { throw new IOException("That isn't a server's address"); }
        String scheme = String.valueOf(u.getScheme()).toLowerCase(java.util.Locale.ROOT);
        if (u.getHost() == null || u.getRawUserInfo() != null || !(u.getRawPath() == null || u.getRawPath().isEmpty()) || !(scheme.equals("https") || scheme.equals("http")))
            throw new IOException("That isn't a server's address");
        if (scheme.equals("http")) for (InetAddress a : InetAddress.getAllByName(u.getHost())) {
            byte[] b = a.getAddress();
            boolean tailnet = b.length == 4 && (b[0] & 255) == 100 && (b[1] & 0xc0) == 64;
            boolean local6 = b.length == 16 && (b[0] & 0xfe) == 0xfc;
            if (!(a.isLoopbackAddress() || a.isSiteLocalAddress() || a.isLinkLocalAddress() || tailnet || local6))
                throw new IOException("An http address has to be on your own network. Use https");
        }
        return URI.create(scheme + "://" + u.getRawAuthority());
    }

    private static HttpURLConnection request(String server, String path, String cookie, byte[] body) throws IOException {
        HttpURLConnection c = (HttpURLConnection)new java.net.URL(server + path).openConnection();
        c.setConnectTimeout(10000);
        c.setReadTimeout(15000);
        c.setInstanceFollowRedirects(false);
        c.setRequestProperty("Origin", server);
        if (!cookie.isEmpty()) c.setRequestProperty("Cookie", cookie);
        if (body != null) {
            c.setRequestMethod("POST");
            c.setDoOutput(true);
            c.setRequestProperty("Content-Type", "application/json");
            try (java.io.OutputStream out = c.getOutputStream()) { out.write(body); }
            catch (IOException | RuntimeException e) { c.disconnect(); throw e; }
        }
        return c;
    }

    private static int status(HttpURLConnection c) throws IOException {
        try { return c.getResponseCode(); }
        finally { c.disconnect(); }
    }

    private static String text(InputStream in) throws IOException {
        if (in == null) return "";
        try (InputStream from = in) {
            java.io.ByteArrayOutputStream all = new java.io.ByteArrayOutputStream();
            byte[] some = new byte[8192];
            for (int n; (n = from.read(some)) > 0 && all.size() < 1 << 20; ) all.write(some, 0, n);
            return all.toString("UTF-8");
        }
    }

    /** The server ends a connection for many reasons: it's asked if the sign-in is one. */
    private void stillIn() {
        String cookie = kept.getString("cookie", "");
        if (cookie.isEmpty()) return;
        try {
            if (status(request(kept.getString("server", ""), "/api/me", cookie, null)) != 204) return;
            kept.edit().remove("cookie").remove("name").commit();
            tell(SIGNED_OUT, "The sign-in to the server ran out. Sign in again");
        } catch (IOException unreachable) { }
    }

    private void who() {
        String server = kept.getString("server", ""), cookie = kept.getString("cookie", "");
        if (server.isEmpty() || cookie.isEmpty()) { tell(SIGNED_OUT, ""); return; }
        HttpURLConnection c = null;
        try {
            c = request(server, "/api/me", cookie, null);
            int code = c.getResponseCode();
            if (code >= 500) throw new IOException("it answered " + code);
            if (code == 200) {
                String name = new org.json.JSONObject(text(c.getInputStream())).getString("name");
                kept.edit().putString("name", name).apply();
                tell(SIGNED_IN, name);
                Shell s = shell;
                if (s != null) s.signedIn();
            }
            else tell(SIGNED_OUT, "");
        } catch (Exception e) {
            // (signed in as it was closed, it opens on what it kept: its connections say what's wrong, and end it if the sign-in has run out)
            String name = kept.getString("name", "");
            if (name.isEmpty()) tell(SIGNED_OUT, "Can't reach the server at the moment: " + e.getMessage()); else tell(SIGNED_IN, name);
        } finally { if (c != null) c.disconnect(); }
    }

    private void signIn(String typed, byte[] body) {
        HttpURLConnection c = null;
        try {
            String server = address(typed).toString();
            c = request(server, "/api/login", "", body);
            int code = c.getResponseCode();
            if (code / 100 == 2) {
                String cookie = c.getHeaderField("Set-Cookie");
                if (cookie == null) throw new IOException("it isn't a Baude server");
                kept.edit().putString("server", server).putString("cookie", cookie.split(";", 2)[0]).commit();
                who();
            } else {
                String why = text(c.getErrorStream());
                tell(SIGNED_OUT, code == 401 ? "That name and password don't match an account on this server" : why.isEmpty() ? "The server answered " + code : why);
            }
        } catch (Exception e) { tell(SIGNED_OUT, "Can't reach the server at the moment: " + e.getMessage()); } finally { if (c != null) c.disconnect(); }
    }

    private void signOut() {
        try { status(request(kept.getString("server", ""), "/api/logout", kept.getString("cookie", ""), NONE)); } catch (IOException ignored) { }
        kept.edit().remove("cookie").remove("name").commit();
    }
}
