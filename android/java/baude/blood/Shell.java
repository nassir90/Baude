package baude.blood;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.ImageDecoder;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What the app asks of Android that isn't the wire: links, the clipboard, files. What each takes and answers is client/shell.blood's; the numbers are its `Do.at`. */
final class Shell {
    private static final int URL = 0, COPY = 1, PASTE = 2, PICK = 3, SAVE = 4, READ = 5, KEPT = 7, NOTIFY = 8, UNNOTIFY = 9, BADGE = 12, WEB = 16, LOOK = 17, PLAY = 14, CLIP = 18, SHOT = 19, SPEECH = 22, QUIT = 23, UPDATE = 25, PHONE = 26, BROWSER = 27;
    private static final int FRAME = 12;
    private static final int PICKS = 1, SAVES = 2, SHOOTS = 3;
    /** What a message can carry of a file at most, and how far across its pictures are. */
    private static final int MOST = 50_000_000, ACROSS = 1568, SMALL = 144, PICTURE_BYTES = 560_000, WORDS = 200_000;
    /** A name for a file the app has only by Android's word for it: the app knows by it that there's no path to write. */
    private static final String HELD = "dropped:";
    private final Activity in;
    private final Wire wire;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService work = Executors.newSingleThreadExecutor();
    /** Pictures from the web: a slow one keeps no file waiting, nor all of the others. */
    private final ExecutorService web = Executors.newFixedThreadPool(4);
    private final ExecutorService frames = Executors.newSingleThreadExecutor();
    private final Map<String, Uri> held = new ConcurrentHashMap<>();
    private final Kept kept;
    private final Told told;
    private final Phone phone;
    private final PhoneBrowser browser;
    final Updates updates;
    private final ExecutorService fetching = Executors.newSingleThreadExecutor();
    final Speech speech;
    private final Sounds sounds;
    final Films films;

    private String picking, saving;
    private byte[] toSave;

    Shell(Activity in, Wire wire) { this.in = in; this.wire = wire; kept = new Kept(new File(in.getFilesDir(), "kept")); told = new Told(in); speech = new Speech(in, wire); sounds = new Sounds(wire); films = new Films(wire, in.getCacheDir()); phone = new Phone(in, wire); updates = new Updates(in, wire); browser = new PhoneBrowser(in, wire); }

    void front(boolean on) {
        phone.front(on);
        told.front(on);
        foreground = on;
        if (main.hasCallbacks(publishBots) || (on && retryBots)) {
            main.removeCallbacks(publishBots);
            publish();
        }
    }

    /** Signed in: from now on there may be something to tell. */
    void signedIn() { main.post(told::signedIn); }

    /** The phone as it is, said to the app as it opens. */
    void open() { work.execute(() -> { phone.read(); phone.assistant(); }); }

    /** Whether Baude is the phone's digital assistant, said again. */
    void assistant() { work.execute(phone::assistant); }

    /** The app as it's on the screen now. */
    private void shot(String tag) {
        android.view.SurfaceView of = ((org.bloodlang.ui.BloodView)in.findViewById(R.id.blood)).canvas();
        if (of.getWidth() == 0 || !of.getHolder().getSurface().isValid()) { wire.refuse(tag, "there's nothing on the screen"); return; }
        Bitmap b = Bitmap.createBitmap(of.getWidth(), of.getHeight(), Bitmap.Config.ARGB_8888);
        android.view.PixelCopy.request(of, b, how -> answered(work, tag, () -> {
            if (how != android.view.PixelCopy.SUCCESS) throw new IOException("Android gave no picture (" + how + ")");
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            b.compress(Bitmap.CompressFormat.PNG, 100, out);
            return new JSONObject().put("data", Base64.getEncoder().encodeToString(out.toByteArray()));
        }), main);
    }

    void close() {
        main.removeCallbacks(publishBots);
        browser.close(); sounds.close(); films.close(); web.shutdownNow(); fetching.shutdownNow(); work.shutdown(); frames.shutdown(); }

    private interface Job { JSONObject run() throws Exception; }

    /** Done there, and answered, whatever comes of it. */
    private void answered(java.util.concurrent.Executor on, String tag, Job job) {
        try {
            on.execute(() -> {
                try { wire.answer(tag, job.run()); }
                catch (Exception | OutOfMemoryError e) { wire.refuse(tag, e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage()); }
            });
        } catch (java.util.concurrent.RejectedExecutionException closing) { }
    }

    static final int KEEP = 6;

