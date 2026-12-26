package baude.blood;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import org.json.JSONObject;

/** Keeps a Bot's browser going out of sight, while it's open: its notification shows it again, or closes it. */
public final class BrowserService extends Service {
    private static final String CHANNEL = "browser";

    static void keep(Context c, JSONObject words) {
        // (refused from where it's asked: the browser goes on for as long as Android lets it)
        try { c.startForegroundService(new Intent(c, BrowserService.class).putExtra("words", words.toString())); } catch (IllegalStateException refused) { }
    }

    static void drop(Context c) { c.stopService(new Intent(c, BrowserService.class)); }

    @Override public IBinder onBind(Intent i) { return null; }

    @Override public int onStartCommand(Intent i, int flags, int id) {
        JSONObject w;
        try { w = new JSONObject(String.valueOf(i == null ? "" : i.getStringExtra("words"))); } catch (org.json.JSONException e) { w = new JSONObject(); }
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel(CHANNEL, w.optString("title", "Browser"), NotificationManager.IMPORTANCE_MIN));
        Intent show = new Intent(this, BrowserActivity.class).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT), close = new Intent(this, BrowserActivity.class).putExtra("close", true);
        Notification n = new Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.told).setContentTitle(w.optString("open")).setContentText(w.optString("open_body")).setOngoing(true)
            .setContentIntent(PendingIntent.getActivity(this, 2, show, PendingIntent.FLAG_IMMUTABLE))
            .addAction(new Notification.Action.Builder(null, w.optString("close"), PendingIntent.getActivity(this, 3, close, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT)).build()).build();
        if (Build.VERSION.SDK_INT >= 34) startForeground(2, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING); else startForeground(2, n);
        return START_NOT_STICKY;
    }
}
