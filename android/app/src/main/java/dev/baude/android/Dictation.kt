package dev.baude.android

import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.SpeechRecognizer
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** A listener belongs to one editor and one stretch of recording. Late callbacks
 * cannot amend the next draft, even after a pause or a change of pane. */
internal class Dictation(
    val target: VoiceInput,
    val mode: Dictating.Mode = Dictating.Mode.Recording,
) : RecognitionListener {
    val paused get() = mode == Dictating.Mode.Paused
    private var recognizer: SpeechRecognizer? = null
    private var closed = false
    private var base = ""
    private var partial: String? = null
    private var kept: String? = null // (the box as a stop left it)
    private var after by mutableStateOf<(() -> Unit)?>(null)
    /** The microphone is open: once the recogniser first says so, and from one phrase to the next. */
    var receiving by mutableStateOf(false)
        private set
    /** Its box is the user's again as soon as it's stopped or sent, while its last words come (the desktop's Dictation::listening). */
    val listening get() = after == null
    /** Sent, its last words still to come. */
    val sending get() = after != null && after !== stopped

    fun start() {
        if (Voice.call != null) return toast("End the call before starting dictation.")
        Dictating.cancel()
        Dictating.now = this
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
        if (closed || after != null) return
        val next = if (paused) Dictating.Mode.Recording else Dictating.Mode.Paused
        Dictation(target, next).start()
    }

    fun cancel() {
        if (closed) return
        closed = true
        after = null
        recognizer?.destroy()
        recognizer = null
        if (Dictating.now === this) {
            Dictating.now = null
            Dictating.over()
            VoiceService.drop(target.context)
        }
    }

    fun submit(now: Boolean = false) = finish { target.send(now) }

    /** The microphone off, the draft and its last words kept. */
    fun stop() {
        kept = target.text()
        finish(stopped)
    }

    /** What a stop or a Send waits for, done now with the words there are. */
    fun flush() = done()

    /** Flush the last phrase once, including on recognizers that never reply. A stop still waiting can be sent. */
    fun finish(then: () -> Unit) {
        if (closed || sending) return
        val waiting = after != null
        after = then
        if (waiting) return
        receiving = false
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
        // (stopped, and the box changed since: it's the user's, its last words let go)
        if (after === stopped && now != kept) return
        val previous = partial
        val suffix = if (previous != null && now.startsWith(previous)) now.removePrefix(previous)
            else { base = now; "" }
        val updated = if (base.isBlank()) words else base.trimEnd() + " " + words
        partial = updated
        target.write(updated + suffix)
        if (after === stopped) kept = target.text()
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

    private fun words(data: Bundle?) = data?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()
    override fun onPartialResults(results: Bundle?) = put(words(results))
    override fun onResults(results: Bundle?) {
        if (closed) return
        put(words(results))
        // Only an explicit Send or Save finishes a draft. Silence starts another phrase.
        if (after != null) done() else listen()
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
    override fun onReadyForSpeech(params: Bundle?) { if (!closed && after == null) receiving = true }
    override fun onBeginningOfSpeech() {}
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}

    private companion object {
        val stopped: () -> Unit = {}
    }
}
