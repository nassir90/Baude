package dev.baude.android

import android.content.Context
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.SpeechRecognizer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** A listener belongs to one editor and one stretch of recording. Late callbacks
 * cannot amend the next draft, even after a pause or a change of pane. */
internal class Dictation(val target: VoiceInput) : RecognitionListener {
    private var recognizer: SpeechRecognizer? = null
    private var closed = false
    private var base = target.text()
    private var partial: String? = null
    private var after: (() -> Unit)? = null
    private var wait = 0
    var auto by mutableStateOf(false)
        private set
    var paused by mutableStateOf(false)
        private set

    fun toggleAuto() {
        wait++
        auto = !auto
    }

    fun start(mode: Dictating.Mode = Dictating.Mode()) {
        if (Voice.call != null) return toast("End the call before starting dictation.")
        Dictating.cancel()
        Dictating.now = this
        auto = mode.auto
        paused = mode.paused
        val ctx = target.context
        VoiceService.dictate(ctx, target, paused)
        if (paused) return
        try {
            val offline = Voice.prefs(ctx, target.settings).getBoolean("offline", onDevice(ctx))
            recognizer = speechInput(ctx, offline, this)
            listen()
        } catch (e: Exception) {
            cancel()
            toast(e.message ?: "Android speech recognition failed")
        }
    }

    fun togglePause() {
        if (!closed && after == null) Dictation(target).start(Dictating.Mode(auto, !paused))
    }

    fun cancel() {
        if (closed) return
        closed = true
        wait++
        after = null
        recognizer?.destroy()
        recognizer = null
        if (Dictating.now === this) {
            Dictating.now = null
            VoiceService.drop(target.context)
        }
    }

    fun submit(now: Boolean = false) = finish { target.send(now) }

    /** Flush the last phrase once, including on recognizers that never reply. */
    fun finish(then: () -> Unit) {
        if (closed || after != null) return
        after = then
        wait++
        val input = recognizer ?: return done()
        try { input.stopListening() } catch (_: Exception) { return done() }
        Mesh.later(1000) { done() }
    }

    private fun done() {
        val then = after ?: return
        cancel()
        then()
    }

    private fun put(words: String) {
        if (closed || words.isBlank()) return
        val now = target.text()
        val previous = partial
        val suffix = if (previous != null && now.startsWith(previous)) now.removePrefix(previous)
            else { base = now; "" }
        val updated = if (base.isBlank()) words else base.trimEnd() + " " + words
        partial = updated
        target.write(updated + suffix)
    }

    private fun listen() {
        if (closed || after != null) return
        base = target.text()
        partial = null
        try { recognizer?.startListening(speechIntent()) } catch (e: Exception) {
            cancel()
            toast(e.message ?: "Android speech recognition failed")
        }
    }

    private fun hold(phrase: String) {
        val box = target.text().trim()
        if (!auto || phrase.isBlank() || box.isEmpty() || box.startsWith("/")) return
        val mine = ++wait
        Mesh.later((sendAfter(phrase) * 1000).toLong()) {
            if (mine == wait && !closed && auto && target.text().trim() == box)
                finish { if (auto && target.text().trim() == box) target.send(false) }
        }
    }

    private fun words(data: Bundle?) = data?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()
    override fun onPartialResults(results: Bundle?) {
        val w = words(results)
        if (w.isNotBlank()) wait++
        put(w)
    }
    override fun onResults(results: Bundle?) {
        if (closed) return
        val w = words(results)
        put(w)
        if (after != null) return done()
        hold(w)
        listen()
    }
    override fun onError(error: Int) {
        if (closed) return
        if (after != null) return done()
        when (error) {
            SpeechRecognizer.ERROR_SPEECH_TIMEOUT, SpeechRecognizer.ERROR_NO_MATCH -> Mesh.later(200) { listen() }
            else -> {
                cancel()
                toast(if (error == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS) Wording.Voice.microphoneDenied
                    else "Android speech recognition failed ($error)")
            }
        }
    }
    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onBeginningOfSpeech() { wait++ }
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
