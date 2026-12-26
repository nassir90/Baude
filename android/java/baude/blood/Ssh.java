package baude.blood;

import android.content.SharedPreferences;
import com.jcraft.jsch.ChannelExec;
import com.jcraft.jsch.HostKey;
import com.jcraft.jsch.HostKeyRepository;
import com.jcraft.jsch.JSch;
import com.jcraft.jsch.Session;
import com.jcraft.jsch.SocketFactory;
import com.jcraft.jsch.UserInfo;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Base64;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** A host reached with no server between, as Baude's own: ssh to it with this phone's key, the host's command run there, and its lines over that. The ssh is JSch's, with Android's crypto. */
final class Ssh {
    /** The host's command, that every host puts in place for itself (daemon's HOST_COMMAND). */
    private static final String COMMAND = "~/.local/bin/baude-headless connect";
    /** What Android's own crypto has: P-256's ECDH and ECDSA, RSA and AES. */
    private static final String KEX = "ecdh-sha2-nistp256,ecdh-sha2-nistp384,ecdh-sha2-nistp521,diffie-hellman-group16-sha512,diffie-hellman-group14-sha256",
        HOST_KEYS = "ecdsa-sha2-nistp256,ecdsa-sha2-nistp384,ecdsa-sha2-nistp521,rsa-sha2-512,rsa-sha2-256";
    private static final int WAIT = 15000;
    private static final Pattern DEST = Pattern.compile("([^@\\s]+)@(\\[[^\\]\\s]+\\]|[^:\\s]+)(?::(\\d{1,5}))?");

    /** Where a host is asked for: a key it showed that nobody has said yes to. */
    interface Asks { void unseen(String address, String kind, String fingerprint); }

    /** The keys shown and not trusted, by where: what `trust` puts by is what was shown, never what's said. */
    private static final Map<String, byte[]> shown = new ConcurrentHashMap<>();
    // A password may be offered once, on the connection immediately after trusting this destination.
    private static final java.util.Set<String> adding = ConcurrentHashMap.newKeySet();
    interface Password { String ask(String dest); }
    private final SharedPreferences trusted;
    private final WebSocket.Listener to;
    private final ExecutorService writer = Executors.newSingleThreadExecutor();
    private final Socket socket = new Socket();
    private volatile Session session;
    private volatile ChannelExec channel;
    private volatile OutputStream out;
    private volatile boolean closed;
    private volatile String said = "", unsigned;

    Ssh(SharedPreferences trusted, String dest, WebSocket.Listener to, Asks asks) {
        this(trusted, dest, to, asks, null);
    }

    Ssh(SharedPreferences trusted, String dest, WebSocket.Listener to, Asks asks, Password password) {
        this.trusted = trusted;
        this.to = to;
        new Thread(() -> run(dest, asks, password), "ssh").start();
    }

    /** Another channel on the ssh that `on` has, for a host of its mesh or a connection for one thing: it ends with that, and that goes on without it. */
    Ssh(Ssh on, WebSocket.Listener to) {
        this.trusted = null;
        this.to = to;
        new Thread(() -> {
            String why = "";
            try {
                Session s = on == null || on.out == null ? null : on.session;
                if (s == null || !s.isConnected()) throw new IOException("the host it goes through isn't there");
                if (!closed) why = talk(s);
            } catch (Exception e) { why = plain(e); } finally {
                end();
                to.closed(0, why);
            }
        }, "ssh channel").start();
    }

    void send(byte[] line) {
        try {
            writer.execute(() -> {
                OutputStream o = out;
                if (o == null) return;
                try { o.write(line); o.write('\n'); o.flush(); } catch (IOException e) { end(); }
            });
        } catch (RejectedExecutionException over) { }
    }

    void close() { closed = true; new Thread(this::end, "ssh end").start(); }

    private void end() {
        writer.shutdown();
        try { socket.close(); } catch (IOException ignored) { }
        Session s = session;
        if (s != null) { s.disconnect(); return; }
        ChannelExec c = channel;
        if (c != null) c.disconnect();
    }

