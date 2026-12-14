package dev.baude.android

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.compose.foundation.background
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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.util.Locale

/** How long ↵ was held, as GPUI's held Space is read (voice/src/dictation.rs: DICTATE, CALL, CONFIGURE): let go before
 * 190 ms it sends; after, the hold's chip says what letting go does, growing out of the button. */
internal enum class Hold(val label: String) {
    Tap(""), Dictate("Dictate"), Call("Call"), Configure("Configure");

    companion object {
        const val DICTATE = 190L
        const val CALL = 850L
        const val CONFIGURE = 1650L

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
    stopDictating: () -> Unit,
    preview: Long? = null, // (scenes: a hold this long, drawn still)
) {
    val c = LocalBaude.current
    var held by remember { mutableLongStateOf(preview ?: -1L) }
    val scope = rememberCoroutineScope()
    val tier = if (held >= 0) Hold.of(held) else Hold.Tap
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
        .pointerInput(enabled, dictating) {
            awaitEachGesture {
                awaitFirstDown()
                if (dictating) {
                    waitForUpOrCancellation()?.let { stopDictating() }
                    return@awaitEachGesture
                }
                val from = System.currentTimeMillis()
                held = 0
                val ticker = scope.launch { while (isActive) { held = System.currentTimeMillis() - from; delay(16) } }
                val up = waitForUpOrCancellation()
                ticker.cancel()
                val was = Hold.of(System.currentTimeMillis() - from)
                held = -1
                if (up == null) return@awaitEachGesture
                if (was == Hold.Tap) { if (enabled) send() } else released(was)
            }
        }, contentAlignment = Alignment.Center) {
        if (open == 0f) Icon(Adwaita.Return, Wording.Common.send, tint = tint, modifier = Modifier.size(18.dp.icon))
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

/** Your words, heard by the phone's own recognizer (on-device where it has one), written into the box as they come:
 * after what was there (base), the partial words replaced by the final ones. One utterance; stop() keeps what's heard. */
internal class Dictation(
    private val context: Context,
    private val base: String,
    private val write: (String) -> Unit,
    private val ended: (String?) -> Unit, // (null: ended well; else why not)
) : RecognitionListener {
    private var recognizer: SpeechRecognizer? = null
    private var closed = false

    fun start() {
        val local = onDevice(context)
        if (!local && !SpeechRecognizer.isRecognitionAvailable(context)) return end("No Android speech recognizer installed")
        recognizer = (if (local && Build.VERSION.SDK_INT >= 31) SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
            else SpeechRecognizer.createSpeechRecognizer(context)).also {
            it.setRecognitionListener(this)
            it.startListening(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true))
        }
    }

    fun stop() {
        recognizer?.stopListening()
        end(null)
    }

    private fun end(why: String?) {
        if (closed) return
        closed = true
        recognizer?.destroy()
        ended(why)
    }

    private fun put(words: String) {
        if (closed || words.isBlank()) return
        write(if (base.isBlank()) words else base.trimEnd() + " " + words)
    }

    private fun words(data: Bundle?) = data?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()
    override fun onPartialResults(results: Bundle?) = put(words(results))
    override fun onResults(results: Bundle?) { put(words(results)); end(null) }
    override fun onError(error: Int) = end(when (error) {
        SpeechRecognizer.ERROR_SPEECH_TIMEOUT, SpeechRecognizer.ERROR_NO_MATCH -> null
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> Wording.Voice.microphoneDenied
        else -> "Android speech recognition failed ($error)"
    })
    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onBeginningOfSpeech() {}
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}
}

/** The box's dictation, if one's running: one at a time, closed with the screen that started it. */
internal object Dictating {
    val now = mutableStateOf<Dictation?>(null)
}

@Composable
internal fun CloseDictationWith(key: Any) {
    DisposableEffect(key) { onDispose { Dictating.now.value?.stop() } }
}
