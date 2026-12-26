package baude.blood;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** An agent's turn on this phone: its model asked, on the host that has it, with the conversation so far and this phone's tools; each call it makes run here as its chat's mode
 * has it, till it answers without one. What it says is kept and told as claude says it. */
final class PhoneAgent {
    static final String STOPPED = "[Request interrupted by user]";
    /** Calls in one turn: then it's asked to answer in words. It bounds what a model going round in circles costs the host that runs it. */
    private static final int CALLS = 40;
    /** How long a provider may say nothing. */
    private static final long WAIT_MS = 600000;
    /** Of its model's context: the conversation's compacted then. */
    private static final double COMPACT_AT = 0.8;
    private static final int MEMORY = 32000;
    private static final String COMPACT = "Your task is to create a detailed summary of the conversation so far, paying close attention to the user's explicit requests and your previous actions. Include: the user's requests and intents; the key facts and decisions; "
        + "the files in your folder you read, wrote or changed, and why; errors and how they were fixed; what's pending; and the work in hand just before this summary, with the user's last message, so the work can carry on from the summary alone. Write only the summary.";

    private static final class Stopped extends Exception { }
    /** Why a model couldn't answer, in words for its chat. */
    private static final class Failed extends Exception { Failed(String why) { super(why); } }

    private final PhoneHost host;
    private final Reach reach;
    private final PhoneTools tools;

    PhoneAgent(PhoneHost host, Reach reach, PhoneTools tools) { this.host = host; this.reach = reach; this.tools = tools; }

