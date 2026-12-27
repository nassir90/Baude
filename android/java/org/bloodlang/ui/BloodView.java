package org.bloodlang.ui;

import android.content.Context;
import android.graphics.Insets;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Parcelable;
import android.util.TypedValue;
import android.view.Choreographer;
import android.view.DisplayCutout;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.ViewConfiguration;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.view.WindowInsetsController;
import android.widget.FrameLayout;

import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/** Load the application's Blood library before constructing this view. */
public final class BloodView extends FrameLayout implements SurfaceHolder.Callback {
    private static native int edge(float[] bounds, float amount);
    static native void scrollFrame(long[] frame, int at);
    static native int scrollTimes(long token, long[] times);
    private final FrameHints hints = new FrameHints();
    private final Scroll scroll = new Scroll(this);
    private static native long open(Context context, byte[] state);
    private static native android.graphics.Typeface typeface(long token, int face);
    private static native void close(long token);
    private static native String windowIssue(long token);
    private static native boolean window(long token, Surface surface, int w, int h, float scale);
    private static native int event(long token, int kind, int mods, int a, int b, long ns, byte[] text, boolean[] surface, boolean reduced);
    final BloodEditor editor;
    private static native byte[] readerState(long token);
    private static native byte[] editorState(long token);
    private static native byte[] save(long token);
    private static native byte[] appOut(long token);
    private static native long prepareLine(byte[] data);
    private static native boolean lendOlder(long token, long id);
    private static native void parseOlder(long id);
    private static native void discardLine(long id);

    /** Baude: takes what the app asks for, on the app thread. */
    public interface Outbox { void take(byte[] message); }
    private volatile Outbox outbox;
    public void setOutbox(Outbox to) { outbox = to; }
    private void carry() {
        Outbox to = outbox;
        if (to == null || token == 0) return;
        for (byte[] m; (m = appOut(token)) != null; ) Retired.carry(to, m);
    }

    private static final int TICK = 1, RESIZE = 2, MOVE = 3, DOWN = 4, UP = 5, SCROLL = 6;
    private static final int BLUR = 12, FOCUS = 13;
    private static final int TEXT = 8, EDGES = 257, PINCH = 259;
    private static final int FRAME = 1, SNAPSHOT = 4, DRAGGING = 16, BACK = 32, CAPTURE = 64, HOLDS = 128;
    // Bit 6 is capture on DOWN, a request to prepare rows only on TICK.
    private static final int REQ_AHEAD = 64, AHEAD = 267;
    private static final int RIGHT = 1 << 16;
    private static final int BEGAN = 2, CHANGED = 3, ENDED = 5, CANCELLED = 6;
    private static final int PRECISE = 1 << 22;
    private final Choreographer clock = Choreographer.getInstance();
    private final ViewConfiguration config;
    private final Glide fling = new Glide();
    private volatile Handler worker;
    // A native Blood frame can exceed the default Android thread stack (1 MiB).
    private static final class RenderThread extends Thread {
        private Looper loop;

        RenderThread() { super(null, null, "BloodView", 8L << 20); }

        @Override public void run() {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_DISPLAY);
            Looper.prepare();
            synchronized (this) {
                loop = Looper.myLooper();
                notifyAll();
            }
            Looper.loop();
        }

