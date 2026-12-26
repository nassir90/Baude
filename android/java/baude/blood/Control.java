package baude.blood;

import android.graphics.Bitmap;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Base64;
import baude.blood.Tabs.Tab;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.net.URI;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Deque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.Consumer;
import java.util.function.Predicate;
import java.util.regex.Pattern;
import java.util.regex.PatternSyntaxException;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import org.json.JSONTokener;

/** What a Bot's browser tools ask of its browser on the phone, answered as Emission answers it (apps/emission/control.blood): the same ops, arguments and fields, so the
 *  tools work unchanged. A page's text comes from the page itself by Emission's own scripts. Where the phone can't do what a desktop does, the answer says so. */
final class Control {
    static final String HOME = "https://duckduckgo.com/";
    private static final String SEARCH = "https://duckduckgo.com/?q=";
    private static final long KEY_GAP = 30, TYPE_GAP = 12, SETTLE = 100;
    /** A page's load is waited for this long at most, and a script's answer: the host waits 85 s. */
    private static final double LOAD_S = 30, JS_S = 80, WAIT_S = 10, WAIT_MOST = 30, SHOT_MAX = 768, ZOOM_MAX = 1568;
    private static final int SHOT_QUALITY = 82, ZOOM_QUALITY = 90, WIDEST = 1920, TALLEST = 2400, SPLITS = 6;
    /** At most this much of what changed, or came into view. */
    private static final String CAME = "30, 1500";
    private static final Set<String> INPUT = set("click", "drag", "hover", "type", "key", "scroll", "form_input", "navigate", "new_tab", "close_tab", "select_tab", "answer_prompt", "resize", "copy", "paste");
    /** What an agent's told the change of. */
    private static final Set<String> DIFFED = set("click", "type", "key", "form_input", "navigate", "wait");
    private static final String THREW = "\u2063threw", CROSS = "\u2063cross", AT = "\u2063at", IN = "\u2063in";
    /** What of the page script is changed as it's put in a page. */
    private static final String MADE = "if (!globalThis.__em) globalThis.__em = ", BOUND = "\nconst em = globalThis.__em;", REF = "id = 'ref_' + (++n)";
    /** The script kept where a page's own can't replace it, its answers carrying what only this process knows. */
    private static final String SEAL = "if (Object.getOwnPropertyDescriptor(globalThis, K).writable) {\n"
        + "  const R = Reflect.apply, D = Document.prototype.elementFromPoint, B = Element.prototype.getBoundingClientRect,\n"
        + "    C = Node.prototype.contains, J = JSON.stringify, T = Promise.prototype.then, M = new Map(), MS = Map.prototype.set,\n"
        + "    MG = Map.prototype.get, MD = Map.prototype.delete, made = globalThis[K];\n"
        + "  const hit = (el, x, y) => { const h = R(D, document, [x, y]), b = R(B, el, []);\n"
        + "    return {at: !!h && (h === el || R(C, el, [h]) || R(C, h, [el])), x: b.left + b.width / 2, y: b.top + b.height / 2, by: h}; };\n"
        + "  const settle = (p, id) => R(T, p, [v => { let s; try { s = {ok: R(J, JSON, [v ?? null])}; } catch (e) { s = {error: String(e)}; }\n"
        + "    R(MS, M, [id, s]); }, e => R(MS, M, [id, {error: String(e)}])]);\n"
        + "  const take = id => { const r = R(MG, M, [id]); R(MD, M, [id]); return r === undefined ? null : {...r, s: S}; };\n"
        + "  const owns = x => x === S;\n"
        + "  const sealed = {...made, hit, settle, take, owns}, kept = {};\n"
        + "  for (const name of ['typed']) Object.defineProperty(sealed, name, {get: () => kept[name], set: v => { kept[name] = v; }});\n"
        + "  Object.defineProperty(globalThis, K, {value: Object.freeze(sealed), enumerable: false, writable: false, configurable: false});\n}";

    private interface Op { void run(JSONObject m, Consumer<JSONObject> answer) throws Exception; }
    /** A script's answer, and where the frame it ran in is on the page: its corner, and how much it's scaled. */
    private interface Got { void take(Object v, double[] frame) throws Exception; }
    private interface Shown { void at(double w, double h, double k) throws Exception; }
    private interface Point { void at(double x, double y, String covered, double k) throws Exception; }

    private static final class Asked {
        final Op op; final JSONObject m; final Consumer<JSONObject> answer;
        Asked(Op op, JSONObject m, Consumer<JSONObject> answer) { this.op = op; this.m = m; this.answer = answer; }
    }

    private final Tabs b;
    private final String profile, page, repl, frame, framePage;
    private final Handler main = new Handler(Looper.getMainLooper());
    /** Each tab's last screenshot's pixels to the page's, and its last read_page. */
    private final Map<String, Double> scales = new HashMap<>();
    private final Map<String, String> reads = new HashMap<>();
    private final Deque<Asked> queue = new ArrayDeque<>();
    private final Map<String, Op> ops = new HashMap<>();
    private Asked doing;