    void turn(PhoneSession s) {
        long began = System.currentTimeMillis();
        long[] tokens = new long[3];
        int steps = 0, calls = 0;
        String result = "";
        boolean wrong = false, compacted = false;
        try {
            host.tell(s, new JSONObject().put("type", "system").put("subtype", "init").put("session_id", s.id).put("model", s.model()).put("cwd", s.folder().getPath()).put("tools", new JSONArray(tools.names(s))).put("permissionMode", s.mode()));
            while (true) {
                if (s.cancel) throw new Stopped();
                steps++;
                boolean last = calls >= CALLS;
                String told = system(s);
                JSONArray talk = host.talk(s);
                Reach.Served on = served(s);
                // (tokens, about: four letters each)
                int size = (told.length() + talk.toString().length()) / 4;
                if (!compacted && size > on.window * COMPACT_AT && talk.length() > 2) {
                    compacted = true;
                    if (compact(s, on, told, talk, size)) talk = host.talk(s);
                    if (s.cancel) throw new Stopped();
                }
                JSONArray messages = messages(told, talk);
                if (last) messages.put(new JSONObject().put("role", "user").put("content", "(You've made " + CALLS + " tool calls in this turn, the most one turn on this phone may. Answer now, in words, without tools: say what you've done and what's left.)"));
                JSONObject body = new JSONObject().put("model", on.model).put("messages", messages).put("tools", tools.schemas(s)).put("stream_options", new JSONObject().put("include_usage", true));
                if (last) body.put("tool_choice", "none");
                String mid = "msg_" + UUID.randomUUID();
                boolean[] streams = new boolean[1];
                Answer a = ask(s, on, body, words -> {
                    try {
                        if (!streams[0]) {
                            streams[0] = true;
                            event(s, new JSONObject().put("type", "message_start").put("message", new JSONObject().put("id", mid).put("type", "message").put("role", "assistant").put("model", on.model).put("content", new JSONArray())));
                            event(s, new JSONObject().put("type", "content_block_start").put("index", 0).put("content_block", new JSONObject().put("type", "text").put("text", "")));
                        }
                        event(s, new JSONObject().put("type", "content_block_delta").put("index", 0).put("delta", new JSONObject().put("type", "text_delta").put("text", words)));
                    } catch (JSONException never) { }
                });
                if (streams[0]) { event(s, new JSONObject().put("type", "content_block_stop").put("index", 0)); event(s, new JSONObject().put("type", "message_stop")); }
                JSONArray blocks = new JSONArray();
                if (!a.text.isEmpty()) blocks.put(new JSONObject().put("type", "text").put("text", a.text));
                List<JSONObject> uses = new ArrayList<>();
                List<Boolean> cut = new ArrayList<>();
                if (!last) for (JSONObject c : a.calls) {
                    JSONObject in = null;
                    try { in = new JSONObject(c.optString("arguments").trim().isEmpty() ? "{}" : c.optString("arguments")); } catch (JSONException half) { }
                    cut.add(in == null);
                    uses.add(new JSONObject().put("type", "tool_use").put("id", c.optString("id").isEmpty() ? "toolu_" + UUID.randomUUID() : c.optString("id")).put("name", c.optString("name")).put("input", in == null ? new JSONObject() : in));
                }
                for (JSONObject u : uses) blocks.put(u);
                JSONObject cached = a.usage.optJSONObject("prompt_tokens_details");
                long prompt = Math.max(0, a.usage.optLong("prompt_tokens")), had = cached == null ? 0 : Math.max(0, Math.min(prompt, cached.optLong("cached_tokens"))), wrote = Math.max(0, a.usage.optLong("completion_tokens"));
                tokens[0] += prompt - had; tokens[1] += had; tokens[2] += wrote;
                host.said(s, "assistant", new JSONObject().put("id", mid).put("type", "message").put("role", "assistant").put("model", on.model).put("content", blocks).put("stop_reason", uses.isEmpty() ? "end_turn" : "tool_use")
                    .put("usage", new JSONObject().put("input_tokens", prompt - had).put("cache_read_input_tokens", had).put("output_tokens", wrote)), false);
                if (uses.isEmpty()) {
                    result = a.text.isEmpty() && last ? "Stopped after " + CALLS + " tool calls" : a.text;
                    if ("length".equals(a.finish)) result += result.isEmpty() ? "(cut off: the model's length limit)" : " (cut off)";
                    break;
                }
                boolean stopped = false;
                List<String> names = tools.names(s);
                // (each call's result is kept as it's had: one that ran before the app ended isn't said not to have)
                for (int i = 0; i < uses.size(); i++) {
                    String id = uses.get(i).optString("id"), name = uses.get(i).optString("name");
                    if (stopped || s.cancel) { stopped = true; answered(s, id, "The user stopped this turn before it ran.", true); continue; }
                    if (calls >= CALLS) { answered(s, id, "Not run: this turn's made its " + CALLS + " tool calls, the most one turn on this phone may.", true); continue; }
                    if (cut.get(i)) { answered(s, id, "This call's arguments weren't whole JSON" + ("length".equals(a.finish) ? " (your reply reached its length limit)" : "") + ", so it didn't run: call it again, with less in it.", true); continue; }
                    if (!names.contains(name)) { answered(s, id, "No such tool here: " + name + ". The tools are " + String.join(", ", names) + ".", true); continue; }
                    calls++;
                    JSONObject in = uses.get(i).getJSONObject("input"), may = host.permit(s, id, name, in);
                    if (may == PhoneSession.STOPPED) { stopped = true; answered(s, id, "The user stopped this turn before it ran.", true); continue; }
                    if (!may.optString("behavior").equals("allow")) { answered(s, id, may.optString("message").isEmpty() ? "The user said no." : may.optString("message"), true); continue; }
                    PhoneTools.Said out;
                    try { out = tools.run(s, name, may.optJSONObject("updatedInput") == null ? in : may.optJSONObject("updatedInput")); } catch (Exception e) { out = new PhoneTools.Said(e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage(), true); }
                    answered(s, id, out.text, out.wrong);
                }
                if (stopped) throw new Stopped();
            }
        } catch (Stopped e) {
            try { host.said(s, "user", PhoneHost.textMessage(STOPPED), false); } catch (JSONException | IOException full) { }
            result = "";
        } catch (Exception e) {
            result = e instanceof Failed || e.getMessage() != null ? e.getMessage() : e.getClass().getSimpleName();
            wrong = true;
            try {
                host.said(s, "assistant", new JSONObject().put("id", "msg_" + UUID.randomUUID()).put("type", "message").put("role", "assistant").put("model", "<synthetic>")
                    .put("content", new JSONArray().put(new JSONObject().put("type", "text").put("text", "API Error: " + result))), true);
            } catch (JSONException | IOException full) { }
        } finally { host.ended(s, result, wrong, steps, System.currentTimeMillis() - began, tokens); }
    }

    private static Reach.Served served(PhoneSession s) throws Failed {
        if (s.meta.optJSONObject("infer") == null) throw new Failed("this chat has no model");
        return new Reach.Served(s.meta.optJSONObject("infer"));
    }

    private void answered(PhoneSession s, String id, String text, boolean wrong) throws JSONException, IOException { host.said(s, "user", new JSONObject().put("role", "user").put("content", new JSONArray().put(result(id, text, wrong))), false); }

    static JSONObject result(String id, String text, boolean wrong) throws JSONException {
        return new JSONObject().put("type", "tool_result").put("tool_use_id", id).put("content", text.substring(0, Math.min(PhoneTools.RESULT, text.length()))).put("is_error", wrong);
    }

