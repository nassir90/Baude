package org.bloodlang.ui;

/** A finger on either end of a selection. The target is larger than the visible dot. */
final class SelectionGrip {
    // Programmatic focus can select a name for replacement. Only touching the field offers handles.
    static boolean handles(boolean previously, boolean changed, boolean requested, boolean tapped) {
        return !requested && (tapped || (!changed && previously));
    }

    private float x, y;
    private boolean down, drag;

    void start(float x, float y) {
        this.x = x;
        this.y = y;
        down = true;
        drag = false;
    }

    boolean held() { return down; }
    boolean dragging() { return drag; }

    /** True just once, when we know this isn't a tap on the button underneath. */
    boolean beginDrag(float x, float y, int slop) {
        if (!down || drag || Math.hypot(x - this.x, y - this.y) <= slop) return false;
        drag = true;
        return true;
    }

    boolean finish(boolean cancelled) {
        boolean tap = down && !drag && !cancelled;
        down = drag = false;
        return tap;
    }
}
