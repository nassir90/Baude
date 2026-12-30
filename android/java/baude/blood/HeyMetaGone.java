package baude.blood;

import android.app.NotificationManager;
import android.content.Context;
import java.io.File;

/** "Hey Meta" was taken out (1.0.72). A phone that had it on keeps nothing of it: its notifications and their channels, its setting and
 * its unpacked model are deleted, once, after the update (Installed) or as the app starts (MainActivity), whichever comes first. */
final class HeyMetaGone {
    private HeyMetaGone() {}

    static void forget(Context in) {
        File model = new File(in.getNoBackupFilesDir(), "wake");
        File kept = new File(in.getDataDir(), "shared_prefs/wake.xml");
        NotificationManager all = in.getSystemService(NotificationManager.class);
        boolean channels = all != null && (all.getNotificationChannel("wake") != null || all.getNotificationChannel("wake-heard") != null);
        if (!model.exists() && !kept.exists() && !channels) return;
        if (all != null) {
            for (int note : new int[] { 7, 8, 9 }) all.cancel(note);
            all.deleteNotificationChannel("wake");
            all.deleteNotificationChannel("wake-heard");
        }
        in.deleteSharedPreferences("wake");
        delete(model);
    }

    private static void delete(File f) {
        File[] in = f.listFiles();
        if (in != null) for (File g : in) delete(g);
        f.setWritable(true);
        f.delete();
    }
}
