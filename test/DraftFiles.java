package baude.blood;

import java.nio.file.Files;
import java.nio.file.Path;
import java.io.IOException;

/** Run with Kept.java under a desktop JDK, with assertions enabled. */
public class DraftFiles {
    public static void main(String[] args) throws Exception {
        Path dir = Files.createTempDirectory("draft-test");
        String name = "drafts.json";
        Path index = dir.resolve(name), files = dir.resolve("draft-files");
        String data = "Q+//".repeat(262144);
        String image = "{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"image/png\",\"data\":\"" + data + "\"},\"title\":\"test.png\"}";
        String old = "{\"drafts\":[{\"files\":[" + image + "," + image + "]}]}";
        Files.writeString(index, old);
        Kept k = new Kept(dir.toFile());
        assert k.kept(name).equals(old);
        k.keep(name, old);
        assert Files.size(index) < 500 && files.toFile().list().length == 1;
        Path part = files.toFile().listFiles()[0].toPath();
        var time = Files.getLastModifiedTime(part);
        String queue = "{\"drafts\":[],\"unsent\":[{\"content\":[" + image + "]}]}";
        k.keep(name, queue);
        assert time.equals(Files.getLastModifiedTime(part));
        assert new Kept(dir.toFile()).kept(name).equals(queue);
        // A failed index replacement must leave the previous queue readable.
        Path block = Files.createDirectory(dir.resolve(name + ".new"));
        try { k.keep(name, "{}"); throw new AssertionError(); } catch (IOException expected) {}
        assert k.kept(name).equals(queue);
        Files.delete(block);
        k.keep(name, "{}");
        assert files.toFile().list().length == 0;
        Files.delete(index);
        Files.delete(files);
        Files.delete(dir);
    }
}
