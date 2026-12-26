package baude.blood;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.graphics.Insets;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.LocalSocket;
import android.net.LocalSocketAddress;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.os.SystemClock;
import android.text.InputType;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
import android.webkit.WebView;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.Toast;
import baude.blood.Tabs.Tab;
import java.io.BufferedReader;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** A Bot's browser on this phone, as an Emission window is: its bars on the frame, the page set into it, the Bot's pointer over the page. Its person can use it too, and the Bot's told
 *  what they did with its next answer. A process of its own, whose WebView's cookies and sign-ins are that Bot's; it goes on out of sight (BrowserService), and ends once it's closed.
 *  Its words, signs and colours are given it by the app, which has them (client/phone_browser.blood). */
public final class BrowserActivity extends Activity {
    /** What can focus a field in the page. */
    private static final Set<String> QUIET = new java.util.HashSet<>(Arrays.asList("click", "drag", "type", "key", "form_input", "javascript"));
    /** The Bot this process's WebView is started for: it has one's data only. */
    private static String here;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService out = Executors.newSingleThreadExecutor();
    private JSONObject words, look;
    private Tabs tabs;
    private Control control;
    private volatile LocalSocket link;
    private File kept;
    private String keptAs, host, bot;
    private boolean made, noted, suspended, byHand, sessionActs;
    private Boolean serving;
    private int busy;
    private long touchedAt;
    private List<String> again = new ArrayList<>();
    private final Map<Tab, String> asked = new LinkedHashMap<>();
    private final Set<String> hand = new LinkedHashSet<>();
    private EditText address;
    private TextView back, forward, reload, foot;
    private LinearLayout strip, cards;
    private View progress;
    private String drawn = "";
    private Typeface signs, sans;
    private BrowserPasswords passwords;
    private String whose;
    private static final int CSV = 71;

    @Override protected void onCreate(Bundle saved) {
        JSONObject o;
        try { o = new JSONObject(String.valueOf(getIntent().getStringExtra("asked"))); } catch (JSONException e) { super.onCreate(saved); finish(); return; }
        bot = o.optString("bot");
        host = o.optString("host");
        String profile = UUID.nameUUIDFromBytes(("bot:" + bot).getBytes(StandardCharsets.UTF_8)).toString();
        boolean own = profile.equals(here);
        if (!own && here == null) try { WebView.setDataDirectorySuffix("bot-" + profile); own = true; } catch (IllegalStateException started) { }
        super.onCreate(saved);
        // (never shown another Bot's sign-ins)
        if (bot.isEmpty() || !own) { finish(); return; }
        here = profile;
        made = true;
        whose = o.optString("name");
        passwords = new BrowserPasswords(this, profile);
        words = o.optJSONObject("words");
        look = o.optJSONObject("look");
        signs = Typeface.createFromAsset(getAssets(), "fonts/icons.ttf");
        sans = Typeface.createFromAsset(getAssets(), "fonts/inter.ttf");
        kept = new File(getFilesDir(), "browser-" + profile + ".open");
        tabs = new Tabs(this, color("accent"));
        try { control = new Control(tabs, o.optString("name"), asset("page.js"), asset("repl.js"), asset("frame.js"), asset("frame-page.js")); } catch (IOException e) { throw new IllegalStateException(e); }
        tabs.changed = (t, how) -> { if (!byHand && busy == 0) hand.add("a page " + how + " " + t.id); };
        tabs.touched = () -> { touchedAt = SystemClock.uptimeMillis(); if (tabs.front != null) hand.add("touched the page in " + tabs.front.id); };
        tabs.asked = this::cards;
        BrowserService.keep(this, words);
        setContentView(window());
        reopen();
        connect(String.valueOf(getIntent().getStringExtra("socket")));
        main.post(new Runnable() {
            private int n;
            @Override public void run() {
                if (isDestroyed()) return;
                bars();
                if (++n % 5 == 0) keep();
                main.postDelayed(this, 200);
            }
        });
    }

