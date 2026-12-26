package baude.blood;

import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.util.Base64;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/** A client's end of a WebSocket (RFC 6455): text in and out, whole messages. */
final class WebSocket {
    interface Listener {
        void opened();
        void text(byte[] message);
        /** More bytes arrived, but the message isn't complete yet. */
        default void progress() {}
        /** Once. The code is the server's, 4000 when it refused, or 1006. */
        void closed(int code, String why);
    }

    /** One per reader. Keep the host alive during a long message without waking the UI for every packet. */
    static final class Progress {
        private long last = System.nanoTime() - 1_000_000_000L;
        void read(Listener to) {
            long now = System.nanoTime();
            if (now - last < 1_000_000_000L) return;
            last = now;
            to.progress();
        }
    }

    private static final int MOST = 64 << 20;
    private final ExecutorService writer = Executors.newSingleThreadExecutor();
    private final SecureRandom random = new SecureRandom();
    private final Listener listener;
    private volatile Socket socket;
    private volatile boolean over;
    /** What it ended with, where that's no word of the server's. */
    volatile Exception error;

    WebSocket(URI server, String path, String cookie, Listener listener) {
        this.listener = listener;
        new Thread(() -> run(server, path, cookie), "WebSocket").start();
    }

    void send(byte[] text) { write(1, text); }

    void close() {
        over = true;
        writer.shutdownNow();
        Socket s = socket;
        if (s != null) new Thread(() -> { try { s.close(); } catch (IOException ignored) { } }).start();
    }

    private void write(int kind, byte[] data) {
        try {
            writer.execute(() -> {
                try {
                    byte[] mask = new byte[4];
                    random.nextBytes(mask);
                    int n = data.length;
                    ByteArrayOutputStream frame = new ByteArrayOutputStream(n + 14);
                    frame.write(0x80 | kind);
                    if (n < 126) frame.write(0x80 | n);
                    else if (n < 65536) { frame.write(0x80 | 126); frame.write(n >> 8); frame.write(n); }
                    else { frame.write(0x80 | 127); for (int i = 56; i >= 0; i -= 8) frame.write((int)((long)n >> i)); }
                    frame.write(mask, 0, 4);
                    for (int i = 0; i < n; i++) frame.write(data[i] ^ mask[i & 3]);
                    OutputStream out = socket.getOutputStream();
                    frame.writeTo(out);
                    out.flush();
                } catch (IOException e) {
                    try { socket.close(); } catch (IOException ignored) { }
                }
            });
        } catch (java.util.concurrent.RejectedExecutionException closed) { }
    }

    private void run(URI server, String path, String cookie) {
        int code = 1006;
        String why = "";
        try {
            boolean tls = "https".equals(server.getScheme());
            int port = server.getPort() > 0 ? server.getPort() : tls ? 443 : 80;
            Socket plain = new Socket();
            socket = plain;
            if (over) { plain.close(); return; }
            plain.connect(new InetSocketAddress(server.getHost(), port), 10000);
            plain.setTcpNoDelay(true);
            // (one that hangs half open, as after a sleep, is given up)
            plain.setSoTimeout(10000);
            if (tls) {
                SSLSocket s = (SSLSocket)((SSLSocketFactory)SSLSocketFactory.getDefault()).createSocket(plain, server.getHost(), port, true);
                SSLParameters p = s.getSSLParameters();
                p.setEndpointIdentificationAlgorithm("HTTPS");
                s.setSSLParameters(p);
                socket = s;
                s.startHandshake();
            }
            if (over) { socket.close(); return; }
            byte[] nonce = new byte[16];
            random.nextBytes(nonce);
            String key = Base64.getEncoder().encodeToString(nonce);
            socket.setSoTimeout(15000);
            socket.getOutputStream().write(("GET " + path + " HTTP/1.1\r\nHost: " + server.getRawAuthority() + "\r\nOrigin: " + server.getScheme() + "://" + server.getRawAuthority()
                    + "\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: " + key + "\r\nCookie: " + cookie + "\r\n\r\n").getBytes(StandardCharsets.US_ASCII));
            DataInputStream in = new DataInputStream(new BufferedInputStream(socket.getInputStream(), 65536));
            String head = head(in);
            String status = head.substring(0, head.indexOf("\r\n"));
            if (!status.startsWith("HTTP/1.1 101")) {
                if (status.startsWith("HTTP/1.1 401")) code = 4000;
                throw new IOException("the server answered " + status.replaceFirst("HTTP/1.1 ", ""));
            }
            String accept = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-1")
                    .digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").getBytes(StandardCharsets.US_ASCII)));
            boolean agreed = false;
            for (String line : head.split("\r\n")) agreed |= line.toLowerCase(java.util.Locale.ROOT).startsWith("sec-websocket-accept:") && line.endsWith(accept);
            if (!agreed) throw new IOException("the server didn't open a WebSocket");
            // Host connections have Blood's pings. The listing can be quiet indefinitely.
            socket.setSoTimeout(path.equals("/api/hosts") ? 30000 : 0);
            if (over) { socket.close(); return; }
            listener.opened();
            Progress progress = new Progress();
            ByteArrayOutputStream message = new ByteArrayOutputStream();
            while (true) {
                int first;
                try { first = in.readUnsignedByte(); }
                catch (java.net.SocketTimeoutException idle) {
                    // Only probe between frames. A timeout inside one must not restart parsing.
                    write(9, new byte[0]);
                    first = in.readUnsignedByte();
                }
                int second = in.readUnsignedByte();
                long size = second & 127;
                if (size == 126) size = in.readUnsignedShort();
                else if (size == 127) size = in.readLong();
                if ((second & 128) != 0 || (first & 0x70) != 0 || size < 0 || size + message.size() > MOST) throw new IOException("the server sent something unreadable");
                byte[] data = new byte[(int)size];
                for (int at = 0; at < data.length;) {
                    int n = in.read(data, at, data.length - at);
                    if (n < 0) throw new java.io.EOFException();
                    at += n;
                    if (n > 0 && (at < data.length || (first & 128) == 0)) progress.read(listener);
                }
                int kind = first & 15;
                if (kind == 8) {
                    if (size >= 2) { code = (data[0] & 255) << 8 | data[1] & 255; why = new String(data, 2, data.length - 2, StandardCharsets.UTF_8); }
                    write(8, size >= 2 ? new byte[] { data[0], data[1] } : new byte[0]);
                    break;
                } else if (kind == 9) write(10, data);
                else if (kind <= 2) {
                    message.write(data, 0, data.length);
                    if ((first & 128) != 0) {
                        if (over) break;
                        listener.text(message.toByteArray());
                        if (message.size() > 65536) message = new ByteArrayOutputStream();
                        else message.reset();
                    }
                }
            }
        } catch (java.io.EOFException e) {
            why = "";
        } catch (Exception e) {
            error = e;
            why = e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage();
        }
        if (over) return;
        over = true;
        writer.shutdown();
        try { writer.awaitTermination(1, java.util.concurrent.TimeUnit.SECONDS); } catch (InterruptedException ignored) { }
        try { if (socket != null) socket.close(); } catch (IOException ignored) { }
        listener.closed(code, why);
    }

    private static String head(DataInputStream in) throws IOException {
        StringBuilder head = new StringBuilder();
        while (head.length() < 16384) {
            head.append((char)in.readUnsignedByte());
            if (head.length() > 4 && head.substring(head.length() - 4).equals("\r\n\r\n")) return head.toString();
        }
        throw new IOException("the server's answer is too long");
    }
}
