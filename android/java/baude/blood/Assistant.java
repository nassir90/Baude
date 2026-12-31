package baude.blood;

import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.service.voice.VoiceInteractionService;
import android.service.voice.VoiceInteractionSession;
import android.service.voice.VoiceInteractionSessionService;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.widget.FrameLayout;
import org.json.JSONObject;

/** Baude as the phone's digital assistant (chosen in Android's settings). Android keeps this bound while it's chosen, so the app is
 * ready when the power button is held. The press shows a session: the voice card over whatever app is in front (AssistCard), hearing
 * from the press (Early); Baude itself comes up only when the card is pressed, or Meta shows something. */
public final class Assistant extends VoiceInteractionService {
    private static Assistant me;

    @Override public void onReady() {
        super.onReady();
        me = this;
        android.util.Log.i("BaudeAssist", "assistant ready");
    }

    /** What Android binds to show the assistant. */
    public static final class Sessions extends VoiceInteractionSessionService {
        @Override public VoiceInteractionSession onNewSession(Bundle args) { return new Session(this); }
    }

    /** The one that's showing: Baude's card words go to it (Speech, {do: "card"}). */
    private static Session showing;

    /** The card's up: Baude may listen though it isn't in front. */
    static boolean shows() { return showing != null; }

    private static int shots;
    /** Android gave none (its Use screenshot is off): Baude says so in its own words. */
    static final String NO_PICTURE = "no picture";

