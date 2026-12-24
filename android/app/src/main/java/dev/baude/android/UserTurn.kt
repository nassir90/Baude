package dev.baude.android

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.ui.text.drawText
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.composed
import androidx.compose.ui.layout.AlignmentLine
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.Measured
import androidx.compose.ui.text.rememberTextMeasurer
import kotlin.math.roundToInt
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject

internal val thumbnails = PictureCache("chat.thumbnails", 8 * 1024 * 1024) // (by pictureKey, or a picked file's own)

/** What a message's revert needs of the chat's page: whether its button's shown, its showing or hiding, and what it does. */
class RevertOffer(val revealed: Boolean, val show: (Boolean) -> Unit, val onRevert: () -> Unit)

/** A revert asked for and not made: the message it takes back, and what was in the box before. */
class Reverting(val uuid: String, val draft: String) {
    var asked by androidx.compose.runtime.mutableStateOf(false) // (sent, claude's answer not in yet)
}

/** Markdown text shared by a person's chat and Inbox bubbles. */
@Composable
internal fun MessageBubbleMarkdown(text: String, under: androidx.compose.ui.graphics.Color) {
    SelectionContainer { MarkdownView(text, under = under) }
}

/** A message of yours as Baude draws it (.user-bubble): a bubble at the right, its files in a row over its text, which
 * is markdown, and the revert button beside it, level with its last line, shown by a tap on the message (or a long
 * press, which starts selecting its text too) and hidden by another tap. */
@Composable
fun UserTurn(line: Line, revert: RevertOffer?, unacked: Boolean = false) {
    val c = LocalBaude.current
    val level = rememberLastLine()
    Row(Modifier.fillMaxWidth().then(if (revert == null) Modifier else Modifier.revealOnTouch(revert.revealed, revert.show)),
        horizontalArrangement = Arrangement.End) {
        RevertButton(revert, Modifier.alignBy(level.buttons))
        Spacer(Modifier.width(6.dp))
        Column(Modifier.alignBy(level.bubble).weight(1f, fill = false).alpha(if (unacked) 0.55f else 1f)
            .clip(RoundedCornerShape(Gap.bubbleRadius))
            .background(c.bubble).padding(horizontal = Gap.bubbleH, vertical = Gap.bubbleV), horizontalAlignment = Alignment.End,
            verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (line.files.isNotEmpty()) Attachments(line.files, line.uuid)
            if (line.text.isNotBlank()) MessageBubbleMarkdown(line.text, c.bubble.compositeOver(c.inside))
        }
    }
}

/** A tap on a message (watched, not taken: what's in it that's tapped, a link or a picture, takes its own) shows its
 * buttons, or hides them if they're shown; a long press shows them (and still starts selecting its text). */
fun Modifier.revealOnTouch(shown: Boolean, show: (Boolean) -> Unit): Modifier = composed {
    val slop = LocalViewConfiguration.current.touchSlop
    val hold = LocalViewConfiguration.current.longPressTimeoutMillis
    val now by androidx.compose.runtime.rememberUpdatedState(shown)
    val showing by androidx.compose.runtime.rememberUpdatedState(show)
    pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            var up: androidx.compose.ui.input.pointer.PointerInputChange? = null
            val held = withTimeoutOrNull(hold) {
                while (true) {
                    val e = awaitPointerEvent(PointerEventPass.Final)
                    val ch = e.changes.firstOrNull { it.id == down.id } ?: break
                    if ((ch.position - down.position).getDistance() > slop) break
                    if (!ch.pressed) {
                        up = ch
                        break
                    }
                }
            } == null
            if (held) showing(true)
            else if (up?.isConsumed == false) showing(!now)
        }
    }
}

/** Where a message's buttons sit beside its bubble, as Baude's (UserTurn.show_revert): their middle level with the
 * middle of the bubble's last line of text, whatever that line is and however big the phone's text is; with no text,
 * a line's middle over the bubble's foot. bubble and buttons: what each is aligned in its row by. */
class LastLine(private val middle: Int, private val foot: Int) {
    val bubble = { m: Measured ->
        val base = m[LastBaseline]
        if (base == AlignmentLine.Unspecified) m.measuredHeight - foot else base - middle
    }
    val buttons = { m: Measured -> m.measuredHeight / 2 }
}

/** LastLine as the phone's text is now: a line's middle measured above its baseline, from the body font's own ascent
 * and descent (Pango's line, which Baude's centred on). */
@Composable
fun rememberLastLine(): LastLine {
    val density = LocalDensity.current
    val measure = rememberTextMeasurer()
    return remember(density, measure) {
        val one = measure.measure("Ag", Type.body.copy(lineHeight = TextUnit.Unspecified))
        val foot = with(density) { (Gap.bubbleV + Tokens.Font.bodyLine.toDp() / 2).roundToPx() }
        LastLine((one.firstBaseline - one.size.height / 2f).roundToInt(), foot)
    }
}

