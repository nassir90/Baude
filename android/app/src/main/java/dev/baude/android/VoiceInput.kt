package dev.baude.android

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat

/** A mounted composer. Only ordinary writable chats participate in handoff.
 * Replies, edits, feedback and both Meta editors have independent lifetimes. */
internal class VoiceInput(
    val context: Context,
    val settings: Chat?,
    val title: String,
    val follows: Boolean,
    val text: () -> String,
    val write: (String) -> Unit,
    val send: (Boolean) -> Unit,
) {
    val active get() = Dictating.now?.takeIf { it.target === this }
    var options by mutableStateOf(false)
    var request: (Hold) -> Unit = {}
    private var held: Dictation? = null
    fun sendShortcut(event: android.view.KeyEvent): Boolean {
        if (event.keyCode != android.view.KeyEvent.KEYCODE_SPACE) return false
        if (event.action == android.view.KeyEvent.ACTION_DOWN && event.repeatCount == 0)
            held = active?.takeIf { event.isShiftPressed && it.listening }
        val listener = held ?: return false
        if (event.action == android.view.KeyEvent.ACTION_UP) {
            held = null
            if (listener === active && !event.isCanceled && event.eventTime - event.downTime >= Tokens.Dictation.Hold.sendMs)
                listener.submit(true)
        }
        return true
    }

    fun submit(now: Boolean = false) {
        val d = active
        if (d == null) send(now) else d.submit(now)
    }
}

internal object Dictating {
    enum class Mode { Recording, Paused }
    var now by mutableStateOf<Dictation?>(null)
    // The session list can be open between two chats. Keep no chat, Activity,
    // microphone or scheduled send alive while there is no destination.
    var pending by mutableStateOf<Mode?>(null)
        private set

    private var ended = 0L

    /** A dictation or a call has just ended. */
    fun over() { ended = android.os.SystemClock.uptimeMillis() }

    /** It ended this moment: a tap where its microphone was is the end of a double tap, not a call asked for. */
    fun justOver() = ended > 0 && android.os.SystemClock.uptimeMillis() - ended < 500

    fun cancel() {
        pending = null
        now?.cancel()
    }

    fun leave(input: VoiceInput) {
        val d = input.active ?: return
        // (stopped, or sent: over here, never on again in the next chat; a chat's message sent goes with the words there are)
        if (!d.listening) return if (input.follows) d.flush() else d.cancel()
        if (input.follows) pending = d.mode
        d.cancel()
    }

    fun enter(input: VoiceInput) {
        val old = now
        if (old?.target === input) return
        if (!input.follows) {
            cancel()
            return
        }
        if (old != null) leave(old.target)
        val mode = pending ?: return
        pending = null
        if (input.permitted()) Dictation(input, mode).start()
    }
}

private fun VoiceInput.permitted() =
    ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

/** One permission prompt, option picker and recognition lifecycle for every editor. */
@Composable
internal fun rememberVoiceInput(
    key: Any,
    settings: Chat?,
    title: String,
    follows: Boolean = false,
    text: () -> String,
    write: (String) -> Unit,
    restoreFocus: () -> Unit = {},
    send: (Boolean) -> Unit,
): VoiceInput {
    val ctx = LocalContext.current.applicationContext
    val currentText by rememberUpdatedState(text)
    val put by rememberUpdatedState(write)
    val submit by rememberUpdatedState(send)
    val input = remember(key, settings, follows) {
        VoiceInput(ctx, settings, title, follows, { currentText() }, { put(it) }, { submit(it) })
    }
    val focused = LocalPaneFoot.current?.active ?: true
    DisposableEffect(input, focused) {
        if (focused) Dictating.enter(input)
        onDispose { Dictating.leave(input) }
    }
    val through = Voice.host(ctx)?.takeIf { Mesh.conn(it) != null } ?: settings?.hostId.orEmpty()
    fun start(action: Hold) {
        input.active?.let {
            if (it.sending && !follows) return // (Feedback being saved: its page is going)
            it.flush()
        }
        if (action == Hold.Dictate) Dictation(input).start()
        else if (action == Hold.Call && settings != null && follows) Voice.start(ctx, settings, through)
        restoreFocus()
    }
    var waiting by remember(input) { mutableStateOf<Hold?>(null) }
    val mic = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val action = waiting
        waiting = null
        if (!granted) toast(Wording.Voice.microphoneDenied)
        else if (action != null && focused) start(action)
    }
    input.request = { action ->
        when {
            action == Hold.Configure -> input.options = true
            input.permitted() -> start(action)
            else -> {
                waiting = action
                mic.launch(Manifest.permission.RECORD_AUDIO)
            }
        }
    }
    Popover(input.options, { input.options = false }) {
        SpeechOptions(settings, through, calls = follows) { input.options = false }
    }
    return input
}
