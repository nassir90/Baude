package dev.baude.android

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class HomeArchivedTest {
    @Before fun reset() {
        Mesh.app = RuntimeEnvironment.getApplication()
        Mesh.sessions.clear()
        Mesh.hosts.clear()
        HomePrefs.host.value = "h1"
        HomePrefs.by.value = "folder"
        HomePrefs.groups.clear()
        HomePrefs.noGroups.value = false
        HomePrefs.hidden.clear()
        HomePrefs.chatGroups.clear()
        HomePrefs.collapsed.clear()
        HomePrefs.collapsed.add("archived")
        Mesh.lastOpen = null
    }

    @After fun cleanup() {
        Mesh.sessions.clear()
        Mesh.hosts.clear()
        HomePrefs.host.value = ""
        Mesh.lastOpen = null
    }

    private fun session(id: String, said: Double, bot: String? = null, spawnedBy: String? = null,
                        forkFrom: String? = null, archived: Boolean? = null, cwd: String = "/repo") =
        Msg.Session(id = id, title = id, cwd = cwd, state = "idle", said = said, updated = said,
            created = said - 10, bot = bot?.let { Msg.BotListing(name = it) },
            spawnedBy = spawnedBy, forkFrom = forkFrom, archived = archived)

    @Test fun archivedBotSubchatsStayOutOfLiveTree() {
        Mesh.sessions["h1"] = listOf(
            session("bot1", 100.0, bot = "Recovery"),
            session("live_child", 95.0, spawnedBy = "bot1", archived = false),
            session("arch_child", 90.0, spawnedBy = "bot1", archived = true),
            session("arch_grandchild", 85.0, spawnedBy = "arch_child", archived = false),
        )
        val all = sections("")
        val bots = all.first { it.key == "bots" }
        val archived = all.first { it.key == "archived" }
        assertEquals(listOf("bot1" to 0, "live_child" to 1), bots.rows.map { it.id to it.depth })
        assertEquals(listOf("arch_child" to 0, "arch_grandchild" to 1), archived.rows.map { it.id to it.depth })
    }

    @Test fun archivedRemoteBotSubchatAndArchivedForkGoToArchived() {
        Mesh.sessions["h1"] = listOf(
            session("bot1", 100.0, bot = "Recovery"),
            session("chat1", 90.0),
            session("arch_fork", 88.0, forkFrom = "chat1", archived = true),
        )
        Mesh.sessions["h2"] = listOf(
            session("remote_arch_child", 92.0, spawnedBy = "bot1", archived = true),
        )
        val all = sections("")
        val liveIds = all.filter { it.key != "archived" }.flatMap { it.rows }.map { it.id }
        val archivedIds = all.first { it.key == "archived" }.rows.map { it.id }
        assertEquals(listOf("bot1", "chat1"), liveIds)
        assertEquals(listOf("remote_arch_child", "arch_fork"), archivedIds)
    }

    @Test fun archivedBotTakesItsSubchatsIntoArchived() {
        Mesh.sessions["h1"] = listOf(
            session("arch_bot", 100.0, bot = "OldBot", archived = true),
            session("sub1", 95.0, spawnedBy = "arch_bot", archived = false),
        )
        val all = sections("")
        assertNull(all.firstOrNull { it.key != "archived" })
        val archived = all.first { it.key == "archived" }
        assertEquals(listOf("arch_bot" to 0, "sub1" to 1), archived.rows.map { it.id to it.depth })
    }

    @Test fun archivedSubchatExcludedWhenGroupedByUpdated() {
        HomePrefs.by.value = "updated"
        val now = System.currentTimeMillis() / 1000.0
        Mesh.sessions["h1"] = listOf(
            session("bot1", now, bot = "Recovery"),
            session("arch_child", now - 5, spawnedBy = "bot1", archived = true),
        )
        val all = sections("")
        val liveIds = all.filter { it.key != "archived" }.flatMap { it.rows }.map { it.id }
        val archivedIds = all.first { it.key == "archived" }.rows.map { it.id }
        assertEquals(listOf("bot1"), liveIds)
        assertEquals(listOf("arch_child"), archivedIds)
    }

    @Test fun aChatIsListedOnceUnderWhatStartedItWhereverThatIs() {
        Mesh.sessions["h1"] = listOf(
            session("top", 100.0),
            session("twice", 90.0), session("twice", 80.0), // (its host lists it twice)
            session("a", 70.0, spawnedBy = "b"), session("b", 60.0, spawnedBy = "a"), // (each started by the other)
        )
        Mesh.sessions["h2"] = listOf(
            session("far", 50.0, spawnedBy = "top"), session("farther", 40.0, spawnedBy = "far"),
            session("its_own", 30.0, spawnedBy = "nowhere"),
        )
        fun listed(q: String) = sections(q).flatMap { it.rows }.map { it.id to it.depth }
        assertEquals(setOf("h2/far", "h2/farther"), startedElsewhere())
        val all = listed("")
        assertEquals(listOf("top" to 0, "far" to 1, "farther" to 2, "twice" to 0), all.take(4))
        assertEquals(listOf("a", "b"), all.drop(4).map { it.first }.sorted())
        assertEquals(listOf("top" to 0), listed("TOP"))
        assertEquals(emptyList<Any>(), listed("far")) // (its agent not found: nor is it)
        HomePrefs.host.value = "h2"
        assertEquals(listOf("its_own" to 0), listed(""))
    }

    @Test fun archivedChatLastOpenStaysWhereItWasGreyedWithItsArchivedAgents() { // (BaudeInternal#406)
        Mesh.sessions["h1"] = listOf(
            session("bot1", 100.0, bot = "Recovery"),
            session("arch_child", 90.0, spawnedBy = "bot1", archived = true),
            session("arch_grandchild", 85.0, spawnedBy = "arch_child", archived = true),
            session("other_arch", 80.0, archived = true),
        )
        Mesh.lastOpen = "h1" to "arch_grandchild"
        val all = sections("")
        val bots = all.first { it.key == "bots" }
        assertEquals(listOf(Triple("bot1", 0, false), Triple("arch_child", 1, true), Triple("arch_grandchild", 2, true)),
            bots.rows.map { Triple(it.id, it.depth, it.greyed) })
        assertEquals(listOf("other_arch"), all.first { it.key == "archived" }.rows.map { it.id })
        Mesh.lastOpen = "h1" to "bot1" // (another chat opened: back in Archived)
        val after = sections("")
        assertEquals(listOf("bot1"), after.first { it.key == "bots" }.rows.map { it.id })
        assertEquals(listOf("arch_child", "arch_grandchild", "other_arch"),
            after.first { it.key == "archived" }.rows.map { it.id })
    }
}
