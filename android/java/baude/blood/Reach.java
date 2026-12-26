package baude.blood;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The hosts this phone reaches, as the app last told of them, a connection of its agents' own to each, and the models they serve over an API. */
final class Reach {
    /** A connection: whole lines out, and what comes in as it's `heard`. */
    interface Line { void send(JSONObject o); void close(); }
    interface Heard { void opened(); void line(JSONObject o); void closed(String why); }
    interface Opens { Line open(String key, Heard h); }

    static final class Host {
        /** What the shell opens it by, its id in the mesh, and what it's called. */
        final String key, id, name;
        final JSONArray models, providers;
        Host(JSONObject o) {
            key = o.optString("key"); id = o.optString("id"); name = o.optString("name").isEmpty() ? id.substring(0, Math.min(8, id.length())) : o.optString("name");
            models = PhoneHost.array(o, "models"); providers = PhoneHost.array(o, "providers");
        }
    }

    /** A model a host serves: `value` is what a host calls another's model, so Baude says what it is. */
    static final class Served {
        final String member, memberName, provider, providerName, model, display;
        final int window;
        Served(JSONObject o) {
            member = o.optString("member"); memberName = o.optString("member_name"); provider = o.optString("provider"); providerName = o.optString("provider_name");
            model = o.optString("model"); display = o.optString("display"); window = o.optInt("window") > 0 ? o.optInt("window") : WINDOW;
        }
        String value() { return "openai/" + endpoint(member, provider) + "/" + model; }
        JSONObject json() throws JSONException {
            return new JSONObject().put("member", member).put("member_name", memberName).put("provider", provider).put("provider_name", providerName).put("model", model).put("display", display).put("window", window);
        }
    }

    /** A model's context where its host says none. */
    static final int WINDOW = 32768;
    private final Opens opens;
    private volatile List<Host> hosts = new ArrayList<>();

    Reach(Opens opens) { this.opens = opens; }

    void told(JSONArray all) {
        List<Host> now = new ArrayList<>();
        for (JSONObject o : PhoneHost.objects(all)) now.add(new Host(o));
        hosts = now;
    }

    List<Host> hosts() { return hosts; }

    Host host(String named) {
        for (Host h : hosts) if (h.id.equals(named)) return h;
        for (Host h : hosts) if (h.name.equalsIgnoreCase(named)) return h;
        return null;
    }

    /** Another host's provider as an endpoint on a machine, the same every run: the mesh's own rule. */
    static String endpoint(String member, String provider) {
        String slug = provider.toLowerCase(Locale.ROOT).replaceAll("[^a-z0-9_-]", "-");
        if (slug.length() > 17) {
            StringBuilder hex = new StringBuilder();
            try { for (byte b : MessageDigest.getInstance("SHA-1").digest(provider.getBytes(StandardCharsets.UTF_8))) hex.append(String.format("%02x", b)); } catch (NoSuchAlgorithmException never) { }
            slug = slug.substring(0, 10) + "-" + hex.substring(0, Math.min(6, hex.length()));
        }
        String m = member.toLowerCase(Locale.ROOT).replaceAll("[^a-z0-9]", "");
        return "mesh-" + m.substring(0, Math.min(8, m.length())) + "-" + slug;
    }

    /** Every model those hosts serve over an API and that calls tools, by host. */
    List<Served> served() {
        List<Served> out = new ArrayList<>();
        for (Host h : hosts) for (JSONObject p : PhoneHost.objects(h.providers)) for (JSONObject m : PhoneHost.objects(p.optJSONArray("models"))) try {
            String id = m.optString("id"), says = m.optString("name"), of = p.optString("name");
            if (!id.isEmpty()) out.add(new Served(new JSONObject().put("member", h.id).put("member_name", h.name).put("provider", p.optString("id")).put("provider_name", of.isEmpty() ? p.optString("id") : of)
                .put("model", id).put("display", says.isEmpty() ? id : says).put("window", m.optInt("window"))));
        } catch (JSONException never) { }
        return out;
    }

    Served served(String value) {
        for (Served s : served()) if (s.value().equals(value)) return s;
        return null;
    }

    Line open(Host h, Heard heard) { return opens.open(h.key, heard); }

    /** Requests to a host on a connection of their own, each waited for. */
    static final class Talk implements AutoCloseable {
        private final BlockingQueue<JSONObject> came = new ArrayBlockingQueue<>(256);
        private final Line line;
        private int next = 1;

        Talk(Reach r, Host h, long seconds) throws java.io.IOException {
            line = r.open(h, new Heard() {
                @Override public void opened() { put("{\"op\":\"_open\"}"); }
                @Override public void line(JSONObject o) { came.offer(o); }
                @Override public void closed(String why) { try { came.offer(new JSONObject().put("op", "_closed").put("error", why)); } catch (JSONException never) { } }
                private void put(String s) { try { came.offer(new JSONObject(s)); } catch (JSONException never) { } }
            });
            boolean ok = false;
            try { wait("_open", -1, seconds); ok = true; } finally { if (!ok) line.close(); }
        }

        JSONObject ask(JSONObject o, long seconds) throws java.io.IOException {
            int n = next++;
            try { o.put("req", n); } catch (JSONException never) { }
            line.send(o);
            return wait("", n, seconds);
        }

        private JSONObject wait(String op, int req, long seconds) throws java.io.IOException {
            long until = System.nanoTime() + seconds * 1000000000L;
            while (true) {
                JSONObject o;
                try { o = came.poll(Math.max(0, until - System.nanoTime()), TimeUnit.NANOSECONDS); } catch (InterruptedException e) { throw new java.io.IOException("stopped"); }
                if (o == null) throw new java.io.IOException("no answer");
                if (o.optString("op").equals("_closed")) throw new java.io.IOException(o.optString("error").isEmpty() ? "the connection ended" : o.optString("error"));
                if (op.isEmpty() ? o.optInt("req", -1) == req : o.optString("op").equals(op)) return o;
            }
        }

        @Override public void close() { line.close(); }
    }
}
