package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** How long ↵ was held, as the desktop's held Space is read (schema/tokens dictation.hold, shared with
 * voice/src/dictation.rs), each time dictation.hold.touch-scale times the keyboard's: let go before Dictate's it
 * sends; after, the hold's chip says what letting go does, growing out of the button. */
internal enum class Hold(val label: String) {
    Tap(""), Dictate(Wording.Speech.dictate), Call(Wording.Speech.call), Configure(Wording.Speech.configure);

    companion object {
        // (the desktop's times, the keyboard's, scaled for a finger: dictation.hold.touch-scale)
        private const val SCALE = Tokens.Dictation.Hold.touchScale.toLong()
        const val DICTATE = Tokens.Dictation.Hold.dictateMs * SCALE
        const val CALL = Tokens.Dictation.Hold.callMs * SCALE
        const val CONFIGURE = Tokens.Dictation.Hold.configureMs * SCALE

        fun of(ms: Long) = when {
            ms >= CONFIGURE -> Configure
            ms >= CALL -> Call
            ms >= DICTATE -> Dictate
            else -> Tap
        }

        /** The chip's fill across the tier held: how near letting go is to the next. */
        fun fill(ms: Long) = when (of(ms)) {
            Dictate -> (ms - DICTATE).toFloat() / (CALL - DICTATE)
            Call -> (ms - CALL).toFloat() / (CONFIGURE - CALL)
            else -> 0f
        }

        /** The chip's opening, eased over its first 170 ms (smoothstep, as GPUI's). */
        fun expansion(ms: Long): Float {
            val t = ((ms - DICTATE).coerceAtLeast(0).toFloat() / 170f).coerceAtMost(1f)
            return t * t * (3 - 2 * t)
        }
    }
}

/** The tap action may change between Send, Stop and a call. Holding any of
 * them always offers dictation and configuration, even with an empty draft. */
@Composable
internal fun HoldSend(
    input: VoiceInput,
    enabled: Boolean,
    tint: Color,
    fill: Color,
    canCall: Boolean = false,
    pressed: () -> Unit = {},
    label: String = Wording.Common.send,
    icon: androidx.compose.ui.graphics.vector.ImageVector = Adwaita.Return,
    tap: () -> Unit = { input.submit() },
) {
    val click by androidx.compose.runtime.rememberUpdatedState(tap)
    val onPress by androidx.compose.runtime.rememberUpdatedState(pressed)
    val taps by androidx.compose.runtime.rememberUpdatedState(enabled)
    val calls by androidx.compose.runtime.rememberUpdatedState(canCall)
    fun tierOf(ms: Long) = Hold.of(ms).let { if (it == Hold.Call && !calls) Hold.Configure else it }
    val c = LocalBaude.current
    var held by remember { mutableLongStateOf(-1L) }
    val scope = rememberCoroutineScope()
    val tier = if (held >= 0) tierOf(held) else Hold.Tap
    val open = if (held >= 0) Hold.expansion(held) else 0f
    val ink = c.dim
    val ground = if (open > 0f) c.dim.copy(alpha = 0.14f) else fill
    Box(Modifier.height(Gap.composerButton).width(Gap.composerButton + 80.dp * open)
        .clip(RoundedCornerShape(8.dp)).background(ground)
        .alpha(if (enabled || open > 0f) 1f else 0.4f)
        .semantics {
            contentDescription = label
            onClick(label) { if (enabled) click(); enabled }
            onLongClick(Wording.Speech.options) { input.request(Hold.Configure); true }
            customActions = listOf(androidx.compose.ui.semantics.CustomAccessibilityAction(Wording.Speech.dictate) {
                input.request(Hold.Dictate); true
            })
        }
        .pointerInput(input) {
            awaitEachGesture {
                val down = awaitFirstDown()
                val from = android.os.SystemClock.uptimeMillis()
                onPress()
                held = 0
                val ticker = scope.launch { while (isActive) { held = android.os.SystemClock.uptimeMillis() - from; delay(16) } }
                val up = try {
                    // (the finger followed wherever it goes: the keyboard closing or opening mid-hold moves the box
                    // out from under it, and letting go still does what the chip said, never nothing or what's
                    // slid there instead)
                    var last: androidx.compose.ui.input.pointer.PointerInputChange? = null
                    while (true) {
                        val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                        // (let go; or taken away by the system, told as an up already used: nothing's asked for then)
                        if (!change.pressed) { last = change.takeUnless { it.isConsumed }; break }
                    }
                    last
                } finally { // (the gesture cancelled too, its keys changed mid-hold: the chip shut)
                    ticker.cancel()
                    held = -1
                }
                val was = tierOf(android.os.SystemClock.uptimeMillis() - from)
                if (up == null) return@awaitEachGesture
                if (was == Hold.Tap) { if (taps) click() } else input.request(was)
            }
        }, contentAlignment = Alignment.Center) {
        if (open == 0f) Icon(icon, null, tint = tint, modifier = Modifier.size(18.dp.icon))
        else {
            Box(Modifier.fillMaxHeight().fillMaxWidth(Hold.fill(held.coerceAtLeast(0)))
                .align(Alignment.CenterStart).background(Color.White.copy(alpha = 0.32f)))
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp * open)) {
                Icon(Adwaita.AudioInputMicrophone, null, tint = ink, modifier = Modifier.size(18.dp.icon))
                Text(tier.label, style = Type.caption, color = ink, maxLines = 1,
                    modifier = Modifier.alpha(open))
            }
        }
    }
}