    /** The card's screenshot: what Android pictured of the app in front as the button was held (it gives the assistant one then, the card
     * not on it; Settings' Use screenshot off, none), kept as a file, its path the answer. False: no card's up. */
    static boolean shot(Context in, String tag, Wire wire) {
        Session s = showing;
        if (s == null) return false;
        android.graphics.Bitmap screen = s.screen;
        if (screen == null) { wire.refuse(tag, NO_PICTURE); return true; }
        try {
            java.io.File dir = new java.io.File(in.getCacheDir(), "shots");
            dir.mkdirs();
            java.io.File f = new java.io.File(dir, "screen-" + System.currentTimeMillis() + "-" + (++shots) + ".png");
            try (java.io.FileOutputStream out = new java.io.FileOutputStream(f)) { screen.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out); }
            wire.answer(tag, new JSONObject().put("files", new org.json.JSONArray().put(f.getPath())));
            android.util.Log.i("BaudeAssist", "screenshot kept for Meta");
        } catch (java.io.IOException | org.json.JSONException e) { wire.refuse(tag, String.valueOf(e.getMessage())); }
        return true;
    }

    /** What's on the card, said by Baude (views/voice/card.blood); off: it goes. */
    static void card(Context in, JSONObject said) {
        Session s = showing;
        // (Baude listens behind another app with no assistant's card up: its own card is over that app)
        FloatingCard.said(in.getApplicationContext(), s == null ? said : null);
        if (s == null) return;
        // (kept only from this card, which is always Meta's: it's what's shown at the next press, on a locked phone too)
        if (said.optBoolean("on")) AssistCard.keep(in, said);
        if (said.optBoolean("on")) s.card.show(said); else s.hide();
    }

    /** Baude itself, over the app that was in front, with the call going on: the card goes. */
    static void up() {
        Session s = showing;
        if (s == null) return;
        // (its own task, as from the launcher: not an assistant's activity, which Android keeps apart)
        s.getContext().startActivity(new Intent(s.getContext(), MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT));
        showing = null;
        s.hide();
    }

    /** Waiting for the phone to be unlocked, after the button was held on it. */
    static final class Unlock extends android.content.BroadcastReceiver {
        private static Unlock waiting;
        private static Context in;

        private static final android.os.Handler main = new android.os.Handler(android.os.Looper.getMainLooper());
        private static long since;

        static void waits(Context app) {
            if (waiting != null) return;
            waiting = new Unlock();
            in = app;
            since = android.os.SystemClock.elapsedRealtime();
            app.registerReceiver(waiting, new android.content.IntentFilter(Intent.ACTION_USER_PRESENT), Context.RECEIVER_NOT_EXPORTED);
            main.postDelayed(Unlock::look, 500);
        }

        /** (USER_PRESENT doesn't always come: the lock's looked at too, till the microphone would let go anyway) */
        private static void look() {
            if (waiting == null) return;
            android.app.KeyguardManager lock = in.getSystemService(android.app.KeyguardManager.class);
            if (lock != null && !lock.isKeyguardLocked()) { waiting.onReceive(in, null); return; }
            if (android.os.SystemClock.elapsedRealtime() - since > Early.LOCKED_MS) { forget(); return; }
            main.postDelayed(Unlock::look, 500);
        }

        static void forget() {
            if (waiting == null) return;
            try { in.unregisterReceiver(waiting); } catch (IllegalArgumentException gone) { }
            waiting = null;
        }

        @Override public void onReceive(Context c, Intent i) {
            if (waiting == null) return;
            forget();
            android.util.Log.i("BaudeAssist", "unlocked");
            Session s = showing;
            if (s != null) { s.whole(); s.card.show(AssistCard.last(s.getContext())); s.listens(); }
            else if (me != null) me.showSession(new Bundle(), 0);
        }
    }

    static final class Session extends VoiceInteractionSession {
        AssistCard card;

        Session(Context in) { super(in); }

        @Override public View onCreateContentView() {
            FrameLayout all = new FrameLayout(getContext());
            card = new AssistCard(getContext());
            float dp = getContext().getResources().getDisplayMetrics().density;
            FrameLayout.LayoutParams at = new FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
            at.bottomMargin = Math.round(72 * dp);
            card.setElevation(12 * dp);
            all.addView(card, at);
            // (a tap anywhere but on the card closes it, and the app behind is as it was)
            all.setOnTouchListener((v, e) -> { if (e.getActionMasked() == MotionEvent.ACTION_UP) close(); return true; });
            card.onPress(what -> {
                if (what.isEmpty()) return;
                if (what.equals("open")) { open(); return; }
                if (what.equals("end")) { close(); return; }
                Speech.cardPressed(what);
            });
            return all;
        }

        @Override public void onShow(Bundle args, int flags) {
            super.onShow(args, flags);
            android.util.Log.i("BaudeAssist", "session shown " + flags);
            screen = null;
            // (held again with the card up: it goes, and the app in front is as it was)
            if (showing == this) { close(); return; }
            // (Baude's in front: its own Meta shell, as before, with no card over it)
            if (MainActivity.here()) { hide(); return; }
            // (not yet allowed the microphone: Baude itself, where Android asks)
            if (getContext().checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                hide();
                MainActivity.assist(getContext(), "power");
                return;
            }
            showing = this;
            android.app.KeyguardManager lock = getContext().getSystemService(android.app.KeyguardManager.class);
            if (lock != null && lock.isKeyguardLocked()) { locked(); return; }
            whole();
            card.show(AssistCard.last(getContext()));
            // (the microphone at once, so what's said while Baude comes up is heard)
            Early.start(getContext());
            listens();
        }

        private void listens() { if (!MainActivity.carded()) MainActivity.unseen(getContext()); }

        /** Held on a locked phone: the card says to unlock it, with nothing of any chat on it, and nothing goes to Meta till then;
         * what's said meanwhile is kept by the microphone, and heard once it's unlocked. Unlocking may take the card away: it's shown
         * again then, and Meta listens. Closed meanwhile (Back, ×), nothing comes of it. */
        private void locked() {
            try { card.show(AssistCard.last(getContext()).put("status", AssistCard.last(getContext()).optString("locked")).put("behind_lock", true)); }
            catch (org.json.JSONException never) { }
            Early.start(getContext(), Early.LOCKED_MS);
            Unlock.waits(getContext().getApplicationContext());
            android.util.Log.i("BaudeAssist", "card over the lock" + (AssistCard.last(getContext()).optString("locked").isEmpty() ? "" : ", saying to unlock"));
            // (only the card's own room, taking no keys: the lock's PIN, pattern or swipe is the phone's, beside it)
            android.view.Window w = getWindow().getWindow();
            if (w != null) {
                w.addFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL);
                w.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.WRAP_CONTENT);
                w.setGravity(Gravity.BOTTOM);
            }
        }

        /** As it is unlocked: all the screen's, a tap outside the card closing it. */
        void whole() {
            android.view.Window w = getWindow().getWindow();
            if (w == null) return;
            w.clearFlags(android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL);
            w.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.MATCH_PARENT);
        }

        /** What was in front as the button was held. */
        android.graphics.Bitmap screen;

        @Override public void onHandleScreenshot(android.graphics.Bitmap screen) { this.screen = screen; }

        @Override public void onHide() {
            super.onHide();
            if (showing == this) showing = null;
        }

        @Override public void onBackPressed() { close(); }

        /** Back, a tap outside, the card's ×, or the button held again: listening stops, and the card goes. */
        void close() {
            Unlock.forget();
            Early.stop();
            Speech.cardPressed("end");
            hide();
        }

        /** The card pressed: Baude itself, where Meta is. */
        void open() { Speech.cardPressed("open"); }
    }
}