    private void event(PhoneSession s, JSONObject e) throws JSONException {
        host.tell(s, new JSONObject().put("type", "stream_event").put("event", e).put("session_id", s.id).put("parent_tool_use_id", JSONObject.NULL).put("uuid", UUID.randomUUID().toString()));
    }

    private static JSONArray messages(String told, JSONArray talk) throws JSONException {
        JSONArray out = new JSONArray().put(new JSONObject().put("role", "system").put("content", told));
        for (JSONObject m : PhoneHost.objects(talk)) out.put(m);
        return out;
    }

    /** Its model asked to sum the conversation up, and given that in its place from then on. Whether it was. */
    private boolean compact(PhoneSession s, Reach.Served on, String told, JSONArray talk, int size) throws JSONException, IOException, Stopped {
        host.tell(s, new JSONObject().put("type", "system").put("subtype", "status").put("status", "compacting").put("session_id", s.id));
        String why = "the model wrote no summary";
        try {
            Answer a = ask(s, on, new JSONObject().put("model", on.model).put("messages", messages(told, talk).put(new JSONObject().put("role", "user").put("content", COMPACT))).put("tools", tools.schemas(s)).put("tool_choice", "none"), w -> { });
            if (!a.text.isEmpty()) {
                host.compacted(s, "This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion of the conversation.\n\n" + a.text, size);
                return true;
            }
        } catch (Failed e) { why = e.getMessage(); }
        host.tell(s, new JSONObject().put("type", "system").put("subtype", "status").put("status", JSONObject.NULL).put("compact_result", "failed").put("compact_error", why).put("session_id", s.id));
        return false;
    }

    /** What it's told at each turn before the conversation: where it is, what it can do, and who it is: a Bot, with its memory. */
    private String system(PhoneSession s) throws JSONException, IOException {
        JSONObject of = host.botOf(s);
        String head = (s.bot() ? "You are " + s.meta.optJSONObject("bot").optString("name") + ", a Bot: a chat the user keeps coming back to, with a name and a memory that last. " : "You are the assistant in a chat the user has started. ")
            + "You run on " + host.name() + ", an Android phone in the user's Baude mesh of machines; your model runs on another machine of the mesh. You have no shell. Your tools: files in your own folder on the phone (Read, Write, Edit, Glob; paths are relative to it), questions to the user (AskUserQuestion)"
            + (of != null ? ", and the mesh's hosts and their chats (mcp__mesh__*)" : "") + ". As this chat's permission mode has it, the user may be asked before a tool runs, and may say no."
            + (s.mode().equals("plan") ? " It's plan mode: look, then put your plan to the user with ExitPlanMode; change nothing till they agree." : "") + "\nYour folder: " + s.folder().getPath();
        if (of == null) return head;
        if (!s.bot()) {
            PhoneSession b = host.session(of.optString("id"));
            String memory = b == null || !b.bot() ? "" : host.memory(b);
            return head + "\n\nYou are working as a child of the Bot " + of.optString("name") + "." + (memory.isEmpty() ? "" : "\n\nThe Bot's memory as this run starts:\n<memory>\n" + cut(memory) + "\n</memory>");
        }
        String memory = host.memory(s);
        return head + "\n\nYour memory is the Markdown file " + PhoneHost.MEMORY + " in your folder. It is yours to keep: edit it with your file tools when you learn something worth keeping, and take out what's no longer true. Keep it short and current.\n\n"
            + (memory.isEmpty() ? "Your memory is empty so far." : "Your memory as this turn starts:\n<memory>\n" + cut(memory) + "\n</memory>");
    }

    private static String cut(String s) { return s.substring(0, Math.min(MEMORY, s.length())); }

    /** A transcript as OpenAI's chat messages. */
    static JSONArray talk(String rows) throws JSONException {
        JSONArray out = new JSONArray();
        for (String row : rows.split("\n")) { JSONObject o; try { o = new JSONObject(row); } catch (JSONException cut) { continue; } out = add(out, o); }
        return out;
    }