    // Enqueue here, in the same order as reads and other writes, even on close.
    void keep(String tag, byte[] packet, int start) {
        answered(Kept.ONE, tag, () -> {
            java.nio.charset.Charset utf8 = java.nio.charset.StandardCharsets.UTF_8;
            if (start < packet.length && packet[start] == '\n') {
                int end = start + 1;
                while (end < packet.length && packet[end] != '\n') ++end;
                if (end == packet.length) throw new IOException("Missing file name");
                kept.keep(new String(packet, start + 1, end - start - 1, utf8),
                        new String(packet, end + 1, packet.length - end - 1, utf8));
            } else {
                JSONObject o = new JSONObject(new String(packet, start, packet.length - start, utf8));
                kept.keep(o.getString("name"), o.getString("text"));
            }
            return new JSONObject();
        });
    }

    void take(int what, String tag, String data) {
        switch (what) {
            case URL: if (data.startsWith("{")) answered(work, tag, () -> hand(new JSONObject(data))); else answered(main::post, tag, () -> { visit(data); return new JSONObject(); }); break;
            case COPY: answered(main::post, tag, () -> { clipboard().setPrimaryClip(ClipData.newPlainText("", data)); return new JSONObject(); }); break;
            // (the clipboard is read on the main thread, a picture in it isn't)
            case PASTE: main.post(() -> { ClipData c = clipboard().getPrimaryClip(); answered(work, tag, () -> pasted(c)); }); break;
            case PICK: main.post(() -> pick(tag, data)); break;
            case SAVE:
                if (data.startsWith("{\"id\":")) answered(work, tag, () -> piece(new JSONObject(data))); else main.post(() -> save(tag, data));
                break;
            case READ:
                answered(data.startsWith("{\"url\":") ? web : work, tag, () -> read(new JSONObject(data)));
                break;
            case KEPT: answered(Kept.ONE, tag, () -> new JSONObject().put("text", kept.kept(new JSONObject(data).getString("name")))); break;
            case NOTIFY: answered(work, tag, () -> told.tell(new JSONObject(data))); break;
            case UNNOTIFY: answered(work, tag, () -> told.takeBack(new JSONObject(data))); break;
            case WEB: answered(frames, tag, () -> frame(new JSONObject(data))); break;
            case LOOK: answered(main::post, tag, () -> {
                ((org.bloodlang.ui.BloodView)in.findViewById(R.id.blood)).setDarkStatusBarIcons(!new JSONObject(data).optBoolean("dark"));
                return new JSONObject();
            }); break;
            case CLIP: answered(work, tag, () -> clip(new JSONObject(data))); break;
            case BADGE: wire.answer(tag, new JSONObject()); break;
            case SHOT: main.post(() -> shot(tag)); break;
            case PLAY:
                try { JSONObject d = new JSONObject(data); if (d.has("film")) films.play(tag, d); else sounds.play(tag, data); }
                catch (JSONException e) { wire.refuse(tag, String.valueOf(e.getMessage())); }
                break;
            case SPEECH: speech.does(tag, data); break;
            case UPDATE: answered(fetching, tag, () -> updates.take(new JSONObject(data))); break;
            case PHONE: answered(work, tag, () -> phone.take(new JSONObject(data))); break;
            case BROWSER: answered(main::post, tag, () -> browser.take(new JSONObject(data))); break;
            case QUIT: main.post(in::finishAndRemoveTask); break;
            default: wire.refuse(tag, "Baude can't do this on a phone");
        }
    }

    private ClipboardManager clipboard() { return (ClipboardManager)in.getSystemService(Context.CLIPBOARD_SERVICE); }