    Control(Tabs b, String profile, String page, String repl, String frame, String framePage) {
        this.b = b; this.profile = profile; this.page = page; this.repl = repl; this.frame = frame; this.framePage = framePage;
        for (String a : new String[] {MADE, BOUND, REF}) if (!page.contains(a)) throw new IllegalStateException("the page script has changed: " + a);
        b.early = t -> "(() => { " + em(t, "id = 'ref_p' + (++n)") + "\n})();";
        ops.put("tabs", (m, a) -> a.accept(said("profile", profile, "tabs", tabs(), "downloads", new JSONArray(b.downloads.subList(Math.max(0, b.downloads.size() - 10), b.downloads.size())))));
        ops.put("select_tab", (m, a) -> a.accept(describe(tab(m))));
        ops.put("new_tab", (m, a) -> settle(b.open(address(m.optString("url").isEmpty() ? "about:blank" : m.optString("url"))), m, a, null));
        ops.put("close_tab", this::closeTab);
        ops.put("navigate", this::navigate);
        ops.put("screenshot", this::screenshot);
        ops.put("zoom", this::zoom);
        ops.put("read_page", this::readPage);
        ops.put("find", this::find);
        ops.put("get_text", this::getText);
        ops.put("javascript", this::javascript);
        ops.put("click", this::click);
        ops.put("drag", this::drag);
        ops.put("hover", this::hover);
        ops.put("type", this::type);
        ops.put("key", this::key);
        ops.put("scroll", this::scroll);
        ops.put("console", this::console);
        ops.put("network", this::network);
        ops.put("resize", this::resize);
        ops.put("form_input", this::formInput);
        ops.put("prompts", (m, a) -> a.accept(said("prompts", new JSONArray(b.prompts(null)))));
        ops.put("answer_prompt", (m, a) -> { b.answer(m); main.postDelayed(() -> a.accept(said("ok", true, "tabs", tabs())), 300); });
        ops.put("sites", (m, a) -> a.accept(said("profile", profile, "sites", new JSONArray(b.sites()))));
        ops.put("copy", this::copy);
        ops.put("paste", this::paste);
        ops.put("save_pdf", this::savePdf);
        ops.put("wait", this::await);
    }

    private static Set<String> set(String... s) { return new HashSet<>(Arrays.asList(s)); }
    private static JSONObject said(Object... pairs) { return Tabs.said(pairs); }
    private static JSONObject error(String why) { return said("error", why); }
    private static String q(String s) { return JSONObject.quote(s); }
    private static String why(Exception e) { return e instanceof IllegalArgumentException || e instanceof IllegalStateException ? String.valueOf(e.getMessage()) : e.getClass().getSimpleName() + ": " + e.getMessage(); }
    private static void need(boolean so, String why) { if (!so) throw new IllegalArgumentException(why); }
    private static Object nullable(Object v) { return v == null ? JSONObject.NULL : v; }
    private static int most(JSONObject m, String k, int none) { int n = m.optInt(k, 0); return n > 0 ? n : none; }
    private static boolean has(JSONObject m, String k) { return m.has(k) && !m.isNull(k); }
    private static double num(JSONObject m, String k, double none) { double d = m.optDouble(k, none); return Double.isNaN(d) ? none : d; }

    private Tab tab(JSONObject m) {
        String want = m.isNull("tab") ? "" : m.optString("tab");
        if (!want.isEmpty()) {
            Tab t = b.all.get(want);
            need(t != null, "no tab " + want + ": tabs_context lists them");
            b.select(t);
            return t;
        }
        return b.front != null ? b.front : b.open("about:blank");
    }

    private JSONObject describe(Tab t) {
        JSONObject o = said("tab", t.id, "title", t.title(), "url", t.url(), "loading", t.loading, "selected", t == b.front);
        List<JSONObject> waits = b.prompts(t);
        return waits.isEmpty() ? o : with(o, "prompts", new JSONArray(waits));
    }

    private JSONArray tabs() {
        JSONArray a = new JSONArray();
        for (Tab t : b.all.values()) a.put(describe(t));
        return a;
    }

    private static JSONObject with(JSONObject o, Object... pairs) {
        try { for (int i = 0; i < pairs.length; i += 2) o.put((String) pairs[i], pairs[i + 1]); } catch (JSONException e) { throw new IllegalArgumentException(e); }
        return o;
    }

    private static JSONObject merged(JSONObject o, JSONObject more) {
        if (more != null) for (java.util.Iterator<String> i = more.keys(); i.hasNext();) { String k = i.next(); with(o, k, more.opt(k)); }
        return o;
    }

    private static String gone(Tab t) { return "tab " + t.id + " has closed: tabs_context lists the open ones"; }

    /** The answer once the page has loaded. What's asked after it isn't held up: only this answer waits. */
    private void settle(Tab t, JSONObject m, Consumer<JSONObject> answer, JSONObject more) {
        if (m.optBoolean("from_pane")) { answer.accept(merged(describe(t), more)); return; }
        long started = SystemClock.uptimeMillis();
        if (!queue.isEmpty() && queue.peek() == doing) { queue.poll(); main.post(this::next); }
        main.postDelayed(new Runnable() {
            @Override public void run() {
                double waited = (SystemClock.uptimeMillis() - started) / 1000.0;
                if (!t.closed && (waited < 0.35 || (t.loading && waited < LOAD_S && b.prompts(t).isEmpty()))) { main.postDelayed(this, 100); return; }
                answer.accept(t.closed ? error(gone(t)) : merged(describe(t), more));
            }
        }, 100);
    }

    // The page's scripts.

    private String em(Tab t, String refs) {
        return "const K = '" + t.key + "', S = '" + t.secret + "';\n" + page.replace(REF, refs)
            .replace(MADE, "if (!Object.getOwnPropertyDescriptor(globalThis, K)) globalThis[K] = ").replace(BOUND, "\n" + SEAL + "\nconst em = globalThis[K];");
    }

    private void js(Tab t, String body, Consumer<JSONObject> answer, List<String> in, Got ok) { js(t, body, answer, in, ok, false, null); }

    /** `body`, an async function's, run in the page, or in a frame of it: another site's frame is out of reach here. `own`: it's the Bot's own code, and is given nothing of ours. */
    private void js(Tab t, String body, Consumer<JSONObject> answer, List<String> in, Got ok, boolean own, Consumer<String> failed) {
        double[] whole = {0, 0, 1, 1};
        if (in == null) { run(t, body, answer, v -> ok.take(v, whole), own, failed); return; }
        Consumer<String> fail = failed != null ? failed : w -> answer.accept(error(w));
        String code = frame.replace("__SPEC__", new JSONArray(in).toString()).replace("__ROOT__", "\"\"").replace("__PATHONLY__", String.valueOf(own))
            .replace("__PAGE__", em(t, "id = __fr + '.' + (++n)")).replace("__BODY__", own ? "" : body);
        run(t, code, answer, v -> {
            if (!(v instanceof JSONObject)) throw new IllegalStateException("the frame's script answered nothing");
            JSONObject o = (JSONObject) v, cross = o.optJSONObject(CROSS);
            if (cross != null) {
                String from = cross.optString("origin");
                fail.accept("frame " + cross.optString("frame") + " is " + (from.isEmpty() || from.equals("null") ? "sandboxed (an origin of its own)" : "from another site (" + from + ")") + ": this system's browser can't reach into another site's frame");
            } else if (own) run(t, framePage.replace("__PATH__", o.getJSONArray(AT).toString()).replace("__BODY__", body), answer, x -> ok.take(x, whole), true, failed);
            else {
                JSONArray off = o.optJSONArray("off");
                double[] at = whole.clone();
                for (int i = 0; off != null && i < 4; i++) at[i] = off.optDouble(i, at[i]);
                ok.take(o.isNull(IN) ? null : o.opt(IN), at);
            }
        }, false, failed);
    }

