package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import android.util.LruCache
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.withStyle
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.ui.unit.em
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp

// -------------------------------------------------------------------------------------------------- the blocks --

/** A reply's markdown as blocks; their text is source, its inline markdown applied as
 * they're drawn. */
sealed interface Block {
    data class Para(val lines: List<String>) : Block
    data class Heading(val level: Int, val text: String) : Block
    data class Item(val depth: Int, val marker: String, val text: String) : Block
    data class Quote(val text: String) : Block
    data object Rule : Block
    data class Code(val lang: String, val code: String) : Block
    data class Image(val alt: String, val src: String) : Block
    data class Table(val rows: List<List<String>>) : Block
}

private val FENCE = Regex("""^\s*```+\s*([^\s`]*)[^`]*$""") // (```code``` in a line isn't one)
private val TABLE_RULE = Regex(""":?-{2,}:?""")
private val TABLE_RULE_SHORT = Regex(""":?-+:?""") // (a dash a column: a rule only under the first row, else cells)
private val HEADING = Regex("""^(#{1,6})\s+(.*)""")
private val RULE = Regex("""\s*([-*_])(\s*\1){2,}\s*""")
private val ITEM = Regex("""^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$""")
private val QUOTE_MARK = Regex("""^>\s?""")
private val IMAGE = Regex("""^\s*!\[([^\]]*)]\(([^)\s]+)\)\s*$""")

/** A line or a table's cell that's only `![alt](src)`: (alt, src); else null. */
fun imageOnly(text: String): Pair<String, String>? = IMAGE.matchEntire(text)?.let { it.groupValues[1] to it.groupValues[2] }

/** Pictures a markdown body names by their own names (an ask's: InboxAsk.page.json), drawn in their places instead of
 * MarkdownImage's: one on a line of its own as wide as the text, one alone in a table's cell (cellWidth wide). */
interface MarkdownPictures {
    fun cellWidth(src: String): androidx.compose.ui.unit.Dp
    @Composable fun Line(alt: String, src: String)
    @Composable fun Cell(alt: String, src: String)
}

val LocalMarkdownPictures = androidx.compose.runtime.staticCompositionLocalOf<MarkdownPictures?> { null }

private val blocksCache = LruCache<String, List<Block>>(256)
    .also { c -> MemorySnap.hold("markdown.blocks") { MemorySnap.Held(c.size().toLong()) } }

/** markdownBlocks, kept by text (a long chat's items that scroll back in aren't parsed again). */
fun cachedBlocks(text: String): List<Block> = blocksCache.get(text) ?: markdownBlocks(text).also { blocksCache.put(text, it) }

/** A text's blocks as it grows, a reply being written: what's before its last blank line that ended a block isn't read
 * again, and its blocks are the same ones (so they aren't drawn again); nor is each length it's had kept in the cache. */
class GrowingBlocks {
    private var last = ""
    private var from = 0 // (where of it is read again)
    private var done = emptyList<Block>() // (the blocks before that)

    fun of(text: String): List<Block> {
        val grew = last.isNotEmpty() && text.length > last.length && text.startsWith(last)
        last = text
        if (!grew) {
            from = 0
            done = emptyList()
            return cachedBlocks(text)
        }
        val start = from
        val before = done
        var ended = 0
        val rest = markdownBlocks(if (start == 0) text else text.substring(start)) { at, n ->
            from = start + at
            ended = n
        }
        if (ended > 0) done = before + rest.subList(0, ended)
        return before + rest
    }
}

/** Line by line, the same checks in the same order. An unclosed fence runs to the end.
 * ended: told of each blank line that what's after it is read the same without what's before it: where the next line
 * starts, and how many blocks there are so far. */
