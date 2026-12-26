package baude.blood;

import java.io.File;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.Collections;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** This phone as a host: agents, each a Bot or a chat, whose loop and tools run here (PhoneAgent, PhoneTools) and whose model runs on a host the phone reaches (Reach). The app
 * talks to it in the wire's own lines, as to any host. Kept in the app's own folder: phone/sessions, phone/transcripts (as Claude Code writes them) and phone/agents, each
 * one's folder: the only files its tools reach. One a process: it outlives the window. */
final class PhoneHost {
    /** Where what it says goes: the app's window. */
    static final class Head {
        final java.util.function.Consumer<JSONObject> to;
        volatile boolean subscribed, archived;
        final Set<String> mute = java.util.concurrent.ConcurrentHashMap.newKeySet();
        Head(java.util.function.Consumer<JSONObject> to) { this.to = to; }
        void send(JSONObject o) { to.accept(o); }
    }
    interface Does { void run() throws IOException, JSONException; }

    static final String MEMORY = "Home.md";
    private static final List<String> OPS = Arrays.asList("hello", "ping", "subscribe", "start", "attach", "detach", "input", "stop", "transcript", "subagents", "rename", "archive", "unarchive", "delete", "always_allow",
        "bot", "bot_picture", "memory", "read_file", "catalogue", "list_dir", "senders", "seen", "draft_save", "queue", "inbox", "ephemeral", "control", "set_permission_mode", "set_model", "telemetry", "telemetry_read", "telemetry_set");
    private static final List<String> MODES = Arrays.asList("default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"), CHILD_MODES = Arrays.asList("auto", "acceptEdits", "default", "plan");
    private static final int DRAFT_S = 30, DRAFT_CHARS = 200000, QUEUE_CHARS = 8000000, PICTURE = 2097152, FILE = 4 << 20, LONGEST = 64 << 20, TAKEN = 64, LISTED = 5000, IN_DIR = 2000;
    private static PhoneHost one;

    private final Object lock = new Object();
    private final Map<String, PhoneSession> sessions = new LinkedHashMap<>();
    private final Set<Head> heads = new HashSet<>();
    private final ScheduledExecutorService work = Executors.newSingleThreadScheduledExecutor(r -> { Thread t = new Thread(r, "phone-host"); t.setDaemon(true); return t; });
    private final File root;
    private final String id;
    private volatile String name;
    private boolean dirty;
    /** The trash changed. */
    volatile Runnable onTrash = () -> { };
    final Reach reach;
    final PhoneTools tools;
    private final PhoneAgent agent;
    final Telemetry telemetry;

    static synchronized PhoneHost of(File root, String id, String name, Reach.Opens opens, Telemetry telemetry) {
        if (one == null) one = new PhoneHost(root, id, name, opens, telemetry);
        return one;
    }

    PhoneHost(File root, String id, String name, Reach.Opens opens, Telemetry telemetry) {
        this.root = root; this.id = id; this.name = name; this.telemetry = telemetry;
        telemetry.onChange = this::changed;
        reach = new Reach(opens);
        tools = new PhoneTools(this, reach);
        agent = new PhoneAgent(this, reach, tools);
        // (side questions from before: gone with the app)
        erase(new File(root, "ephemeral"));
        for (String d : new String[] { "sessions", "transcripts", "agents", "pictures", "trash", "senders", "ephemeral" }) new File(root, d).mkdirs();
        for (File f : list(new File(root, "sessions"))) if (f.getName().endsWith(".json")) try {
            PhoneSession s = new PhoneSession(new JSONObject(PhoneTools.text(f)));
            if (!isId(s.id)) continue;
            sessions.put(s.id, s);
            recover(s);
        } catch (IOException | JSONException unreadable) { }
    }

    String id() { return id; }
    String name() { return name; }

    /** Its name changed: told to its heads. */
    void rename(String to) { name = to; changed(); }

    // ---- small things shared by its files

    static List<JSONObject> objects(JSONArray a) {
        List<JSONObject> out = new ArrayList<>();
        for (int i = 0; a != null && i < a.length(); i++) if (a.optJSONObject(i) != null) out.add(a.optJSONObject(i));
        return out;
    }
    static JSONArray array(JSONObject o, String k) { JSONArray a = o.optJSONArray(k); return a == null ? new JSONArray() : a; }
    static Object or(JSONObject o, String k) { return o.isNull(k) ? JSONObject.NULL : o.opt(k); }
    static String str(JSONObject o, String k) { return o.isNull(k) ? "" : o.optString(k); }
    static boolean isId(String s) { return s != null && s.matches("[A-Za-z0-9_-]{8,64}"); }
    static double now() { return System.currentTimeMillis() / 1000.0; }
    static JSONObject copy(JSONObject o) throws JSONException { return new JSONObject(o.toString()); }
    private static File[] list(File d) { File[] all = d.listFiles(); return all == null ? new File[0] : all; }

    /** The files under a folder, not following a link out of it. */
    static List<File> files(File dir, int most) {
        List<File> out = new ArrayList<>();
        ArrayList<File> left = new ArrayList<>(Collections.singletonList(dir));
        while (!left.isEmpty() && out.size() < most) for (File f : list(left.remove(left.size() - 1))) {
            if (Files.isSymbolicLink(f.toPath())) continue;
            if (f.isDirectory()) left.add(f); else if (out.size() < most) out.add(f);
        }
        return out;
    }

    private static void erase(File f) {
        if (!Files.isSymbolicLink(f.toPath())) for (File x : list(f)) erase(x);
        f.delete();
    }

