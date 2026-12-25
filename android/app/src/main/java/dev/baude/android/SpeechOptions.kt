package dev.baude.android
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Modifier
import androidx.compose.material3.Text
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column

import android.speech.tts.TextToSpeech
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import java.util.Locale

/** One of the voice picker's rows: its group (the header it's under), its icon, its name, whether it's what's picked,
 * and what picking it does (none: shown, not picked). */
private class SpeechRow(val group: String, val icon: ImageVector?, val label: String, val checked: Boolean,
                        val pick: (() -> Unit)? = null)

/** The voice picker (GPUI's voice_picker, frontend-gpui voice.rs): a search over one list, 290 wide, at most 420 tall
 * then scrolled, in GPUI's groups: Provider (the chat's host, the hosts with Codex, this phone), Output Model, Input
 * Model, and the voices (Voice · Codex account, or this phone's Voice), each row its icon, name and tick; a pick there
 * at once. */
@Composable
internal fun androidx.compose.foundation.layout.ColumnScope.SpeechOptions(chat: Chat?, through: String, calls: Boolean, dismiss: () -> Unit) {
    val c = LocalBaude.current
    val context = LocalContext.current
    val settings = Voice.prefs(context, chat)
    val local = remember { onDevice(context) }
    var realtime by remember(chat) { mutableStateOf(calls && chat != null && Voice.realtime(context, chat)) }
    var offline by remember(chat) { mutableStateOf(settings.getBoolean("offline", local)) }
    var picked by remember(chat) { mutableStateOf(settings.getString("voice", null)) }
    var host by remember { mutableStateOf(Voice.host(context)) }
    var query by remember { mutableStateOf("") }
    val codexLogo = modelLogo("codex/gpt", "GPT")
    val codex = calls && chat != null && Voice.codex(chat) && realtime
    // (this phone's own voices, as Android has them, read once the picker's up)
    var engineName by remember { mutableStateOf(Wording.Speech.androidOutput) }
    var voices by remember { mutableStateOf<List<String>?>(null) }
    if (calls && !codex) DisposableEffect(context) {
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
    val account = if (codex) codexVoices(through) else null
    val rows = buildList {
        fun inputs(group: String) {
            if (local) add(SpeechRow(group, Adwaita.Phone, Wording.Speech.onDevice, offline) {
                offline = true; settings.edit().putBoolean("offline", true).apply()
            })
            add(SpeechRow(group, Adwaita.AudioInputMicrophone, Wording.Speech.systemService, !offline) {
                offline = false; settings.edit().putBoolean("offline", false).apply()
            })
        }
        if (!calls || chat == null) {
            inputs(Wording.Speech.dictation)
            return@buildList
        }
        // Provider: the chat's host (Codex through it), each other host with Codex, this phone (its own speech)
        if (Voice.codex(chat)) {
            add(SpeechRow(Wording.MetaSettings.provider, codexLogo, Wording.Speech.chatHost(host = Mesh.label(chat.hostId)), codex && host == null) {
                realtime = true; host = null
                settings.edit().putBoolean("realtime", true).apply(); Voice.setHost(context, null)
            })
            for ((id, _, up) in Mesh.known()) if (up && id != chat.hostId && id != "phone")
                add(SpeechRow(Wording.MetaSettings.provider, codexLogo, Mesh.label(id), codex && host == id) {
                    realtime = true; host = id
                    settings.edit().putBoolean("realtime", true).apply(); Voice.setHost(context, id)
                })
        }
        add(SpeechRow(Wording.MetaSettings.provider, Adwaita.Phone, Wording.ThisPhone.title, !codex) {
            realtime = false; settings.edit().putBoolean("realtime", false).apply()
        })
        if (codex) {
            add(SpeechRow(Wording.Speech.outputModel, codexLogo, "Codex Realtime", true))
            add(SpeechRow(Wording.Speech.inputModel, codexLogo, "Codex Realtime", true))
            inputs(Wording.Speech.dictation)
            when {
                account == null || account.busy -> add(SpeechRow(Wording.Speech.codexVoice, codexLogo, Wording.Speech.loadingVoices, false))
                account.problem != null -> add(SpeechRow(Wording.Speech.codexVoice, codexLogo, account.problem, false, account.retry))
                else -> for ((id, name) in account.voices)
                    add(SpeechRow(Wording.Speech.codexVoice, Adwaita.AudioInputMicrophone, name, id == account.selected) { account.choose(id) })
            }
        } else {
            add(SpeechRow(Wording.Speech.outputModel, Adwaita.AudioXGeneric, engineName, true))
            inputs(Wording.Speech.inputModel)
            add(SpeechRow(Wording.Deps.voice, Adwaita.AudioInputMicrophone, Wording.Speech.systemDefault, picked == null) {
                picked = null; settings.edit().remove("voice").apply(); dismiss()
            })
            if (voices == null) add(SpeechRow(Wording.Deps.voice, Adwaita.AudioInputMicrophone, Wording.Speech.loadingVoices, false))
            for (name in voices.orEmpty()) add(SpeechRow(Wording.Deps.voice, Adwaita.AudioInputMicrophone, name, picked == name) {
                picked = name; settings.edit().putString("voice", name).apply(); dismiss()
            })
        }
    }
    Column(Modifier.width(290.dp).padding(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (calls && chat != null && Voice.call?.chat === chat) Text(Wording.Speech.nextCall, style = Type.caption, color = c.dim,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp))
        SearchField(query, { query = it }, Wording.ModelPicker.search, Modifier.fillMaxWidth())
        val words = query.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        val shown = rows.filter { r -> words.all { "${r.group} ${r.label}".lowercase().contains(it) } }
        Column(Modifier.fillMaxWidth().heightIn(max = 420.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(2.dp)) {
            var group = ""
            for (r in shown) {
                if (r.group != group) {
                    group = r.group
                    Text(group, style = Type.caption.copy(fontWeight = Tokens.Font.bold), color = c.dim,
                        modifier = Modifier.padding(start = 8.dp, top = 8.dp, bottom = 2.dp))
                }
                ModelOption(r.label, r.icon, r.checked) { r.pick?.invoke() }
            }
            if (shown.isEmpty()) Text(Wording.ModelPicker.none, style = Type.body, color = c.dim, modifier = Modifier.padding(8.dp))
        }
    }
}

/** A Codex account's voices through host (voice_settings), as the picker shows them: loading, why not, or the voices
 * and the one picked; choose sets it there at once (as GPUI's picker does). */
private class CodexVoices(val busy: Boolean, val problem: String?, val voices: List<Pair<String, String>>, val selected: String?,
                          val retry: () -> Unit, val choose: (String) -> Unit)

@Composable
private fun codexVoices(host: String): CodexVoices {
    var choices by remember(host) { mutableStateOf<Msg.VoiceChoices?>(null) }
    var problem by remember(host) { mutableStateOf<String?>(null) }
    var busy by remember(host) { mutableStateOf(true) }
    fun load(voice: String? = null) {
        busy = true
        problem = null
        Mesh.ask(host, Msg.VoiceSettings(voice = voice).json()) { reply ->
            busy = false
            if (reply.optString("op") == Op.VOICE_CHOICES) choices = Msg.VoiceChoices.from(reply)
            else problem = Msg.Error.from(reply).said ?: Wording.Speech.updateCodexHost
        }
    }
    LaunchedEffect(host) { load() }
    val now = choices
    return CodexVoices(busy, problem, now?.voices.orEmpty().zip(now?.names.orEmpty()), now?.selected, { load() }) { id ->
        if (!busy && now?.selected != id) load(id)
    }
}
