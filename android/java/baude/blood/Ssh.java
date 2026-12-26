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
    private final SharedPreferences trusted;
    private final WebSocket.Listener to;
    private final ExecutorService writer = Executors.newSingleThreadExecutor();
    private final Socket socket = new Socket();
    private volatile Session session;
    private volatile OutputStream out;
    private volatile boolean closed;
    private volatile String said = "", unsigned;

    Ssh(SharedPreferences trusted, String dest, WebSocket.Listener to, Asks asks) {
        this.trusted = trusted;
        this.to = to;
        new Thread(() -> run(dest, asks), "ssh").start();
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
        if (s != null) s.disconnect();
    }

    private void run(String dest, Asks asks) {
        String why = "";
        boolean[] key = new boolean[2];
        try {
            Matcher m = DEST.matcher(dest);
            if (!m.matches()) throw new IOException("Where ssh goes: user@host (or user@host:port)");
            String at = m.group(2).replaceAll("[\\[\\]]", "");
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
            s.setConfig("PreferredAuthentications", "publickey");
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
            ChannelExec c = (ChannelExec)s.openChannel("exec");
            c.setCommand(COMMAND);
            InputStream in = c.getInputStream(), errors = c.getErrStream();
            OutputStream o = c.getOutputStream();
            c.connect(WAIT);
            new Thread(() -> {
                try (BufferedReader r = new BufferedReader(new InputStreamReader(errors, StandardCharsets.UTF_8))) {
                    for (String l; (l = r.readLine()) != null;) if (!l.trim().isEmpty()) said = l.trim().substring(0, Math.min(200, l.trim().length()));
                } catch (IOException over) { }
            }, "ssh errors").start();
            out = o;
            to.opened();
            lines(in);
            why = said;
        } catch (Exception e) {
            why = key[0] ? "the host's key isn't trusted yet" : key[1] ? "Host key verification failed." : plain(e);
        } finally {
            end();
            to.closed(0, why);
        }
    }

    private void lines(InputStream in) throws IOException {
        byte[] some = new byte[65536];
        ByteArrayOutputStream line = new ByteArrayOutputStream();
        for (int n; (n = in.read(some)) >= 0;) {
            int from = 0;
            for (int i = 0; i < n; i++) if (some[i] == '\n') {
                line.write(some, from, i - from);
                from = i + 1;
                if (line.size() > 0) to.text(line.toByteArray());
                line.reset();
            }
            line.write(some, from, n - from);
        }
    }

    private String plain(Exception e) {
        String m = e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage(), low = m.toLowerCase(Locale.ROOT);
        if (unsigned != null) return "this phone's key couldn't sign: " + unsigned;
        if (low.contains("auth fail")) return "this phone's key isn't in the host's authorized_keys";
        if (low.contains("timeout") || low.contains("timed out")) return "the host didn't answer";
        if (low.contains("unknownhost") || low.contains("unable to resolve") || e.getCause() instanceof java.net.UnknownHostException) return "no such host";
        if (low.contains("connection refused")) return "the host refused the connection";
        return m;
    }

    // The keys that are trusted, each by the address and port it was shown at.

    /** Said yes to: the one that was shown there, if it's still that one. */
    static boolean trust(SharedPreferences trusted, String dest, String fingerprint) {
        String where = where(dest);
        byte[] blob = where == null ? null : shown.get(where);
        if (blob == null || !fingerprint(blob).equals(fingerprint)) return false;
        trusted.edit().putString(where, line(blob)).commit();
        shown.remove(where);
        return true;
    }

    static void forget(SharedPreferences trusted, String dest) {
        String where = where(dest);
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
