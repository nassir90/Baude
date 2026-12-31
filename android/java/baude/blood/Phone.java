package baude.blood;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;
import android.provider.Settings;
import org.json.JSONException;
import org.json.JSONObject;

/** The phone itself: its name in the mesh and its key, as the app's This phone page has them (client/phone.blood). */
final class Phone {
    private final Context in;
    private final Wire wire;
    private final SharedPreferences kept, trusted;
    private String unread = "", unmade = "", line = "";

    private final PhoneHost host;

    Phone(Context in, Wire wire) {
        this.in = in;
        this.wire = wire;
        kept = in.getSharedPreferences("phone", Context.MODE_PRIVATE);
        String id = kept.getString("id", "");
        if (id.isEmpty()) { id = java.util.UUID.randomUUID().toString(); kept.edit().putString("id", id).apply(); }
        SharedPreferences server = in.getApplicationContext().getSharedPreferences("server", Context.MODE_PRIVATE);
        java.io.File own = new java.io.File(in.getFilesDir(), "phone");
        trusted = in.getApplicationContext().getSharedPreferences("trusted", Context.MODE_PRIVATE);
        SharedPreferences known = trusted;
        host = PhoneHost.of(own, id, name(), (key, heard) -> Wire.channel(server, known, key, heard), Telemetry.of(in, own, id));
        host.telemetry.onSnapshot = () -> wire.says("holds", new JSONObject());
        host.onTrash = this::say;
        wire.phone(host);
    }

    private String name() { String n = kept.getString("name", ""); return n.isEmpty() ? device() : n; }

    /** The app's in front, or was put away. */
    void front(boolean on) { host.telemetry.front(on); if (on) assistant(); }

    /** Whether Baude is the phone's digital assistant: said each time the app's in front, as one may have come back from Android's page. */
    void assistant() {
        android.app.role.RoleManager roles = in.getSystemService(android.app.role.RoleManager.class);
        boolean chosen = roles != null && roles.isRoleAvailable(android.app.role.RoleManager.ROLE_ASSISTANT) && roles.isRoleHeld(android.app.role.RoleManager.ROLE_ASSISTANT);
        String state = "none";
        if (chosen) {
            // (chosen before Baude had an assistant service, Android runs the old kind till it restarts, or till it's chosen again)
            boolean runs = android.service.voice.VoiceInteractionService.isActiveService(in, new android.content.ComponentName(in, Assistant.class));
            // (5: the digital assistant. A phone that hasn't the setting says nothing of it)
            int held = Settings.Global.getInt(in.getContentResolver(), "power_button_long_press", 5);
            state = !runs ? "old" : held != 5 ? "power" : "on";
        }
        try { wire.says("assistant", new JSONObject().put("state", state).put("over", Settings.canDrawOverlays(in))); } catch (JSONException never) { }
    }

    /** Android's page where the digital assistant is chosen: the assistant role can't be asked for (its `requestable` is false). */
    private void assistantPage() {
        // (chosen and run as it should be: the power button's page is Android's own, with no way in from outside but its settings)
        android.app.role.RoleManager roles = in.getSystemService(android.app.role.RoleManager.class);
        boolean runs = roles != null && roles.isRoleHeld(android.app.role.RoleManager.ROLE_ASSISTANT)
            && android.service.voice.VoiceInteractionService.isActiveService(in, new android.content.ComponentName(in, Assistant.class));
        String[] pages = runs && Settings.Global.getInt(in.getContentResolver(), "power_button_long_press", 5) != 5
            ? new String[] { Settings.ACTION_SETTINGS }
            : new String[] { Settings.ACTION_VOICE_INPUT_SETTINGS, Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS, Settings.ACTION_SETTINGS };
        for (String page : pages) {
            try { in.startActivity(new Intent(page).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); return; }
            catch (android.content.ActivityNotFoundException none) { }
        }
    }

    JSONObject take(JSONObject asked) throws JSONException, java.io.IOException {
        switch (asked.getString("do")) {
            case "used": in.getSystemService(android.content.pm.ShortcutManager.class).reportShortcutUsed(asked.getString("session")); break;
            case "read": read(); break;
            case "assistant": assistantPage(); break;
            case "over apps": {
                android.net.Uri us = android.net.Uri.parse("package:" + in.getPackageName());
                try { in.startActivity(new Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, us).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); }
                catch (android.content.ActivityNotFoundException none) { in.startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, us).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); }
                break;
            }
            case "share":
                if (!line.isEmpty()) {
                    Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, line);
                    in.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                }
                break;
            case "make":
                unread = unmade = "";
                try { line = PhoneKey.make().line(); } catch (Exception e) { unmade = why(e); }
                say();
                break;
            case "rename": {
                String name = asked.getString("name").trim();
                SharedPreferences.Editor e = kept.edit();
                if (name.isEmpty()) e.remove("name"); else e.putString("name", name);
                e.apply();
                host.rename(name());
                say();
                break;
            }
            // (the hosts the app has joined, and what they serve: its agents' models)
            case "reach": host.reach.told(asked.getJSONArray("hosts")); host.changed(); break;
            // (what was shown is kept, never what's said here: Ssh)
            case "trust": if (!Ssh.trust(trusted, asked.getString("key").replaceFirst("^ssh:", ""), asked.getString("fingerprint"))) throw new java.io.IOException("the host's key isn't trusted yet"); break;
            case "forget": Ssh.forget(trusted, asked.getString("key").replaceFirst("^ssh:", "")); break;
            case "holds": host.telemetry.holds(asked.getJSONArray("held")); break;
            case "restore": host.putBack(asked.getString("session")); break;
            case "restart":
                in.startActivity(android.content.Intent.makeRestartActivityTask(new android.content.ComponentName(in, MainActivity.class)));
                Runtime.getRuntime().exit(0);
                break;
            default: throw new JSONException("Baude can't do this on a phone yet");
        }
        return new JSONObject();
    }

    /** Its key looked at, and all of it said. One that can't be read isn't none: it's never made anew for that. */
    void read() {
        unread = unmade = "";
        try { PhoneKey k = PhoneKey.load(); line = k == null ? "" : k.line(); } catch (Exception e) { line = ""; unread = why(e); }
        say();
    }

    private void say() {
        try {
            wire.says("phone", new JSONObject().put("name", kept.getString("name", "")).put("device", device()).put("key", line).put("unread", unread).put("unmade", unmade).put("runs", true).put("trash", host.trashed()).put("pid", android.os.Process.myPid()));
        } catch (JSONException never) { }
    }

    private static String why(Exception e) { return e.getMessage() == null ? e.getClass().getSimpleName() : e.getMessage(); }

    /** What Android calls it: its name in the settings, else its model's. */
    private String device() {
        String set = Settings.Global.getString(in.getContentResolver(), "device_name");
        if (set == null || set.trim().isEmpty()) set = Build.MODEL;
        return set == null || set.trim().isEmpty() ? "Phone" : set.trim();
    }
}
