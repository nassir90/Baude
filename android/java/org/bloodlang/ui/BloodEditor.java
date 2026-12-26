package org.bloodlang.ui;

import android.graphics.Rect;
import android.graphics.Typeface;
import android.text.InputType;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.ViewConfiguration;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputConnectionWrapper;
import android.widget.EditText;
import android.widget.FrameLayout;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;

/** Android owns the live Editable, including its composing spans and undo history. */
final class BloodEditor extends EditText {
    private final BloodView owner;
    private final InputMethodManager ime;
    private long field, revision;
    private int kind, action;
    private boolean updating;
    private float density;
    private int lastHeight;
    private int lastFace;
    private float lastSize, lastLine;

    /** Baude: one of its own drawn boxes has the keys (kit/edit), and this is unseen: it's there for the keyboard, with the text round the caret. */
    private boolean unseen;
    /** The box, the caret and the selection's other end, in pixels; the height is both ends'. */
    final Rect box = new Rect();
    float caretX, caretY, otherX, otherY, tall;

    boolean unseen() { return field != 0 && unseen; }
    boolean picks() { return unseen() && getSelectionStart() != getSelectionEnd(); }

    @Override public boolean dispatchTouchEvent(android.view.MotionEvent e) { return !unseen && super.dispatchTouchEvent(e); }

    BloodEditor(BloodView owner) {
        super(owner.getContext());
        this.owner = owner;
        ime = getContext().getSystemService(InputMethodManager.class);
        setBackground(null);
        setPadding(0, 0, 0, 0);
        setMinWidth(0);
        setMinHeight(0);
        setIncludeFontPadding(false);
        setSaveEnabled(false);
        setVisibility(GONE);
        setOnEditorActionListener((v, code, event) -> {
            if (action == 3 && (event == null || !event.isCtrlPressed())) return false;
            if (event == null || event.getAction() == KeyEvent.ACTION_DOWN) submit();
            return true;
        });
    }

    @Override public InputConnection onCreateInputConnection(EditorInfo info) {
        InputConnection plain = super.onCreateInputConnection(info);
        if (plain == null) return null;
        // (a word left as it is, or taken up again, changes no text)
        InputConnection connection = new InputConnectionWrapper(plain, false) {
            @Override public boolean finishComposingText() { boolean done = super.finishComposingText(); composes(); return done; }
            @Override public boolean setComposingRegion(int start, int end) { boolean done = super.setComposingRegion(start, end); composes(); return done; }
        };
        // TextView adds NO_ENTER_ACTION for every multiline input.
        if (action != 3) info.imeOptions &= ~EditorInfo.IME_FLAG_NO_ENTER_ACTION;
        return connection;
    }

    // Gboard may still have edits in transit when Android delivers a tap
    // or Ctrl+Enter. Keep the action behind a short burst of edits.
    private long lastEdit;
    private final ArrayDeque<Runnable> pending = new ArrayDeque<>();

    void afterTyping(Runnable action) {
        if (pending.isEmpty()) {
            long elapsed = android.os.SystemClock.uptimeMillis() - lastEdit;
            long delay = ViewConfiguration.getTapTimeout() - elapsed;
            if (field == 0 || delay <= 0) {
                action.run();
                return;
            }
            postDelayed(() -> {
                while (!pending.isEmpty()) pending.removeFirst().run();
            }, delay);
        }
        pending.addLast(action);
    }

    private void submit() {
        long id = field, version = revision;
        afterTyping(() -> {
            if (isAttachedToWindow() && field == id && revision == version) submitCurrent();
        });
    }

    private void submitCurrent() {
        publish();
        owner.editorEvent(261, action, 0, header(0).array());
        if (action == 1) owner.tab(false);
        if (action == 0) ime.hideSoftInputFromWindow(getWindowToken(), 0);
    }

