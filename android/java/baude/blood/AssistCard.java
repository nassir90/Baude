package baude.blood;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.text.Layout;
import android.text.StaticLayout;
import android.text.TextPaint;
import android.text.TextUtils;
import android.view.MotionEvent;
import android.view.View;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The voice card on the phone: what desktop/native/card.m draws on a Mac, drawn the same from the same words (views/voice/card.blood,
 * {do: "card"}), in the assistant's session over whatever app is in front, or in a window of its own (FloatingCard). A press is told as card.m tells it: pause, end, or open (on
 * the face or the name). Until Baude has said what's on it, it's the last card it said, with nothing heard yet. */
final class AssistCard extends View {
    /** card.m's measures, in points: a point is a fifth larger than Android's dp here, as Baude's own views are. */
    private static final float WIDE = 248, PAD = 11, FACE = 44, BUTTON = 28;

    interface Pressed { void pressed(String what); }

    private final float pt;
    private final Typeface icons;
    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final TextPaint text = new TextPaint(Paint.ANTI_ALIAS_FLAG);
    private JSONObject d = new JSONObject();
    private Bitmap face;
    private String facePicture = "";
    private String held;
    private Pressed pressed = what -> {};

    AssistCard(Context in) {
        super(in);
        pt = in.getResources().getDisplayMetrics().density * 1.2f;
        Typeface t = null;
        try { t = Typeface.createFromAsset(in.getAssets(), "fonts/icons.ttf"); } catch (RuntimeException none) { }
        icons = t;
        setContentDescription("Meta");
    }

    void onPress(Pressed p) { pressed = p; }

    /** Dragged: how far from where the finger went down, in pixels, and whether it's let go of. */
    interface Dragged { void dragged(float dx, float dy, boolean done); }
    private Dragged dragged;
    private float downX, downY;
    private boolean dragging;
    void onDrag(Dragged d) { dragged = d; }

    /** What Baude says is on it; kept, so the next press shows the same at once. */
    void show(JSONObject said) {
        d = said;
        String picture = d.optString("picture");
        if (!picture.equals(facePicture)) {
            facePicture = picture;
            face = null;
            if (!picture.isEmpty()) {
                try { byte[] png = android.util.Base64.decode(picture, android.util.Base64.DEFAULT); face = BitmapFactory.decodeByteArray(png, 0, png.length); } catch (IllegalArgumentException bad) { }
            }
        }
        // (what TalkBack reads of it: whose it is and what it says)
        String says = d.optString("status").isEmpty() ? d.optString("caption") : d.optString("status");
        setContentDescription(says.isEmpty() ? d.optString("name") : d.optString("name") + ". " + says);
        requestLayout();
        invalidate();
    }

    static void keep(Context in, JSONObject said) {
        // (what was heard isn't kept: only how the card looks)
        try {
            JSONObject k = new JSONObject(said.toString());
            k.put("caption", "").put("status", "").put("paused", false);
            in.getSharedPreferences("card", Context.MODE_PRIVATE).edit().putString("last", k.toString()).apply();
        } catch (JSONException never) { }
    }

    static JSONObject last(Context in) {
        SharedPreferences p = in.getSharedPreferences("card", Context.MODE_PRIVATE);
        try { return new JSONObject(p.getString("last", "{}")); } catch (JSONException bad) { return new JSONObject(); }
    }

    // ---- measures

    /** Its words' size: Baude's, grown as Android's font size grows them (as Baude's own screens are, on Android's own curve). */
    private float size() {
        float s = (float) d.optDouble("size", 12);
        if (!(s > 0)) s = 12;
        android.util.DisplayMetrics m = getResources().getDisplayMetrics();
        float grown = android.util.TypedValue.applyDimension(android.util.TypedValue.COMPLEX_UNIT_SP, s, m) / (s * m.density);
        return s * pt * Math.max(1f, grown);
    }
    private float line() { return (float) Math.ceil(size() * 1.25f); }
    private int ink(String name, float alpha) {
        JSONArray c = d.optJSONObject("colours") == null ? null : d.optJSONObject("colours").optJSONArray(name);
        if (c == null || c.length() < 3) return defaults(name, alpha);
        return Color.argb(Math.round(alpha * 255), c.optInt(0), c.optInt(1), c.optInt(2));
    }
    private static int defaults(String name, float alpha) {
        int rgb;
        switch (name) {
            case "ground": rgb = 0x2a2b30; break;
            case "rule": rgb = 0x45464c; break;
            case "accent": case "accent_ground": rgb = 0x6c8cd5; break;
            case "red": rgb = 0xe0625a; break;
            case "top": rgb = 0x8b6cd5; break;
            case "bottom": rgb = 0x5a4aa8; break;
            default: rgb = 0xf2f2f2;
        }
        return (Math.round(alpha * 255) << 24) | rgb;
    }

