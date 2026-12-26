package baude.blood;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.util.Base64;
import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** The app's own files, serialized across Activity lifetimes. */
final class Kept {
    static final ExecutorService ONE = Executors.newSingleThreadExecutor();
    private final File in;
    private static final String DRAFTS = "drafts.json", PARTS = "draft-files/";
    // Attachment.block's exact encoding. Embedded text has escaped quotes, so cannot
    // match. Preserve all other JSON verbatim (including full-width integer IDs).
    private static final Pattern SOURCE = Pattern.compile(
        "(\"source\":\\{\"type\":\"base64\",\"media_type\":\"[^\"\\\\]*\",)" +
        "(?:\"data\":\"([a-zA-Z0-9+/=]++)\"|\"stored\":\"([a-zA-Z0-9_-]{43})\")\\}");

    Kept(File in) { this.in = in; }

    private File at(String name) throws IOException {
        if (!name.matches("[A-Za-z0-9_-][A-Za-z0-9._ -]*(/[A-Za-z0-9_-][A-Za-z0-9._ -]*)*")) throw new IOException("not a name of a file it keeps");
        return new File(in, name);
    }

    private static void write(File to, byte[] bytes) throws IOException {
        File half = new File(to.getPath() + ".new");
        Files.createDirectories(to.getParentFile().toPath());
        try (java.io.FileOutputStream out = new java.io.FileOutputStream(half)) {
            out.write(bytes);
            out.getFD().sync();
        }
        Files.move(half.toPath(), to.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
    }

    private static String key(byte[] bytes) {
        try {
            return Base64.getUrlEncoder().withoutPadding().encodeToString(MessageDigest.getInstance("SHA-256").digest(bytes));
        } catch (java.security.NoSuchAlgorithmException impossible) { throw new AssertionError(impossible); }
    }

    /** Save parts first, publish the index atomically, only then retire obsolete parts.
     * A queued send still owns its files after the composer clears. */
    void keep(String name, String text) throws IOException {
        if (!DRAFTS.equals(name)) { write(at(name), text.getBytes(StandardCharsets.UTF_8)); return; }
        Set<String> used = new HashSet<>();
        String index = parts(text, used, true);
        write(at(name), index.getBytes(StandardCharsets.UTF_8));
        sweep(used);
    }

    private void sweep(Set<String> used) {
        File[] files = new File(in, PARTS).listFiles();
        if (files != null) for (File file : files) if (!used.contains(file.getName())) file.delete();
    }

    private String parts(String text, Set<String> used, boolean saving) throws IOException {
        Matcher m = SOURCE.matcher(text);
        StringBuilder out = null;
        int pos = 0;
        while (m.find()) {
            if (!saving && m.start(3) < 0) continue; // old inline draft
            if (out == null) out = new StringBuilder();
            out.append(text, pos, m.end(1));
            if (saving) {
                if (m.start(2) < 0) throw new IOException("unexpected draft reference");
                byte[] bytes = m.group(2).getBytes(StandardCharsets.US_ASCII);
                String id = key(bytes);
                File f = at(PARTS + id);
                if (used.add(id) && f.length() != bytes.length) write(f, bytes);
                out.append("\"stored\":\"").append(id);
            } else {
                String id = m.group(3);
                used.add(id);
                byte[] bytes = Files.readAllBytes(at(PARTS + id).toPath());
                if (!id.equals(key(bytes))) throw new IOException("damaged draft attachment");
                out.append("\"data\":\"").append(new String(bytes, StandardCharsets.US_ASCII));
            }
            out.append("\"}");
            pos = m.end();
        }
        return out == null ? text : out.append(text, pos, text.length()).toString();
    }

    String kept(String name) throws IOException {
        String text;
        try { text = new String(Files.readAllBytes(at(name).toPath()), StandardCharsets.UTF_8); }
        catch (NoSuchFileException none) { if (DRAFTS.equals(name)) sweep(new HashSet<>()); return ""; }
        if (!DRAFTS.equals(name)) return text;
        Set<String> used = new HashSet<>();
        String restored = parts(text, used, false);
        sweep(used); // interrupted between writing the parts and replacing the index
        return restored;
    }
}