    private String asset(String name) throws IOException {
        try (java.io.InputStream in = getAssets().open("emission/" + name)) {
            java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
            byte[] some = new byte[8192];
            for (int n; (n = in.read(some)) > 0;) b.write(some, 0, n);
            return new String(b.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    // What it looks like.

    private int color(String k) { return (int) look.optLong(k); }
    private String word(String k) { return words.optString(k); }
    private int dp(double d) { return (int) Math.round(d * getResources().getDisplayMetrics().density); }
    private static int faint(int c, double a) { return (c & 0xffffff) | (int) Math.round((c >>> 24) * a) << 24; }
    private static LinearLayout.LayoutParams size(int w, int h, float grow) { return new LinearLayout.LayoutParams(w, h, grow); }

    private GradientDrawable ground(int c, double r) { GradientDrawable g = new GradientDrawable(); g.setColor(c); g.setCornerRadius(dp(r)); return g; }

    private TextView text(String s, double size, int c) {
        TextView t = new TextView(this);
        t.setText(s);
        t.setTypeface(sans);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, (float) size);
        t.setTextColor(c);
        return t;
    }

    private TextView sign(String icon, String says, Runnable does) {
        TextView t = text(look.optString(icon), 18, color("fg"));
        t.setTypeface(signs);
        t.setGravity(Gravity.CENTER);
        t.setContentDescription(says);
        t.setOnClickListener(v -> does.run());
        return t;
    }

    private EditText field(String hint) {
        EditText e = new EditText(this);
        e.setTypeface(sans);
        e.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        e.setTextColor(color("fg"));
        e.setHintTextColor(color("dim"));
        e.setHint(hint);
        e.setSingleLine(true);
        e.setBackground(ground(faint(color("fg"), 0.09), 8));
        e.setPadding(dp(9), 0, dp(9), 0);
        return e;
    }

    private View window() {
        int bar = dp(40), one = dp(36);
        LinearLayout all = new LinearLayout(this);
        all.setOrientation(LinearLayout.VERTICAL);
        all.setBackgroundColor(color("frame"));
        all.setOnApplyWindowInsetsListener((v, in) -> {
            Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsets.CONSUMED;
        });
        int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        getWindow().setStatusBarColor(0);
        getWindow().setNavigationBarColor(0);
        main.post(() -> { WindowInsetsController c = getWindow().getInsetsController(); if (c != null) c.setSystemBarsAppearance(look.optBoolean("dark") ? 0 : light, light); });
        LinearLayout top = new LinearLayout(this);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(6), dp(4), dp(6), dp(4));
        back = sign("go_back", word("back"), () -> go("back"));
        forward = sign("go_forward", word("forward"), () -> go("forward"));
        reload = sign("reload", word("reload"), () -> go(tabs.front != null && tabs.front.loading ? "stop" : "reload"));
        address = field(word("address"));
        address.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        address.setImeOptions(EditorInfo.IME_ACTION_GO);
        address.setSelectAllOnFocus(true);
        address.setOnEditorActionListener((v, a, e) -> {
            if (e != null && e.getAction() != KeyEvent.ACTION_DOWN) return true;
            Tab t = tabs.front;
            if (t == null || v.getText().toString().trim().isEmpty()) return true;
            String url = Control.address(v.getText().toString());
            hand.add("went to " + url + " in " + t.id);
            t.web.loadUrl(url);
            getSystemService(InputMethodManager.class).hideSoftInputFromWindow(v.getWindowToken(), 0);
            t.web.requestFocus();
            return true;
        });
        for (View v : new View[] {back, forward, reload}) top.addView(v, size(one, bar, 0));
        LinearLayout.LayoutParams wide = size(0, one, 1);
        wide.setMargins(dp(4), 0, dp(4), 0);
        top.addView(address, wide);
        top.addView(sign("add", word("new_tab"), () -> mine(() -> hand.add("opened a new tab, " + tabs.open(Control.HOME).id))), size(one, bar, 0));
        LinearLayout profile = new LinearLayout(this);
        profile.setGravity(Gravity.CENTER_VERTICAL);
        profile.setContentDescription(whose);
        TextView name = text(whose, 14, faint(color("fg"), 0.5)), down = text(look.optString("down"), 14, faint(color("fg"), 0.5));
        name.setTypeface(Typeface.create(sans, Typeface.BOLD));
        name.setSingleLine(true);
        name.setEllipsize(TextUtils.TruncateAt.END);
        name.setMaxWidth(dp(96));
        down.setTypeface(signs);
        profile.addView(name);
        profile.addView(down);
        profile.setPadding(dp(4), 0, dp(4), 0);
        profile.setOnClickListener(v -> menu());
        top.addView(profile, size(-2, bar, 0));
        all.addView(top, size(-1, -2, 0));
        HorizontalScrollView along = new HorizontalScrollView(this);
        along.setHorizontalScrollBarEnabled(false);
        along.setFillViewport(true);
        strip = new LinearLayout(this);
        strip.setPadding(dp(6), 0, dp(6), dp(4));
        along.addView(strip);
        all.addView(along, size(-1, -2, 0));
        progress = new View(this);
        progress.setBackgroundColor(color("accent"));
        progress.setPivotX(0);
        all.addView(progress, size(-1, dp(3), 0));
        // (the page in a line of its own, its corners the frame's)
        LinearLayout inside = new LinearLayout(this);
        inside.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable edge = ground(color("inside"), 0);
        edge.setStroke(dp(1), color("rule"));
        inside.setBackground(edge);
        inside.setPadding(dp(1), dp(1), dp(1), dp(1));
        cards = new LinearLayout(this);
        cards.setOrientation(LinearLayout.VERTICAL);
        inside.addView(cards, size(-1, -2, 0));
        inside.addView(tabs, size(-1, 0, 1));
        LinearLayout.LayoutParams set = size(-1, 0, 1);
        set.setMargins(dp(4), 0, dp(4), dp(4));
        all.addView(inside, set);
        foot = text(word("connecting"), 12, color("dim"));
        foot.setPadding(dp(8), 0, dp(8), dp(4));
        all.addView(foot, size(-1, -2, 0));
        return all;
    }

    // Its passwords, by its person's hand only.

    private void menu() {
        new AlertDialog.Builder(this).setTitle(whose).setItems(new String[] {word("import"), word("fill")}, (d, i) -> {
            if (i == 1) { fill(); return; }
            Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                .putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"text/*", "application/csv", "application/octet-stream", "application/vnd.ms-excel"});
            try { startActivityForResult(pick, CSV); } catch (android.content.ActivityNotFoundException e) { toast(word("import_failed")); }
        }).show();
    }

    @Override protected void onActivityResult(int asked, int how, Intent got) {
        super.onActivityResult(asked, how, got);
        if (asked != CSV || how != RESULT_OK || got == null || got.getData() == null) return;
        android.net.Uri from = got.getData();
        new Thread(() -> {
            String says;
            try {
                int[] n = passwords.take(from);
                says = n[0] == 0 ? word("import_none") : word("imported").replace("{n}", "" + n[0]).replace("{left}", "" + n[1]);
            } catch (Exception e) { says = word("import_failed"); }
            String s = says;
            main.post(() -> toast(s));
        }, "import").start();
    }

    private void fill() {
        Tab t = tabs.front;
        if (t == null) return;
        String site = BrowserPasswords.origin(t.web.getUrl());
        if (site == null) { toast(word("fill_https")); return; }
        new Thread(() -> {
            Map<String, String> found = null;
            try { found = passwords.accounts(site); } catch (Exception e) { }
            Map<String, String> saved = found;
            main.post(() -> {
                if (isFinishing() || isDestroyed() || tabs.front != t) return;
                if (saved == null || saved.isEmpty()) { toast(word(saved == null ? "fill_locked" : "fill_none")); return; }
                List<String> users = new ArrayList<>(saved.keySet());
                String[] rows = new String[users.size()];
                for (int i = 0; i < rows.length; i++) rows[i] = users.get(i).isEmpty() ? word("fill_only") : users.get(i);
                new AlertDialog.Builder(this).setTitle(word("fill_on").replace("{site}", site)).setItems(rows, (d, i) -> {
                    // (the page may have gone elsewhere while it was asked)
                    if (t != tabs.front || !site.equals(BrowserPasswords.origin(t.web.getUrl()))) return;
                    String how;
                    try { how = asset("fill-password.js"); } catch (IOException e) { return; }
                    t.web.evaluateJavascript(BrowserPasswords.script(how, site, users.get(i), saved.get(users.get(i))), did -> { if (!"true".equals(did)) toast(word("fill_no_form")); });
                }).setNegativeButton(word("cancel"), null).show();
            });
        }, "unlock").start();
    }

    private void toast(String s) { if (!isDestroyed()) Toast.makeText(this, s, Toast.LENGTH_LONG).show(); }

    /** The bars as the pages are now. */
    private void bars() {
        Tab t = tabs.front;
        boolean loads = t != null && t.loading;
        back.setAlpha(t != null && t.web.canGoBack() ? 1 : 0.4f);
        forward.setAlpha(t != null && t.web.canGoForward() ? 1 : 0.4f);
        reload.setText(look.optString(loads ? "stop" : "reload"));
        reload.setContentDescription(word(loads ? "stop" : "reload"));
        if (!address.isFocused() && t != null && !address.getText().toString().equals(t.url())) address.setText(t.url());
        progress.setVisibility(loads ? View.VISIBLE : View.INVISIBLE);
        progress.setScaleX(t == null ? 0 : Math.max(0.05f, t.progress / 100f));
        StringBuilder now = new StringBuilder();
        for (Tab x : tabs.all.values()) now.append(x.id).append(x == t ? '*' : ' ').append(label(x)).append('\n');
        if (now.toString().equals(drawn)) return;
        drawn = now.toString();
        strip.removeAllViews();
        for (Tab x : tabs.all.values()) {
            LinearLayout pill = new LinearLayout(this);
            pill.setGravity(Gravity.CENTER_VERTICAL);
            if (x == t) pill.setBackground(ground(faint(color("fg"), 0.1), 8));
            TextView name = text(label(x), 13, color("fg"));
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.END);
            name.setGravity(Gravity.CENTER);
            pill.addView(name, size(0, -2, 1));
            pill.setPadding(dp(8), 0, dp(3), 0);
            pill.setOnClickListener(v -> { if (x.closed) return; if (x != tabs.front) hand.add("switched to " + x.id); tabs.select(x); });
            if (x == t) pill.addView(sign("stop", word("close_tab"), () -> mine(() -> {
                if (x.closed) return;
                if (tabs.all.size() == 1) tabs.open("about:blank");
                hand.add("closed " + x.id);
                tabs.close(x);
            })), size(dp(28), -1, 0));
            pill.setMinimumWidth(dp(120));
            LinearLayout.LayoutParams p = size(0, dp(34), 1);
            p.setMargins(0, 0, dp(6), 0);
            strip.addView(pill, p);
        }
    }

    private String label(Tab t) { String s = t.web.getTitle(); return s != null && !s.trim().isEmpty() ? s : !t.url().isEmpty() ? t.url() : word("untitled"); }

    /** What pages wait on, each answered here or by the Bot. */
    private void cards() {
        cards.removeAllViews();
        for (JSONObject p : tabs.prompts(null)) {
            String kind = p.optString("kind"), realm = p.optString("realm");
            LinearLayout card = new LinearLayout(this);
            card.setOrientation(LinearLayout.VERTICAL);
            card.setBackground(ground(color("card"), 12));
            card.setPadding(dp(10), dp(8), dp(10), dp(8));
            String says = kind.equals("files") ? word("files") : !kind.equals("sign_in") ? p.optString("message") : word(realm.trim().isEmpty() ? "sign_in" : "sign_in_realm").replace("{host}", p.optString("host")).replace("{realm}", realm);
            card.addView(text(says, 15, color("fg")), size(-1, -2, 0));
            Map<String, EditText> fields = new LinkedHashMap<>();
            if (kind.equals("prompt")) { EditText e = field(""); e.setText(p.optString("default")); fields.put("text", e); }
            if (kind.equals("sign_in")) {
                fields.put("user", field(word("user")));
                EditText e = field(word("password"));
                e.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
                fields.put("password", e);
            }
            for (EditText e : fields.values()) { LinearLayout.LayoutParams at = size(-1, dp(36), 0); at.topMargin = dp(6); card.addView(e, at); }
            LinearLayout row = new LinearLayout(this);
            row.setGravity(Gravity.END);
            for (boolean yes : new boolean[] {false, true}) {
                if (yes ? kind.equals("files") : kind.equals("alert")) continue;
                TextView b = text(word(yes ? "ok" : "cancel"), 15, yes ? color("on_accent") : color("fg"));
                b.setGravity(Gravity.CENTER);
                b.setPadding(dp(16), 0, dp(16), 0);
                b.setBackground(ground(yes ? color("accent") : faint(color("fg"), 0.1), 8));
                b.setOnClickListener(v -> {
                    JSONObject a = Tabs.said("id", p.optString("id"), "accept", yes);
                    try { if (yes) for (Map.Entry<String, EditText> f : fields.entrySet()) a.put(f.getKey(), f.getValue().getText().toString()); tabs.answer(a); } catch (JSONException | IllegalArgumentException gone) { return; }
                    hand.add("answered the page's " + kind);
                });
                LinearLayout.LayoutParams at = size(-2, dp(36), 0);
                at.setMargins(dp(6), dp(8), 0, 0);
                row.addView(b, at);
            }
            card.addView(row, size(-1, -2, 0));
            LinearLayout.LayoutParams at = size(-1, -2, 0);
            at.setMargins(dp(6), dp(6), dp(6), dp(2));
            cards.addView(card, at);
        }
    }

    // What its person does.

    private void go(String how) {
        Tab t = tabs.front;
        if (t == null) return;
        switch (how) {
            case "back": t.web.goBack(); hand.add("went back in " + t.id); break;
            case "forward": t.web.goForward(); hand.add("went forward in " + t.id); break;
            case "stop": t.web.stopLoading(); hand.add("stopped a page loading in " + t.id); break;
            default: t.web.reload(); hand.add("reloaded in " + t.id);
        }
    }

    private void mine(Runnable r) { byHand = true; try { r.run(); } finally { byHand = false; } }

    /** Its tabs as it left them, the one in front in front again; none, a blank one. */
    private void reopen() {
        JSONObject had;
        try { had = new JSONObject(new String(Files.readAllBytes(kept.toPath()), StandardCharsets.UTF_8)); } catch (IOException | JSONException none) { had = new JSONObject(); }
        JSONArray urls = had.optJSONArray("urls");
        byHand = true;
        for (int i = 0; urls != null && i < urls.length(); i++) { again.add(urls.optString(i)); asked.put(tabs.open(urls.optString(i)), urls.optString(i)); }
        List<Tab> now = new ArrayList<>(tabs.all.values());
        if (now.isEmpty()) tabs.open("about:blank"); else tabs.select(now.get(Math.min(now.size() - 1, Math.max(0, had.optInt("selected")))));
        byHand = false;
    }

    private List<String> open() {
        List<String> urls = new ArrayList<>();
        for (Tab t : tabs.all.values()) { String u = url(t); if (!u.isEmpty()) urls.add(u); }
        return urls;
    }

    /** A tab's address, or the one it was opened again at till its page has one. */
    private String url(Tab t) { String u = t.url().isEmpty() ? asked.getOrDefault(t, "") : t.url(); return u.equals("about:blank") ? "" : u; }

    private void keep() {
        List<String> urls = open();
        int at = 0;
        for (Tab t : tabs.all.values()) { if (t == tabs.front) break; if (!url(t).isEmpty()) at++; }
        String now = Tabs.said("urls", new JSONArray(urls), "selected", at).toString();
        if (now.equals(keptAs)) return;
        keptAs = now;
        try { if (urls.isEmpty()) Files.deleteIfExists(kept.toPath()); else Files.write(kept.toPath(), now.getBytes(StandardCharsets.UTF_8)); } catch (IOException e) { keptAs = null; }
    }

    // The app's end, and what the Bot's tools ask.

    private void connect(String at) {
        Thread t = new Thread(() -> {
            LocalSocket s = new LocalSocket();
            try {
                s.connect(new LocalSocketAddress(at, LocalSocketAddress.Namespace.ABSTRACT));
                link = s;
                send(Tabs.said("is", "hello", "host", host, "bot", bot));
                BufferedReader r = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
                for (String line; (line = r.readLine()) != null;) {
                    JSONObject o;
                    try { o = new JSONObject(line); } catch (JSONException e) { continue; }
                    main.post(() -> { if (!isDestroyed()) heard(o); });
                }
            } catch (IOException gone) { }
            // (the app's gone: nothing reaches this)
            main.post(() -> { if (!isFinishing()) finish(); });
        }, "app link");
        t.setDaemon(true);
        t.start();
    }

    private void send(JSONObject o) {
        byte[] line = (o + "\n").getBytes(StandardCharsets.UTF_8);
        try { out.execute(() -> { try { OutputStream to = link.getOutputStream(); to.write(line); to.flush(); } catch (IOException | NullPointerException gone) { } }); } catch (java.util.concurrent.RejectedExecutionException over) { }
    }

    private void heard(JSONObject o) {
        switch (o.optString("do")) {
            case "serving": {
                boolean on = o.optBoolean("on");
                // (served again: the Bot's told again where its browser is)
                if (on && !Boolean.TRUE.equals(serving)) noted = false;
                if (!on && Boolean.TRUE.equals(serving)) suspended = true;
                serving = on;
                foot.setText(o.optString("said"));
                foot.setVisibility(on ? View.GONE : View.VISIBLE);
                break;
            }
            case "acting": sessionActs = o.optBoolean("on"); acts(); break;
            case "close": finish(); break;
            case "call": call(o.optString("id"), o.optJSONObject("call") == null ? new JSONObject() : o.optJSONObject("call")); break;
            default:
        }
    }

    private void acts() { tabs.pointer.acting = sessionActs || busy > 0; tabs.pointer.postInvalidateOnAnimation(); }

    private void call(String id, JSONObject c) {
        String op = c.optString("op");
        long started = SystemClock.uptimeMillis();
        busy++;
        acts();
        control.take(op, c, r -> {
            busy--;
            acts();
            // (a field the Bot focused brings no keyboard up over its page)
            if (QUIET.contains(op) && touchedAt < started) getSystemService(InputMethodManager.class).hideSoftInputFromWindow(tabs.getWindowToken(), 0);
            JSONObject a = Tabs.said("is", "answer", "id", id);
            try {
                if (r.has("error")) a.put("error", r.optString("error"));
                else {
                    String note = note();
                    if (!note.isEmpty()) { r.put("note", r.optString("note").isEmpty() ? note : r.optString("note") + "\n" + note); noted = true; suspended = false; again.clear(); hand.clear(); }
                    a.put("result", r);
                }
            } catch (JSONException e) { return; }
            send(a);
        });
    }

    /** What the Bot's told with its next answer: that its browser is this phone's, once each time it is, and what was done by hand since its last. */
    private String note() {
        List<String> s = new ArrayList<>();
        if (!again.isEmpty()) s.add("This browser opened again the pages it had open last time, from their addresses, in new tabs (what was typed in them, and their history, is gone): " + String.join(", ", again.subList(0, Math.min(10, again.size()))) + ".");
        if (suspended) s.add("Its connection to its host dropped for a while (Android may have held the phone back): what you asked meanwhile went to that host's own browser.");
        float d = getResources().getDisplayMetrics().density;
        if (!noted) s.add("Your browser is on a phone now (Android's WebView, its pages laid out at the phone's size, " + (int) (tabs.getWidth() / d) + " by " + (int) (tabs.getHeight() / d)
            + "): its tabs (phone1, …) and refs (ref_p1, …) are its own, not your desktop browser's. Its owner can use it too: what they do is said here, with your next request.");
        if (!hand.isEmpty()) s.add("Its owner used this browser by hand since your last request: " + String.join(", ", hand) + "; " + (tabs.front == null ? "no tab" : tabs.front.id) + " is in front now. What you read of it before may have changed.");
        return String.join(" ", s);
    }

    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        if (made && e.getAction() == KeyEvent.ACTION_DOWN && e.getKeyCode() == KeyEvent.KEYCODE_L && (e.isCtrlPressed() || e.isMetaPressed()) && !e.isAltPressed() && !e.isShiftPressed()) { address.requestFocus(); address.selectAll(); return true; }
        return super.dispatchKeyEvent(e);
    }

    @Override protected void onNewIntent(Intent i) { super.onNewIntent(i); if (i.getBooleanExtra("close", false)) finish(); }

    @Override protected void onStart() { super.onStart(); if (made) send(Tabs.said("is", "again")); }

    @Override protected void onStop() { super.onStop(); if (made) CookieManager.getInstance().flush(); }

    @Override protected void onDestroy() {
        super.onDestroy();
        if (!made) return;
        keep();
        JSONObject bye = Tabs.said("is", "bye", "urls", new JSONArray(open()), "note", hand.isEmpty() ? "" : "Before the phone closed it, its owner used it by hand: " + String.join(", ", hand) + ".");
        for (Tab t : new ArrayList<>(tabs.all.values())) { t.closed = true; t.web.destroy(); }
        // (made again by Android: that one has a link of its own)
        if (isFinishing()) send(bye);
        out.shutdown();
        try { out.awaitTermination(500, java.util.concurrent.TimeUnit.MILLISECONDS); } catch (InterruptedException e) { }
        try { if (link != null) link.close(); } catch (IOException e) { }
        if (!isFinishing()) return;
        CookieManager.getInstance().flush();
        BrowserService.drop(this);
        // (its next is another process, its WebView that one's Bot's)
        Process.killProcess(Process.myPid());
    }
}