    private StaticLayout caption(float wide) {
        String said = d.optString("caption");
        if (said.isEmpty()) return null;
        text.setTypeface(Typeface.DEFAULT);
        text.setTextSize(size());
        text.setColor(ink("ink", 1));
        StaticLayout.Builder b = StaticLayout.Builder.obtain(said, 0, said.length(), text, Math.max(1, (int) wide)).setLineSpacing(line() - text.getFontSpacing(), 1);
        // (an answer: its start, what doesn't fit cut off at its end)
        if (d.optBoolean("start")) b.setMaxLines(2).setEllipsize(TextUtils.TruncateAt.END);
        return b.build();
    }

    /** A notice (over the lock, say), under the name and its button, all of it: it's what they need to read, so the card grows to it. */
    private StaticLayout status(float wide) {
        String status = d.optString("status");
        if (status.isEmpty()) return null;
        text.setTypeface(Typeface.DEFAULT);
        text.setTextSize(size());
        text.setColor(ink("ink", 1));
        return StaticLayout.Builder.obtain(status, 0, status.length(), text, Math.max(1, (int) wide)).setLineSpacing(line() - text.getFontSpacing(), 1).build();
    }

    float tall() {
        StaticLayout c = caption(WIDE * pt - PAD * pt * 2), n = status(WIDE * pt - PAD * pt * 2);
        float said = c == null ? 0 : Math.min(c.getHeight(), line() * 2), told = n == null ? 0 : n.getHeight();
        return PAD * pt * 2 + Math.max(FACE * pt, line() + 4 * pt + BUTTON * pt) + (told > 0 ? 7 * pt + told : 0) + (said > 0 ? 7 * pt + said : 0);
    }

    @Override protected void onMeasure(int w, int h) { setMeasuredDimension(Math.round(WIDE * pt), Math.round(tall())); }

    /** The buttons: card.m's (pause and end on the left, a screenshot on the right, no sending by hand: what's said goes by itself), and
     * on the right, Baude itself full screen. A notice has only end. */
    private String[] buttons() {
        // (over the lock: only ×, nothing that would open Baude or reach Meta)
        if (!d.optString("status").isEmpty() || d.optBoolean("behind_lock")) return new String[] { "end" };
        // (over other apps by itself: what a dictation says can be sent by hand; its shot is only the assistant's to take)
        if (dragged != null) return new String[] { "pause", "end", d.optBoolean("send") ? "send" : "up" };
        return d.optBoolean("shot") ? new String[] { "pause", "end", "shot", "up" } : new String[] { "pause", "end", "up" };
    }
    private RectF box(int i) {
        String[] b = buttons();
        float y = PAD * pt + line() + 4 * pt, x;
        int right = b.length - 1 - i;
        if (b[i].equals("up") || b[i].equals("shot") || b[i].equals("send")) x = getWidth() - (PAD + BUTTON + right * (BUTTON + 6)) * pt;
        else x = (PAD + FACE + 10 + i * (BUTTON + 6)) * pt;
        return new RectF(x, y, x + BUTTON * pt, y + BUTTON * pt);
    }
    private String at(float x, float y) {
        String[] b = buttons();
        for (int i = 0; i < b.length; i++) { RectF r = box(i); r.inset(-3 * pt, -6 * pt); if (r.contains(x, y)) return b[i].equals("up") ? "open" : b[i]; }
        return d.optBoolean("behind_lock") ? "" : "open";
    }

    // ---- drawn

    private void glyph(Canvas c, String g, RectF r, int color) {
        if (icons == null || g.isEmpty()) return;
        text.setTypeface(icons);
        text.setTextSize(16 * pt);
        text.setColor(color);
        float w = text.measureText(g);
        Paint.FontMetrics m = text.getFontMetrics();
        c.drawText(g, r.centerX() - w / 2, r.centerY() - (m.ascent + m.descent) / 2, text);
    }