    private static void copyAll(File from, File to) throws IOException {
        to.mkdirs();
        for (File f : files(from, Integer.MAX_VALUE)) {
            File at = new File(to, from.toPath().relativize(f.toPath()).toString());
            at.getParentFile().mkdirs();
            Files.copy(f.toPath(), at.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        }
    }

    /** A message's words, its pictures and calls left out. */
    static String words(Object content) {
        if (content instanceof String) return (String)content;
        List<String> out = new ArrayList<>();
        if (content instanceof JSONArray) for (JSONObject b : objects((JSONArray)content)) if (b.optString("type").equals("text")) out.add(b.optString("text"));
        return String.join("\n", out);
    }

    static JSONObject textMessage(String text) throws JSONException { return new JSONObject().put("role", "user").put("content", new JSONArray().put(new JSONObject().put("type", "text").put("text", text))); }

    // ---- heads

    /** A head's line, in turn with every other (none: the head's gone). */
    void take(Head head, JSONObject msg) {
        work.execute(() -> {
            try {
                if (msg == null) gone(head); else handle(head, msg);
            } catch (Exception e) {
                if (msg != null) try { head.send(answer(msg, "error").put("error", e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage())); } catch (JSONException never) { }
            }
        });
    }

    private void gone(Head head) {
        List<PhoneSession> left = new ArrayList<>();
        synchronized (lock) {
            heads.remove(head);
            for (PhoneSession s : sessions.values()) {
                boolean on = s.viewers.remove(head) | s.live.remove(head);
                if (on && s.viewers.isEmpty()) { if (s.left()) dropSoon(s); if (s.brief()) left.add(s); }
            }
        }
        for (PhoneSession s : left) drop(s);
    }

    private void dropSoon(PhoneSession s) {
        work.schedule(() -> {
            boolean due;
            synchronized (lock) { due = sessions.get(s.id) == s && s.viewers.isEmpty() && s.left() && !s.busy; }
            if (due) { drop(s); changed(); }
        }, DRAFT_S, TimeUnit.SECONDS);
    }

    /** What a session kept goes with it. */
    private void drop(PhoneSession s) {
        stopTurn(s);
        synchronized (lock) {
            if (sessions.get(s.id) != s) return;
            s.deleted = true;
            sessions.remove(s.id);
            new File(root, "sessions/" + s.id + ".json").delete();
            transcript(s).delete();
            sendersFile(s).delete();
            if (s.meta.optBoolean("own_folder")) erase(s.folder());
        }
    }

    private static JSONObject answer(JSONObject to, String op) throws JSONException {
        JSONObject o = new JSONObject().put("op", op);
        return to.has("req") ? o.put("req", to.get("req")) : o;
    }
    private static JSONObject wrong(JSONObject to, String why) throws JSONException { return answer(to, "error").put("error", why); }

    private void handle(Head head, JSONObject msg) throws Exception {
        String op = msg.optString("op");
        synchronized (lock) { heads.add(head); }
        switch (op) {
            case "ping": head.send(new JSONObject().put("op", "ping")); return;
            case "hello": head.send(answer(msg, "hello").put("server", info())); return;
            // (this phone runs no tasks)
            case "inbox": head.send(answer(msg, "inbox").put("asks", new JSONArray())); return;
            case "subscribe":
                head.subscribed = true;
                head.archived = msg.optBoolean("archived");
                head.send(answer(msg, "sessions").put("sessions", listing(head.archived)).put("server", info()));
                return;
            case "start": start(head, msg); return;
            case "telemetry": telemetry.keep(msg); head.send(answer(msg, "telemetry_kept")); return;
            case "telemetry_read": head.send(telemetry.read(msg, answer(msg, op))); return;
            case "telemetry_set": telemetry.set(msg); changed(); head.send(answer(msg, op).put("state", telemetry.state())); return;
            case "read_file": head.send(readFile(msg)); return;
            case "list_dir": head.send(listDir(msg)); return;
            case "catalogue": head.send(catalogue(msg)); return;
            default: if (!OPS.contains(op)) { head.send(wrong(msg, "This phone doesn't take " + op).put("code", "unknown_op")); return; }
        }
        String sid = msg.optString("session");
        PhoneSession s = session(sid);
        if (s == null) { head.send(wrong(msg, "no session " + sid)); return; }
        switch (op) {
            case "attach": synchronized (lock) {
                if (msg.optBoolean("answers", true)) head.mute.remove(s.id); else head.mute.add(s.id);
                s.viewers.add(head);
                if (msg.optBoolean("live")) s.live.add(head);
                allow(s, msg.optJSONArray("always_allow"));
                head.send(answer(msg, "attached").put("session", listing(s)).put("asks", new JSONArray(new ArrayList<>(s.asks.values()))).put("writes", true).put("draft", or(s.meta, "composer")).put("queue", or(s.meta, "queue")));
                return;
            }
            case "detach": {
                boolean last;
                synchronized (lock) {
                    s.viewers.remove(head); s.live.remove(head); head.mute.remove(s.id);
                    if (s.viewers.isEmpty() && s.left()) dropSoon(s);
                    last = s.brief() && s.viewers.isEmpty();
                }
                if (last) drop(s);
                return;
            }
            case "input": {
                JSONObject m = msg.optJSONObject("msg");
                input(head, s, m == null ? new JSONObject() : m, isId(msg.optString("as")) ? chatSender(msg.optString("as")) : null);
                if (msg.has("req")) head.send(answer(msg, "accepted").put("session", s.id));
                return;
            }
            case "stop": stopTurn(s); head.send(answer(msg, "stopped").put("session", s.id)); return;
            case "transcript": { JSONObject o = answer(msg, "transcript").put("session", s.id); lines(transcript(s), msg.optLong("offset"), msg.optInt("limit"), o); head.send(o); return; }
            case "subagents": head.send(answer(msg, "subagents").put("session", s.id).put("files", new JSONArray()).put("more", false)); return;
            case "senders": {
                JSONObject have;
                int rev;
                synchronized (lock) { have = senders(s); if (have != null) have = copy(have); rev = s.meta.optInt("senders"); }
                head.send(have == null ? wrong(msg, "its sender store couldn't be read") : answer(msg, "senders").put("session", s.id).put("senders", have).put("rev", rev));
                return;
            }
            case "seen": {
                boolean news;
                synchronized (lock) { news = saw(s, msg.optLong("upto")); }
                if (news) changed();
                head.send(answer(msg, "seen_set").put("session", s.id).put("seen", or(s.meta, "seen")));
                return;
            }
            case "rename":
                live(s, () -> { String t = str(msg, "title").trim(); s.meta.put("title", t.isEmpty() ? JSONObject.NULL : t.substring(0, Math.min(200, t.length()))); save(s); });
                changed();
                head.send(answer(msg, "renamed").put("session", listing(s)));
                return;
            case "archive": case "unarchive":
                if (op.equals("archive")) stopTurn(s);
                live(s, () -> { s.meta.put("archived", op.equals("archive")); save(s); });
                changed();
                head.send(answer(msg, op + "d").put("session", s.id));
                return;
            case "delete": {
                stopTurn(s);
                Set<Head> watching;
                JSONArray went;
                // (all under the lock: nothing it says after is kept, or made again)
                synchronized (lock) { s.deleted = true; sessions.remove(s.id); went = trash(s); watching = new HashSet<>(s.viewers); watching.addAll(s.live); }
                for (Head h : watching) h.send(new JSONObject().put("op", "deleted").put("session", s.id));
                changed();
                head.send(answer(msg, "deleted").put("session", s.id).put("trashed", went));
                return;
            }
            case "always_allow": {
                JSONArray now;
                synchronized (lock) {
                    if (msg.optJSONArray("add") != null) allow(s, msg.optJSONArray("add")); else if (msg.optJSONArray("tools") != null) { s.always.clear(); allow(s, msg.optJSONArray("tools")); }
                    now = new JSONArray(new ArrayList<>(s.always));
                }
                changed();
                head.send(answer(msg, "allowed").put("session", s.id).put("tools", now));
                return;
            }
            case "bot": {
                JSONObject b = msg.optJSONObject("bot");
                live(s, () -> {
                    if (b == null) s.meta.put("bot", JSONObject.NULL);
                    else {
                        JSONObject was = s.meta.optJSONObject("bot");
                        s.meta.put("bot", new JSONObject().put("name", botName(b)).put("since", was == null ? now() : was.optDouble("since", now())));
                        // (a PNG, base64; "" or null drops it; left out, it's kept)
                        if (b.has("picture")) {
                            byte[] png = Base64.getDecoder().decode(str(b, "picture"));
                            if (png.length == 0) picture(s).delete(); else if (png.length <= PICTURE) Files.write(picture(s).toPath(), png);
                        }
                        if (!new File(s.folder(), MEMORY).exists()) PhoneTools.put(new File(s.folder(), MEMORY), "");
                    }
                    save(s);
                });
                changed();
                head.send(answer(msg, "bot_set").put("session", listing(s)));
                return;
            }
            case "bot_picture": {
                File p = picture(s);
                head.send(answer(msg, "bot_picture").put("session", s.id).put("picture", p.exists() ? Base64.getEncoder().encodeToString(Files.readAllBytes(p.toPath())) : JSONObject.NULL));
                return;
            }
            case "memory": {
                File f = new File(s.folder(), MEMORY);
                if (msg.has("text") && !msg.isNull("text")) live(s, () -> PhoneTools.put(f, msg.optString("text")));
                head.send(answer(msg, "memory").put("session", s.id).put("text", f.exists() ? PhoneTools.text(f) : "").put("path", MEMORY).put("mtime", f.exists() ? f.lastModified() / 1000.0 : JSONObject.NULL));
                return;
            }
            case "draft_save": draft(head, s, msg); return;
            case "queue": queue(head, s, msg); return;
            default:
        }
    }

    private static String botName(JSONObject b) { String n = str(b, "name").trim(); return n.isEmpty() ? "Bot" : n.substring(0, Math.min(64, n.length())); }

    private static void allow(PhoneSession s, JSONArray tools) { for (int i = 0; tools != null && i < tools.length(); i++) if (!tools.optString(i).trim().isEmpty() && !tools.optString(i).equals(PhoneTools.ASK)) s.always.add(tools.optString(i)); }

    /** A new agent: its folder made, a Bot if it's named, its prompt sent. A fork has a copy of a conversation; one that's `ephemeral`, a side question, is kept nowhere. */
    private void start(Head head, JSONObject msg) throws Exception {
        if (!str(msg, "adopt").isEmpty()) { head.send(wrong(msg, "a chat on " + name + " can't take up a conversation it doesn't have").put("plain", true)); return; }
        // A lost "started" reply is retried with the same key, even after a restart.
        String key = str(msg, "start_key");
        if (isId(key)) synchronized (lock) {
            for (PhoneSession s : sessions.values()) if (key.equals(str(s.meta, "start_key"))) {
                head.send(answer(msg, "started").put("session", listing(s)).put("forked", !str(s.meta, "fork_from").isEmpty()));
                return;
            }
        }
        boolean brief = msg.optBoolean("ephemeral");
        String model = str(msg, "model"), from = str(msg, "fork_from");
        PhoneSession src = from.isEmpty() ? null : session(from);
        if (!from.isEmpty() && src == null) { head.send(wrong(msg, "no conversation here to fork: " + from)); return; }
        Reach.Served served = null;
        if (!model.isEmpty()) served = reach.served(model);
        else if (src != null && src.meta.optJSONObject("infer") != null) served = new Reach.Served(src.meta.optJSONObject("infer"));
        else if (!reach.served().isEmpty()) served = reach.served().get(0);
        if (served == null) {
            head.send(wrong(msg, name + " can't run " + (model.isEmpty() ? "a model" : model) + ": its chats run the models the mesh's machines serve over an API, and none does now").put("plain", true));
            return;
        }
        String sid = UUID.randomUUID().toString(), title = str(msg, "title").trim(), prompt = str(msg, "prompt"), by = isId(str(msg, "spawned_by")) ? str(msg, "spawned_by") : "", mode = str(msg, "mode");
        JSONObject bot = brief ? null : msg.optJSONObject("bot");
        String slug = (bot != null ? botName(bot) : src != null ? "fork" : "chat").toLowerCase(Locale.ROOT).replaceAll("[^a-z0-9]+", "-").replaceAll("^-|-$", "");
        slug = slug.isEmpty() ? "chat" : slug.substring(0, Math.min(24, slug.length()));
        File folder = brief ? src != null ? src.folder() : new File(root, "ephemeral/" + sid + "-files") : new File(root, "agents/" + slug + "-" + sid.substring(0, 8));
        folder.mkdirs();
        if (src != null && !brief) copyAll(src.folder(), folder);
        PhoneSession parent = src != null ? src : by.isEmpty() ? null : session(by);
        JSONObject of = brief || bot != null ? null : cleanBotOf(msg.optJSONObject("bot_of"));
        if (of == null && !brief && bot == null && parent != null) of = botOf(parent);
        mode = brief ? "plan" : MODES.contains(mode) ? mode : "default";
        if (!by.isEmpty() && !CHILD_MODES.contains(mode)) mode = "auto";
        if (title.isEmpty() && src != null && !brief) title = str(src.meta, "title");
        JSONObject meta = new JSONObject().put("id", sid).put("cwd", folder.getPath()).put("model", served.value()).put("infer", served.json()).put("title", title.isEmpty() ? JSONObject.NULL : title)
            .put("created", now()).put("said", now()).put("prompts", 0).put("archived", false).put("draft", msg.optBoolean("draft") && prompt.trim().isEmpty()).put("mode", mode)
            .put("spawned_by", by.isEmpty() ? JSONObject.NULL : by).put("bot_of", of == null ? JSONObject.NULL : of)
            .put("ask_timeout", msg.optDouble("ask_timeout", 0) > 0 ? msg.optDouble("ask_timeout") : JSONObject.NULL).put("ask_default", str(msg, "ask_default").equals("allow") ? "allow" : "deny")
            .put("bot", bot == null ? JSONObject.NULL : new JSONObject().put("name", botName(bot)).put("since", now())).put("start_key", isId(str(msg, "start_key")) ? str(msg, "start_key") : JSONObject.NULL)
            .put("fork_from", src == null ? JSONObject.NULL : src.id).put("ephemeral", brief).put("own_folder", !(brief && src != null));
        PhoneSession s = new PhoneSession(meta);
        if (bot != null && !new File(folder, MEMORY).exists()) PhoneTools.put(new File(folder, MEMORY), "");
        synchronized (lock) {
            if (src != null) {
                if (transcript(src).exists()) {
                    StringBuilder all = new StringBuilder();
                    for (String row : PhoneTools.text(transcript(src)).split("\n")) { try { all.append(new JSONObject(row).put("sessionId", sid)); } catch (JSONException e) { all.append(row); } all.append('\n'); }
                    PhoneTools.put(transcript(s), all.toString());
                }
                JSONObject have = senders(src);
                if (have != null) { s.senders = copy(have); if (have.length() > 0) PhoneTools.put(sendersFile(s), have.toString()); }
                meta.put("senders", src.meta.optInt("senders")).put("prompts", src.meta.optInt("prompts"));
            }
            sessions.put(sid, s);
            save(s);
            if (msg.optBoolean("attach")) { s.viewers.add(head); s.live.add(head); } else if (s.left()) dropSoon(s);
        }
        head.send(answer(msg, "started").put("session", listing(s)).put("forked", src != null));
        if (!prompt.trim().isEmpty()) input(head, s, new JSONObject().put("type", "user").put("message", textMessage(prompt)), isId(str(msg, "as")) ? chatSender(str(msg, "as")) : null);
        changed();
    }

    // ---- what's said to an agent

    /** A message (a turn, or taken after the one going on), an answer to what it asked, or one of claude's control requests. */
    private void input(Head head, PhoneSession s, JSONObject msg, JSONObject sender) throws JSONException, IOException {
        switch (msg.optString("type")) {
            case "user": {
                JSONObject m = msg.optJSONObject("message");
                if (m == null) return;
                String given = isId(str(msg, "uuid")) ? str(msg, "uuid") : null, uuid = given == null ? UUID.randomUUID().toString() : given;
                if (sender != null) m = copy(m).put("content", saidBy(sender, m.opt("content")));
                synchronized (lock) {
                    if (s.deleted || given != null && repeated(s, given)) return;
                    if (sender != null) stamp(s, uuid, sender); else saw(s, -1);
                    if (s.busy) { later(s, m, uuid); if (head != null) s.queuedBy.put(uuid, head); return; }
                    tellSaid(s, m, uuid, head);
                    begin(s, Collections.singletonList(new JSONObject().put("message", m).put("uuid", uuid)));
                }
                return;
            }
            case "control_response": {
                JSONObject r = msg.optJSONObject("response");
                if (r == null) return;
                CompletableFuture<JSONObject> w;
                synchronized (lock) { s.asks.remove(r.optString("request_id")); w = s.waits.remove(r.optString("request_id")); }
                JSONObject said = r.optJSONObject("response");
                if (w != null) w.complete(r.optString("subtype").equals("success") ? said == null ? new JSONObject() : said : new JSONObject().put("behavior", "deny").put("message", r.optString("error", "refused")));
                changed();
                return;
            }
            case "control_request": if (head != null) control(head, s, msg.optString("request_id"), msg.optJSONObject("request") == null ? new JSONObject() : msg.optJSONObject("request")); return;
            default:
        }
    }

    private void control(Head head, PhoneSession s, String rid, JSONObject q) throws JSONException, IOException {
        JSONObject yes = new JSONObject();
        String no = null;
        switch (q.optString("subtype")) {
            case "initialize": {
                JSONArray models = new JSONArray();
                Reach.Served on = s.meta.optJSONObject("infer") == null ? null : new Reach.Served(s.meta.optJSONObject("infer"));
                models.put(new JSONObject().put("value", s.model()).put("displayName", on == null ? s.model() : on.display + " · " + on.memberName));
                for (Reach.Served m : reach.served()) if (!m.value().equals(s.model())) models.put(new JSONObject().put("value", m.value()).put("displayName", m.display + " · " + m.memberName));
                yes.put("commands", new JSONArray()).put("agents", new JSONArray()).put("models", models).put("current_permission_mode", s.mode()).put("output_style", "default").put("available_output_styles", new JSONArray().put("default"));
                break;
            }
            case "interrupt": yes.put("running", s.busy); stopTurn(s); break;
            case "set_model": {
                String want = str(q, "model");
                if (want.isEmpty() || want.equals(s.model())) break;
                Reach.Served m = reach.served(want);
                if (m == null) { no = "the mesh doesn't serve " + want + " now"; break; }
                live(s, () -> { s.meta.put("model", m.value()).put("infer", m.json()); save(s); });
                changed();
                break;
            }
            case "get_settings": yes.put("applied", new JSONObject().put("model", s.model())); break;
            case "set_permission_mode": if (MODES.contains(q.optString("mode"))) setMode(s, q.optString("mode")); else no = "no such permission mode: " + q.optString("mode"); break;
            case "rewind_conversation": no = "a chat on this phone can't be taken back to an earlier message yet"; break;
            default:
        }
        JSONObject r = new JSONObject().put("subtype", no == null ? "success" : "error").put("request_id", rid);
        if (no == null) r.put("response", yes); else r.put("error", no);
        head.send(claude(s, new JSONObject().put("type", "control_response").put("response", r)));
    }

    private static JSONObject claude(PhoneSession s, JSONObject msg) throws JSONException { return new JSONObject().put("op", "claude").put("session", s.id).put("msg", msg); }

    /** (locked) Taken after the turn going on. */
    private void later(PhoneSession s, JSONObject m, String uuid) throws JSONException, IOException {
        s.meta.put("queued", array(s.meta, "queued").put(new JSONObject().put("message", m).put("uuid", uuid)));
        save(s);
    }

    /** (locked) A turn begun: the messages kept in its transcript, and its agent run on a thread of its own. */
    private void begin(PhoneSession s, List<JSONObject> messages) throws JSONException, IOException {
        for (JSONObject m : messages) { record(s, "user", m.getJSONObject("message"), m.optString("uuid"), false); s.meta.put("prompts", s.meta.optInt("prompts") + 1); }
        if (s.meta.isNull("title")) {
            String t = words(messages.get(0).getJSONObject("message").opt("content")).trim().replaceAll("\\s+", " ");
            if (!t.isEmpty()) s.meta.put("title", t.length() > 90 ? t.substring(0, 89).trim() + "…" : t);
        }
        s.meta.put("said", now()).put("turn", true).put("draft", false).remove("cut");
        save(s);
        s.busy = true;
        s.cancel = false;
        changed();
        Thread t = new Thread(() -> agent.turn(s), "agent-" + s.id.substring(0, 8));
        t.setDaemon(true);
        t.start();
    }

    /** (locked) A message as its agent's given it, told those attached live but who sent it: its agent never says it back. */
    private void tellSaid(PhoneSession s, JSONObject m, String uuid, Head by) throws JSONException {
        JSONObject told = new JSONObject().put("type", "_said").put("uuid", uuid).put("message", m), have = senders(s);
        if (have != null && have.optJSONObject(uuid) != null) told.put("sender", have.optJSONObject(uuid));
        for (Head h : s.live) if (h != by) h.send(claude(s, told));
    }

    /** Whether a message by that uuid was taken already: a head sends it again when its connection went as it first did. */
    private boolean repeated(PhoneSession s, String uuid) throws JSONException, IOException {
        JSONArray was = array(s.meta, "taken"), now = new JSONArray();
        for (int i = 0; i < was.length(); i++) if (was.optString(i).equals(uuid)) return true;
        for (int i = Math.max(0, was.length() - TAKEN + 1); i < was.length(); i++) now.put(was.optString(i));
        s.meta.put("taken", now.put(uuid));
        save(s);
        return false;
    }

    // ---- what's written and not sent, and what waits for the turn's end: the same on every head

    private void draft(Head head, PhoneSession s, JSONObject msg) throws JSONException, IOException {
        String text = str(msg, "text"), sent = str(msg, "sent");
        if (text.length() > DRAFT_CHARS) { head.send(wrong(msg, "a draft is at most " + DRAFT_CHARS + " characters").put("code", "invalid")); return; }
        List<Head> told = new ArrayList<>();
        JSONObject now;
        synchronized (lock) {
            if (s.deleted) return;
            JSONObject was = s.meta.optJSONObject("composer") == null ? new JSONObject() : s.meta.optJSONObject("composer");
            long epoch = was.optLong("epoch"), written = msg.optLong("epoch");
            if (!sent.isEmpty() && sent.equals(str(was, "sent"))) now = was;
            // (written before the last send: what was sent isn't to come back)
            else if (written < epoch) { head.send(wrong(msg, "this draft was sent already").put("code", "stale").put("session", s.id).put("draft", was)); return; }
            else {
                now = new JSONObject().put("text", sent.isEmpty() ? text : "").put("rev", was.optLong("rev") + 1).put("epoch", Math.max(epoch, written) + (sent.isEmpty() ? 0 : 1)).put("sent", sent.isEmpty() ? or(was, "sent") : sent)
                    .put("head", str(msg, "head").isEmpty() ? JSONObject.NULL : str(msg, "head")).put("at", now());
                s.meta.put("composer", now);
                save(s);
                for (Head h : s.viewers) if (h != head) told.add(h);
            }
        }
        for (Head h : told) h.send(new JSONObject().put("op", "draft_changed").put("session", s.id).put("draft", now));
        head.send(answer(msg, "draft_saved").put("session", s.id).put("draft", now));
    }

    private static JSONObject queueOf(PhoneSession s) throws JSONException { JSONObject q = s.meta.optJSONObject("queue"); return q == null ? new JSONObject().put("turns", new JSONArray()).put("upto", JSONObject.NULL).put("rev", 0) : q; }

    private void putQueue(PhoneSession s, List<JSONObject> turns, String upto) throws JSONException, IOException {
        boolean there = false;
        for (JSONObject t : turns) there |= t.optString("id").equals(upto);
        s.meta.put("queue", new JSONObject().put("turns", new JSONArray(turns)).put("upto", there ? upto : JSONObject.NULL).put("rev", queueOf(s).optLong("rev") + 1));
        save(s);
    }

    private void tellQueue(PhoneSession s, Head by) throws JSONException {
        synchronized (lock) { for (Head h : s.viewers) if (h != by) h.send(new JSONObject().put("op", "queue_changed").put("session", s.id).put("queue", queueOf(s))); }
    }

    private void queue(Head head, PhoneSession s, JSONObject msg) throws JSONException, IOException {
        JSONObject now;
        synchronized (lock) {
            if (s.deleted) return;
            JSONObject q = queueOf(s);
            Set<String> have = new HashSet<>();
            JSONArray drop = array(msg, "drop");
            for (int i = 0; i < drop.length(); i++) have.add(drop.optString(i));
            List<JSONObject> turns = new ArrayList<>();
            for (JSONObject t : objects(q.optJSONArray("turns"))) if (!have.contains(t.optString("id"))) turns.add(t);
            for (JSONObject t : turns) have.add(t.optString("id"));
            int was = turns.size();
            for (JSONObject t : objects(msg.optJSONArray("add"))) if (isId(t.optString("id")) && have.add(t.optString("id")) && t.has("text") && (t.opt("content") instanceof String || t.opt("content") instanceof JSONArray))
                turns.add(new JSONObject().put("id", t.optString("id")).put("text", t.optString("text")).put("content", t.get("content")).put("at", now()).put("sender", JSONObject.NULL));
            boolean added = turns.size() > was, up = !str(msg, "upto").isEmpty();
            if (added && new JSONArray(turns).toString().length() > QUEUE_CHARS) { head.send(wrong(msg, "a chat's queue is at most " + QUEUE_CHARS + " characters").put("code", "invalid")); return; }
            putQueue(s, turns, up ? str(msg, "upto") : str(q, "upto"));
            if (!s.busy && (added || up)) sendQueue(s);
            now = queueOf(s);
        }
        tellQueue(s, head);
        head.send(answer(msg, "queue").put("session", s.id).put("queue", now));
    }

    /** (locked, no turn going) Its queue sent to its agent as one message, up to its `upto`: pictures and documents first, then the words. */
    private void sendQueue(PhoneSession s) throws JSONException, IOException {
        JSONObject q = queueOf(s);
        List<JSONObject> turns = objects(q.optJSONArray("turns"));
        int n = turns.size();
        for (int i = 0; i < turns.size(); i++) if (turns.get(i).optString("id").equals(str(q, "upto"))) n = i + 1;
        if (n == 0) return;
        putQueue(s, turns.subList(n, turns.size()), "");
        work.execute(() -> { try { tellQueue(s, null); } catch (JSONException never) { } });
        JSONArray blocks = new JSONArray();
        List<String> texts = new ArrayList<>();
        for (JSONObject t : turns.subList(0, n)) {
            if (t.opt("content") instanceof String) { texts.add(t.optString("content")); continue; }
            for (JSONObject b : objects(t.optJSONArray("content"))) if (b.optString("type").equals("text")) texts.add(b.optString("text")); else blocks.put(b);
        }
        texts.removeIf(String::isEmpty);
        String text = String.join("\n\n", texts), uuid = n == 1 ? turns.get(0).optString("id") : UUID.randomUUID().toString();
        if (!text.isEmpty()) blocks.put(new JSONObject().put("type", "text").put("text", text));
        JSONObject m = new JSONObject().put("role", "user").put("content", blocks.length() == 1 && !text.isEmpty() ? text : blocks);
        if (repeated(s, uuid)) return;
        tellSaid(s, m, uuid, null);
        begin(s, Collections.singletonList(new JSONObject().put("message", m).put("uuid", uuid)));
    }

    // ---- an agent's turn, for PhoneAgent and PhoneTools

    PhoneSession session(String sid) { synchronized (lock) { return sessions.get(sid); } }

    /** Done unless the agent's been deleted: a tool's write or a record never makes any of it again. */
    boolean live(PhoneSession s, Does does) throws IOException {
        synchronized (lock) {
            if (s.deleted) return false;
            try { does.run(); } catch (JSONException e) { throw new IOException(e.getMessage()); }
            return true;
        }
    }

    private void stopTurn(PhoneSession s) {
        List<CompletableFuture<JSONObject>> waits;
        synchronized (lock) {
            if (!s.busy) return;
            s.cancel = true;
            s.asks.clear();
            waits = new ArrayList<>(s.waits.values());
            s.waits.clear();
        }
        for (CompletableFuture<JSONObject> w : waits) w.complete(PhoneSession.STOPPED);
        Runnable stop = s.stopModel;
        if (stop != null) stop.run();
        changed();
    }

    /** Its conversation as the model's API has it: what's in its transcript, read once. */
    JSONArray talk(PhoneSession s) throws JSONException, IOException {
        synchronized (lock) {
            if (s.talk == null) s.talk = transcript(s).exists() ? PhoneAgent.talk(PhoneTools.text(transcript(s))) : new JSONArray();
            return new JSONArray(s.talk.toString());
        }
    }

    /** What the agent says, or what its tools answered, kept and told those attached live. `failed`: it's why its model couldn't answer. */
    void said(PhoneSession s, String type, JSONObject message, boolean failed) throws JSONException, IOException {
        synchronized (lock) {
            if (s.deleted) return;
            String uuid = record(s, type, message, null, failed);
            if (type.equals("assistant")) { s.meta.put("said", now()); save(s); }
            tell(s, new JSONObject().put("type", type).put("message", message).put("session_id", s.id).put("parent_tool_use_id", JSONObject.NULL).put("uuid", uuid));
        }
        changed();
    }

    void tell(PhoneSession s, JSONObject msg) throws JSONException { synchronized (lock) { if (!s.deleted) for (Head h : s.live) h.send(claude(s, msg)); } }

    /** Whether a tool may run, asked of its person where its chat's mode says so: allow with what it's given, or deny with why; STOPPED if the turn is first. */
    JSONObject permit(PhoneSession s, String use, String tool, JSONObject in) throws JSONException, IOException {
        boolean asked = tool.equals(PhoneTools.ASK) || tool.equals(PhoneTools.PLAN), always;
        // (a Bot's own memory is its own to keep)
        boolean own = s.bot() && (tool.equals("Write") || tool.equals("Edit")) && new File(s.folder(), MEMORY).getCanonicalFile().equals(PhoneTools.inside(s, in.optString("file_path")));
        synchronized (lock) { always = !asked && !s.mode().equals("plan") && s.always.contains(tool); }
        String need = own || always ? "allow" : PhoneTools.need(s.mode(), tool), rid = UUID.randomUUID().toString();
        if (need.equals("allow")) return new JSONObject().put("behavior", "allow").put("updatedInput", in);
        if (!need.equals("ask")) return new JSONObject().put("behavior", "deny").put("message", need);
        CompletableFuture<JSONObject> wait = new CompletableFuture<>();
        JSONObject ask = new JSONObject().put("type", "control_request").put("request_id", rid)
            .put("request", new JSONObject().put("subtype", "can_use_tool").put("tool_name", tool).put("input", in).put("tool_use_id", use).put("permission_suggestions", new JSONArray()));
        synchronized (lock) {
            if (s.cancel || s.deleted) return PhoneSession.STOPPED;
            s.asks.put(rid, ask);
            s.waits.put(rid, wait);
            for (Head h : s.viewers) h.send(claude(s, ask));
        }
        changed();
        if (s.meta.optDouble("ask_timeout", 0) > 0) timeout(s, rid, wait, in, s.meta.optDouble("ask_timeout"));
        try { return wait.get(); } catch (Exception e) { return PhoneSession.STOPPED; } finally {
            synchronized (lock) { s.asks.remove(rid); s.waits.remove(rid); }
            changed();
        }
    }

    /** An ask of an agent another chat started, answered as it was told once it's waited that long with nobody there who answers. */
    private void timeout(PhoneSession s, String rid, CompletableFuture<JSONObject> wait, JSONObject in, double seconds) {
        work.schedule(() -> {
            synchronized (lock) {
                if (!s.asks.containsKey(rid)) return;
                for (Head h : s.viewers) if (!h.mute.contains(s.id)) { timeout(s, rid, wait, in, seconds); return; }
            }
            try {
                wait.complete(s.meta.optString("ask_default").equals("allow") ? new JSONObject().put("behavior", "allow").put("updatedInput", in)
                    : new JSONObject().put("behavior", "deny").put("message", "Nobody answered within " + (seconds % 1 == 0 ? String.valueOf((long)seconds) : String.valueOf(seconds)) + " s."));
            } catch (JSONException never) { }
        }, (long)(seconds * 1000), TimeUnit.MILLISECONDS);
    }

    /** Its turn's over: its result told, and what was sent meanwhile taken now, in a turn of its own. `tokens`: read, read from the server's cache, written. */
    void ended(PhoneSession s, String result, boolean wrong, int turns, long ms, long[] tokens) {
        if (!s.brief()) telemetry.turn(s.id, ms / 1000.0, s.model(), tokens);
        try {
            tell(s, new JSONObject().put("type", "result").put("subtype", wrong ? "error_during_execution" : "success").put("is_error", wrong).put("result", result).put("num_turns", turns).put("duration_ms", ms).put("total_cost_usd", 0).put("session_id", s.id)
                .put("usage", new JSONObject().put("input_tokens", tokens[0]).put("cache_creation_input_tokens", 0).put("cache_read_input_tokens", tokens[1]).put("output_tokens", tokens[2])));
            List<Head> to = new ArrayList<>();
            JSONObject end = null;
            synchronized (lock) {
                boolean stopped = s.cancel;
                s.asks.clear();
                s.stopModel = null;
                List<JSONObject> next = objects(s.meta.optJSONArray("queued"));
                s.meta.remove("queued");
                s.busy = false;
                if (!s.deleted) {
                    for (JSONObject q : next) tellSaid(s, q.getJSONObject("message"), q.optString("uuid"), s.queuedBy.get(q.optString("uuid")));
                    s.queuedBy.clear();
                    // (sent as it was stopped: said, not taken)
                    if (stopped) for (JSONObject q : next) record(s, "user", q.getJSONObject("message"), q.optString("uuid"), false);
                    if (s.meta.isNull("spawned_by") && !s.brief()) {
                        end = new JSONObject().put("uuid", UUID.randomUUID().toString()).put("size", transcript(s).length());
                        s.meta.put("ended", end);
                        JSONObject seen = s.meta.optJSONObject("seen");
                        if (seen != null && seen.optLong("size") > end.optLong("size")) s.meta.remove("seen");
                    }
                    s.meta.put("turn", false);
                    save(s);
                    if (!next.isEmpty() && !stopped) begin(s, next); else sendQueue(s);
                    for (Head h : heads) if (h.subscribed && (h.archived || !s.meta.optBoolean("archived"))) to.add(h);
                }
            }
            JSONObject told = new JSONObject().put("op", "turn_ended").put("session", s.id).put("uuid", end == null ? JSONObject.NULL : end.optString("uuid")).put("size", end == null ? JSONObject.NULL : end.optLong("size"))
                .put("result", result).put("is_error", wrong).put("cost", 0).put("turns", turns).put("duration_ms", ms);
            for (Head h : to) h.send(told);
        } catch (JSONException | IOException e) { s.busy = false; }
        changed();
    }

    /** (locked) Its last turn's end seen: `upto` of its transcript is on screen, or (-1) its person wrote in it. Whether that's news. */
    private boolean saw(PhoneSession s, long upto) throws JSONException, IOException {
        JSONObject end = s.meta.optJSONObject("ended"), seen = s.meta.optJSONObject("seen");
        if (end == null || seen != null && seen.optString("uuid").equals(end.optString("uuid")) || upto >= 0 && upto < end.optLong("size")) return false;
        s.meta.put("seen", copy(end));
        save(s);
        return true;
    }

    /** Compacted: a boundary, then the summary its model wrote, which it's given from now on in place of what was before. */
    void compacted(PhoneSession s, String summary, int before) throws JSONException, IOException {
        JSONObject said = new JSONObject().put("role", "user").put("content", summary);
        live(s, () -> {
            keep(s, base(s, "system", null).put("subtype", "compact_boundary").put("content", "Conversation compacted").put("isMeta", false).put("level", "info").put("compactMetadata", new JSONObject().put("trigger", "auto").put("preTokens", before)));
            keep(s, base(s, "user", null).put("isCompactSummary", true).put("isVisibleInTranscriptOnly", true).put("message", said));
        });
        tell(s, new JSONObject().put("type", "system").put("subtype", "status").put("status", JSONObject.NULL).put("compact_result", "success").put("session_id", s.id));
        tell(s, new JSONObject().put("type", "system").put("subtype", "compact_boundary").put("session_id", s.id).put("compact_metadata", new JSONObject().put("trigger", "auto").put("pre_tokens", before)));
        tell(s, new JSONObject().put("type", "user").put("isSynthetic", true).put("session_id", s.id).put("message", said));
        changed();
    }

    void setMode(PhoneSession s, String mode) throws JSONException, IOException {
        live(s, () -> { s.meta.put("mode", mode); save(s); });
        tell(s, new JSONObject().put("type", "system").put("subtype", "status").put("permissionMode", mode).put("session_id", s.id));
        changed();
    }

    // ---- what's kept

    private File transcript(PhoneSession s) { return new File(root, (s.brief() ? "ephemeral/" : "transcripts/") + s.id + ".jsonl"); }
    private File sendersFile(PhoneSession s) { return new File(root, s.brief() ? "ephemeral/" + s.id + ".senders.json" : "senders/" + s.id + ".json"); }
    private File picture(PhoneSession s) { return new File(root, "pictures/" + s.id); }

    private JSONObject base(PhoneSession s, String type, String uuid) throws JSONException {
        return new JSONObject().put("parentUuid", JSONObject.NULL).put("isSidechain", false).put("type", type).put("uuid", uuid == null || uuid.isEmpty() ? UUID.randomUUID().toString() : uuid)
            .put("timestamp", java.time.Instant.now().toString()).put("sessionId", s.id).put("cwd", s.meta.optString("cwd")).put("entrypoint", "baude-android");
    }

    /** (locked) A record of its transcript, as Claude Code writes one: its uuid. */
    private String record(PhoneSession s, String type, JSONObject message, String uuid, boolean failed) throws JSONException, IOException {
        JSONObject rec = base(s, type, uuid).put("message", message);
        if (failed) rec.put("isApiErrorMessage", true);
        keep(s, rec);
        return rec.optString("uuid");
    }

    private void keep(PhoneSession s, JSONObject rec) throws JSONException, IOException {
        Files.write(transcript(s).toPath(), (rec + "\n").getBytes(StandardCharsets.UTF_8), java.nio.file.StandardOpenOption.CREATE, java.nio.file.StandardOpenOption.APPEND);
        if (s.talk != null) s.talk = PhoneAgent.add(s.talk, rec);
    }

    private void save(PhoneSession s) throws IOException {
        if (s.deleted || s.brief() || s.left()) return;
        File f = new File(root, "sessions/" + s.id + ".json"), half = new File(f.getPath() + ".new");
        PhoneTools.put(half, s.meta.toString());
        if (!half.renameTo(f)) throw new IOException("couldn't keep the chat");
    }

    /** A turn the app ended at, marked cut: a result kept for each call that had none, and what was sent meanwhile kept as said. */
    private void recover(PhoneSession s) throws JSONException, IOException {
        if (!s.meta.optBoolean("turn")) return;
        Set<String> open = new java.util.LinkedHashSet<>();
        if (transcript(s).exists()) for (String row : PhoneTools.text(transcript(s)).split("\n")) {
            JSONObject m;
            try { m = new JSONObject(row).optJSONObject("message"); } catch (JSONException cut) { continue; }
            if (m != null) for (JSONObject b : objects(m.optJSONArray("content"))) if (b.optString("type").equals("tool_use")) open.add(b.optString("id")); else open.remove(b.optString("tool_use_id"));
        }
        JSONArray had = new JSONArray();
        for (String t : open) had.put(PhoneAgent.result(t, "It didn't run: the app stopped first.", true));
        if (had.length() > 0) record(s, "user", new JSONObject().put("role", "user").put("content", had), null, false);
        record(s, "user", textMessage(PhoneAgent.STOPPED), null, false);
        for (JSONObject q : objects(s.meta.optJSONArray("queued"))) if (q.optJSONObject("message") != null) record(s, "user", q.getJSONObject("message"), q.optString("uuid"), false);
        s.meta.remove("queued");
        s.meta.put("turn", false).put("cut", now());
        save(s);
    }

    /** Whole lines of a chat's transcript, as a host's `transcript` answers: for the phone's own tools. */
    JSONObject lines(String sid, long offset) throws JSONException, IOException {
        JSONObject o = new JSONObject();
        PhoneSession s = session(sid);
        if (s != null) lines(transcript(s), offset, 0, o);
        return o;
    }

    private static void lines(File f, long offset, int limit, JSONObject o) throws JSONException, IOException {
        if (!f.exists()) { o.put("offset", 0).put("next", 0).put("size", 0).put("data", ""); return; }
        try (RandomAccessFile r = new RandomAccessFile(f, "r")) {
            long size = r.length(), at = offset > size || offset < 0 ? 0 : offset;
            int room = Math.max(4096, Math.min(16 << 20, limit > 0 ? limit : 1 << 20)), end = 0;
            byte[] data;
            // (a line longer than asked for is read to its end)
            while (true) {
                data = new byte[(int)Math.min(room, size - at)];
                r.seek(at);
                r.readFully(data);
                for (end = data.length; end > 0 && data[end - 1] != '\n'; ) end--;
                if (end > 0 || data.length < room || room >= LONGEST) break;
                room *= 2;
            }
            o.put("offset", at).put("next", at + end).put("size", size).put("data", Base64.getEncoder().encodeToString(Arrays.copyOf(data, end)));
        }
    }

    /** (locked) Moved to the phone's trash, where it can be put back: where its files went. */
    private JSONArray trash(PhoneSession s) throws JSONException, IOException {
        File bin = new File(root, "trash/" + s.id);
        bin.mkdirs();
        JSONArray went = new JSONArray();
        s.meta.put("trashed", now()).remove("queued");
        PhoneTools.put(new File(bin, "meta.json"), s.meta.toString());
        new File(root, "sessions/" + s.id + ".json").delete();
        for (Map.Entry<String, File> e : parts(s).entrySet()) if (e.getValue().exists() && e.getValue().renameTo(new File(bin, e.getKey()))) went.put(new File(bin, e.getKey()).getPath());
        onTrash.run();
        return went;
    }

    private Map<String, File> parts(PhoneSession s) {
        Map<String, File> m = new LinkedHashMap<>();
        m.put("transcript.jsonl", transcript(s)); m.put("folder", s.folder()); m.put("picture", picture(s)); m.put("senders.json", sendersFile(s));
        return m;
    }

    /** What's in the trash, newest first: each one's id, and its Bot's name or its own. */
    JSONArray trashed() throws JSONException {
        List<JSONObject> all = new ArrayList<>();
        for (File d : list(new File(root, "trash"))) try { all.add(new JSONObject(PhoneTools.text(new File(d, "meta.json")))); } catch (IOException | JSONException gone) { }
        all.sort((a, b) -> Double.compare(b.optDouble("trashed", 0), a.optDouble("trashed", 0)));
        JSONArray out = new JSONArray();
        for (JSONObject m : all) out.put(new JSONObject().put("id", m.optString("id")).put("name", m.optJSONObject("bot") == null ? str(m, "title") : m.optJSONObject("bot").optString("name")));
        return out;
    }

    /** One's files where they were, and it listed again. */
    void putBack(String sid) throws JSONException, IOException {
        File bin = new File(root, "trash/" + sid);
        if (!isId(sid) || !bin.isDirectory()) throw new IOException("It isn't in the trash any more");
        JSONObject meta = new JSONObject(PhoneTools.text(new File(bin, "meta.json")));
        meta.remove("trashed");
        PhoneSession s = new PhoneSession(meta);
        for (Map.Entry<String, File> e : parts(s).entrySet()) new File(bin, e.getKey()).renameTo(e.getValue());
        synchronized (lock) { sessions.put(s.id, s); save(s); }
        erase(bin);
        onTrash.run();
        changed();
    }

    // ---- who a message is from, if not its person

    private JSONObject senders(PhoneSession s) {
        if (s.senders == null) try { s.senders = sendersFile(s).exists() ? new JSONObject(PhoneTools.text(sendersFile(s))) : new JSONObject(); } catch (IOException | JSONException unreadable) { return null; }
        return s.senders;
    }

    private void stamp(PhoneSession s, String uuid, JSONObject sender) throws JSONException, IOException {
        JSONObject have = senders(s);
        // (one that can't be read is never written over)
        if (have == null) return;
        PhoneTools.put(sendersFile(s), have.put(uuid, sender).toString());
        s.meta.put("senders", s.meta.optInt("senders") + 1);
        save(s);
        changed();
    }

    /** A message to one of its agents from another chat, between its turns. */
    void report(String sid, String text, JSONObject sender) {
        PhoneSession s = session(sid);
        if (s != null) try { input(null, s, new JSONObject().put("type", "user").put("message", textMessage(text)), sender == null ? null : cleanSender(sender)); } catch (JSONException | IOException full) { }
    }

    JSONObject chatSender(String sid) throws JSONException {
        PhoneSession s = session(sid);
        if (s == null) return null;
        return cleanSender(new JSONObject().put("kind", s.bot() ? "bot" : "chat").put("name", s.bot() ? s.meta.optJSONObject("bot").optString("name") : or(s.meta, "title")).put("host", id).put("host_name", name).put("session", sid));
    }

    private static JSONObject cleanSender(JSONObject o) throws JSONException {
        JSONObject out = new JSONObject();
        for (String k : new String[] { "name", "host", "host_name", "session" }) { String v = str(o, k).trim().replaceAll("\\s+", " "); if (!v.isEmpty()) out.put(k, v.substring(0, Math.min(120, v.length()))); }
        return out.put("kind", Arrays.asList("bot", "chat", "subagent", "host").contains(o.optString("kind")) ? o.optString("kind") : "host");
    }

    private static String esc(String v, boolean quote) { v = v.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;"); return quote ? v.replace("\"", "&quot;").replace("'", "&#x27;") : v; }

