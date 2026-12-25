package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** What's written to asks, on its way (BaudeInternal#754): shown under its ask from the moment it's sent, and kept on
 * this phone (filesDir/replies/<id>.json) till its host answers for it. One whose link went first is sent again, by
 * its id, once the host's back, and the host takes it once. An ask's go one at a time, in order. Only one its host
 * refuses, or that's cancelled, comes back to its box. */
object Replies {
    /** chat: the chat it was written in, a reply from its box (Replying); subject: its ask's, to go on replying. */
    class Reply(val id: String, val host: String, val ask: String, val text: String, val files: List<Picked>,
                val chat: String?, val subject: String) {
        /** Its host may have had it already: sent again only to one that takes an id once. */
        var tried = false
        /** Its link went, or never was, before its host answered. */
        var lost by mutableStateOf(false)
        /** Asked of its host now. */
        var asking by mutableStateOf(false)
        /** (the screen it was sent from, while it's shown) Its host has it. */
        var done: (() -> Unit)? = null
    }

    private val going = mutableStateListOf<Reply>()
    private val io = java.util.concurrent.Executors.newSingleThreadExecutor()
    private var dir: File? = null
    private var listening = false

    /** (the app started) Those it ended with, sent as each one's host is reached. */
    fun start(filesDir: File) {
        dir = File(filesDir, "replies").apply { mkdirs() }
        going.clear()
        going.addAll(dir?.listFiles().orEmpty().filter { it.name.endsWith(".json") }.mapNotNull(::read).sortedBy { it.first }.map { it.second })
        if (listening) return
        listening = true
        Mesh.listeners.add { host, msg -> if (msg.optString("op") == "connected") again(host) }
    }

    private fun read(f: File): Pair<Long, Reply>? = try {
        val o = JSONObject(f.readText())
        val files = o.optJSONArray("files").list().mapNotNull {
            it.optJSONObject("big")?.let { b -> return@mapNotNull BigFiles.read(b)?.let { big -> Picked(it.getString("name"), big) } }
            Picked(it.getString("name"), it.getString("mime"), java.util.Base64.getDecoder().decode(it.getString("data"))) }
        o.optLong("at") to Reply(o.getString("id"), o.getString("host"), o.getString("ask"), o.getString("text"), files,
            o.optString("chat").ifBlank { null }, o.optString("subject")).apply { tried = true; lost = true }
    } catch (_: Exception) {
        null
    }

    private fun keep(r: Reply, at: Long) {
        val to = dir ?: return
        val o = JSONObject().put("id", r.id).put("at", at).put("host", r.host).put("ask", r.ask).put("text", r.text)
            .put("subject", r.subject).put("files", JSONArray(r.files.map {
                JSONObject().put("name", it.name).put("mime", it.mime).apply {
                    if (it.big != null) put("big", BigFiles.json(it.big)) else put("data", it.base64()) } }))
        r.chat?.let { o.put("chat", it) }
        try {
            File(to, "${r.id}.new").apply { writeText(o.toString()) }.renameTo(File(to, "${r.id}.json"))
        } catch (_: java.io.IOException) { // (no room for it: sent all the same)
        }
    }

    fun send(host: String, ask: String, text: String, files: List<Picked>, chat: String? = null, subject: String = "",
             done: (() -> Unit)? = null) {
        val r = Reply("android-" + java.util.UUID.randomUUID(), host, ask, text, files, chat, subject)
        r.done = done
        r.asking = true
        going.add(r)
        val at = System.currentTimeMillis()
        io.execute { // (on disk before it's sent, and its files encoded off the main thread)
            keep(r, at)
            Mesh.post { r.asking = false; next(host, ask) }
        }
    }

    fun files() = going.flatMap { it.files }

    /** Those of a chat's box. */
    fun ofChat(chat: Chat) = going.filter { it.host == chat.hostId && it.chat == chat.sid }

    fun of(host: String, ask: String) = going.filter { it.host == host && it.ask == ask }

    /** (its screen left) Nothing to close once they're taken. */
    fun left(host: String, ask: String) = of(host, ask).forEach { it.done = null }

    private fun again(host: String) = going.filter { it.host == host }.map { it.ask }.distinct().forEach { next(host, it) }

