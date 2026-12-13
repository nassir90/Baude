package dev.baude.android

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import java.util.Locale

@Composable
internal fun androidx.compose.foundation.layout.ColumnScope.SpeechOptions(chat: Chat, through: String, dismiss: () -> Unit) {
    val context = LocalContext.current
    val settings = Voice.prefs(context, chat)
    val local = remember { onDevice(context) }
    var realtime by remember(chat) { mutableStateOf(Voice.realtime(context, chat)) }
    var offline by remember(chat) { mutableStateOf(settings.getBoolean("offline", local)) }
    var picked by remember(chat) { mutableStateOf(settings.getString("voice", null)) }
    var hostList by remember { mutableStateOf(false) }
    val codex = modelLogo("codex/gpt", "GPT")
    val phone = Adwaita.Phone
    if (hostList) {
        MenuBack("Codex host") { hostList = false }
        HostList(Mesh.known().filter { it.third }.map { hostItem(it.first) }, setOf(through), several = false) { id, _ ->
            Voice.setHost(context, id.takeIf { it != chat.hostId })
            dismiss()
        }
        return
    }
    if (Voice.call?.chat === chat) MenuHeading("Applies to the next call")
    MenuHeading("Provider")
    ModelOption("Android", phone, !realtime) {
        realtime = false
        settings.edit().putBoolean("realtime", false).apply()
    }
    if (Voice.codex(chat)) {
        ModelOption("Codex", codex, realtime) {
            realtime = true
            settings.edit().putBoolean("realtime", true).apply()
        }
    }
    MenuDivider()
    if (realtime && Voice.codex(chat)) {
        MenuHeading("Model")
        ModelOption("GPT Realtime", codex, true) {}
        MenuHeading("Voice")
        CodexVoiceOptions(through)
        MenuDivider()
        MenuRow("Host · ${Mesh.label(through)}") { hostList = true }
        return
    }
    MenuHeading("Input model")
    if (local) ModelOption("On-device speech", phone, offline) {
        offline = true
        settings.edit().putBoolean("offline", true).apply()
    }
    ModelOption("System speech service", Adwaita.AudioInputMicrophone, !offline) {
        offline = false
        settings.edit().putBoolean("offline", false).apply()
    }
    MenuHeading("Output model")
    var engineName by remember { mutableStateOf("Android text to speech") }
    var voices by remember { mutableStateOf<List<String>?>(null) }
    DisposableEffect(context) {
        var alive = true
        var engine: TextToSpeech? = null
        engine = TextToSpeech(context.applicationContext) { result ->
            Mesh.post {
                if (!alive) return@post
                val speech = engine
                if (result == TextToSpeech.SUCCESS && speech != null) {
                    engineName = speech.engines.firstOrNull { it.name == speech.defaultEngine }?.label ?: engineName
                    voices = speech.voices.orEmpty().filter {
                        it.locale.language == Locale.getDefault().language && !it.isNetworkConnectionRequired
                    }.map { it.name }.sorted()
                } else voices = emptyList()
            }
        }
        onDispose { alive = false; engine.shutdown() }
    }
    ModelOption(engineName, Adwaita.AudioXGeneric, true) {}
    MenuHeading("Voice")
    ModelOption("System default", Adwaita.AudioInputMicrophone, picked == null) {
        settings.edit().remove("voice").apply()
        dismiss()
    }
    if (voices == null) MenuHeading("Loading voices…")
    voices.orEmpty().forEach { name ->
        ModelOption(name, Adwaita.AudioInputMicrophone, picked == name) {
            settings.edit().putString("voice", name).apply()
            dismiss()
        }
    }
}

@Composable
private fun CodexVoiceOptions(host: String) {
    var choices by remember(host) { mutableStateOf<Msg.VoiceChoices?>(null) }
    var problem by remember(host) { mutableStateOf<String?>(null) }
    var busy by remember(host) { mutableStateOf(true) }
    var confirm by remember(host) { mutableStateOf<Pair<String, String>?>(null) }
    fun load(voice: String? = null) {
        busy = true
        problem = null
        Mesh.ask(host, Msg.VoiceSettings(voice = voice).json()) { reply ->
            busy = false
            if (reply.optString("op") == Op.VOICE_CHOICES) choices = Msg.VoiceChoices.from(reply)
            else problem = Msg.Error.from(reply).said ?: "Update Baude on the Codex host"
        }
    }
    LaunchedEffect(host) { load() }
    if (busy) MenuHeading("Loading voices…")
    problem?.let { why ->
        MenuHeading(why)
        MenuRow("Retry") { load() }
    }
    val current = choices
    if (current == null && !busy) ModelOption("Account default", Adwaita.AudioInputMicrophone, true) {}
    current?.voices.orEmpty().zip(current?.names.orEmpty()).forEach { (id, name) ->
        ModelOption(name, Adwaita.AudioInputMicrophone, current?.selected == id) {
            if (!busy && current?.selected != id) confirm = id to name
        }
    }
    confirm?.let { (id, name) ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { confirm = null },
            title = { androidx.compose.material3.Text("Use $name?") },
            text = { androidx.compose.material3.Text("This changes the Codex account voice on ${Mesh.label(host)} for future calls.") },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = { confirm = null; load(id) }) {
                    androidx.compose.material3.Text("Use $name")
                }
            },
            dismissButton = {
                androidx.compose.material3.TextButton(onClick = { confirm = null }) {
                    androidx.compose.material3.Text("Cancel")
                }
            }
        )
    }
}