    /** A message's content as from its sender, for its agent: a tag at its head says so. What's drawn of who it's from is from the store, never from this. */
    static Object saidBy(JSONObject sender, Object content) throws JSONException {
        String n = str(sender, "name"), kind = sender.optString("kind"), who, where = str(sender, "host_name");
        switch (kind) {
            case "bot": who = (n.isEmpty() ? "a Bot" : n) + ", a Bot"; break;
            case "chat": who = n.isEmpty() ? "a chat" : "“" + n + "”"; break;
            case "subagent": who = n.isEmpty() ? "a subagent" : "subagent “" + n + "”"; break;
            default: who = n.isEmpty() ? "a host" : n;
        }
        if (!where.isEmpty() && !kind.equals("host")) who += " on " + where;
        StringBuilder head = new StringBuilder("<baude-sender");
        for (Iterator<String> k = sender.keys(); k.hasNext(); ) { String key = k.next(); head.append(' ').append(key).append("=\"").append(esc(sender.optString(key), true)).append('"'); }
        head.append(">A message from ").append(esc(who, false)).append(", not from your user</baude-sender>\n\n");
        if (content instanceof String) return head + (String)content;
        JSONArray out = new JSONArray();
        boolean said = false;
        for (JSONObject b : objects(content instanceof JSONArray ? (JSONArray)content : null)) {
            if (!said && b.optString("type").equals("text")) { b = copy(b).put("text", head + b.optString("text")); said = true; }
            out.put(b);
        }
        if (said) return out;
        JSONArray first = new JSONArray().put(new JSONObject().put("type", "text").put("text", head.toString().trim()));
        for (JSONObject b : objects(out)) first.put(b);
        return first;
    }

