package org.bloodlang.ui;

/** Android spline decay in physical pixels, sampled at the Choreographer timestamp. */
final class Glide {
    private static final double POWER = 1 / (Math.log(.78) / Math.log(.9) - 1);
    private long start;
    private double secondsX, secondsY, distanceX, distanceY;
    private boolean finished = true;
    float x, y;

    void start(long ns, float vx, float vy, float density, float friction) {
        double resistance = friction * 9.80665 * 39.37 * 160 * density * .84;
        start = ns;
        finished = false;
        x = y = 0;
        secondsX = Math.pow(.35 * Math.abs(vx) / resistance, POWER);
        secondsY = Math.pow(.35 * Math.abs(vy) / resistance, POWER);
        distanceX = .35 * vx * secondsX;
        distanceY = .35 * vy * secondsY;
    }

    void advance(long ns) {
        if (finished) return;
        double t = Math.max(0, ns - start) * 1e-9;
        x = position(t, secondsX, distanceX);
        y = position(t, secondsY, distanceY);
        finished = t >= Math.max(secondsX, secondsY);
    }

    boolean isFinished() { return finished; }
    void cancel() { finished = true; }

    private static float position(double t, double duration, double distance) {
        if (t >= duration) return (float)distance;
        // Invert the time coordinate of the cubic with controls (.175,.5)
        // and (.35,1). Its derivative is always >= .525.
        double time = t / duration, u = time;
        for (int i = 0; i < 5; i++)
            u -= (u * (.525 + .475*u*u) - time) / (.525 + 1.425*u*u);
        return (float)(distance * u * (1.5 - .5*u*u));
    }
}
