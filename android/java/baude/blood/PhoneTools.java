package baude.blood;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.PathMatcher;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Iterator;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What an agent on this phone has: the files of its own folder (named and shaped as Claude Code's tools, so they're shown as those are), questions to its person, and a Bot's
 * the mesh: the hosts this phone reaches, their chats, one read or sent a message. */
final class PhoneTools {
    /** Characters of a tool's result given back to the model. */
    static final int RESULT = 40000;
    private static final int LINES = 2000, BYTES = 256 * 1024, WAIT_S = 300, WAIT_MOST_S = 1800, NOTIFY_S = 86400;
    static final String ASK = "AskUserQuestion", PLAN = "ExitPlanMode";
    private static final List<String> READS = Arrays.asList("Read", "Glob"), EDITS = Arrays.asList("Write", "Edit");

    static final class Said {
        final String text;
        final boolean wrong;
        Said(String text, boolean wrong) { this.text = text; this.wrong = wrong; }
    }

    private static Said ok(String s) { return new Said(s, false); }
    private static Said no(String s) { return new Said(s, true); }

    private static final String OWN = "[{'name':'Read','description':'Read a text file in your folder: its lines, numbered (offset and limit for part of a long one).','parameters':{'type':'object','properties':{"
        + "'file_path':{'type':'string','description':'The file\\'s path, relative to your folder'},'offset':{'type':'integer','description':'The line to start at (1 is the first)'},'limit':{'type':'integer','description':'How many lines'}},'required':['file_path']}},"
        + "{'name':'Write','description':'Write a file in your folder, made or replaced whole.','parameters':{'type':'object','properties':{'file_path':{'type':'string','description':'The file\\'s path, relative to your folder'},"
        + "'content':{'type':'string','description':'All of what it holds'}},'required':['file_path','content']}},"
        + "{'name':'Edit','description':'Change a file in your folder: old_string replaced by new_string (it must be there once, unless replace_all).','parameters':{'type':'object','properties':{"
        + "'file_path':{'type':'string','description':'The file\\'s path, relative to your folder'},'old_string':{'type':'string','description':'The text to replace, exactly as it is'},'new_string':{'type':'string','description':'What it becomes'},"
        + "'replace_all':{'type':'boolean','description':'Every one of them (default false)'}},'required':['file_path','old_string','new_string']}},"
        + "{'name':'Glob','description':'The files in your folder whose paths match a pattern (** for any folders, * for any name).','parameters':{'type':'object','properties':{'pattern':{'type':'string','description':'A glob, as **/*.md (default: every file)'}},'required':[]}},"
        + "{'name':'AskUserQuestion','description':'Ask the user a question or two, each with options to pick from (they can write their own answer too).','parameters':{'type':'object','properties':{'questions':{'type':'array','items':{'type':'object','required':['question','options'],"
        + "'properties':{'question':{'type':'string','description':'The question, in full'},'header':{'type':'string','description':'A word or two it\\'s about'},'multiSelect':{'type':'boolean','description':'More than one may be picked'},"
        + "'options':{'type':'array','items':{'type':'object','required':['label'],'properties':{'label':{'type':'string','description':'What\\'s picked'},'description':{'type':'string','description':'What it means'}}}}}}}},'required':['questions']}}]";
    private static final String MESH = "[{'name':'mcp__mesh__hosts','description':'The mesh\\'s hosts this phone reaches (this phone first): each one\\'s id, name, whether it\\'s connected now, and the models it runs.','parameters':{'type':'object','properties':{},'required':[]}},"
        + "{'name':'mcp__mesh__chats','description':'The chats on a host (this phone if none\\'s given), newest first: each one\\'s id, title, state, and its Bot\\'s name if it\\'s a Bot.','parameters':{'type':'object','properties':{"
        + "'host':{'type':'string','description':'A host\\'s id or name (mcp__mesh__hosts)'},'bots':{'type':'boolean','description':'Only Bots'}},'required':[]}},"
        + "{'name':'mcp__mesh__read_chat','description':'The last messages of a chat (default 6): who said each, and the text.','parameters':{'type':'object','properties':{'session':{'type':'string','description':'The chat\\'s id (mcp__mesh__chats)'},"
        + "'host':{'type':'string','description':'Its host\\'s id or name; looked for on every host if none'},'last':{'type':'integer','description':'How many messages (default 6)'}},'required':['session']}},"
        + "{'name':'mcp__mesh__message_chat','description':'Send a message to another chat or Bot. It sees it marked as from you, not from its user. Waits for its answer unless wait is false; if the wait runs out, it keeps working and read_chat shows it. "
        + "With wait false, its answer comes to you as a message from it once its turn ends (or the wait on its user it stops at). Only when the user asked for this.','parameters':{'type':'object','properties':{'session':{'type':'string','description':'The chat\\'s id'},"
        + "'text':{'type':'string','description':'What to say, in full: it doesn\\'t see this chat'},'host':{'type':'string','description':'Its host\\'s id or name; looked for if none'},'wait':{'type':'boolean','description':'Wait for its answer (default true)'},"
        + "'notify':{'type':'boolean','description':'With wait false: its answer sent to you as a message from it once its turn ends (default true)'},'timeout_s':{'type':'integer','description':'How long to wait (default 300)'}},'required':['session','text']}}]";
    private static final String LEAVES = "[{'name':'ExitPlanMode','description':'In plan mode: put your plan to the user. If they agree, you may carry it out (your file tools work again).','parameters':{'type':'object','properties':{'plan':{'type':'string','description':'The plan, in Markdown'}},'required':['plan']}}]";