    // ---- files in its agents' folders, and nowhere else

    private boolean ours(File f) throws IOException {
        synchronized (lock) { for (PhoneSession s : sessions.values()) { String at = s.folder().getCanonicalPath(); if (f.getPath().equals(at) || f.getPath().startsWith(at + File.separator)) return true; } }
        return false;
    }

    private JSONObject readFile(JSONObject msg) throws JSONException, IOException {
        String path = str(msg, "path");
        JSONObject o = answer(msg, "file").put("path", path);
        if (!path.startsWith("/")) return o.put("error", "not an absolute path");
        File f = new File(path).getCanonicalFile();
        if (!ours(f)) return o.put("error", "not in one of its sessions' folders");
        if (!f.isFile()) return o.put("error", "No such file");
        long size = f.length(), at = Math.max(0, Math.min(size, msg.optLong("offset")));
        byte[] data = new byte[(int)Math.min(size - at, msg.optInt("limit") > 0 ? Math.min(FILE, msg.optInt("limit")) : FILE)];
        try (RandomAccessFile r = new RandomAccessFile(f, "r")) { r.seek(at); r.readFully(data); }
        return o.put("size", size).put("offset", at).put("truncated", at + data.length < size).put("data", Base64.getEncoder().encodeToString(data));
    }

    private JSONObject listDir(JSONObject msg) throws JSONException, IOException {
        String path = str(msg, "path");
        JSONObject o = answer(msg, "dir").put("path", path);
        File d = new File(path).getCanonicalFile();
        if (!path.startsWith("/") || !ours(d)) return o.put("entries", new JSONArray()).put("error", "not in one of its sessions' folders");
        List<File> all = new ArrayList<>();
        for (File f : list(d)) if (!f.getName().equals(".git")) all.add(f);
        all.sort((a, b) -> a.isDirectory() != b.isDirectory() ? a.isDirectory() ? -1 : 1 : a.getName().compareToIgnoreCase(b.getName()));
        JSONArray out = new JSONArray();
        for (File f : all.subList(0, Math.min(IN_DIR, all.size()))) {
            JSONObject e = new JSONObject().put("name", f.getName()).put("dir", f.isDirectory()).put("ignored", false);
            out.put(f.isDirectory() ? e : e.put("size", f.length()).put("modified", f.lastModified() / 1000.0));
        }
        return o.put("entries", out).put("more", all.size() > IN_DIR);
    }