    @Override protected void onDraw(Canvas c) {
        float radius = (float) d.optDouble("radius", 12) * pt, w = getWidth(), h = getHeight();
        RectF card = new RectF(0.5f, 0.5f, w - 0.5f, h - 0.5f);
        paint.setStyle(Paint.Style.FILL);
        paint.setShader(null);
        paint.setColor(ink("ground", 1));
        c.drawRoundRect(card, radius, radius, paint);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(1);
        paint.setColor(ink("rule", 1));
        c.drawRoundRect(card, radius, radius, paint);
        paint.setStyle(Paint.Style.FILL);

        RectF round = new RectF(PAD * pt, PAD * pt, (PAD + FACE) * pt, (PAD + FACE) * pt);
        if (face != null) {
            c.save();
            android.graphics.Path clip = new android.graphics.Path();
            clip.addOval(round, android.graphics.Path.Direction.CW);
            c.clipPath(clip);
            c.drawBitmap(face, null, round, paint);
            c.restore();
        } else {
            paint.setShader(new LinearGradient(0, round.top, 0, round.bottom, ink("top", 1), ink("bottom", 1), Shader.TileMode.CLAMP));
            c.drawOval(round, paint);
            paint.setShader(null);
            text.setTypeface(Typeface.DEFAULT_BOLD);
            text.setTextSize(FACE * pt * 0.42f);
            text.setColor(ink("letters", 1));
            String who = d.optString("initials", "M");
            Paint.FontMetrics m = text.getFontMetrics();
            c.drawText(who, round.centerX() - text.measureText(who) / 2, round.centerY() - (m.ascent + m.descent) / 2, text);
        }

        int ink = ink("ink", 1), accent = ink("accent", 1), red = ink("red", 1);
        float x = (PAD + FACE + 10) * pt, wide = w - PAD * pt - x;
        text.setTypeface(Typeface.create(Typeface.DEFAULT, 600, false));
        text.setTextSize(size());
        text.setColor(ink);
        String name = TextUtils.ellipsize(d.optString("name", "Meta"), text, wide, TextUtils.TruncateAt.END).toString();
        Paint.FontMetrics m = text.getFontMetrics();
        c.drawText(name, x, PAD * pt + (line() - (m.descent - m.ascent)) / 2 - m.ascent, text);

        String[] b = buttons();
        for (int i = 0; i < b.length; i++) {
            RectF r = box(i);
            boolean lit = b[i].equals(held);
            int base = b[i].equals("end") ? red : accent;
            paint.setColor(b[i].equals("send") ? ink("accent_ground", lit ? 0.85f : 1) : (base & 0xffffff) | ((int) ((lit ? 0.2f : 0.1f) * 255) << 24));
            c.drawRoundRect(r, 7 * pt, 7 * pt, paint);
            if (b[i].equals("send")) { glyph(c, d.optString("return"), r, ink("accent_ink", 1)); continue; }
            if (b[i].equals("end")) glyph(c, d.optString("close", "\ue0b7"), r, red);
            else if (b[i].equals("shot")) glyph(c, d.optString("camera"), r, accent);
            else if (b[i].equals("up")) {
                // (four corners: full screen)
                paint.setStyle(Paint.Style.STROKE);
                paint.setStrokeWidth(2 * pt);
                paint.setStrokeCap(Paint.Cap.ROUND);
                paint.setStrokeJoin(Paint.Join.ROUND);
                paint.setColor(accent);
                android.graphics.Path p = new android.graphics.Path();
                for (int k = 0; k < 4; k++) {
                    float sx = k % 2 == 1 ? 1 : -1, sy = k / 2 == 1 ? 1 : -1, cx = r.centerX() + sx * 6 * pt, cy = r.centerY() + sy * 6 * pt;
                    p.moveTo(cx - sx * 4 * pt, cy); p.lineTo(cx, cy); p.lineTo(cx, cy - sy * 4 * pt);
                }
                c.drawPath(p, paint);
                paint.setStyle(Paint.Style.FILL);
            }
            else if (d.optBoolean("paused")) glyph(c, d.optString("play", "\ue02a"), r, accent);
            else {
                paint.setColor(accent);
                for (int k = 0; k < 2; k++) c.drawRoundRect(new RectF(r.centerX() - 5 * pt + k * 7 * pt, r.centerY() - 6.5f * pt, r.centerX() - 2 * pt + k * 7 * pt, r.centerY() + 6.5f * pt), pt, pt, paint);
            }
        }
        StaticLayout told = status(w - PAD * pt * 2);
        if (told != null) {
            c.save();
            c.translate(PAD * pt, PAD * pt + Math.max(FACE * pt, line() + 4 * pt + BUTTON * pt) + 7 * pt);
            told.draw(c);
            c.restore();
        }

        StaticLayout said = caption(w - PAD * pt * 2);
        if (said != null) {
            // (the last of it: what was said first goes out over the top)
            float most = Math.min(said.getHeight(), line() * 2);
            c.save();
            c.clipRect(PAD * pt, h - PAD * pt - most, w - PAD * pt, h - PAD * pt);
            c.translate(PAD * pt, h - PAD * pt - said.getHeight());
            said.draw(c);
            c.restore();
        }
    }

    // ---- pressed

    @Override public boolean onTouchEvent(MotionEvent e) {
        switch (e.getActionMasked()) {
            case MotionEvent.ACTION_DOWN: held = at(e.getX(), e.getY()); downX = e.getRawX(); downY = e.getRawY(); dragging = false; invalidate(); return true;
            case MotionEvent.ACTION_MOVE: {
                if (dragged == null) return true;
                float dx = e.getRawX() - downX, dy = e.getRawY() - downY;
                if (!dragging && Math.hypot(dx, dy) < android.view.ViewConfiguration.get(getContext()).getScaledTouchSlop()) return true;
                if (!dragging) { dragging = true; held = null; invalidate(); }
                dragged.dragged(dx, dy, false);
                return true;
            }
            case MotionEvent.ACTION_UP:
                if (dragging) { dragging = false; dragged.dragged(e.getRawX() - downX, e.getRawY() - downY, true); return true; }
                String on = held;
                held = null;
                invalidate();
                if (on != null && on.equals(at(e.getX(), e.getY()))) pressed.pressed(on);
                return true;
            case MotionEvent.ACTION_CANCEL: if (dragging) { dragging = false; dragged.dragged(e.getRawX() - downX, e.getRawY() - downY, true); } held = null; invalidate(); return true;
            default: return true;
        }
    }
}
