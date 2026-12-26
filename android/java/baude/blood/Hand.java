package baude.blood;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.webkit.WebView;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** A Bot's mouse and keyboard over a page on the phone, as Android delivers those plugged into it: a page's scripts see a person's. x and y are the view's pixels. */
final class Hand {
    private static final long PRESS_MS = 40, CLICKS_MS = 90;
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Map<String, Integer> KEYS = new HashMap<>();
    private static final KeyCharacterMap BOARD = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD);
    private static Method actionButton;

    static {
        Object[] k = {"Enter", KeyEvent.KEYCODE_ENTER, "Tab", KeyEvent.KEYCODE_TAB, "Escape", KeyEvent.KEYCODE_ESCAPE, "Backspace", KeyEvent.KEYCODE_DEL, "Delete", KeyEvent.KEYCODE_FORWARD_DEL,
            "Space", KeyEvent.KEYCODE_SPACE, "Up", KeyEvent.KEYCODE_DPAD_UP, "Down", KeyEvent.KEYCODE_DPAD_DOWN, "Left", KeyEvent.KEYCODE_DPAD_LEFT, "Right", KeyEvent.KEYCODE_DPAD_RIGHT,
            "Home", KeyEvent.KEYCODE_MOVE_HOME, "End", KeyEvent.KEYCODE_MOVE_END, "PageUp", KeyEvent.KEYCODE_PAGE_UP, "PageDown", KeyEvent.KEYCODE_PAGE_DOWN};
        for (int i = 0; i < k.length; i += 2) KEYS.put((String) k[i], (Integer) k[i + 1]);
        for (int i = 1; i <= 12; i++) KEYS.put("F" + i, KeyEvent.KEYCODE_F1 + i - 1);
        try { actionButton = MotionEvent.class.getMethod("setActionButton", int.class); } catch (NoSuchMethodException e) { actionButton = null; }
    }

    private Hand() { }

    private static MotionEvent mouse(int action, float x, float y, int buttons, int meta, long down) {
        MotionEvent.PointerProperties p = new MotionEvent.PointerProperties();
        p.id = 0; p.toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords c = new MotionEvent.PointerCoords();
        c.x = x; c.y = y; c.pressure = buttons != 0 ? 1 : 0; c.size = 1;
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 1, new MotionEvent.PointerProperties[] {p}, new MotionEvent.PointerCoords[] {c}, meta, buttons, 1, 1, 0, 0, InputDevice.SOURCE_MOUSE, 0);
    }

    private static void send(View web, MotionEvent e, boolean generic) {
        if (generic) web.dispatchGenericMotionEvent(e); else web.dispatchTouchEvent(e);
        e.recycle();
    }

    /** Down or up of the pointer, and of the button: Chromium takes a page's mousedown and mouseup from the button's own. */
    private static void button(View web, float x, float y, int button, int meta, long at, boolean down) {
        int held = down ? button : 0;
        if (down) send(web, mouse(MotionEvent.ACTION_DOWN, x, y, held, meta, at), false);
        MotionEvent e = mouse(down ? MotionEvent.ACTION_BUTTON_PRESS : MotionEvent.ACTION_BUTTON_RELEASE, x, y, held, meta, at);
        try { if (actionButton != null) actionButton.invoke(e, button); } catch (ReflectiveOperationException without) { }
        send(web, e, true);
        if (!down) send(web, mouse(MotionEvent.ACTION_UP, x, y, 0, meta, at), false);
    }

    private static int meta(List<String> mods) {
        int m = 0;
        for (String k : mods) switch (k) {
            case "shift": m |= KeyEvent.META_SHIFT_ON | KeyEvent.META_SHIFT_LEFT_ON; break;
            // (⌘ is Control here, as on Linux)
            case "ctrl": case "cmd": m |= KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON; break;
            case "alt": m |= KeyEvent.META_ALT_ON | KeyEvent.META_ALT_LEFT_ON; break;
            default:
        }
        return m;
    }

    static void move(View web, float x, float y) { send(web, mouse(MotionEvent.ACTION_HOVER_MOVE, x, y, 0, 0, SystemClock.uptimeMillis()), true); }

    static void click(View web, float x, float y, String which, int count, List<String> mods, Runnable done) {
        int b = which.equals("right") ? MotionEvent.BUTTON_SECONDARY : which.equals("middle") ? MotionEvent.BUTTON_TERTIARY : MotionEvent.BUTTON_PRIMARY;
        move(web, x, y);
        press(web, x, y, b, Math.max(1, Math.min(3, count)), meta(mods), done);
    }

    private static void press(View web, float x, float y, int b, int left, int meta, Runnable done) {
        long at = SystemClock.uptimeMillis();
        button(web, x, y, b, meta, at, true);
        MAIN.postDelayed(() -> {
            button(web, x, y, b, meta, at, false);
            if (left > 1) MAIN.postDelayed(() -> press(web, x, y, b, left - 1, meta, done), CLICKS_MS); else done.run();
        }, PRESS_MS);
    }

    /** Pressed at the first point, moved along the rest in steps of about ten pixels, let go at the last. */
    static void drag(View web, List<float[]> path, Runnable done) {
        long at = SystemClock.uptimeMillis();
        float[] first = path.get(0), last = path.get(path.size() - 1);
        move(web, first[0], first[1]);
        button(web, first[0], first[1], MotionEvent.BUTTON_PRIMARY, 0, at, true);
        List<float[]> to = new ArrayList<>();
        for (int j = 1; j < path.size(); j++) {
            float[] a = path.get(j - 1), b = path.get(j);
            int n = Math.max(1, Math.min(60, (int) Math.round(Math.hypot(b[0] - a[0], b[1] - a[1]) / 10)));
            for (int i = 1; i <= n; i++) to.add(new float[] {a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n});
        }
        int[] i = {0};
        MAIN.postDelayed(new Runnable() {
            @Override public void run() {
                if (i[0] >= to.size()) { button(web, last[0], last[1], MotionEvent.BUTTON_PRIMARY, 0, at, false); done.run(); return; }
                float[] p = to.get(i[0]++);
                send(web, mouse(MotionEvent.ACTION_MOVE, p[0], p[1], MotionEvent.BUTTON_PRIMARY, 0, at), false);
                MAIN.postDelayed(this, 12);
            }
        }, 30);
    }

    /** The wheel turned: dx and dy are the page's pixels, k of the view's each. */
    static void wheel(View web, float x, float y, int dx, int dy, float k) {
        ViewConfiguration v = ViewConfiguration.get(web.getContext());
        move(web, x, y);
        long now = SystemClock.uptimeMillis();
        MotionEvent.PointerProperties p = new MotionEvent.PointerProperties();
        p.id = 0; p.toolType = MotionEvent.TOOL_TYPE_MOUSE;
        MotionEvent.PointerCoords c = new MotionEvent.PointerCoords();
        c.x = x; c.y = y;
        c.setAxisValue(MotionEvent.AXIS_VSCROLL, -dy * k / v.getScaledVerticalScrollFactor());
        c.setAxisValue(MotionEvent.AXIS_HSCROLL, dx * k / v.getScaledHorizontalScrollFactor());
        send(web, MotionEvent.obtain(now, now, MotionEvent.ACTION_SCROLL, 1, new MotionEvent.PointerProperties[] {p}, new MotionEvent.PointerCoords[] {c}, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_MOUSE, 0), true);
    }

    private static void key(View web, int code, int meta) {
        long now = SystemClock.uptimeMillis();
        for (int action : new int[] {KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP})
            web.dispatchKeyEvent(new KeyEvent(now, SystemClock.uptimeMillis(), action, code, 0, meta, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, KeyEvent.FLAG_FROM_SYSTEM, InputDevice.SOURCE_KEYBOARD));
    }

    /** A key by its name, or a character's. */
    static void key(View web, String k, List<String> mods) {
        web.requestFocus();
        int m = meta(mods);
        Integer named = KEYS.get(k);
        if (named != null) { key(web, named, m); return; }
        if (k.length() == 1) {
            KeyEvent[] of = BOARD.getEvents(k.toLowerCase(Locale.ROOT).toCharArray());
            if (of != null) for (KeyEvent e : of) if (e.getAction() == KeyEvent.ACTION_DOWN && !KeyEvent.isModifierKey(e.getKeyCode())) {
                key(web, e.getKeyCode(), m | (Character.isUpperCase(k.charAt(0)) ? KeyEvent.META_SHIFT_ON : 0));
                return;
            }
        }
        throw new IllegalArgumentException("no key " + k + ": Enter, Tab, Escape, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, PageDown, F1 to F12, or a character");
    }

    /** A character as a keyboard types it: false if no key makes it. */
    static boolean type(View web, char ch) {
        web.requestFocus();
        KeyEvent[] of = BOARD.getEvents(new char[] {ch});
        if (of == null) return false;
        for (KeyEvent e : of) web.dispatchKeyEvent(new KeyEvent(e.getDownTime(), SystemClock.uptimeMillis(), e.getAction(), e.getKeyCode(), 0, e.getMetaState(), KeyCharacterMap.VIRTUAL_KEYBOARD, 0, KeyEvent.FLAG_FROM_SYSTEM, InputDevice.SOURCE_KEYBOARD));
        return true;
    }

    /** What the page shows of x, y, w by h, as a picture of `outW` by `outH`: its own drawing, so the pointer over it isn't in it. */
    static Bitmap picture(WebView web, double x, double y, double w, double h, int outW, int outH) {
        Bitmap b = Bitmap.createBitmap(outW, outH, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(b);
        c.drawColor(Color.WHITE);
        c.scale((float) (outW / w), (float) (outH / h));
        c.translate((float) (-x - web.getScrollX()), (float) (-y - web.getScrollY()));
        web.draw(c);
        return b;
    }
}
