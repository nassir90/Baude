package dev.baude.android

import androidx.test.core.app.ApplicationProvider
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** A Bot's pages against a host that goes and comes back (BaudeInternal#719). The host here keeps pages and what you've
 * seen of them as the real one does (daemon-core's docs.rs): a change to review is one its page has and seen hasn't. */
@RunWith(RobolectricTestRunner::class)
class DocsHostTest {
    private val pages = sortedMapOf<String, String>()
    private val seen = sortedMapOf<String, String>()
    private var up = true
    private var refuseWrites = 0
    private val sid = UUID.randomUUID().toString()

    @Before fun app() { Mesh.app = ApplicationProvider.getApplicationContext() }

    private fun moves() = pages.keys.filter { it !in seen }
        .mapNotNull { to -> seen.keys.firstOrNull { it !in pages && seen[it] == pages[to] }?.let { to to it } }.toMap()

    private fun change(name: String): String? = when {
        name in moves() -> "moved"
        name in pages && name !in seen -> "added"
        name !in pages && name in seen -> "removed"
        pages[name] != seen[name] -> "edited"
        else -> null
    }

    private fun page(name: String): JSONObject {
        val from = moves()[name]
        return JSONObject().put("op", "bot_docs").put("path", name).put("text", pages[name].orEmpty())
            .put("seen", seen[from ?: name].orEmpty()).put("change", change(name) ?: JSONObject.NULL)
            .put("from", from ?: JSONObject.NULL).put("revision", "${pages[name]}|${seen[name]}|$from".hashCode().toString())
    }

    private fun answer(m: JSONObject): JSONObject {
        val no = JSONObject().put("op", "error").put("error", "no")
        if (!up) return no
        val name = m.optString("path")
        if (refuseWrites > 0 && m.getString("action") in listOf("write", "review")) { refuseWrites--; return no }
        when (m.getString("action")) {
            "list" -> {
                val changes = JSONObject()
                val moved = moves().values
                for (n in pages.keys + seen.keys) if (n !in moved) change(n)?.let { changes.put(n, it) }
                return JSONObject().put("op", "bot_docs").put("changes", changes).put("entries",
                    JSONArray(pages.keys.map { JSONObject().put("path", it).put("directory", false) }))
            }
            "read" -> return if (m.optBoolean("review")) page(name)
                else pages[name]?.let { JSONObject().put("op", "bot_docs").put("text", it) } ?: no
            "write" -> {
                val was = m.optString("was")
                val now = pages[name]
                if (now == null && was.isNotEmpty()) return no
                pages[name] = mergeDocument(was, m.getString("text"), now.orEmpty()) ?: return no
                return JSONObject().put("op", "bot_docs").put("text", pages[name])
            }
            else -> {
                if (m.optString("revision") != page(name).getString("revision")) return no
                val kind = change(name)
                if (m.has("decision")) {
                    if (kind == "added") if (m.getBoolean("decision")) seen[name] = pages[name]!! else pages.remove(name)
                    else return no
                } else {
                    if (kind != null && kind != "edited") return no
                    pages[name] = m.getString("text")
                    seen[name] = m.getString("seen")
                }
                return page(name)
            }
        }
    }

    private fun state() = DocsState("h", sid) { msg, answered -> val r = answer(msg); Mesh.post { answered(r) } }

    /** What's asked, answered and made one off the main thread, all done. */
    private fun settled(d: DocsState) {
        repeat(40) { Thread.sleep(5); shadowOf(android.os.Looper.getMainLooper()).idle() }
        assertEquals(false, d.current?.saving ?: false)
    }

    private fun opened(d: DocsState, page: String) { d.list(); settled(d); d.open(page) {}; settled(d) }

    private fun type(d: DocsState, text: String) { d.edit(text); d.save({}); settled(d) }

    private fun both(name: String, text: String) { pages[name] = text; seen[name] = text }

    @Test fun whatsTypedOfflineIsListedOpenedAndSentOnceItsBack() {
        both("Plan.md", "one")
        both("Work/Notes.md", "a")
        val d = state()
        opened(d, "Plan")
        up = false
        type(d, "one\ntwo")
        // (the app started again, its host still away)
        val again = state()
        assertEquals(listOf("Home", "Plan"), again.pages)
        again.open("Plan") {}
        settled(again)
        assertEquals("one\ntwo", again.current?.text)
        assertEquals(true, again.current?.ready)
        // (and once more, the page not opened)
        val third = state()
        up = true
        third.sendDrafts {}
        settled(third)
        assertEquals("one\ntwo", pages["Plan.md"])
        assertEquals("one\ntwo", seen["Plan.md"])
        assertEquals(listOf("Home"), state().pages.ifEmpty { listOf("Home") })
    }

    /** Another host's last copy of the Shared docs (BaudeInternal#829): asked for, and said to be one till it isn't. */
    @Test fun theSharedDocsAskForACopyAndSayWhose() {
        var copyOf: String? = "Attic"
        val asked = ArrayList<JSONObject>()
        val d = DocsState("copies", SHARED_SESSION) { msg, answered ->
            asked.add(msg)
            val r = JSONObject().put("op", "bot_docs").put("text", "Sow in March")
                .put("entries", JSONArray(listOf(JSONObject().put("path", "Plans.md").put("directory", false))))
            copyOf?.let { r.put("copy_of", it) }
            answered(r)
        }
        d.list()
        d.open("Plans") {}
        assertEquals("Attic", d.copyOf)
        assertEquals("Sow in March", d.current?.text)
        assertEquals(true, asked.all { it.optBoolean("copy") })
        copyOf = null
        d.refresh {}
        assertNull(d.copyOf)
        val found = mapOf("a" to SharedAt.COPY, "c" to SharedAt.KEPT)
        assertEquals("c", sharedKeeper(listOf("a", "b", "c"), found, "a"))
        assertEquals("a", sharedKeeper(listOf("b", "a"), found, "c"))
        assertEquals("b", sharedKeeper(listOf("b", "d"), found, null))
        // (the one shown gone and no copy of it: its last read stays; there but slow to answer: waited for)
        assertEquals("c", sharedKeeper(listOf("b", "d"), found, "c"))
        assertEquals("b", sharedKeeper(listOf("a", "b"), found + ("b" to SharedAt.UNKNOWN), "b"))
    }

    /** The screen moved to another host's docs on the page it was on: that page read, not taken for one not written. */
    @Test fun aPageOpenBeforeItsHostIsListedIsReadOnceItIs() {
        pages["Plan.md"] = "one"
        val d = DocsState("h", sid) { msg, answered -> val r = answer(msg.apply { remove("review") }); Mesh.post { answered(r) } }
        d.doc = "Plan"
        d.list { d.refresh {} }
        settled(d)
        assertEquals("one", d.current?.text)
    }

    @Test fun aPageThatConflictsWaitsAndTheOthersAreSent() {
        both("A.md", "a"); both("B.md", "b")
        val d = state()
        opened(d, "A")
        up = false
        type(d, "mine")
        d.open("B") {}
        settled(d)
        up = true
        pages["A.md"] = "host"
        d.sendDrafts {}
        settled(d)
        assertEquals("host", pages["A.md"])
        d.open("A") {}
        settled(d)
        assertNotNull(d.current?.conflict)
        d.choose(true) {}
        settled(d)
        assertEquals("mine", pages["A.md"])
    }

    @Test fun aRemovedPagePutBackIsNoChangeToReview() {
        for (known in listOf(true, false)) {
            both("Plan.md", "one")
            val d = state()
            opened(d, "Plan")
            pages.remove("Plan.md")
            if (!known) seen.remove("Plan.md")
            type(d, "one\nmine")
            assertEquals("removed", d.current?.conflict?.change)
            d.choose(true) {}
            settled(d)
            assertEquals("one\nmine", pages["Plan.md"])
            assertNull("known: $known", change("Plan.md"))
            assertNull(d.current?.change)
        }
    }

    @Test fun aFoldersPageThatDoesntSaveIsntSaidRemoved() {
        both("Work/Notes.md", "a")
        val d = state()
        opened(d, "Work")
        refuseWrites = 1
        type(d, "# Work")
        assertEquals(0, refuseWrites)
        assertNull(d.current?.conflict)
        assertEquals("# Work", pages["Work.md"])
        assertNull(change("Work.md"))
    }

    @Test fun aPageMovedAndChangedSaysWhere() {
        both("Plan.md", "# Plan\none\ntwo\nthree")
        both("Other.md", "x")
        val d = state()
        opened(d, "Plan")
        pages.remove("Plan.md")
        pages["Added.md"] = "nothing like it"
        pages["Work/Plan.md"] = "# Plan\none\ntwo\n3"
        type(d, "# Plan\none\ntwo\nthree\nmine")
        assertEquals("Work/Plan.md", d.current?.conflict?.movedTo)
    }

    @Test fun acceptingAnAddedPageKeepsWhatsTypedOnIt() {
        pages["New.md"] = "the Bot's"
        val d = state()
        opened(d, "New")
        val page = d.current!!
        page.text = "the Bot's\nmine"
        page.seen = page.text
        page.edits++
        d.decide(0, true, false) {}
        settled(d)
        assertEquals("the Bot's\nmine", pages["New.md"])
        assertNull(change("New.md"))
    }
}
