package org.bloodlang.ui;

import android.content.Context;
import android.os.Build;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Single writer on BloodView's worker. Only completed gestures leave it.
 * No event bytes, keys, row contents or absolute touch coordinates are retained. */
final class Scroll {
    private static final ExecutorService summaries = Executors.newSingleThreadExecutor();
    private static final int CAP = 1024;
    // 0..14 from scroll.h, view_jni and Vulkan. Times in ns on the monotonic
    // and thread clocks. Positions in thousandths of a physical pixel.
    private static final int STATE=0, LAYOUT=2, WAIT=4, ID=6, SCREEN=7, ROWS=8, Y=9,
        LAID=10, PAGE=11, LIST=12, TIMING=13, NATIVE_COST=14, VSYNC=28, START=15, CPU=16, END=17,
        CPU_END=18, EVENTS=19, EVENT_CPU=20, LINES=21, BYTES=22, SAMPLE=23,
        GLIDE=24, PERIOD=25, SHOWN=26, COST=27, FINGER=29, SIZE=30;

    private final BloodView view;
    private final Tape[] pool = {new Tape(), new Tape(), new Tape()};
    private final long[] times = new long[32];
    private Tape current;
    private Handler worker;
    private long finger;
    private volatile long rateCost;
    private volatile float rate = 60;
    // Main-thread callbacks passed over while the worker was still drawing.
    volatile int skipped;

    void refresh(android.view.Display display) {
        long now = System.nanoTime();
        rate = display.getRefreshRate();
        rateCost = System.nanoTime() - now;
    }
    private long event, cpu, events, eventCpu, lines, bytes, sample, overhead;
    private boolean inFrame;

    Scroll(BloodView view) { this.view = view; }

    void down(long ns, FrameVote request) {
        if (worker == null || worker.getLooper() != Looper.myLooper()) worker = new Handler(Looper.myLooper());
        for (Tape t : pool) if (!t.busy) {
            current = t;
            t.busy = true;
            t.down = ns;
            t.vote = request;
            t.minTarget = t.maxTarget = 0;
            t.before = skipped;
            t.at = System.currentTimeMillis();
            t.total = t.screen = 0;
            t.ahead = t.noRoom = t.over = 0;
            t.aheadNs = 0;
            t.vertical = t.timing = false;
            events = eventCpu = lines = bytes = sample = overhead = finger = 0;
            break;
        }
    }

    void move(long ns, float dy, float dx) {
        if (current == null) return;
        current.vertical |= Math.abs(dy) > Math.abs(dx);
        sample = ns;
        finger = Math.round(dy*1000);
    }

    void eventStart() {
        if (current == null || inFrame) return;
        event = System.nanoTime();
        cpu = Debug.threadCpuTimeNanos();
        overhead += System.nanoTime() - event;
    }

    void eventEnd() {
        if (current == null || inFrame) return;
        long now = System.nanoTime();
        events += now - event;
        eventCpu += Debug.threadCpuTimeNanos() - cpu;
        overhead += System.nanoTime() - now;
    }

    void line(byte[] line) {
        if (current == null) return;
        long now = System.nanoTime();
        if (line != null && line.length >= 4) {
            lines++;
            int key = (line[0]&255) | ((line[1]&255)<<8) | ((line[2]&255)<<16) | (line[3]<<24);
            bytes += Math.max(0, line.length - 4 - key);
        }
        overhead += System.nanoTime() - now;
    }

    long period() { return Math.round(1e9 / Math.max(1, rate)); }

    long begin(long ns, boolean glide) {
        long start = System.nanoTime();
        if (current == null) return start;
        inFrame = true;
        long[] f = current.data;
        int i = current.index(current.total);
        f[i+VSYNC] = ns;
        f[i+START] = start;
        f[i+CPU] = Debug.threadCpuTimeNanos();
        f[i+GLIDE] = glide ? 1 : 0;
        f[i+PERIOD] = period();
        f[i+SHOWN] = 0;
        BloodView.scrollFrame(null, 0);
        overhead += System.nanoTime() - start;
        // Count events processed since the last frame, excluding idle time.
        return start - events;
    }

    void end(long token, boolean done, FrameHints hints) {
        if (!inFrame) return;
        long now = System.nanoTime();
        inFrame = false;
        Tape t = current;
        long[] f = t.data;
        t.priority = hints.priority;
        t.mainPriority = hints.mainPriority;
        t.reports = hints.reports;
        t.target = hints.target;
        if (t.minTarget == 0 || t.target < t.minTarget) t.minTarget = t.target;
        t.maxTarget = Math.max(t.maxTarget, t.target);
        int i = t.index(t.total++);
        f[i+END] = now;
        f[i+CPU_END] = Debug.threadCpuTimeNanos();
        BloodView.scrollFrame(f, i);
        f[i+EVENTS] = events;
        f[i+EVENT_CPU] = eventCpu;
        f[i+LINES] = lines;
        f[i+BYTES] = bytes;
        f[i+SAMPLE] = sample;
        f[i+FINGER] = finger;
        events = eventCpu = lines = bytes = sample = 0;
        if (t.screen == 0) t.screen = (int)f[i+SCREEN];
        if (f[i+TIMING] != 0) {
            t.timing = true;
            t.token = token;
            if (t.total % 6 == 0) poll(token);
        }
        f[i+COST] = overhead + f[i+NATIVE_COST] + rateCost + System.nanoTime() - now;
        overhead = 0;
        if (done) finish();
    }

