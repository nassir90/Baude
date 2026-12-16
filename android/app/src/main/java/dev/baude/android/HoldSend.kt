package dev.baude.android

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.util.Locale

/** How long ↵ was held, as the desktop's held Space is read (schema/tokens dictation.hold, shared with
 * voice/src/dictation.rs), each time dictation.hold.touch-scale times the keyboard's: let go before Dictate's it
 * sends; after, the hold's chip says what letting go does, growing out of the button. */
internal enum class Hold(val label: String) {
    Tap(""), Dictate("Dictate"), Call("Call"), Configure("Configure");

    companion object {
        // (the desktop's times, the keyboard's, scaled for a finger: dictation.hold.touch-scale)
        private const val SCALE = Tokens.Dictation.Hold.touchScale.toLong()
        const val DICTATE = Tokens.Dictation.Hold.dictateMs * SCALE
        const val CALL = Tokens.Dictation.Hold.callMs * SCALE
        const val CONFIGURE = Tokens.Dictation.Hold.configureMs * SCALE

        fun of(ms: Long) = when {
            ms >= CONFIGURE -> Configure
            ms >= CALL -> Call
            ms >= DICTATE -> Dictate
            else -> Tap
        }

        /** The chip's fill across the tier held: how near letting go is to the next. */
        fun fill(ms: Long) = when (of(ms)) {
            Dictate -> (ms - DICTATE).toFloat() / (CALL - DICTATE)
            Call -> (ms - CALL).toFloat() / (CONFIGURE - CALL)
            else -> 0f
        }

        /** The chip's opening, eased over its first 170 ms (smoothstep, as GPUI's). */
        fun expansion(ms: Long): Float {
            val t = ((ms - DICTATE).coerceAtLeast(0).toFloat() / 170f).coerceAtMost(1f)
            return t * t * (3 - 2 * t)
        }
    }
}

/** The box's send button with GPUI's held-Space cycle on it, as a phone's keyboard gives an app no held space: a tap
 * sends; held, Dictate (your words written into the box), Call (voice on this chat), Configure (the voice options).
 * While dictating it's the Dictating chip: a tap stops, keeping the words. */
@Composable
internal fun HoldSend(
    enabled: Boolean,
    tint: Color,
    fill: Color,
    dictating: Boolean,
    send: () -> Unit,
    released: (Hold) -> Unit,
    pressed: () -> Unit = {}, // (a hold begun: the box's state then noted, the keyboard's)
    stopDictating: () -> Unit,
    canCall: Boolean = true, // (none where no call can be had, Meta's box: Call's time is Configure's, as GPUI's input_only)
    sendDictated: (now: Boolean) -> Unit = { stopDictating() }, // (the Dictating chip tapped: the box sent; held: at once)
    preview: Long? = null, // (scenes: a hold this long, drawn still)
) {
    if (dictating) return DictatingChip(sendDictated, stopDictating)
    fun tierOf(ms: Long) = Hold.of(ms).let { if (it == Hold.Call && !canCall) Hold.Configure else it }
    val c = LocalBaude.current
    var held by remember { mutableLongStateOf(preview ?: -1L) }
    val scope = rememberCoroutineScope()
    val tier = if (held >= 0) tierOf(held) else Hold.Tap
    val open = if (dictating) 1f else if (held >= 0) Hold.expansion(held) else 0f
    val ink = if (dictating) c.accentBg else c.dim
    val ground = when {
        dictating -> c.accentBg.copy(alpha = 0.14f)
        open > 0f -> c.dim.copy(alpha = 0.14f)
        else -> fill
    }
    Box(Modifier.height(Gap.composerButton).width(Gap.composerButton + 80.dp * open)
        .clip(RoundedCornerShape(8.dp)).background(ground)
        .alpha(if (enabled || dictating) 1f else 0.4f)
        // (a screen reader's, and the tests': a click sends (or stops dictating), a long click opens the options)
        .semantics {
            contentDescription = if (dictating) "Stop dictating" else Wording.Common.send
            onClick(if (dictating) "Stop dictating" else Wording.Common.send) {
                if (dictating) stopDictating() else if (enabled) send(); true
            }
            if (!dictating) onLongClick("Voice options") { released(Hold.Configure); true }
        }
        .pointerInput(enabled, dictating, canCall) {
            awaitEachGesture {
                val down = awaitFirstDown()
                if (dictating) {
                    waitForUpOrCancellation()?.let { stopDictating() }
                    return@awaitEachGesture
                }
                val from = System.currentTimeMillis()
                pressed()
                held = 0
                val ticker = scope.launch { while (isActive) { held = System.currentTimeMillis() - from; delay(16) } }
                val up = try {
                    // (the finger followed wherever it goes: the keyboard closing or opening mid-hold moves the box
                    // out from under it, and letting go still does what the chip said, never nothing or what's
                    // slid there instead)
                    var last: androidx.compose.ui.input.pointer.PointerInputChange? = null
                    while (true) {
                        val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) { last = change; break }
                    }
                    last
                } finally { // (the gesture cancelled too, its keys changed mid-hold: the chip shut)
                    ticker.cancel()
                    held = -1
                }
                val was = tierOf(System.currentTimeMillis() - from)
                if (up == null) return@awaitEachGesture
                if (was == Hold.Tap) { if (enabled) send() } else released(was)
            }
        }, contentAlignment = Alignment.Center) {
        if (open == 0f) Icon(Adwaita.Return, null, tint = tint, modifier = Modifier.size(18.dp.icon))
        else {
            Box(Modifier.fillMaxHeight().fillMaxWidth(if (dictating) 0f else Hold.fill(held.coerceAtLeast(0)))
                .align(Alignment.CenterStart).background(Color.White.copy(alpha = 0.32f)))
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp * open)) {
                Icon(Adwaita.AudioInputMicrophone, null, tint = ink, modifier = Modifier.size(18.dp.icon))
                Text(if (dictating) "Dictating" else tier.label, style = Type.caption, color = ink, maxLines = 1,
                    modifier = Modifier.alpha(open))
            }
        }
    }
}

