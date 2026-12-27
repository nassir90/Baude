package org.bloodlang.ui;

import android.content.Context;
import android.os.Build;
import android.os.PerformanceHintManager;
import android.os.Process;

/** Constructed on main. The render thread owns both priorities and the session
 * from touch down until the last frame of the glide, or cancellation. */
final class FrameHints {
    private static final int PRIORITY = -10, UNKNOWN = 20;
    /** A trial for the phone's own rows to settle (hintUs in each): every other
     * scroll is told a frame may take a third of a refresh, the rest two thirds.
     * False: two thirds for all. */
    private static final boolean TRIAL = true;
    private final int main = Process.myTid();
    private int render, oldMain, oldRender, scrolls;
    private boolean tight;
    private Api31 api;
    int priority, mainPriority, reports;
    long target;

    private static int priority(int tid) {
        try { return Process.getThreadPriority(tid); }
        catch (RuntimeException denied) { return UNKNOWN; }
    }

    private static void set(int tid, int value) {
        try { Process.setThreadPriority(tid, value); }
        catch (RuntimeException denied) { /* A device may limit an app's nice range. */ }
    }

    private static void restore(int tid, int previous) {
        if (previous > PRIORITY && previous != UNKNOWN && priority(tid) == PRIORITY)
            set(tid, previous);
    }

    private long aim(long period) { return tight ? period / 3 : period * 2 / 3; }

    void start(Context context, long period) {
        tight = TRIAL && (scrolls++ & 1) == 1;
        render = Process.myTid();
        oldRender = priority(render);
        oldMain = priority(main);
        if (oldRender > PRIORITY && oldRender != UNKNOWN) set(render, PRIORITY);
        if (oldMain > PRIORITY && oldMain != UNKNOWN) set(main, PRIORITY);
        priority = priority(render);
        mainPriority = priority(main);
        reports = 0;
        target = 0;
        if (Build.VERSION.SDK_INT >= 31) {
            try {
                Api31 candidate = new Api31(context, main, render, aim(period));
                if (candidate.available()) {
                    api = candidate;
                    target = aim(period);
                }
            } catch (RuntimeException unsupported) { /* Hints are optional. */ }
        }
    }

    // Apply the effective display rate before doing the work for this refresh.
    void refresh(long period) {
        if (api == null) return;
        try {
            long next = aim(period);
            if (next != target) api.update(next);
            target = next;
        } catch (RuntimeException unavailable) {
            closeSession();
        }
    }

    void report(long work) {
        if (api == null) return;
        try {
            api.report(Math.max(1, work));
            reports++;
        } catch (RuntimeException unavailable) {
            closeSession();
        }
    }

    private void closeSession() {
        if (api == null) return;
        try { api.close(); }
        catch (RuntimeException ignored) {}
        api = null;
    }

    void stop() {
        if (render == 0) return;
        closeSession();
        restore(render, oldRender);
        restore(main, oldMain);
        render = 0;
    }

    // Keep references to the platform types out of classes loaded on API 28–30.
    private static final class Api31 {
        private final PerformanceHintManager.Session session;

        Api31(Context context, int main, int render, long target) {
            PerformanceHintManager manager = context.getSystemService(PerformanceHintManager.class);
            session = manager == null ? null : manager.createHintSession(new int[]{main, render}, target);
        }

        boolean available() { return session != null; }
        void update(long target) { session.updateTargetWorkDuration(target); }
        void report(long work) { session.reportActualWorkDuration(work); }
        void close() { session.close(); }
    }
}
