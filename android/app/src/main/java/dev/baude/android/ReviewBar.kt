package dev.baude.android

import android.os.SystemClock

import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** A change count or status alongside the actions for it. */
@Composable
fun ReviewBarRow(text: String, modifier: Modifier = Modifier, color: Color = LocalBaude.current.fg,
                 actions: @Composable RowScope.() -> Unit) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        Text(text, style = Type.caption, color = color, modifier = Modifier.weight(1f), maxLines = 1,
            overflow = TextOverflow.Ellipsis)
        actions()
    }
}

@Composable
fun DocsReviewBar(n: Int, index: Int, status: String?, enabled: Boolean, target: Any?,
                  step: (Int) -> Unit, decide: (Boolean, Boolean) -> Unit) {
    if (n == 0) return
    val c = LocalBaude.current
    var holding by remember(target) { mutableStateOf<Boolean?>(null) }
    val text = when (holding) {
        true -> Wording.BotMemory.acceptHolding(n = n)
        false -> Wording.BotMemory.rejectHolding(n = n)
        null -> status ?: Wording.BotMemory.changesPosition(n = n, index = index + 1)
    }
    BoxWithConstraints(Modifier.fillMaxWidth().background(c.fg.copy(alpha = Tokens.light.diff.dockAlpha.toFloat()))
        .padding(start = 12.dp, end = 6.dp, top = 4.dp, bottom = 6.dp)) {
        val narrow = maxWidth < 345.dp
        val actions: @Composable () -> Unit = {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                HoldDecision(true, enabled, target, { holding = if (it) true else null }) { decide(true, it) }
                HoldDecision(false, enabled, target, { holding = if (it) false else null }) { decide(false, it) }
            }
        }
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            ReviewBarRow(text, Modifier.fillMaxWidth(), c.fg.copy(alpha = c.fg.alpha * 0.75f)) {
                val canStep = enabled && n > 1
                IconButton(Adwaita.GoUp, Wording.BotMemory.previousChange, canStep,
                    tip = Wording.BotMemory.previousChange.takeIf { canStep }) { step(-1) }
                IconButton(Adwaita.GoDown, Wording.BotMemory.nextChange, canStep,
                    tip = Wording.BotMemory.nextChange.takeIf { canStep }) { step(1) }
                if (!narrow) actions()
            }
            if (narrow) actions()
        }
    }
}

@Composable
private fun HoldDecision(accept: Boolean, enabled: Boolean, target: Any?, holding: (Boolean) -> Unit,
                         decide: (Boolean) -> Unit) {
    val c = LocalBaude.current
    val action by rememberUpdatedState(decide)
    val onHold by rememberUpdatedState(holding)
    var fill by remember(target) { mutableFloatStateOf(0f) }
    val text = if (accept) Wording.BotMemory.accept else Wording.BotMemory.reject
    val tap = if (accept) Wording.BotMemory.acceptVisible else Wording.BotMemory.rejectVisible
    val all = if (accept) Wording.BotMemory.acceptAll else Wording.BotMemory.rejectAll
    val gesture = if (!enabled) Modifier else Modifier.pointerInput(target) {
        detectTapGestures(onPress = {
            coroutineScope {
                var completed = false
                val timer = launch {
                    val start = SystemClock.uptimeMillis()
                    while (fill < 1f) {
                        delay(16)
                        fill = ((SystemClock.uptimeMillis() - start).toFloat() / Tokens.light.diff.holdMs).coerceIn(0f, 1f)
                        if (fill > 0.14f) onHold(true)
                    }
                    completed = true
                    action(true)
                }
                try {
                    if (tryAwaitRelease() && !completed) action(false)
                } finally {
                    timer.cancel()
                    fill = 0f
                    onHold(false)
                }
            }
        })
    }.onKeyEvent { event ->
        if (event.type == KeyEventType.KeyUp && (event.key == Key.Enter || event.key == Key.Spacebar)) {
            action(false)
            true
        } else false
    }.focusable().semantics(mergeDescendants = true) {
        role = Role.Button
        contentDescription = text
        onClick(tap) { action(false); true }
        customActions = listOf(CustomAccessibilityAction(all) { action(true); true })
    }
    Box(Modifier.clip(RoundedCornerShape(8.dp)).background(c.accentBg.copy(alpha = if (enabled) 1f else 0.4f))
        .drawBehind {
            if (fill > 0) drawRect(Color.White.copy(alpha = 0.32f), size = Size(size.width * fill, size.height))
        }.then(gesture).padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(text, style = Type.bold, color = c.accentFg)
    }
}
