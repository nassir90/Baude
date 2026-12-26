package baude.blood;

import android.content.Context;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Rect;
import android.os.SystemClock;
import android.view.View;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;

/** The Bot's pointer over its page on the phone, never in it, and the glow at the page's edges while it's at its tools: what client/browser_pointer.blood
 *  and views/browser draw over a browser that's a host's. Sizes and times are look/tokens.blood's `POINTER_*`. Places are the page's CSS pixels. */
final class Pointer extends View {
    private static final double GLIDE_LEAST = 0.16, GLIDE_MOST = 0.65, PRESS_S = 0.14, RING_S = 0.5, HINT_S = 0.6, IDLE_S = 6, FADE_S = 0.35, APPEAR_S = 0.15,
        GLOW_IN = 0.16, GLOW_OUT = 0.38, GLOW_HOLD = 0.32, GLOW_REACH = 18, GLOW_STRENGTH = 0.3;
    private static final int BEHIND = 6;
    private static final double[][] ARROW = {{0, 0}, {0, 21}, {5.5, 16.1}, {9.1, 24}, {12.5, 22.6}, {9, 14.9}, {16.1, 14.9}};
    private static final int GLIDE = 0, DOWN = 1, UP = 2, TAP = 3, HINT = 4;

    private static final class Step {
        final int kind; final double x, y, share;
        Step(int kind, double x, double y, double share) { this.kind = kind; this.x = x; this.y = y; this.share = share; }
    }
    private static final class Mark {
        final boolean ring; final double x, y, since, dx, dy;
        Mark(boolean ring, double x, double y, double since, double dx, double dy) { this.ring = ring; this.x = x; this.y = y; this.since = since; this.dx = dx; this.dy = dy; }
    }