    private final PhoneHost host;
    private final Reach reach;

    PhoneTools(PhoneHost host, Reach reach) { this.host = host; this.reach = reach; }

    /** What a call needs in a chat's permission mode: "allow", "ask", or why it's refused. */
    static String need(String mode, String tool) {
        if (tool.equals(ASK) || tool.equals(PLAN)) return "ask";
        if (READS.contains(tool) || tool.startsWith("mcp__mesh__") || mode.equals("bypassPermissions")) return "allow";
        if (mode.equals("plan")) return "It's plan mode: nothing's changed till the user agrees to your plan (ExitPlanMode)";
        if (mode.equals("dontAsk")) return "It's Don't ask mode: only what's always allowed in this chat runs";
        return mode.equals("auto") || mode.equals("acceptEdits") && EDITS.contains(tool) ? "allow" : "ask";
    }

    private List<JSONObject> tools(PhoneSession s) throws JSONException {
        List<JSONObject> all = new ArrayList<>(PhoneHost.objects(new JSONArray(OWN)));
        if (host.botOf(s) != null) all.addAll(PhoneHost.objects(new JSONArray(MESH)));
        if (s.mode().equals("plan")) all.addAll(PhoneHost.objects(new JSONArray(LEAVES)));
        return all;
    }

    List<String> names(PhoneSession s) throws JSONException {
        List<String> out = new ArrayList<>();
        for (JSONObject t : tools(s)) out.add(t.getString("name"));
        return out;
    }

    /** As OpenAI's API is given them. */
    JSONArray schemas(PhoneSession s) throws JSONException {
        JSONArray out = new JSONArray();
        for (JSONObject t : tools(s)) out.put(new JSONObject().put("type", "function").put("function", t));
        return out;
    }

    Said run(PhoneSession s, String name, JSONObject in) throws Exception {
        switch (name) {
            case "Read": return read(s, in);
            case "Write": return write(s, in);
            case "Edit": return edit(s, in);
            case "Glob": return glob(s, in);
            case ASK: {
                JSONObject a = in.optJSONObject("answers");
                if (a == null) return no("The user didn't answer");
                StringBuilder said = new StringBuilder("The user answered: ");
                for (Iterator<String> k = a.keys(); k.hasNext(); ) { String q = k.next(); said.append('"').append(q).append("\" = \"").append(a.optString(q)).append(k.hasNext() ? "\"\n" : "\""); }
                return ok(said.toString());
            }
            case PLAN: host.setMode(s, "default"); return ok("The user agreed to your plan: carry it out.");
            case "mcp__mesh__hosts": return hosts();
            case "mcp__mesh__chats": return chats(in);
            case "mcp__mesh__read_chat": return readChat(in);
            case "mcp__mesh__message_chat": return message(s, in);
            default: return no("No such tool: " + name);
        }
    }

    // ---- its folder

    /** A path in the agent's folder, relative to it or whole; none for one outside it, links followed. */
    static File inside(PhoneSession s, String path) throws IOException {
        if (path.trim().isEmpty()) return null;
        File root = s.folder().getCanonicalFile(), f = (path.startsWith("/") ? new File(path) : new File(root, path)).getCanonicalFile();
        return f.equals(root) || f.getPath().startsWith(root.getPath() + File.separator) ? f : null;
    }

