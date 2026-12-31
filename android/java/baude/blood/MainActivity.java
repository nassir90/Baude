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
    private long left, started;
    private boolean away, looked;
    /** An assist that came while the phone was locked, or before the app was in front: said once it's in front. */
    private Boolean assisting;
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
            if (away) shell.speech.away();
            wire.tick();
            // (put away it goes on for as long as Android lets it: what ends meanwhile is told)
            clock.postDelayed(this, away ? 2000 : 500);
        }
    };

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        HeyMetaGone.forget(this);
        now = this;
        Fell.begin(this);
        if (android.os.Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        // (started by the assistant's card with the app not running: it comes up unseen, and goes behind as soon as it's running)
        unseen = state == null && getIntent().getBooleanExtra(UNSEEN, false);
        if (unseen) {
            setTranslucent(true);
            getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(0));
            getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE | android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE);
            overridePendingTransition(0, 0);
        }
        view = new BloodView(this);
        if (unseen) view.setAlpha(0);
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
                if (unseen) behind();
            }
            @Override public void onViewDetachedFromWindow(View v) { clock.removeCallbacks(tick); }
        });
        setContentView(view);
        // (a share that hadn't found its chat as Android ended the app is asked for again; anything else was seen to)
        pressed = state == null ? getIntent() : state.getParcelable("share");
        cold = pressed != null;
        wire.onShared(() -> share = null, () -> { share = null; moveTaskToBack(true); });
        ((android.net.ConnectivityManager)getSystemService(CONNECTIVITY_SERVICE)).registerDefaultNetworkCallback(net);
    }

    @Override protected void onStart() {
        super.onStart();
        away = false;
        FloatingCard.look();
        shell.films.away(false);
        shell.front(true);
        shell.updates.back();
        says("seen", "on", true);
        // (what it had open may have died unheard while it was out of sight, or been closed by Android)
        if (left != 0) wire.says("woke", new org.json.JSONObject());
        started = android.os.SystemClock.elapsedRealtime();
        if (assisting != null) { boolean brought = assisting; assisting = null; assist(brought); }
        clock.removeCallbacks(tick);
        clock.post(tick);
    }

    private static MainActivity now;
    /** Its first intent is still to be seen to: whatever it asks for, the app wasn't in front before. */
    private boolean cold;

    static boolean inFront() { return now != null && !now.away; }

    /** Running again though it's out of sight: its connections may have died unheard. False once Android has ended it. */
    static boolean wake() {
        if (now == null) return false;
        if (now.away) now.wire.says("woke", new org.json.JSONObject());
        return true;
    }

    /** Why an assist was asked for, in its intent: "power" (Android's own, which has none). */
    static final String WHY = "baude.blood.why";

    /** The one way in to Meta listening, for the power button and anything else on this phone that asks for it: Baude in front, over
     * whatever was, its shell open and its microphone on (views/voice/assist.blood). Again while that's so, it goes as it came. */
    static void assist(android.content.Context from, String why) {
        from.startActivity(new android.content.Intent(from, MainActivity.class).setAction(android.content.Intent.ACTION_ASSIST).putExtra(WHY, why)
            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    @Override protected void onStop() {
        away = true;
        left = android.os.SystemClock.elapsedRealtime();
        shell.speech.away();
        FloatingCard.look();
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
        // (back from Android's page where the digital assistant is chosen, which may not have stopped the app)
        if (on) shell.assistant();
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

    /** Android's assist (the power button held, the assist key, `cmd voiceinteraction show`, or `assist` above). On a locked phone it's
     * unlocked first, by Android's own way: nothing of Baude shows over the lock, and it isn't listened to before. Cancelled, it's as it was. */
    private void assisted(boolean brought) {
        android.app.KeyguardManager lock = getSystemService(android.app.KeyguardManager.class);
        if (lock == null || !lock.isKeyguardLocked()) { assist(brought); return; }
        lock.requestDismissKeyguard(this, new android.app.KeyguardManager.KeyguardDismissCallback() {
            @Override public void onDismissSucceeded() { assist(brought); }
            @Override public void onDismissCancelled() { if (brought) moveTaskToBack(true); }
            @Override public void onDismissError() { if (brought) moveTaskToBack(true); }
        });
    }

    private void assist(boolean brought) {
        // (the microphone's only for an app in front: once it's there)
        if (away) { assisting = brought; return; }
        // (unlocked just now, or the old kind of assistant: the microphone from here, as the assistant's session has it from the press)
        Early.start(this);
        try { wire.says("assist", new org.json.JSONObject().put("brought", brought)); } catch (org.json.JSONException never) { }
    }

    /** The assistant's card is over another app (Assistant.java): Meta listens with the app kept behind. False: the app isn't running
     * here, so there's nobody to tell. */
    static boolean carded() {
        if (now == null) return false;
        try { now.wire.says("assist", new org.json.JSONObject().put("brought", false).put("card", true)); } catch (org.json.JSONException never) { }
        return true;
    }

    private static final String UNSEEN = "baude.blood.unseen";
    private boolean unseen;

    /** The assistant's card is up and the app isn't running: it's started without being seen, to listen behind the app in front. */
    static void unseen(android.content.Context from) {
        from.startActivity(new android.content.Intent(from, MainActivity.class).putExtra(UNSEEN, true)
            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK | android.content.Intent.FLAG_ACTIVITY_NO_ANIMATION));
    }

    /** Running now: behind the app that's in front, as it would be had it been opened and left, and Meta listens. */
    private void behind() {
        unseen = false;
        moveTaskToBack(true);
        overridePendingTransition(0, 0);
        view.post(() -> {
            getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE | android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE);
            getWindow().setBackgroundDrawableResource(R.color.page);
            setTranslucent(false);
            view.setAlpha(1);
            if (Assistant.shows()) carded();
        });
    }

    /** The button held with the app in front: Meta's shell here, as the old kind of assistant had it. */
    static boolean here() {
        if (!inFront()) return false;
        now.assisted(false);
        return true;
    }

    /** What the power button brought up is left: the app that was in front before is again. */
    static void leave() { if (now != null && !now.away) now.moveTaskToBack(true); }

    /** What an earlier run told of and is up still: the app takes it back once it's seen, as if it had told of it itself. */
    private void stillUp() {
        org.json.JSONArray all = new org.json.JSONArray();
        try { for (Told.One n : Told.all(this)) all.put(new org.json.JSONObject().put("host", n.host).put("id", n.chat)); if (all.length() > 0) wire.says("told", new org.json.JSONObject().put("all", all)); }
        catch (org.json.JSONException never) { }
    }

    /** A notification was pressed: the app shows what it's about, once it's signed in. */
    private void opened(android.content.Intent with) {
        boolean first = cold;
        cold = false;
        if (Bots.isShare(with)) { share = with; shell.shared(with); return; }
        if (android.content.Intent.ACTION_ASSIST.equals(with.getAction())) {
            // (from Recents it's the app opened again, not the button held; brought: it isn't in front, behind the lock say, or wasn't a moment ago)
            if ((with.getFlags() & android.content.Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0)
                assisted(first || away || android.os.SystemClock.elapsedRealtime() - started < 1500);
            return;
        }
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
        shell.speech.close();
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
