package baude.blood;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.provider.Settings;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import org.json.JSONObject;

/** The voice card over whatever app is in front while Baude listens behind it, as desktop/native/card.m is on a Mac: pause, end and send,
 * a tap opens Baude at that chat, and it's dragged where it's wanted and is there the next time. Android allows it on a page of its own
 * (display over other apps); without that there's only the notification (VoiceService). All of it on the main thread. */
final class FloatingCard {
    private static Context app;
    private static JSONObject said;
    private static AssistCard card;
    private static WindowManager.LayoutParams at;
    private static int fromX, fromY;

    /** What Baude says is on it; off, or null: it goes. */
    static void said(Context in, JSONObject d) {
        app = in;
        said = d != null && d.optBoolean("on") ? d : null;
        look();
    }

    /** Baude came in front, or went behind. */
    static void look() {
        if (app == null) return;
        if (said == null || MainActivity.inFront() || Assistant.shows() || !Settings.canDrawOverlays(app)) { gone(); return; }
        if (card != null) { card.show(said); keepIn(); return; }
        // (in the display's own context: a card made in the app's isn't grown as the display is)
        AssistCard c = new AssistCard(app);
        float dp = app.getResources().getDisplayMetrics().density;
        c.show(said);
        c.onPress(what -> {
            if (what.isEmpty()) return;
            if (what.equals("open")) app.startActivity(new Intent(app, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT));
            Speech.cardPressed(what);
        });
        c.onDrag(FloatingCard::drag);
        at = new WindowManager.LayoutParams(WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN | WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS, PixelFormat.TRANSLUCENT);
        at.gravity = Gravity.TOP | Gravity.LEFT;
        at.setTitle("Baude voice card");
        SharedPreferences kept = app.getSharedPreferences("card", Context.MODE_PRIVATE);
        Rect room = room();
        c.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED);
        at.x = kept.getInt("x", room.centerX() - c.getMeasuredWidth() / 2);
        at.y = kept.getInt("y", room.bottom - c.getMeasuredHeight() - Math.round(72 * dp));
        c.setElevation(12 * dp);
        card = c;
        clamp();
        fromX = at.x;
        fromY = at.y;
        try { app.getSystemService(WindowManager.class).addView(c, at); }
        catch (RuntimeException refused) { card = null; android.util.Log.w("BaudeVoice", "no card over other apps: " + refused.getMessage()); }
    }

    private static void gone() {
        if (card == null) return;
        try { app.getSystemService(WindowManager.class).removeView(card); } catch (RuntimeException already) { }
        card = null;
    }

    /** The screen, without its bars. */
    private static Rect room() {
        if (android.os.Build.VERSION.SDK_INT < 30) {
            android.graphics.Point size = new android.graphics.Point();
            app.getSystemService(WindowManager.class).getDefaultDisplay().getSize(size);
            return new Rect(0, 0, size.x, size.y);
        }
        android.view.WindowMetrics m = app.getSystemService(WindowManager.class).getMaximumWindowMetrics();
        Rect r = new Rect(m.getBounds());
        android.graphics.Insets bars = m.getWindowInsets().getInsetsIgnoringVisibility(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
        r.left += bars.left; r.top += bars.top; r.right -= bars.right; r.bottom -= bars.bottom;
        return r;
    }

    private static void clamp() {
        Rect r = room();
        card.measure(View.MeasureSpec.UNSPECIFIED, View.MeasureSpec.UNSPECIFIED);
        at.x = Math.max(r.left, Math.min(at.x, r.right - card.getMeasuredWidth()));
        at.y = Math.max(r.top, Math.min(at.y, r.bottom - card.getMeasuredHeight()));
    }

    /** Its words came or went: it's all on the screen still. */
    private static void keepIn() {
        int x = at.x, y = at.y;
        clamp();
        if (x != at.x || y != at.y) place();
    }

    private static void place() { try { app.getSystemService(WindowManager.class).updateViewLayout(card, at); } catch (RuntimeException gone) { } }

    private static void drag(float dx, float dy, boolean done) {
        if (card == null) return;
        at.x = fromX + Math.round(dx);
        at.y = fromY + Math.round(dy);
        clamp();
        place();
        if (!done) return;
        fromX = at.x;
        fromY = at.y;
        app.getSharedPreferences("card", Context.MODE_PRIVATE).edit().putInt("x", at.x).putInt("y", at.y).apply();
    }
}