    private static Said outside(String path) { return no(path + " isn't in your folder: your file tools reach only it"); }
    private static String rel(PhoneSession s, File f) throws IOException { return s.folder().getCanonicalFile().toPath().relativize(f.toPath()).toString(); }
    static String text(File f) throws IOException { return new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8); }
    static void put(File f, String text) throws IOException { Files.write(f.toPath(), text.getBytes(StandardCharsets.UTF_8)); }

    private Said read(PhoneSession s, JSONObject in) throws IOException {
        String path = in.optString("file_path");
        File f = inside(s, path);
        if (f == null) return outside(path);
        if (!f.isFile()) return no("There's no file " + path + " in your folder");
        if (f.length() > 8L * BYTES && !in.has("offset")) return no(rel(s, f) + " is " + f.length() + " bytes: read it in parts (offset, limit)");
        int from = Math.max(1, in.optInt("offset", 1)), most = Math.max(1, Math.min(LINES, in.optInt("limit", LINES))), n = 0;
        StringBuilder out = new StringBuilder();
        try (java.io.BufferedReader r = new java.io.BufferedReader(new java.io.InputStreamReader(new java.io.FileInputStream(f), StandardCharsets.UTF_8))) {
            for (String line; (line = r.readLine()) != null && out.length() <= BYTES; ) {
                if (++n < from) continue;
                if (n >= from + most) break;
                out.append(String.format("%6d", n)).append('\t').append(line, 0, Math.min(2000, line.length())).append('\n');
            }
        }
        return ok(n == 0 ? "(" + rel(s, f) + " is empty)" : out.toString());
    }

    private Said write(PhoneSession s, JSONObject in) throws IOException {
        String path = in.optString("file_path"), text = in.optString("content");
        File f = inside(s, path);
        if (f == null) return outside(path);
        if (f.isDirectory()) return no(path + " is a folder");
        if (!host.live(s, () -> { f.getParentFile().mkdirs(); put(f, text); })) return no("This chat's been deleted");
        return ok("Wrote " + rel(s, f) + " (" + text.getBytes(StandardCharsets.UTF_8).length + " bytes)");
    }

    private Said edit(PhoneSession s, JSONObject in) throws IOException {
        String path = in.optString("file_path"), was = in.optString("old_string"), to = in.optString("new_string");
        File f = inside(s, path);
        if (f == null) return outside(path);
        if (!f.isFile()) return no("There's no file " + path + " in your folder");
        if (was.isEmpty()) return no("old_string is empty: use Write for a new file");
        String text = text(f);
        int n = 0, first = text.indexOf(was);
        for (int at = first; at >= 0; at = text.indexOf(was, at + was.length())) n++;
        if (n == 0) return no("old_string isn't in " + rel(s, f));
        boolean all = in.optBoolean("replace_all");
        if (n > 1 && !all) return no("old_string is in " + rel(s, f) + " " + n + " times: give more of it, or replace_all");
        String now = all ? text.replace(was, to) : text.substring(0, first) + to + text.substring(first + was.length());
        if (!host.live(s, () -> put(f, now))) return no("This chat's been deleted");
        return ok("Edited " + rel(s, f) + (all ? " (" + n + " places)" : ""));
    }

    private Said glob(PhoneSession s, JSONObject in) throws IOException {
        String pattern = in.optString("pattern").trim().isEmpty() ? "**" : in.optString("pattern");
        List<PathMatcher> by = new ArrayList<>();
        by.add(FileSystems.getDefault().getPathMatcher("glob:" + pattern));
        // (**/x matches x at the top too, as claude's does)
        if (pattern.startsWith("**/")) by.add(FileSystems.getDefault().getPathMatcher("glob:" + pattern.substring(3)));
        List<String> found = new ArrayList<>();
        for (File f : PhoneHost.files(s.folder().getCanonicalFile(), Integer.MAX_VALUE)) {
            String p = rel(s, f);
            for (PathMatcher m : by) if (m.matches(Paths.get(p))) { found.add(p); break; }
        }
        Collections.sort(found);
        return ok(found.isEmpty() ? "No files match " + pattern : String.join("\n", found.subList(0, Math.min(500, found.size()))));
    }

    // ---- the mesh

    private Said hosts() throws JSONException {
        JSONArray out = new JSONArray().put(new JSONObject().put("id", host.id()).put("name", host.name()).put("connected", true).put("this_phone", true).put("models", host.values()));
        for (Reach.Host h : reach.hosts()) out.put(new JSONObject().put("id", h.id).put("name", h.name).put("connected", true).put("this_phone", false).put("models", h.models));
        return ok(out.toString(1));
    }

    /** The chats of a host, this phone's own for none. */
    private JSONArray sessions(Reach.Host h) throws Exception {
        if (h == null) return host.listing(false);
        try (Reach.Talk t = new Reach.Talk(reach, h, 15)) {
            hello(t);
            return PhoneHost.array(t.ask(new JSONObject().put("op", "subscribe").put("archived", false), 30), "sessions");
        }
    }

    private void hello(Reach.Talk t) throws Exception { t.ask(new JSONObject().put("op", "hello").put("client", "baude-android"), 15); }

    private boolean mine(String named) { return named.trim().isEmpty() || named.equals(host.id()) || named.equalsIgnoreCase(host.name()); }

    private Said chats(JSONObject in) throws Exception {
        String named = in.optString("host");
        Reach.Host h = mine(named) ? null : reach.host(named);
        if (h == null && !mine(named)) return no("No host " + named + " in reach");
        List<JSONObject> all = new ArrayList<>();
        for (JSONObject x : PhoneHost.objects(sessions(h))) if (!in.optBoolean("bots") || x.optJSONObject("bot") != null) all.add(x);
        all.sort((a, b) -> Double.compare(b.optDouble("said", 0), a.optDouble("said", 0)));
        JSONArray out = new JSONArray();
        for (JSONObject x : all.subList(0, Math.min(50, all.size())))
            out.put(new JSONObject().put("id", x.optString("id")).put("title", PhoneHost.or(x, "title")).put("state", x.optString("state")).put("bot", x.optJSONObject("bot") == null ? JSONObject.NULL : x.optJSONObject("bot").optString("name")));
        return ok(out.toString(1));
    }

    /** Where a chat is: a host, this phone (`h` null), or nowhere (`found` false). */
    private static final class Place { Reach.Host h; boolean found; JSONObject chat; String name; }

    private Place find(String sid, String named) throws Exception {
        Place p = new Place();
        if (mine(named)) {
            p.chat = row(host.listing(true), sid);
            p.name = host.name();
            if (p.chat != null) { p.found = true; return p; }
            if (!named.trim().isEmpty()) return p;
        }
        for (Reach.Host h : reach.hosts()) {
            if (!named.trim().isEmpty() && h != reach.host(named)) continue;
            JSONObject c;
            try { c = row(sessions(h), sid); } catch (IOException away) { continue; }
            if (c != null) { p.h = h; p.name = h.name; p.chat = c; p.found = true; return p; }
        }
        return p;
    }

    private static JSONObject row(JSONArray all, String sid) { for (JSONObject x : PhoneHost.objects(all)) if (x.optString("id").equals(sid)) return x; return null; }

    /** The last things said in a chat: {who: you or bot, text}. */
    private List<String[]> tail(Reach.Host h, String sid, long size, int last) throws Exception {
        long from = Math.max(0, size - 200000);
        JSONObject ask = new JSONObject().put("op", "transcript").put("session", sid).put("offset", from), got;
        if (h == null) got = host.lines(sid, from);
        else try (Reach.Talk t = new Reach.Talk(reach, h, 15)) { hello(t); got = t.ask(ask, 30); }
        String text = new String(java.util.Base64.getDecoder().decode(got.optString("data")), StandardCharsets.UTF_8);
        if (from > 0) text = text.substring(text.indexOf('\n') + 1);
        List<String[]> out = new ArrayList<>();
        for (String line : text.split("\n")) {
            JSONObject o;
            try { o = new JSONObject(line); } catch (JSONException cut) { continue; }
            String type = o.optString("type");
            if (!type.equals("user") && !type.equals("assistant") || o.optBoolean("isMeta") || o.optBoolean("isSidechain") || o.optBoolean("isCompactSummary")) continue;
            String said = PhoneHost.words(o.optJSONObject("message") == null ? null : o.optJSONObject("message").opt("content")).trim();
            if (!said.isEmpty()) out.add(new String[] { type.equals("user") ? "User: " : "It: ", said });
        }
        return out.subList(Math.max(0, out.size() - last), out.size());
    }

    private Said readChat(JSONObject in) throws Exception {
        String sid = in.optString("session");
        Place p = find(sid, in.optString("host"));
        if (!p.found) return no("No chat " + sid + " in reach");
        StringBuilder out = new StringBuilder();
        for (String[] l : tail(p.h, sid, p.chat.optLong("size"), Math.max(1, Math.min(50, in.optInt("last", 6))))) out.append(out.length() > 0 ? "\n\n" : "").append(l[0]).append(l[1]);
        return ok(out.length() == 0 ? "Nothing's been said in it yet" : out.toString());
    }

    /** From this agent, named in it: on another host its own rules say whose it is, as for any app's message. */
    private Said message(PhoneSession s, JSONObject in) throws Exception {
        String sid = in.optString("session"), text = in.optString("text");
        Place p = find(sid, in.optString("host"));
        if (!p.found) return no("No chat " + sid + " in reach");
        if (text.trim().isEmpty()) return no("Nothing to say");
        long before = p.chat.optLong("size");
        if (p.h == null) host.report(sid, text, host.chatSender(s.id));
        else {
            Object said = PhoneHost.saidBy(host.chatSender(s.id), new JSONArray().put(new JSONObject().put("type", "text").put("text", text)));
            JSONObject msg = new JSONObject().put("type", "user").put("message", new JSONObject().put("role", "user").put("content", said));
            JSONObject r;
            try (Reach.Talk t = new Reach.Talk(reach, p.h, 15)) { hello(t); r = t.ask(new JSONObject().put("op", "input").put("session", sid).put("msg", msg), 30); }
            if (r.optString("op").equals("error")) return no(p.name + " didn't take it: " + r.optString("error"));
        }
        if (!in.optBoolean("wait", true)) {
            if (in.optBoolean("notify", true)) { Thread t = new Thread(() -> follow(s, p, sid, before), "notify-" + sid); t.setDaemon(true); t.start(); }
            return ok("Sent to " + p.name);
        }
        String got = answer(s, p, sid, before, System.currentTimeMillis() + 1000L * Math.max(5, Math.min(WAIT_MOST_S, in.optInt("timeout_s", WAIT_S))), false, true);
        return ok(got == null ? "Sent; no answer yet after the wait (mcp__mesh__read_chat later)" : got);
    }

    /** What the turn a message began said last, or (asking) that it waits on its person; none if it's still going by then. */
    private String answer(PhoneSession s, Place p, String sid, long before, long until, boolean asking, boolean stops) throws Exception {
        boolean began = false;
        while (System.currentTimeMillis() < until) {
            Thread.sleep(p.h == null ? 1000 : 3000);
            if (stops && s.cancel || s.deleted) return null;
            JSONObject now;
            try { now = row(sessions(p.h), sid); } catch (IOException away) { continue; }
            if (now == null) continue;
            String state = now.optString("state");
            boolean busy = state.equals("working") || state.equals("waiting");
            began |= busy;
            if (asking && state.equals("waiting")) return WAITS;
            if ((began || now.optLong("size") > before) && !busy) {
                List<String[]> l = tail(p.h, sid, now.optLong("size"), 1);
                return l.isEmpty() || !l.get(0)[0].startsWith("It") ? "It answered with nothing." : l.get(0)[1];
            }
        }
        return null;
    }

    private static final String WAITS = "It's waiting for its user to allow something or answer a question.";

    /** One messaged without waiting: its answer, and first the wait on its person it stops at, sent the agent as messages from it. */
    private void follow(PhoneSession s, Place p, String sid, long before) {
        try {
            long until = System.currentTimeMillis() + 1000L * NOTIFY_S;
            JSONObject from = new JSONObject().put("kind", "chat").put("name", PhoneHost.or(p.chat, "title")).put("host", p.h == null ? host.id() : p.h.id).put("host_name", p.name).put("session", sid);
            for (boolean asking = true; ; asking = false) {
                String got = answer(s, p, sid, before, until, asking, false);
                if (s.deleted) return;
                host.report(s.id, got == null ? "It was still working when the wait ran out." : got, from);
                if (!asking || !WAITS.equals(got)) return;
                for (JSONObject now; System.currentTimeMillis() < until && (now = row(sessions(p.h), sid)) != null && now.optString("state").equals("waiting"); ) Thread.sleep(3000);
            }
        } catch (Exception over) { host.report(s.id, "Lost the connection to its host before it answered.", null); }
    }
}