    /** View pixels to one of the page's. */
    float k = 1;
    boolean acting;
    /** The tab in front, and the one it was last in: it's drawn over that one's page only. */
    String shown, tab;
    private final int accent;
    private final ArrayDeque<Step> steps = new ArrayDeque<>();
    private final List<Mark> marks = new ArrayList<>();
    private Step now;
    private double[] at, from;
    private double since, dur, alpha, glow, seen = -1e9, moved = -1e9, looked = -1;
    private boolean pressed;
    private Bitmap edge;
    private float edgeK;
    private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG), line = new Paint(Paint.ANTI_ALIAS_FLAG), soft = new Paint(Paint.FILTER_BITMAP_FLAG);

    Pointer(Context c, int accent) {
        super(c);
        this.accent = accent;
        line.setStyle(Paint.Style.STROKE);
        line.setStrokeJoin(Paint.Join.ROUND);
        line.setStrokeCap(Paint.Cap.ROUND);
        setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
    }

    private static double clock() { return SystemClock.uptimeMillis() / 1000.0; }

    private void on(String t) {
        if (t.equals(tab)) return;
        tab = t; at = null; now = null; steps.clear();
    }

    private void did() { moved = seen = clock(); postInvalidateOnAnimation(); }

    void hover(String t, double x, double y) { on(t); steps.add(new Step(GLIDE, x, y, 1)); did(); }

    void click(String t, double x, double y, int count) {
        on(t); steps.add(new Step(GLIDE, x, y, 1));
        for (int i = 0; i < Math.max(1, Math.min(3, count)); i++) steps.add(new Step(TAP, 0, 0, 0));
        did();
    }

    void scroll(String t, double x, double y, double dx, double dy) { on(t); steps.add(new Step(GLIDE, x, y, 1)); steps.add(new Step(HINT, dx, dy, 0)); did(); }

    void drag(String t, List<double[]> path) {
        on(t);
        double whole = 0;
        for (int i = 1; i < path.size(); i++) whole += far(path.get(i - 1), path.get(i));
        if (whole == 0) whole = 1;
        double total = Math.min(1.2, Math.max(0.35, whole / 900));
        steps.add(new Step(GLIDE, path.get(0)[0], path.get(0)[1], 1)); steps.add(new Step(DOWN, 0, 0, 0));
        for (int i = 1; i < path.size(); i++) steps.add(new Step(GLIDE, path.get(i)[0], path.get(i)[1], total * far(path.get(i - 1), path.get(i)) / whole));
        steps.add(new Step(UP, 0, 0, 0));
        did();
    }

    private static double far(double[] a, double[] b) { return Math.hypot(a[0] - b[0], a[1] - b[1]); }
    private boolean moving() { return !steps.isEmpty() || now != null || !marks.isEmpty(); }
    private boolean glows(double t) { return acting || moving() || t - moved < GLOW_HOLD; }
    private boolean shows(double t) { return (at != null || !steps.isEmpty()) && (acting || !steps.isEmpty() || now != null || t - seen < IDLE_S); }

    private void advance(double t) {
        for (;;) {
            if (now != null) {
                if (t - since < dur) return;
                if (now.kind == GLIDE) at = new double[] {now.x, now.y};
                now = null;
            }
            Step s = steps.poll();
            if (s == null) return;
            switch (s.kind) {
                case GLIDE:
                    if (at == null) { at = new double[] {s.x, s.y}; continue; }
                    from = at; now = s;
                    dur = (s.share == 1 ? Math.min(GLIDE_MOST, GLIDE_LEAST + far(at, new double[] {s.x, s.y}) / 1500) : Math.max(0.03, s.share)) * (steps.size() > BEHIND ? 0.35 : 1);
                    break;
                case DOWN: pressed = true; continue;
                case UP: pressed = false; continue;
                case TAP: now = s; dur = PRESS_S; if (at != null) marks.add(new Mark(true, at[0], at[1], t, 0, 0)); break;
                default: if ((s.x != 0 || s.y != 0) && at != null) marks.add(new Mark(false, at[0], at[1], t, s.x, s.y)); continue;
            }
            since = t;
        }
    }

    @Override protected void onDraw(Canvas c) {
        double t = clock(), dt = looked < 0 ? 0 : Math.max(0, Math.min(0.1, t - looked));
        looked = t;
        advance(t);
        double want = shows(t) ? 1 : 0;
        alpha = want > alpha ? Math.min(want, alpha + dt / APPEAR_S) : Math.max(want, alpha - dt / FADE_S);
        if (moving()) moved = t;
        double lit = glows(t) ? 1 : 0;
        glow = lit > glow ? Math.min(lit, glow + dt / GLOW_IN) : Math.max(lit, glow - dt / GLOW_OUT);
        if (glow > 0 && getWidth() > 0 && getHeight() > 0) { soft.setAlpha((int) Math.round(255 * glow)); edges(c, getWidth(), getHeight()); }
        double a = tab == null || tab.equals(shown) ? alpha : 0;
        c.save();
        c.scale(k, k);
        for (Mark m : marks) {
            double on = (t - m.since) / (m.ring ? RING_S : HINT_S);
            if (on >= 1) continue;
            if (m.ring) ring(c, m, 5 + 22 * (1 - (1 - on) * (1 - on)), 0.9 * (1 - on) * a); else hint(c, m, on, (1 - on * on) * a);
        }
        marks.removeIf(m -> t - m.since >= (m.ring ? RING_S : HINT_S));
        if (at != null && a > 0) {
            double x = at[0], y = at[1], scale = pressed ? 0.82 : 1;
            if (now != null && now.kind == GLIDE) {
                double p = dur > 0 ? Math.min(1, (t - since) / dur) : 1, e = p < 0.5 ? 4 * p * p * p : 1 - Math.pow(2 - 2 * p, 3) / 2;
                x = from[0] + (now.x - from[0]) * e; y = from[1] + (now.y - from[1]) * e;
            } else if (now != null) scale = 1 - 0.18 * Math.sin(Math.PI * Math.min(1, (t - since) / PRESS_S));
            fill.setColor(ink(Color.BLACK, 0.28 * a));
            c.drawPath(arrow(x + 0.6, y + 1.6, scale), fill);
            Path p = arrow(x, y, scale);
            fill.setColor(ink(accent, a));
            c.drawPath(p, fill);
            line.setStrokeWidth(1.6f); line.setColor(ink(Color.WHITE, a));
            c.drawPath(p, line);
        }
        c.restore();
        if (moving() || (alpha != 0 && alpha != 1) || (glow != 0 && glow != 1) || (glow > 0) != glows(t) || (alpha > 0) != shows(t) || t - moved < GLOW_HOLD) postInvalidateOnAnimation();
        // (it fades once it's been still a while)
        else if (alpha > 0 && !acting) postInvalidateDelayed((long) (1000 * Math.max(0.05, IDLE_S - (t - seen))));
    }

    private void ring(Canvas c, Mark m, double r, double a) {
        fill.setColor(ink(accent, 0.22 * a));
        c.drawCircle((float) m.x, (float) m.y, (float) r, fill);
        line.setStrokeWidth(2.5f); line.setColor(ink(accent, a));
        c.drawCircle((float) m.x, (float) m.y, (float) r, line);
    }

    /** Two chevrons, one after the other, the way the wheel went. */
    private void hint(Canvas c, Mark m, double on, double a) {
        double n = Math.max(1e-9, Math.hypot(m.dx, m.dy)), ux = m.dx / n, uy = m.dy / n, d = 30 + 12 * on, cx = m.x + 9 + ux * d, cy = m.y + 13 + uy * d;
        Path p = new Path();
        for (double back : new double[] {-4.5, 3.5}) {
            double x = cx + ux * back, y = cy + uy * back;
            p.moveTo((float) (x - ux * 4 - uy * 7), (float) (y - uy * 4 + ux * 7));
            p.lineTo((float) (x + ux * 3), (float) (y + uy * 3));
            p.lineTo((float) (x - ux * 4 + uy * 7), (float) (y - uy * 4 - ux * 7));
        }
        line.setStrokeWidth(5); line.setColor(ink(Color.WHITE, a)); c.drawPath(p, line);
        line.setStrokeWidth(2.8f); line.setColor(ink(accent, a)); c.drawPath(p, line);
    }

    private static Path arrow(double x, double y, double scale) {
        Path p = new Path();
        for (int i = 0; i < ARROW.length; i++) {
            float ax = (float) (x + ARROW[i][0] * scale), ay = (float) (y + ARROW[i][1] * scale);
            if (i == 0) p.moveTo(ax, ay); else p.lineTo(ax, ay);
        }
        p.close();
        return p;
    }

    private static int ink(int c, double a) { return (c & 0xffffff) | (int) Math.round(255 * Math.max(0, Math.min(1, a))) << 24; }

    private static double strength(double in) { return in < GLOW_REACH ? GLOW_STRENGTH * Math.pow(1 - in / GLOW_REACH, 2.4) : 0; }

    /** A square twice the glow's reach and a pixel, each pixel as strong as its two nearest edges make it: its middle row and column are stretched to the page. */
    private void edges(Canvas c, int w, int h) {
        int reach = Math.max(1, (int) (GLOW_REACH * k)), n = 2 * reach + 1;
        if (edge == null || edgeK != k) {
            int[] px = new int[n * n];
            for (int i = 0; i < px.length; i++) px[i] = ink(accent, 1 - (1 - strength(Math.min(i % n, n - 1 - i % n) / k)) * (1 - strength(Math.min(i / n, n - 1 - i / n) / k)));
            edge = Bitmap.createBitmap(px, n, n, Bitmap.Config.ARGB_8888);
            edgeK = k;
        }
        int rx = Math.min(reach, w / 2), ry = Math.min(reach, h / 2);
        int[] sx = {0, rx, n - rx, n}, sy = {0, ry, n - ry, n}, dx = {0, rx, w - rx, w}, dy = {0, ry, h - ry, h};
        for (int i = 0; i < 3; i++) for (int j = 0; j < 3; j++) {
            if (dx[i + 1] <= dx[i] || dy[j + 1] <= dy[j]) continue;
            Rect of = new Rect(i == 1 ? reach : sx[i], j == 1 ? reach : sy[j], i == 1 ? reach + 1 : sx[i + 1], j == 1 ? reach + 1 : sy[j + 1]);
            c.drawBitmap(edge, of, new Rect(dx[i], dy[j], dx[i + 1], dy[j + 1]), soft);
        }
    }
}