/** The dictation's microphone, where the box's own button is at rest, as the desktop's: dim till it's open, then in the
 * accent. A tap turns it off and keeps the draft; held, it's paused, and a tap goes on. */
@Composable
internal fun DictatingMic(d: Dictation) {
    val c = LocalBaude.current
    val ink = if (d.receiving) c.accent else c.dim
    BoxButton(Adwaita.AudioInputMicrophone, if (d.paused) Wording.Speech.resume else Wording.Speech.stop,
        ink, (if (d.receiving) c.accentBg else c.dim).copy(alpha = 0.14f),
        hold = if (d.paused) Wording.Speech.stop to { d.stop() } else Wording.Speech.pause to { d.togglePause() }) {
        if (d.paused) d.togglePause() else d.stop()
    }
}

/** One of a box's square buttons, with something else on holding it. */
@Composable
internal fun BoxButton(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, ink: Color, fill: Color,
                       enabled: Boolean = true, hold: Pair<String, () -> Unit>? = null, tap: () -> Unit) {
    val click by androidx.compose.runtime.rememberUpdatedState(tap)
    val held by androidx.compose.runtime.rememberUpdatedState(hold)
    Box(Modifier.size(Gap.composerButton).clip(RoundedCornerShape(8.dp)).background(fill).alpha(if (enabled) 1f else 0.4f)
        .semantics {
            contentDescription = label
            onClick(label) { if (enabled) click(); enabled }
            hold?.let { (name, _) -> onLongClick(name) { if (enabled) held?.second?.invoke(); enabled } }
        }
        .pointerInput(enabled, hold == null) {
            if (enabled) detectTapGestures(onTap = { click() }, onLongPress = if (hold == null) null else { _ -> held?.second?.invoke() })
        }, contentAlignment = Alignment.Center) {
        Icon(icon, null, tint = ink, modifier = Modifier.size(18.dp.icon))
    }
}

/** A box's buttons, always [places] wide to the text beside them, whatever voice is doing: a held key's chip opens over
 * the text's end, never moving it (BaudeInternal#806). spill: how far over it, in px. */
@Composable
internal fun BoxButtons(places: Int, spill: (Int) -> Unit, content: @Composable () -> Unit) {
    val density = androidx.compose.ui.platform.LocalDensity.current
    val room = Gap.composerButton * places + 4.dp * (places - 1)
    Box(Modifier.width(room).height(Gap.composerButton), contentAlignment = Alignment.CenterEnd) {
        Row(Modifier.wrapContentWidth(Alignment.End, unbounded = true)
            .onSizeChanged { spill((it.width - with(density) { room.roundToPx() }).coerceAtLeast(0)) },
            horizontalArrangement = Arrangement.spacedBy(4.dp)) { content() }
    }
}

/** The text beside [BoxButtons], its lines not drawn where a held key's chip is over them: the last two, which a
 * button's as tall as, or with the button centred on them, all. */
internal fun Modifier.under(spill: () -> Int, line: androidx.compose.ui.unit.Dp? = null) = drawWithContent {
    val over = spill()
    if (over == 0) return@drawWithContent drawContent()
    val top = if (line == null) 0f else {
        val pad = (Gap.composerButton - line).coerceAtLeast(0.dp) / 2
        val lines = kotlin.math.ceil((Gap.composerButton - pad) / line)
        size.height - (pad + line * lines).toPx()
    }
    // (the gap between the buttons and the text, kept beside the chip too)
    clipRect(size.width - over, top, size.width + 4.dp.toPx(), size.height, androidx.compose.ui.graphics.ClipOp.Difference) {
        this@drawWithContent.drawContent()
    }
}