    private interface One { void take(Object v) throws Exception; }

    private void run(Tab t, String body, Consumer<JSONObject> answer, One ok, boolean own, Consumer<String> failed) {
        if (t.closed || !b.all.containsKey(t.id)) { answer.accept(error(gone(t))); return; }
        JSONArray waits = new JSONArray();
        for (JSONObject p : b.prompts(t)) if (set("alert", "confirm", "prompt").contains(p.optString("kind"))) waits.put(p);
        if (waits.length() > 0) { answer.accept(with(error("the page is waiting on its prompt, and runs nothing till it's answered (answer_prompt)"), "prompts", waits)); return; }
        Consumer<String> fail = failed != null ? failed : w -> answer.accept(error(w));
        String id = Tabs.nonce(), key = t.key, secret = t.secret;
        int loads = t.loads;
        long started = SystemClock.uptimeMillis();
        t.web.evaluateJavascript("(() => { const __em = (() => { " + em(t, "id = 'ref_p' + (++n)") + "\nreturn em; })(); if (!__em || typeof __em.owns !== 'function' || !__em.owns('" + secret + "')) return 'not ours';"
            + " __em.settle((async () => {" + (own ? "" : " const em = __em;") + "\n" + body + "\n})(), '" + id + "'); return true; })()", began -> {
            if ("\"not ours\"".equals(began)) { fail.accept("the page has something of its own where Emission's script is kept, so nothing it answers can be trusted: reload it (navigate: reload), and try again"); return; }
            if (!"true".equals(began)) { fail.accept("SyntaxError: the script couldn't be run"); return; }
            look(t, key, secret, id, loads, started, answer, ok, fail);
        });
    }

    /** Its answer, once it has one. */
    private void look(Tab t, String key, String secret, String id, int loads, long started, Consumer<JSONObject> answer, One ok, Consumer<String> fail) {
        if (t.closed) { fail.accept(gone(t)); return; }
        t.web.evaluateJavascript("(() => { const S = globalThis['" + key + "']; return S && S.take ? S.take('" + id + "') : null; })()", got -> {
            JSONObject r = null;
            try { if (got != null && !got.equals("null")) r = new JSONObject(got); } catch (JSONException none) { }
            long waited = SystemClock.uptimeMillis() - started;
            if (r != null && !r.optString("s").equals(secret)) fail.accept("an answer came from the page that wasn't Emission's script's: reload the page (navigate: reload), and try again");
            else if (r != null && r.has("ok")) {
                Object v;
                try { v = new JSONTokener(r.optString("ok")).nextValue(); } catch (JSONException e) { v = r.optString("ok"); }
                try { ok.take(v == JSONObject.NULL ? null : v); } catch (Exception e) { answer.accept(error(why(e))); }
            } else if (r != null) fail.accept(r.optString("error"));
            else if (t.loads != loads && waited > 1000) fail.accept("the page changed before it answered");
            else if (waited > JS_S * 1000) fail.accept("the page didn't answer in " + (int) JS_S + " s");
            else main.postDelayed(() -> look(t, key, secret, id, loads, started, answer, ok, fail), 15);
        });
    }

    // What's asked: what changes the page is done in the order it came, one at a time.

    void take(String name, JSONObject m, Consumer<JSONObject> answer) {
        Op op = ops.get(name);
        if (op == null) { answer.accept(error("no such request: " + name)); return; }
        if (DIFFED.contains(name) && !m.optBoolean("from_pane")) op = diffed(op);
        if (!INPUT.contains(name)) { begin(op, m, once(answer)); return; }
        queue.add(new Asked(op, m, answer));
        if (queue.size() == 1) next();
    }

    private static Consumer<JSONObject> once(Consumer<JSONObject> answer) {
        boolean[] done = {false};
        return r -> { if (done[0]) return; done[0] = true; answer.accept(r); };
    }

    private static void begin(Op op, JSONObject m, Consumer<JSONObject> answer) { try { op.run(m, answer); } catch (Exception e) { answer.accept(error(why(e))); } }

    private void next() {
        Asked a = queue.peek();
        if (a == null || a == doing) return;
        doing = a;
        begin(a.op, a.m, once(r -> {
            a.answer.accept(r);
            if (queue.peek() == a) { queue.poll(); main.post(this::next); }
        }));
    }

    /** Its answer says what changed on the page meanwhile, if the page can. */
    private Op diffed(Op op) {
        return (m, answer) -> {
            Tab t = tab(m);
            List<String> in = frames(m);
            Consumer<Object> start = sid -> begin(op, m, r -> {
                if (!(sid instanceof String) || r.has("error") || t.closed) { answer.accept(r); return; }
                js(t, "return await em.changes(" + q((String) sid) + ", " + CAME + ")", x -> answer.accept(r), in, (text, f) -> answer.accept(with(r, "changed", nullable(text))), false, w -> answer.accept(r));
            });
            boolean[] begun = {false};
            Consumer<Object> only = sid -> { if (!begun[0]) { begun[0] = true; start.accept(sid); } };
            js(t, "return em.snap()", x -> only.accept(null), in, (sid, f) -> only.accept(sid), false, w -> only.accept(null));
        };
    }

