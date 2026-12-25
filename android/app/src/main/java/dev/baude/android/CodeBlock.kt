package dev.baude.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** How tall a code block may be before it scrolls inside itself: two thirds of the chat's visible height, 160 at
 * least (CodeBlock.set_max_height). The chat's page sets it. */
object CodeBlocks {
    var maxHeight by mutableStateOf(600.dp)

    fun forChat(visible: Dp): Dp = maxOf(Tokens.Markdown.codeMin, visible * Tokens.Markdown.codeHeight.toFloat())
}

/** An edit's hunk as CodeBlock's diff lines: what it replaced, then what it put in. */
fun diffBlock(old: String, new: String): List<Pair<String, String>> =
    (splitLines(old).map { "del" to it } + splitLines(new).map { "add" to it }).ifEmpty { listOf("ctx" to "") }


internal typealias Spans = List<Triple<Int, Int, Tok>>

private val styledCache = android.util.LruCache<List<Any?>, AnnotatedString>(1024)
    .also { c -> MemorySnap.hold("code.styled") { MemorySnap.Held(c.size().toLong()) } }

/** A text's coloured string, made once for the text, its spans and the colours (a block scrolled back in isn't made again). */
internal fun styled(text: String, spans: List<Triple<Int, Int, Tok>>, c: BaudeColors, dark: Boolean): AnnotatedString {
    val key = listOf(text, spans.size, spans.firstOrNull(), spans.lastOrNull(), dark, c.fg)
    return styledCache.get(key) ?: highlighted(text, spans, c, dark).also { styledCache.put(key, it) }
}

private val spansCache = android.util.LruCache<List<Any?>, List<Spans>>(128)

/** The spans to colour a block by: for plain code one list; for a diff one for each of its lines. */
internal fun colour(code: String, syntax: String?, path: String, numbered: Boolean, diff: List<Pair<String, String>>?): List<Spans> {
    if (diff == null) return listOf(if (numbered) numberedSpans(code, path) else codeSpans(code, path, syntax.orEmpty()))
    val out = MutableList<Spans>(diff.size) { emptyList() }
    for (kind in listOf("del", "add", "ctx")) {
        val at = diff.indices.filter { diff[it].first == kind }
        if (at.isEmpty()) continue
        val text = at.joinToString("\n") { diff[it].second }
        val per = lineSpans(text, codeSpans(text, path, syntax.orEmpty()))
        at.forEachIndexed { k, i -> out[i] = per.getOrElse(k) { emptyList() } }
    }
    return out
}

/** A code block as Baude's chat draws it: a raised panel, its code highlighted (syntax: a language's name; else
 * path's file type), a corner over its first line with its language and a copy button, scrolling sideways (wrap:
 * wrapped instead) and, past CodeBlocks.maxHeight, inside itself. numbered: a Read's output. diff: an edit's lines
 * (diffBlock), each on its red or green. under: what the panel sits on. */
