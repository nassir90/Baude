package baude.blood;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffXfermode;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import org.json.JSONException;
import org.json.JSONObject;

/** Notifications: told, taken back, and what's pressed handed on. When there's one to tell is the app's (client/notify.blood). */
final class Told {
    /** On the intent a pressed one opens the app with: its `open`, as it came. */
    static final String OPEN = "baude.blood.open";
    static final int ASKED = 3;
    private static final String CHATS = "chats", WAY = "baude.way", HOST = "baude.host", CHAT = "baude.chat";
    private static final int ONE = 1, ACROSS = 192, LOGO = 72, GAP = 6;
    private final Activity in;
    private final NotificationManager all;

    Told(Activity in) {
        this.in = in;
        all = (NotificationManager)in.getSystemService(Context.NOTIFICATION_SERVICE);
        NotificationChannel c = new NotificationChannel(CHATS, "Notifications", NotificationManager.IMPORTANCE_HIGH);
        // (locked: whose it is, not what it says)
        c.setLockscreenVisibility(Notification.VISIBILITY_PRIVATE);
        all.createNotificationChannel(c);
    }

    /** One that's up: `way` is what its host is reached by, `host` and `chat` what the app knows the chat by. */
    static final class One { String id, way, host, chat; }

    static List<One> all(Context in) {
        List<One> out = new ArrayList<>();
        for (StatusBarNotification n : in.getSystemService(NotificationManager.class).getActiveNotifications()) {
            if (!CHATS.equals(n.getNotification().getChannelId()) || n.getTag() == null) continue;
            One o = new One();
            o.id = n.getTag();
            o.way = n.getNotification().extras.getString(WAY, "");
            o.host = n.getNotification().extras.getString(HOST, "");
            o.chat = n.getNotification().extras.getString(CHAT, "");
            out.add(o);
        }
        return out;
    }

    static void takeBack(Context in, String id) { in.getSystemService(NotificationManager.class).cancel(id, ONE); }

    /** One of ours is up. */
    static boolean up(Context in) {
        return !all(in).isEmpty();
    }

    private boolean may() { return android.os.Build.VERSION.SDK_INT < 33 || in.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED; }

    /** The first server sign-in or SSH connection, including one made while the activity was away. */
    private boolean connected, front;

    void signedIn() { connected = true; ask(); }
    void front(boolean on) { front = on; if (on) ask(); }

    private void ask() {
        if (!front || !connected || in.isFinishing() || in.isDestroyed() || android.os.Build.VERSION.SDK_INT < 33) return;
        android.content.SharedPreferences prefs = in.getSharedPreferences("notifications", Context.MODE_PRIVATE);
        if (prefs.getBoolean("asked", false)) return;
        prefs.edit().putBoolean("asked", true).apply();
        if (!may() && !in.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))
            in.requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, ASKED);
    }

    JSONObject tell(JSONObject o) throws JSONException, IOException {
        if (!may() || !all.areNotificationsEnabled()) throw new IOException("notifications aren't allowed for Baude on this phone");
        String id = o.getString("id"), title = o.optString("title"), body = o.optString("body");
        JSONObject open = o.optJSONObject("open");
        Intent to = new Intent(in, MainActivity.class).setAction("baude.blood.told").addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        if (open != null) to.putExtra(OPEN, open.toString());
        PendingIntent pressed = PendingIntent.getActivity(in, id.hashCode(), to, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder n = plain(title).setContentText(body).setStyle(new Notification.BigTextStyle().bigText(body))
            .setContentIntent(pressed).setAutoCancel(true).setVisibility(Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(plain(title).build());
        if (open != null && o.optBoolean("bot")) {
            String chat = open.getString("id");
            android.app.Person me = new android.app.Person.Builder().setName(in.getTitle()).build();
            n.setShortcutId(chat).setLocusId(new android.content.LocusId(chat))
                .setStyle(new Notification.MessagingStyle(me).addMessage(body, System.currentTimeMillis(), Bots.person(chat, title)));
        }
        Bitmap face = picture(o.optString("picture"));
        if (face != null) n.setLargeIcon(face);
        // (what it's about goes with it: the app may be gone by the time it's seen elsewhere)
        Bundle about = new Bundle();
        about.putString(WAY, o.optString("way"));
        about.putString(HOST, open == null ? "" : open.optString("host"));
        about.putString(CHAT, open == null ? "" : open.optString("id"));
        n.addExtras(about);
        all.notify(id, ONE, n.build());
        Seen.later(in);
        return new JSONObject();
    }

    private Notification.Builder plain(String title) { return new Notification.Builder(in, CHATS).setSmallIcon(R.drawable.told).setContentTitle(title); }

    JSONObject takeBack(JSONObject o) throws JSONException { all.cancel(o.getString("id"), ONE); return new JSONObject(); }

    /** A Bot's picture round, Baude's logo in its corner, cut out of it. */
    private Bitmap picture(String base64) {
        if (base64.isEmpty()) return null;
        byte[] raw = Base64.getDecoder().decode(base64);
        Bitmap p = BitmapFactory.decodeByteArray(raw, 0, raw.length);
        if (p == null) return null;
        Bitmap out = Bitmap.createBitmap(ACROSS, ACROSS, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(out);
        float k = (float)ACROSS / Math.min(p.getWidth(), p.getHeight()), half = ACROSS / 2f, at = ACROSS - LOGO;
        Matrix m = new Matrix();
        m.setScale(k, k);
        m.postTranslate((ACROSS - p.getWidth() * k) / 2, (ACROSS - p.getHeight() * k) / 2);
        BitmapShader fill = new BitmapShader(p, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP);
        fill.setLocalMatrix(m);
        Paint ink = new Paint(Paint.ANTI_ALIAS_FLAG | Paint.FILTER_BITMAP_FLAG), none = new Paint(Paint.ANTI_ALIAS_FLAG);
        ink.setShader(fill);
        c.drawCircle(half, half, half, ink);
        none.setXfermode(new PorterDuffXfermode(PorterDuff.Mode.CLEAR));
        c.drawCircle(at + LOGO / 2f, at + LOGO / 2f, LOGO / 2f + GAP, none);
        Drawable logo = in.getDrawable(R.mipmap.ic_launcher);
        if (logo != null) { logo.setBounds((int)at, (int)at, ACROSS, ACROSS); logo.draw(c); }
        return out;
    }
}
