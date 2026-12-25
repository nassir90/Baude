package dev.baude.android

import android.annotation.SuppressLint
import android.content.Context
import android.webkit.JavascriptInterface
import android.webkit.PermissionRequest
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.ui.unit.dp
import org.json.JSONObject

/** Voice mode on the phone (the desktop's voice, baude-voice's realtime), signalled by a host's Codex over the mesh:
 * the phone can't run Codex, so a host does (voice_call: its ChatGPT sign-in), while the call's audio goes between the
 * phone and the voice service directly. The phone's side of the call is WebRTC in a WebView of its own, unseen (Android's
 * WebView has WebRTC and the microphone: no library of its own): its offer goes to the host, the host's answer comes
 * back, and then you talk. What you say goes to the chat, as you'd type it (queued while a turn runs); "approve request"
 * or "deny request" answers its one permission ask; "end voice" (or "that's all for now") ends it. The chat's replies,
 * as they come, are said aloud. */
object Voice {
    /** The call running, if there is one (one for the app). */
    var call by mutableStateOf<VoiceCall?>(null)
        private set

    /** The host whose Codex signals the calls (kept); none: the chat's own. */
    fun host(ctx: Context): String? = ctx.getSharedPreferences("voice", Context.MODE_PRIVATE).getString("host", null)
    fun setHost(ctx: Context, id: String?) = ctx.getSharedPreferences("voice", Context.MODE_PRIVATE).edit().apply {
        if (id == null) remove("host") else putString("host", id) }.apply()

    fun codex(chat: Chat) = program(Mesh.session(chat.hostId, chat.sid)?.model) == "codex"
    fun prefs(ctx: Context, chat: Chat?) = ctx.getSharedPreferences(
        if (chat == null) "speech-feedback" else "speech-" + android.net.Uri.encode(chat.hostId + ":" + chat.sid),
        Context.MODE_PRIVATE)
    fun realtime(ctx: Context, chat: Chat) = codex(chat) && prefs(ctx, chat).getBoolean("realtime", true)

    /** Voice on chat (another's running: ended first), its calls through host. */
    fun start(ctx: Context, chat: Chat, host: String) {
        Dictating.cancel()
        call?.stop()
        // A call follows the original chat even when its last screen goes away.
        chat.holds++
        val next = VoiceCall(ctx.applicationContext, chat, host)
        call = next
        VoiceService.keep(ctx, Mesh.session(chat.hostId, chat.sid)?.let { chatName(it) } ?: Wording.Common.untitled, if (realtime(ctx, chat)) Mesh.label(host) else "Android")
        next.start()
    }

    fun stop() {
        call?.stop()
        call = null
    }

    internal fun ended(c: VoiceCall) {
        if (call === c) {
            call = null
            Dictating.over()
            VoiceService.drop(Mesh.app)
            Mesh.release(c.chat)
        }
    }

    /** What the voice says of a reply: its prose (code blocks out, markdown's marks gone), at most 1000 characters
     * (baude-voice's prose). */
    fun prose(text: String): String = text.split("```").filterIndexed { i, _ -> i % 2 == 0 }.joinToString(" ")
        .replace(Regex("[*`#]"), "").trim().take(1000)

    /** "approve request" / "deny request": the one permission ask answered by voice (baude-voice's decision). */
    fun decision(text: String): Boolean? = when (text.trim().trimEnd('.', '!').lowercase()) {
        "approve request", "approve this request" -> true
        "deny request", "deny this request" -> false
        else -> null
    }

    /** Words that end voice mode (voice_route's). */
    fun ends(text: String): Boolean = text.lowercase().replace(Regex("[’']"), "").split(Regex("[^a-z0-9]+"))
        .filter { it.isNotEmpty() }.joinToString(" ").removePrefix("ok ").removePrefix("okay ") in
        setOf("thats all for now", "end voice", "stop listening", "end audio")
}

