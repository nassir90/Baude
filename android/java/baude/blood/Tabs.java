package baude.blood;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.ConsoleMessage;
import android.webkit.CookieManager;
import android.webkit.GeolocationPermissions;
import android.webkit.HttpAuthHandler;
import android.webkit.JsPromptResult;
import android.webkit.JsResult;
import android.webkit.PermissionRequest;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.URLUtil;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.BiConsumer;
import java.util.function.Consumer;
import java.util.function.Function;
import org.json.JSONException;
import org.json.JSONObject;

/** A Bot's pages on the phone: its tabs, each a WebView, the one in front shown with the Bot's pointer over it, and what they're waiting on. */
final class Tabs extends FrameLayout {
    private static final SecureRandom RANDOM = new SecureRandom();
    /** This run's tabs, apart from another's: a chat remembers the tab it used. */
    private static final String RUN = String.format(Locale.ROOT, "-%04x", RANDOM.nextInt(0x10000));

    static String nonce() {
        byte[] b = new byte[12];
        RANDOM.nextBytes(b);
        StringBuilder s = new StringBuilder();
        for (byte x : b) s.append(String.format(Locale.ROOT, "%02x", x));
        return s.toString();
    }

    static final class Tab {
        final String id;
        final WebView web;
        /** Where the page script's kept in its page now, and what its answers carry: made again for each page, so one that isn't the script's is seen. */
        String key = nonce(), secret = nonce();
        boolean loading, closed;
        int progress, loads;
        final List<JSONObject> console = new ArrayList<>();
        final Set<String> visited = new LinkedHashSet<>();
        Tab(String id, WebView web) { this.id = id; this.web = web; }
        String url() { String u = web.getUrl(); return u == null ? "" : u; }
        String title() { String t = web.getTitle(); return t == null || t.equals(web.getUrl()) || t.equals("about:blank") ? "" : t; }
    }

    static final class Waiting {
        final JSONObject about; final Tab tab; final Consumer<JSONObject> answer;
        Waiting(JSONObject about, Tab tab, Consumer<JSONObject> answer) { this.about = about; this.tab = tab; this.answer = answer; }
    }

    final Map<String, Tab> all = new LinkedHashMap<>();
    final Map<String, Waiting> waiting = new LinkedHashMap<>();
    final List<JSONObject> downloads = new ArrayList<>();
    final Pointer pointer;
    Tab front;
    /** What's put in each page as it starts loading. */
    Function<Tab, String> early;
    /** A tab opened or closed, by a page or anyone: "opened", "closed". */
    BiConsumer<Tab, String> changed = (t, how) -> { };
    /** A person's touch: the Bot's goes straight to its page. */
    Runnable touched = () -> { };
    /** What a page waits on is there, or gone. */
    Runnable asked = () -> { };
    private final FrameLayout pages;
    private final Handler main = new Handler(Looper.getMainLooper());
    private int made, prompts;
    private int[] size;

    Tabs(Context c, int accent) {
        super(c);
        pages = new FrameLayout(c);
        pointer = new Pointer(c, accent);
        pointer.k = getResources().getDisplayMetrics().density;
        pages.addView(pointer, new LayoutParams(-1, -1));
        addView(pages, new LayoutParams(-1, -1));
    }

    /** The page laid out at a size the Bot asked for, CSS pixels, and shown shrunk to fit; null, the screen's own. */
    void size(int[] to) { size = to; requestLayout(); }

    @Override public boolean dispatchTouchEvent(MotionEvent e) {
        if (e.getActionMasked() == MotionEvent.ACTION_DOWN) touched.run();
        return super.dispatchTouchEvent(e);
    }