    /** What @ lists for one of its agents' folders: its files. */
    private JSONObject catalogue(JSONObject msg) throws JSONException, IOException {
        String cwd = str(msg, "cwd");
        JSONObject o = answer(msg, "catalogue").put("cwd", cwd);
        File d = new File(cwd).getCanonicalFile();
        if (!cwd.startsWith("/") || !ours(d)) return o.put("items", new JSONArray()).put("error", "not one of its sessions' folders");
        JSONArray items = new JSONArray();
        for (File f : files(d, LISTED)) {
            String rel = d.toPath().relativize(f.toPath()).toString();
            items.put(new JSONObject().put("surface", rel).put("canonical", "").put("faint", false).put("icon", "file").put("what", "File").put("summary", rel).put("kind", "file").put("line", JSONObject.NULL).put("path", f.getPath())
                .put("entry", new JSONObject().put("kind", "file").put("sources", new JSONArray().put(new JSONArray().put("File").put(rel)))));
        }
        return o.put("items", items).put("busy", false);
    }

    // ---- what heads are told

    JSONArray values() throws JSONException { JSONArray out = new JSONArray(); for (Reach.Served m : reach.served()) out.put(m.value()); return out; }

    private JSONObject info() throws JSONException {
        JSONArray models = new JSONArray();
        for (Reach.Served m : reach.served()) models.put(new JSONObject().put("value", m.value()).put("displayName", m.display));
        return new JSONObject().put("id", id).put("name", name).put("group", name).put("ops", new JSONArray(OPS)).put("models", models).put("host", name).put("home", new File(root, "agents").getPath())
            .put("groups", new JSONArray().put(name)).put("init", JSONObject.NULL).put("commit", JSONObject.NULL).put("update", JSONObject.NULL).put("providers", new JSONArray()).put("phone", true)
            .put("pid", android.os.Process.myPid()).put("telemetry", telemetry.state()).put("front", telemetry.fronts())
            .put("mesh", new JSONObject().put("members", new JSONArray()).put("links", new JSONArray()).put("proxy", JSONObject.NULL).put("inactive", new JSONArray()).put("found", new JSONArray()).put("gone", new JSONArray()));
    }