/** A call: its WebView's peer, its host's connection (a watch of its own, as a log's follow), what it says it's doing. */
class VoiceCall(private val ctx: Context, val chat: Chat, private val hostId: String) {
    var state by mutableStateOf(Wording.BotBrowser.connecting)
    /** It can hear you: not while it's connecting, nor (Android's speech) as a reply's said. */
    val receiving get() = state == Wording.Voice.widgetListening
    /** Your words as they're heard. */
    var heard by mutableStateOf("")
    /** Your turn so far, not yet sent. */
    var pending by mutableStateOf("")
        private set
    private var wait = 0
    private val realtime = Voice.realtime(ctx, chat)
    private var phone: PhoneSpeech? = null
    private var web: WebView? = null
    private var conn: Connection? = null
    private var id: String? = null
    private var offer: String? = null
    private var sent = false
    @Volatile private var stopped = false
    // (the chat's replies said, or there before the call began, by what they are: lines read again, earlier lines
    // read in front of them or the chat read anew don't say them again, and nothing new is skipped)
    private val spoken = HashSet<String>().apply { chat.lines.filter { it.kind == "bot" }.forEach { add(key(it)) } }
    private val joining = chat.stream.parts.filter { it.kind == "text" && it.text.isNotBlank() }
        .map { it.text.trim() }.toMutableList()
    private var asked = 0 // (its permission asks as last heard: a new one's announced)
    private var req = REQ + 1

