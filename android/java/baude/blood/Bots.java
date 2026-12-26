package baude.blood;

import android.app.Activity;
import android.app.Person;
import android.content.Intent;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.net.Uri;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The person's Bots in Android's share sheet and the app's own long-press menu, and what another app shares. Which Bots, and what comes of a share, is the app's (views/share.blood). */
final class Bots {
    private static final String CATEGORY = "baude.blood.BOT";
    private static final int ACROSS = 216;

    /** {bots: [{host, id, name, picture?, top, foot, ink, letters}]}, the one last active first. */
    static JSONObject are(Activity in, JSONObject what) throws JSONException {
        ShortcutManager all = in.getSystemService(ShortcutManager.class);
        JSONArray bots = what.getJSONArray("bots");
        List<ShortcutInfo> mine = new ArrayList<>();
        Set<String> there = new HashSet<>();
        for (int i = 0; i < bots.length() && i < all.getMaxShortcutCountPerActivity(); i++) {
            JSONObject b = bots.getJSONObject(i);
            String id = b.getString("host") + "/" + b.getString("id"), name = b.getString("name");
            there.add(id);
            Intent open = new Intent(in, MainActivity.class).setAction(Intent.ACTION_VIEW)
                .putExtra(Told.OPEN, new JSONObject().put("host", b.getString("host")).put("id", b.getString("id")).toString());
            mine.add(new ShortcutInfo.Builder(in, id).setShortLabel(name).setLongLabel(name).setIcon(Icon.createWithAdaptiveBitmap(icon(b)))
                .setIntent(open).setPerson(new Person.Builder().setName(name).setKey(id).setBot(true).build())
                .setLongLived(true).setCategories(Collections.singleton(CATEGORY)).setRank(i).build());
        }
        List<String> gone = new ArrayList<>(), back = new ArrayList<>();
        for (ShortcutInfo s : all.getPinnedShortcuts()) {
            if (!there.contains(s.getId()) && s.isEnabled()) gone.add(s.getId());
            if (there.contains(s.getId()) && !s.isEnabled()) back.add(s.getId());
        }
        if (!back.isEmpty()) all.enableShortcuts(back);
        all.setDynamicShortcuts(mine);
        // (one on the home screen would open an empty chat)
        if (!gone.isEmpty()) all.disableShortcuts(gone, "This Bot isn't there any more");
        return new JSONObject();
    }

    /** Its picture filling what the launcher cuts it to, or its letters on its colours. */
    private static Bitmap icon(JSONObject b) throws JSONException {
        Bitmap out = Bitmap.createBitmap(ACROSS, ACROSS, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(out);
        byte[] raw = Base64.getDecoder().decode(b.optString("picture"));
        Bitmap p = raw.length == 0 ? null : BitmapFactory.decodeByteArray(raw, 0, raw.length);
        if (p != null) {
            // (once to the edges, and whole where every launcher shows it)
            for (int edge : new int[] { ACROSS, ACROSS * 72 / 108 }) {
                float k = (float)edge / Math.min(p.getWidth(), p.getHeight());
                int w = (int)(p.getWidth() * k), h = (int)(p.getHeight() * k);
                c.drawBitmap(p, null, new Rect((ACROSS - w) / 2, (ACROSS - h) / 2, (ACROSS + w) / 2, (ACROSS + h) / 2), new Paint(Paint.FILTER_BITMAP_FLAG));
            }
            return out;
        }
        Paint ground = new Paint(), ink = new Paint(Paint.ANTI_ALIAS_FLAG);
        ground.setShader(new LinearGradient(0, 0, 0, ACROSS, colour(b, "top"), colour(b, "foot"), Shader.TileMode.CLAMP));
        c.drawPaint(ground);
        ink.setColor(colour(b, "ink"));
        ink.setTypeface(Typeface.DEFAULT_BOLD);
        ink.setTextAlign(Paint.Align.CENTER);
        ink.setTextSize(0.4f * ACROSS * 66 / 108);
        Paint.FontMetrics m = ink.getFontMetrics();
        c.drawText(b.optString("letters"), ACROSS / 2f, ACROSS / 2f - (m.ascent + m.descent) / 2, ink);
        return out;
    }

    private static int colour(JSONObject b, String which) throws JSONException { return Integer.parseInt(b.getString(which), 16) | 0xff000000; }

    static boolean isShare(Intent with) {
        String does = with.getAction();
        return (Intent.ACTION_SEND.equals(does) || Intent.ACTION_SEND_MULTIPLE.equals(does)) && (with.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0;
    }

    /** What's shared: its words, and its files as Android names them. */
    static String words(Intent with, boolean files) {
        CharSequence one = with.getCharSequenceExtra(Intent.EXTRA_TEXT);
        List<CharSequence> many = one == null ? with.getCharSequenceArrayListExtra(Intent.EXTRA_TEXT) : null;
        String said = one != null ? one.toString().trim() : many != null ? String.join("\n", many).trim() : "";
        String about = with.getStringExtra(Intent.EXTRA_SUBJECT);
        return said.isEmpty() && !files && about != null ? about.trim() : said;
    }

    @SuppressWarnings("deprecation")
    static List<Uri> files(Intent with) {
        List<Uri> all = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(with.getAction())) { Uri one = with.getParcelableExtra(Intent.EXTRA_STREAM); if (one != null) all.add(one); }
        else { List<Uri> many = with.getParcelableArrayListExtra(Intent.EXTRA_STREAM); if (many != null) all.addAll(many); }
        // (some apps give them only so)
        if (all.isEmpty() && with.getClipData() != null) for (int i = 0; i < with.getClipData().getItemCount(); i++) { Uri u = with.getClipData().getItemAt(i).getUri(); if (u != null) all.add(u); }
        // (never a file of this app's own, handed back to it by another)
        all.removeIf(u -> !"content".equals(u.getScheme()) || String.valueOf(u.getAuthority()).startsWith("baude.blood"));
        return all;
    }

    /** The Bot it was given to in the share sheet: {host, id}; none for Baude itself. */
    static JSONObject to(Intent with) throws JSONException {
        String id = with.getStringExtra(Intent.EXTRA_SHORTCUT_ID);
        int cut = id == null ? -1 : id.lastIndexOf('/');
        return cut < 1 ? null : new JSONObject().put("host", id.substring(0, cut)).put("id", id.substring(cut + 1));
    }
}