    /** An ask's first asked of its host, unless it is now. */
    private fun next(host: String, ask: String) {
        val r = going.firstOrNull { it.host == host && it.ask == ask } ?: return
        if (r.asking) return
        val once = Mesh.conn(host)?.info?.takesOnce == true
        if (r.tried && !once) return back(r, Wording.HostStatus.connectionDropped) // (it may have it, and can't tell)
        r.asking = true
        // (its files are for the chat that asked, whose agent reads the reply)
        val asker = r.chat ?: Inbox.asks[host]?.firstOrNull { it.id == ask }?.session.orEmpty()
        BigFiles.first(host, asker, r.files) { why ->
            if (why != null) return@first answered(r, why, once)
            io.execute {
                val text = listOf(r.text, BigFiles.said(r.files)).filter { it.isNotBlank() }.joinToString("\n\n")
                val say = Msg.InboxSay(ask = ask, text = text, id = r.id.takeIf { once }).json()
                fileBlocks(r.files).takeIf { it.length() > 0 }?.let { say.put("attachments", it) }
                Mesh.post { Mesh.ask(host, say) { answered(r, it, once) } }
            }
        }
    }

    private fun answered(r: Reply, said: JSONObject, once: Boolean) {
        r.asking = false
        val e = if (said.optString("op") == Op.ERROR) Msg.Error.from(said) else null
        when (e?.error) {
            null -> {
                gone(r)
                BigFiles.gone(r.files)
                r.done?.invoke()
            }
            Connection.NOT_CONNECTED -> {
                r.lost = true
                return
            }
            Connection.WENT -> {
                r.tried = true
                r.lost = true
                if (once) return
                back(r, Wording.HostStatus.connectionDropped)
            }
            BigFiles.STOPPED -> back(r, null)
            else -> back(r, e.said?.ifBlank { null } ?: Wording.BotBrowser.hostSaidNo)
        }
        next(r.host, r.ask)
    }

    private fun gone(r: Reply) {
        going.remove(r)
        val to = dir ?: return
        io.execute { File(to, "${r.id}.json").delete() }
    }

    /** No longer sent: in the box it was written in, with why if its host wouldn't take it. */
    private fun back(r: Reply, why: String?) {
        gone(r)
        why?.let { toast(it) }
        if (r.chat != null) {
            Queue.addDraft(r.host, r.chat, r.text, r.files)
            Replying.chats["${r.host}/${r.chat}"] = Replying.To(r.host, r.ask, r.subject) // (still a reply to it)
            return
        }
        val into = Inbox.incoming(r.host, r.ask)
        val now = into.value ?: Inbox.draft(r.host, r.ask).value
        val text = listOf(now, r.text).filter { it.isNotBlank() }.joinToString("\n\n") // (as a chat's box takes one)
        Inbox.draft(r.host, r.ask).value = text
        into.value = text
        Inbox.files(r.host, r.ask).addAll(r.files)
    }

    /** A host taken off this phone: nothing more's sent there. */
    fun forget(host: String) = going.filter { it.host == host }.forEach(::gone)

    fun cancel(r: Reply) {
        if (r.asking || r !in going) return
        back(r, null)
        next(r.host, r.ask)
    }

    /** None is being asked of its host now. */
    internal val idle get() = going.none { it.asking }

    internal fun clear() {
        going.clear()
        dir = null
    }
}

/** Replies on their way, each as a bubble on the right; under one its host hasn't confirmed it has, that and Cancel. */
@Composable
fun RepliesGoing(replies: List<Replies.Reply>) {
    for (r in replies) androidx.compose.runtime.key(r.id) { ReplyGoing(r) }
}

@Composable
private fun ReplyGoing(r: Replies.Reply) {
    val c = LocalBaude.current
    val bubble = c.accentBg.copy(alpha = 0.14f).compositeOver(c.inside)
    val host = Mesh.label(r.host)
    Column(Modifier.fillMaxWidth().padding(top = 10.dp), horizontalAlignment = Alignment.End) {
        Column(Modifier.widthIn(max = 320.dp).clip(RoundedCornerShape(14.dp)).background(bubble)
            .padding(horizontal = 14.dp, vertical = 10.dp)) {
            for (f in r.files) Text(f.name, style = Type.body, color = c.dim, maxLines = 1)
            if (r.text.isNotBlank()) MessageBubbleMarkdown(r.text, bubble)
        }
        if (r.asking) FilesGoing(r.files.filter { it.big != null && it.big.there == null })
        if (r.lost) Text(if (r.asking) Wording.Unanswered.slow(host = host) else Wording.Unanswered.lost(host = host),
            style = Type.caption, color = c.dim, textAlign = androidx.compose.ui.text.style.TextAlign.End, modifier = Modifier.padding(top = 4.dp))
        if (r.lost && !r.asking) Text(Wording.Common.cancel, style = Type.caption.copy(textDecoration = TextDecoration.Underline),
            color = c.dim, modifier = Modifier.clip(RoundedCornerShape(6.dp))
                .clickable(onClickLabel = Wording.Unanswered.cancelTip, role = Role.Button) { Replies.cancel(r) }
                .padding(start = 6.dp, top = 8.dp, bottom = 8.dp))
    }
}