    @Override public boolean onKeyDown(int code, KeyEvent event) {
        if ((code == KeyEvent.KEYCODE_ENTER || code == KeyEvent.KEYCODE_NUMPAD_ENTER) && (action != 3 || event.isCtrlPressed())) {
            if (event.getRepeatCount() == 0) submit();
            return true;
        }
        return super.onKeyDown(code, event);
    }

    private ByteBuffer header(int extra) {
        return ByteBuffer.allocate(16 + extra).order(ByteOrder.LITTLE_ENDIAN).putLong(field).putLong(revision);
    }

    @Override protected void onTextChanged(CharSequence text, int start, int before, int count) {
        super.onTextChanged(text, start, before, count);
        if (field != 0 && !updating) lastEdit = android.os.SystemClock.uptimeMillis();
        if (field != 0 && kind == 1) requestLayout();
        publish();
    }

    @Override protected void onSelectionChanged(int start, int end) {
        super.onSelectionChanged(start, end);
        publish();
    }

    long fieldId() { return field; }
    boolean password() { return kind == 2; }

    private void publish() {
        if (field == 0 || updating || getSelectionStart() < 0 || getSelectionEnd() < 0) return;
        String text = getText().toString();
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        int anchor = text.substring(0, getSelectionStart()).getBytes(StandardCharsets.UTF_8).length;
        int caret = text.substring(0, getSelectionEnd()).getBytes(StandardCharsets.UTF_8).length;
        owner.editorEvent(260, anchor, caret, header(bytes.length).put(bytes).array());
        composes();
    }

