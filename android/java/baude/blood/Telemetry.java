package baude.blood;

import android.app.ActivityManager;
import android.content.BroadcastReceiver;
import android.content.ComponentCallbacks2;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.Build;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.Process;
import android.os.SystemClock;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardOpenOption;
import java.time.Instant;
import java.time.LocalDate;
import java.time.ZoneId;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The phone's own telemetry, as its host keeps and answers it: what the app tells of itself (client/reports.blood), its crashes and stalls, its connections' drops, failed
 * tries and comebacks and what the phone did meanwhile, a sample of it every five seconds, and what its caches hold every thirty. In phone/telemetry, a file a day of each
 * kind; none of it is sent anywhere.
 */
final class Telemetry {
    private static final int SAMPLE_S = 5, PROCS_TICKS = 6, LIMIT = 5000, ERRORS_KEPT = 1000, STACK_MOST = 20, WORDS = 200, STALL_MS = 5000;
    private static final long CHANGED_MS = 30000, FROZE_MS = 60000, FROZEN_SHOWN_MS = 10000;
    private static final Map<String, Integer> KEEP = Map.of("events", 400, "metrics", 30, "errors", 90, "counters", 90, "links", 90, "memory", 90);
    private static final Set<String> LINKS = Set.of("down", "failed", "up", "front", "back", "screen_on", "screen_off", "idle_on", "idle_off", "network", "frozen"),
        EVENTS = Set.of("chat_opened", "chat_front", "chat_left", "turn_sent", "turn_ended"), APPS = Set.of("baude", "record", "phone");
    private static final String[] TOKENS = { "tokens_input", "tokens_cache_write", "tokens_cache_read", "tokens_out" }, SUMS = { "input", "cache_write", "cache_read", "output" };
    private static final String[] LATEST = { "message", "file", "line", "function", "stack", "commit", "wire", "screen", "part", "wire_op", "code", "crumbs", "trace" };
    private static final String[][] SUMMARY = { { "java-heap", "pss_java" }, { "native-heap", "pss_native" }, { "code", "pss_code" }, { "stack", "pss_stack" }, { "graphics", "pss_graphics" },
        { "private-other", "pss_private_other" }, { "system", "pss_system" }, { "total-pss", "pss_total" } };

    private static Telemetry one;
    private final Context in;
    private final File dir;
    private final String host;
    private final ScheduledExecutorService work = Executors.newSingleThreadScheduledExecutor(r -> { Thread t = new Thread(r, "telemetry"); t.setDaemon(true); return t; });
    private final Handler main = new Handler(Looper.getMainLooper());
    private volatile boolean on = true, front;
    private Map<String, JSONObject> errors;
    private LocalDate pruned;
    private final Set<String> looked = new HashSet<>();
    /** The chats in front changed: its host's to say. A snapshot's coming: the app says what its caches hold (`holds`). */
    volatile Runnable onChange = () -> { }, onSnapshot = () -> { };

    // The phone as it is.
    private volatile String network;
    private volatile long changedAt, frozeAt, ran = SystemClock.elapsedRealtime();
    private volatile Boolean screen, idle;
    private volatile Integer trim;
    private long ticks, cpuAt, cpuWas;
    /** What the app's caches hold, as it last said, and as the snapshot before had them. */
    private volatile Map<String, long[]> held = new LinkedHashMap<>();
    private Map<String, long[]> heldBefore;
    private Thread watch;

    static synchronized Telemetry of(Context in, File phone, String host) { if (one == null) one = new Telemetry(in.getApplicationContext(), new File(phone, "telemetry"), host); return one; }

    private Telemetry(Context in, File dir, String host) {
        this.in = in;
        this.dir = dir;
        this.host = host;
        dir.mkdirs();
        try { on = new JSONObject(read(new File(dir, "state.json"))).optBoolean("on", true); } catch (IOException | JSONException none) { }
        crashes();
        follow();
        work.scheduleWithFixedDelay(this::tick, SAMPLE_S, SAMPLE_S, TimeUnit.SECONDS);
    }

