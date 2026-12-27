package org.bloodlang.ui;

import android.content.Context;
import android.graphics.RenderNode;
import android.widget.EdgeEffect;

/** Worker-owned, Android 12+. The platform spring lives in an empty recording.
 * Vulkan applies its distance to the already prepared rows. */
final class EdgePull {
    private final EdgeEffect effect;
    private final RenderNode node = new RenderNode("scroll limit");
    private int side;
    private boolean released;

    EdgePull(Context context) {
        effect = new EdgeEffect(context);
    }

    void size(int w, int h) {
        if (w != node.getWidth() || h != node.getHeight()) {
            finish();
            node.setPosition(0, 0, w, h);
            effect.setSize(w, h);
        }
    }

    void finish() {
        effect.finish();
        side = 0;
        released = false;
    }

    boolean active() { return side != 0; }
    boolean animating() { return active() && released; }

    // Positive motion is a pull down at the top. Negative is up at the bottom.
    float pull(int boundary, float pixels) {
        if (side == 0) {
            if (pixels * boundary <= 0) return pixels;
            side = boundary;
        }
        released = false;
        int direction = side;
        float used = effect.onPullDistance(direction * pixels / node.getHeight(), .5f);
        if (effect.getDistance() > 0) return 0;
        finish();
        return pixels - direction * used * node.getHeight();
    }

    void release() {
        if (!active() || released) return;
        effect.onRelease();
        released = true;
    }

    void absorb(int boundary, int speed) {
        if (boundary == 0 || speed <= 0) return;
        side = boundary;
        effect.onAbsorb(speed);
        released = true;
    }

    float frame() {
        if (!active()) return 0;
        // A software canvas would disable stretch. Recording advances Android's
        // absorb/recede spring without reading back pixels or drawing an overlay.
        try {
            effect.draw(node.beginRecording());
        } finally {
            node.endRecording();
        }
        float d = effect.getDistance();
        if (effect.isFinished()) finish();
        // A uniform viewport moves the far band less than Android's curved
        // shader. Match the 265 px pull on list/chat, keeping its 3.2% cap.
        return side * Math.min(.032f, 1.4f * strength(d));
    }

    // Android 15 EdgeEffect.dampStretchVector, axis aligned.
    static float strength(float distance) {
        double d = Math.min(1, Math.max(0, distance));
        return (float)(.016 * (d - Math.expm1(-d * Math.E / .33)));
    }
}