    /** A transcript's record added to it: a compacted conversation starts again from its summary. */
    static JSONArray add(JSONArray out, JSONObject o) throws JSONException {
        if (o.optString("type").equals("system")) return o.optString("subtype").equals("compact_boundary") ? new JSONArray() : out;
        JSONObject m = o.optJSONObject("message");
        if (m == null || o.optBoolean("isApiErrorMessage")) return out;
        JSONArray blocks = m.opt("content") instanceof String ? new JSONArray().put(new JSONObject().put("type", "text").put("text", m.optString("content"))) : PhoneHost.array(m, "content"), parts = new JSONArray(), calls = new JSONArray();
        boolean plain = true;
        for (JSONObject b : PhoneHost.objects(blocks)) switch (b.optString("type")) {
            case "text": parts.put(new JSONObject().put("type", "text").put("text", b.optString("text"))); break;
            case "image": {
                JSONObject src = b.optJSONObject("source");
                if (src != null) { plain = false; parts.put(new JSONObject().put("type", "image_url").put("image_url", new JSONObject().put("url", "data:" + src.optString("media_type") + ";base64," + src.optString("data")))); }
                break;
            }
            case "document": parts.put(new JSONObject().put("type", "text").put("text", "(A PDF was attached, " + b.optString("title", "untitled") + ": it can't be read here.)")); break;
            case "tool_use": calls.put(new JSONObject().put("id", b.optString("id")).put("type", "function").put("function", new JSONObject().put("name", b.optString("name")).put("arguments", String.valueOf(b.optJSONObject("input"))))); break;
            case "tool_result": out.put(new JSONObject().put("role", "tool").put("tool_call_id", b.optString("tool_use_id")).put("content", PhoneHost.words(b.opt("content")))); break;
            default:
        }
        List<String> texts = new ArrayList<>();
        for (JSONObject p : PhoneHost.objects(parts)) texts.add(p.optString("text"));
        if (o.optString("type").equals("assistant")) {
            JSONObject a = new JSONObject().put("role", "assistant").put("content", texts.isEmpty() && calls.length() > 0 ? JSONObject.NULL : String.join("\n", texts));
            out.put(calls.length() > 0 ? a.put("tool_calls", calls) : a);
        } else if (parts.length() > 0) out.put(new JSONObject().put("role", "user").put("content", plain ? String.join("\n\n", texts) : parts));
        return out;
    }

    // ---- a model, on the host that has it

    private static final class Answer {
        String text = "", finish;
        List<JSONObject> calls = new ArrayList<>();
        JSONObject usage = new JSONObject();
    }

    /** A chat completion, streamed, on a connection of its own: stopping the turn closes it, and the host lets go of its provider. */
    private Answer ask(PhoneSession s, Reach.Served on, JSONObject body, Consumer<String> words) throws Failed, Stopped, JSONException {
        Reach.Host h = null;
        for (Reach.Host x : reach.hosts()) if (x.id.equals(on.member)) h = x;
        if (h == null) throw new Failed(on.memberName + " isn't connected now");
        JSONObject infer = new JSONObject().put("op", "infer").put("req", 2).put("provider", on.provider).put("method", "POST").put("path", "/chat/completions")
            .put("headers", new JSONObject().put("content-type", "application/json").put("accept", "text/event-stream"))
            .put("body", Base64.getEncoder().encodeToString(body.put("stream", true).toString().getBytes(StandardCharsets.UTF_8)));
        CountDownLatch done = new CountDownLatch(1);
        String[] failed = new String[1];
        long[] heard = { System.currentTimeMillis() };
        Stream in = new Stream(words);
        Reach.Line[] line = new Reach.Line[1];
        CountDownLatch made = new CountDownLatch(1);
        line[0] = reach.open(h, new Reach.Heard() {
            private void send(JSONObject o) { try { made.await(); } catch (InterruptedException e) { return; } line[0].send(o); }
            @Override public void opened() { try { send(new JSONObject().put("op", "hello").put("client", "baude-android").put("req", 1)); } catch (JSONException never) { } }
            @Override public void line(JSONObject m) {
                heard[0] = System.currentTimeMillis();
                try {
                    switch (m.optString("op")) {
                        case "hello": send(infer); break;
                        case "infer_head": { JSONObject t = m.optJSONObject("headers"); in.head(m.optInt("status"), t == null ? "" : t.optString("Content-Type", t.optString("content-type"))); break; }
                        case "infer_data": in.feed(Base64.getDecoder().decode(m.optString("data"))); break;
                        case "infer_end": done.countDown(); break;
                        case "error": failed[0] = m.optString("error").isEmpty() ? "the host said no" : m.optString("error"); done.countDown(); break;
                        default:
                    }
                } catch (Exception e) { failed[0] = e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage(); done.countDown(); }
            }
            @Override public void closed(String why) { if (done.getCount() > 0) { if (failed[0] == null) failed[0] = why.isEmpty() ? "the connection ended" : why; done.countDown(); } }
        });
        made.countDown();
        s.stopModel = done::countDown;
        try {
            while (!done.await(250, TimeUnit.MILLISECONDS)) {
                if (s.cancel) throw new Stopped();
                if (System.currentTimeMillis() - heard[0] > WAIT_MS) throw new Failed(on.memberName + " said nothing for " + WAIT_MS / 1000 + " s");
            }
        } catch (InterruptedException e) { throw new Stopped(); } finally { s.stopModel = null; line[0].close(); }
        if (s.cancel) throw new Stopped();
        String who = on.providerName + " on " + on.memberName;
        if (failed[0] != null) throw new Failed(who + ": " + failed[0]);
        return in.answer(who);
    }