    /** The frames it works in, outermost first; null, the page itself. A ref in a frame says which. */
    private static List<String> frames(JSONObject m) {
        String ref = m.isNull("ref") ? "" : m.optString("ref"), in = m.isNull("frame") ? "" : m.optString("frame").trim();
        need(ref.isEmpty() || ref.contains(".") || in.isEmpty(), ref + " is the page's own, not a frame's: a ref inside a frame is ref_N.M, as read_page and find give it (it needs no frame)");
        if (!ref.isEmpty()) return ref.contains(".") ? Collections.singletonList(ref.substring(0, ref.lastIndexOf('.'))) : null;
        List<String> out = new ArrayList<>();
        for (String p : in.split(">>")) if (!p.trim().isEmpty()) out.add(p.trim());
        return out.isEmpty() ? null : out;
    }

    private void closeTab(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        if (b.all.size() == 1) b.open("about:blank");
        b.close(t);
        reads.remove(t.id);
        scales.remove(t.id);
        answer.accept(said("closed", t.id, "tabs", tabs()));
    }

    private void navigate(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        String url = m.optString("url");
        switch (url) {
            case "back": t.web.goBack(); break;
            case "forward": t.web.goForward(); break;
            case "reload": t.web.reload(); break;
            default: t.web.loadUrl(address(url));
        }
        settle(t, m, answer, null);
    }

    // Looking.

    private void shown(Tab t, Consumer<JSONObject> answer, Shown then) {
        js(t, "return {w: innerWidth, h: innerHeight}", answer, null, (v, f) -> {
            JSONObject o = (JSONObject) v;
            double w = Math.max(1, o.optDouble("w")), h = Math.max(1, o.optDouble("h"));
            main.postDelayed(() -> {
                if (t.closed || t.web.getWidth() <= 0 || t.web.getHeight() <= 0) { answer.accept(error("no screenshot: the page isn't laid out")); return; }
                try { then.at(w, h, t.web.getWidth() / w); } catch (Exception e) { answer.accept(error("no screenshot: " + why(e))); }
            }, 120);
        });
    }