    private JSONObject listing(PhoneSession s) throws JSONException {
        synchronized (lock) {
            File f = transcript(s), pic = picture(s);
            long size = f.exists() ? f.length() : 0;
            JSONObject bot = s.meta.optJSONObject("bot"), of = bot == null ? botOf(s) : null;
            JSONArray asks = new JSONArray();
            for (Map.Entry<String, JSONObject> a : s.asks.entrySet()) { JSONObject r = a.getValue().optJSONObject("request"); asks.put(new JSONObject().put("request_id", a.getKey()).put("tool", r.optString("tool_name")).put("input", r.optJSONObject("input"))); }
            return new JSONObject().put("id", s.id).put("title", or(s.meta, "title")).put("cwd", s.meta.optString("cwd")).put("model", s.model()).put("effort", JSONObject.NULL).put("mode", s.mode()).put("group", name)
                .put("created", s.meta.optDouble("created", 0)).put("said", s.meta.optDouble("said", 0)).put("updated", f.exists() ? f.lastModified() / 1000.0 : s.meta.optDouble("created", 0)).put("size", size)
                .put("state", !s.asks.isEmpty() ? "waiting" : s.busy ? "working" : "idle").put("prompts", s.meta.optInt("prompts")).put("cli_id", JSONObject.NULL).put("transcript", JSONObject.NULL)
                .put("archived", s.meta.optBoolean("archived")).put("draft", s.meta.optBoolean("draft")).put("written", size).put("subagents", 0).put("commands", new JSONArray()).put("cut", or(s.meta, "cut"))
                .put("bot", bot == null ? JSONObject.NULL : new JSONObject().put("name", bot.optString("name")).put("since", bot.optDouble("since", 0)).put("picture", pic.exists() ? pic.lastModified() / 1000.0 : JSONObject.NULL))
                .put("acting", false).put("fork_from", JSONObject.NULL).put("spawned_by", or(s.meta, "spawned_by")).put("start_key", or(s.meta, "start_key")).put("bot_of", of == null ? JSONObject.NULL : of)
                .put("always_allow", new JSONArray(new ArrayList<>(s.always))).put("ended", or(s.meta, "ended")).put("seen", or(s.meta, "seen")).put("held", new JSONArray()).put("senders", s.meta.optInt("senders")).put("asks", asks);
        }
    }

