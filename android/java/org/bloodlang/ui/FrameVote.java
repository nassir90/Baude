package org.bloodlang.ui;

import android.app.Activity;
import android.os.Build;
import android.view.Display;
import android.view.Surface;
import android.view.View;
import android.view.Window;
import android.view.WindowManager;

/** One main-thread vote per burst of motion. Only numbers travel with DOWN. */
final class FrameVote {
    final int[] modes;
    final float hz;
    final int mode;
    final boolean valid;
    private final int oldMode;
    private final float oldHz, oldView;

    FrameVote(View view, Surface surface, Display display) {
        Display.Mode here = display.getMode();
        Display.Mode[] supported = display.getSupportedModes();
        modes = new int[supported.length];
        int id = 0;
        float fastest = 0;
        for (int i = 0; i < supported.length; i++) {
            Display.Mode m = supported[i];
            modes[i] = Math.round(m.getRefreshRate());
            if (m.getPhysicalWidth() == here.getPhysicalWidth()
                    && m.getPhysicalHeight() == here.getPhysicalHeight()
                    && m.getRefreshRate() > fastest) {
                fastest = m.getRefreshRate();
                id = m.getModeId();
            }
        }
        hz = fastest > 0 ? fastest : here.getRefreshRate();
        mode = id;
        valid = surface.isValid();
        // Keep the default seamless-only switch. Never touch the film decoder's surface.
        if (valid && Build.VERSION.SDK_INT >= 30)
            surface.setFrameRate(hz, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
        oldView = Build.VERSION.SDK_INT >= 35 ? view.getRequestedFrameRate() : 0;
        if (Build.VERSION.SDK_INT >= 35)
            view.setRequestedFrameRate(View.REQUESTED_FRAME_RATE_CATEGORY_HIGH);
        Window window = window(view);
        oldMode = window == null ? 0 : window.getAttributes().preferredDisplayModeId;
        oldHz = window == null ? 0 : window.getAttributes().preferredRefreshRate;
        apply(window, mode, mode == 0 ? hz : 0);
    }

    private static Window window(View view) {
        return view.getContext() instanceof Activity ? ((Activity)view.getContext()).getWindow() : null;
    }

    private static void apply(Window window, int id, float rate) {
        if (window == null) return;
        WindowManager.LayoutParams p = window.getAttributes();
        if (p.preferredDisplayModeId == id && p.preferredRefreshRate == rate) return;
        p.preferredDisplayModeId = id;
        p.preferredRefreshRate = rate;
        window.setAttributes(p);
    }

    void clear(View view, Surface surface) {
        if (valid && Build.VERSION.SDK_INT >= 30 && surface.isValid())
            surface.setFrameRate(0, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT);
        if (Build.VERSION.SDK_INT >= 35) view.setRequestedFrameRate(oldView);
        apply(window(view), oldMode, oldHz);
    }
}