fun markdownBlocks(md: String, ended: ((at: Int, blocks: Int) -> Unit)? = null): List<Block> {
    val blocks = ArrayList<Block>()
    val para = ArrayList<String>()
    val table = ArrayList<List<String>>()
    var ruled = false // (the table's rule, under its first row, read)
    var code: ArrayList<String>? = null
    var lang = ""
    fun flush() {
        if (para.isNotEmpty()) {
            blocks.add(Block.Para(para.toList()))
            para.clear()
        }
        if (table.isNotEmpty()) {
            blocks.add(Block.Table(table.toList()))
            table.clear()
            ruled = false
        }
    }
    var next = 0 // (where the line after this one starts: past md's end, after its last)
    for (line in md.split("\n")) {
        next += line.length + 1
        val fence = if ("```" in line) FENCE.find(line) else null
        if (code != null) {
            if (fence != null && fence.groupValues[1].isEmpty()) {
                blocks.add(Block.Code(lang, code.joinToString("\n")))
                code = null
            } else code.add(line)
            continue
        }
        if (fence != null) {
            flush()
            code = ArrayList()
            lang = fence.groupValues[1]
            continue
        }
        val stripped = line.trim()
        if (stripped.startsWith("|") && stripped.endsWith("|") && stripped.length > 1) {
            if (para.isNotEmpty()) flush()
            val cells = stripped.substring(1, stripped.length - 1).split("|").map { it.trim() }
            val rule = if (table.size == 1 && !ruled) TABLE_RULE_SHORT else TABLE_RULE
            if (cells.all { rule.matches(it) }) ruled = true else table.add(cells)
            continue
        }
        if (table.isNotEmpty()) flush()
        if (stripped.isEmpty()) {
            flush()
            // (an item or a quote can go on after it; the last line may not be whole yet)
            if (ended != null && next <= md.length && blocks.isNotEmpty() && blocks.last().let { it !is Block.Item && it !is Block.Quote })
                ended(next, blocks.size)
            continue
        }
        val heading = if (line.startsWith("#")) HEADING.find(line) else null
        val item = ITEM.find(line)
        val last = blocks.lastOrNull()
        when {
            heading != null -> {
                flush()
                blocks.add(Block.Heading(heading.groupValues[1].length, heading.groupValues[2]))
            }
            RULE.matches(line) -> {
                flush()
                blocks.add(Block.Rule)
            }
            item != null -> {
                flush()
                val depth = item.groupValues[1].replace("\t", "    ").length / 2
                val m = item.groupValues[2]
                val marker = if (m.length == 1 && m in "-*+•◦") (if (depth % 2 == 0) "•" else "◦") else m
                blocks.add(Block.Item(depth, marker, item.groupValues[3]))
            }
            line.startsWith(">") -> {
                flush()
                val text = QUOTE_MARK.replaceFirst(line, "")
                if (last is Block.Quote) blocks[blocks.size - 1] = Block.Quote(last.text + "\n" + text)
                else blocks.add(Block.Quote(text))
            }
            IMAGE.matches(line) -> {
                flush()
                val m = IMAGE.find(line)!!
                blocks.add(Block.Image(m.groupValues[1], m.groupValues[2]))
            }
            last is Block.Item && para.isEmpty() && line[0].isWhitespace() ->
                blocks[blocks.size - 1] = Block.Item(last.depth, last.marker, last.text + " " + stripped)
            else -> para.add(line)
        }
    }
    if (code != null) blocks.add(Block.Code(lang, code.joinToString("\n")))
    flush()
    return blocks
}

// ------------------------------------------------------------------------------------------------ the inline --

private const val W = "\\p{L}\\p{N}_"
private val CODE_SPAN = Regex("(?<!`)(`+)(?!`)([^\\n]+?)(?<!`)\\1(?!`)")
private val MD_LINK = Regex("""!?\[([^\]]+)]\((?:<([^>\n]+)>|([^)\s]+))(?:\s+"[^"\n]*")?\)""")
private val ESCAPED = Regex("""\\([!-/:-@\[-`{-~])""")
private val BARE_URL = Regex("(?<![$W/])((?:https?|file)://[^\\s<>()\\[\\]`*\\u0000]+[^\\s<>()\\[\\]`*.,;:!?'\"\\u0000])")
private val BOLD_ITALIC = Regex("\\*\\*\\*(?=\\S)(.+?)(?<=\\S)\\*\\*\\*", RegexOption.DOT_MATCHES_ALL)
private val BOLD = Regex("\\*\\*(?=\\S)(.+?)(?<=\\S)\\*\\*", RegexOption.DOT_MATCHES_ALL)
private val STAR_ITALIC = Regex("(?<![$W*])\\*(?![\\s*])(.+?)(?<![\\s*])\\*(?![$W*])")
private val UNDERSCORE_BOTH = Regex("(?<![$W/.])___(?![\\s_])(.+?)(?<![\\s_])___(?![$W(/]|\\.[$W])")
// (a name's underscores aren't marks: __init__.py, obj.__dict__)
private val UNDERSCORE_BOLD = Regex("(?<![$W/.])__(?![\\s_])(.+?)(?<![\\s_])__(?![$W(/]|\\.[$W])")
private val DUNDER = Regex("__(?!_)[\\p{Ll}\\p{Lo}\\p{N}_]+(?<!_)__")
private val UNDERSCORE_ITALIC = Regex("(?<![$W])_(?![\\s_])(.+?)(?<![\\s_])_(?![$W])")
private val STRIKE = Regex("~~(.+?)~~")
private val KEPT = Regex("\\u0000(\\d+)\\u0000")
private val EM_DASH = Regex("(?<=\\s)--(?=\\s)")
private val SCHEME = Regex("^[a-z][a-z0-9+.-]*:", RegexOption.IGNORE_CASE)
private val PATH = Regex("(?<![$W/.:~@-])(" +
    "(?:~|\\.{1,2})?/(?:[$W.@+-]+/)*[$W.@+-]*" +
    "|(?:[$W.@+-]+/)*[$W@+-][$W.@+-]*\\.[A-Za-z0-9]{1,8}" +
    "|(?:[$W.@+-]+/)+(?:[$W@+-][$W.@+-]*)?" +
    ")(?::(\\d+)(?::\\d+)?)?(?![$W/])")