    @Override protected void onMeasure(int ws, int hs) {
        int w = MeasureSpec.getSize(ws), h = MeasureSpec.getSize(hs);
        float d = getResources().getDisplayMetrics().density;
        int pw = size == null ? w : (int) (size[0] * d), ph = size == null ? h : (int) (size[1] * d);
        pages.measure(MeasureSpec.makeMeasureSpec(pw, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(ph, MeasureSpec.EXACTLY));
        float fit = size == null ? 1 : Math.min(1, Math.min((float) w / pw, (float) h / ph));
        pages.setPivotX(0); pages.setPivotY(0);
        pages.setScaleX(fit); pages.setScaleY(fit);
        setMeasuredDimension(w, h);
    }

    @Override protected void onLayout(boolean was, int l, int t, int r, int b) {
        int left = Math.max(0, Math.round((r - l - pages.getMeasuredWidth() * pages.getScaleX()) / 2));
        pages.layout(left, 0, left + pages.getMeasuredWidth(), pages.getMeasuredHeight());
    }

    Tab open(String url) { return open(url, null); }

    private Tab open(String url, WebView.WebViewTransport into) {
        Tab t = new Tab("phone" + ++made + RUN, new WebView(getContext()));
        setUp(t);
        all.put(t.id, t);
        select(t);
        if (into != null) into.setWebView(t.web); else t.web.loadUrl(url);
        return t;
    }

    void select(Tab t) {
        front = t;
        if (t.web.getParent() == null) pages.addView(t.web, pages.getChildCount() - 1, new LayoutParams(-1, -1));
        for (int i = 0; i < pages.getChildCount(); i++) { View v = pages.getChildAt(i); if (v instanceof WebView) v.setVisibility(v == t.web ? VISIBLE : INVISIBLE); }
        pointer.shown = t.id;
        pointer.invalidate();
    }

    void close(Tab t) {
        int at = new ArrayList<>(all.keySet()).indexOf(t.id);
        t.closed = true;
        all.remove(t.id);
        for (Map.Entry<String, Waiting> e : new ArrayList<>(waiting.entrySet())) if (e.getValue().tab == t) {
            waiting.remove(e.getKey());
            e.getValue().answer.accept(said("accept", false));
        }
        asked.run();
        ViewGroup in = (ViewGroup) t.web.getParent();
        if (in != null) in.removeView(t.web);
        t.web.destroy();
        if (front == t) {
            // (the one after it is in front then, or before if it was the last)
            List<Tab> left = new ArrayList<>(all.values());
            if (left.isEmpty()) front = null; else select(left.get(Math.min(Math.max(0, at), left.size() - 1)));
        }
        changed.accept(t, "closed");
    }

    List<JSONObject> prompts(Tab t) {
        List<JSONObject> out = new ArrayList<>();
        for (Waiting w : waiting.values()) if (t == null || w.tab == t) out.add(w.about);
        return out;
    }

    void answer(JSONObject m) {
        String id = m.optString("id");
        if (id.isEmpty() && waiting.size() == 1) id = waiting.keySet().iterator().next();
        Waiting w = waiting.remove(id);
        if (w == null) throw new IllegalArgumentException("no such prompt waiting: prompts lists them");
        asked.run();
        w.answer.accept(m);
    }

    /** An object of pairs: a name, what it is, a name, … */
    static JSONObject said(Object... pairs) {
        JSONObject o = new JSONObject();
        try { for (int i = 0; i < pairs.length; i += 2) o.put((String) pairs[i], pairs[i + 1]); } catch (JSONException e) { throw new IllegalArgumentException(e); }
        return o;
    }

    private void waits(Tab t, String kind, Consumer<JSONObject> answer, Object... about) {
        String id = "prompt" + ++prompts + "-" + SystemClock.uptimeMillis() % 100000;
        JSONObject a = said(about);
        try { a.put("id", id).put("tab", t.id).put("kind", kind); } catch (JSONException e) { return; }
        waiting.put(id, new Waiting(a, t, answer));
        asked.run();
    }

    /** The sites its tabs have been to that it has cookies for: signed in to, as like as not. */
    Set<String> sites() {
        Set<String> out = new TreeSet<>();
        for (Tab t : all.values()) for (String origin : t.visited) {
            String cookies = CookieManager.getInstance().getCookie(origin), host = Uri.parse(origin).getHost();
            if (cookies == null || cookies.trim().isEmpty() || host == null) continue;
            String[] p = host.toLowerCase(Locale.ROOT).split("\\.");
            int keep = p.length > 2 && p[p.length - 2].length() <= 3 ? 3 : 2;
            out.add(String.join(".", java.util.Arrays.copyOfRange(p, Math.max(0, p.length - keep), p.length)));
        }
        return out;
    }

    private static boolean web(String scheme) { return "http".equalsIgnoreCase(scheme) || "https".equalsIgnoreCase(scheme); }

    @SuppressLint("SetJavaScriptEnabled")
    private void setUp(Tab t) {
        WebView w = t.web;
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        // (the page at its own scale: what the Bot's pixels are)
        s.setSupportZoom(false);
        s.setBuiltInZoomControls(false);
        s.setUseWideViewPort(false);
        s.setLoadWithOverviewMode(false);
        s.setSupportMultipleWindows(true);
        s.setJavaScriptCanOpenWindowsAutomatically(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        s.setGeolocationEnabled(false);
        CookieManager.getInstance().setAcceptThirdPartyCookies(w, true);
        w.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        w.setFocusable(true);
        w.setFocusableInTouchMode(true);
        w.setDownloadListener((url, agent, disposition, mime, length) ->
            downloads.add(said("name", URLUtil.guessFileName(url, disposition, mime), "path", JSONObject.NULL, "error", "downloads aren't kept on the phone")));
        w.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                String k = String.valueOf(r.getUrl().getScheme()).toLowerCase(Locale.ROOT);
                return !(web(k) || k.equals("data") || k.equals("about") || k.equals("blob") || k.equals("javascript"));
            }
            @Override public void onPageStarted(WebView v, String url, Bitmap icon) {
                t.key = nonce();
                t.secret = nonce();
                if (early != null) v.evaluateJavascript(early.apply(t), null);
                t.loading = true;
                t.loads++;
                Uri u = Uri.parse(String.valueOf(url));
                if (web(u.getScheme())) t.visited.add(u.getScheme() + "://" + u.getAuthority());
            }
            @Override public void onPageFinished(WebView v, String url) {
                t.loading = false;
                v.evaluateJavascript("try { performance.setResourceTimingBufferSize(2000) } catch (e) {}", null);
            }
            @Override public void onReceivedHttpAuthRequest(WebView v, HttpAuthHandler h, String host, String realm) {
                waits(t, "sign_in", m -> { if (m.optBoolean("accept", true)) h.proceed(m.optString("user"), m.optString("password")); else h.cancel(); },
                    "host", host, "realm", realm, "failed_before", false);
            }
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) {
                // (its tab goes with it, not the app)
                main.post(() -> { if (!t.closed) close(t); });
                return true;
            }
        });
        w.setWebChromeClient(new WebChromeClient() {
            @Override public void onProgressChanged(WebView v, int p) { t.progress = p; t.loading = p < 100; }
            @Override public boolean onConsoleMessage(ConsoleMessage m) {
                String level;
                switch (m.messageLevel()) {
                    case ERROR: level = "error"; break;
                    case WARNING: level = "warn"; break;
                    case DEBUG: case TIP: level = "debug"; break;
                    default: level = "log";
                }
                String text = m.message() + (level.equals("error") && m.sourceId() != null && !m.sourceId().trim().isEmpty() ? " (" + m.sourceId() + ":" + m.lineNumber() + ")" : "");
                t.console.add(said("level", level, "text", text.substring(0, Math.min(2000, text.length())), "at", System.currentTimeMillis()));
                if (t.console.size() > 300) t.console.remove(0);
                return true;
            }
            @Override public boolean onJsAlert(WebView v, String url, String message, JsResult r) { waits(t, "alert", m -> r.confirm(), "message", message); return true; }
            @Override public boolean onJsConfirm(WebView v, String url, String message, JsResult r) {
                waits(t, "confirm", m -> { if (m.optBoolean("accept", true)) r.confirm(); else r.cancel(); }, "message", message);
                return true;
            }
            @Override public boolean onJsPrompt(WebView v, String url, String message, String first, JsPromptResult r) {
                waits(t, "prompt", m -> { if (m.optBoolean("accept", true)) r.confirm(m.optString("text")); else r.cancel(); }, "message", message, "default", first == null ? "" : first);
                return true;
            }
            @Override public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> to, FileChooserParams p) {
                waits(t, "files", m -> to.onReceiveValue(null), "multiple", p.getMode() == FileChooserParams.MODE_OPEN_MULTIPLE, "folders", false, "note", "files can't be uploaded from the phone: answer it to cancel");
                return true;
            }
            @Override public boolean onCreateWindow(WebView v, boolean dialog, boolean byHand, Message to) {
                if (!(to.obj instanceof WebView.WebViewTransport)) return false;
                Tab n = open(null, (WebView.WebViewTransport) to.obj);
                to.sendToTarget();
                changed.accept(n, "opened");
                return true;
            }
            @Override public void onCloseWindow(WebView gone) { for (Tab x : new ArrayList<>(all.values())) if (x.web == gone) close(x); }
            @Override public void onPermissionRequest(PermissionRequest r) { r.deny(); }
            @Override public void onGeolocationPermissionsShowPrompt(String origin, GeolocationPermissions.Callback c) { c.invoke(origin, false, false); }
        });
    }
}