    @SuppressLint("SetJavaScriptEnabled")
    fun start() {
        if (!realtime) {
            val prefs = Voice.prefs(ctx, chat)
            phone = PhoneSpeech(ctx, prefs.getBoolean("offline", onDevice(ctx)), prefs.getString("voice", null),
                { state = it }, ::speechStarted, { heard = it }, ::said, ::failed)
            phone?.start()
            return
        }
        val w = WebView(ctx)
        w.settings.javaScriptEnabled = true
        w.settings.mediaPlaybackRequiresUserGesture = false
        w.webChromeClient = object : WebChromeClient() {
            override fun onPermissionRequest(request: PermissionRequest) { // (the microphone: this page's own)
                if (PermissionRequest.RESOURCE_AUDIO_CAPTURE in request.resources)
                    request.grant(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE))
                else request.deny()
            }
        }
        w.addJavascriptInterface(Bridge(), "Baude")
        w.loadDataWithBaseURL("https://voice.baude.local/", PAGE, "text/html", "utf-8", null)
        web = w
    }

    /** The WebView, to be drawn (unseen) while the call runs: a page's media is only reliable attached. */
    fun view(): WebView? = web

    fun stop() {
        if (stopped) return
        // Cancel the unfinished turn, including its pending silence timer.
        stopped = true
        wait++
        pending = ""
        heard = ""
        phone?.close()
        phone = null
        id?.let { conn?.send(Msg.VoiceSpeak(req = req++, call = it, stop = true).json()) }
        conn?.stop()
        conn = null
        val w = web
        web = null
        Voice.ended(this)
        w?.evaluateJavascript("stop()", null)
        // (its microphone let go first, then taken off the screen and destroyed)
        Mesh.later(300) {
            (w?.parent as? android.view.ViewGroup)?.removeView(w)
            w?.destroy()
        }
    }

    /** The chat's lines and asks looked at (each time they change): replies since said, a new ask announced. */
    fun follow() {
        if (stopped || (id == null && phone == null)) return
        if (phone == null && !Voice.codex(chat)) return stop()
        for (line in chat.lines.toList()) {
            if (line.kind != "bot" || !spoken.add(key(line))) continue
            val text = line.text.trim()
            val prefix = joining.firstOrNull { text.startsWith(it) }
            if (prefix != null) joining.remove(prefix) else joining.clear()
            say(Voice.prose(text.removePrefix(prefix.orEmpty())))
        }
        val asks = chat.asks.size
        if (asks > 0 && asked == 0) say(Wording.Voice.permission)
        asked = asks
    }

    private fun key(line: Line) = line.uuid?.let { "$it\u0001${line.text.hashCode()}" } ?: line.text

    private fun say(text: String) {
        if (text.isBlank()) return
        phone?.let { it.say(text); return }
        val call = id ?: return
        web?.evaluateJavascript("speaking(true)", null)
        conn?.send(Msg.VoiceSpeak(req = req++, call = call, text = text).json())
    }

    /** What you said: the end of voice, an answer to the one ask, or a message for the chat. */
    internal fun said(text: String) {
        if (stopped) return
        heard = ""
        if (text.isBlank()) return schedule() // (noise: what's waiting still goes after its pause)
        if (Voice.ends(text)) return stop()
        Voice.decision(text)?.let { allow ->
            val ask = chat.asks.singleOrNull()
            if (ask != null) Mesh.answer(chat, ask, allow) else say(Wording.Voice.noAsk)
            return schedule()
        }
        pending = listOf(pending, text.trim()).filter { it.isNotBlank() }.joinToString(" ")
        schedule()
    }

    internal fun speechStarted() {
        wait++
        web?.evaluateJavascript("speaking(false)", null)
    }

    /** Both call entry points use the same end-of-turn pause. */
    private fun schedule() {
        if (pending.isBlank()) return
        val n = ++wait
        Mesh.later((sendAfter(pending) * 1000).toLong()) {
            if (n != wait || stopped) return@later
            val turn = pending
            pending = ""
            Queue.submit(chat, isWorking(chat), turn, emptyList())
        }
    }

    private fun failed(why: String) {
        state = why
        stop()
        toast(why)
    }

    /** (on its connection's thread) The host's word of the call. */
    private fun heard(c: Connection, m: JSONObject) {
        if (m.optInt("req", -1) != REQ) return
        when (m.optString("op")) {
            Op.VOICE_EVENT -> {
                val e = Msg.VoiceEvent.from(m)
                Mesh.post { if (!stopped) event(e) }
            }
            Op.ERROR -> Msg.Error.from(m).said.orEmpty().let { why -> Mesh.post { if (!stopped) failed(why) } }
        }
    }

    private fun event(e: Msg.VoiceEvent) {
        val text = e.text.orEmpty()
        when (e.kind) {
            "call" -> { id = e.call; asked = 0; follow() }
            "sdp" -> web?.evaluateJavascript("answer(${JSONObject.quote(text)})", null)
            // (the host's own word for it, which isn't the copy's: shown as this app says it)
            "status" -> state = if (text == "Listening") Wording.Voice.widgetListening else text
            "partial" -> { heard = text; if (text.isNotBlank()) wait++ }
            "speech_started" -> speechStarted()
            "said" -> said(text)
            "caption" -> {}
            "closed" -> if (text.isNotBlank()) failed(text) else stop()
        }
    }

    private inner class Bridge {
        /** The page's offer, its microphone in it: sent to the host once its connection's up. */
        @JavascriptInterface
        fun offer(sdp: String) = Mesh.post {
            if (stopped) return@post
            offer = sdp
            conn = Mesh.watch(hostId, ::heard) { c ->
                if (stopped) return@watch
                // (its connection lost: the host's ended the call with it)
                if (sent && c.state != "up") return@watch this@VoiceCall.failed(Wording.HostStatus.connectionDropped)
                if (sent || c.state != "up") return@watch
                sent = true
                c.send(Msg.VoiceCall(req = REQ, sdp = sdp).json())
            }
            if (conn == null) this@VoiceCall.failed(Wording.Voice.noHost(host = Mesh.label(hostId)))
        }

        @JavascriptInterface
        fun failed(why: String) = Mesh.post { if (!stopped) this@VoiceCall.failed(Wording.Voice.noMicrophone(why = why)) }

        @JavascriptInterface
        fun event(kind: String) = Mesh.post { if (!stopped && kind == "speech_started") speechStarted() }
    }

    companion object {
        /** Words a spoken sentence almost never ends on (voice/src/dictation.rs's DANGLING). */
        private val DANGLING = setOf("a", "an", "the", "and", "or", "but", "nor", "so", "because", "cause", "since",
            "than", "if", "when", "while", "whereas", "although", "though", "unless", "until", "whether", "to", "of",
            "in", "into", "onto", "on", "at", "for", "with", "without", "from", "by", "about", "like", "as", "via",
            "which", "who", "whose", "where", "is", "are", "was", "were", "be", "been", "being", "am", "i", "i'm",
            "my", "your", "our", "their", "its", "we", "they", "you", "he", "she", "can", "could", "would", "should",
            "will", "shall", "might", "must", "do", "does", "did", "don't", "not", "very", "just", "also", "really",
            "um", "uh", "er", "erm", "hmm", "maybe", "let's", "there's", "it's", "what's", "that's")

        /** Additional silence before a call sends a turn, after the recognizer’s own pause. */
        private fun sendAfter(phrase: String): Double {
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

        const val REQ = 1 // (the call's own on its connection)

        /** The call's page: the microphone into a peer with an oai-events channel; its offer made once its candidates
         * are gathered (3 s at most); the voice's track played, muted while you talk and till a reply's to be said. */
        private val PAGE = """<!doctype html><html><body><script>
let pc, dc, mic; const audio = new Audio(); audio.autoplay = true; audio.muted = true;
async function start() {
  try {
    mic = await navigator.mediaDevices.getUserMedia({audio: {echoCancellation: true, noiseSuppression: true}});
    pc = new RTCPeerConnection();
    mic.getTracks().forEach(t => pc.addTrack(t, mic));
    pc.ontrack = e => { audio.srcObject = e.streams[0]; };
    dc = pc.createDataChannel("oai-events");
    dc.onmessage = e => { try { const v = JSON.parse(e.data);
      if (v.type == "input_audio_buffer.speech_started") { audio.muted = true; Baude.event("speech_started"); } } catch (x) {} };
    await pc.setLocalDescription(await pc.createOffer());
    await new Promise(done => {
      if (pc.iceGatheringState == "complete") return done();
      pc.onicegatheringstatechange = () => { if (pc.iceGatheringState == "complete") done(); };
      setTimeout(done, 3000);
    });
    Baude.offer(pc.localDescription.sdp);
  } catch (e) { Baude.failed(String(e)); }
}
function answer(sdp) { pc.setRemoteDescription({type: "answer", sdp: sdp}); }
function speaking(on) { audio.muted = !on; if (on) audio.play().catch(() => {}); }
function stop() { try { mic && mic.getTracks().forEach(t => t.stop()); pc && pc.close(); } catch (x) {} }
start();
</script></body></html>"""
    }
}

