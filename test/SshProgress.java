package baude.blood;

import java.io.ByteArrayInputStream;
import java.util.ArrayList;
import java.util.List;
import static java.nio.charset.StandardCharsets.US_ASCII;

/** Split a line over several reads. Progress must come before the line, without changing its text. */
public class SshProgress {
    public static void main(String[] args) throws Exception {
        List<String> events = new ArrayList<>();
        Ssh.lines(new ByteArrayInputStream("a\nbcdef\ng\n".getBytes(US_ASCII)) {
            @Override public int read(byte[] b, int off, int len) { return super.read(b, off, Math.min(len, 3)); }
        }, new WebSocket.Listener() {
            public void opened() {}
            public void progress() { events.add("reading"); }
            public void text(byte[] line) { events.add(new String(line, US_ASCII)); }
            public void closed(int code, String why) {}
        });
        if (!events.equals(List.of("a", "reading", "bcdef", "g"))) throw new AssertionError(events);
    }
}