    private static String read(File f) throws IOException { return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8); }
    private static double now() { return System.currentTimeMillis() / 1000.0; }
    private static double thousandths(double x) { return Math.round(x * 1000) / 1000.0; }
    private static String cut(String s, int most) { return s.length() <= most ? s : s.substring(0, most); }
    private static LocalDate day(double at) { return Instant.ofEpochMilli((long)(at * 1000)).atZone(ZoneId.systemDefault()).toLocalDate(); }

    // ---- what a host is asked of it

    boolean on() { return on; }

    JSONObject state() throws JSONException { return new JSONObject().put("on", on).put("line_profiler", false).put("line_profiling", false).put("profiling", new JSONArray()); }

    /** Collecting or not. Lines of code aren't timed on a phone. */
    void set(JSONObject msg) throws JSONException, IOException {
        if (msg.optBoolean("line_profiling")) throw new IOException("This phone doesn't profile its code");
        if (msg.has("on") && !msg.isNull("on")) on = msg.getBoolean("on");
        if (!on) synchronized (this) { looked.clear(); cpuAt = 0; }
        Files.write(new File(dir, "state.json").toPath(), new JSONObject().put("on", on).toString().getBytes(StandardCharsets.UTF_8));
    }

    /** The chats in front on this phone: [{host, session}]. */
    synchronized JSONArray fronts() throws JSONException {
        JSONArray out = new JSONArray();
        for (String x : looked) { String[] of = x.split("/", 2); out.put(new JSONObject().put("host", of[0]).put("session", of[1])); }
        return out;
    }

    /** What an app here tells of itself. */
    void keep(JSONObject msg) throws JSONException {
        String app = msg.optString("app");
        if (!on || !APPS.contains(app)) return;
        Object commit = msg.isNull("commit") ? JSONObject.NULL : cut(msg.optString("commit"), 12), wire = msg.isNull("wire") ? JSONObject.NULL : msg.opt("wire");
        for (JSONObject e : PhoneHost.objects(msg.optJSONArray("errors"))) { if (e.isNull("commit")) e.put("commit", commit); if (e.isNull("wire")) e.put("wire", wire); error(e, app); }
        JSONObject c = msg.optJSONObject("counters");
        if (c != null && c.has("at") && PhoneHost.array(c, "counts").length() > 0) write("counters", stamped(new JSONObject().put("at", c.getDouble("at")).put("from", c.optDouble("from", c.getDouble("at"))).put("app", app).put("counts", c.getJSONArray("counts")), commit, wire));
        boolean moved = false;
        for (JSONObject e : PhoneHost.objects(msg.optJSONArray("events"))) {
            JSONObject x = event(e, app);
            if (x == null) continue;
            write("events", stamped(x, commit, wire));
            String chat = x.getString("host") + "/" + x.getString("session"), kind = x.getString("kind");
            synchronized (this) { if (kind.equals("chat_front")) moved |= looked.add(chat); else if (kind.equals("chat_left")) moved |= looked.remove(chat); }
        }
        for (JSONObject l : PhoneHost.objects(msg.optJSONArray("links"))) if (LINKS.contains(l.optString("kind")) && l.has("at")) write("links", stamped(l.put("app", app), commit, wire));
        if (moved) onChange.run();
    }

    private static JSONObject stamped(JSONObject o, Object commit, Object wire) throws JSONException { return o.put("commit", commit).put("wire", wire); }

    private static JSONObject event(JSONObject e, String app) throws JSONException {
        String kind = e.optString("kind"), host = PhoneHost.str(e, "host"), session = PhoneHost.str(e, "session");
        if (!EVENTS.contains(kind) || !e.has("at") || host.isEmpty() || session.isEmpty()) return null;
        JSONObject out = new JSONObject().put("at", thousandths(e.getDouble("at"))).put("app", app).put("kind", kind).put("host", cut(host, WORDS)).put("session", cut(session, WORDS));
        for (String k : new String[] { "turn", "model", "effort" }) if (!PhoneHost.str(e, k).isEmpty()) out.put(k, cut(PhoneHost.str(e, k), WORDS));
        if (e.optDouble("seconds", -1) >= 0) out.put("seconds", thousandths(e.getDouble("seconds")));
        for (String k : TOKENS) if (e.optLong(k, -1) >= 0) out.put(k, e.getLong(k));
        return out;
    }

    /** A turn of an agent of this phone's own ended. `tokens`: read, of those from a cache, and written. */
    void turn(String session, double seconds, String model, long[] tokens) {
        if (!on) return;
        try { write("events", event(new JSONObject().put("at", now()).put("kind", "turn_ended").put("host", host).put("session", session).put("seconds", seconds).put("model", model)
            .put(TOKENS[0], tokens[0]).put(TOKENS[1], 0).put(TOKENS[2], tokens[1]).put(TOKENS[3], tokens[2]), "host")); } catch (JSONException never) { }
    }

    /** What's asked for between two times: all lists the earliest first, errors and counts the most telling first; one cut short is said to be. */
    JSONObject read(JSONObject msg, JSONObject out) throws JSONException {
        double end = msg.optDouble("to", now()), start = msg.optDouble("from", end - 86400);
        int most = msg.optInt("limit") > 0 ? Math.min(msg.getInt("limit"), 100000) : LIMIT;
        JSONArray short_ = new JSONArray(), what = PhoneHost.array(msg, "what");
        out.put("host", host).put("state", state());
        for (int i = 0; i < what.length(); i++) {
            String kind = what.getString(i);
            List<JSONObject> all;
            boolean last = true;
            switch (kind) {
                case "events": case "links": case "metrics": case "counters": case "memory": all = rows(kind, start, end); break;
                case "profiles": case "local_models": all = new ArrayList<>(); break;
                case "usage": out.put("usage", usage(rows("events", start, end))); continue;
                case "errors": all = errors(start, end); last = false; break;
                case "counted": all = counted(rows("counters", start, end)); last = false; break;
                default: continue;
            }
            if (all.size() > most) { short_.put(kind); all = last ? all.subList(all.size() - most, all.size()) : all.subList(0, most); }
            out.put(kind, new JSONArray(all));
        }
        return short_.length() > 0 ? out.put("truncated", short_) : out;
    }

    private static List<JSONObject> counted(List<JSONObject> rows) throws JSONException {
        Map<String, JSONObject> all = new LinkedHashMap<>();
        for (JSONObject r : rows) for (JSONObject c : PhoneHost.objects(r.optJSONArray("counts"))) {
            String key = r.optString("app") + "\n" + c.optString("kind") + "\n" + c.optString("name");
            JSONObject got = all.get(key);
            if (got == null) all.put(key, got = new JSONObject().put("app", r.optString("app")).put("kind", c.optString("kind")).put("name", c.optString("name")).put("count", 0).put("seconds", 0.0));
            got.put("count", got.getLong("count") + c.optLong("count")).put("seconds", got.getDouble("seconds") + c.optDouble("seconds", 0));
            if (c.optDouble("max", 0) > got.optDouble("max", 0)) got.put("max", c.getDouble("max"));
        }
        List<JSONObject> out = new ArrayList<>(all.values());
        out.sort((a, b) -> a.optLong("count") != b.optLong("count") ? Long.compare(b.optLong("count"), a.optLong("count")) : Double.compare(b.optDouble("seconds"), a.optDouble("seconds")));
        return out;
    }

    private static JSONObject usage(List<JSONObject> events) throws JSONException {
        Map<String, JSONObject> days = new TreeMap<>(), models = new LinkedHashMap<>(), combos = new LinkedHashMap<>();
        for (JSONObject e : events) {
            if (!e.optString("kind").equals("turn_ended") || !e.optString("app").equals("host")) continue;
            String day = day(e.getDouble("at")).toString(), model = e.optString("model"), effort = e.optString("effort");
            add(days, day, new JSONObject().put("day", day), e);
            if (model.isEmpty()) continue;
            add(models, model, new JSONObject().put("model", model).put("effort", JSONObject.NULL), e);
            add(combos, model + "\n" + effort, new JSONObject().put("model", model).put("effort", effort.isEmpty() ? JSONObject.NULL : effort), e);
        }
        return new JSONObject().put("days", new JSONArray(days.values())).put("models", ranked(models)).put("combos", ranked(combos));
    }

    private static void add(Map<String, JSONObject> to, String key, JSONObject fresh, JSONObject e) throws JSONException {
        JSONObject t = to.get(key);
        if (t == null) { to.put(key, t = fresh.put("turns", 0).put("tokens", 0).put("input_with_cache", 0)); for (String k : SUMS) t.put(k, 0); }
        t.put("turns", t.getLong("turns") + 1);
        for (int i = 0; i < TOKENS.length; i++) { long n = Math.max(0, e.optLong(TOKENS[i])); t.put(SUMS[i], t.getLong(SUMS[i]) + n); t.put("tokens", t.getLong("tokens") + n); }
    }

    private static JSONArray ranked(Map<String, JSONObject> all) {
        List<JSONObject> out = new ArrayList<>(all.values());
        out.sort((a, b) -> a.optLong("turns") != b.optLong("turns") ? Long.compare(b.optLong("turns"), a.optLong("turns")) : Long.compare(b.optLong("tokens"), a.optLong("tokens")));
        return new JSONArray(out);
    }

    // ---- its files

    private synchronized void write(String kind, JSONObject row) {
        if (row == null) return;
        try {
            File at = new File(dir, kind);
            at.mkdirs();
            Files.write(new File(at, day(row.getDouble("at")) + ".jsonl").toPath(), (row + "\n").getBytes(StandardCharsets.UTF_8), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
            prune();
        } catch (IOException | JSONException full) { }
    }

    /** Once a day: what's old is thinned out, to a row a minute (ten, of memory) after a day and one an hour after a week, and the oldest goes. */
    private void prune() {
        LocalDate today = LocalDate.now();
        if (today.equals(pruned)) return;
        pruned = today;
        for (Map.Entry<String, Integer> k : KEEP.entrySet()) {
            File[] all = new File(dir, k.getKey()).listFiles();
            if (all != null) for (File f : all) try {
                LocalDate d = LocalDate.parse(f.getName().replace(".jsonl", ""));
                if (d.plusDays(k.getValue()).isBefore(today)) { f.delete(); continue; }
                boolean memory = k.getKey().equals("memory");
                int span = !memory && !k.getKey().equals("metrics") ? 0 : d.plusDays(7).isBefore(today) ? 3600 : d.plusDays(1).isBefore(today) ? memory ? 600 : 60 : 0;
                if (span > 0) thin(f, span);
            } catch (java.time.DateTimeException | IOException | JSONException odd) { }
        }
    }

    /** One row is left of each stretch: the last, with what was held having changed by all they changed. */
    private static void thin(File f, int span) throws IOException, JSONException {
        Map<Long, JSONObject> left = new TreeMap<>();
        boolean done = true;
        for (String l : Files.readAllLines(f.toPath())) {
            JSONObject r = new JSONObject(l);
            done &= r.optInt("span") >= span;
            JSONObject was = left.put((long)(r.getDouble("at") / span), r.put("span", span));
            if (was == null) continue;
            if (!r.has("procs") && was.has("procs")) r.put("procs", was.get("procs"));
            Map<String, JSONObject> before = new HashMap<>();
            for (JSONObject h : PhoneHost.objects(was.optJSONArray("held"))) before.put(h.optString("name"), h);
            for (JSONObject h : PhoneHost.objects(r.optJSONArray("held"))) {
                JSONObject b = before.get(h.optString("name"));
                if (b != null) for (String k : new String[] { "count_change", "bytes_change" }) if (!b.isNull(k)) h.put(k, h.optLong(k) + b.getLong(k));
            }
        }
        if (done) return;
        StringBuilder out = new StringBuilder();
        for (JSONObject r : left.values()) out.append(r).append('\n');
        File half = new File(f.getPath() + ".new");
        Files.write(half.toPath(), out.toString().getBytes(StandardCharsets.UTF_8));
        half.renameTo(f);
    }

    private synchronized List<JSONObject> rows(String kind, double start, double end) {
        List<JSONObject> out = new ArrayList<>();
        LocalDate last = day(end), d = day(Math.max(0, start)), first = last.minusDays(KEEP.get(kind));
        if (d.isBefore(first)) d = first;
        for (; !d.isAfter(last); d = d.plusDays(1)) {
            File f = new File(dir, kind + "/" + d + ".jsonl");
            if (f.exists()) try (java.io.BufferedReader from = Files.newBufferedReader(f.toPath())) {
                for (String l; (l = from.readLine()) != null; ) try { JSONObject r = new JSONObject(l); double at = r.optDouble("at", -1); if (at >= start && at <= end) out.add(r); } catch (JSONException half) { }
            } catch (IOException gone) { }
        }
        out.sort((a, b) -> Double.compare(a.optDouble("at"), b.optDouble("at")));
        return out;
    }

    // ---- errors: each once, by its fingerprint, with how often it happened

    private Map<String, JSONObject> errors() {
        if (errors == null) {
            errors = new LinkedHashMap<>();
            try { for (JSONObject e : PhoneHost.objects(new JSONObject(read(new File(dir, "errors.json"))).optJSONArray("errors"))) errors.put(e.optString("app") + ":" + e.optString("fingerprint"), e); }
            catch (IOException | JSONException none) { }
        }
        return errors;
    }

    private synchronized List<JSONObject> errors(double start, double end) {
        List<JSONObject> out = new ArrayList<>();
        for (JSONObject e : errors().values()) if (e.optDouble("last") >= start && e.optDouble("first") <= end) out.add(e);
        out.sort((a, b) -> Double.compare(b.optDouble("last"), a.optDouble("last")));
        return out;
    }

    private synchronized void error(JSONObject e, String app) throws JSONException {
        if (e.optString("fingerprint").isEmpty() || e.optString("type").isEmpty() || e.optInt("count") < 1) return;
        e.put("app", app);
        String key = app + ":" + e.getString("fingerprint");
        Map<String, JSONObject> all = errors();
        JSONObject got = all.get(key);
        if (got == null) all.put(key, e.put("first_commit", e.isNull("commit") ? JSONObject.NULL : e.get("commit")));
        else {
            if (e.optDouble("last") >= got.optDouble("last")) for (String k : LATEST) got.put(k, e.has(k) ? e.get(k) : JSONObject.NULL);
            got.put("count", got.optInt("count") + e.optInt("count")).put("first", Math.min(got.optDouble("first"), e.optDouble("first"))).put("last", Math.max(got.optDouble("last"), e.optDouble("last")));
        }
        double old = now() - KEEP.get("errors") * 86400.0;
        all.values().removeIf(x -> x.optDouble("last") < old);
        List<JSONObject> kept = errors(0, Double.MAX_VALUE);
        for (int i = ERRORS_KEPT; i < kept.size(); i++) all.remove(kept.get(i).optString("app") + ":" + kept.get(i).optString("fingerprint"));
        try {
            File half = new File(dir, "errors.json.new");
            Files.write(half.toPath(), new JSONObject().put("errors", new JSONArray(all.values())).toString().getBytes(StandardCharsets.UTF_8));
            half.renameTo(new File(dir, "errors.json"));
        } catch (IOException full) { }
    }

    private static String said(StackTraceElement f) { return f.getFileName() + ":" + f.getLineNumber() + " " + function(f); }
    private static String function(StackTraceElement f) { return f.getClassName().substring(f.getClassName().lastIndexOf('.') + 1) + "." + f.getMethodName(); }
    private static boolean ours(StackTraceElement f) { return f.getClassName().startsWith("baude.blood") || f.getClassName().startsWith("org.bloodlang"); }

    /** An error with where it was: the innermost frame of the app's own, and the frames, the innermost last. */
    private static JSONObject framed(String kind, String type, String message, StackTraceElement[] frames) throws JSONException {
        StackTraceElement top = null;
        for (StackTraceElement f : frames) if (ours(f)) { top = f; break; }
        if (top == null && frames.length > 0) top = frames[0];
        List<Integer> kept = new ArrayList<>();
        for (int i = 0; i < frames.length && kept.size() < STACK_MOST; i++) if (frames.length <= STACK_MOST || ours(frames[i])) kept.add(i);
        for (int i = 0; i < frames.length && kept.size() < STACK_MOST; i++) if (!kept.contains(i)) kept.add(i);
        kept.sort((a, b) -> b - a);
        JSONArray stack = new JSONArray();
        for (int i : kept) stack.put(said(frames[i]));
        double at = now();
        JSONObject e = new JSONObject().put("kind", kind).put("type", type).put("message", message == null || message.trim().isEmpty() ? type : cut(message.trim().split("\n")[0], 300)).put("stack", stack)
            .put("count", 1).put("first", at).put("last", at).put("fingerprint", kind + ":" + type + (top == null ? "" : "@" + top.getFileName() + ":" + function(top)));
        return top == null ? e : e.put("file", top.getFileName()).put("line", top.getLineNumber()).put("function", function(top));
    }

    /** What nothing caught ends the app: written down as it goes, and kept by the next one. */
    private void crashes() {
        File at = new File(dir, "crash.json");
        if (at.exists()) { try { JSONObject e = new JSONObject(read(at)); if (on) error(e, "phone"); } catch (IOException | JSONException half) { } at.delete(); }
        Thread.UncaughtExceptionHandler before = Thread.getDefaultUncaughtExceptionHandler();
        Thread.setDefaultUncaughtExceptionHandler((t, e) -> {
            try { Files.write(at.toPath(), framed("crash", e.getClass().getName(), e.getMessage(), e.getStackTrace()).toString().getBytes(StandardCharsets.UTF_8)); } catch (Throwable none) { }
            if (before != null) before.uncaughtException(t, e);
        });
    }

    /** While the app's in front its main thread is watched: one that has run nothing for five seconds is said with what it was at, once. */
    private void watch(boolean now) {
        if (watch != null) watch.interrupt();
        watch = null;
        if (!now) return;
        java.util.concurrent.atomic.AtomicLong did = new java.util.concurrent.atomic.AtomicLong(SystemClock.uptimeMillis());
        Runnable beat = () -> did.set(SystemClock.uptimeMillis());
        watch = new Thread(() -> {
            long last = SystemClock.uptimeMillis();
            boolean told = false;
            try {
                while (true) {
                    main.removeCallbacks(beat);
                    main.post(beat);
                    Thread.sleep(1000);
                    long at = SystemClock.uptimeMillis();
                    // (this thread stood still too: the phone slept, or all of the app was held)
                    if (at - last > 3000) did.set(at);
                    last = at;
                    long still = at - did.get();
                    if (still < STALL_MS) told = false;
                    else if (!told) {
                        told = true;
                        if (on) try { error(framed("stall", "main thread stalled", "the main thread ran nothing for " + still / 1000 + " s", Looper.getMainLooper().getThread().getStackTrace()), "phone"); } catch (JSONException never) { }
                    }
                }
            } catch (InterruptedException over) { }
        }, "stall-watch");
        watch.setDaemon(true);
        watch.start();
    }

    // ---- connections, and what the phone did as they went

    /** The app's in front, or was put away. */
    void front(boolean now) {
        if (front == now) return;
        front = now;
        watch(now);
        link(now ? "front" : "back");
    }

    private JSONObject link(String kind) { JSONObject o = row(kind); keepLink(o); return o; }

    private JSONObject row(String kind) {
        try {
            JSONObject o = new JSONObject().put("at", thousandths(now())).put("app", "phone").put("kind", kind).put("network", network == null ? JSONObject.NULL : network).put("front", front);
            if (screen != null) o.put("screen", screen);
            return idle == null ? o : o.put("idle", idle);
        } catch (JSONException never) { return new JSONObject(); }
    }

    private void keepLink(JSONObject o) { if (on) work.execute(() -> write("links", o)); }

    /** What it likely went with. */
    private String cause() {
        long at = SystemClock.elapsedRealtime();
        return network == null ? "network_lost" : changedAt > 0 && at - changedAt <= CHANGED_MS ? "network_changed" : frozeAt > 0 && at - frozeAt <= FROZE_MS ? "frozen"
            : Boolean.TRUE.equals(idle) ? "idle" : Boolean.FALSE.equals(screen) ? "screen_off" : !front ? "background" : null;
    }

    static String reason(Throwable e) {
        String said = "";
        for (Throwable t = e; t != null && said.length() < 2000; t = t.getCause()) {
            if (t instanceof java.net.UnknownHostException) return "dns";
            if (t instanceof java.net.SocketTimeoutException) return "timeout";
            if (t instanceof java.net.ConnectException) return String.valueOf(t.getMessage()).contains("timed out") ? "timeout" : "refused";
            said += t.getMessage() + " ";
        }
        return said.contains("timed out") ? "timeout" : said.contains("the server answered") ? "hello_refused" : "socket";
    }

    /** One way to a host: when it was last there, when it went, and how often it's been tried since. */
    static final class Link { long upAt, downAt; int tries; }
    private final Map<String, Link> links = new HashMap<>();

    void up(String key, String id, String name) {
        synchronized (links) {
            Link l = links.computeIfAbsent(key, k -> new Link());
            long at = SystemClock.elapsedRealtime();
            JSONObject o = row("up");
            try { o.put("host", id).put("name", name).put("place", "relay").put("down_seconds", l.downAt == 0 ? 0 : thousandths((at - l.downAt) / 1000.0)).put("attempts", l.tries + 1); } catch (JSONException never) { }
            l.upAt = at;
            l.tries = 0;
            keepLink(o);
        }
    }

    /** It went, or a try failed. After the fifth in a row only each tenth is written down. */
    void down(String key, String id, String name, String reason, String why, String said) {
        synchronized (links) {
            Link l = links.computeIfAbsent(key, k -> new Link());
            long at = SystemClock.elapsedRealtime();
            boolean was = l.upAt > 0;
            if (!was) { l.tries++; if (reason.equals("let_go") || l.tries > 5 && l.tries % 10 != 0) return; }
            JSONObject o = row(was ? "down" : "failed");
            try {
                o.put("host", id).put("name", name).put("place", "relay").put("reason", reason);
                String cause = reason.equals("let_go") ? null : cause();
                if (cause != null) o.put("cause", cause);
                if (!why.isEmpty()) o.put("error", cut(why, WORDS));
                if (!said.isEmpty()) o.put("said", cut(said, WORDS));
                if (was) o.put("up_seconds", thousandths((at - l.upAt) / 1000.0)); else o.put("attempts", l.tries).put("down_seconds", l.downAt == 0 ? 0 : thousandths((at - l.downAt) / 1000.0));
            } catch (JSONException never) { }
            if (was || l.downAt == 0) l.downAt = at;
            l.upAt = 0;
            keepLink(o);
        }
    }

    private void follow() {
        PowerManager power = in.getSystemService(PowerManager.class);
        screen = power.isInteractive();
        idle = power.isDeviceIdleMode();
        ConnectivityManager net = in.getSystemService(ConnectivityManager.class);
        network = named(net.getActiveNetwork(), net.getNetworkCapabilities(net.getActiveNetwork()));
        try {
            net.registerDefaultNetworkCallback(new ConnectivityManager.NetworkCallback() {
                @Override public void onCapabilitiesChanged(Network n, NetworkCapabilities can) { networkIs(named(n, can)); }
                @Override public void onLost(Network n) { networkIs(null); }
            });
        } catch (RuntimeException tooMany) { }
        IntentFilter which = new IntentFilter(Intent.ACTION_SCREEN_ON);
        which.addAction(Intent.ACTION_SCREEN_OFF);
        which.addAction(PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED);
        BroadcastReceiver hears = new BroadcastReceiver() {
            @Override public void onReceive(Context c, Intent i) {
                if (Intent.ACTION_SCREEN_ON.equals(i.getAction())) { screen = true; link("screen_on"); }
                else if (Intent.ACTION_SCREEN_OFF.equals(i.getAction())) { screen = false; link("screen_off"); }
                else if (idle == null || idle != power.isDeviceIdleMode()) { idle = power.isDeviceIdleMode(); link(idle ? "idle_on" : "idle_off"); }
            }
        };
        if (Build.VERSION.SDK_INT >= 33) in.registerReceiver(hears, which, Context.RECEIVER_NOT_EXPORTED); else in.registerReceiver(hears, which);
        in.registerComponentCallbacks(new ComponentCallbacks2() {
            @Override public void onTrimMemory(int level) { trim = level; }
            @Override public void onConfigurationChanged(android.content.res.Configuration to) { }
            @Override public void onLowMemory() { }
        });
    }

    private static String named(Network n, NetworkCapabilities can) {
        if (n == null) return null;
        return (can == null ? "?" : can.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ? "vpn" : can.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "wifi"
            : can.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ? "cellular" : can.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ? "ethernet" : "other") + " " + n;
    }

    private void networkIs(String now) {
        String was = network;
        if (java.util.Objects.equals(was, now)) return;
        network = now;
        changedAt = SystemClock.elapsedRealtime();
        JSONObject o = row("network");
        try { o.put("network_before", was == null ? JSONObject.NULL : was); } catch (JSONException never) { }
        keepLink(o);
    }

    // ---- samples

    /** What the app says its caches hold: [{name, count, bytes?}]. */
    void holds(JSONArray all) {
        Map<String, long[]> now = new LinkedHashMap<>();
        for (JSONObject h : PhoneHost.objects(all)) now.put(h.optString("name"), new long[] { h.optLong("count"), h.optLong("bytes", -1) });
        held = now;
    }

    private void tick() {
        long at = SystemClock.elapsedRealtime(), over = at - ran - SAMPLE_S * 1000;
        ran = at;
        // (nothing of the app ran meanwhile: the phone slept, or Android held it still)
        if (over > 3000) {
            frozeAt = at;
            if (over >= FROZEN_SHOWN_MS && on) { JSONObject o = row("frozen"); try { o.put("frozen_seconds", thousandths(over / 1000.0)); } catch (JSONException never) { } write("links", o); }
        }
        if (!on) return;
        ticks++;
        if (!front && ticks % 6 != 0) return;
        boolean procs = ticks % (front ? PROCS_TICKS : PROCS_TICKS * 4) == 0 || cpuAt == 0;
        try { sample(procs); } catch (JSONException | RuntimeException odd) { }
        if (!procs) return;
        // (what its caches hold is the app's to say, a moment later)
        onSnapshot.run();
        work.schedule(() -> { try { snapshot(); } catch (JSONException | RuntimeException odd) { } }, 1, TimeUnit.SECONDS);
    }

    private void sample(boolean procs) throws JSONException {
        long at = System.currentTimeMillis(), cpu = Process.getElapsedCpuTime();
        ActivityManager.MemoryInfo m = new ActivityManager.MemoryInfo();
        in.getSystemService(ActivityManager.class).getMemoryInfo(m);
        JSONObject o = new JSONObject().put("at", at / 1000.0).put("memory_total", m.totalMem).put("memory_used", m.totalMem - m.availMem).put("memory_pressure", m.lowMemory ? "critical" : "normal");
        long total = -1, free = 0;
        try {
            for (String l : Files.readAllLines(new File("/proc/meminfo").toPath())) {
                if (l.startsWith("SwapTotal:")) total = Long.parseLong(l.replaceAll("[^0-9]", "")) * 1024;
                if (l.startsWith("SwapFree:")) free = Long.parseLong(l.replaceAll("[^0-9]", "")) * 1024;
            }
        } catch (IOException | NumberFormatException unread) { }
        if (total >= 0) o.put("swap_total", total).put("swap_used", total - free);
        if (procs) {
            JSONObject p = new JSONObject().put("app", "phone").put("pid", Process.myPid()).put("cpu", cpuAt > 0 && at > cpuAt ? Math.round((cpu - cpuWas) * 1000.0 / (at - cpuAt)) / 10.0 : JSONObject.NULL);
            try { p.put("rss", Long.parseLong(read(new File("/proc/self/statm")).trim().split(" ")[1]) * android.system.Os.sysconf(android.system.OsConstants._SC_PAGESIZE)); } catch (IOException | NumberFormatException unread) { }
            o.put("procs", new JSONArray().put(p));
            cpuAt = at;
            cpuWas = cpu;
        }
        write("metrics", o);
    }

    /** What the app holds: its memory by kind as Android counts it, and each cache of its own with what it grew by since the last time. */
    private void snapshot() throws JSONException {
        long began = System.nanoTime();
        Runtime rt = Runtime.getRuntime();
        JSONArray totals = new JSONArray();
        total(totals, "java_used", rt.totalMemory() - rt.freeMemory());
        total(totals, "java_max", rt.maxMemory());
        total(totals, "native_allocated", Debug.getNativeHeapAllocatedSize());
        total(totals, "native_size", Debug.getNativeHeapSize());
        Debug.MemoryInfo m = new Debug.MemoryInfo();
        Debug.getMemoryInfo(m);
        for (String[] s : SUMMARY) { String kb = m.getMemoryStat("summary." + s[0]); if (kb != null) total(totals, s[1], Long.parseLong(kb) * 1024); }
        Map<String, long[]> now = held;
        List<JSONObject> rows = new ArrayList<>();
        for (Map.Entry<String, long[]> h : now.entrySet()) {
            long[] is = h.getValue(), was = heldBefore == null ? null : heldBefore.getOrDefault(h.getKey(), new long[] { 0, 0 });
            JSONObject r = new JSONObject().put("name", h.getKey()).put("count", is[0]);
            if (is[1] >= 0) r.put("bytes", is[1]);
            if (was != null) { r.put("count_change", is[0] - was[0]); if (is[1] >= 0) r.put("bytes_change", is[1] - Math.max(0, was[1])); }
            rows.add(r);
        }
        rows.sort((a, b) -> Long.compare(b.optLong("count"), a.optLong("count")));
        if (!now.isEmpty()) heldBefore = now;
        JSONObject o = new JSONObject().put("at", now()).put("app", "phone").put("pid", Process.myPid()).put("totals", totals).put("held", new JSONArray(rows));
        if (trim != null) o.put("trim", trim);
        write("memory", o.put("took", Math.round((System.nanoTime() - began) / 1e5) / 1e4));
    }

    private static void total(JSONArray to, String name, long bytes) throws JSONException { to.put(new JSONObject().put("name", name).put("bytes", bytes)); }
}