/** Your words, heard by the phone's own recognizer (on-device where it has one), written into the box as they come
 * (the desktop's dictation, #1522, schema/tokens dictation.*): it goes on listening across pauses, each phrase written
 * after what's there (and after what's typed meanwhile), and never sends by itself. finish() takes its last words in
 * and then sends (the Dictating chip tapped); stop() keeps them. Hands-free (auto), it sends after a pause whose length
 * is by how the words end (a full stop, none, mid-sentence: dictation.send.*); speaking again starts the wait over; a
 * slash command's never sent by itself. */
internal class Dictation(
    private val context: Context,
    private val owner: Any, // (the chat whose box it writes: CloseDictationWith's)
    private val text: () -> String,
    private val write: (String) -> Unit,
    private val send: () -> Unit = {}, // (the box sent: finish's, and hands-free's)
    private val ended: (String?) -> Unit, // (null: ended well; else why not)
) : RecognitionListener {
    private var recognizer: SpeechRecognizer? = null
    private var closed = false
    private var base = ""
    private var wrote: String? = null
    private var after: (() -> Unit)? = null // (finishing: what's done once its last words are in)
    private var wait = 0 // (hands-free's wait numbered: speaking again, or another phrase, makes an older one void)
    /** Hands-free: sends after a pause by how the words end (the desktop's Shift+Space, the phone's Auto). */
    val auto = mutableStateOf(false)

    private fun intent() = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
        .putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
        .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)

    /** Started, as the box's dictation: Dictating.now set first, so one that ends at once (no recognizer) clears it. */
    fun start() {
        Dictating.now.value?.stop()
        Dictating.now.value = this
        base = text()
        val local = onDevice(context)
        if (!local && !SpeechRecognizer.isRecognitionAvailable(context)) return end("No Android speech recognizer installed")
        try {
            recognizer = (if (local && Build.VERSION.SDK_INT >= 31) SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
                else SpeechRecognizer.createSpeechRecognizer(context)).also {
                it.setRecognitionListener(this)
                it.startListening(intent())
            }
        } catch (e: Exception) {
            end("Android speech recognition failed: ${e.message}")
        }
    }

    fun owns(key: Any) = owner == key

    /** Stopped: its last words kept (the recognizer's result for what's being said), nothing sent. */
    fun stop() = finish {}

    /** Its last words taken in (the recognizer's result for what's being said), then then(): sending, or nothing; a
     * recognizer that never answers, a second later regardless. */
    fun finish(then: () -> Unit) {
        if (closed || after != null) return // (already finishing, or done: never a second send)
        after = then
        wait++
        recognizer?.stopListening() ?: return done()
        Mesh.later(1000) { done() }
    }

    private fun done() {
        val then = after ?: return
        after = null // (once: the recognizer's answer or the second's wait, whichever's first, never both)
        if (closed) return
        end(null)
        then()
    }

    private fun end(why: String?) {
        if (closed) return
        closed = true
        wait++
        recognizer?.destroy()
        if (Dictating.now.value === this) Dictating.now.value = null
        ended(why)
    }

    private fun put(words: String) {
        if (closed || words.isBlank()) return
        val now = text()
        if (wrote != null && now != wrote) base = now // (written in the box meanwhile: kept, the words after it)
        val all = if (base.isBlank()) words else base.trimEnd() + " " + words
        wrote = all
        write(all)
    }

    /** Listening again for the next phrase (the recognizer hears one at a time): what's written so far kept as base. */
    private fun next() {
        if (closed || after != null) return
        base = wrote ?: text()
        wrote = null
        try { recognizer?.startListening(intent()) } catch (_: Exception) { end(null) }
    }

    /** Hands-free: the box sent once the phrase that ended it is followed by silence as long as its ending asks. */
    private fun hold(phrase: String) {
        if (!auto.value) return
        val box = text().trim()
        if (box.isEmpty() || box.startsWith("/")) return // (a slash command's never sent by itself)
        val mine = ++wait
        val ms = (sendAfter(phrase) * 1000).toLong()
        Mesh.later(ms) { if (mine == wait && !closed) finish(send) }
    }

    private fun words(data: Bundle?) = data?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()
    override fun onPartialResults(results: Bundle?) {
        val w = words(results)
        if (w.isNotBlank()) wait++ // (speaking again: the wait starts over)
        put(w)
    }
    override fun onResults(results: Bundle?) {
        val w = words(results)
        put(w)
        if (after != null) return done()
        hold(w)
        next()
    }
    override fun onError(error: Int) {
        if (after != null) return done()
        when (error) { // (silence, nothing heard: listened for again, as the desktop's goes on through pauses)
            SpeechRecognizer.ERROR_SPEECH_TIMEOUT, SpeechRecognizer.ERROR_NO_MATCH -> next()
            SpeechRecognizer.ERROR_CLIENT -> end(null)
            SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> end(Wording.Voice.microphoneDenied)
            else -> end("Android speech recognition failed ($error)")
        }
    }
    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onBeginningOfSpeech() { wait++ } // (speaking again: hands-free's wait starts over)
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}

    companion object {
        /** Words a spoken sentence almost never ends on (voice/src/dictation.rs's DANGLING). */
        private val DANGLING = setOf("a", "an", "the", "and", "or", "but", "nor", "so", "because", "cause", "since",
            "than", "if", "when", "while", "whereas", "although", "though", "unless", "until", "whether", "to", "of",
            "in", "into", "onto", "on", "at", "for", "with", "without", "from", "by", "about", "like", "as", "via",
            "which", "who", "whose", "where", "is", "are", "was", "were", "be", "been", "being", "am", "i", "i'm",
            "my", "your", "our", "their", "its", "we", "they", "you", "he", "she", "can", "could", "would", "should",
            "will", "shall", "might", "must", "do", "does", "did", "don't", "not", "very", "just", "also", "really",
            "um", "uh", "er", "erm", "hmm", "maybe", "let's", "there's", "it's", "what's", "that's")

        /** Hands-free's silence after a phrase before sending (s), by how it ends (dictation.rs's send_after: the
         * recognizer's own pause already waited out). */
        fun sendAfter(phrase: String): Double {
            val t = phrase.trimEnd().replace('’', '\'')
            val last = t.split(Regex("\\s+")).lastOrNull().orEmpty().trim { !it.isLetterOrDigit() && it != '\'' }.lowercase()
            val wait = when {
                t.endsWith("...") || t.lastOrNull() in setOf('…', ',', ';', ':', '-', '–', '—') -> Tokens.Dictation.Send.unfinishedS
                t.lastOrNull() in setOf('.', '?', '!') -> Tokens.Dictation.Send.finishedS
                last in DANGLING -> Tokens.Dictation.Send.unfinishedS
                else -> Tokens.Dictation.Send.unsureS
            }
            return (wait - Tokens.Dictation.pauseS).coerceAtLeast(0.0)
        }
    }
}

