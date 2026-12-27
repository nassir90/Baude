package org.bloodlang.ui;

/** Worker-owned, single-pointer quadratic fit. Times are uptime milliseconds. */
final class FingerVelocity {
    private static final int CAP = 20;
    private final long[] time = new long[CAP];
    private final float[] x = new float[CAP], y = new float[CAP];
    private int count, last;
    float vx, vy;

    void start(long t, float px, float py) {
        count = 0;
        last = CAP - 1;
        add(t, px, py);
    }

    void add(long t, float px, float py) {
        if (count != 0 && Math.abs(t - time[last]) > 40) count = 0;
        last = (last + 1) % CAP;
        time[last] = t;
        x[last] = px;
        y[last] = py;
        if (count < CAP) count++;
    }

    void finish(long up, float limit) {
        vx = vy = 0;
        if (count < 3 || up - time[last] > 40) return;
        // Put the newest sample at t=0. The coefficient of t is then the
        // release speed. Eliminate the constant term by centering t and t².
        double t1 = 0, t2 = 0, t3 = 0, t4 = 0;
        double x0 = 0, x1 = 0, x2 = 0, y0 = 0, y1 = 0, y2 = 0;
        int n = 0;
        while (n < count) {
            int i = (last + CAP - n) % CAP;
            double t = time[i] - time[last];
            if (t < -100) break;
            double square = t * t;
            t1 += t;
            t2 += square;
            t3 += square * t;
            t4 += square * square;
            x0 += x[i];
            x1 += x[i] * t;
            x2 += x[i] * square;
            y0 += y[i];
            y1 += y[i] * t;
            y2 += y[i] * square;
            n++;
        }
        if (n < 3) return;
        double a = n * t2 - t1 * t1;
        double b = n * t3 - t1 * t2;
        double c = n * t4 - t2 * t2;
        double det = a * c - b * b;
        if (det <= 0) return;
        vx = speed((n * x1 - x0 * t1) * c - (n * x2 - x0 * t2) * b, det, limit);
        vy = speed((n * y1 - y0 * t1) * c - (n * y2 - y0 * t2) * b, det, limit);
    }

    private static float speed(double numerator, double det, float limit) {
        return (float)Math.max(-limit, Math.min(limit, 1000 * numerator / det));
    }
}
