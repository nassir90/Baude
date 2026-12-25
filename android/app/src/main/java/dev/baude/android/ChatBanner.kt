package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** What's in the way of a chat from outside it, said in a strip under its header while it is (Adw.Banner): its host
 * stopping or gone (Mesh.reach: while it's only away, a cloud and Reconnecting…, Away, instead), its host not having the chat any more, Claude Desktop writing the chat (Baude's
 * live_elsewhere), the subscription it runs on disabled on its host or exhausted (account_exhausted), claude retrying the
 * model's API. Nothing, and no room, when nothing is. */
@Composable
fun ChatBanner(chat: Chat, open: (String, String) -> Unit, subscriptions: () -> Unit = {}) {
    val c = LocalBaude.current
    Mesh.tick.value
    val at = chat.hostId
    var expired by remember { mutableStateOf(0) } // (a host's words as it stopped, said for a minute: drawn again then)
    val said = Stopping.said[at]
    LaunchedEffect(said) {
        if (said != null) {
            delay(Stopping.left(at))
            expired++
        }
    }
    expired
    val name = Mesh.label(at)
    val conn = Mesh.conn(at)
    val retry = chat.chrome.retrying.value
    val spent = subscriptionExhausted(chat)
    var reached by remember { mutableStateOf(0) } // (a limit's reset passing: drawn again then)
    LaunchedEffect(spent?.resets) {
        spent?.resets?.let { delay(maxOf(1L, ((it - System.currentTimeMillis() / 1000.0) * 1000).toLong() + 1000)); reached++ }
    }
    reached
    val stopping = Stopping.line(at)
    val dots = if (stopping == null && conn?.state == "up" && !chat.chrome.missing.value && retry != null) dotStep() else 0
    var button: Pair<String, () -> Unit>? = null
    val reach = Mesh.reach(at)
    val title: AnnotatedString? = when {
        stopping != null -> AnnotatedString(stopping)
        reach == "away" -> return Away()
        conn == null || conn.state != "up" -> AnnotatedString(if (conn?.state == "connecting") Wording.Hosts.looking(host = name)
            else conn?.why?.let { Wording.Hosts.downBecause(host = name, why = it) } ?: Wording.Hosts.down(host = name))
        chat.chrome.missing.value -> {
            button = Wording.ChatBanner.newChat to { newChatOn(chat, open, carry = true) }
            AnnotatedString(Wording.ChatBanner.missing(name = name))
        }
        Mesh.session(at, chat.sid)?.elsewhere == true -> AnnotatedString(Wording.ChatBanner.activeElsewhere)
        subscriptionOff(chat) || spent != null -> {
            button = Wording.Subscriptions.title to subscriptions
            val who = Mesh.session(at, chat.sid)?.account?.name ?: Wording.Subscriptions.cliDefault
            AnnotatedString(when {
                spent == null -> Wording.Subscriptions.disabledChat(name = who)
                spent.resets == null -> Wording.Subscriptions.exhaustedChatOpen(name = who)
                else -> Wording.Subscriptions.exhaustedChat(name = who, resets = resetsIn(spent.resets) ?: "")
            })
        }
        retry != null -> {
            val status = retry.opt("error_status")?.takeIf { !retry.isNull("error_status") && it.toString().isNotBlank() }
            val what = if (status != null) Wording.ChatBanner.apiStatus(status = status) else Wording.ChatBanner.apiSilent
            val attempt = retry.optInt("attempt", 0)
            val max = retry.optInt("max_retries", 0)
            val line = if (attempt > 0 && max > 0) Wording.ChatBanner.retryingAttempt(what = what, attempt = attempt, max = max)
                else Wording.ChatBanner.retrying(what = what)
            buildAnnotatedString {
                append(line)
                append(dotsLit(".", dots))
            }
        }
        else -> null
    }
    if (title == null) return
    Row(Modifier.fillMaxWidth().background(lerp(c.window, c.accentBg, 0.3f)).padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        androidx.compose.foundation.text.selection.SelectionContainer(Modifier.weight(1f)) {  // (an error, a path: copied)
            Text(title, style = Type.body, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
        }
        button?.let { (label, go) -> Button(label, onClick = go) }
    }
}

/** A host away for a moment (Mesh.reach): a link Android closed being made again. A cloud and Reconnecting…, quiet,
 * over the chat in place of its banner; what's written meanwhile waits in its queue. */
@Composable
fun Away(modifier: Modifier = Modifier) {
    val c = LocalBaude.current
    Row(modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally)) {
        androidx.compose.material3.Icon(Adwaita.WeatherOvercast, null, tint = c.dim,
            modifier = Modifier.size(16.dp.icon))
        Text(Wording.Hosts.reconnecting, style = Type.caption, color = c.dim, maxLines = 1)
    }
}

/** Whether the subscription a chat runs on is disabled on its host (its listing's account_disabled): its send button
 * off, its banner saying so. */
fun subscriptionOff(chat: Chat): Boolean = Mesh.session(chat.hostId, chat.sid)?.accountDisabled == true

/** The subscription a chat runs on exhausted on its host (its listing's account_exhausted, with account_resets while
 * that's ahead), as when it resets (null where not known); null where it isn't. */
class Exhausted(val resets: Double?)

fun subscriptionExhausted(chat: Chat): Exhausted? {
    val s = Mesh.session(chat.hostId, chat.sid)
    if (s?.accountExhausted != true) return null
    val at = s.accountResets?.toDouble() ?: return Exhausted(null)
    return if (at > System.currentTimeMillis() / 1000.0) Exhausted(at) else null
}