    private void run(String dest, Asks asks, Password password) {
        String why = "";
        String address = dest;
        boolean[] key = new boolean[2];
        try {
            Matcher m = DEST.matcher(dest);
            if (!m.matches()) throw new IOException("Where ssh goes: user@host (or user@host:port)");
            String at = m.group(2).replaceAll("[\\[\\]]", "");
            address = at;
            int port = m.group(3) == null ? 22 : Integer.parseInt(m.group(3));
            String where = where(at, port);
            PhoneKey own = PhoneKey.load();
            if (own == null) throw new IOException("this phone has no key yet: This phone's Make Key makes one");
            JSch j = new JSch();
            j.addIdentity(own.identity(e -> unsigned = e), null);
            j.setHostKeyRepository(new Known() {
                @Override public int check(String host, byte[] blob) {
                    String was = trusted.getString(where, null);
                    if (line(blob).equals(was)) return OK;
                    if (was != null) { key[1] = true; return CHANGED; }
                    shown.put(where, blob.clone());
                    key[0] = true;
                    asks.unseen(at, kind(blob), fingerprint(blob));
                    return NOT_INCLUDED;
                }
            });
            Session s = j.getSession(m.group(1), at, port);
            s.setConfig("StrictHostKeyChecking", "yes");
            boolean offer = password != null && adding.remove(dest);
            boolean[] install = {false};
            s.setConfig("PreferredAuthentications", offer ? "publickey,password" : "publickey");
            if (offer) {
                s.setConfig("NumberOfPasswordPrompts", "1");
                s.setUserInfo(new UserInfo() {
                    private String answer;
                    public boolean promptPassword(String message) {
                        if (install[0] || closed) return false;
                        answer = password.ask(dest);
                        install[0] = answer != null && !answer.isEmpty() && !closed;
                        return install[0];
                    }
                    public String getPassword() { String once = answer; answer = null; return once; }
                    public boolean promptPassphrase(String message) { return false; }
                    public String getPassphrase() { return null; }
                    public boolean promptYesNo(String message) { return false; }
                    public void showMessage(String message) { }
                });
            }
            s.setConfig("kex", KEX);
            s.setConfig("server_host_key", HOST_KEYS);
            s.setConfig("PubkeyAcceptedAlgorithms", "ecdsa-sha2-nistp256");
            // (nothing's packed: with zlib@openssh.com, by either of JSch's two, a long line that packs well ended the connection)
            for (String way : new String[] {"compression.s2c", "compression.c2s"}) s.setConfig(way, "none");
            s.setServerAliveInterval(WAIT);
            s.setServerAliveCountMax(3);
            // (one of our own, so that one still being connected can be let go of)
            s.setSocketFactory(new SocketFactory() {
                @Override public Socket createSocket(String host, int port) throws IOException { socket.connect(new InetSocketAddress(host, port), WAIT); return socket; }
                @Override public InputStream getInputStream(Socket from) throws IOException { return from.getInputStream(); }
                @Override public OutputStream getOutputStream(Socket from) throws IOException { return from.getOutputStream(); }
            });
            session = s;
            if (closed) return;
            s.connect(WAIT);
            if (install[0]) {
                if (!closed) addKey(s, own.line());
                return; // the next connection proves the key works
            }
            why = talk(s);
        } catch (Exception e) {
            why = key[0] ? "the host's key isn't trusted yet" : key[1] ? changed(address) : plain(e);
        } finally {
            end();
            to.closed(0, why);
        }
    }

