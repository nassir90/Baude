package baude.blood;

import android.app.Activity;
import android.content.res.Configuration;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import org.bloodlang.ui.BloodView;

/** Hosts the Blood UI; everything on screen is drawn by ../../../main.blood and the views it shares. */
public final class MainActivity extends Activity {
    static { System.loadLibrary("app"); }

    private final Handler clock = new Handler(Looper.getMainLooper());
    private BloodView view;
    private Wire wire;
    private Shell shell;
    private long left;
    private boolean away, looked;
    private android.content.Intent pressed, share;
    /** Its connections are made again at once as there's a network again, or another one. */
    private final android.net.ConnectivityManager.NetworkCallback net = new android.net.ConnectivityManager.NetworkCallback() {
        private android.net.Network on;
        @Override public void onAvailable(android.net.Network n) { if (on != null || lost) says("net", "up", true); on = n; lost = false; }
        @Override public void onLost(android.net.Network n) { lost = true; on = null; says("net", "up", false); }
        private boolean lost;
    };
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            wire.tick();
            // (put away it goes on for as long as Android lets it: what ends meanwhile is told)
            clock.postDelayed(this, away ? 2000 : 500);
        }
    };

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        now = this;
        Fell.begin(this);
        if (android.os.Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        view = new BloodView(this);
        view.setId(R.id.blood);
        wire = new Wire(view, getSharedPreferences("server", MODE_PRIVATE), getSharedPreferences("trusted", MODE_PRIVATE), new java.io.File(getFilesDir(), "ruler"));
        shell = new Shell(this, wire);
        wire.shell(shell);
        view.setOutbox(wire);
        view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
            @Override public void onViewAttachedToWindow(View v) {
                look(getResources().getConfiguration());
                wire.server();
                wire.code(new java.io.File(getFilesDir(), "kept/settings.json"));
                wire.ruler();
                Fell.tell(MainActivity.this, wire);
                shell.open();
                stillUp();
                if (pressed != null) opened(pressed);
                pressed = null;
                clock.removeCallbacks(tick);
                clock.post(tick);
            }
            @Override public void onViewDetachedFromWindow(View v) { clock.removeCallbacks(tick); }
        });
        setContentView(view);
        // (a share that hadn't found its chat as Android ended the app is asked for again; anything else was seen to)
        pressed = state == null ? getIntent() : state.getParcelable("share");
        wire.onShared(() -> share = null, () -> { share = null; moveTaskToBack(true); });
        ((android.net.ConnectivityManager)getSystemService(CONNECTIVITY_SERVICE)).registerDefaultNetworkCallback(net);
    }

    @Override protected void onStart() {
        super.onStart();
        away = false;
        shell.films.away(false);
        shell.front(true);
        shell.updates.back();
        says("seen", "on", true);
        // (what it had open may have died unheard while it was out of sight, or been closed by Android)
        if (left != 0) wire.says("woke", new org.json.JSONObject());
        clock.removeCallbacks(tick);
        clock.post(tick);
    }

    private static MainActivity now;

    static boolean inFront() { return now != null && !now.away; }

    /** Running again though it's out of sight: its connections may have died unheard. False once Android has ended it. */
    static boolean wake() {
        if (now == null) return false;
        if (now.away) now.wire.says("woke", new org.json.JSONObject());
        return true;
    }

    @Override protected void onStop() {
        away = true;
        left = android.os.SystemClock.elapsedRealtime();
        // (put away, an app hears only silence)
        shell.speech.away();
        shell.films.away(true);
        shell.front(false);
        // (Android may end it any time from here, and says nothing then)
        wire.says("leaving", new org.json.JSONObject());
        says("seen", "on", false);
        super.onStop();
    }

    @Override protected void onActivityResult(int which, int how, android.content.Intent with) { shell.came(which, how, with); }

    @Override public void onRequestPermissionsResult(int which, String[] of, int[] given) {
        if (which == Speech.ASKED) shell.speech.answered(given.length > 0 && given[0] == android.content.pm.PackageManager.PERMISSION_GRANTED);
    }

    @Override public void onWindowFocusChanged(boolean on) {
        super.onWindowFocusChanged(on);
        says("front", "on", on);
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        if (share != null) state.putParcelable("share", share);
    }

    @Override protected void onNewIntent(android.content.Intent with) {
        super.onNewIntent(with);
        setIntent(with);
        if ((getApplicationInfo().flags & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0) {
            String bench = with.getStringExtra("butterbench");
            if (bench != null && bench.matches("(list-)?(slow|steady|fast|fling|varying|wheel)"))
                wire.tell(110, "", bench.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        }
        opened(with);
    }

    /** What an earlier run told of and is up still: the app takes it back once it's seen, as if it had told of it itself. */
    private void stillUp() {
        org.json.JSONArray all = new org.json.JSONArray();
        try { for (Told.One n : Told.all(this)) all.put(new org.json.JSONObject().put("host", n.host).put("id", n.chat)); if (all.length() > 0) wire.says("told", new org.json.JSONObject().put("all", all)); }
        catch (org.json.JSONException never) { }
    }

    /** A notification was pressed: the app shows what it's about, once it's signed in. */
    private void opened(android.content.Intent with) {
        if (Bots.isShare(with)) { share = with; shell.shared(with); return; }
        // Android can deliver onNewIntent while restoring a killed activity, before
        // BloodView has its worker. Post the verified press to the attached view.
        if (Hourly.pressed(this, with)) { view.post(shell.updates::go); return; }
        String to = with.getStringExtra(Told.OPEN);
        if (to == null || (with.getFlags() & android.content.Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return;
        try { wire.says("opened", new org.json.JSONObject(to)); } catch (org.json.JSONException never) { }
    }

    private void says(String what, String key, boolean yes) {
        try { wire.says(what, new org.json.JSONObject().put(key, yes)); } catch (org.json.JSONException never) { }
    }

    @Override protected void onDestroy() {
        if (now == this) now = null;
        ((android.net.ConnectivityManager)getSystemService(CONNECTIVITY_SERVICE)).unregisterNetworkCallback(net);
        shell.speech.stop();
        shell.close();
        wire.close();
        super.onDestroy();
    }

    @Override public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        look(now);
    }

    private void look(Configuration now) {
        boolean dark = (now.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        // (the app may be light where the phone's dark: from here on it says which signs are seen on it)
        if (!looked) view.setDarkStatusBarIcons(!dark);
        looked = true;
        wire.look(dark);
    }
}
