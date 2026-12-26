package baude.blood;

import java.io.File;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.CompletableFuture;
import org.json.JSONArray;
import org.json.JSONObject;

/** One of this phone's agents: what's kept of it (`meta`), and what's going on in it now. All of it under PhoneHost's lock but what's volatile. */
final class PhoneSession {
    /** Said to an ask by a turn that's stopped: none of its answers. */
    static final JSONObject STOPPED = new JSONObject();
    final JSONObject meta;
    final String id;
    /** Attached: told what it asks. Those live are told everything it says, as it says it. */
    final Set<PhoneHost.Head> viewers = new HashSet<>(), live = new HashSet<>();
    /** A permission it asks, not answered yet (its control_request), and its answer, waited for at its turn. */
    final Map<String, JSONObject> asks = new LinkedHashMap<>();
    final Map<String, CompletableFuture<JSONObject>> waits = new HashMap<>();
    final Set<String> always = new TreeSet<>();
    /** Who sent each message queued, by its uuid: not told it as it's taken. */
    final Map<String, PhoneHost.Head> queuedBy = new HashMap<>();
    /** Its conversation as the model's API has it: read once, then added to as it goes. */
    JSONArray talk;
    /** Its sender store, {uuid: sender}, once it's read. */
    JSONObject senders;
    volatile boolean busy, cancel, deleted;
    /** The model call going on, let go of: its host stops generating. */
    volatile Runnable stopModel;

    PhoneSession(JSONObject meta) { this.meta = meta; id = meta.optString("id"); }

    File folder() { return new File(meta.optString("cwd")); }

    boolean bot() { return meta.optJSONObject("bot") != null; }

    boolean brief() { return meta.optBoolean("ephemeral"); }

    /** A new chat not written in yet, not a Bot: dropped once nobody's on it. */
    boolean left() { return meta.optBoolean("draft") && !bot(); }

    String mode() { String m = meta.optString("mode"); return m.trim().isEmpty() ? "default" : m; }

    String model() { return meta.optString("model"); }
}