    /** The host's command run there, its lines heard till it ends: what it said last of why. */
    private String talk(Session s) throws Exception {
        ChannelExec c = (ChannelExec)s.openChannel("exec");
        channel = c;
        c.setCommand(COMMAND);
        InputStream in = c.getInputStream(), errors = c.getErrStream();
        OutputStream o = c.getOutputStream();
        c.connect(WAIT);
        // (let go of as it was being made)
        if (closed) { c.disconnect(); return ""; }
        new Thread(() -> {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(errors, StandardCharsets.UTF_8))) {
                for (String l; (l = r.readLine()) != null;) if (!l.trim().isEmpty()) said = l.trim().substring(0, Math.min(200, l.trim().length()));
            } catch (IOException over) { }
        }, "ssh errors").start();
        out = o;
        to.opened();
        lines(in, to);
        return said;
    }

    static void lines(InputStream in, WebSocket.Listener to) throws IOException {
        WebSocket.Progress progress = new WebSocket.Progress();
        byte[] some = new byte[65536];
        ByteArrayOutputStream line = new ByteArrayOutputStream();
        for (int n; (n = in.read(some)) >= 0;) {
            int from = 0;
            for (int i = 0; i < n; i++) if (some[i] == '\n') {
                line.write(some, from, i - from);
                from = i + 1;
                if (line.size() > 0) to.text(line.toByteArray());
                if (line.size() > some.length) line = new ByteArrayOutputStream();
                else line.reset();
            }
            line.write(some, from, n - from);
            if (n > from) progress.read(to);
        }
    }

    // words.host_status.another_key. Never offer to trust a replacement on a reconnect.
    static String changed(String address) {
        return address + " has another key than the one it was first linked with: unlink it to link it again";
    }

    /** Only this phone's public line goes to standard input. Leave existing keys and restrictions intact. */
    static final String ADD_KEY = "set -eu; umask 077; cd || exit 1; mkdir -p .ssh; cd .ssh; "
        + "IFS= read -r line; set -f; set -- $line; [ $# = 3 ]; "
        + "if [ -e authorized_keys ]; then "
        + "if grep -Fq -- \"$2\" authorized_keys; then exit 0; else [ $? = 1 ]; fi; fi; "
        + "printf '\\n%s\\n' \"$line\" >> authorized_keys";

    private void addKey(Session s, String line) throws Exception {
        ChannelExec c = (ChannelExec)s.openChannel("exec");
        channel = c;
        c.setCommand(ADD_KEY);
        try {
            OutputStream input = c.getOutputStream();
            c.connect(WAIT);
            try (OutputStream out = input) { out.write((line + "\n").getBytes(StandardCharsets.UTF_8)); }
            long end = System.nanoTime() + WAIT * 1000000L;
            while (!closed && !c.isClosed() && System.nanoTime() < end) Thread.sleep(50);
            if (c.getExitStatus() != 0) throw new IOException("couldn't add this phone's key to authorized_keys");
        } finally { c.disconnect(); }
    }

    private String plain(Exception e) {
        if (unsigned != null) return "this phone's key couldn't sign: " + unsigned;
        return problem(e);
    }

    // words.link and words.host_status. JSch wraps socket exceptions in Session.connect.
    static String problem(Exception error) {
        for (Throwable e = error; e != null; e = e.getCause()) {
            String m = String.valueOf(e.getMessage());
            if (m.equals("the host it goes through isn't there") || m.equals("couldn't add this phone's key to authorized_keys")) return m;
            if (m.startsWith("Where ssh goes:") || m.startsWith("this phone has no key yet:")) return m;
            String low = m.toLowerCase(Locale.ROOT);
            if (low.contains("auth fail") || low.contains("permission denied")) return "this phone's key isn't in the host's authorized_keys";
            if (e instanceof java.net.SocketTimeoutException || low.contains("timeout") || low.contains("timed out")) return "the host didn't answer";
            if (e instanceof java.net.UnknownHostException || low.contains("unknownhost") || low.contains("unable to resolve")) return "no such host";
            if (low.contains("connection refused") || low.contains("econnrefused")) return "the host refused the connection";
            if (e instanceof java.net.NoRouteToHostException || low.contains("no route") || low.contains("unreachable") || low.contains("enetunreach") || low.contains("ehostunreach")) return "none of your hosts reaches it now";
        }
        return "lost the connection to the host";
    }

    // The keys that are trusted, each by the address and port it was shown at.

    /** Said yes to: the one that was shown there, if it's still that one. */
    static boolean trust(SharedPreferences trusted, String dest, String fingerprint) {
        String where = where(dest);
        byte[] blob = where == null ? null : shown.get(where);
        if (blob == null || !fingerprint(blob).equals(fingerprint)) return false;
        trusted.edit().putString(where, line(blob)).commit();
        adding.add(dest);
        shown.remove(where);
        return true;
    }

    static void forget(SharedPreferences trusted, String dest) {
        String where = where(dest);
        adding.remove(dest);
        if (where != null) trusted.edit().remove(where).commit();
    }

    private static String where(String dest) {
        Matcher m = DEST.matcher(dest);
        return m.matches() ? where(m.group(2).replaceAll("[\\[\\]]", ""), m.group(3) == null ? 22 : Integer.parseInt(m.group(3))) : null;
    }

    private static String where(String address, int port) { return address.toLowerCase(Locale.ROOT) + ":" + port; }
    private static String line(byte[] blob) { return kind(blob) + " " + Base64.getEncoder().encodeToString(blob); }

    /** As ssh-keygen -l says it. */
    static String fingerprint(byte[] blob) {
        try { return "SHA256:" + Base64.getEncoder().withoutPadding().encodeToString(MessageDigest.getInstance("SHA-256").digest(blob)); } catch (java.security.NoSuchAlgorithmException never) { throw new IllegalStateException(never); }
    }

    /** Its first word: ssh-ed25519, ecdsa-sha2-nistp256. */
    static String kind(byte[] blob) {
        if (blob.length < 4) return "?";
        int n = java.nio.ByteBuffer.wrap(blob).getInt();
        return n > 0 && n <= blob.length - 4 ? new String(Arrays.copyOfRange(blob, 4, 4 + n), StandardCharsets.US_ASCII) : "?";
    }

    private abstract static class Known implements HostKeyRepository {
        @Override public void add(HostKey k, UserInfo u) { }
        @Override public void remove(String host, String type) { }
        @Override public void remove(String host, String type, byte[] key) { }
        @Override public String getKnownHostsRepositoryID() { return "baude"; }
        @Override public HostKey[] getHostKey() { return new HostKey[0]; }
        @Override public HostKey[] getHostKey(String host, String type) { return new HostKey[0]; }
    }
}