private fun esc(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
private fun escAttr(s: String) = esc(s).replace("\"", "&quot;")
private fun unesc(s: String) = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")

private class Found(val path: String, val line: Int?, val dir: Boolean)

/** The existing file or folder text names (it's all of it a path, at least 3 characters). */
private fun resolvePath(place: ChatPlace, text: String): Found? {
    val m = PATH.matchEntire(text.trim()) ?: return null
    val raw = m.groupValues[1]
    if (raw.length < 3) return null
    val hit = PathCheck.find(place, raw) ?: return null
    return Found(hit.path, m.groups[2]?.value?.toIntOrNull(), hit.dir)
}

private fun fileLink(f: Found, inner: String) =
    "<a kind=\"${if (f.dir) "dir" else "file"}\" href=\"${escAttr(f.path)}\" line=\"${f.line ?: ""}\">$inner</a>"

private fun linkPaths(escaped: String, place: ChatPlace?): String = if (place == null) escaped else
    PATH.replace(escaped) { m -> resolvePath(place, unesc(m.value))?.let { fileLink(it, m.value) } ?: m.value }

/** A link to a file or folder (a target with no scheme), an artifact (read as its title) or a
 * URL. markup: the link's text as markup already. */
private val PR_URL = Regex("https://github\\.com/([\\w.-]+/[\\w.-]+)/pull/(\\d+)(?:[/?#]\\S*)?")
private val PR_NUMBERED = Regex("(?<![\\w&;#/.-])(?:(?:PR|pull request) ?)?(?:[\\w.-]+/[\\w.-]+)?#(\\d+)(?![\\w-])", RegexOption.IGNORE_CASE)
private val BARE_PR = Regex("(?<![$W&#/.-])#(\\d{1,7})(?![$W-])")

/** A pull request's link as a pill (its state, its number), when its repository's are
 * known. */
private fun prPill(place: ChatPlace?, url: String, text: String?): String? {
    place ?: return null
    val m = PR_URL.matchEntire(url) ?: return null
    val n = m.groupValues[2].toInt()
    val (state, _) = PullStates.link(place, m.groupValues[1], n) ?: return null
    val label = PR_NUMBERED.replace(text ?: n.toString()) { if (it.groupValues[1].toInt() == n) n.toString() else it.value }
    return "<pill state=\"${state ?: "unknown"}\" href=\"${escAttr(url)}\" contracted>${esc(label)}</pill>"
}

private fun linkMarkup(place: ChatPlace?, url: String, text: String?, markup: String?, pills: Boolean = false): String {
    if (pills) prPill(place, url, text)?.let { return it }
    val inner = markup ?: esc(text ?: url)
    if ("://" !in url && (!SCHEME.containsMatchIn(url) || PATH.matches(url)) || url.startsWith("file:")) {
        place ?: return inner
        val (path, line) = FileLinks.resolve(place, url) ?: return inner
        val dir = PathCheck.find(place, path)?.dir == true || path.endsWith("/")
        return "<a kind=\"${if (dir) "dir" else "file"}\" href=\"${escAttr(path)}\" line=\"${line ?: ""}\">$inner</a>"
    }
    artifactAddress(url)?.let { address ->
        val label = if (text != null && text != url && artifactAddress(text) != address) inner
            else esc(place?.artifacts?.firstOrNull { it.url == address }?.title ?: unnamedArtifact(address))
        return "<a kind=\"url\" href=\"${escAttr(url)}\">$label ↗</a>"
    }
    return "<a kind=\"url\" href=\"${escAttr(url)}\">$inner</a>"
}

/** Whether a pair of stars (marks: one or two each) is a glob's, a sum's or a call's, not emphasis: two paths ending
 * *.rs, x**2 + y**2 (rust/plaintext has the same). */
private fun literalStars(marks: Int, text: String, found: MatchResult): Boolean {
    fun word(c: Char?) = c != null && (c in 'a'..'z' || c in 'A'..'Z' || c in '0'..'9')
    val inner = found.groupValues[1]
    val before = text.getOrNull(found.range.first - 1)
    val after = text.getOrNull(found.range.last + 1)
    val extension = after == '.' && text.getOrNull(found.range.last + 2)?.isLetterOrDigit() == true
    val dot = inner[0] == '.'
    return (if (marks == 1) word(before) || word(after) else word(before) && word(after)) || inner[0] in "),;" ||
        dot && (extension || before == '_' || before == '-') || before == '/' && (inner[0] in "./" || inner.endsWith("/")) || inner.startsWith("/*") ||
        inner.endsWith("/") && (dot || after == '/' || extension)
}

/** Bold, italic and strike-through in escaped text, CommonMark's way (2 * 3 * 4 isn't
 * italic). */
private fun emphasis(text: String): String {
    var s = text
    if ('*' in s) {
        s = BOLD_ITALIC.replace(s, "<b><i>$1</i></b>")
        s = BOLD.replace(s) { m -> if (literalStars(2, s, m)) m.value else "<b>${m.groupValues[1]}</b>" }
        s = STAR_ITALIC.replace(s) { m -> if (literalStars(1, s, m)) m.value else "<i>${m.groupValues[1]}</i>" }
    }
    if ('_' in s) {
        // (from one name's to another's, __init__.py and obj.__dict__: not emphasis)
        // (nor is __name__ alone: Python code's far more often than bold)
        fun marked(m: MatchResult, whole: String) = if ("__" in m.groupValues[1] || DUNDER.matches(m.value)) m.value else whole
        s = UNDERSCORE_BOTH.replace(s) { marked(it, "<b><i>${it.groupValues[1]}</i></b>") }
        s = UNDERSCORE_BOLD.replace(s) { marked(it, "<b>${it.groupValues[1]}</b>") }
        s = UNDERSCORE_ITALIC.replace(s, "<i>$1</i>")
    }
    return if ("~~" in s) STRIKE.replace(s, "<s>$1</s>") else s
}

/** A line's inline markdown as markup (<b> <i> <s> <code> <a kind href line>). Code spans
 * and links are set aside first, as placeholders, so emphasis goes round them: **`name`** is bold code. dashes: a --
 * between words drawn as a dash. */
internal fun inlineMarkup(text: String, place: ChatPlace?, pills: Boolean = false, dashes: Boolean = true): String {
    val marks = ArrayList<String>()
    val bare = ArrayList<String>()
    fun keep(markup: String, plain: String? = null): String {
        marks.add(markup)
        bare.add(plain ?: markup)
        return "\u0000${marks.size - 1}\u0000"
    }
    var p = text
    if ('`' in p) p = CODE_SPAN.replace(p) { m ->
        // (a space each side is what keeps a backtick inside off the marks: `` `a` ``)
        val code = m.groupValues[2].let { if ('`' in it && it.length > 2 && it.startsWith(" ") && it.endsWith(" ")) it.substring(1, it.length - 1) else it }
        val markup = "<code>" + esc(code) + "</code>"
        val hit = place?.let { resolvePath(it, code) }
        keep(if (hit != null) fileLink(hit, markup) else refLink(code, markup, true, place) ?: markup, markup)
    }
    if ("](" in p) p = MD_LINK.replace(p) { m ->
        val inner = KEPT.replace(emphasis(esc(m.groupValues[1]))) { bare[it.groupValues[1].toInt()] }
        val target = m.groupValues[2].ifEmpty { m.groupValues[3] }
        keep(linkMarkup(place, target, m.groupValues[1], inner, pills))
    }
    if ("://" in p) p = BARE_URL.replace(p) { keep(linkMarkup(place, it.groupValues[1], null, null, pills)) }
    if ('\\' in p) p = ESCAPED.replace(p) { keep(esc(it.groupValues[1])) }
    if (pills && place != null && '#' in p) p = BARE_PR.replace(p) { m ->
        val pr = PullStates.bare(place, m.groupValues[1].toInt())
        if (pr == null) m.value else keep("<pill state=\"${pr.state ?: "unknown"}\" href=\"${escAttr(pr.url.orEmpty())}\">${m.groupValues[1]}</pill>")
    }
    if (place != null) p = REF_PLAIN.replace(p) { m -> refLink(m.value, esc(m.value), false, place)?.let { keep(it) } ?: m.value }
    if (dashes && "--" in p) p = EM_DASH.replace(p, "—")
    val s = emphasis(linkPaths(esc(p), place)).let { t -> // (a change's marks, diffMarkdown's: put in, taken out)
        if (t.any { it in DIFF_MARKS }) t.replace(INS_OPEN, "<ins>").replace(INS_CLOSE, "</ins>")
            .replace(DEL_OPEN, "<del>").replace(DEL_CLOSE, "</del>") else t
    }
    return if ('\u0000' in s) KEPT.replace(s) { marks[it.groupValues[1].toInt()] } else s
}

private val TAG = Regex("""<(/?)(b|i|s|code|a|ins|del)((?: [a-z]+="[^"]*")*)>""")
private val ATTR = Regex(""" ([a-z]+)="([^"]*)"""")
private val PILL = Regex("""<pill state="([^"]*)" href="([^"]*)"( contracted)?>(.*?)</pill>""")
private val PILL_MARK = Regex("(\\d+)")

/** inlineMarkup's markup as styled text: links in the accent, underlined; a file's or a folder's goes to file, a
 * URL's to open. */
internal fun annotate(markup: String, accent: Color, open: (String) -> Unit, file: (String, Int?, Boolean) -> Unit,
                      ref: (String) -> Unit = {}, added: Color = Tokens.light.diff.added.copy(alpha = Tokens.light.diff.addedTextAlpha.toFloat()),
                      removed: Color = Tokens.light.diff.removed.copy(alpha = Tokens.light.diff.removedTextAlpha.toFloat())): AnnotatedString =
    buildAnnotatedString {
        val open_ = ArrayList<String>()
        val counts = ArrayList<String?>() // (an open link's count of matches, shown after its text while a Signal link has several)
        var at = 0
        // (a pill's markup set aside as a marker, drawn as its own piece where the text's appended)
        val pills = ArrayList<MatchResult>()
        val source = if ("<pill " !in markup) markup else PILL.replace(markup) { m ->
            pills.add(m)
            "${pills.size - 1}"
        }
        fun text(s: String) {
            var from = 0
            for (m in PILL_MARK.findAll(s)) {
                append(unesc(s.substring(from, m.range.first)))
                val p = pills[m.groupValues[1].toInt()]
                val href = unesc(p.groupValues[2])
                pill(unesc(p.groupValues[4]), p.groupValues[1].takeIf { it != "unknown" }, href,
                    minOf(1f, Tokens.Font.monoScale.toFloat()), copy = if (p.groupValues[3].isEmpty()) null else href)
                from = m.range.last + 1
            }
            append(unesc(s.substring(from)))
        }
        for (m in TAG.findAll(source)) {
            text(source.substring(at, m.range.first))
            at = m.range.last + 1
            val tag = m.groupValues[2]
            if (m.groupValues[1] == "/") {
                if (open_.lastOrNull() == tag) {
                    open_.removeAt(open_.size - 1)
                    if (tag == "a") counts.removeLastOrNull()?.let {
                        withStyle(SpanStyle(baselineShift = BaselineShift.Superscript, fontSize = 0.7.em)) { append(it) }
                    }
                    pop()
                }
                continue
            }
            open_.add(tag)
            when (tag) {
                "b" -> pushStyle(SpanStyle(fontWeight = FontWeight.Bold))
                "i" -> pushStyle(SpanStyle(fontStyle = FontStyle.Italic))
                "s" -> pushStyle(SpanStyle(textDecoration = TextDecoration.LineThrough))
                "ins" -> pushStyle(SpanStyle(background = added)) // (a change's put in, as Record draws it: green)
                "del" -> pushStyle(SpanStyle(background = removed, textDecoration = TextDecoration.LineThrough))
                "code" -> pushStyle(SpanStyle(fontFamily = FontFamily.Monospace, fontSize = Type.mono.fontSize,
                    background = Tokens.Markdown.codeSpan))
                else -> {
                    val attrs = ATTR.findAll(m.groupValues[3]).associate { it.groupValues[1] to unesc(it.groupValues[2]) }
                    val href = attrs["href"].orEmpty()
                    val kind = attrs["kind"]
                    val line = attrs["line"]?.toIntOrNull()
                    if (kind == "ref") { // (a Signal link: its logo, then its text drawn by how far its lookup got)
                        val status = attrs["status"].orEmpty()
                        attrs["icon"]?.ifEmpty { null }?.let {
                            appendInlineContent("ref-icon-$it", RefIcons.slot)
                        }
                        val colour = when (status) {
                            "pending" -> accent.copy(alpha = accent.alpha * Tokens.Signal.pendingOpacity.toFloat())
                            "not_found" -> Tokens.Signal.notFound
                            "stale" -> Tokens.Signal.stale
                            else -> accent
                        }
                        counts.add(if (status == "ambiguous") attrs["n"] else null)
                        pushLink(LinkAnnotation.Clickable(href, TextLinkStyles(SpanStyle(color = colour,
                            textDecoration = TextDecoration.Underline))) { ref(href) })
                    } else {
                        counts.add(null)
                        pushLink(LinkAnnotation.Clickable(href, TextLinkStyles(SpanStyle(color = accent,
                            textDecoration = TextDecoration.Underline))) {
                            if (kind == "url") open(href) else file(href, line, kind == "dir")
                        })
                    }
                }
            }
        }
        text(source.substring(at))
        while (open_.isNotEmpty()) {
            open_.removeAt(open_.size - 1)
            pop()
        }
    }

private fun linesMarkup(text: String, place: ChatPlace?, pills: Boolean) =
    text.split("\n").joinToString("\n") { inlineMarkup(it, place, pills) }

/** What a markdown text is drawn as: the words of each paragraph, item, cell and code block, without their marks and
 * their links' addresses, as Found is given them. */
fun drawnWords(text: String, place: ChatPlace?): List<String> {
    fun words(t: String, pills: Boolean = true) =
        annotate(linesMarkup(t, place, pills), Color.Unspecified, {}, { _, _, _ -> }, {}, Color.Unspecified, Color.Unspecified).text
    return cachedBlocks(text).flatMap { b ->
        when (b) {
            is Block.Para -> listOf(words(b.lines.joinToString("\n")))
            is Block.Heading -> listOf(words(b.text))
            is Block.Item -> listOf(words(b.text))
            is Block.Quote -> listOf(words(b.text))
            is Block.Code -> listOf(b.code)
            is Block.Table -> b.rows.flatten().map { words(it, pills = false) }
            Block.Rule, is Block.Image -> emptyList()
        }
    }
}

private val inlineCache = LruCache<List<Any?>, AnnotatedString>(1024)
    .also { c -> MemorySnap.hold("markdown.inline") { MemorySnap.Held(c.size().toLong()) } }

/** A text's inline markdown (each line of it its own), as styled text; drawn again when the paths it names are
 * learned of. */
@Composable
internal fun rememberInline(text: String, pills: Boolean = false): AnnotatedString {
    val place = LocalChatPlace.current
    val c = LocalBaude.current
    val uri = LocalUriHandler.current
    val known = (if (place != null) PathCheck.version.intValue else 0) + (if (pills) PullStates.version.intValue * 100_003 else 0)
    val signal = if (place?.sid != null) SignalNames.version.intValue * 1000 + SignalChats.version.intValue else 0
    return remember(text, place, known, signal, c.accent, pills) {
        val key = listOf(text, place, known, signal, c.accent, pills)
        inlineCache.get(key) ?: annotate(linesMarkup(text, place, pills), c.accent,
            { url -> try { uri.openUri(url) } catch (_: Exception) {} },
            { path, line, dir -> place?.let { FileLinks.open(Wanted(it.hostId, path, line, dir, it.sid)) } },
            { name -> SignalLinks.tap(name) }, c.added.copy(alpha = 0.28f), c.removed.copy(alpha = 0.24f))
            .also { inlineCache.put(key, it) }
    }
}

// ------------------------------------------------------------------------------------------------------- drawn --

/** A reply's markdown as Baude's chat draws it: its blocks 6 apart. under: the colour the
 * code blocks and tables sit on. */
@Composable
fun MarkdownView(text: String, color: Color = LocalBaude.current.fg, under: Color = LocalBaude.current.inside) {
    val growing = remember { GrowingBlocks() }
    val blocks = remember(text) { growing.of(text) }
    val linked = linkedPlan(text)
    val measure = rememberTextMeasurer()
    val density = LocalDensity.current
    val markerWidth = remember(density) { with(density) { measure.measure("00", Type.body.copy(fontWeight = FontWeight.Bold)).size.width.toDp() } }
    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Markdown.block)) {
        var from = 0
        while (from < blocks.size) {
            // (a list whose files are shown with it is one with them; any other block's its own)
            var to = from
            while (blocks[to] is Block.Item && blocks.getOrNull(to + 1) is Block.Item) to++
            val files = linked[to]
            if (files == null) BlockView(blocks[from++], markerWidth, color, under)
            else {
                val some = blocks.subList(from, to + 1)
                from = to + 1
                WithLinked(files) {
                    Column(verticalArrangement = Arrangement.spacedBy(Tokens.Markdown.block)) { for (b in some) BlockView(b, markerWidth, color, under) }
                }
            }
        }
    }
}

