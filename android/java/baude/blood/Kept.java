package baude.blood;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.StandardCopyOption;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** The app's own files (`Do.Keep`): settings, drafts, the ends of chats. One at a time and in order, an app started again in the same process waiting for the last one's writes. */
final class Kept {
    static final ExecutorService ONE = Executors.newSingleThreadExecutor();
    private final File in;

    Kept(File in) { this.in = in; }

    /** Only ever inside the folder. */
    private File at(String name) throws IOException {
        if (!name.matches("[A-Za-z0-9_-][A-Za-z0-9._ -]*(/[A-Za-z0-9_-][A-Za-z0-9._ -]*)*")) throw new IOException("not a name of a file it keeps");
        return new File(in, name);
    }

    /** The old one stays till the new one is whole. */
    void keep(String name, String text) throws IOException {
        File to = at(name), half = new File(to.getPath() + ".new");
        Files.createDirectories(to.getParentFile().toPath());
        try (java.io.FileOutputStream out = new java.io.FileOutputStream(half)) {
            out.write(text.getBytes(StandardCharsets.UTF_8));
            out.getFD().sync();
        }
        Files.move(half.toPath(), to.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
    }

    /** "" where there's none. */
    String kept(String name) throws IOException {
        try { return new String(Files.readAllBytes(at(name).toPath()), StandardCharsets.UTF_8); }
        catch (NoSuchFileException none) { return ""; }
    }
}