    /** Only addresses that lead out of the app: never one that would open something inside another. */
    private void visit(String url) throws IOException {
        Uri to = Uri.parse(url);
        if (landed.contains(url)) {
            try { in.startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(to, in.getContentResolver().getType(to)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)); }
            catch (ActivityNotFoundException e) { throw new IOException("No app here opens that"); }
            return;
        }
        String scheme = String.valueOf(to.getScheme()).toLowerCase(java.util.Locale.ROOT);
        if (!(scheme.equals("https") || scheme.equals("http") || scheme.equals("mailto"))) throw new IOException("Can't open " + scheme + " here");
        Intent go = new Intent(scheme.equals("mailto") ? Intent.ACTION_SENDTO : Intent.ACTION_VIEW, to);
        if (!scheme.equals("mailto")) go.addCategory(Intent.CATEGORY_BROWSABLE);
        try { in.startActivity(go); } catch (ActivityNotFoundException e) { throw new IOException("No app here opens that"); }
    }

    /** A picture or a video that's shown, opened in its default app or shared with one that's picked. */
    private JSONObject hand(JSONObject what) throws Exception {
        if (what.has("apk")) return updates.fromChat(Base64.getDecoder().decode(what.getString("apk")));
        byte[] b = Base64.getDecoder().decode(what.getString("picture"));
        File dir = new File(in.getCacheDir(), "copied");
        dir.mkdirs();
        File part = null;
        if (what.has("offset")) {
            part = new File(dir, java.util.UUID.fromString(what.getString("id")) + ".part");
            long offset = what.getLong("offset"), size = what.getLong("size");
            if (offset != part.length() || offset + b.length > size) throw new IOException("incomplete picture");
            try (java.io.FileOutputStream out = new java.io.FileOutputStream(part, true)) { out.write(b); }
            if (part.length() < size) return new JSONObject();
            b = new byte[12];
            try (java.io.DataInputStream from = new java.io.DataInputStream(new java.io.FileInputStream(part))) { from.readFully(b); }
        }
        String name = b.length < 12 ? "" : b[0] == (byte)0x89 && b[1] == 'P' ? "given.png" : b[0] == (byte)0xff && b[1] == (byte)0xd8 ? "given.jpg" : b[0] == 'G' && b[1] == 'I' ? "given.gif"
            : b[8] == 'W' && b[9] == 'E' ? "given.webp" : b[4] == 'f' && b[5] == 't' ? "given.mp4" : b[0] == 0x1a && b[1] == 0x45 ? "given.webm" : "";
        if (name.equals("given.mp4")) {
            String brand = new String(b, 8, 4, StandardCharsets.US_ASCII);
            if (brand.matches("hei[cxs]|mif1|msf1")) name = "given.heic";
            if (brand.equals("avif") || brand.equals("avis")) name = "given.avif";
        }
        if (name.isEmpty()) throw new IOException("no picture");
        File at = new File(dir, name);
        if (part == null) java.nio.file.Files.write(at.toPath(), b);
        else java.nio.file.Files.move(part.toPath(), at.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        Uri from = Copied.at(in, at);
        String kind = Copied.GIVEN.get(name);
        Intent go = what.optBoolean("share") ? new Intent(Intent.ACTION_SEND).setType(kind).putExtra(Intent.EXTRA_STREAM, from) : new Intent(Intent.ACTION_VIEW).setDataAndType(from, kind);
        go.setClipData(ClipData.newRawUri("", from));
        go.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        in.startActivity(what.optBoolean("share") ? Intent.createChooser(go, null) : go);
        return new JSONObject();
    }

    // ---- Files: Android gives no path to one, only leave to read it, so it goes by a name of its own till it's read.

    private String nameOf(Uri at) {
        try (Cursor c = in.getContentResolver().query(at, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) {
            if (c != null && c.moveToFirst() && c.getString(0) != null) return c.getString(0).replace('/', '_');
        } catch (RuntimeException unnamed) { }
        String last = at.getLastPathSegment();
        return last == null ? "file" : last.replaceAll(".*/", "");
    }

    private long sizeOf(Uri at) {
        if ("file".equals(at.getScheme())) return new File(at.getPath()).length();
        try (Cursor c = in.getContentResolver().query(at, new String[] { OpenableColumns.SIZE }, null, null, null)) {
            if (c != null && c.moveToFirst()) return c.getLong(0);
        } catch (RuntimeException unknown) { }
        return 0;
    }

    private JSONObject hold(Uri at) throws JSONException {
        String name = nameOf(at), path = HELD + java.util.UUID.randomUUID() + "/" + name;
        java.util.List<String> parts = at.getPathSegments();
        if ((in.getPackageName() + ".taken").equals(at.getAuthority()) && parts.size() == 2) path = HELD + parts.get(0) + "/" + parts.get(1);
        held.put(path, at);
        return new JSONObject().put("path", path).put("name", name).put("size", sizeOf(at)).put("folder", false);
    }

    private JSONObject hold(List<Uri> all) throws JSONException {
        JSONArray files = new JSONArray();
        for (Uri at : all) files.put(hold(at));
        return new JSONObject().put("files", files);
    }

    /** Shared from another app: {text, files, to?}. */
    void shared(Intent with) {
        work.execute(() -> {
            try {
                List<Uri> files = Bots.files(with);
                wire.says("shared", hold(files).put("text", Bots.words(with, !files.isEmpty())).putOpt("to", Bots.to(in, with)));
            } catch (JSONException never) { }
        });
    }

    private final Bots contacts = new Bots();
    private volatile String sheet;
    private volatile boolean foreground, retryBots;
    private final Runnable publishBots = this::publish;

    void bots(String all) {
        sheet = all;
        // A background sync may be the last work Android lets us do before freezing.
        if (!foreground) publish();
        else if (!main.hasCallbacks(publishBots)) main.postDelayed(publishBots, 1500);
    }

    private void publish() {
        if (work.isShutdown()) return;
        work.execute(() -> {
            try {
                retryBots = !contacts.publish(in, new JSONObject(sheet));
            } catch (JSONException | RuntimeException e) { retryBots = true; android.util.Log.w("baude", "shortcuts", e); }
        });
    }

    private void pick(String tag, String data) {
        try {
            JSONObject asked = new JSONObject(data);
            // (one at a time: an earlier one that never came back is over)
            if (picking != null) wire.answer(picking, new JSONObject().put("files", new JSONArray()));
            picking = tag;
            String from = asked.optString("from");
            if (from.equals("photo") || from.equals("video")) { shoot(tag, asked, from.equals("video")); return; }
            if (from.equals("gallery")) { in.startActivityForResult(gallery(), PICKS); return; }
            Intent open = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, asked.optBoolean("many"));
            JSONArray types = asked.optJSONArray("types");
            List<String> kinds = new ArrayList<>();
            if (types != null) for (int i = 0; i < types.length(); i++) {
                String kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(types.getString(i));
                if (kind != null) kinds.add(kind);
            }
            if (!kinds.isEmpty()) open.putExtra(Intent.EXTRA_MIME_TYPES, kinds.toArray(new String[0]));
            in.startActivityForResult(open, PICKS);
        } catch (JSONException | ActivityNotFoundException e) { picking = null; wire.refuse(tag, "There's nothing here to pick files with"); }
    }

    /** Android's photo picker: photos and videos, several at once, and no leave to read the phone's storage asked for. Before Android 13
     *  (and its update of the picker) the system's own chooser of them. */
    private Intent gallery() {
        boolean picker = android.os.Build.VERSION.SDK_INT >= 33 || android.os.Build.VERSION.SDK_INT >= 30 && android.os.ext.SdkExtensions.getExtensionVersion(android.os.Build.VERSION_CODES.R) >= 2;
        if (picker) return new Intent("android.provider.action.PICK_IMAGES").putExtra("android.provider.extra.PICK_IMAGES_MAX", MediaStore.getPickImagesMaxLimit());
        return new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, new String[] { "image/*", "video/*" }).putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
    }

    /** What's being taken, and for which box: on the disk, as Android may end the app while the camera's in front. */
    private File asked() { return new File(Taken.dir(in), "asked.json"); }

    /** The phone's own camera app takes a photo or a video into a file of ours: no camera permission of ours, and the camera the person knows. */
    private void shoot(String tag, JSONObject asked, boolean video) throws JSONException {
        Taken.sweep(in);
        String id = java.util.UUID.randomUUID().toString(), name = (video ? "video-" : "photo-") + new java.text.SimpleDateFormat("yyyyMMdd-HHmmss", java.util.Locale.ROOT).format(new java.util.Date()) + (video ? ".mp4" : ".jpg");
        File to = Taken.file(in, id, name);
        to.getParentFile().mkdirs();
        try {
            java.nio.file.Files.write(asked().toPath(), new JSONObject().put("host", asked.optString("host")).put("chat", asked.optString("chat")).put("box", asked.optString("box")).put("id", id).put("name", name).toString().getBytes(StandardCharsets.UTF_8));
        } catch (IOException e) { picking = null; wire.refuse(tag, e.getMessage() == null ? "There's no room to take that" : e.getMessage()); return; }
        Uri out = Taken.at(in, id, name);
        Intent take = new Intent(video ? MediaStore.ACTION_VIDEO_CAPTURE : MediaStore.ACTION_IMAGE_CAPTURE).putExtra(MediaStore.EXTRA_OUTPUT, out)
                .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_READ_URI_PERMISSION);
        take.setClipData(ClipData.newRawUri("", out));
        try { in.startActivityForResult(take, SHOOTS); }
        catch (ActivityNotFoundException | SecurityException e) { picking = null; asked().delete(); wire.refuse(tag, "There's no camera app on this phone"); }
    }

    /** What the camera took: the file of ours it wrote, or what it gave instead (some write a video where they like and say where). */
    private List<Uri> took(int how, Intent with) {
        List<Uri> all = new ArrayList<>();
        JSONObject was;
        try { was = new JSONObject(new String(java.nio.file.Files.readAllBytes(asked().toPath()), StandardCharsets.UTF_8)); }
        catch (IOException | JSONException e) { return all; }
        asked().delete();
        String id = was.optString("id"), name = was.optString("name");
        File f = Taken.file(in, id, name);
        if (how == Activity.RESULT_OK && f.length() == 0 && with != null && with.getData() != null) {
            try (InputStream from = in.getContentResolver().openInputStream(with.getData())) {
                if (from != null) java.nio.file.Files.copy(from, f.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
            } catch (IOException | SecurityException ignored) { }
        }
        if (how != Activity.RESULT_OK || f.length() == 0) { f.delete(); f.getParentFile().delete(); return all; }
        all.add(Taken.at(in, id, name));
        return all;
    }

    /** Where it was taken for, as said before the camera came up. */
    private JSONObject takenFor() {
        try { return new JSONObject(new String(java.nio.file.Files.readAllBytes(asked().toPath()), StandardCharsets.UTF_8)); }
        catch (IOException | JSONException e) { return new JSONObject(); }
    }

    /** Files on their way to the phone's Downloads, by their ids. */
    private final java.util.Map<String, Uri> loads = new java.util.HashMap<>();
    /** Those that are there, which may be opened: no other address inside the phone is. */
    private final java.util.Set<String> landed = java.util.concurrent.ConcurrentHashMap.newKeySet();

    /** Some of a file for Downloads: it's seen there by other apps once it's whole. */
    private JSONObject piece(JSONObject d) throws Exception {
        ContentResolver to = in.getContentResolver();
        String id = d.getString("id");
        if (d.optBoolean("stop")) {
            Uri gone = loads.remove(id);
            if (gone != null) to.delete(gone, null, null);
            return new JSONObject();
        }
        long from = d.getLong("offset"), size = d.getLong("size");
        byte[] b = Base64.getDecoder().decode(d.getString("data"));
        String name = d.getString("name"), kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending(name));
        android.content.ContentValues v = new android.content.ContentValues();
        if (from == 0) {
            v.put(android.provider.MediaStore.MediaColumns.DISPLAY_NAME, name);
            v.put(android.provider.MediaStore.MediaColumns.MIME_TYPE, kind == null ? "application/octet-stream" : kind);
            v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 1);
            Uri made = to.insert(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
            if (made == null) throw new IOException("Downloads can't be written to");
            loads.put(id, made);
        }
        Uri at = loads.get(id);
        if (at == null || from + b.length > size) throw new IOException("it didn't come whole");
        try {
            try (java.io.OutputStream out = to.openOutputStream(at, from == 0 ? "w" : "wa")) { out.write(b); }
            if (from + b.length < size) return new JSONObject();
            v.clear();
            v.put(android.provider.MediaStore.MediaColumns.IS_PENDING, 0);
            to.update(at, v, null, null);
            loads.remove(id);
            landed.add(at.toString());
        } catch (IOException | RuntimeException e) { loads.remove(id); to.delete(at, null, null); throw e; }
        return new JSONObject().put("path", "").put("open", at.toString());
    }

    private void save(String tag, String data) {
        try {
            JSONObject asked = new JSONObject(data);
            byte[] bytes = asked.has("data") ? Base64.getDecoder().decode(asked.getString("data")) : asked.optString("text").getBytes(StandardCharsets.UTF_8);
            if (saving != null) wire.answer(saving, new JSONObject().put("path", ""));
            saving = tag;
            toSave = bytes;
            String name = asked.optString("name", "file"), kind = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending(name));
            in.startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(kind == null ? "application/octet-stream" : kind).putExtra(Intent.EXTRA_TITLE, name), SAVES);
        } catch (JSONException | IllegalArgumentException | ActivityNotFoundException e) { saving = null; toSave = null; wire.refuse(tag, "There's nowhere here to save that"); }
    }

    /** What came of Android's own picker, or of its asking where to save. */
    void came(int which, int how, Intent with) {
        if (which == SHOOTS) {
            String tag = picking;
            picking = null;
            JSONObject to = takenFor();
            List<Uri> all = took(how, with);
            if (tag != null) { answered(work, tag, () -> hold(all)); return; }
            // (Android ended the app while the camera was in front: what it took goes to the box it was taken for, once the app's up)
            if (all.isEmpty()) return;
            in.findViewById(R.id.blood).post(() -> work.execute(() -> {
                try { wire.says("shared", hold(all).put("text", "").put("to", new JSONObject().put("host", to.optString("host")).put("id", to.optString("chat")).put("box", to.optString("box")).put("taken", true))); } catch (JSONException never) { }
            }));
            return;
        }
        if (which == PICKS && picking != null) {
            String tag = picking;
            picking = null;
            List<Uri> all = new ArrayList<>();
            if (how == Activity.RESULT_OK && with != null) {
                ClipData many = with.getClipData();
                if (many != null) for (int i = 0; i < many.getItemCount(); i++) all.add(many.getItemAt(i).getUri());
                else if (with.getData() != null) all.add(with.getData());
            }
            answered(work, tag, () -> hold(all));
        } else if (which == SAVES && saving != null) {
            String tag = saving;
            byte[] bytes = toSave;
            saving = null;
            toSave = null;
            Uri to = how == Activity.RESULT_OK && with != null ? with.getData() : null;
            answered(work, tag, () -> {
                if (to == null) return new JSONObject().put("path", "");
                try (OutputStream out = in.getContentResolver().openOutputStream(to, "wt")) {
                    if (out == null) throw new IOException("It can't be written there");
                    out.write(bytes);
                }
                return new JSONObject().put("path", nameOf(to));
            });
        }
    }

    private static String ending(String name) { int dot = name.lastIndexOf('.'); return dot < 0 ? "" : name.substring(dot + 1).toLowerCase(java.util.Locale.ROOT); }

    private byte[] bytes(Uri at, int most) throws IOException { return bytes(at, most, 0); }

    private byte[] bytes(Uri at, int most, long offset) throws IOException {
        try (InputStream from = in.getContentResolver().openInputStream(at)) {
            if (from == null) throw new IOException("That file can't be read");
            while (offset > 0) {
                long n = from.skip(offset);
                if (n == 0) {
                    if (from.read() < 0) throw new IOException("That file can't be read");
                    n = 1;
                }
                offset -= n;
            }
            ByteArrayOutputStream all = new ByteArrayOutputStream();
            byte[] some = new byte[65536];
            for (int n; all.size() < most && (n = from.read(some, 0, Math.min(some.length, most - all.size()))) > 0; ) all.write(some, 0, n);
            return all.toByteArray();
        } catch (SecurityException e) { throw new IOException("That file can't be read any more"); }
    }

    // A provider grant can end when the process dies. Keep a private, disposable source for the outbox: in the app's own files, which
    // Android never clears as it may its cache, so nothing picked is lost before it's sent.
    private File staged(String path) {
        if (!path.startsWith(HELD)) return null;
        int split = path.indexOf('/');
        if (split != HELD.length() + 36) return null;
        String id = path.substring(HELD.length(), split);
        if (!id.matches("[0-9a-f-]{36}")) return null;
        return new File(new File(in.getFilesDir(), "outgoing"), id);
    }

    private void stage(String path, Uri at) {
        // (what the camera took is a file of ours already)
        if ((in.getPackageName() + ".taken").equals(at.getAuthority())) return;
        File target = staged(path);
        if (target == null || target.isFile()) return;
        File dir = target.getParentFile();
        dir.mkdirs();
        File[] old = dir.listFiles();
        if (old != null) for (File f : old) if (f.lastModified() < System.currentTimeMillis() - 3L * 86400000) f.delete();
        File part = new File(dir, target.getName() + ".part");
        try (InputStream from = in.getContentResolver().openInputStream(at)) {
            if (from != null) {
                java.nio.file.Files.copy(from, part.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                part.renameTo(target);
            }
        } catch (IOException | SecurityException ignored) {
            // The grant still works for the current send if the cache is full.
        } finally { part.delete(); }
    }

    /** What a held path is: what was picked, or a file the camera took (found again after Android ended the app). */
    private Uri heldAt(String path) {
        Uri at = held.get(path);
        if (at != null || !path.startsWith(HELD)) return at;
        String[] p = path.substring(HELD.length()).split("/", -1);
        if (p.length != 2 || !p[0].matches("[0-9a-f-]{36}") || !Taken.file(in, p[0], p[1]).isFile()) return null;
        return Taken.at(in, p[0], p[1]);
    }

    private JSONObject read(JSONObject asked) throws Exception {
        if (asked.has("url")) {
            byte[] all = Fetch.picture(asked.getString("url"), new File(in.getExternalFilesDir(null), "test-web"));
            return new JSONObject().put("data", Base64.getEncoder().encodeToString(all)).put("size", all.length);
        }
        String path = asked.getString("path");
        Uri at = heldAt(path);
        File saved = staged(path);
        if ((!asked.optBoolean("attach") || at == null) && saved != null && saved.isFile()) at = Uri.fromFile(saved);
        if (at == null) throw new IOException("Baude can't read that file");
        if (!asked.optBoolean("attach")) {
            byte[] all = bytes(at, asked.optInt("most", MOST), asked.optLong("at", 0));
            return new JSONObject().put("data", Base64.getEncoder().encodeToString(all)).put("size", saved != null && saved.isFile() ? saved.length() : Math.max(sizeOf(at), all.length));
        }
        // (what was picked before Android ended the app is our copy of it now, named as it was)
        boolean copy = "file".equals(at.getScheme());
        String name = copy ? path.substring(path.lastIndexOf('/') + 1) : nameOf(at);
        String kind = copy ? String.valueOf(MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending(name))) : String.valueOf(in.getContentResolver().getType(at));
        JSONObject it = new JSONObject().put("name", name).put("media", "");
        if (kind.startsWith("image/") && !kind.contains("svg")) {
            JSONObject image = ready(at, it.put("size", sizeOf(at)), "data");
            stage(path, at);
            if (saved != null && saved.isFile()) image.put("size", saved.length());
            return image;
        }
        // A video or a sound isn't read here: it goes to the chat's host a piece at a time, as large as it is.
        if (kind.startsWith("video/") || kind.startsWith("audio/")) {
            stage(path, at);
            if (kind.startsWith("video/")) { String small = frameOf(at); if (small != null) it.put("small", small); }
            return it.put("size", sizeOf(at)).put("pieces", true);
        }
        byte[] all = bytes(at, asked.optInt("most", MOST));
        it.put("size", Math.max(all.length, sizeOf(at)));
        if (kind.equals("application/pdf") || all.length <= WORDS) stage(path, at);
        if (kind.equals("application/pdf")) return it.put("media", kind).put("data", Base64.getEncoder().encodeToString(all));
        // Text goes with what's written, as a block of code under its name.
        if (all.length <= WORDS) try {
            String text = StandardCharsets.UTF_8.newDecoder().onMalformedInput(CodingErrorAction.REPORT).decode(ByteBuffer.wrap(all)).toString();
            if (text.indexOf('\0') < 0) {
                text = text.replace("\r\n", "\n").replace('\r', '\n').replaceAll("\n+$", "");
                int most = 2, run = 0;
                for (int i = 0; i < text.length(); i++) { run = text.charAt(i) == '`' ? run + 1 : 0; most = Math.max(most, run); }
                String fence = "`".repeat(most + 1);
                return it.put("words", name + ":\n" + fence + ending(name) + "\n" + text + "\n" + fence + "\n");
            }
        } catch (CharacterCodingException notText) { }
        // (any other file goes as it is, a piece at a time, read with `at`)
        stage(path, at);
        return it.put("pieces", true);
    }

    // ---- Pictures

    /** A small picture of a video, for its chip: a frame from near its start, the right way up. Null where none can be had. */
    private String frameOf(Uri at) {
        android.media.MediaMetadataRetriever r = new android.media.MediaMetadataRetriever();
        try {
            if ("file".equals(at.getScheme())) r.setDataSource(at.getPath()); else r.setDataSource(in, at);
            Bitmap frame = r.getScaledFrameAtTime(500_000, android.media.MediaMetadataRetriever.OPTION_CLOSEST_SYNC, SMALL, SMALL);
            if (frame == null) frame = r.getFrameAtTime(0);
            if (frame == null) return null;
            float by = Math.min(1f, (float)SMALL / Math.max(frame.getWidth(), frame.getHeight()));
            Bitmap small = by < 1f ? Bitmap.createScaledBitmap(frame, Math.max(1, Math.round(frame.getWidth() * by)), Math.max(1, Math.round(frame.getHeight() * by)), true) : frame;
            return Base64.getEncoder().encodeToString(written(small, Bitmap.CompressFormat.JPEG, 80));
        } catch (RuntimeException unreadable) { return null; }
        finally { try { r.release(); } catch (java.io.IOException | RuntimeException ignored) { } }
    }

    /** A picture as Claude takes it, the right way up, and a small one to show. Its bytes go under `under`. */
    private JSONObject ready(Uri at, JSONObject it, String under) throws IOException, JSONException {
        ContentResolver from = in.getContentResolver();
        boolean photo = String.valueOf(from.getType(at)).matches("image/(jpeg|heic|heif)");
        Bitmap big = ImageDecoder.decodeBitmap(ImageDecoder.createSource(from, at), (d, info, source) -> {
            d.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
            int w = info.getSize().getWidth(), h = info.getSize().getHeight(), longer = Math.max(w, h);
            if (longer > ACROSS) d.setTargetSize(Math.max(1, Math.round((float)w * ACROSS / longer)), Math.max(1, Math.round((float)h * ACROSS / longer)));
        });
        byte[] bytes = written(big, photo ? Bitmap.CompressFormat.JPEG : Bitmap.CompressFormat.PNG);
        // (ten of them go in a chat's queue, which hosts hold to 8,000,000 characters)
        for (int q = 90; bytes.length > PICTURE_BYTES && q >= 40; q -= 10) { photo = true; bytes = written(big, Bitmap.CompressFormat.JPEG, q); }
        float by = Math.min(1f, (float)SMALL / Math.max(big.getWidth(), big.getHeight()));
        Bitmap small = Bitmap.createScaledBitmap(big, Math.max(1, Math.round(big.getWidth() * by)), Math.max(1, Math.round(big.getHeight() * by)), true);
        return it.put(under, Base64.getEncoder().encodeToString(bytes)).put("media", photo ? "image/jpeg" : "image/png")
                .put("small", Base64.getEncoder().encodeToString(written(small, Bitmap.CompressFormat.PNG))).put("w", big.getWidth()).put("h", big.getHeight());
    }

    private static byte[] written(Bitmap b, Bitmap.CompressFormat as) { return written(b, as, 90); }
    private static byte[] written(Bitmap b, Bitmap.CompressFormat as, int quality) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        b.compress(as, quality, out);
        return out.toByteArray();
    }

    private JSONObject pasted(ClipData c) throws Exception {
        JSONObject got = new JSONObject().put("text", "").put("files", new JSONArray());
        if (c == null || c.getItemCount() == 0) return got;
        List<Uri> all = new ArrayList<>();
        for (int i = 0; i < c.getItemCount(); i++) if (c.getItemAt(i).getUri() != null && "content".equals(c.getItemAt(i).getUri().getScheme())) all.add(c.getItemAt(i).getUri());
        ClipData.Item first = c.getItemAt(0);
        if (all.isEmpty()) {
            got.put("text", String.valueOf(first.coerceToText(in)));
            if (first.getHtmlText() != null) got.put("html", first.getHtmlText());
            return got;
        }
        // (one picture by itself is what a screenshot or Copy image gives)
        if (all.size() == 1 && String.valueOf(in.getContentResolver().getType(all.get(0))).startsWith("image/")) {
            JSONObject file = hold(all.get(0));
            stage(file.getString("path"), all.get(0));
            return ready(all.get(0), got.put("original_path", file.getString("path")).put("size", file.getLong("size")), "picture");
        }
        return got.put("files", hold(all).getJSONArray("files"));
    }

    /** More than text: a picture goes by an address of ours, which whoever pastes it reads. */
    private JSONObject clip(JSONObject what) throws Exception {
        ClipData c;
        if (what.has("png")) {
            File at = new File(new File(in.getCacheDir(), "copied"), "picture.png");
            at.getParentFile().mkdirs();
            byte[] given = Base64.getDecoder().decode(what.getString("png"));
            boolean png = given.length > 4 && given[0] == (byte)0x89 && given[1] == 'P';
            if (!png) {
                Bitmap b = BitmapFactory.decodeByteArray(given, 0, given.length);
                if (b == null) throw new IOException("no picture");
                given = written(b, Bitmap.CompressFormat.PNG);
            }
            java.nio.file.Files.write(at.toPath(), given);
            c = new ClipData("", new String[] { "image/png" }, new ClipData.Item(Copied.at(in, at)));
        } else if (what.has("html")) c = ClipData.newHtmlText("", what.optString("text"), what.getString("html"));
        else c = ClipData.newPlainText("", what.optString("text"));
        main.post(() -> clipboard().setPrimaryClip(c));
        return new JSONObject();
    }

    /** A page's picture from another computer: its pixels are handed to the app, which draws them where the last one's were. */
    private JSONObject frame(JSONObject asked) throws Exception {
        String what = asked.getString("do");
        if (what.equals("close")) return new JSONObject();
        if (!what.equals("frame")) throw new IOException("Baude can't open pages on a phone");
        byte[] jpeg = Base64.getDecoder().decode(asked.getString("data"));
        Bitmap b = BitmapFactory.decodeByteArray(jpeg, 0, jpeg.length);
        if (b == null) throw new IOException("no picture");
        int w = b.getWidth(), h = b.getHeight();
        ByteBuffer out = ByteBuffer.allocate(12 + w * h * 4).order(ByteOrder.LITTLE_ENDIAN).putInt(asked.getInt("id")).putInt(w).putInt(h);
        b.copyPixelsToBuffer(out);
        wire.tell(FRAME, "", out.array());
        return new JSONObject();
    }
}