    // Reading consumes the driver's history, which can span two gestures.
    private void poll(long token) {
        int n = BloodView.scrollTimes(token, times);
        for (Tape t : pool) if (t == current || t.pending) {
            for (int j = t.total - 1; j >= Math.max(0, t.total - 64); j--) {
                int i = t.index(j);
                if (t.data[i+ID] == 0) continue;
                for (int k = 0; k < n; k++) if (t.data[i+ID] == times[2*k])
                    t.data[i+SHOWN] = times[2*k+1];
            }
        }
    }

    void ahead(long elapsed, boolean late) {
        Tape t = current;
        if (t == null) return;
        if (elapsed == 0) t.noRoom++;
        else {
            t.ahead++;
            t.aheadNs += elapsed;
            if (late) t.over++;
        }
    }

    void finish() {
        Tape t = current;
        current = null;
        if (t == null) return;
        if (!t.vertical || t.screen == 0 || t.total == 0) { t.busy = false; return; }
        t.skips = skipped - t.before;
        if (t.timing) {
            t.pending = true;
            worker.postDelayed(t.drain, 180);
        } else summaries.execute(t);
    }

    private final class Tape implements Runnable {
        final long[] data = new long[CAP*SIZE];
        volatile boolean busy;
        boolean vertical, timing, pending;
        long down, at, token;
        int total, screen, before, skips, priority, mainPriority, reports;
        long target, minTarget, maxTarget, aheadNs;
        FrameVote vote;
        int ahead, noRoom, over;
        final Runnable drain = () -> {
            poll(token);
            pending = false;
            summaries.execute(this);
        };

        int index(int j) { return (j % CAP)*SIZE; }

        @Override public void run() {
            try {
                JSONObject o = report();
                Context c = view.getContext().getApplicationContext();
                PowerManager p = c.getSystemService(PowerManager.class);
                o.put("thermal", Build.VERSION.SDK_INT >= 29 ? p.getCurrentThermalStatus() : -1)
                    .put("saver", p.isPowerSaveMode() ? 1 : 0)
                    .put("model", Build.MODEL).put("android", Build.VERSION.RELEASE)
                    .put("version", c.getPackageManager().getPackageInfo(c.getPackageName(), 0).versionName);
                view.postEvent(113, o.toString().getBytes(StandardCharsets.UTF_8));
            } catch (Exception ignored) {
                // Diagnostics must never interrupt the app.
            } finally { busy = false; }
        }

