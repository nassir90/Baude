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

/** What the phone's camera takes for a message: a file of ours it's lent to write while it's in front, read back as any file picked is.
 *  Each is in a folder of its own, named as the app holds it (`dropped:<id>/<name>`), so it's found again after Android ended the app. */
public final class Taken extends ContentProvider {
    static File dir(Context in) { return new File(in.getFilesDir(), "taken"); }

    static File file(Context in, String id, String name) { return new File(new File(dir(in), id), name); }

    static Uri at(Context in, String id, String name) { return Uri.parse("content://" + in.getPackageName() + ".taken/" + id + "/" + name); }

    static boolean video(String name) { return name.endsWith(".mp4"); }

    /** Those of more than three days ago let go of: what they were taken for has been sent, or never will be. */
    static void sweep(Context in) {
        File[] all = dir(in).listFiles();
        if (all == null) return;
        for (File d : all) if (d.lastModified() < System.currentTimeMillis() - 3L * 86400000) {
            File[] in_ = d.listFiles();
            if (in_ != null) for (File f : in_) f.delete();
            d.delete();
        }
    }

    private File file(Uri uri) throws FileNotFoundException {
        java.util.List<String> p = uri.getPathSegments();
        if (p.size() != 2 || !p.get(0).matches("[0-9a-f-]{36}") || !p.get(1).matches("(photo|video)-[0-9-]+\\.(jpg|mp4)")) throw new FileNotFoundException("not one of ours");
        return file(getContext(), p.get(0), p.get(1));
    }

    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri uri) { String n = String.valueOf(uri.getLastPathSegment()); return video(n) ? "video/mp4" : "image/jpeg"; }
    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File f = file(uri);
        f.getParentFile().mkdirs();
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.parseMode(mode));
    }
    @Override public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
        // (what's asked for, in the order it's asked: a size asked alone is the first column)
        String[] asked = columns == null ? new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE } : columns;
        MatrixCursor c = new MatrixCursor(asked);
        try {
            File f = file(uri);
            Object[] row = new Object[asked.length];
            for (int i = 0; i < asked.length; i++) row[i] = OpenableColumns.SIZE.equals(asked[i]) ? (Object)f.length() : OpenableColumns.DISPLAY_NAME.equals(asked[i]) ? f.getName() : null;
            c.addRow(row);
        } catch (FileNotFoundException none) { }
        return c;
    }
    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int delete(Uri uri, String where, String[] args) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String where, String[] args) { return 0; }
}
