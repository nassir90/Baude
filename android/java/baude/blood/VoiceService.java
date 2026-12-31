package baude.blood;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import org.json.JSONObject;

/** One microphone. The notification carries only the target's title, never recognized words.
 * All ownership changes, including permission results and notification actions, run on main. */
public final class VoiceService extends Service {
    private static final String CHANNEL = "voice", STOP = "baude.blood.VOICE_STOP";
    private static final int NOTE = 4;
    private static int session;
    private static Speech owner;
    private static VoiceService running;
    private static JSONObject words;
    private static boolean paused;

    /** Its owner can see that it listens and stop it: in the notification, or on the card over other apps. */
    private static boolean visible(Context in) {
        NotificationManager all = in.getSystemService(NotificationManager.class);
        NotificationChannel channel = all.getNotificationChannel(CHANNEL);
        return (android.provider.Settings.canDrawOverlays(in) || all.areNotificationsEnabled() && (channel == null || channel.getImportance() != NotificationManager.IMPORTANCE_NONE))
            && in.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
    }

    static boolean keeps(Speech speech) {
        return owner == speech && running != null && visible(running);
    }

    static void keep(Context in, Speech speech, JSONObject notice, boolean mute) {
        if (owner == speech && running != null) {
            session++;
            words = notice;
            paused = mute;
            running.show();
            return;
        }
        if (!MainActivity.inFront() || !visible(in)) return;
        owner = speech;
        words = notice;
        paused = mute;
        Intent start = new Intent(in, VoiceService.class).putExtra("session", ++session);
        try {
            // Start while visible, promote in onStartCommand. A stop or permission
            // change in between must be able to cancel without a promotion deadline.
            if (in.startService(start) == null) drop(in, speech);
        } catch (RuntimeException denied) { drop(in, speech); }
    }

    static void drop(Context in, Speech speech) {
        if (owner != speech) return;
        session++;
        owner = null;
        words = null;
        VoiceService service = running;
        running = null;
        if (service != null) {
            service.stopForeground(STOP_FOREGROUND_REMOVE);
            service.stopSelf();
        } else in.stopService(new Intent(in, VoiceService.class));
    }

    @Override public IBinder onBind(Intent intent) { return null; }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (owner == null || intent == null || intent.getIntExtra("session", -1) != session) {
            if (owner == null) stopSelfResult(id);
        } else if (STOP.equals(intent.getAction())) {
            owner.endFromOutside();
        } else {
            running = this;
            if (MainActivity.inFront() && visible(this)) show();
            else owner.endFromOutside();
        }
        return START_NOT_STICKY;
    }

    private void show() {
        try {
            NotificationManager all = getSystemService(NotificationManager.class);
            if (all.getNotificationChannel(CHANNEL) == null)
                all.createNotificationChannel(new NotificationChannel(CHANNEL, words.optString("channel"), NotificationManager.IMPORTANCE_LOW));
            Intent open = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT);
            Intent stop = new Intent(this, VoiceService.class).setAction(STOP).putExtra("session", session);
            PendingIntent end = PendingIntent.getService(this, session, stop, PendingIntent.FLAG_IMMUTABLE);
            Notification.Builder note = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.told).setContentTitle(words.optString("title"))
                .setContentText(words.optString(paused && words.has("paused") ? "paused" : "body"))
                .setContentIntent(PendingIntent.getActivity(this, NOTE, open, PendingIntent.FLAG_IMMUTABLE))
                .addAction(new Notification.Action.Builder(null, words.optString("stop"), end).build())
                .setDeleteIntent(end)
                .setOngoing(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PRIVATE);
            if (Build.VERSION.SDK_INT >= 31) note.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE);
            startForeground(NOTE, note.build(), Build.VERSION.SDK_INT >= 30 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE : 0);
        } catch (RuntimeException denied) {
            Speech active = owner;
            drop(this, active);
            if (!MainActivity.inFront()) active.endFromOutside();
        }
    }

    @Override public void onTaskRemoved(Intent root) {
        if (running == this && owner != null) owner.endFromOutside();
    }

    @Override public void onDestroy() {
        if (running == this && owner != null) owner.endFromOutside();
        super.onDestroy();
    }
}
