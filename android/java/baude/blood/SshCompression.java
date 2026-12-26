package baude.blood;

import com.jcraft.jsch.Session;
import java.util.Arrays;
import java.util.zip.DataFormatException;
import java.util.zip.Inflater;

/** One instance per direction, created by JSch on the SSH thread. */
public final class SshCompression extends com.jcraft.jsch.juz.Compression {
    private static final String ZLIB = "zlib@openssh.com";
    private static final int MAX_PACKET = 256 * 1024; // JSch Session.PACKET_MAX_SIZE
    private Inflater reader;
    private byte[] plain;

    static void offer(Session session) {
        session.setConfig(ZLIB, SshCompression.class.getName());
        session.setConfig("compression.s2c", ZLIB + ",none");
        session.setConfig("compression.c2s", ZLIB + ",none");
    }

    @Override public void init(int type, int level) {
        if (type == DEFLATER) {
            super.init(type, level);
        } else {
            reader = new Inflater();
            plain = new byte[32768 + 64]; // a channel packet with its header
        }
    }

    @Override public void end() {
        if (reader != null) reader.end();
        super.end();
    }

    /** OpenSSH uses partial flush. An entire run can already be in zlib with no
     * input left. Drain it before accepting the next packet on this stream. */
    @Override public byte[] uncompress(byte[] packet, int start, int[] length) {
        reader.setInput(packet, start, length[0]);
        int used = 0;
        try {
            for (;;) {
                int n = reader.inflate(plain, used, plain.length - used);
                used += n;
                if (used > MAX_PACKET || reader.finished() || reader.needsDictionary())
                    throw new IllegalStateException("Invalid compressed SSH packet");
                if (used < plain.length && reader.needsInput()) break;
                if (n == 0) throw new IllegalStateException("Stalled SSH inflater");
                if (used == plain.length)
                    plain = Arrays.copyOf(plain, Math.min(used * 2, MAX_PACKET + 1));
            }
        } catch (DataFormatException e) {
            throw new IllegalStateException("Invalid compressed SSH packet", e);
        }
        if (packet.length < start + used) packet = Arrays.copyOf(packet, start + used);
        System.arraycopy(plain, 0, packet, start, used);
        length[0] = used;
        return packet;
    }
}