/** The app's (over every screen): a voice call's page, attached and unseen (media in a detached WebView isn't
 * reliable), and its chat followed (replies said) whichever screen is up. */
@androidx.compose.runtime.Composable
fun VoiceHost() {
    val call = Voice.call ?: return
    androidx.compose.runtime.key(call) {
        call.view()?.let { w ->
            androidx.compose.ui.viewinterop.AndroidView({ (w.parent as? android.view.ViewGroup)?.removeView(w); w },
                androidx.compose.ui.Modifier.size(1.dp))
        }
        androidx.compose.runtime.LaunchedEffect(call) {
            androidx.compose.runtime.snapshotFlow { Triple(call.chat.lines.toList(), call.chat.asks.size, Voice.codex(call.chat)) }.collect { call.follow() }
        }
    }
}

/** Your words as they're heard in a call, in its chat's empty box as the desktop's are, never in your draft: the last of
 * them on one line, so the box stays where it is however much is said. */
@androidx.compose.runtime.Composable
internal fun CallCaption(call: VoiceCall, modifier: androidx.compose.ui.Modifier = androidx.compose.ui.Modifier) {
    val turn = listOf(call.pending, call.heard).filter { it.isNotBlank() }.joinToString(" ").replace('\n', ' ')
    androidx.compose.material3.Text(turn, modifier.padding(horizontal = 6.dp), style = Type.body,
        color = LocalBaude.current.dim, maxLines = 1, softWrap = false, overflow = androidx.compose.ui.text.style.TextOverflow.StartEllipsis)
}

/** A call going on in a chat that's only read now (archived, or another app's): its words and its microphone, as in the
 * box there isn't. */
@androidx.compose.runtime.Composable
internal fun CallRow(call: VoiceCall) {
    val c = LocalBaude.current
    val ink = if (call.receiving) c.accent else c.dim
    androidx.compose.foundation.layout.Row(androidx.compose.ui.Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
        verticalAlignment = androidx.compose.ui.Alignment.CenterVertically) {
        CallCaption(call, androidx.compose.ui.Modifier.weight(1f))
        BoxButton(Adwaita.AudioInputMicrophone, Wording.Voice.stopTip, ink, ink.copy(alpha = 0.14f)) { Voice.stop() }
    }
}
