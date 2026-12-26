package baude.blood;

import com.jcraft.jsch.Compression;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Base64;
import java.util.zip.Deflater;

/** Run with android/libs/jsch-0.2.16.jar and SshCompression on the class path. */
public class SshPackets {
    // zlib level 6, Z_PARTIAL_FLUSH after each of a window adjustment and two
    // 16 KiB channel writes. The last nine x's need no further compressed input.
    private static final String[] PACKETS = {
        "eJyKZQABxk1RAAE=",
        "2I1jGgAAEAZgk4YSdCCfBBM87dW+pDIAAAAAAAAAAAAAAAAAAADAuxU=",
        "gJ07FgAAAAAY5G89jR0FkggAAAAAAAAAAAAAAAAAAAAARhI="
    };

    private static void partialFlush(Compression reader) {
        reader.init(Compression.INFLATER, 0, null);
        byte[] packet = new byte[20480];
        byte[] payload = new byte[16384];
        Arrays.fill(payload, (byte)'x');
        for (int i = 0; i < PACKETS.length; i++) {
            byte[] data = Base64.getDecoder().decode(PACKETS[i]);
            ByteBuffer expected = ByteBuffer.allocate(i == 0 ? 9 : 9 + payload.length);
            if (i == 0) expected.put((byte)93).putInt(0).putInt(0x1b25a);
            else expected.put((byte)94).putInt(0).putInt(payload.length).put(payload);
            int[] length = {data.length};
            packet[0] = 42;
            System.arraycopy(data, 0, packet, 5, length[0]);
            packet = reader.uncompress(packet, 5, length);
            if (length[0] != expected.capacity() || packet[0] != 42 ||
                !Arrays.equals(expected.array(), Arrays.copyOfRange(packet, 5, 5 + length[0])))
                throw new AssertionError("packet " + i + " gave " + length[0] + " bytes");
        }
        reader.end();
    }

    private static void grows(Compression reader) {
        Deflater writer = new Deflater();
        reader.init(Compression.INFLATER, 0, null);
        byte[] packet = new byte[4096];
        for (int size : new int[] {32768 + 64, 65536, 256 * 1024, 17, 256 * 1024 + 1}) {
            byte[] data = new byte[size];
            Arrays.fill(data, (byte) size);
            writer.setInput(data);
            int[] n = {writer.deflate(packet, 5, packet.length - 5, Deflater.SYNC_FLUSH)};
            try {
                packet = reader.uncompress(packet, 5, n);
                if (size > 256 * 1024) throw new AssertionError("oversized packet accepted");
                if (n[0] != size || !Arrays.equals(data, Arrays.copyOfRange(packet, 5, 5 + size)))
                    throw new AssertionError("short packet " + n[0]);
            } catch (IllegalStateException bad) {
                if (size <= 256 * 1024) throw bad;
            }
        }
        writer.end();
        reader.end();
    }

    public static void main(String[] args) {
        partialFlush(new SshCompression());
        grows(new SshCompression());
    }
}
