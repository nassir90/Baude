package baude.blood;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.ConnectivityManager;
import android.os.Build;
import android.util.Log;
import java.io.File;
import java.io.IOException;
import java.util.UUID;
import org.json.JSONObject;

/**
 * A newer version of this app looked for every hour while it isn't in front: where from and by whose signature is what the app last looked with
 * (client/update.blood). One that's signed is fetched as the app would, and told of once. Update on it opens the app, which puts it in place.
 */
public final class Hourly extends JobService {
    private static final int JOB = 0x0BA0DE, NOTE = 0x0BA0DE;
    private static final long HOUR_MS = 3_600_000L;
    private static final String CHANNEL = "updates", TOKEN = "update";

    private static SharedPreferences kept(Context in) { return in.getSharedPreferences("look", MODE_PRIVATE); }

    /** The app looked there just now: so does this, from here on. */
    static void from(Context in, String url, String key, boolean metered) {
        kept(in).edit().putString("url", url).putString("key", key).putBoolean("metered", metered).apply();
        JobScheduler all = in.getSystemService(JobScheduler.class);
        if (all.getPendingJob(JOB) == null)
            all.schedule(new JobInfo.Builder(JOB, new ComponentName(in, Hourly.class)).setPeriodic(HOUR_MS).setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).setPersisted(true).build());
    }

    /** There's nowhere to look any more. */
    static void none(Context in) { kept(in).edit().clear().apply(); in.getSystemService(JobScheduler.class).cancel(JOB); }

    @Override public boolean onStartJob(JobParameters of) {
        if (MainActivity.inFront()) return false;
        new Thread(() -> {
            try { look(); } catch (Exception e) { Log.w("baude", "update: " + e); }
            jobFinished(of, false);
        }, "hourly").start();
        return true;
    }

    @Override public boolean onStopJob(JobParameters of) { return true; }

    private void look() throws Exception {
        SharedPreferences k = kept(this);
        String url = k.getString("url", "");
        if (url.isEmpty()) return;
        Release r = Release.newest(Updates.feed(url), getPackageName());
        if (r == null || r.code <= getPackageManager().getPackageInfo(getPackageName(), 0).getLongVersionCode() || r.sha256.equals(k.getString("told", ""))) return;
        if (!r.signedBy(k.getString("key", ""), getPackageName())) throw new IOException("signed with another key");
        String from = r.beside(url);
        if (from.isEmpty()) throw new IOException("not an address to fetch from");
        if (!k.getBoolean("metered", false) && getSystemService(ConnectivityManager.class).isActiveNetworkMetered()) return;
        File apk = Updates.whole(this, r.code);
        if (!apk.exists()) {
            Updates.Came came = Updates.fetch(this, from, r.code, r.size, null);
            if (came.size != r.size || !came.sha256.equals(r.sha256)) { Updates.part(this, r.code).delete(); throw new IOException("not what the feed says"); }
            Updates.check(this, r.code);
        }
        // (opened meanwhile: the app says it itself)
        if (MainActivity.inFront()) return;
        String token = UUID.randomUUID().toString();
        k.edit().putString("told", r.sha256).putString("token", token).commit();
        Intent go = open(this).putExtra(TOKEN, token);
        tell(this, "A new version is ready", new Notification.Action.Builder(null, "Update", PendingIntent.getActivity(this, NOTE + 1, go, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE)).build());
    }

    /** Whether Update was pressed on the one that's told of: only that notification knows the token. */
    static boolean pressed(Context in, Intent with) {
        String said = with.getStringExtra(TOKEN);
        if (said == null) return false;
        with.removeExtra(TOKEN);
        if (!said.equals(kept(in).getString("token", null))) return false;
        kept(in).edit().remove("token").apply();
        return true;
    }

    static boolean may(Context in) {
        channel(in);
        NotificationManager all = in.getSystemService(NotificationManager.class);
        return (Build.VERSION.SDK_INT < 33 || in.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
            && all.areNotificationsEnabled() && all.getNotificationChannel(CHANNEL).getImportance() != NotificationManager.IMPORTANCE_NONE;
    }

    /** This is the new one, just put in place: said, for Android closed the app to do it, and this opens it again. */
    static void updated(Context in, long commits) {
        tell(in, commits < 1 ? "Baude updated" : commits == 1 ? "Baude updated: 1 new commit" : "Baude updated: " + commits + " new commits", null);
    }

    static void takeBack(Context in) { in.getSystemService(NotificationManager.class).cancel(NOTE); }

    private static Intent open(Context in) { return new Intent(in, MainActivity.class).setAction("baude.blood.update").addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP); }

    private static void channel(Context in) { in.getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel(CHANNEL, "Update", NotificationManager.IMPORTANCE_HIGH)); }

    /** With something to press it's an offer, and makes no sound. */
    private static void tell(Context in, String title, Notification.Action offer) {
        if (!may(in)) return;
        Notification.Builder n = new Notification.Builder(in, CHANNEL).setSmallIcon(R.drawable.told).setContentTitle(title).setAutoCancel(true)
            .setContentIntent(PendingIntent.getActivity(in, NOTE, open(in), PendingIntent.FLAG_IMMUTABLE));
        if (offer != null) n.addAction(offer).setGroup("offer").setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY);
        in.getSystemService(NotificationManager.class).notify(NOTE, n.build());
    }
}
