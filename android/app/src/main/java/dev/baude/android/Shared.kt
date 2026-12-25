package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import kotlinx.coroutines.delay
import org.json.JSONObject

/** What the Shared notebook's docs are asked for by, in place of a Bot's session. */
const val SHARED_SESSION = "shared"

/** Has a Shared notebook anything in it: a page besides Home, or Home with words in it. */
private fun hasPages(list: JSONObject, home: JSONObject): Boolean {
    val entries = list.optJSONArray("entries")
    val others = (0 until (entries?.length() ?: 0)).map { entries!!.getJSONObject(it) }
        .any { !it.optBoolean("directory") && it.optString("path").endsWith(".md") && it.optString("path") != "Home.md" }
    return others || home.optString("text").isNotBlank()
}

/** What a host has of the Shared docs: not said (it didn't answer), nothing, its last copy of what another keeps, or
 * pages of its own (it keeps them). */
enum class SharedAt { UNKNOWN, NOTHING, COPY, KEPT }

/** What an error says of a host: that it didn't answer, or that it has none (an older one). */
private fun unread(r: JSONObject) = if (Msg.Error.from(r).said.orEmpty() in UNREACHED) SharedAt.UNKNOWN else SharedAt.NOTHING

/** The host to show them from, of those reached: the first that keeps them, else the first with a copy, else the one
 * shown already (never another's empty notebook in its place), else the first. One shown that's there but hasn't
 * answered is waited for. */
fun sharedKeeper(hosts: List<String>, found: Map<String, SharedAt>, shown: String?): String =
    hosts.firstOrNull { found[it] == SharedAt.KEPT }
        ?: shown?.takeIf { it in hosts && found[it] == SharedAt.UNKNOWN }
        ?: hosts.firstOrNull { found[it] == SharedAt.COPY } ?: shown ?: hosts.first()

/** The Shared docs (BaudeInternal#448): opened from home's Shared row under Meta, the Shared
 * notebook (no chat's or Bot's) on the page a Bot's Memory uses, from the host that keeps it: the host picked on home
 * if its own has pages, else the first up host's that has, else (the host that keeps them out of reach) the first
 * with a copy, to read; none has: the host picked, where what's written starts it. Looked for again as hosts come and
 * go, on the page it's on, unless something written there isn't sent yet. */
@Composable
fun SharedScreen(back: () -> Unit) {
    Mesh.tick.value
    val c = LocalBaude.current
    var keeper by remember { mutableStateOf<String?>(null) }
    val picked = HomePrefs.host.value.takeIf { Mesh.reach(it) == "up" }
    val hosts = (listOfNotNull(picked) + Mesh.hosts.map { it.id }.filter { it != picked && Mesh.reach(it) == "up" })
    val looking = remember { intArrayOf(0) }
    var again by remember { mutableIntStateOf(0) } // (a host didn't answer: looked again in a while)
    LaunchedEffect(hosts, again) {
        if (hosts.isEmpty()) return@LaunchedEffect
        val look = ++looking[0]
        val found = HashMap<String, SharedAt>()
        var left = hosts.size
        fun done() {
            if (--left > 0 || look != looking[0]) return
            val was = keeper
            val at = sharedKeeper(hosts, found, was)
            if (was != null && was != at) {
                if (DocsState.of(was, SHARED_SESSION).unsent || MemoryState.of(was, SHARED_SESSION).edits > 0) return
                DocsState.of(at, SHARED_SESSION).doc = DocsState.of(was, SHARED_SESSION).doc
            }
            keeper = at
        }
        for (h in hosts) {
            Mesh.ask(h, JSONObject().put("op", "bot_docs").put("session", SHARED_SESSION).put("action", "list")
                .put("copy", true)) { list ->
                if (list.optString("op") != "bot_docs") { found[h] = unread(list); done(); return@ask }
                Mesh.ask(h, JSONObject().put("op", "bot_docs").put("session", SHARED_SESSION).put("action", "read")
                    .put("path", "Home.md").put("copy", true)) { home ->
                    val read = home.optString("op") == "bot_docs"
                    found[h] = when {
                        hasPages(list, if (read) home else JSONObject()) -> if (list.has("copy_of")) SharedAt.COPY else SharedAt.KEPT
                        read -> SharedAt.NOTHING
                        else -> unread(home)
                    }
                    done()
                }
            }
        }
        delay(20_000)
        if (left > 0 || SharedAt.UNKNOWN in found.values) again++
    }
    Column(Modifier.fillMaxSize().background(c.frame).navigationBarsPadding()) {
        Bar(Wording.SharedDocs.title, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) })
        keeper?.let { h -> Box(Modifier.weight(1f)) { key(h) { MemoryPage(h, SHARED_SESSION, true) } } }
    }
}