    private static String jpeg(Bitmap p, int quality) {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        p.compress(Bitmap.CompressFormat.JPEG, quality, out);
        p.recycle();
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP);
    }

    private static int px(double d) { return Math.max(1, (int) Math.round(d)); }

    private void screenshot(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        shown(t, answer, (w, h, k) -> {
            double asked = num(m, "width", 0), scale = Math.min(1, asked > 0 ? Math.max(100, asked) / w : SHOT_MAX / Math.max(w, h));
            int pw = px(w * scale), ph = px(h * scale);
            String image = jpeg(Hand.picture(t.web, 0, 0, t.web.getWidth(), t.web.getHeight(), pw, ph), SHOT_QUALITY);
            scales.put(t.id, scale);
            answer.accept(with(describe(t), "image", image, "mime", "image/jpeg", "width", pw, "height", ph, "note", "x and y for click, scroll and zoom are this picture's pixels"));
        });
    }

    /** Part of the last screenshot at the page's own detail: what x and y are in stays the screenshot's. */
    private void zoom(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        JSONArray r = m.optJSONArray("region");
        need(r != null && r.length() == 4 && r.optDouble(2) > r.optDouble(0) && r.optDouble(3) > r.optDouble(1), "zoom needs a region: [x0, y0, x1, y1], the screenshot's pixels, x1 past x0, y1 past y0");
        Double scale = scales.get(t.id);
        need(scale != null, "zoom is of a screenshot's region: take one first");
        shown(t, answer, (w, h, k) -> {
            double x0 = Math.max(0, r.getDouble(0) / scale), y0 = Math.max(0, r.getDouble(1) / scale), x1 = Math.min(w, r.getDouble(2) / scale), y1 = Math.min(h, r.getDouble(3) / scale);
            if (x1 - x0 < 1 || y1 - y0 < 1) { answer.accept(error("that region is off the page (the screenshot is " + px(w * scale) + " by " + px(h * scale) + ")")); return; }
            double pw = (x1 - x0) * k, ph = (y1 - y0) * k, fit = Math.min(1, ZOOM_MAX / Math.max(pw, ph));
            int ow = px(pw * fit), oh = px(ph * fit);
            JSONArray region = new JSONArray();
            for (int i = 0; i < 4; i++) region.put(Math.round(r.getDouble(i)));
            answer.accept(with(describe(t), "image", jpeg(Hand.picture(t.web, x0 * k, y0 * k, pw, ph, ow, oh), ZOOM_QUALITY), "mime", "image/jpeg", "width", ow, "height", oh, "region", region,
                "note", "x and y for click and scroll are still the screenshot's pixels"));
        });
    }

    /** The page as a PDF, in its answer: the Bot's host writes it. Nothing's kept here. */
    private void savePdf(JSONObject m, Consumer<JSONObject> answer) throws Exception {
        Tab t = tab(m);
        File f = File.createTempFile("page-", ".pdf", t.web.getContext().getCacheDir());
        android.print.PdfWriter.write(t.web.createPrintDocumentAdapter(t.title().isEmpty() ? "page" : t.title()), f, why -> main.post(() -> {
            try {
                if (why != null || f.length() == 0) answer.accept(error("no PDF: " + (why != null ? why : "the PDF came out empty")));
                else answer.accept(with(describe(t), "bytes", f.length(), "data", Base64.encodeToString(Files.readAllBytes(f.toPath()), Base64.NO_WRAP)));
            } catch (Exception e) { answer.accept(error("no PDF: " + why(e))); }
            finally { f.delete(); }
        }));
    }

    private static String sha(String s) throws Exception {
        return Base64.encodeToString(MessageDigest.getInstance("SHA-256").digest(s.getBytes(StandardCharsets.UTF_8)), Base64.NO_WRAP);
    }

    private void readPage(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        String ref = m.isNull("ref") ? "" : m.optString("ref");
        js(t, "return em.read(" + (ref.isEmpty() ? "document.body" : "em.get(" + q(ref) + ")") + ", " + m.optString("filter").equals("all") + ", " + most(m, "max_chars", 30000) + ", " + (ref.isEmpty() ? "1" : "null") + ")", answer, frames(m), (v, f) -> {
            JSONObject got = (JSONObject) v;
            String text = got.optString("text");
            if (got.optBoolean("cut")) text += "\n(… cut short: read a part with ref_id, or look with find)";
            int above = got.optInt("above"), below = got.optInt("below");
            if (above > 0 || below > 0) text += "\n(Not listed: " + (above > 0 ? above + " elements above" : "") + (above > 0 && below > 0 ? " and " + below + " below" : below > 0 ? below + " elements below" : "")
                + ", more than a screen from what's shown. Scroll, or find, reaches them.)";
            if (text.contains("- iframe ")) text += "\n(What's in a frame isn't listed: give frame (its ref) to read_page, find, get_page_text, type, scroll or javascript_tool, and they work in it. Refs inside a frame need no frame.)";
            // (the same again is said once, not given twice; asked for once more, it's given)
            String seen = t.url() + "\n" + m.optString("filter") + "\n" + ref + "\n" + m.optString("frame") + "\n" + m.optInt("max_chars") + "\n" + sha(text);
            if (seen.equals(reads.get(t.id))) {
                reads.remove(t.id);
                text = "Unchanged since your last read_page of this tab. (Read again if you no longer have it.)";
            } else reads.put(t.id, seen);
            answer.accept(with(describe(t), "page", text));
        });
    }

    private void find(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        need(!m.optString("query").trim().isEmpty(), "find needs a query");
        js(t, "return em.find(" + q(m.optString("query")) + ", " + most(m, "limit", 10) + ")", answer, frames(m), (v, f) -> {
            JSONObject o = (JSONObject) v, r = with(describe(t), "found", o.optJSONArray("found") == null ? new JSONArray() : o.optJSONArray("found"));
            answer.accept(o.optBoolean("partly") ? with(r, "note", "nothing matches every word: the closest") : r);
        });
    }

    private void getText(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        int cap = most(m, "max_chars", 50000);
        js(t, "const el = document.querySelector('main, article, [role=main]') || document.body; const t = (el.innerText || ''); return t.length > " + cap + " ? t.slice(0, " + cap + ") + '\\n(… ' + (t.length - " + cap + ") + ' more characters)' : t",
            answer, frames(m), (v, f) -> answer.accept(with(describe(t), "text", v == null ? "" : v)));
    }

    /** Run as a REPL runs it: its last expression's value, `await` anywhere. The first way of reading it that compiles is run. */
    private void javascript(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        List<String> in = frames(m);
        if (!m.has("text")) { js(t, m.optString("code"), answer, in, (v, f) -> answer.accept(with(describe(t), "result", nullable(v))), true, null); return; }
        List<String> bodies = bodies(m.optString("text"));
        js(t, "const bodies = " + new JSONArray(bodies) + ", AF = (async () => {}).constructor; let why = null; for (let i = 0; i < bodies.length; i++) { try { new AF(bodies[i]); return {at: i}; } catch (e) {"
            + " if (!(e instanceof SyntaxError)) return {unchecked: true}; why = String(e); } } return {why}", answer, null, (v, f) -> {
            JSONObject o = (JSONObject) v;
            if (has(o, "at")) ran(t, bodies, o.getInt("at"), false, in, answer);
            else if (o.optBoolean("unchecked")) ran(t, bodies, 0, true, in, answer);
            else answer.accept(error(o.optString("why", "SyntaxError")));
        }, true, null);
    }

    private void ran(Tab t, List<String> bodies, int i, boolean trying, List<String> in, Consumer<JSONObject> answer) {
        js(t, repl.replace("BODY", bodies.get(i)), answer, in, (v, f) -> {
            boolean threw = v instanceof JSONObject && ((JSONObject) v).length() == 1 && ((JSONObject) v).has(THREW);
            answer.accept(threw ? error(((JSONObject) v).optString(THREW)) : with(describe(t), "result", nullable(v)));
        }, true, w -> { if (trying && w.contains("SyntaxError") && i + 1 < bodies.size()) ran(t, bodies, i + 1, true, in, answer); else answer.accept(error(w)); });
    }

    // Doing.

    /** Where a ref's middle is, scrolled to first, or x and y as the last screenshot had them: the page's CSS pixels. */
    private void point(Tab t, JSONObject m, Consumer<JSONObject> answer, Point then) {
        String ref = m.isNull("ref") ? "" : m.optString("ref");
        if (!ref.isEmpty()) {
            js(t, "const el = em.get(" + q(ref) + "), c = await em.centre(el), h = em.hit(el, c.x, c.y); return {x: h.x, y: h.y, covered: h.at ? null : h.by ? em.line(h.by, 0) : 'nothing: it is off the page', iw: innerWidth, ih: innerHeight}", answer, frames(m), (v, f) -> {
                JSONObject o = (JSONObject) v;
                double x = f[0] + f[2] * Math.max(0, Math.min(o.getDouble("iw"), o.getDouble("x"))), y = f[1] + f[3] * Math.max(0, Math.min(o.getDouble("ih"), o.getDouble("y")));
                String covered = o.isNull("covered") ? null : o.optString("covered");
                js(t, "return innerWidth", answer, null, (iw, g) -> then.at(x, y, covered, per(t, iw)));
            });
        } else {
            need(has(m, "x") && has(m, "y"), "a ref, or x and y, says where");
            double scale = scale(t, m), x = m.optDouble("x") / scale, y = m.optDouble("y") / scale;
            js(t, "return innerWidth", answer, null, (iw, f) -> then.at(x, y, null, per(t, iw)));
        }
    }

    private double scale(Tab t, JSONObject m) { Double s = scales.get(t.id); return m.optBoolean("css") || s == null ? 1 : s; }
    private static double per(Tab t, Object innerWidth) { return t.web.getWidth() / Math.max(1, ((Number) innerWidth).doubleValue()); }

    private void click(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        List<String> mods = new ArrayList<>();
        JSONArray a = m.optJSONArray("modifiers");
        for (int i = 0; a != null && i < a.length(); i++) mods.add(a.optString(i));
        point(t, m, answer, (x, y, covered, k) -> {
            // (`press`: which one of a click's this is, from a browser's own page)
            int count = m.optInt("press") > 0 ? 1 : Math.max(1, m.optInt("count", 1));
            b.pointer.click(t.id, x, y, count);
            Hand.click(t.web, (float) (x * k), (float) (y * k), m.optString("button"), count, mods, () -> {
                double s = scale(t, m);
                JSONObject more = said("clicked", new JSONArray(Arrays.asList(Math.round(x * s), Math.round(y * s))));
                settle(t, m, answer, covered == null ? more : with(more, "covered_by", covered));
            });
        });
    }

    private void drag(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        double scale = scale(t, m);
        JSONArray raw = m.optJSONArray("path");
        List<double[]> path = new ArrayList<>();
        for (int i = 0; raw != null && i < raw.length(); i++) { JSONArray p = raw.optJSONArray(i); if (p != null && p.length() == 2) path.add(new double[] {p.optDouble(0) / scale, p.optDouble(1) / scale}); }
        need(path.size() >= 2, "a drag needs a path of two points at least");
        js(t, "return innerWidth", answer, null, (iw, f) -> {
            double k = per(t, iw);
            b.pointer.drag(t.id, path);
            List<float[]> on = new ArrayList<>();
            for (double[] p : path) on.add(new float[] {(float) (p[0] * k), (float) (p[1] * k)});
            Hand.drag(t.web, on, () -> settle(t, m, answer, said("dragged", path.size())));
        });
    }

    private void hover(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        point(t, m, answer, (x, y, covered, k) -> {
            b.pointer.hover(t.id, x, y);
            Hand.move(t.web, (float) (x * k), (float) (y * k));
            main.postDelayed(() -> answer.accept(describe(t)), 80);
        });
    }

    /** What's selected, never a password's; `cut`: taken out of the page too. */
    private void copy(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        js(t, "const el = document.activeElement; let text = ''; if (el && el.type === 'password') return ''; if (el && 'value' in el && typeof el.selectionStart === 'number') text = el.value.slice(el.selectionStart, el.selectionEnd);"
            + " else text = String(getSelection()); if (text && " + m.optBoolean("cut") + ") document.execCommand('delete'); return text", answer, null, (v, f) -> answer.accept(with(describe(t), "text", v == null ? "" : v)));
    }

    private void paste(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        js(t, "const text = " + q(m.optString("text")) + ", el = document.activeElement; const data = new DataTransfer(); data.setData('text/plain', text);"
            + " const ev = new ClipboardEvent('paste', {clipboardData: data, bubbles: true, cancelable: true}); if (!(el || document.body).dispatchEvent(ev)) return true; if (!em.editable(el)) return false;"
            + " if (!document.execCommand('insertText', false, text) && 'value' in el) em.setValue(el, el.value.slice(0, el.selectionStart) + text + el.value.slice(el.selectionEnd)); return true",
            answer, null, (v, f) -> answer.accept(with(describe(t), "pasted", Boolean.TRUE.equals(v))));
    }

    /** A key at a time, as a keyboard types; a character no key makes is put in as the page's own editing would. */
    private void type(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        List<String> in = frames(m);
        String aim = "em.typed = em.aim(" + arg(m, "ref") + ", " + arg(m, "query") + "); return true";
        // (a person's own keys go wherever the page has them)
        if (m.optBoolean("anywhere")) aim = "const el = document.activeElement; em.typed = em.editable(el) ? el : null; return true";
        js(t, aim, answer, in, (v, f) -> typed(t, m.optString("text"), 0, in, answer));
    }

    private static String arg(JSONObject m, String k) { return m.isNull(k) || m.optString(k).isEmpty() ? "null" : q(m.optString(k)); }

    private void typed(Tab t, String text, int i, List<String> in, Consumer<JSONObject> answer) {
        if (t.closed) { answer.accept(error(gone(t))); return; }
        if (i >= text.length()) {
            main.postDelayed(() -> js(t, "const el = em.typed; if (!el || !el.isConnected) return null; const v = 'value' in el ? String(el.value) : el.textContent; return v.length > 2000 ? v.slice(0, 2000) + '…' : v", answer, in,
                (v, f) -> answer.accept(v != null ? with(describe(t), "value", v) : with(describe(t), "note", "the field's gone (the page changed)"))), SETTLE);
            return;
        }
        // (a pair is one character)
        int n = Character.charCount(text.codePointAt(i));
        String ch = text.substring(i, i + n);
        boolean did = n == 1;
        if (ch.equals("\n")) Hand.key(t.web, "Enter", Collections.emptyList()); else did = did && Hand.type(t.web, ch.charAt(0));
        if (did) main.postDelayed(() -> typed(t, text, i + n, in, answer), TYPE_GAP);
        else js(t, "const ch = " + q(ch) + ", el = em.typed; if (!(el ? el.ownerDocument : document).execCommand('insertText', false, ch) && el) { if ('value' in el) em.setValue(el, el.value + ch); else el.textContent += ch; } return true",
            answer, in, (v, f) -> main.postDelayed(() -> typed(t, text, i + n, in, answer), TYPE_GAP));
    }

    private static final String[] NAMES = {"return", "Enter", "enter", "Enter", "esc", "Escape", "escape", "Escape", "tab", "Tab", "backspace", "Backspace", "delete", "Delete", "del", "Delete", "space", "Space", "up", "Up", "down", "Down",
        "left", "Left", "right", "Right", "home", "Home", "end", "End", "pageup", "PageUp", "pagedown", "PageDown"};
    private static final String[] MODS = {"shift", "shift", "ctrl", "ctrl", "control", "ctrl", "alt", "alt", "option", "alt", "cmd", "cmd", "command", "cmd", "meta", "cmd", "super", "cmd"};

    private static String named(String[] of, String k) { for (int i = 0; i < of.length; i += 2) if (of[i].equalsIgnoreCase(k)) return of[i + 1]; return null; }

    private void key(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        String keys = m.optString("keys").trim();
        need(!keys.isEmpty(), "key needs keys: Enter, Tab, cmd+a, Escape, …");
        pressed(t, new ArrayDeque<>(Arrays.asList(keys.split("\\s+"))), m, answer);
    }

    private void pressed(Tab t, Deque<String> left, JSONObject m, Consumer<JSONObject> answer) {
        String combo = left.poll();
        if (combo == null) { settle(t, m, answer, null); return; }
        // ("+" itself, and ctrl++)
        int cut = combo.endsWith("+") ? combo.length() - 1 : combo.lastIndexOf('+') + 1;
        String k = combo.substring(cut), name = named(NAMES, k);
        Set<String> mods = new TreeSet<>();
        for (String p : combo.substring(0, cut).split("\\+")) if (named(MODS, p) != null) mods.add(named(MODS, p));
        if (name != null) k = name;
        else if (k.length() == 1 && Character.isUpperCase(k.charAt(0))) { k = k.toLowerCase(Locale.ROOT); mods.add("shift"); }
        try { Hand.key(t.web, k, new ArrayList<>(mods)); } catch (IllegalArgumentException e) { answer.accept(error(why(e))); return; }
        main.postDelayed(() -> pressed(t, left, m, answer), KEY_GAP);
    }

    /** The wheel over a ref, a place or the page's middle: what's under it scrolls. */
    private void scroll(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        List<String> in = frames(m);
        // (what's in view is taken first: scrolling to a ref may bring things into view itself)
        js(t, "return {sid: em.snap(), x: innerWidth / 2, y: innerHeight / 2}", answer, in, (v, f) -> {
            JSONObject o = (JSONObject) v;
            String sid = String.valueOf(o.opt("sid"));
            if (!(m.isNull("ref") || m.optString("ref").isEmpty()) || has(m, "x"))
                point(t, m, answer, (x, y, covered, k) -> js(t, "return null", answer, in, (none, now) -> wheel(t, m, sid, x, y, k, now, in, answer)));
            else js(t, "return innerWidth", answer, null, (iw, g) -> wheel(t, m, sid, f[0] + f[2] * o.getDouble("x"), f[1] + f[3] * o.getDouble("y"), per(t, iw), f, in, answer));
        });
    }

    private void wheel(Tab t, JSONObject m, String sid, double x, double y, double k, double[] f, List<String> in, Consumer<JSONObject> answer) {
        int dx = m.optInt("dx", 0), dy = has(m, "dy") ? m.optInt("dy") : 600;
        b.pointer.scroll(t.id, x, y, dx, dy);
        String under = "let el = document.elementFromPoint(" + (x - f[0]) / (f[2] == 0 ? 1 : f[2]) + ", " + (y - f[1]) / (f[3] == 0 ? 1 : f[3]) + "); while (el && el !== document.body && el !== document.documentElement"
            + " && !(el.scrollHeight > el.clientHeight + 2 && /(auto|scroll)/.test(getComputedStyle(el).overflowY)) && !(el.scrollWidth > el.clientWidth + 2 && /(auto|scroll)/.test(getComputedStyle(el).overflowX))) el = el.parentElement;"
            + " const inner = !!el && el !== document.body && el !== document.documentElement; const s = inner ? el : document.scrollingElement;";
        js(t, under + " return inner", answer, in, (inner, g) -> {
            Hand.wheel(t.web, (float) (x * k), (float) (y * k), dx, dy, (float) k);
            main.postDelayed(() -> js(t, under + " await em.sleep(120); const came = await em.changes(" + q(sid) + ", " + CAME + ", true); return {where: {x: s.scrollLeft, y: s.scrollTop, height: s.scrollHeight, inner}, came}", answer, in, (v, h) -> {
                JSONObject o = (JSONObject) v;
                answer.accept(with(describe(t), "scrolled", o.getJSONObject("where"), "by", "wheel", "in_view", o.isNull("came") ? "" : o.optString("came")));
            }), 250);
        });
    }

    /** Some seconds, or till something's on the page (`gone`: till it isn't), looked for every fifth of one. */
    private void await(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        long started = SystemClock.uptimeMillis();
        String key = null;
        for (String k : new String[] {"text", "selector", "ref"}) if (!m.isNull(k) && !m.optString(k).isEmpty()) key = k;
        if (key == null) { main.postDelayed(() -> answer.accept(with(describe(t), "waited", since(started))), (long) (1000 * Math.max(0, Math.min(WAIT_MOST, num(m, "seconds", 1))))); return; }
        double asked = num(m, "timeout", WAIT_S);
        met(t, m, said(key, m.optString(key)), m.optString(key), asked > 0 ? Math.min(WAIT_MOST, asked) : WAIT_S, started, answer);
    }

    private static double since(long started) { return ((SystemClock.uptimeMillis() - started) / 100) / 10.0; }

    private void met(Tab t, JSONObject m, JSONObject want, String what, double most, long started, Consumer<JSONObject> answer) {
        boolean gone = m.optBoolean("gone");
        Runnable again = () -> {
            if (t.closed) answer.accept(error(gone(t)));
            else if (since(started) >= most) answer.accept(error(q(what) + (gone ? " was still there after " : " didn't show in ") + Math.round(most) + " s"));
            else main.postDelayed(() -> met(t, m, want, what, most, started, answer), 200);
        };
        js(t, "return em.met(" + want + ")", x -> again.run(), frames(m), (v, f) -> {
            if (v instanceof String) answer.accept(error((String) v));
            else if (Boolean.TRUE.equals(v) != gone) answer.accept(with(describe(t), "waited", since(started)));
            else again.run();
        }, false, w -> again.run());
    }

    private void console(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        String p = m.optString("pattern");
        Predicate<String> like;
        try { like = Pattern.compile(p).asPredicate(); } catch (PatternSyntaxException e) { like = s -> s.contains(p); }
        List<JSONObject> got = new ArrayList<>();
        for (JSONObject o : t.console) if (like.test(o.optString("text")) && (!m.optBoolean("onlyErrors") || o.optString("level").equals("error"))) got.add(o);
        got = got.subList(Math.max(0, got.size() - most(m, "limit", 100)), got.size());
        if (m.optBoolean("clear")) t.console.clear();
        answer.accept(with(describe(t), "console", new JSONArray(got)));
    }

    private void network(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        js(t, "const p = " + q(m.optString("urlPattern")) + ", K = Symbol.for('emission.network'); const since = window[K] ?? -1; const got = [...performance.getEntriesByType('navigation'), ...performance.getEntriesByType('resource')]"
            + ".filter(e => e.startTime > since && (!p || e.name.includes(p))).slice(-" + most(m, "limit", 100) + ").map(e => ({url: e.name, type: e.initiatorType || e.entryType, status: e.responseStatus || null, ms: Math.round(e.duration), bytes: e.transferSize || null}));"
            + " if (" + m.optBoolean("clear") + ") window[K] = performance.now(); return got", answer, null, (v, f) -> answer.accept(with(describe(t), "requests", v == null ? new JSONArray() : v)));
    }

    private void resize(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        int w = m.optInt("width"), h = m.optInt("height");
        need(w >= 200 && w <= WIDEST && h >= 200 && h <= TALLEST, "width between 200 and " + WIDEST + ", height between 200 and " + TALLEST);
        if (m.optBoolean("fit")) { answer.accept(with(describe(t), "size", JSONObject.NULL)); return; }
        b.size(new int[] {w, h});
        main.postDelayed(() -> js(t, "return {width: innerWidth, height: innerHeight}", answer, null, (v, f) -> answer.accept(with(describe(t), "size", v, "note", "on the phone's screen, the page is shown shrunk to fit"))), 300);
    }

    private void formInput(JSONObject m, Consumer<JSONObject> answer) {
        Tab t = tab(m);
        String ref = m.optString("ref"), one = new JSONArray(Collections.singletonList(nullable(m.opt("value")))).toString();
        need(!ref.isEmpty(), "form_input needs the field's ref");
        js(t, "const el = em.get(" + q(ref) + "), v = " + one + "[0]; if (el.tagName === 'SELECT') { const o = [...el.options].find(o => o.value === String(v) || o.text.trim() === String(v));"
            + " if (!o) throw new Error('no option ' + v + ': ' + [...el.options].map(o => o.text.trim()).join(', ')); em.setValue(el, o.value); return o.text.trim(); }"
            + " if (el.type === 'checkbox' || el.type === 'radio') { const want = v === true || v === 'true' || v === 'on' || v === 1; if (el.checked !== want) el.click(); return el.checked; }"
            + " if (!['INPUT', 'TEXTAREA'].includes(el.tagName)) throw new Error(" + q(ref) + " + ' is a ' + el.tagName.toLowerCase() + ', not a field'); em.setValue(el, String(v ?? '')); return el.value",
            answer, frames(m), (v, f) -> answer.accept(with(describe(t), "value", nullable(v))));
    }

    /** What's typed as an address: a URL as it is, a host with its scheme, anything else searched for. */
    static String address(String raw) {
        String s = raw.trim();
        if (s.isEmpty()) return HOME;
        if (s.contains("://") || s.startsWith("about:") || s.startsWith("file:") || s.startsWith("data:")) return s;
        if (!s.contains(" ") && !s.startsWith("/") && !s.startsWith("~")) {
            String host = null;
            try { host = new URI("http://" + s).getHost(); } catch (java.net.URISyntaxException none) { }
            if (host != null) {
                if (host.startsWith("[") || host.matches("\\d{1,3}(\\.\\d{1,3}){3}") || host.equals("localhost") || host.endsWith(".localhost")) return "http://" + s;
                if (host.contains(".")) return "https://" + s;
            }
        }
        try { return SEARCH + URLEncoder.encode(s, "UTF-8"); } catch (java.io.UnsupportedEncodingException e) { return HOME; }
    }

    /** Ways to read it as a function's body, in turn: all one expression; the statements before the last, and it returned; all of it, returning nothing. */
    static List<String> bodies(String raw) {
        String s = raw.trim().replaceAll("[;\\s]+$", "");
        TreeSet<Integer> splits = new TreeSet<>();
        int depth = 0, i = 0, n = s.length();
        while (i < n) {
            char c = s.charAt(i);
            if (c == '\'' || c == '"' || c == '`') {
                int j = i + 1;
                while (j < n && s.charAt(j) != c) j += s.charAt(j) == '\\' ? 2 : 1;
                i = j + 1;
                continue;
            }
            if (s.startsWith("//", i)) { int e = s.indexOf('\n', i); i = e < 0 ? n : e; continue; }
            if (s.startsWith("/*", i)) { int e = s.indexOf("*/", i + 2); i = e < 0 ? n : e + 2; continue; }
            if ("([{".indexOf(c) >= 0) depth++;
            else if (")]}".indexOf(c) >= 0) { depth = Math.max(0, depth - 1); if (c == '}' && depth == 0) splits.add(i + 1); }
            else if (depth == 0 && c == ';') splits.add(i + 1);
            else if (depth == 0 && c == '\n') {
                String before = s.substring(0, i).trim(), after = s.substring(i).trim();
                if (!before.isEmpty() && !after.isEmpty() && "+-*/%&|^.,?:=<>([{!~".indexOf(before.charAt(before.length() - 1)) < 0 && "+-*/%&|^.,?:=<>)]}([`".indexOf(after.charAt(0)) < 0) splits.add(i + 1);
            }
            i++;
        }
        List<String> out = new ArrayList<>();
        out.add("return (" + s + "\n);");
        Set<String> lasts = new HashSet<>();
        for (int at : splits.descendingSet()) {
            if (at > n) continue;
            String last = s.substring(at).trim();
            if (!last.isEmpty() && lasts.size() < SPLITS && lasts.add(last)) out.add(s.substring(0, at) + "\nreturn (" + last + "\n);");
        }
        out.add(s);
        return out;
    }
}
