package dev.baude.android

/** A JSON text's bytes looked over where they are: where each of an object's fields and an array's items are, nothing
 * made of them. For what's megabytes and mostly not wanted (a transcript's rows, a host's listing said again). Only as
 * strict as that needs: what isn't plainly an object or an array is false, for its caller to read whole. */
object JsonBytes {
    const val NL = '\n'.code.toByte()
    private const val QUOTE = '"'.code.toByte()
    private const val BACK = '\\'.code.toByte()

    /** A message's line: it reads back as what JSONObject.toString writes does, but isn't always the same letters. A long
     * string with nothing in it that JSON must have escaped (a picture's base64) is copied at once, its / as it is, where
     * toString looks at each letter (40 ms for a photo on a fast machine) and writes \/ for it. */
    fun line(o: org.json.JSONObject): ByteArray = java.io.ByteArrayOutputStream(256).also { write(o, it); it.write(NL.toInt()) }.toByteArray()

    private fun write(v: Any?, out: java.io.ByteArrayOutputStream) {
        fun put(s: String) = s.toByteArray(Charsets.UTF_8).let { out.write(it, 0, it.size) }
        when (v) {
            null, org.json.JSONObject.NULL -> put("null")
            is org.json.JSONObject -> {
                var sep = '{'
                for (k in v.keys()) {
                    out.write(sep.code)
                    put(org.json.JSONObject.quote(k) + ":")
                    write(v.opt(k), out)
                    sep = ','
                }
                put(if (sep == '{') "{}" else "}")
            }
            is org.json.JSONArray -> {
                out.write('['.code)
                for (i in 0 until v.length()) {
                    if (i > 0) out.write(','.code)
                    write(v.opt(i), out)
                }
                out.write(']'.code)
            }
            is Number -> put(org.json.JSONObject.numberToString(v))
            is Boolean -> put(v.toString())
            else -> {
                val s = v.toString()
                val b = if (s.length < LONG) null else s.toByteArray(Charsets.UTF_8)
                if (b == null || b.any { it == QUOTE || it == BACK || it in 0..31 }) return put(org.json.JSONObject.quote(s))
                out.write(QUOTE.toInt())
                out.write(b, 0, b.size)
                out.write(QUOTE.toInt())
            }
        }
    }

    private const val LONG = 4096

    private fun space(b: ByteArray, at: Int, to: Int): Int {
        var i = at
        while (i < to && (b[i].toInt() == 32 || b[i].toInt() in 9..13)) i++
        return i
    }

    /** Past the value that starts at [at]: -1 if it isn't whole by [to]. */
    private fun past(b: ByteArray, at: Int, to: Int): Int {
        var deep = 0
        var i = at
        while (i < to) {
            when (b[i]) {
                QUOTE -> {
                    i++
                    while (i < to && b[i] != QUOTE) i += if (b[i] == BACK) 2 else 1
                    if (i >= to) return -1
                    if (deep == 0) return i + 1
                }
                '{'.code.toByte(), '['.code.toByte() -> deep++
                '}'.code.toByte(), ']'.code.toByte() -> {
                    if (deep == 0) return i // (a number's or a word's end)
                    if (--deep == 0) return i + 1
                }
                ','.code.toByte(), ' '.code.toByte(), '\t'.code.toByte(), '\r'.code.toByte(), NL -> if (deep == 0) return i
            }
            i++
        }
        return -1
    }

    /** Each field of the object from [from] to [to], in order: each(where its key's text is, where its value is, its
     * quotes with it). False if it isn't one, whole. */
    fun fields(b: ByteArray, from: Int, to: Int, each: (key: Int, keyEnd: Int, value: Int, end: Int) -> Unit): Boolean =
        parts(b, from, to, '{', '}') { at ->
            if (b[at] != QUOTE) return@parts -1
            val keyEnd = past(b, at, to)
            if (keyEnd < 0) return@parts -1
            val colon = space(b, keyEnd, to)
            if (colon >= to || b[colon] != ':'.code.toByte()) return@parts -1
            val value = space(b, colon + 1, to)
            val end = past(b, value, to)
            if (end > value) each(at + 1, keyEnd - 1, value, end)
            if (end > value) end else -1
        }

    /** Each item of the array from [from] to [to], in order: where it is. False if it isn't one, whole. */
    fun items(b: ByteArray, from: Int, to: Int, each: (from: Int, to: Int) -> Unit): Boolean = parts(b, from, to, '[', ']') { at ->
        val end = past(b, at, to)
        if (end > at) each(at, end)
        if (end > at) end else -1
    }

    private inline fun parts(b: ByteArray, from: Int, to: Int, open: Char, close: Char, part: (Int) -> Int): Boolean {
        var i = space(b, from, to)
        if (i >= to || b[i] != open.code.toByte()) return false
        i = space(b, i + 1, to)
        if (i < to && b[i] == close.code.toByte()) return space(b, i + 1, to) == to
        while (i < to) {
            val end = part(i)
            if (end < 0) return false
            i = space(b, end, to)
            if (i >= to) return false
            if (b[i] == close.code.toByte()) return space(b, i + 1, to) == to
            if (b[i] != ','.code.toByte()) return false
            i = space(b, i + 1, to)
        }
        return false
    }

    /** Is what's from [from] to [to] these bytes? */
    fun same(b: ByteArray, from: Int, to: Int, what: ByteArray): Boolean {
        if (to - from != what.size) return false
        for (k in what.indices) if (b[from + k] != what[k]) return false
        return true
    }

    /** The string value from [value] to [end] (its quotes with it), if it's plain ASCII with nothing escaped; else null. */
    fun plain(b: ByteArray, value: Int, end: Int): String? {
        if (b[value] != QUOTE) return null
        for (i in value + 1 until end - 1) if (b[i] == BACK || b[i] < 0) return null
        return String(b, value + 1, end - value - 2, Charsets.US_ASCII)
    }

    fun has(b: ByteArray, from: Int, to: Int, what: ByteArray): Boolean {
        for (i in from..to - what.size) {
            var k = 0
            while (k < what.size && b[i + k] == what[k]) k++
            if (k == what.size) return true
        }
        return false
    }
}
