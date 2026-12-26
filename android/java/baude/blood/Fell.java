package baude.blood;

import android.app.ActivityManager;
import android.app.ApplicationExitInfo;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import java.io.File;
import java.io.FileDescriptor;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.List;
import org.json.JSONException;
import org.json.JSONObject;

/** How the run before this one ended, where that was by a fault of the app's own code and not of Java's (Telemetry has those): what it said last, and the signal Android ended it with. */
final class Fell {
    private static final int MOST = 1 << 20;
    private static boolean begun;

    private static File said(Context in, String name) { return new File(in.getFilesDir(), name); }

    /** What the app writes to its stderr goes to a file from here on: a trap of Blood's says there what it was and where. */
    static void begin(Context in) {
        if (begun) return;
        begun = true;
        File now = said(in, "said.txt"), before = said(in, "said-before.txt");
        before.delete();
        now.renameTo(before);
        try {
            FileDescriptor to = Os.open(now.getPath(), OsConstants.O_WRONLY | OsConstants.O_CREAT | OsConstants.O_APPEND, 0600);
            Os.dup2(to, 2);
            Os.close(to);
        } catch (ErrnoException full) { }
    }

    /** Told once: {said, fault: "SIGNAL SECONDS"}. */
    static void tell(Context in, Wire wire) {
        File before = said(in, "said-before.txt");
        String text = "", fault = "";
        try { if (before.length() < MOST) text = new String(Files.readAllBytes(before.toPath()), StandardCharsets.UTF_8); } catch (IOException none) { }
        before.delete();
        if (Build.VERSION.SDK_INT >= 30) {
            SharedPreferences kept = in.getSharedPreferences("fell", Context.MODE_PRIVATE);
            long last = kept.getLong("at", 0), newest = last;
            List<ApplicationExitInfo> all = in.getSystemService(ActivityManager.class).getHistoricalProcessExitReasons(null, 0, 8);
            for (ApplicationExitInfo e : all) {
                if (e.getTimestamp() <= last || !in.getPackageName().equals(e.getProcessName())) continue;
                newest = Math.max(newest, e.getTimestamp());
                if (e.getReason() == ApplicationExitInfo.REASON_CRASH_NATIVE && fault.isEmpty()) { fault = e.getStatus() + " " + e.getTimestamp() / 1000; text += "\nended " + e.getTimestamp() / 1000; }
            }
            kept.edit().putLong("at", newest).apply();
        }
        if (!fault.isEmpty() || text.contains("blood trap: ")) try { wire.says("fell", new JSONObject().put("said", text).put("fault", fault)); } catch (JSONException never) { }
    }
}