        JSONObject report() throws JSONException {
            int first = Math.max(0, total-CAP), n = total-first;
            JSONObject o = new JSONObject().put("scroll",1).put("at",at).put("screen",screen)
                .put("ahead",ahead).put("aheadUs",aheadNs/1000).put("aheadLate",over).put("aheadSkipped",noRoom)
                .put("hint",reports).put("hintUs",target/1000)
                .put("hintUsMin",minTarget/1000).put("hintUsMax",maxTarget/1000)
                .put("hzModes",vote == null ? new JSONArray() : new JSONArray(vote.modes))
                .put("voteHz",vote == null ? 0 : Math.round(vote.hz))
                .put("voteMode",vote == null ? 0 : vote.mode)
                .put("surfaceValid",vote != null && vote.valid ? 1 : 0)
                .put("priority",priority).put("mainPriority",mainPriority)
                .put("skipped",skips).put("frames",total).put("omitted",first).put("timing",timing ? 1 : 0);
            String[] keys = {"work","cpu","events","eventsCpu","state","stateCpu","layout","layoutCpu",
                "paint","paintCpu","wait","waitCpu","queue","hooks","input","display","dragError","glideError","trail"};
            long[][] a = new long[keys.length][n];
            int[] used = new int[keys.length];
            long[] f = data;
            long missed=0, shownMiss=0, shown=0, presented=0, lines=0, bytes=0, laid=0, pages=0, changes=0, glide=0;
            long[] ranks = new long[5];
            JSONObject[] worst = new JSONObject[5];
            long travel = 0, cost = 0, fastest = Long.MAX_VALUE, slowest = 0;
            for (int j=first; j<total; j++) {
                int i=index(j), last=index(Math.max(first,j-1)), k=j-first;
                long wall=f[i+END]-f[i+START];
                long period=f[i+PERIOD], gap=f[i+VSYNC]-f[last+VSYNC];
                fastest=Math.min(fastest,period);
                slowest=Math.max(slowest,period);
                long skips=Math.max(0,(gap+period/2)/period-1);
                long step=f[i+Y]-f[last+Y];
                long rows=Math.max(0,f[i+LAID]-f[last+LAID]);
                long older=Math.max(0,f[i+PAGE]-f[last+PAGE]);
                long lists=Math.max(0,f[i+LIST]-f[last+LIST]);
                missed+=skips; lines+=f[i+LINES]; bytes+=f[i+BYTES]; laid+=rows; pages+=older; changes+=lists;
                glide+=f[i+GLIDE]; travel+=Math.abs(step);
                if (f[i+ID]!=0) presented++;
                for (int q=0; q<2; q++) {
                    long start=f[i+START+q], end=f[i+END+q];
                    long state=Math.max(start,f[i+STATE+q]), layout=Math.max(state,f[i+LAYOUT+q]);
                    a[q][k]=end-start+f[i+EVENTS+q];
                    a[2+q][k]=f[i+EVENTS+q];
                    a[4+q][k]=state-start;
                    a[6+q][k]=layout-state;
                    a[8+q][k]=Math.max(0,end-layout-f[i+WAIT+q]);
                    a[10+q][k]=f[i+WAIT+q];
                }
                a[12][k]=f[i+START]-f[i+VSYNC];
                a[13][k]=f[i+COST];
                cost+=f[i+COST];
                if (f[i+SAMPLE]!=0 && first==0) a[18][used[18]++]=Math.abs(f[i+FINGER]+f[i+Y]-f[Y]);
                if (f[i+SAMPLE]!=0) a[14][used[14]++]=f[i+END]-f[i+SAMPLE];
                if (f[i+SHOWN]>0) {
                    shown++;
                    if (f[i+SAMPLE]!=0) a[15][used[15]++]=f[i+SHOWN]-f[i+SAMPLE];
                    if (j>first && f[last+SHOWN]>0)
                        shownMiss+=Math.max(0,(f[i+SHOWN]-f[last+SHOWN]+period/2)/period-1);
                }
                // Compare a step to its centred seven-step mean, staying in phase.
                if (j>=first+4 && j+3<total && f[index(j-4)+GLIDE]==f[index(j+3)+GLIDE]) {
                    int q=16+(int)f[i+GLIDE];
                    a[q][used[q]++]=Math.abs(step-(f[index(j+3)+Y]-f[index(j-4)+Y])/7);
                }
                long rank=Math.max(wall+f[i+EVENTS],f[i+END]-f[i+VSYNC]);
                for (int m=0;m<5;m++) if (rank>ranks[m]) {
                    for (int r=4;r>m;r--) { ranks[r]=ranks[r-1]; worst[r]=worst[r-1]; }
                    ranks[m]=rank;
                    JSONObject w=new JSONObject().put("frame",j).put("glide",f[i+GLIDE]).put("missBefore",skips)
                        .put("vsync",(f[i+VSYNC]-down)/1000).put("start",(f[i+START]-down)/1000)
                        .put("end",(f[i+END]-down)/1000).put("shown",f[i+SHOWN]>0?(f[i+SHOWN]-down)/1000:-1)
                        .put("lines",f[i+LINES]).put("bytes",f[i+BYTES]).put("laid",rows).put("pages",older)
                        .put("changes",lists).put("step",step);
                    for (int q=0;q<14;q++) w.put(keys[q],a[q][k]/1000);
                    worst[m]=w;
                    break;
                }
            }
            JSONArray slow=new JSONArray();
            for (JSONObject w:worst) if (w!=null) slow.put(w);
            for (int q=0;q<keys.length;q++) {
                int count=q<14?n:used[q];
                if (count==0) continue;
                Arrays.sort(a[q],0,count);
                JSONArray values=new JSONArray();
                for (int p:new int[]{50,95,99,100}) values.put(a[q][(count*p-1)/100]/(q<16?1000:1));
                o.put(keys[q],values);
            }
            int end=index(total-1);
            return o.put("hookMeanNs",cost/n).put("worst",slow).put("rows",f[end+ROWS]).put("hz",Math.round(1e9/f[end+PERIOD]))
                .put("hzMin",Math.round(1e9/slowest)).put("hzMax",Math.round(1e9/fastest))
                .put("missed",missed).put("shown",shown).put("shownMiss",shownMiss).put("presented",presented)
                .put("lines",lines).put("bytes",bytes).put("laid",laid).put("pages",pages).put("changes",changes)
                .put("glide",glide).put("travel",travel).put("duration",(f[end+END]-down)/1000);
        }
    }
}