        synchronized Looper getLooper() {
            boolean interrupted = false;
            while (loop == null && isAlive()) {
                try { wait(); }
                catch (InterruptedException e) { interrupted = true; }
            }
            if (interrupted) Thread.currentThread().interrupt();
            return loop;
        }
    }

    private RenderThread thread;
    private final Handler main = new Handler(android.os.Looper.getMainLooper());
    private volatile byte[] restored;
    // One gate per Surface. Only the render thread starts GPU work.
    private static final int LIVE = 0, BUSY = 1;
    private boolean[] surfaceLive;
    private volatile float density;
    private volatile boolean visible, ready;
    private volatile boolean reduced;
    private boolean scheduled, inFlight, pending;
    private Boolean darkIcons;
    private WindowInsets edges;
    private int animations;
    // Only accessed by the render thread, including during save and detach.
    private long token;
    private boolean configured, dragging;

    public BloodView(Context context) {
        super(context);
        config = ViewConfiguration.get(context);
        canvas = new SurfaceView(context);
        canvas.getHolder().addCallback(this);
        cover(true);
        addView(canvas, LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT);
        reader = new BloodAccessibility(this);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_YES);
        canvas.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        editor = new BloodEditor(this);
        editor.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        addView(editor, 1, 1);
        for (int i = 0; i < 2; i++) addView(grips[i] = new Grip(i == 0), grip(), grip());
        setFocusableInTouchMode(true);
        if (Build.VERSION.SDK_INT >= 30) observeAnimations();
    }

    private void observeAnimations() {
        setWindowInsetsAnimationCallback(new WindowInsetsAnimation.Callback(
                WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            @Override public void onPrepare(WindowInsetsAnimation animation) {
                animations++;
            }
            @Override public WindowInsets onProgress(WindowInsets current, List<WindowInsetsAnimation> running) {
                updateEdges(current);
                return current;
            }
            @Override public void onEnd(WindowInsetsAnimation animation) {
                if (--animations == 0) updateEdges(getRootWindowInsets());
            }
        });
    }

    @Override protected void onAttachedToWindow() {
        super.onAttachedToWindow();
        if (thread == null) {
            thread = new RenderThread();
            thread.start();
        }
        Handler owner = new Handler(thread.getLooper());
        owner.post(() -> token = open(getContext(), restored));
        worker = owner;
        incoming = inbox(owner);
        reduced = !android.animation.ValueAnimator.areAnimatorsEnabled();
        lastFontScale = 0;
        reportTextScale();
        reader.attach();
        if (getRootView().findFocus() == null) requestFocus();
        applyIcons();
        requestApplyInsets();
    }

    @Override public void surfaceCreated(SurfaceHolder holder) {
        surfaceLive = new boolean[] { true, false };
    }

    private volatile int windowChange;
    private int losses;
    private android.widget.TextView failure;

    private void explain(String reason) {
        ready = false;
        if (failure == null) {
            failure = new android.widget.TextView(getContext());
            failure.setGravity(android.view.Gravity.CENTER);
            failure.setPadding(48, 48, 48, 48);
            failure.setTextSize(18);
            failure.setBackgroundColor(0xff17191d);
            failure.setTextColor(0xffffffff);
            addView(failure, LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT);
        }
        failure.setText(reason + "\n\nTry reopening the app.");
        failure.setVisibility(VISIBLE);
    }

    @Override public void surfaceChanged(SurfaceHolder holder, int format, int w, int h) {
        losses = 0;
        if (failure != null) failure.setVisibility(GONE);
        configureWindow(holder, w, h, 0);
    }

    private void configureWindow(SurfaceHolder holder, int w, int h, int attempt) {
        int change = ++windowChange;
        // (everything's a fifth larger than on a screen that's nearer: the Kotlin app's BASE_SCALE)
        density = getResources().getDisplayMetrics().density * 1.2f;
        float d = density;
        Surface surface = holder.getSurface();
        boolean[] live = surfaceLive;
        Handler owner = worker;
        ready = true;
        owner.post(() -> {
            cancelTouch(System.nanoTime());
            synchronized (live) {
                if (!live[LIVE]) return;
                live[BUSY] = true;
            }
            try {
                configured = window(token, surface, w, h, d);
            } finally {
                finishGpuWork(live);
            }
            if (!configured) {
                String why = windowIssue(token);
                // A newer resize may already have succeeded on this very Surface.
                main.post(() -> {
                    if (worker != owner || change != windowChange) return;
                    ready = false;
                    if (attempt < 3) main.postDelayed(() -> {
                        if (worker == owner && change == windowChange && surface.isValid())
                            configureWindow(holder, w, h, attempt + 1);
                    }, 100L << attempt);
                    else explain(why);
                });
                return;
            }
            event(token, RESIZE, 0, Math.round(16 * w / d), Math.round(16 * h / d), System.nanoTime(), null, null, reduced);
        });
        accessChanged();
        edges = null;
        updateEdges(getRootWindowInsets());
        requestFrame();
    }

    private static void finishGpuWork(boolean[] live) {
        synchronized (live) {
            live[BUSY] = false;
            live.notifyAll();
        }
    }

    // Prevent new work, then give an in-flight call a bounded time to finish.
    // The worker retains its ANativeWindow and renderer until that call returns.
    @Override public void surfaceDestroyed(SurfaceHolder holder) {
        ++windowChange;
        ready = false;
        stopFrames();
        synchronized (surfaceLive) {
            surfaceLive[LIVE] = false;
            long end = android.os.SystemClock.uptimeMillis() + 400;
            while (surfaceLive[BUSY]) {
                long remaining = end - android.os.SystemClock.uptimeMillis();
                if (remaining <= 0) break;
                try {
                    surfaceLive.wait(remaining);
                } catch (InterruptedException interrupted) {
                    Thread.currentThread().interrupt();
                    break;
                }
            }
        }
        cover(true);
        if (worker == null) return;
        worker.post(() -> {
            window(token, null, 0, 0, 0);
            configured = false;
        });
    }

    /** A surface nothing was drawn on yet is black: till then the window's own ground is over it. */
    private boolean covered;
    private void cover(boolean on) {
        covered = on;
        TypedValue ground = new TypedValue();
        if (on && getContext().getTheme().resolveAttribute(android.R.attr.windowBackground, ground, true) && ground.type >= TypedValue.TYPE_FIRST_COLOR_INT && ground.type <= TypedValue.TYPE_LAST_COLOR_INT) canvas.setBackgroundColor(ground.data);
        else canvas.setBackground(null);
    }

    private void snapshot() {
        if (token != 0) restored = save(token);
    }

    @Override protected Parcelable onSaveInstanceState() {
        if (worker != null) {
            CountDownLatch saved = new CountDownLatch(1);
            worker.post(() -> {
                snapshot();
                saved.countDown();
            });
            // (Baude: a busy app is waited for: with an older one, or none, it would open again somewhere else than it was left)
            try {
                saved.await(700, TimeUnit.MILLISECONDS);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
            }
        }
        Bundle state = new Bundle();
        state.putParcelable("view", super.onSaveInstanceState());
        state.putByteArray("snapshot", restored);
        return state;
    }

    @Override protected void onRestoreInstanceState(Parcelable parcel) {
        Bundle state = (Bundle)parcel;
        restored = state.getByteArray("snapshot");
        super.onRestoreInstanceState(state.getParcelable("view"));
    }

    @Override protected void onDetachedFromWindow() {
        canGoBack = backDown = false;
        updateBack();
        stopFrames();
        Handler owner = worker;
        WireQueue old = incoming;
        incoming = null;
        old.close();
        worker = null;
        owner.post(() -> {
            snapshot();
            if (token != 0) close(token);
            token = 0;
            requestedBack = false;
            main.post(() -> {
                // A quick reattach queues open behind close on this same thread.
                if (worker == null && thread == owner.getLooper().getThread()) {
                    thread.getLooper().quitSafely();
                    thread = null;
                }
            });
        });
        reader.detach();
        pendingKeys.clear();
        changingFocus = false;
        ready = visible = inFlight = false;
        super.onDetachedFromWindow();
    }

    @Override public void onVisibilityAggregated(boolean shown) {
        super.onVisibilityAggregated(shown);
        visible = shown;
        updateBack();
        if (shown) requestFrame();
        else stopFrames();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) {
            reduced = !android.animation.ValueAnimator.areAnimatorsEnabled();
            applyIcons();
        } else stopTouch();
        send(focused ? FOCUS : BLUR, 0, 0, 0, System.nanoTime(), null);
    }

    /** Set the status bar foreground without changing the navigation bar or Activity callbacks. */
    public void setDarkStatusBarIcons(boolean dark) {
        darkIcons = dark;
        applyIcons();
    }

    private void applyIcons() {
        if (darkIcons == null) return;
        if (Build.VERSION.SDK_INT < 30) {
            int appearance = getSystemUiVisibility();
            setSystemUiVisibility(darkIcons ? appearance | SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
                    : appearance & ~SYSTEM_UI_FLAG_LIGHT_STATUS_BAR);
            return;
        }
        WindowInsetsController controller = getWindowInsetsController();
        if (controller == null) return;
        int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS;
        controller.setSystemBarsAppearance(darkIcons ? mask : 0, mask);
    }

    @Override public WindowInsets onApplyWindowInsets(WindowInsets current) {
        if (animations == 0) updateEdges(current);
        return current;
    }

    private static final int TEXT_SCALE = 266;
    private int lastFontScale;

    private void reportTextScale() {
        android.util.DisplayMetrics metrics = getResources().getDisplayMetrics();
        int scale = Math.round(getResources().getConfiguration().fontScale * 1000);
        if (scale == lastFontScale) return;
        lastFontScale = scale;
        ByteBuffer table = ByteBuffer.allocate(101 * 4).order(ByteOrder.LITTLE_ENDIAN);
        for (int sp = 0; sp <= 100; sp++) {
            float pixels = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, sp, metrics);
            table.putFloat(pixels / metrics.density);
        }
        send(TEXT_SCALE, 0, scale, 0, System.nanoTime(), table.array());
    }

    @Override protected void onConfigurationChanged(android.content.res.Configuration config) {
        super.onConfigurationChanged(config);
        if (worker != null) reportTextScale();
    }

    private void updateEdges(WindowInsets current) {
        if (!ready || current == null || current.equals(edges)) return;
        edges = current;
        ByteBuffer data = ByteBuffer.allocate(64).order(ByteOrder.LITTLE_ENDIAN);
        if (Build.VERSION.SDK_INT >= 30) putEdges(data, current);
        else putLegacyEdges(data, current);
        int fontScale = Math.round(getResources().getConfiguration().fontScale * 1000);
        send(EDGES, 0, fontScale, 0, System.nanoTime(), data.array());
    }

    private void putLegacyEdges(ByteBuffer data, WindowInsets current) {
        data.position(4);
        data.putInt(dp(current.getStableInsetTop()));
        data.position(16);
        data.putInt(dp(current.getStableInsetLeft())).putInt(0)
                .putInt(dp(current.getStableInsetRight())).putInt(dp(current.getStableInsetBottom()));
        DisplayCutout cutout = current.getDisplayCutout();
        if (cutout != null) {
            data.putInt(dp(cutout.getSafeInsetLeft())).putInt(dp(cutout.getSafeInsetTop()))
                    .putInt(dp(cutout.getSafeInsetRight())).putInt(dp(cutout.getSafeInsetBottom()));
        }
        if (current.getSystemWindowInsetBottom() > current.getStableInsetBottom())
            data.putInt(60, dp(current.getSystemWindowInsetBottom()));
    }

    private void putEdges(ByteBuffer data, WindowInsets current) {
        put(data, current.getInsets(WindowInsets.Type.statusBars()));
        put(data, current.getInsets(WindowInsets.Type.navigationBars()));
        put(data, current.getInsets(WindowInsets.Type.displayCutout()));
        put(data, current.getInsets(WindowInsets.Type.ime()));
    }

    private void put(ByteBuffer data, Insets insets) {
        data.putInt(dp(insets.left)).putInt(dp(insets.top)).putInt(dp(insets.right)).putInt(dp(insets.bottom));
    }

    private final BloodAccessibility reader;

    void accessChanged() {
        if (ready) send(263, 0, reader.enabled ? 1 : 0, 0, System.nanoTime(), null);
    }

    void accessAction(int action, long key, String text) {
        byte[] payload = text == null ? null : text.getBytes(java.nio.charset.StandardCharsets.UTF_8);
        send(action <= 2 ? 17 : 264, action, (int)key, (int)(key >>> 32), System.nanoTime(), payload);
    }

    @Override public android.view.accessibility.AccessibilityNodeProvider getAccessibilityNodeProvider() {
        return reader != null && reader.enabled ? reader : null;
    }

    @Override public boolean dispatchHoverEvent(MotionEvent event) {
        if (reader.enabled && reader.explore(event)) return true;
        return super.dispatchHoverEvent(event);
    }

    void editorEvent(int kind, int a, int b, byte[] data) {
        send(kind, 0, a, b, System.nanoTime(), data);
    }

    // Tab changes Blood's focus on the render thread. Hold subsequent keys until
    // a frame that includes the Tab installs the new Editable on this thread.
    private final ArrayDeque<KeyEvent> pendingKeys = new ArrayDeque<>();
    private boolean changingFocus;

    void tab(boolean reverse) {
        navigate(reverse ? 2 : 0, System.nanoTime());
    }

    private void navigate(int mods, long time) {
        changingFocus = true;
        send(7, mods, 9, KeyEvent.KEYCODE_TAB, time, null);
        requestFrame();
    }

    private void resumeKeys() {
        changingFocus = false;
        while (!changingFocus && !pendingKeys.isEmpty()) dispatchKeyEvent(pendingKeys.removeFirst());
    }

    private boolean canGoBack;
    private boolean requestedBack;
    private boolean backDown;
    private android.window.OnBackInvokedCallback backCallback;

    private void back() {
        long time = System.nanoTime();
        send(MOVE, 0, -16, -16, time, null);
        send(7, 0, 27, KeyEvent.KEYCODE_BACK, time, null);
        send(18, 0, 27, KeyEvent.KEYCODE_BACK, time, null);
    }

    private void updateBack() {
        if (Build.VERSION.SDK_INT < 33) return;
        android.window.OnBackInvokedDispatcher dispatcher = findOnBackInvokedDispatcher();
        if (dispatcher == null) return;
        if (canGoBack && visible) {
            if (backCallback != null) return;
            backCallback = this::back;
            dispatcher.registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, backCallback);
        } else if (backCallback != null) {
            dispatcher.unregisterOnBackInvokedCallback(backCallback);
            backCallback = null;
        }
    }

    @Override public boolean dispatchKeyEventPreIme(KeyEvent e) {
        // Keep physical keys out of the old input connection while Tab changes fields.
        if (changingFocus && e.getKeyCode() != KeyEvent.KEYCODE_BACK) {
            return dispatchKeyEvent(e);
        }
        return super.dispatchKeyEventPreIme(e);
    }

    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        if (e.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            if (e.getAction() == KeyEvent.ACTION_DOWN && e.getRepeatCount() == 0) {
                backDown = canGoBack;
            }
            if (!backDown) return super.dispatchKeyEvent(e);
            if (e.getAction() == KeyEvent.ACTION_UP) {
                backDown = false;
                if (!e.isCanceled()) back();
            }
            return true;
        }
        if (changingFocus) {
            pendingKeys.addLast(new KeyEvent(e));
            return true;
        }
        int code = e.getKeyCode();
        int key;
        switch (code) {
            case KeyEvent.KEYCODE_TAB: key = 9; break;
            case KeyEvent.KEYCODE_ESCAPE: key = 27; break;
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_BUTTON_A:
            case KeyEvent.KEYCODE_NUMPAD_ENTER:
            case KeyEvent.KEYCODE_ENTER: key = 13; break;
            case KeyEvent.KEYCODE_SPACE: key = 32; break;
            case KeyEvent.KEYCODE_DPAD_UP: key = 63232; break;
            case KeyEvent.KEYCODE_DPAD_DOWN: key = 63233; break;
            case KeyEvent.KEYCODE_DPAD_LEFT: key = 63234; break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: key = 63235; break;
            default: {
                // (letters before there's a box for them, as where a list with a search has just opened, are the window's)
                int letter = e.isCtrlPressed() || e.isMetaPressed() ? 0 : e.getUnicodeChar();
                if (editor.hasFocus() || letter < 32 || (letter & KeyCharacterMap.COMBINING_ACCENT) != 0) return super.dispatchKeyEvent(e);
                if (e.getAction() == KeyEvent.ACTION_DOWN) send(TEXT, 0, 0, letter, e.getEventTime() * 1000000L, null);
                return true;
            }
        }
        // (in a drawn box the arrows go by its own rows, and Enter is the box's to answer)
        if (editor.hasFocus() && key != 9 && key != 27 && !(editor.unseen() && key != 32)) return super.dispatchKeyEvent(e);
        int mods = (e.isMetaPressed() ? 1 : 0) | (e.isShiftPressed() ? 2 : 0)
                | (e.isAltPressed() ? 4 : 0) | (e.isCtrlPressed() ? 8 : 0)
                | (e.getRepeatCount() > 0 ? 16 : 0);
        if (key == 9 && e.getAction() == KeyEvent.ACTION_DOWN) {
            navigate(mods, e.getEventTime() * 1000000L);
            return true;
        }
        send(e.getAction() == KeyEvent.ACTION_UP ? 18 : 7, mods, key, code, e.getEventTime() * 1000000L, null);
        return true;
    }
    private int dp(float px) { return Math.round(16 * px / density); }

    private void send(int kind, int mods, int a, int b, long ns, byte[] bytes) {
        Handler owner = worker;
        if (owner == null) return;
        if (owner.getLooper().isCurrentThread()) dispatch(owner, kind, mods, a, b, ns, bytes);
        else owner.post(() -> dispatch(owner, kind, mods, a, b, ns, bytes));
    }

    private int dispatch(Handler owner, int kind, int mods, int a, int b, long ns, byte[] bytes) {
        // Preserve the order of native input, even on UP or a change of focus.
        flushDrag(owner);
        return deliver(owner, kind, mods, a, b, ns, bytes, true);
    }

    private int deliver(Handler owner, int kind, int mods, int a, int b, long ns, byte[] bytes, boolean schedule) {
        scroll.eventStart();
        int flags = event(token, kind, mods, a, b, ns, bytes, null, reduced);
        carry();
        if ((flags & SNAPSHOT) != 0) snapshot();
        reportBack(owner, flags);
        if (kind == DOWN || kind == PINCH) picturePan = (flags & (1 << 20)) != 0;
        if (kind == DOWN) {
            dragging = (flags & DRAGGING) != 0;
            scrubbing = (flags & CAPTURE) != 0;
        }
        if (schedule && (flags & FRAME) != 0) post(() -> {
            if (worker == owner) requestFrame();
        });
        scroll.eventEnd();
        return flags;
    }

    private void reportBack(Handler owner, int flags) {
        boolean enabled = (flags & BACK) != 0;
        if (enabled != requestedBack) {
            requestedBack = enabled;
            main.post(() -> {
                if (worker != owner) return;
                canGoBack = enabled;
                updateBack();
            });
        }
    }

    /**
     * Queue a callback on the app thread, even without a Surface. Call from
     * any thread. A detached View rejects new work.
     */
    public boolean postEvent(int code, byte[] data) {
        return postEvent(code, data, () -> true);
    }

    private volatile WireQueue incoming;
    private static final java.util.concurrent.ExecutorService readerPool =
            java.util.concurrent.Executors.newSingleThreadExecutor(r -> new Thread(null, r, "BloodWire", 8L << 20));

    private WireQueue inbox(Handler owner) {
        return new WireQueue() {
            @Override void post(Runnable r) { owner.post(r); }
            @Override void parse(Runnable r) { readerPool.execute(r); }
            @Override long prepare(byte[] data) { return prepareLine(data); }
            @Override boolean lend(long id) { return worker == owner && token != 0 && lendOlder(token, id); }
            @Override void readOlder(long id) { parseOlder(id); }
            @Override void discard(long id) { discardLine(id); }
            @Override boolean moving() {
                return worker == owner && visible && ready && (fingerDown || tracking || !fling.isFinished());
            }
            @Override void request() {
                main.post(() -> {
                    if (worker != owner) return;
                    if (visible && ready) requestFrame();
                    else owner.post(this::afterFrame);
                });
            }
            @Override void deliver(int code, byte[] data, long id) {
                if (worker != owner || token == 0) {
                    if (id != 0) discardLine(id);
                    return;
                }
                if (code == 2) scroll.line(data);
                if (id != 0) {
                    data = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(id).array();
                    code = 112;
                }
                dispatch(owner, 265, 0, code, 0, System.nanoTime(), data);
            }
        };
    }

    /** Test ownership on the app thread, in order with opens and drops. */
    public boolean postEvent(int code, byte[] data, java.util.function.BooleanSupplier current) {
        Handler owner = worker;
        WireQueue q = incoming;
        if (owner == null || q == null) return false;
        byte[] copy = data == null ? null : data.clone();
        // Keep connection changes, progress and liveness checks in wire order.
        // Local events (including startup fonts and leaving) must not wait for a read.
        if (code <= 5 || code == 11 || code == 100) return q.offer(code, copy, current);
        return owner.post(() -> {
            if (worker == owner && token != 0 && current.getAsBoolean())
                dispatch(owner, 265, 0, code, 0, System.nanoTime(), copy);
        });
    }

    /** Request a single display tick on the UI thread. */
    public void requestFrame() {
        pending = true;
        if (!visible || !ready || scheduled) return;
        scheduled = true;
        clock.postFrameCallback(frame);
    }

    // Vote only for motion. A held finger keeps the vote between moves.
    private volatile boolean fingerDown;
    private volatile boolean viewingPhoto;
    private FrameVote vote;
    private final Runnable idleRate = this::clearVote;

    private void clearVote() {
        if (vote == null) return;
        vote.clear(this, canvas.getHolder().getSurface());
        vote = null;
    }

    private void motion() {
        main.removeCallbacks(idleRate);
        if (!ready || !visible) return;
        if (vote == null && getDisplay() != null)
            vote = new FrameVote(this, canvas.getHolder().getSurface(), getDisplay());
        if (!fingerDown) main.postDelayed(idleRate, 400);
    }

    private void stopFrames() {
        fingerDown = gliding = false;
        glideVsync = 0;
        main.removeCallbacks(idleRate);
        clearVote();
        clock.removeFrameCallback(frame);
        scheduled = false;
        stopTouch();
    }

    private final Choreographer.FrameCallback frame = this::drawFrame;

    /** A press and its letting go there, as a finger's. */
    void press(float x, float y) {
        long ns = System.nanoTime();
        Handler owner = worker;
        if (owner == null) return;
        owner.post(() -> {
            if (owner != worker || token == 0) return;
            send(MOVE, 0, dp(x), dp(y), ns, null);
            send(DOWN, 0, dp(x), dp(y), ns, null);
            send(UP, 0, dp(x), dp(y), ns, null);
        });
        requestFrame();
    }

    private int tick(long ns, boolean[] live) {
        try {
            boolean paint = drawEdge();
            return event(token, TICK, 0, paint ? 1 : 0, 0, ns, null, live, reduced);
        } finally {
            tickFinished = System.nanoTime();
            carry();
            finishGpuWork(live);
        }
    }

    // A drag must shed the extra buffer after a stall. During a glide we
    // can still draw the current slot, preserving its original sample time.
    // Keep only the most recent callback while the worker is presenting.
    private volatile long tickFinished;
    private long glideVsync;
    private boolean gliding;

    private boolean currentGlide(long ns) {
        return gliding && !fingerDown && System.nanoTime() - ns < scroll.period();
    }

    private void drawFrame(long ns) {
        scheduled = false;
        if (!visible || !ready) return;
        if (getDisplay() != null && (vote != null || fingerDown)) scroll.refresh(getDisplay());
        if (inFlight || (pending && ns <= tickFinished && !currentGlide(ns))) {
            if (inFlight && gliding && !fingerDown) {
                if (glideVsync != 0) scroll.skipped++;
                glideVsync = ns;
            } else scroll.skipped++;
            scheduled = true;
            clock.postFrameCallback(frame);
        } else if (pending) beginFrame(ns);
    }

    private void beginFrame(long ns) {
        pending = false;
        inFlight = true;
        if (!scheduled && vote != null) {
            scheduled = true;
            clock.postFrameCallback(frame);
        }
        int change = windowChange;
        boolean afterTab = changingFocus;
        boolean[] live = surfaceLive;
        Handler owner = worker;
        owner.post(() -> {
            hints.refresh(scroll.period());
            flushDrag(owner);
            long start = scroll.begin(ns, !fling.isFinished());
            if (visible && ready) advanceFling(owner, ns);
            boolean moving = !fling.isFinished();
            int flags = visible && ready && configured ? tick(ns, live) : 0;
            viewingPhoto = (flags & (1 << 21)) != 0;
            boolean spring = pull != null && pull.animating();
            WireQueue q = incoming;
            if (q != null && owner == worker) q.afterFrame();
            if ((flags & (1 << 28)) != 0) {
                endFrame(start, true);
                String why = windowIssue(token);
                main.post(() -> {
                    if (worker != owner) return;
                    inFlight = gliding = false;
                    glideVsync = 0;
                    if (windowChange != change || surfaceLive != live) { if (pending) requestFrame(); return; }
                    if (++losses > 2) explain(why);
                    else configureWindow(canvas.getHolder(), canvas.getWidth(), canvas.getHeight(), 0);
                });
                return;
            }
            if ((flags & SNAPSHOT) != 0) snapshot();
            if (visible && ready) reportBack(owner, flags);
            byte[] tree = reader.enabled && visible && ready ? readerState(token) : null;
            android.graphics.Point tap = editorTap;
            editorTap = null;
            byte[] state = (flags & 2) != 0 ? editorState(token) : null;
            android.graphics.Typeface font = state == null ? null : typeface(token, state[68] & 255);
            endFrame(start, !tracking && !moving);
            post(() -> {
                if (worker != owner) return;
                if (visible && ready && surfaceLive == live) {
                    if (covered && configured) cover(false);
                    editor.sync(state, density, font, tap);
                    for (Grip g : grips) g.follow();
                    if (afterTab) resumeKeys();
                    if (tree != null) reader.update(tree, density);
                }
                inFlight = false;
                long slot = glideVsync;
                glideVsync = 0;
                gliding = moving && !fingerDown && visible && ready && surfaceLive == live;
                if (moving || (flags & FRAME) != 0) motion();
                if (slot != 0 && currentGlide(slot)) beginFrame(slot);
                else {
                    if (slot != 0) scroll.skipped++;
                    if (pending || (flags & FRAME) != 0 || moving || spring) requestFrame();
                }
            });
            if ((flags & REQ_AHEAD) != 0) ahead.request(owner, live, change, ns);
        });
    }

    // Worker only. Queue behind input and WireQueue's slice. The native
    // preparation may update the atlas but must never acquire or present.
    private final Ahead ahead = new Ahead();
    private final class Ahead implements Runnable {
        private Handler owner;
        private boolean[] live;
        private int change;
        private long deadline;

        void request(Handler handler, boolean[] surface, int generation, long ns) {
            cancel();
            owner = handler;
            live = surface;
            change = generation;
            deadline = ns + scroll.period() - 1_000_000;
            owner.post(this);
        }

        void cancel() {
            if (owner == null) return;
            owner.removeCallbacks(this);
            owner = null;
            live = null;
        }

        @Override public void run() {
            Handler handler = owner;
            boolean[] surface = live;
            owner = null;
            live = null;
            if (handler != worker || !visible || !ready || !configured || change != windowChange) return;
            long now = System.nanoTime();
            // The native slice is bounded to 3 ms. Try again on a later
            // request if the tick or the wire work left too little time.
            if (deadline - now < 3_000_000) {
                scroll.ahead(0, false);
                return;
            }
            synchronized (surface) {
                if (!surface[LIVE]) return;
                surface[BUSY] = true;
            }
            try {
                event(token, AHEAD, 0, 0, 0, now, null, surface, reduced);
            } finally {
                finishGpuWork(surface);
            }
            long done = System.nanoTime();
            scroll.ahead(done - now, done > deadline);
        }
    }

    private void endFrame(long start, boolean done) {
        hints.report(System.nanoTime() - start);
        scroll.end(token, done, hints);
        if (done) hints.stop();
    }

    // Worker only. Sum deltas between rounded endpoints, retaining the first
    // phase and last sample time. onTouchEvent already requested the frame.
    private boolean picturePan, continuing, pictureGlide;
    private int dragPhase, dragX, dragY;
    private long dragTime;

    private final float[] bounds = new float[4];
    private EdgePull pull;
    private boolean stretched;
    private long glideAt;

    // The last presentation reported a scrollable viewport at a limit.
    private int limit() {
        if (Build.VERSION.SDK_INT < 31 || reduced || inBox || scrubbing) return 0;
        int direction = edge(bounds, 0);
        if (direction == 0 || fromX < bounds[0] || fromX >= bounds[0]+bounds[2]
                || fromY < bounds[1] || fromY >= bounds[1]+bounds[3]) return 0;
        return direction;
    }

    private EdgePull spring() {
        if (pull == null) pull = new EdgePull(getContext());
        pull.size(Math.max(1, Math.round(bounds[2])), Math.max(1, Math.round(bounds[3])));
        return pull;
    }

    private boolean drawEdge() {
        boolean paint = stretched;
        if (pull != null && pull.active()) {
            float amount = reduced ? 0 : pull.frame();
            int side = edge(null, amount);
            if (reduced || (amount != 0 && side * amount <= 0)) pull.finish();
            stretched = amount != 0;
            return true;
        }
        if (stretched) edge(null, 0);
        stretched = false;
        return paint;
    }

    private void flushDrag(Handler owner) {
        if (dragPhase == 0) return;
        int phase = dragPhase, dx = dragX, dy = dragY;
        dragPhase = dragX = dragY = 0;
        if (Math.abs(dy) > Math.abs(dx)) {
            int side = limit();
            if (side != 0 && (side * dy > 0 || (pull != null && pull.active()))) {
                dy = dp(spring().pull(side, dy * density / 16f));
                if (dy == 0 && phase != BEGAN) return;
            }
        }
        deliver(owner, SCROLL, PRECISE | phase << 16, dx, dy, dragTime, null, false);
    }

    private final FingerVelocity velocity = new FingerVelocity();
    private boolean tracking;

    private final SurfaceView canvas;
    /** What's drawn, for a picture of it. */
    public SurfaceView canvas() { return canvas; }
    private float x, y;
    // Where the finger came down.
    private float fromX, fromY;
    private boolean scrolling, scrubbing, moved;
    private int flingX, flingY;

    private void stopTouch() {
        long ns = System.nanoTime();
        WireQueue q = incoming;
        if (worker != null) worker.post(() -> {
            cancelTouch(ns);
            if (q != null) q.afterFrame();
        });
    }

    private void cancelTouch(long ns) {
        ahead.cancel();
        flushDrag(worker);
        if (pull != null) pull.finish();
        hints.stop();
        scroll.finish();
        if (!fling.isFinished()) {
            fling.cancel();
            if (!pictureGlide) send(SCROLL, PRECISE | CANCELLED << 19, 0, 0, ns, null);
        }
        if (tracking) {
            if (scrolling) send(SCROLL, PRECISE | CANCELLED << 16, 0, 0, ns, null);
            else send(BLUR, 0, 0, 0, ns, null);
            tracking = false;
        }
        if (span > 0 || continuing) send(PINCH, 0, centerX, centerY, ns, null);
        span = 0;
        continuing = pictureGlide = false;
        dragging = scrolling = scrubbing = holding = moved = false;
    }

    private void advanceFling(Handler owner, long ns) {
        if (fling.isFinished()) return;
        fling.advance(ns);
        int nextX = dp(fling.x), nextY = dp(fling.y);
        if (!fling.isFinished() && nextX == flingX && nextY == flingY) return;
        int phase = fling.isFinished() ? ENDED : CHANGED;
        int dy = nextY - flingY;
        if (pictureGlide) {
            panPicture(nextX - flingX, dy, ns);
            flingX = nextX;
            flingY = nextY;
            if (!picturePan) fling.cancel();
            return;
        }
        if (Math.abs(dy) > Math.abs(nextX - flingX)) {
            int side = limit();
            if (dy * side > 0) {
                float seconds = Math.max(.001f, (ns - glideAt) * 1e-9f);
                spring().absorb(side, Math.round(Math.abs(dy) * density / (16 * seconds)));
                fling.cancel();
                send(SCROLL, PRECISE | ENDED << 19, 0, 0, ns, null);
                return;
            }
        }
        glideAt = ns;
        int flags = dispatch(owner, SCROLL, PRECISE | phase << 19,
                nextX - flingX, nextY - flingY, ns, null);
        // No paint requested for a nonzero delta: the list hit its limit.
        if (phase == CHANGED && (flags & FRAME) == 0) {
            fling.cancel();
            send(SCROLL, PRECISE | ENDED << 19, 0, 0, ns, null);
        }
        flingX = nextX;
        flingY = nextY;
    }

    private boolean hovering;

    @Override public boolean onTouchEvent(MotionEvent e) {
        if (!ready) return false;
        int action = e.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN && hovering && e.getToolType(0) == MotionEvent.TOOL_TYPE_FINGER) {
            // Android can transfer from a mouse to touch without sending HOVER_EXIT.
            send(MOVE, 0, -16, -16, e.getEventTime() * 1000000L, null);
            hovering = false;
        }
        if (action == MotionEvent.ACTION_DOWN) {
            if (viewingPhoto) requestUnbufferedDispatch(e);
            editor.pressed(Math.round(e.getX()), Math.round(e.getY()));
            glideVsync = 0;
            gliding = false;
            if (getDisplay() != null) scroll.refresh(getDisplay());
        }
        fingerDown = action != MotionEvent.ACTION_UP && action != MotionEvent.ACTION_CANCEL;
        motion();
        FrameVote request = vote;
        MotionEvent copy = MotionEvent.obtain(e);
        Handler owner = worker;
        editor.afterTyping(() -> {
            if (worker != owner || !ready) {
                copy.recycle();
                return;
            }
            owner.post(() -> {
                handleTouch(copy, request);
                copy.recycle();
            });
            // Schedule this refresh while the worker handles the input.
            requestFrame();
        });
        return true;
    }

    private float span;
    private int centerX, centerY;
    private void panPicture(int dx, int dy, long ns) {
        send(PINCH, Float.floatToIntBits(-1f), dx, dy, ns, null);
    }

    private void pinch(MotionEvent e, long ns) {
        int action = e.getActionMasked();
        if (e.getPointerCount() != 2 || action == MotionEvent.ACTION_POINTER_UP ||
                action == MotionEvent.ACTION_CANCEL) {
            if (picturePan && action == MotionEvent.ACTION_POINTER_UP && e.getPointerCount() == 2) {
                int left = 1 - e.getActionIndex();
                fromX = x = e.getX(left);
                fromY = y = e.getY(left);
                velocity.start(e.getEventTime(), x, y);
                tracking = scrubbing = continuing = true;
            } else if (span > 0) send(PINCH, 0, centerX, centerY, ns, null);
            span = 0;
            return;
        }
        float dx = e.getX(1) - e.getX(0);
        float dy = e.getY(1) - e.getY(0);
        float next = (float)Math.hypot(dx, dy);
        float ratio = span > 0 && next > 0 ? next / span : 1;
        int cx = dp(e.getX(0) + dx / 2);
        int cy = dp(e.getY(0) + dy / 2);
        byte[] pan = null;
        if (action == MotionEvent.ACTION_MOVE && span > 0) {
            pan = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(cx - centerX).putInt(cy - centerY).array();
        }
        span = next;
        centerX = cx;
        centerY = cy;
        send(PINCH, Float.floatToIntBits(ratio), cx, cy, ns, pan);
    }

    private boolean inBox, picking;
    private long downAt;

    /** Whether a finger came down there a moment ago. */
    // On the worker, carried only to the frame that handles the release.
    private android.graphics.Point editorTap;


    /** Held still, and what's under it took that: it goes on as the right button. */
    private boolean holding;
    private final Runnable longPress = this::stillHeld;
    // (where the finger has gone meanwhile may wait for Android's own thread, on a busy phone: a scroll begun is no holding still. That thread is asked first)
    private void stillHeld() {
        long of = downAt;
        Handler owner = worker;
        if (owner != null) post(() -> owner.post(() -> { if (worker == owner && downAt == of) hold(); }));
    }
    private void hold() {
        if (!tracking || scrolling) return;
        long ns = System.nanoTime();
        int px = dp(x), py = dp(y);
        if (!inBox) {
            if (scrubbing) return;
            byte[] at = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putInt(px).putInt(py).array();
            holding = (dispatch(worker, 265, 0, 104, 0, ns, at) & HOLDS) != 0;
            if (holding) post(() -> performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS));
            return;
        }
        send(UP, 0, px, py, ns, null);
        send(DOWN, 0, px, py, ns, null);
        send(UP, 0, px, py, ns, null);
        send(DOWN, 0, px, py, ns, null);
        scrubbing = picking = true;
        post(() -> performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS));
    }

    /** A quick stroke sideways: the next page, or the one before. The app says whether there's one to turn. */
    private void flick(MotionEvent e, int vx, int vy, long ns) {
        float across = e.getX() - fromX, down = Math.abs(e.getY() - fromY);
        if (Math.abs(across) < 48 * density || Math.abs(across) < 2 * down || Math.abs(vx) < 2 * Math.abs(vy) || across * vx <= 0) return;
        if (Math.abs(vx) < 4 * config.getScaledMinimumFlingVelocity()) return;
        byte[] at = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putInt(dp(fromX)).putInt(dp(fromY)).array();
        dispatch(worker, 265, 0, 103, across < 0 ? 1 : 0, ns, at);
    }

    private final Grip[] grips = new Grip[2];
    private int grip() { return Math.round(44 * getResources().getDisplayMetrics().density); }

    /** One end of what's selected in a drawn box, for a finger. */
    private final class Grip extends android.view.View {
        private final boolean first;
        private final android.graphics.Paint paint = new android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG);
        private final SelectionGrip press = new SelectionGrip();
        private float offX, offY, startX, startY;

        Grip(boolean first) {
            super(BloodView.this.getContext());
            this.first = first;
            paint.setColor(0xff3584e4);
            setVisibility(GONE);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        private boolean caretIsFirst() {
            // (one of the two is rounded)
            float down = editor.caretY - editor.otherY;
            return Math.abs(down) > editor.tall / 2 ? down < 0 : editor.caretX < editor.otherX;
        }
        private float endX(boolean start) { return caretIsFirst() == start ? editor.caretX : editor.otherX; }
        private float endY(boolean start) { return caretIsFirst() == start ? editor.caretY : editor.otherY; }

        void follow() {
            float y = endY(first) + editor.tall;
            boolean in = editor.picks() && y > editor.box.top && y - editor.tall < editor.box.bottom;
            // (while it's held it stays, though the two ends meet under the finger)
            if (!press.held()) setVisibility(in ? VISIBLE : GONE);
            if (!in) return;
            setX(endX(first) - grip() / 2f);
            setY(y);
        }

        @Override protected void onDraw(android.graphics.Canvas c) {
            float mid = getWidth() / 2f, r = getWidth() * 7 / 44f, x = first ? mid - r : mid + r;
            c.drawCircle(x, r, r, paint);
            c.drawRect(first ? x : mid, 0, first ? mid : x, r, paint);
        }

        @Override public boolean onTouchEvent(MotionEvent e) {
            long ns = e.getEventTime() * 1000000L;
            float x = getX() + e.getX(), y = getY() + e.getY(), half = editor.tall / 2;
            switch (e.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    press.start(x, y);
                    startX = x;
                    startY = y;
                    offX = endX(first) - x;
                    offY = endY(first) + half - y;
                    return true;
                case MotionEvent.ACTION_MOVE:
                    if (press.beginDrag(x, y, config.getScaledTouchSlop())) {
                        // Pull from the opposite end only after crossing touch slop.
                        BloodView.this.send(DOWN, 0, dp(endX(!first)), dp(endY(!first) + half), ns, null);
                        BloodView.this.send(MOVE, 0, dp(startX + offX), dp(startY + offY), ns, null);
                    }
                    if (!press.dragging()) return true;
                    BloodView.this.send(MOVE, 0, dp(x + offX), dp(y + offY), ns, null);
                    break;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL:
                    boolean drag = press.dragging();
                    if (press.finish(e.getActionMasked() == MotionEvent.ACTION_CANCEL)) {
                        // Hit-test the page under the handle even inside the field bounds:
                        // the composer places Attach, Send and its microphone over the editor.
                        MotionEvent tap = MotionEvent.obtain(e.getDownTime(), e.getEventTime(), MotionEvent.ACTION_DOWN, startX, startY, 0);
                        BloodView.this.onTouchEvent(tap);
                        tap.setAction(MotionEvent.ACTION_UP);
                        BloodView.this.onTouchEvent(tap);
                        tap.recycle();
                    } else if (drag) {
                        BloodView.this.send(UP, 0, dp(x + offX), dp(y + offY), ns, null);
                    }
                    break;
                default: return true;
            }
            requestFrame();
            return true;
        }
    }

    private void handleTouch(MotionEvent e, FrameVote request) {
        ahead.cancel();
        long ns = e.getEventTime() * 1000000L;
        int action = e.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            boolean caught = !fling.isFinished() || (pull != null && pull.active());
            cancelTouch(ns);
            x = e.getX();
            y = e.getY();
            hints.start(getContext(), scroll.period());
            scroll.down(ns, request);
            downAt = e.getEventTime();
            fromX = x;
            fromY = y;
            tracking = true;
            velocity.start(downAt, x, y);
            send(DOWN, 0, dp(x), dp(y), ns, null);
            // In a drawn box a drag scrolls, and a long press takes a word: letting go of it opens the menu.
            inBox = editor.unseen() && editor.box.contains(Math.round(x), Math.round(y));
            if (inBox) scrubbing = false;
            // The press that stops a glide belongs to the scroll, even if it
            // never moves. An explicit capture (such as the thumb) still wins.
            if (caught && !scrubbing) {
                if (dragging) send(BLUR, 0, 0, 0, ns, null);
                scrolling = true;
                send(SCROLL, PRECISE | BEGAN << 16, 0, 0, ns, null);
            } else if (!scrubbing) worker.postDelayed(longPress, ViewConfiguration.getLongPressTimeout());
        } else if (action != MotionEvent.ACTION_MOVE || scrolling || scrubbing) worker.removeCallbacks(longPress);
        if (action == MotionEvent.ACTION_POINTER_DOWN) cancelTouch(ns);
        if (e.getPointerCount() > 1) {
            pinch(e, ns);
            return;
        }
        if (!tracking) return;
        if (action == MotionEvent.ACTION_CANCEL) cancelTouch(ns);
        else if (holding) {
            boolean up = action == MotionEvent.ACTION_UP;
            if (!moved && Math.hypot(e.getX() - x, e.getY() - y) > config.getScaledTouchSlop()) moved = true;
            // (a hand held still trembles: till it goes somewhere it's where it was)
            int px = dp(moved ? e.getX() : x), py = dp(moved ? e.getY() : y);
            if (up) {
                send(UP, RIGHT, px, py, ns, null);
                tracking = false;
                holding = moved = false;
            } else if (moved) send(MOVE, 0, px, py, ns, null);
        } else if (action == MotionEvent.ACTION_MOVE) {
            float dx = e.getX() - x, dy = e.getY() - y;
            if (!scrolling && !scrubbing) {
                boolean vertical = Math.abs(dy) > Math.abs(dx);
                int slop = config.getScaledTouchSlop();
                double distance = vertical ? Math.abs(dy) : Math.hypot(dx, dy);
                if (distance <= slop) return;
                scrubbing = dragging && !vertical;
                if (dragging && !scrubbing) send(BLUR, 0, 0, 0, ns, null);
                if (vertical) {
                    // The native swipe recognizer takes its direction from BEGAN.
                    // Pass only the vertical excess so it cannot start a side swipe.
                    x = e.getX();
                    y += Math.copySign((float)slop, dy);
                } else {
                    double fraction = slop / distance;
                    x += dx * fraction;
                    y += dy * fraction;
                }
            }
            if (scrubbing) {
                if (picturePan) velocity.add(e.getEventTime(), e.getX(), e.getY());
                if (continuing) {
                    panPicture(dp(e.getX()) - dp(x), dp(e.getY()) - dp(y), ns);
                    x = e.getX();
                    y = e.getY();
                } else send(MOVE, 0, dp(e.getX()), dp(e.getY()), ns, null);
            } else {
                // Keep DOWN and the full history from the slop-crossing MOVE.
                for (int i = 0; i < e.getHistorySize(); i++) {
                    velocity.add(e.getHistoricalEventTime(i), e.getHistoricalX(i), e.getHistoricalY(i));
                }
                velocity.add(e.getEventTime(), e.getX(), e.getY());
                // Absolute positions keep fractional pixels across slow moves and reversals.
                if (dragPhase == 0) dragPhase = scrolling ? CHANGED : BEGAN;
                dragX += dp(e.getX()) - dp(x);
                dragY += dp(e.getY()) - dp(y);
                dragTime = ns;
                scroll.move(ns, e.getY() - fromY, e.getX() - fromX);
                scrolling = true;
                x = e.getX();
                y = e.getY();
            }
        } else if (action == MotionEvent.ACTION_UP) {
            if (scrolling) {
                send(SCROLL, PRECISE | ENDED << 16, 0, 0, ns, null);
                velocity.finish(e.getEventTime(), config.getScaledMaximumFlingVelocity());
                float vx = velocity.vx, vy = velocity.vy;
                flick(e, (int)vx, (int)vy, ns);
                if (pull != null && pull.active()) {
                    int side = limit();
                    if (side * vy > 1) pull.absorb(side, Math.round(Math.abs(vy)));
                    else pull.release();
                    if (side * vy >= 0) vx = vy = 0;
                }
                // A gentle scroll can decay without qualifying as a sideways command.
                if (Math.max(Math.abs(vx), Math.abs(vy)) > 1) {
                    flingX = flingY = 0;
                    // Compose computes decay at the density of the content,
                    // including the same 1.2 scale as configureWindow.
                    glideAt = ns;
                    fling.start(ns, vx, vy, density, ViewConfiguration.getScrollFriction());
                    send(SCROLL, PRECISE | BEGAN << 19, 0, 0, ns, null);
                    post(this::requestFrame);
                }
            } else if (picturePan && scrubbing) {
                if (continuing) {
                    send(PINCH, 0, centerX, centerY, ns, null);
                    continuing = false;
                } else send(UP, 0, dp(e.getX()), dp(e.getY()), ns, null);
                velocity.finish(e.getEventTime(), config.getScaledMaximumFlingVelocity());
                float vx = velocity.vx, vy = velocity.vy;
                if (Math.max(Math.abs(vx), Math.abs(vy)) > config.getScaledMinimumFlingVelocity()) {
                    pictureGlide = true;
                    flingX = flingY = 0;
                    fling.start(ns, vx, vy, density, ViewConfiguration.getScrollFriction());
                    post(this::requestFrame);
                }
            } else {
                // handleTouch runs on the worker. Release before moving off the page,
                // or the page takes the move for a drag while the finger is down.
                editorTap = picking ? null : new android.graphics.Point(Math.round(fromX), Math.round(fromY));
                send(UP, 0, dp(e.getX()), dp(e.getY()), ns, null);
                // (nothing's under a finger that has gone)
                if (!picking) send(MOVE, 0, -16, -16, ns, null);
            }
            if (picking) {
                send(DOWN, 1 << 16, dp(e.getX()), dp(e.getY()), ns, null);
                send(UP, 1 << 16, dp(e.getX()), dp(e.getY()), ns, null);
                picking = false;
            }
            tracking = false;
        }
    }

    @Override public boolean onHoverEvent(MotionEvent e) {
        boolean exit = e.getActionMasked() == MotionEvent.ACTION_HOVER_EXIT;
        hovering = !exit;
        send(MOVE, 0, exit ? -16 : dp(e.getX()), exit ? -16 : dp(e.getY()), e.getEventTime() * 1000000L, null);
        return true;
    }

    @Override public boolean onGenericMotionEvent(MotionEvent e) {
        if (e.getActionMasked() != MotionEvent.ACTION_SCROLL) return super.onGenericMotionEvent(e);
        hovering = true;
        long ns = e.getEventTime() * 1000000L;
        send(MOVE, 0, dp(e.getX()), dp(e.getY()), ns, null);
        send(SCROLL, 0, dp(-e.getAxisValue(MotionEvent.AXIS_HSCROLL) * config.getScaledHorizontalScrollFactor()),
                dp(e.getAxisValue(MotionEvent.AXIS_VSCROLL) * config.getScaledVerticalScrollFactor()), ns, null);
        return true;
    }
}
