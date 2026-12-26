package baude.blood;

import java.io.*;
import java.net.*;
import java.security.MessageDigest;
import java.util.Base64;
import java.util.concurrent.*;
import static java.nio.charset.StandardCharsets.US_ASCII;

/** javac -d android/out/classes android/java/baude/blood/WebSocket.java test/ListingSocket.java
 *  java -cp android/out/classes baude.blood.ListingSocket  (90 seconds) */
public class ListingSocket {
    public static void main(String[] args) throws Exception {
        try (ServerSocket server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress())) {
            CountDownLatch closed = new CountDownLatch(1);
            BlockingQueue<String> heard = new LinkedBlockingQueue<>();
            WebSocket client = new WebSocket(new URI("http", null, server.getInetAddress().getHostAddress(),
                    server.getLocalPort(), "/", null, null), "/api/hosts", "", new WebSocket.Listener() {
                public void opened() {}
                public void progress() { heard.add("reading"); }
                public void text(byte[] line) { heard.add(new String(line, US_ASCII)); }
                public void closed(int code, String why) { closed.countDown(); }
            });
            server.setSoTimeout(5000);
            try (Socket peer = server.accept()) {
                peer.setSoTimeout(40000);
                InputStream in = peer.getInputStream();
                BufferedReader headers = new BufferedReader(new InputStreamReader(in, US_ASCII));
                String key = "";
                for (String line; !(line = headers.readLine()).isEmpty();)
                    if (line.startsWith("Sec-WebSocket-Key: ")) key = line.substring(19);
                String accept = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-1")
                        .digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").getBytes(US_ASCII)));
                OutputStream out = peer.getOutputStream();
                out.write(("HTTP/1.1 101 Switching Protocols\r\nSec-WebSocket-Accept: " + accept + "\r\n\r\n").getBytes(US_ASCII));
                out.write(new byte[]{1, 3, 'a'});
                if (!"reading".equals(heard.poll(5, TimeUnit.SECONDS))) throw new AssertionError("no partial read");
                out.write(new byte[]{'b', 'c', (byte)128, 1, 'd'});
                if (!"abcd".equals(heard.poll(5, TimeUnit.SECONDS))) throw new AssertionError("split message");
                ping(in);
                out.write(new byte[]{(byte)138, 0, (byte)129, 1, 'x'});
                if (!"x".equals(heard.poll(5, TimeUnit.SECONDS))) throw new AssertionError("lost listing");
                ping(in);
                if (!closed.await(40, TimeUnit.SECONDS)) throw new AssertionError("silent peer still connected");
            } finally { client.close(); }
        }
    }

    private static void ping(InputStream in) throws IOException {
        if (in.read() != 137 || in.read() != 128 || in.readNBytes(4).length != 4) throw new AssertionError("expected masked ping");
    }
}
