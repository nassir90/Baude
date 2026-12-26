package baude.blood;

import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * A notification that's up while Android holds the app still, or has ended it: the app is let run again for a while, its connections made anew, and
 * what's been seen on another machine meanwhile is taken back as its host says so (client/notify.blood). Where the app is gone there's no window to do
 * that: the hosts of those that are up are asked here, and only those, on connections let go of after.
 */
public final class Seen extends JobService {
    private static final int JOB = 0x5EE0;
    private static final long FIRST_MS = 60000, LATER_MS = 15 * 60000, LISTENS_MS = 45000, ANSWERS_S = 15;
    private final Handler clock = new Handler(Looper.getMainLooper());
    private volatile boolean stopped;

    static void later(Context in) { later(in, FIRST_MS); }

    private static void later(Context in, long ms) {
        in.getSystemService(JobScheduler.class).schedule(new JobInfo.Builder(JOB, new ComponentName(in, Seen.class))
            .setMinimumLatency(ms).setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY).build());
    }

    @Override public boolean onStartJob(JobParameters of) {
        if (!Told.up(this)) return false;
        if (MainActivity.wake()) clock.postDelayed(() -> over(of), LISTENS_MS);
        else new Thread(() -> { look(); clock.post(() -> over(of)); }, "seen").start();
        return true;
    }

    private void over(JobParameters of) {
        if (stopped) return;
        boolean more = Told.up(this);
        jobFinished(of, false);
        if (more) later(this, LATER_MS);
    }

    @Override public boolean onStopJob(JobParameters of) { stopped = true; clock.removeCallbacksAndMessages(null); return true; }

    /** Each host with one up says its chats; one that can't be reached is asked the next time. */
    private void look() {
        Map<String, List<Told.One>> by = new HashMap<>();
        for (Told.One n : Told.all(this)) if (!n.way.isEmpty()) by.computeIfAbsent(n.way, k -> new ArrayList<>()).add(n);
        Reach reach = new Reach((key, heard) -> Wire.channel(getApplicationContext().getSharedPreferences("server", MODE_PRIVATE), getApplicationContext().getSharedPreferences("trusted", MODE_PRIVATE), key, heard));
        for (Map.Entry<String, List<Told.One>> h : by.entrySet()) {
            if (stopped) return;
            try {
                Reach.Host to = new Reach.Host(new JSONObject().put("key", h.getKey()).put("id", h.getKey()));
                try (Reach.Talk t = new Reach.Talk(reach, to, ANSWERS_S)) {
                    t.ask(new JSONObject().put("op", "hello").put("client", "baude-android"), ANSWERS_S);
                    JSONObject said = t.ask(new JSONObject().put("op", "subscribe"), ANSWERS_S);
                    if (!said.has("sessions")) continue;
                    Map<String, JSONObject> chats = new HashMap<>();
                    for (JSONObject c : PhoneHost.objects(said.optJSONArray("sessions"))) chats.put(c.optString("id"), c);
                    for (Told.One n : h.getValue()) if (over(chats.get(n.chat))) Told.takeBack(this, n.id);
                }
            } catch (IOException | JSONException away) { }
        }
    }

    /** Nothing's left to tell of a chat: it's gone, at work again, or its end has been seen (client/list.blood's `Dot.of`). */
    static boolean over(JSONObject chat) {
        if (chat == null) return true;
        if (chat.optString("state").equals("working")) return true;
        if (chat.optString("state").equals("waiting") || !chat.isNull("cut")) return false;
        JSONObject end = chat.optJSONObject("ended"), seen = chat.optJSONObject("seen");
        return end == null || seen != null && end.optString("uuid").equals(seen.optString("uuid")) && end.optLong("size") == seen.optLong("size");
    }
}