    JSONArray listing(boolean archived) throws JSONException {
        List<JSONObject> all = new ArrayList<>();
        synchronized (lock) { for (PhoneSession s : sessions.values()) if ((archived || !s.meta.optBoolean("archived")) && !s.brief()) all.add(listing(s)); }
        all.sort((a, b) -> Double.compare(b.optDouble("said", 0), a.optDouble("said", 0)));
        return new JSONArray(all);
    }

    /** Its list changed: each head subscribed is told, once for changes close together. */
    void changed() {
        synchronized (lock) { if (dirty) return; dirty = true; }
        work.schedule(() -> {
            List<Head> to = new ArrayList<>();
            synchronized (lock) { dirty = false; for (Head h : heads) if (h.subscribed) to.add(h); }
            try { for (Head h : to) h.send(new JSONObject().put("op", "sessions").put("sessions", listing(h.archived)).put("server", info())); } catch (JSONException never) { }
        }, 80, TimeUnit.MILLISECONDS);
    }

    private JSONObject cleanBotOf(JSONObject raw) throws JSONException {
        if (raw == null || !isId(str(raw, "id"))) return null;
        String n = str(raw, "name").trim().replaceAll("\\s+", " "), h = str(raw, "host");
        return new JSONObject().put("id", str(raw, "id")).put("name", n.isEmpty() ? "Bot" : n.substring(0, Math.min(60, n.length()))).put("host", h.isEmpty() ? id : h);
    }

    /** The Bot a chat belongs to: itself, the one it's kept with, or the one of the chat that started it. */
    JSONObject botOf(PhoneSession s) throws JSONException {
        synchronized (lock) {
            Set<String> seen = new HashSet<>();
            for (PhoneSession at = s; at != null && !at.brief() && seen.add(at.id); at = sessions.get(str(at.meta, "spawned_by"))) {
                if (at.bot()) return cleanBotOf(new JSONObject().put("id", at.id).put("name", at.meta.optJSONObject("bot").optString("name")));
                JSONObject of = cleanBotOf(at.meta.optJSONObject("bot_of"));
                if (of != null) return of;
            }
            return null;
        }
    }

    /** What's in a Bot's memory now. */
    String memory(PhoneSession s) throws IOException { File f = new File(s.folder(), MEMORY); return f.exists() ? PhoneTools.text(f).trim() : ""; }
}
