package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import org.json.JSONObject

/** The Bot whose docs are the Shared docs (baudelib/shared.py LIBRARIAN). */
const val LIBRARIAN = "Librarian"

/** The Librarian, as the hosts list it: (its host, its session), a host up first; null if there's none. */
fun librarian(): Pair<String, Msg.Session>? = Mesh.sessions.entries
    .flatMap { (h, l) -> l.map { h to it } }
    .filter { (_, s) -> s.archived != true && !s.id.isNullOrBlank() && s.bot?.name?.trim().equals(LIBRARIAN, ignoreCase = true) }
    .sortedWith(compareBy({ (h, _) -> if (Mesh.reach(h) == "up") 0 else 1 },
        { (h, _) -> Mesh.hosts.indexOfFirst { it.id == h }.let { if (it < 0) Int.MAX_VALUE else it } }))
    .firstOrNull()

/** The Shared docs (shareddocs.SharedPage, BaudeInternal#448): opened from home's Shared row under Meta, the
 * Librarian's docs as a Bot's Memory page shows a Bot's; with no Librarian, a button that makes one on the host picked
 * on home. */
@Composable
fun SharedScreen(back: () -> Unit) {
    Mesh.tick.value
    val c = LocalBaude.current
    val ctx = LocalContext.current
    val lib = librarian()
    var making by remember { mutableStateOf(false) }
    androidx.compose.runtime.LaunchedEffect(making) { // (made, not listed yet: the button back after 30 s)
        if (making) { kotlinx.coroutines.delay(30_000); making = false }
    }
    Column(Modifier.fillMaxSize().background(c.frame).navigationBarsPadding()) {
        Bar(Wording.SharedDocs.title, start = { IconButton(Adwaita.GoPrevious, Wording.Browser.back, onClick = back) })
        if (lib != null) Box(Modifier.weight(1f)) {
            androidx.compose.runtime.key(lib.first, lib.second.id) { MemoryPage(lib.first, lib.second.id.orEmpty(), true) }
        }
        else Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp),
                modifier = Modifier.padding(24.dp)) {
                Text(Wording.SharedDocs.none, style = Type.title, color = c.fg, textAlign = TextAlign.Center)
                Button(Wording.SharedDocs.make, suggested = true, enabled = !making) {
                    val host = HomePrefs.host.value.takeIf { Mesh.reach(it) == "up" }
                        ?: Mesh.hosts.firstOrNull { Mesh.reach(it.id) == "up" }?.id
                    if (host == null) { toast(Wording.SharedDocs.makeFailed(why = Wording.SharedDocs.noHostReached), ctx = ctx); return@Button }
                    making = true
                    Mesh.ask(host, JSONObject().put("op", "start").put("prompt", "").put("cwd", "~").put("mode", "auto")) { r ->
                        val sid = r.optJSONObject("session")?.optString("id")
                        if (r.optString("op") != "started" || sid.isNullOrBlank()) {
                            making = false
                            toast(Wording.SharedDocs.makeFailed(why = r.optString("error").ifBlank { "?" }), ctx = ctx)
                            return@ask
                        }
                        Mesh.ask(host, JSONObject().put("op", "bot").put("session", sid)
                            .put("bot", JSONObject().put("name", LIBRARIAN).put("picture", JSONObject.NULL))) { b ->
                            if (b.optString("op") == "error") { // (its button back; made: kept off till it's listed)
                                making = false
                                toast(Wording.SharedDocs.makeFailed(why = b.optString("error").ifBlank { "?" }), ctx = ctx)
                            }
                        }
                    }
                }
            }
        }
    }
}
