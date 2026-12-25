package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.unit.dp
import org.json.JSONObject

/** What a tool of Baude's own came back with, as JSON (Codex's inside the MCP result it gives), or null. */
fun toolReply(text: String): JSONObject? {
    val got = runCatching { JSONObject(text) }.getOrNull() ?: return null
    val parts = got.optJSONArray("content") ?: return got
    return runCatching { JSONObject((0 until parts.length()).joinToString("") { parts.optJSONObject(it)?.optString("text").orEmpty() }) }.getOrNull()
}

/** What message_chat answered (the desktop's mesh_card::Reply), as much of it as its bubble reads. */
class MessageReply(o: JSONObject) {
    private val get = { k: String -> (o.opt(k) as? String)?.ifBlank { null } }
    val session = get("session")
    val hostName = get("host_name")
    val answer = get("answer")
    val soFar = get("said_so_far")
    val why = get("error") // (what kept it from being sent, or its answer from being read)
    val lost = o.opt("lost") == true
    val sent = o.opt("sent") == true
    val expired = o.opt("expired") == true
    val stillWorking = o.opt("still_working") == true
    val interrupted = get("interrupted") != null
    val waiting = get("waiting") != null // (its subscription's out: the message in its queue)
    val exited = if (o.has("exited")) o.opt("exited").let { if (it is Number) it.toString() else "" } else null
}

/** A message to another chat as its bubble says it, by the desktop's rules (mesh_card::line): who it's to, on which
 * host, what became of it, why it couldn't be sent, and what that chat said back (whole: all of it, not what it had
 * said so far). at: that chat, as (its connection, its id), if it's listed here. */
class MessageLine(val who: String, val bot: Boolean, val host: String?, val after: List<String>, val failure: String?,
                  val answer: String?, val whole: Boolean, val at: Pair<String, String>?)

fun messageLine(call: Call): MessageLine {
    val said = call.outputs.firstOrNull()?.text
    val reply = said?.takeIf { call.state != "error" }?.let { toolReply(it) }?.let { MessageReply(it) }
    val given = call.input.optString("session")
    val sid = reply?.session ?: given // (messaged by a Bot's name: its id's in the answer)
    val found = Mesh.sessions.entries.firstNotNullOfOrNull { (h, l) -> l.firstOrNull { it.id == sid }?.let { h to it } }
    val listed = found?.second
    val lost = reply?.lost == true && !reply.sent
    // (a reply lost once it was delivered isn't a message that couldn't be sent)
    val failure = (if (call.state == "error") said.orEmpty() else reply?.why?.takeIf { !reply.lost })
        ?.trim()?.split(Regex("\\s+"))?.joinToString(" ")
    val asleep = reply?.waiting == true && listed.let { it == null || it.accountExhausted == true || it.accountDisabled == true }
    val after = when {
        call.state == "interrupted" || reply?.interrupted == true -> Wording.Meta.interrupted
        reply?.expired == true -> Wording.MeshCard.expired
        lost -> Wording.MeshCard.lost
        listed?.state == "waiting" -> Wording.MeshCard.waiting
        asleep -> Wording.MeshCard.subscription
        reply?.stillWorking == true -> if (listed?.state == "working") Wording.MeshCard.stillWorking else Wording.MeshCard.stoppedWaiting
        reply?.sent == true -> null
        reply?.exited != null -> Wording.MeshCard.exited(code = reply.exited)
        else -> null
    }
    return MessageLine(
        who = listed?.let { chatName(it) } ?: Wording.MeshCard.chat(id = given.take(8)).trim(),
        bot = listed?.bot != null,
        host = reply?.hostName ?: found?.first?.let { Mesh.label(it) } ?: call.input.optString("host").ifBlank { null },
        after = listOfNotNull(after, when {
            failure != null -> Wording.Senders.notSent
            call.state == "running" -> if (call.input.optBoolean("wait", true)) Wording.Senders.waitingAnswer else Wording.Senders.sending
            else -> null
        }),
        failure = failure?.ifBlank { Wording.Senders.notSent },
        answer = reply?.answer ?: reply?.soFar,
        whole = reply?.answer != null,
        at = found?.let { (h, s) -> h to s.id.orEmpty() })
}

/** A message_chat call (a message to another chat, its agent's): the bubble that chat shows it in, at the left, "to"
 * it at its top with its picture, a link to it, and what became of it; under it, why it couldn't be sent, or what that
 * chat said back, in a bubble of its own (BaudeInternal#427). */
@Composable
fun MessageChatBubble(call: Call) {
    Mesh.tick.value
    val c = LocalBaude.current
    val line = messageLine(call)
    val to = Wording.Senders.toWho(who = line.who).let { if (line.host != null) Wording.Senders.on(who = it, where = line.host) else it }
    Column(Modifier.fillMaxWidth()) { // (the bubble and, waited for, what came back under it: one item's)
        AgentBubble(true, line.at?.takeIf { line.bot }?.let { (h, sid) -> Mesh.contact(h, sid) }, line.who.takeIf { line.bot },
            head = {
                Text((listOf(to) + line.after).joinToString(" · "), style = Type.caption, color = c.dim,
                    modifier = Modifier.clickable { line.at?.let { (h, sid) -> Meta.opener(h, sid) } ?: toast(notListed(line.host)) })
            }) {
            SelectionContainer { Prose(call.input.optString("text")) }
        }
        line.failure?.let {
            Text(it, style = Type.caption, color = c.error, modifier = Modifier.padding(start = 4.dp, top = 4.dp))
        }
        line.answer?.let { said ->
            val raised = c.raised.compositeOver(c.inside)
            Column(Modifier.padding(top = 6.dp).clip(RoundedCornerShape(Gap.bubbleRadius)).background(c.raised)
                .padding(horizontal = Gap.bubbleH, vertical = Gap.bubbleV), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (!line.whole) Text(Wording.MeshCard.saidSoFar, style = Type.body, color = c.fg.copy(alpha = 0.6f))
                SelectionContainer { Prose(said, under = raised) }
            }
        }
    }
}

/** Why a chat a message is to or from can't be opened: it isn't listed here (host: its, if it's known). */
fun notListed(host: String?) = if (host != null) Wording.MeshCard.notListedOn(host = host) else Wording.MeshCard.notListed
