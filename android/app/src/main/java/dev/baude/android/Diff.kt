package dev.baude.android

/** A change's marks in Markdown (inlineMarkup turns them to <ins> and <del>): what's put in, what's taken out. */
const val INS_OPEN = ""
const val INS_CLOSE = ""
const val DEL_OPEN = ""
const val DEL_CLOSE = ""
val DIFF_MARKS = setOf('', '', '', '')

private val TOKEN = Regex("""\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]""")
private val PREFIX = Regex("""^(\s*(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?|\d+[.)]\s+|>\s*)*)""")

/** old made new, as Markdown drawn the way Record draws a change: what's the same as it is, words taken out struck
 * through in red, words put in green, each line's own Markdown (a heading's #, a list's -) kept outside the marks so
 * the page keeps its look; a line only taken out or put in, whole. */
fun diffMarkdown(old: String, new: String): String {
    val a = old.split("\n")
    val b = new.split("\n")
    val out = ArrayList<String>()
    var at = 0
    for (h in hunks(a, b)) {
        out.addAll(a.subList(at, h.from))
        val gone = a.subList(h.from, h.to)
        val came = h.lines
        val paired = minOf(gone.size, came.size)
        for (i in 0 until paired) out.add(wordLineDiff(gone[i], came[i]))
        for (l in gone.drop(paired)) out.add(mark(l, DEL_OPEN, DEL_CLOSE))
        for (l in came.drop(paired)) out.add(mark(l, INS_OPEN, INS_CLOSE))
        at = h.to
    }
    out.addAll(a.subList(at, a.size))
    return out.joinToString("\n")
}

/** A whole line marked, its Markdown prefix left outside. */
private fun mark(line: String, open: String, close: String): String {
    if (line.isBlank()) return line
    val p = PREFIX.find(line)?.value.orEmpty()
    return p + open + line.substring(p.length) + close
}

/** One line made another, word by word. */
private fun wordLineDiff(old: String, new: String): String {
    if (old.isBlank()) return mark(new, INS_OPEN, INS_CLOSE) // (nothing there before, or after: a whole line, its # its own)
    if (new.isBlank()) return mark(old, DEL_OPEN, DEL_CLOSE)
    val p = PREFIX.find(new)?.value.orEmpty()
    val q = PREFIX.find(old)?.value.orEmpty()
    val head = if (p == q) p else ""
    val x = TOKEN.findAll(old.substring(head.length)).map { it.value }.toList()
    val y = TOKEN.findAll(new.substring(head.length)).map { it.value }.toList()
    val n = x.size
    val m = y.size
    val l = Array(n + 1) { IntArray(m + 1) }
    for (i in n - 1 downTo 0) for (j in m - 1 downTo 0)
        l[i][j] = if (x[i] == y[j]) l[i + 1][j + 1] + 1 else maxOf(l[i + 1][j], l[i][j + 1])
    val ops = ArrayList<Pair<Char, String>>() // ('=' same, '-' taken out, '+' put in), a token each
    var i = 0
    var j = 0
    while (i < n || j < m) {
        if (i < n && j < m && x[i] == y[j]) { ops.add('=' to x[i]); i++; j++ }
        else if (j < m && (i == n || l[i][j + 1] >= l[i + 1][j])) { ops.add('+' to y[j]); j++ }
        else { ops.add('-' to x[i]); i++ }
    }
    // (a short run kept between two changes, spaces and a short word or two, taken into them: one change reads as
    // one, not a word here and there, as Record's do)
    val runs = ArrayList<Pair<Char, List<String>>>()
    for ((k, t) in ops) if (runs.isNotEmpty() && runs.last().first == k) runs[runs.size - 1] = k to (runs.last().second + t)
        else runs.add(k to listOf(t))
    val sb = StringBuilder(head)
    val del = StringBuilder()
    val ins = StringBuilder()
    var gone = 0 // (how much of it's struck through, short runs kept between changes too)
    fun flush() {
        gone += del.length
        if (del.isNotEmpty()) sb.append(DEL_OPEN).append(del).append(DEL_CLOSE)
        if (ins.isNotEmpty()) sb.append(INS_OPEN).append(ins).append(INS_CLOSE)
        del.clear(); ins.clear()
    }
    for ((r, run) in runs.withIndex()) {
        val (k, toks) = run
        val between = k == '=' && r > 0 && r < runs.size - 1 &&
            toks.all { it.isBlank() || it.length <= 3 } && toks.count { it.isNotBlank() } <= 2
        when {
            k == '-' -> toks.forEach { del.append(it) }
            k == '+' -> toks.forEach { ins.append(it) }
            between -> toks.forEach { del.append(it); ins.append(it) }
            else -> { flush(); toks.forEach { sb.append(it) } }
        }
    }
    flush()
    val body = old.length - head.length
    if (body > 0 && gone * 2 > body) // (more than half of it changed: the line taken out, then put in, whole, not a
        return mark(old, DEL_OPEN, DEL_CLOSE) + "  \n" + mark(new, INS_OPEN, INS_CLOSE) // piece here and there)
    return sb.toString()
}
