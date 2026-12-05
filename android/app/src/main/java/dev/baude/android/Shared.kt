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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import org.json.JSONObject

/** What the Shared notebook's docs are asked for by, in place of a Bot's session (baudelib/shared.py SESSION). */
const val SHARED_SESSION = "shared"

/** Has a Shared notebook anything in it (shared.has_pages): a page besides Home, or Home with words in it. */
private fun hasPages(list: JSONObject, home: JSONObject): Boolean {
    val entries = list.optJSONArray("entries")
    val others = (0 until (entries?.length() ?: 0)).map { entries!!.getJSONObject(it) }
        .any { !it.optBoolean("directory") && it.optString("path").endsWith(".md") && it.optString("path") != "Home.md" }
    return others || home.optString("text").isNotBlank()
}

/** The Shared docs (shareddocs.SharedPage, BaudeInternal#448): opened from home's Shared row under Meta, the Shared
 * notebook (no chat's or Bot's) on the page a Bot's Memory uses, from the host that keeps it: the host picked on home
 * if its own has pages, else the first up host's that has; none has: the host picked, where what's written starts it. */
@Composable
fun SharedScreen(back: () -> Unit) {
    Mesh.tick.value
    val c = LocalBaude.current
    var keeper by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        val picked = HomePrefs.host.value.takeIf { Mesh.reach(it) == "up" }
        val hosts = (listOfNotNull(picked) + Mesh.hosts.map { it.id }.filter { it != picked && Mesh.reach(it) == "up" })
        if (hosts.isEmpty()) return@LaunchedEffect
        val found = HashMap<String, Boolean>()
        var left = hosts.size
        fun done() {
            if (--left == 0) keeper = hosts.firstOrNull { found[it] == true } ?: hosts.first()
        }
        for (h in hosts) {
            Mesh.ask(h, JSONObject().put("op", "bot_docs").put("session", SHARED_SESSION).put("action", "list")) { list ->
                if (list.optString("op") != "bot_docs") { done(); return@ask }
                Mesh.ask(h, JSONObject().put("op", "bot_docs").put("session", SHARED_SESSION).put("action", "read")
                    .put("path", "Home.md")) { home ->
                    found[h] = hasPages(list, if (home.optString("op") == "bot_docs") home else JSONObject())
                    done()
                }
            }
        }
    }
    Column(Modifier.fillMaxSize().background(c.frame).navigationBarsPadding()) {
        Bar(Wording.SharedDocs.title, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) })
        keeper?.let { h -> Box(Modifier.weight(1f)) { key(h) { MemoryPage(h, SHARED_SESSION, true) } } }
    }
}
