package baude.blood;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;
import java.util.Map;

/** The picture last copied, for the app it's pasted in, and the picture or video last opened in another app or shared with one: nothing else of ours can be read here. */
public final class Copied extends ContentProvider {
    private static final String NAME = "picture.png";
    /** What's given to another app, by its kind. */
    static final Map<String, String> GIVEN = Map.of("given.heic", "image/heic", "given.avif", "image/avif", "given.png", "image/png", "given.jpg", "image/jpeg", "given.gif", "image/gif", "given.webp", "image/webp", "given.mp4", "video/mp4", "given.webm", "video/webm");

    static Uri at(Context in, File file) { return Uri.parse("content://" + in.getPackageName() + ".copied/" + file.lastModified() + "/" + file.getName()); }

    private static String name(Uri uri) { String n = uri.getLastPathSegment(); return GIVEN.containsKey(n == null ? "" : n) ? n : NAME; }
    private File file(Uri uri) { return new File(new File(getContext().getCacheDir(), "copied"), name(uri)); }

    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri uri) { return GIVEN.getOrDefault(name(uri), "image/png"); }
    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("it's only to be read");
        return ParcelFileDescriptor.open(file(uri), ParcelFileDescriptor.MODE_READ_ONLY);
    }
    @Override public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
        MatrixCursor c = new MatrixCursor(new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE });
        c.addRow(new Object[] { name(uri), file(uri).length() });
        return c;
    }
    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int delete(Uri uri, String where, String[] args) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) { return 0; }
}