    /** An answer read as it comes (server-sent events), or one that came whole. */
    private static final class Stream {
        private final Consumer<String> words;
        private final ByteArrayOutputStream left = new ByteArrayOutputStream();
        private final StringBuilder said = new StringBuilder();
        private final Map<Integer, JSONObject> calls = new TreeMap<>();
        private final Answer a = new Answer();
        private int status;
        private boolean streams;

        Stream(Consumer<String> words) { this.words = words; }

        void head(int status, String type) { this.status = status; streams = status >= 200 && status < 300 && type.contains("event-stream"); }

        void feed(byte[] data) throws Exception {
            for (byte b : data) { if (streams && b == '\n') { event(text()); left.reset(); } else left.write(b); }
        }

        private String text() { return new String(left.toByteArray(), StandardCharsets.UTF_8).trim(); }

        private void event(String line) throws Exception {
            if (!line.startsWith("data:")) return;
            String data = line.substring(5).trim();
            if (data.isEmpty() || data.equals("[DONE]")) return;
            JSONObject o;
            try { o = new JSONObject(data); } catch (JSONException odd) { return; }
            if (o.optJSONObject("usage") != null) a.usage = o.optJSONObject("usage");
            if (o.optJSONObject("error") != null) throw new Failed(o.optJSONObject("error").optString("message", o.optJSONObject("error").toString()));
            JSONObject c = PhoneHost.array(o, "choices").optJSONObject(0), d = c == null ? null : c.optJSONObject("delta");
            if (c != null && !c.isNull("finish_reason")) a.finish = c.optString("finish_reason");
            if (d == null) return;
            String more = PhoneHost.str(d, "content");
            if (!more.isEmpty()) { said.append(more); words.accept(more); }
            for (JSONObject t : PhoneHost.objects(d.optJSONArray("tool_calls"))) {
                int at = t.optInt("index", calls.size());
                if (!calls.containsKey(at)) calls.put(at, new JSONObject().put("id", "").put("name", "").put("arguments", ""));
                JSONObject to = calls.get(at), f = t.optJSONObject("function");
                if (!PhoneHost.str(t, "id").isEmpty()) to.put("id", PhoneHost.str(t, "id"));
                if (f != null) to.put("name", to.optString("name") + PhoneHost.str(f, "name")).put("arguments", to.optString("arguments") + PhoneHost.str(f, "arguments"));
            }
        }

        Answer answer(String who) throws Failed {
            try {
                if (streams) { event(text()); a.text = said.toString().trim(); a.calls.addAll(calls.values()); return a; }
                String body = text();
                JSONObject o;
                try { o = new JSONObject(body); } catch (JSONException odd) { throw new Failed(who + " said: " + body.substring(0, Math.min(300, body.length())) + " (status " + status + ")"); }
                if (status < 200 || status > 299) {
                    JSONObject e = o.optJSONObject("error");
                    throw new Failed(who + ": " + (e != null ? e.optString("message") : o.optString("error").isEmpty() ? "status " + status : o.optString("error")));
                }
                JSONObject c = PhoneHost.array(o, "choices").optJSONObject(0), m = c == null ? null : c.optJSONObject("message");
                if (m == null) throw new Failed(who + "'s answer had no message");
                a.text = PhoneHost.str(m, "content").trim();
                a.finish = PhoneHost.str(c, "finish_reason");
                if (o.optJSONObject("usage") != null) a.usage = o.optJSONObject("usage");
                if (!a.text.isEmpty()) words.accept(a.text);
                for (JSONObject t : PhoneHost.objects(m.optJSONArray("tool_calls"))) { JSONObject f = t.optJSONObject("function"); if (f != null) a.calls.add(new JSONObject().put("id", t.optString("id")).put("name", f.optString("name")).put("arguments", f.optString("arguments"))); }
                return a;
            } catch (Failed e) { throw e; } catch (Exception e) { throw new Failed(who + ": " + e.getMessage()); }
        }
    }
}