internal object Dictating {
    val now = mutableStateOf<Dictation?>(null)
}

@Composable
internal fun CloseDictationWith(key: Any) {
    DisposableEffect(key) { onDispose { Dictating.now.value?.takeIf { it.owns(key) }?.stop() } }
}

/** While dictating, the box's button (the desktop's #1522 on a phone): Dictating, tapped, takes the last words in and
 * sends the box (queued if the chat's at work), held (dictation.hold.send-now) sends at once; Auto lit, it's hands-free
 * (sent after a pause by how the words end: the desktop's Shift+Space); ✕ stops, keeping the words. */
@Composable
private fun DictatingChip(send: (now: Boolean) -> Unit, stop: () -> Unit) {
    val c = LocalBaude.current
    val d = Dictating.now.value
    val auto = d?.auto?.value == true
    Row(Modifier.height(Gap.composerButton).clip(RoundedCornerShape(8.dp)).background(c.accentBg.copy(alpha = 0.14f)),
        verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.fillMaxHeight()
            .semantics { contentDescription = Wording.Common.send; onClick(Wording.Common.send) { send(false); true } }
            .pointerInput(Unit) {
                detectTapGestures(onTap = { send(false) }, onLongPress = { send(true) })
            }.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            Icon(Adwaita.AudioInputMicrophone, null, tint = c.accentBg, modifier = Modifier.size(18.dp.icon))
            Text("Dictating", style = Type.caption, color = c.accentBg, maxLines = 1)
        }
        // (hands-free: lit while it sends by itself after a pause)
        Text("Auto", style = Type.caption, color = if (auto) c.accentFg else c.accentBg, maxLines = 1,
            modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(if (auto) c.accentBg else c.accentBg.copy(alpha = 0.14f))
                .clickable { d?.auto?.value = !auto }.padding(horizontal = 6.dp, vertical = 3.dp))
        Box(Modifier.size(Gap.composerButton).clickable(onClick = stop), contentAlignment = Alignment.Center) {
            Icon(Adwaita.WindowClose, "Stop dictating", tint = c.accentBg, modifier = Modifier.size(14.dp.icon))
        }
    }
}
