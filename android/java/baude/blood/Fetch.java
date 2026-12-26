package baude.blood;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.URL;
import java.nio.file.Files;
import java.util.Locale;

/**
 * A picture a reply names on the web, fetched: from the web only. An address of the phone's or its network's isn't asked, whether it's written so, a name
 * leads there, or a redirect does (as desktop/native/fetch.m).
 */
final class Fetch {
    private static final int MOST = 32 * 1024 * 1024, TURNS = 5, WAIT_MS = 15_000;

    private Fetch() { }

    /** `test`: a folder only a test makes. Its files are the web then, by the end of their address, and nothing's asked. */
    static byte[] picture(String address, File test) throws IOException {
        URL at = new URL(address);
        if (test.isDirectory()) {
            File f = new File(test, new File(at.getPath()).getName());
            if (!f.isFile()) throw new IOException("nothing's fetched in a test");
            return Files.readAllBytes(f.toPath());
        }
        for (int turn = 0; turn <= TURNS; turn++) {
            if (!onTheWeb(at)) throw new IOException(turn == 0 ? "not an address on the web" : "it leads off the web");
            HttpURLConnection c = (HttpURLConnection)at.openConnection();
            c.setInstanceFollowRedirects(false);
            c.setConnectTimeout(WAIT_MS);
            c.setReadTimeout(WAIT_MS);
            try {
                int code = c.getResponseCode();
                String to = c.getHeaderField("Location");
                if (code >= 300 && code < 400 && to != null) { at = new URL(at, to); continue; }
                if (code < 200 || code > 299) throw new IOException(at + ": " + code);
                if (c.getContentLengthLong() > MOST) throw new IOException("it's too large");
                try (InputStream in = c.getInputStream()) { return all(in); }
            } finally { c.disconnect(); }
        }
        throw new IOException("it leads on and on");
    }

    private static byte[] all(InputStream in) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] some = new byte[65536];
        for (int n; (n = in.read(some)) >= 0; ) {
            if (out.size() + n > MOST) throw new IOException("it's too large");
            out.write(some, 0, n);
        }
        return out.toByteArray();
    }

    private static boolean onTheWeb(URL u) throws IOException {
        String kind = u.getProtocol().toLowerCase(Locale.ROOT), host = u.getHost().toLowerCase(Locale.ROOT);
        if (!(kind.equals("http") || kind.equals("https")) || host.isEmpty() || u.getUserInfo() != null) return false;
        while (host.endsWith(".")) host = host.substring(0, host.length() - 1);
        for (String end : new String[] { ".localhost", ".local", ".lan", ".internal", ".home.arpa" }) if (host.endsWith(end)) return false;
        // (a bare name is the local network's)
        if (!host.contains(".") && !host.contains(":")) return false;
        for (InetAddress a : InetAddress.getAllByName(host)) if (!onTheWeb(a)) return false;
        return true;
    }

    private static boolean onTheWeb(InetAddress a) {
        if (a.isLoopbackAddress() || a.isAnyLocalAddress() || a.isLinkLocalAddress() || a.isSiteLocalAddress() || a.isMulticastAddress()) return false;
        byte[] b = a.getAddress();
        if (a instanceof Inet6Address) return (b[0] & 0xfe) != 0xfc;
        int first = b[0] & 255, second = b[1] & 255;
        return first != 0 && first != 255 && !(first == 100 && second >= 64 && second < 128);
    }
}
