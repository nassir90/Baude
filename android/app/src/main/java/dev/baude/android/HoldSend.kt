package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.clickable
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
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
    Tap(""), Dictate("Dictate"), Call("Call"), Configure("Configure");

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
    input.active?.let { return DictatingChip(it) }
    val click by androidx.compose.runtime.rememberUpdatedState(tap)
    val onPress by androidx.compose.runtime.rememberUpdatedState(pressed)
    fun tierOf(ms: Long) = Hold.of(ms).let { if (it == Hold.Call && !canCall) Hold.Configure else it }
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
            onLongClick("Voice options") { input.request(Hold.Configure); true }
            customActions = listOf(androidx.compose.ui.semantics.CustomAccessibilityAction("Dictate") {
                input.request(Hold.Dictate); true
            })
        }
        .pointerInput(input, enabled, canCall) {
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
                        if (!change.pressed) { last = change; break }
                    }
                    last
                } finally { // (the gesture cancelled too, its keys changed mid-hold: the chip shut)
                    ticker.cancel()
                    held = -1
                }
                val was = tierOf(android.os.SystemClock.uptimeMillis() - from)
                if (up == null) return@awaitEachGesture
                if (was == Hold.Tap) { if (enabled) click() } else input.request(was)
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

/** Capture, automatic sending and explicit sending are independent actions. */
@Composable
internal fun DictatingChip(d: Dictation, draftOnly: Boolean = false) {
    val c = LocalBaude.current
    Row(Modifier.height(Gap.composerButton).clip(RoundedCornerShape(8.dp)).background(c.accentBg.copy(alpha = 0.14f)),
        verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.fillMaxHeight().clickable(onClickLabel = if (d.paused) "Resume dictation" else "Pause dictation") {
            d.togglePause()
        }.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            Icon(if (d.paused) Adwaita.MediaPlaybackStart else Adwaita.AudioInputMicrophone,
                null, tint = c.accentBg, modifier = Modifier.size(18.dp.icon))
            Text(if (d.paused) "Resume" else "Pause", style = Type.caption, color = c.accentBg, maxLines = 1)
        }
        if (!draftOnly) {
            Text("Auto", style = Type.caption, color = if (d.auto) c.accentFg else c.accentBg, maxLines = 1,
                modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(if (d.auto) c.accentBg else c.accentBg.copy(alpha = 0.14f))
                    .clickable { d.toggleAuto() }.padding(horizontal = 6.dp, vertical = 3.dp))
            Box(Modifier.size(Gap.composerButton)
                .semantics {
                    contentDescription = Wording.Common.send
                    onClick(Wording.Common.send) { d.submit(); true }
                    onLongClick("Send now") { d.submit(true); true }
                }
                .pointerInput(d) { detectTapGestures(onTap = { d.submit() }, onLongPress = { d.submit(true) }) },
                contentAlignment = Alignment.Center) {
                Icon(Adwaita.Return, null, tint = c.accentBg, modifier = Modifier.size(18.dp.icon))
            }
        }
        Box(Modifier.size(Gap.composerButton).clickable { d.cancel() }, contentAlignment = Alignment.Center) {
            Icon(Adwaita.WindowClose, "Stop dictating", tint = c.accentBg, modifier = Modifier.size(14.dp.icon))
        }
    }
}