/** A block's words: its inline markdown, its pills, and what's being found in it shaded. */
@Composable
private fun Words(text: String, style: androidx.compose.ui.text.TextStyle, color: Color, modifier: Modifier = Modifier) =
    Found(rememberInline(text, pills = true)) { shown, spot, laid -> PillText(shown, style, color, modifier.then(spot), onTextLayout = laid) }

/** One of its blocks: on its own, so that one that's the same as it was isn't drawn again as the text grows. */
@Composable
private fun BlockView(b: Block, markerWidth: androidx.compose.ui.unit.Dp, color: Color, under: Color) {
    val c = LocalBaude.current
    when (b) {
        is Block.Para -> Words(remember(b) { b.lines.joinToString("\n") }, Type.body, color)
        is Block.Heading -> Words(b.text, color = color, style = Type.body.copy(
            fontSize = Type.body.fontSize * when (b.level) { 1 -> Tokens.Markdown.h1.toFloat(); 2 -> Tokens.Markdown.h2.toFloat(); else -> 1f },
            fontWeight = FontWeight.Bold))
        is Block.Item -> Row(Modifier.padding(start = Tokens.Markdown.itemStart + Tokens.Markdown.indentStep * b.depth),
            horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(b.marker, style = Type.body.copy(fontWeight = FontWeight.Bold), color = color,
                textAlign = TextAlign.End, modifier = Modifier.widthIn(min = markerWidth).alpha(Tokens.Markdown.markerOpacity.toFloat()))
            Words(b.text, Type.body, color, modifier = Modifier.weight(1f))
        }
        is Block.Quote -> Row(Modifier.height(IntrinsicSize.Min)) {
            Box(Modifier.width(Tokens.Markdown.quoteRule).fillMaxHeight()
                .background(c.fg.copy(alpha = c.fg.alpha * Tokens.Markdown.quoteRuleOpacity.toFloat())))
            Spacer(Modifier.width(Tokens.Markdown.quotePad - Tokens.Markdown.quoteRule))
            Words(b.text, Type.body, color,
                modifier = Modifier.weight(1f).alpha(Tokens.Markdown.quoteOpacity.toFloat()))
        }
        Block.Rule -> Box(Modifier.padding(vertical = Tokens.Markdown.ruleGap).fillMaxWidth().height(1.dp).background(c.rule))
        is Block.Code -> CodeBlock(b.code, b.lang, under = under)
        is Block.Table -> MarkdownTable(b.rows, color, under)
        is Block.Image -> LocalMarkdownPictures.current?.Line(b.alt, b.src) ?: MarkdownImage(b.alt, b.src)
    }
}

/** What a Bot said (and anyone's markdown): its text as Baude draws a reply's. under: what its code sits on. */
@Composable
fun Prose(text: String, color: Color = LocalBaude.current.fg, under: Color = LocalBaude.current.inside) =
    MarkdownView(text, color, under)

/** Claude's thinking: its words as a reply's, faded (.thinking). */
@Composable
fun Thinking(text: String) {
    Box(Modifier.fillMaxWidth().alpha(Tokens.Markdown.thinkingOpacity.toFloat())) { MarkdownView(text) }
}