    /** Baude: which of the text is being composed, for the box to underline. Told again after each change, as the box forgets it with one. */
    private boolean composed;
    private void composes() {
        if (field == 0 || updating || !unseen) return;
        String text = getText().toString();
        int from = BaseInputConnection.getComposingSpanStart(getText()), to = BaseInputConnection.getComposingSpanEnd(getText());
        boolean any = from >= 0 && to > from && to <= text.length();
        if (!any && !composed) return;
        composed = any;
        ByteBuffer said = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN);
        said.putInt(any ? text.substring(0, from).getBytes(StandardCharsets.UTF_8).length : 0);
        said.putInt(any ? text.substring(0, to).getBytes(StandardCharsets.UTF_8).length : 0);
        owner.editorEvent(265, 102, 0, said.array());
    }

    @Override protected void onLayout(boolean changed, int l, int t, int r, int b) {
        super.onLayout(changed, l, t, r, b);
        if (field == 0 || kind != 1 || getLayout() == null) return;
        int height = Math.round(16 * getLayout().getHeight() / density) + 128;
        if (height == lastHeight) return;
        lastHeight = height;
        owner.editorEvent(262, height, 0, header(0).array());
    }

    private void configure(int face, float size, float line, Typeface font) {
        int type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_AUTO_CORRECT;
        if (kind == 1) type |= InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES;
        if (kind == 2) type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
        if (kind == 3) type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI;
        if (kind == 4) type = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL;
        setSingleLine(kind != 1);
        setInputType(type);
        int[] actions = { EditorInfo.IME_ACTION_DONE, EditorInfo.IME_ACTION_NEXT,
                EditorInfo.IME_ACTION_SEND, EditorInfo.IME_ACTION_NONE };
        setImeOptions(actions[action] | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        setGravity(Gravity.START | (kind == 1 ? Gravity.TOP : Gravity.CENTER_VERTICAL));
        int[] weights = {400, 500, 600, 700, 400, 300, 400};
        Typeface base = face == 4 || face == 6 ? Typeface.MONOSPACE : Typeface.SANS_SERIF;
        setTypeface(font != null ? font : Typeface.create(base, face < weights.length ? weights[face] : 400, false));
        setTextSize(TypedValue.COMPLEX_UNIT_PX, size);
        setLineHeight(Math.round(line));
        lastFace = face;
        lastSize = size;
        lastLine = line;
    }

    void sync(byte[] bytes, float scale, Typeface font) {
        if (bytes == null) {
            if (field == 0) return;
            left();
            field = 0;
            unseen = false;
            ime.hideSoftInputFromWindow(getWindowToken(), 0);
            setVisibility(GONE);
            setText("");
            owner.requestFocus();
            return;
        }
        density = scale;
        ByteBuffer data = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN);
        long id = data.getLong(), version = data.getLong();
        int anchor = data.getInt(), caret = data.getInt();
        unseen = (data.getInt(72) & 16) != 0;
        int x = px(data), y = px(data), w = px(data), h = px(data);
        if (unseen) place(data, x, y, h);
        setAlpha(unseen ? 0 : 1);
        if (unseen) {
            // (wide, so nothing in it wraps: where its own letters are matters to nobody)
            w = owner.getWidth();
            data.position(data.position() + 16);
        } else {
            int left = px(data) - x, top = px(data) - y;
            setClipBounds(new Rect(left, top, left + px(data), top + px(data)));
        }
        FrameLayout.LayoutParams params = (FrameLayout.LayoutParams)getLayoutParams();
        if (params.width != w || params.height != h) {
            params.width = w;
            params.height = h;
            setLayoutParams(params);
        }
        setX(x);
        setY(y);
        float size = data.getFloat() * scale, line = data.getFloat() * scale;
        if (unseen) { size = 16 * scale; line = 20 * scale; }
        int color = data.getInt() | 0xff000000, face = data.getInt();
        int keyboard = data.getInt() & 15, enter = data.getInt();
        if (getCurrentTextColor() != color) setTextColor(color);
        boolean changed = field != id || keyboard != kind || action != enter;
        // An echo, even one several frames old, must never reset the live Editable.
        if (!changed && revision == version) {
            if (face != lastFace || size != lastSize || line != lastLine) {
                configure(face, size, line, font);
            }
            return;
        }
        if (changed) left();
        updating = true;
        field = id;
        revision = version;
        kind = keyboard;
        action = enter;
        BaseInputConnection.removeComposingSpans(getText());
        configure(face, size, line, font);
        setText(new String(bytes, 80, bytes.length - 80, StandardCharsets.UTF_8));
        setSelection(new String(bytes, 80, anchor, StandardCharsets.UTF_8).length(),
                new String(bytes, 80, caret, StandardCharsets.UTF_8).length());
        lastHeight = 0;
        setVisibility(VISIBLE);
        requestFocus();
        updating = false;
        ime.restartInput(this);
        // (given the keys back as a menu closes, it brings no keyboard its person had put away; pressed, it does)
        boolean quiet = id == put && !owner.pressedIn(box);
        if (changed) post(() -> {
            if (!hasFocus()) return;
            if (quiet) ime.hideSoftInputFromWindow(getWindowToken(), 0); else ime.showSoftInput(this, 0);
        });
    }

    /** Its box was pressed. */
    void raise() { if (unseen() && hasFocus()) ime.showSoftInput(this, 0); }

    /** The box last left with the keyboard down. */
    private long put;

    private void left() {
        if (field == 0) return;
        android.view.WindowInsets now = getRootWindowInsets();
        boolean up = now != null && now.getSystemWindowInsetBottom() > now.getStableInsetBottom();
        if (!up) put = field; else if (put == field) put = 0;
    }

    private void place(ByteBuffer data, int x, int y, int h) {
        caretX = x;
        caretY = y;
        tall = h;
        int left = Math.round(data.getFloat(40) * density), top = Math.round(data.getFloat(44) * density);
        box.set(left, top, left + Math.round(data.getFloat(48) * density), top + Math.round(data.getFloat(52) * density));
        otherX = data.getFloat(56) * density;
        otherY = data.getFloat(60) * density;
        setClipBounds(null);
    }

    private int px(ByteBuffer data) { return Math.round(data.getFloat() * density); }
}