/** The revert button (.revert-turn): a round flat button, faded in when the message is tapped; its slot's kept. */
@Composable
private fun RevertButton(revert: RevertOffer?, modifier: Modifier) {
    val c = LocalBaude.current
    val shown = revert?.revealed == true
    val alpha = animateFloatAsState(if (shown) 1f else 0f, tween(150, easing = FastOutSlowInEasing), label = "revert").value
    Box(modifier.size(24.dp).alpha(alpha).clip(CircleShape)
        .then(if (shown) Modifier.clickable { revert?.onRevert?.invoke() } else Modifier), contentAlignment = Alignment.Center) {
        Icon(Adwaita.ViewRefresh, Wording.ChatTurns.revert, tint = c.fg.copy(alpha = c.fg.alpha * 0.6f), modifier = Modifier.size(12.dp.icon))
    }
}

/** A message's pictures and files in a row (.attach-thumb, .attach-chip): a picture a 96 square, cropped; a file a chip. */
@Composable
internal fun Attachments(files: List<Sent>, uuid: String?,
                         state: androidx.compose.foundation.lazy.LazyListState = androidx.compose.foundation.lazy.rememberLazyListState(),
                         read: suspend (HeldPicture) -> ByteArray? = HeldPicture::bytes) {
    val c = LocalBaude.current
    val density = LocalDensity.current
    val height = if (files.any { it.kind == "image" }) Tokens.Markdown.thumb else null
    PictureStrip(files.size, 6.dp, state, height) { index, visible ->
        val f = files[index]
        if (f.kind == "image") {
            val result = f.picture?.let {
                drawnTile(thumbnails, it.key, with(density) { Tokens.Markdown.thumb.roundToPx() }, ::minOf, visible) { read(it) }
            }
            val tile = Modifier.size(Tokens.Markdown.thumb).clip(RoundedCornerShape(6.dp))
            val bitmap = result?.picture
            if (bitmap != null) ImageTouch("you:$uuid:$index", visible = visible) {
                Image(bitmap, f.name, tile, contentScale = ContentScale.Crop)
            } else Box(tile.background(c.raised), contentAlignment = Alignment.Center) {
                // Draw captions without a text baseline. Revert aligns to the picture's foot.
                val pending = result == null && f.picture != null
                val caption = if (pending) "…" else f.name.takeUnless { it == "image" }
                if (!pending) Icon(Adwaita.ImageXGeneric, Wording.Inbox.noPicture, tint = c.dim,
                    modifier = Modifier.padding(bottom = if (caption == null) 0.dp else 16.dp).size(24.dp))
                if (caption != null) {
                    val measure = rememberTextMeasurer()
                    val style = Type.caption
                    androidx.compose.foundation.Canvas(Modifier.size(Tokens.Markdown.thumb)) {
                        val label = measure.measure(caption, style, maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.MiddleEllipsis,
                            constraints = androidx.compose.ui.unit.Constraints(maxWidth = size.width.toInt()))
                        drawText(label, c.dim, topLeft = androidx.compose.ui.geometry.Offset(
                            center.x - label.size.width / 2f, center.y - label.size.height / 2f + if (pending) 0f else 16.dp.toPx()))
                    }
                }
            }
        } else Row(Modifier.clip(RoundedCornerShape(Gap.cardRadius)).background(c.raised)
            .padding(start = 4.dp, top = 2.dp, end = 2.dp, bottom = 2.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Icon(if (f.mime == "application/pdf") Adwaita.XOfficeDocument else Adwaita.TextXGeneric, null, tint = c.fg,
                modifier = Modifier.size(16.dp.icon))
            Text(if (f.name.length > 22) f.name.take(10) + "…" + f.name.takeLast(11) else f.name, style = Type.body, color = c.fg,
                maxLines = 1)
        }
    }
}

/** A revert made (the box's text and files go once claude has rewound to before the message): rewind_conversation to
 * its host's claude, interrupting a turn that's running; once it says it has, the message and all after it are
 * gone from the chat and what's written is sent. Why not, if it won't (done(false); the revert stays asked). */
fun commitRevert(chat: Chat, r: Reverting, text: String, files: List<Picked>, done: (Boolean) -> Unit) {
    val uuid = r.uuid
    r.asked = true
    val request = JSONObject().put("subtype", "rewind_conversation").put("target_message_uuid", uuid)
        .put("interrupt_if_running", true)
    controlAnswer(chat.hostId, chat.sid, request) { response, why ->
        if (chat.reverting !== r) return@controlAnswer // (no longer pending: its answer does nothing)
        r.asked = false
        if (why != null || response?.optBoolean("rewound") != true) {
            val other = response?.keys()?.asSequence()?.filter { it != "rewound" }?.mapNotNull { response.opt(it) as? String }?.firstOrNull()
            chat.said.value = Wording.ChatTurns.couldntRevert(why = why ?: other ?: Wording.ChatHeader.agentDeclined)
            done(false)
            return@controlAnswer
        }
        val i = chat.lines.indexOfFirst { it.kind == "you" && it.uuid == uuid }
        if (i >= 0) {
            while (chat.lines.size > i) chat.lines.removeAt(chat.lines.size - 1)
            chat.ends.values.removeAll { it > i }
        }
        chat.reverting = null
        chat.files.clear()
        chat.clearBox.value = true
        done(true)
        var waited = 0
        fun whenIdle() {
            if (Mesh.session(chat.hostId, chat.sid)?.state != "working" || waited >= 3000) chat.send(text, files)
            else {
                waited += 250
                Mesh.later(250) { whenIdle() }
            }
        }
        whenIdle()
    }
}
