package dev.baude.android

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import java.util.Locale

internal fun onDevice(ctx: Context) = Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx)

/** Calls and dictation use the same input selection. An explicit on-device choice
 * must never silently switch to a network recognizer. */
internal fun speechInput(ctx: Context, offline: Boolean, listener: RecognitionListener): SpeechRecognizer {
    val input = if (offline) {
        check(Build.VERSION.SDK_INT >= 31 && onDevice(ctx)) { "On-device speech unavailable" }
        SpeechRecognizer.createOnDeviceSpeechRecognizer(ctx)
    } else {
        check(SpeechRecognizer.isRecognitionAvailable(ctx)) { "No Android speech recognizer installed" }
        SpeechRecognizer.createSpeechRecognizer(ctx)
    }
    input.setRecognitionListener(listener)
    return input
}

internal fun speechIntent() = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
    .putExtra(RecognizerIntent.EXTRA_LANGUAGE, Locale.getDefault().toLanguageTag())
    .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)

/** Android owns the input and installed voices. Pause recognition while playing a reply
 * so speaker output cannot be mistaken for an instruction or approval. */
internal class PhoneSpeech(
    private val context: Context,
    private val offline: Boolean,
    private val voiceName: String?,
    private val status: (String) -> Unit,
    private val started: () -> Unit,
    private val partial: (String) -> Unit,
    private val submit: (String) -> Unit,
    private val failure: (String) -> Unit
) : RecognitionListener {
    private var input: SpeechRecognizer? = null
    private var output: TextToSpeech? = null
    private var closed = false
    private var initialized = false
    private val pending = ArrayDeque<String>()
    private var generation = 0
    private var speaking = false
    private var retries = 0
    private var inPhrase = false

    fun start() {
        output = TextToSpeech(context) { result -> Mesh.post {
            if (closed) return@post
            val engine = output
            if (engine == null || result != TextToSpeech.SUCCESS) return@post failure("Android speech output unavailable")
            if (voiceName != null) {
                val voice = engine.voices?.firstOrNull { it.name == voiceName && !it.isNetworkConnectionRequired }
                if (voice == null || engine.setVoice(voice) != TextToSpeech.SUCCESS)
                    return@post failure("Selected voice unavailable. Choose a different voice.")
            }
            engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                override fun onStart(id: String) {}
                override fun onDone(id: String) = Mesh.post {
                    if (!closed && id == generation.toString()) {
                        speaking = false
                        listen()
                    }
                }
                @Deprecated("Required by UtteranceProgressListener")
                override fun onError(id: String) = Mesh.post { if (!closed) failure("Android speech output failed") }
            })
            initialized = true
            while (pending.isNotEmpty()) say(pending.removeFirst())
            listen()
        } }
    }

    private fun listen() {
        if (closed || speaking) return
        try {
            val recognizer = input ?: speechInput(context, offline, this).also { input = it }
            status("Listening")
            recognizer.startListening(speechIntent())
        } catch (e: Exception) {
            failure(e.message ?: "Android speech recognition failed")
        }
    }

    fun say(text: String) {
        if (closed) return
        if (!initialized) {
            pending.addLast(text)
            return
        }
        speaking = true
        inPhrase = false
        input?.cancel()
        status("Speaking")
        val id = (++generation).toString()
        if (output?.speak(text, TextToSpeech.QUEUE_ADD, null, id) != TextToSpeech.SUCCESS)
            failure("Android speech output failed")
    }

    fun close() {
        closed = true
        input?.destroy()
        output?.stop()
        output?.shutdown()
    }

    private fun resume(delay: Long) {
        val token = generation
        Mesh.later(delay) { if (!closed && token == generation && !speaking) listen() }
    }

    override fun onResults(results: Bundle?) {
        if (closed || speaking) return
        retries = 0
        inPhrase = false
        submit(words(results))
        resume(180)
    }
    override fun onPartialResults(results: Bundle?) {
        if (closed || speaking) return
        val text = words(results)
        if (text.isNotBlank()) onBeginningOfSpeech()
        partial(text)
    }
    private fun words(data: Bundle?) = data?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()
    override fun onError(error: Int) {
        if (closed || speaking) return
        partial("")
        if (inPhrase) {
            inPhrase = false
            // Resume the previous turn's timer if a false start interrupted it.
            submit("")
        }
        when (error) {
            SpeechRecognizer.ERROR_SPEECH_TIMEOUT, SpeechRecognizer.ERROR_NO_MATCH -> resume(300)
            SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> if (++retries < 3) resume(600) else failure("Microphone busy")
            else -> failure("Android speech recognition failed ($error)")
        }
    }
    override fun onBeginningOfSpeech() {
        if (closed || speaking || inPhrase) return
        inPhrase = true
        started()
    }
    override fun onReadyForSpeech(params: Bundle?) {}
    override fun onRmsChanged(rmsdB: Float) {}
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() {}
    override fun onEvent(eventType: Int, params: Bundle?) {}
}
