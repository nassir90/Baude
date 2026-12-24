package dev.baude.android

import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.SpeechRecognizer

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
    private var after: (() -> Unit)? = null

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
            VoiceService.drop(target.context)
        }
    }

    fun submit(now: Boolean = false) = finish { target.send(now) }

    /** Flush the last phrase once, including on recognizers that never reply. */
    fun finish(then: () -> Unit) {
        if (closed || after != null) return
        after = then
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
    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onBeginningOfSpeech() {}
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}
}