@Composable
fun CodeBlock(code: String, lang: String = "", syntax: String? = lang.ifBlank { null }, path: String = "",
              numbered: Boolean = false, diff: List<Pair<String, String>>? = null, wrap: Boolean = Settings.codeWrap.value,
              under: Color = LocalBaude.current.inside) {
    val c = LocalBaude.current
    val dark = c.inside.luminance() < 0.5f
    val panel = c.raised.compositeOver(under)
    val key = listOf(code, syntax, path, numbered, diff)
    var spans by remember { mutableStateOf(spansCache.get(key) ?: if (code.length <= 4000)
        colour(code, syntax, path, numbered, diff).also { spansCache.put(key, it) } else emptyList()) }
    var doneFor by remember { mutableStateOf<Any?>(if (spansCache.get(key) != null) key else null) }
    LaunchedEffect(key) { // (a block that grows keeps its colours till new ones are made, a moment after it's still)
        if (doneFor == key) return@LaunchedEffect
        if (spans.isNotEmpty()) delay(150L + minOf(code.length, 20_000) / 40)
        spans = withContext(Dispatchers.Default) { colour(code, syntax, path, numbered, diff) }
        spansCache.put(key, spans)
        doneFor = key
    }
    val ctx = LocalContext.current
    val shape = RoundedCornerShape(Gap.codeRadius)
    var corner by remember { mutableStateOf(0) } // (the corner's width, px: wrapped text kept clear of it)
    BoxWithConstraints(Modifier.fillMaxWidth().clip(shape).background(panel)) {
        val viewport = maxWidth
        Box(Modifier.heightIn(max = CodeBlocks.maxHeight).verticalScroll(rememberScrollState())) {
            if (diff != null) {
                Column(Modifier.then(if (wrap) Modifier.fillMaxWidth() else Modifier.horizontalScroll(rememberScrollState()))
                    .padding(vertical = 6.dp)) {
                    Column(Modifier.then(if (wrap) Modifier.fillMaxWidth() else Modifier.defaultMinSize(minWidth = viewport)
                        .width(IntrinsicSize.Max))) {
                        diff.forEachIndexed { i, (kind, line) ->
                            val back = when (kind) {
                                "del" -> if (dark) Tokens.dark.diff.removedLine else Tokens.light.diff.removedLine
                                "add" -> if (dark) Tokens.dark.diff.addedLine else Tokens.light.diff.addedLine
                                else -> Color.Transparent
                            }
                            val lineSpans = spans.getOrElse(i) { emptyList() }
                            Found(styled(line, lineSpans, c, dark)) { shown, spot, laid ->
                                Text(shown, style = Type.mono, color = c.fg, softWrap = wrap, onTextLayout = laid,
                                    modifier = Modifier.fillMaxWidth().background(back).padding(horizontal = 8.dp).then(spot))
                            }
                        }
                    }
                }
            } else {
                val main = spans.firstOrNull().orEmpty()
                val text: AnnotatedString = styled(code, main, c, dark)
                // (wrapped, or one line only: kept clear of the corner, its copy button never over the code: #656)
                val single = !code.trimEnd('\n').contains('\n')
                val cornerDp = with(androidx.compose.ui.platform.LocalDensity.current) { corner.toDp() }
                val end = if (wrap) cornerDp else 8.dp
                // (one line scrolling sideways: its scroller stops short of the corner, so the line never runs under it)
                val clear = if (single && !wrap) Modifier.padding(end = cornerDp) else Modifier
                Found(text) { shown, spot, laid ->
                    Text(shown, style = Type.mono, color = c.fg, softWrap = wrap, onTextLayout = laid,
                        modifier = Modifier.then(if (wrap) Modifier.fillMaxWidth() else clear.horizontalScroll(rememberScrollState()))
                            .padding(start = 8.dp, end = maxOf(end, 8.dp), top = 6.dp, bottom = 6.dp).then(spot))
                }
            }
        }
        val tag = syntax.orEmpty().ifBlank { lang }
        Row(Modifier.align(Alignment.TopEnd).clip(RoundedCornerShape(topEnd = Gap.codeRadius))
            .height(IntrinsicSize.Min).onSizeChanged { corner = it.width }) {
            Box(Modifier.width(Tokens.Markdown.cornerFeather).fillMaxHeight()
                .background(Brush.horizontalGradient(listOf(panel.copy(alpha = 0f), panel))))
            Row(Modifier.background(panel).padding(start = 4.dp, end = 4.dp, top = 3.dp, bottom = 3.dp),
                verticalAlignment = Alignment.CenterVertically) {
                if (tag.isNotBlank()) {
                    Text(tag, style = Type.body, color = c.fg.copy(alpha = c.fg.alpha * Tokens.Markdown.codeTagOpacity.toFloat()),
                        fontSize = Type.body.fontSize * Tokens.Markdown.codeTag.toFloat())
                    Box(Modifier.width(4.dp))
                }
                Box(Modifier.size(Tokens.Markdown.codeCopy).clip(RoundedCornerShape(4.dp)).clickable {
                    ctx.getSystemService(Context.CLIPBOARD_SERVICE).let { it as ClipboardManager }
                        .setPrimaryClip(ClipData.newPlainText("code", code))
                }, contentAlignment = Alignment.Center) {
                    Icon(Adwaita.EditCopy, Wording.Common.copy, modifier = Modifier.size(16.dp.icon),
                        tint = c.fg.copy(alpha = c.fg.alpha * Tokens.Markdown.codeCopyOpacity.toFloat()))
                }
            }
        }
    }
}
