package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/** An Inbox answer as its asker's told it (inbox.answer_said: a <baude-inbox> block), parsed (inboxreply.parse). */
data class InboxReply(val title: String, val task: String?, val by: String?, val pressed: String?,
                      val fields: List<Pair<String, String>>, val wrote: String?, val ask: String?,
                      val dismissed: Boolean = false)

private val BLOCK = Regex("""\A\s*<baude-inbox\b([^>]*)>(.*?)</baude-inbox>\s*\z""", RegexOption.DOT_MATCHES_ALL)
private val ATTR = Regex("""([\w-]+)="([^"]*)"""")
private val PART = Regex("""<(pressed|field|wrote|ask|dismissed)\b([^>]*)>(.*?)</\1>""", RegexOption.DOT_MATCHES_ALL)

private fun unescape(s: String) = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
    .replace("&#x27;", "'").replace("&#39;", "'").replace("&amp;", "&")

/** A <baude-inbox> block's parts, or null: not one. */
fun inboxReply(text: String): InboxReply? {
    val m = BLOCK.find(text) ?: return null
    val attrs = ATTR.findAll(m.groupValues[1]).associate { it.groupValues[1] to unescape(it.groupValues[2]) }
    var pressed: String? = null
    var wrote: String? = null
    var ask: String? = null
    var dismissed = false
    val fields = ArrayList<Pair<String, String>>()
    for (p in PART.findAll(m.groupValues[2])) {
        val a = ATTR.findAll(p.groupValues[2]).associate { it.groupValues[1] to unescape(it.groupValues[2]) }
        val body = unescape(p.groupValues[3].trim('\n'))
        when (p.groupValues[1]) {
            "pressed" -> pressed = body
            "field" -> fields.add((a["label"] ?: a["name"].orEmpty()) to body)
            "wrote" -> wrote = body
            "dismissed" -> dismissed = true
            else -> ask = body
        }
    }
    return InboxReply(attrs["title"].orEmpty(), attrs["task"], attrs["by"], pressed, fields, wrote, ask, dismissed)
}

/** The card it's drawn as in its chat (inboxreply.card): its title (from a task, its name over it), the button
 * pressed and the form's values, or the person's words; the ask itself, if it came, folded under The ask. */
@Composable
fun InboxReplyCard(r: InboxReply, under: Color) {
    val c = LocalBaude.current
    var open by remember(r) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        r.task?.let { Text(Wording.InboxReply.task(task = it), style = Type.caption, color = c.dim) }
        Text(r.title, style = Type.bold, color = c.fg)
        r.pressed?.let { p ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(Wording.InboxReply.pressed, style = Type.body, color = c.dim)
                Text(p, style = Type.bold, color = c.fg, modifier = Modifier.clip(RoundedCornerShape(8.dp))
                    .background(c.fg.copy(alpha = 0.1f)).padding(horizontal = 10.dp, vertical = 3.dp))
                r.by?.let { Text(Wording.InboxReply.by(bot = it), style = Type.body, color = c.dim) }
            }
        }
        for ((name, value) in r.fields) Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(name, style = Type.body, color = c.dim)
            Text(value, style = Type.body, color = c.fg)
        }
        r.wrote?.let { Prose(it, under = under) }
        if (r.dismissed) Text(Wording.InboxReply.dismissed, style = Type.body, color = c.dim)
        r.ask?.let { a ->
            Text((if (open) "▾ " else "▸ ") + Wording.InboxReply.theAsk, style = Type.body, color = c.dim,
                modifier = Modifier.clickable { open = !open }.padding(vertical = 2.dp))
            if (open) Prose(a, under = under)
        }
    }
}
