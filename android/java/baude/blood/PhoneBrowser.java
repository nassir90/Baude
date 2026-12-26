package baude.blood;

import android.app.Activity;
import android.content.Intent;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Process;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONException;
import org.json.JSONObject;

/** The app's end of a Bot's browser on this phone. The browser is a process of its own (BrowserActivity), its WebView's data that Bot's: they talk over a socket only this app can reach,
 *  a line of JSON each way. Whose host is told, and what it's asked, is the app's (client/phone_browser.blood). */
final class PhoneBrowser {
    private final Activity in;
    private final Wire wire;
    private final String name = "baude.blood.browser." + Tabs.nonce();
    private LocalServerSocket server;
    private Link link;
    /** Whose it is, and one asked for while another's is closing. */
    private String bot = "";
    private JSONObject next;

    PhoneBrowser(Activity in, Wire wire) { this.in = in; this.wire = wire; }

    private final class Link {
        final LocalSocket s;
        final ExecutorService out = Executors.newSingleThreadExecutor();
        String of = "";
        Link(LocalSocket s) { this.s = s; }

        void send(JSONObject o) {
            byte[] line = (o + "\n").getBytes(StandardCharsets.UTF_8);
            try { out.execute(() -> { try { OutputStream to = s.getOutputStream(); to.write(line); to.flush(); } catch (IOException gone) { } }); } catch (java.util.concurrent.RejectedExecutionException shut) { }
        }

        void read() {
            try (BufferedReader r = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8))) {
                for (String line; (line = r.readLine()) != null;) {
                    JSONObject o;
                    try { o = new JSONObject(line); } catch (JSONException e) { continue; }
                    in.runOnUiThread(() -> heard(this, o));
                }
            } catch (IOException gone) { }
            out.shutdown();
            in.runOnUiThread(() -> gone(this));
        }
    }

    /** On the main thread, as all of it is. */
    JSONObject take(JSONObject o) throws JSONException, IOException {
        if (!o.getString("do").equals("open")) {
            if (link != null) link.send(o);
            else if (o.getString("do").equals("call")) throw new IOException("the phone's browser is closed");
            return new JSONObject();
        }
        if (server == null) listen();
        String of = o.getString("bot");
        // (another Bot's: that process ends first, since a process has one WebView's data)
        if (link != null && !link.of.equals(of)) { next = o; link.send(Tabs.said("do", "close")); return new JSONObject(); }
        bot = of;
        in.startActivity(new Intent(in, BrowserActivity.class).putExtra("asked", o.toString()).putExtra("socket", name));
        return new JSONObject();
    }

    void close() { try { if (server != null) server.close(); } catch (IOException e) { } }

    private void listen() throws IOException {
        LocalServerSocket at = server = new LocalServerSocket(name);
        Thread t = new Thread(() -> {
            for (;;) {
                LocalSocket s;
                try { s = at.accept(); } catch (IOException shut) { return; }
                try { if (s.getPeerCredentials().getUid() != Process.myUid()) { s.close(); continue; } } catch (IOException e) { continue; }
                Thread r = new Thread(new Link(s)::read, "browser link");
                r.setDaemon(true);
                r.start();
            }
        }, "browser links");
        t.setDaemon(true);
        t.start();
    }

    private void heard(Link l, JSONObject o) {
        if (o.optString("is").equals("hello")) { l.of = o.optString("bot"); link = l; bot = l.of; }
        if (link == l) wire.says("phone_browser", o);
    }

    private void gone(Link l) {
        if (link == l) { link = null; wire.says("phone_browser", Tabs.said("is", "gone", "bot", l.of)); }
        JSONObject o = next;
        next = null;
        if (o != null) try { take(o); } catch (JSONException | IOException e) { }
    }
}
