package dev.baude.android

/** What hosts said of the folders and chats lately looked at, by key: the last [most] used are kept, and only the few
 * on screen once memory's short, if it can be [asked] of them again. [gone]: told each key let go of (what was
 * noted of it, so that it's asked again). Used on the main thread. Counted in a memory snapshot as [name]. */
class Recent<V : Any>(name: String, private val most: Int, asked: Boolean = true, private val gone: (String) -> Unit = {}) {
    private val kept = LinkedHashMap<String, V>(16, 0.75f, true)

    init {
        MemorySnap.hold(name) { MemorySnap.Held(size.toLong()) }
        if (asked) PictureMemory.add(fetched = true) { keep(SHOWN) }
    }

    val size: Int get() = kept.size

    operator fun get(key: String): V? = kept[key]

    operator fun set(key: String, value: V) {
        kept[key] = value
        keep(most)
    }

    fun getOrPut(key: String, make: () -> V): V = kept[key] ?: make().also { set(key, it) }

    fun remove(key: String) { kept.remove(key) }

    fun clear() = kept.clear()

    /** The last n used kept, the rest let go of. */
    fun keep(n: Int) {
        val over = kept.keys.take(maxOf(0, kept.size - n))
        for (key in over) {
            kept.remove(key)
            gone(key)
        }
    }

    private companion object { const val SHOWN = 4 } // (two panes, and what's opened from them)
}
