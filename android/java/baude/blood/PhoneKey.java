package baude.blood;

import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.math.BigInteger;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.interfaces.ECPublicKey;
import java.security.spec.ECGenParameterSpec;
import java.util.Base64;

/** This phone's ssh key: P-256, made in Android's keystore, which signs with it and never gives it out (in the phone's secure hardware, where it has some). Only its
 * public half is ever read. */
final class PhoneKey {
    private static final String ALIAS = "baude-ssh", KIND = "ecdsa-sha2-nistp256", CURVE = "nistp256";
    private final ECPublicKey half;

    private PhoneKey(ECPublicKey half) { this.half = half; }

    interface Fails { void why(String e); }

    /** What JSch signs with: the keystore, asked each time. `failed`: why it couldn't, which JSch isn't told. */
    com.jcraft.jsch.Identity identity(Fails failed) {
        return new com.jcraft.jsch.Identity() {
            @Override public boolean setPassphrase(byte[] none) { return true; }
            @Override public byte[] getPublicKeyBlob() { return blob(); }
            @Override public byte[] getSignature(byte[] data) {
                try {
                    KeyStore store = KeyStore.getInstance("AndroidKeyStore");
                    store.load(null);
                    java.security.Signature s = java.security.Signature.getInstance("SHA256withECDSA");
                    s.initSign((java.security.PrivateKey)store.getKey(ALIAS, null));
                    s.update(data);
                    return ssh(s.sign());
                } catch (Exception e) { failed.why(e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage()); return null; }
            }
            @Override public String getAlgName() { return KIND; }
            @Override public String getName() { return "baude"; }
            @Override public boolean isEncrypted() { return false; }
            @Override public void clear() { }
        };
    }

    /** A signature as Java gives it (DER: two whole numbers in a sequence) laid out as ssh has it: the kind, then the two together, each with its length before it. */
    private static byte[] ssh(byte[] der) throws IOException {
        java.nio.ByteBuffer from = java.nio.ByteBuffer.wrap(der);
        if (from.get() != 0x30) throw new IOException("a signature of another form");
        length(from);
        ByteArrayOutputStream both = new ByteArrayOutputStream(), all = new ByteArrayOutputStream();
        DataOutputStream pair = new DataOutputStream(both), out = new DataOutputStream(all);
        for (int i = 0; i < 2; i++) {
            if (from.get() != 0x02) throw new IOException("a signature of another form");
            byte[] n = new byte[length(from)];
            from.get(n);
            pair.writeInt(n.length);
            pair.write(n);
        }
        out.writeInt(KIND.length());
        out.write(KIND.getBytes(StandardCharsets.US_ASCII));
        out.writeInt(both.size());
        both.writeTo(out);
        return all.toByteArray();
    }

    private static int length(java.nio.ByteBuffer from) {
        int n = from.get() & 0xff;
        if (n < 0x80) return n;
        int size = 0;
        for (int i = n & 0x7f; i > 0; i--) size = size << 8 | from.get() & 0xff;
        return size;
    }

    /** The key, or null if none's been made. */
    static PhoneKey load() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (!store.containsAlias(ALIAS)) return null;
        java.security.cert.Certificate c = store.getCertificate(ALIAS);
        if (c == null || !(c.getPublicKey() instanceof ECPublicKey)) throw new GeneralSecurityException("its entry isn't a private key");
        return new PhoneKey((ECPublicKey)c.getPublicKey());
    }

    /** A new one, in place of any there was: in the phone's StrongBox, or where it has none its trusted environment. */
    static PhoneKey make() throws GeneralSecurityException {
        try { return make(true); } catch (GeneralSecurityException | RuntimeException noStrongBox) { return make(false); }
    }

    private static PhoneKey make(boolean strong) throws GeneralSecurityException {
        KeyPairGenerator g = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
        g.initialize(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN).setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256).setIsStrongBoxBacked(strong).build());
        return new PhoneKey((ECPublicKey)g.generateKeyPair().getPublic());
    }

    /** As authorized_keys has it, ending in the phone it's on. */
    String line() {
        String on = (Build.MODEL == null ? "android" : Build.MODEL).replaceAll("[^A-Za-z0-9._-]", "-");
        return KIND + " " + Base64.getEncoder().encodeToString(blob()) + " baude@" + on;
    }

    /** ssh's own form of a public key: the kind, the curve, then the point, each with its length before it. */
    private byte[] blob() {
        ByteArrayOutputStream all = new ByteArrayOutputStream();
        try (DataOutputStream out = new DataOutputStream(all)) {
            for (String word : new String[] { KIND, CURVE }) { out.writeInt(word.length()); out.write(word.getBytes(StandardCharsets.US_ASCII)); }
            out.writeInt(65);
            out.write(4);
            out.write(fixed(half.getW().getAffineX()));
            out.write(fixed(half.getW().getAffineY()));
        } catch (IOException never) { throw new IllegalStateException(never); }
        return all.toByteArray();
    }

    /** A coordinate in 32 bytes. */
    private static byte[] fixed(BigInteger n) {
        byte[] from = n.toByteArray(), to = new byte[32];
        int skip = Math.max(0, from.length - 32), size = from.length - skip;
        System.arraycopy(from, skip, to, 32 - size, size);
        return to;
    }
}
