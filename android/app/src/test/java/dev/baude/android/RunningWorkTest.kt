package dev.baude.android

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import dev.baude.android.screenshots.FixtureConnection
import dev.baude.android.screenshots.drawn
import dev.baude.android.screenshots.freshCompose
import dev.baude.android.screenshots.parts
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.util.Base64

/** What a chat's agent has running, as its host lists it: the Subagents and Processes pages, their cards in the chat and
 * the status bar's count, a chat opened anew and one whose agent's gone alike. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class RunningWorkTest {
    private lateinit var activity: ComponentActivity

    @Before fun up() {
        activity = Robolectric.buildActivity(ComponentActivity::class.java).setup().get()
        Mesh.app = activity.applicationContext
        FixtureConnection.up(activity, Host(id = "here2", name = "studio", user = "dev", address = "studio.example"))
    }

    @After fun down() {
        Mesh.sessions.clear()
        FixtureConnection.down()
    }

    private fun list(state: String, vararg running: String) {
        Mesh.sessions["here2"] = listOf(Msg.Session(id = "work", state = state, runningTasks = running.toList()))
    }

    /** A chat read from its transcript: two subagents and a command started in the background, their ends not in it. */
    private fun chat() = Chat("here2", "work").also { chat ->
        fun started(id: String, name: String, input: String, said: String) = Mesh.take(chat, parse((
            """{"type":"assistant","uuid":"a$id","message":{"content":[{"type":"tool_use","id":"$id","name":"$name","input":$input}]}}""" + "\n" +
            """{"type":"user","uuid":"r$id","message":{"content":[{"type":"tool_result","tool_use_id":"$id","content":"$said"}]}}""" + "\n").toByteArray()))
        started("one", "Agent", """{"description":"Trace the redirect"}""", "Async agent launched successfully.\\nagentId: a1 (internal ID)")
        started("two", "Agent", """{"description":"Read the notes"}""", "Async agent launched successfully.\\nagentId: a2 (internal ID)")
        started("sh", "Bash", """{"command":"tail -f server.log","description":"Watch the log"}""",
            "Command running in background with ID: b1. Output is being written to: /tmp/b1.output")
    }

    /** What the status bar counts, by task's id. */
    private fun running(chat: Chat) = (chat.agents.filter { agentStatus(chat, it) == "running" }.mapNotNull { it.agentId.value } +
        runningProcesses(chat).map { it.optString("task_id") }).sorted()

    private fun agents(chat: Chat) = chat.agents.associate { it.description to agentStatus(chat, it) }

    @Test fun asItsHostListsThem() {
        list("idle", "a1", "b1")
        val chat = chat()
        assertEquals(mapOf("Read the notes" to "interrupted", "Trace the redirect" to "running"), agents(chat))
        assertEquals("the status bar's: the subagent too", listOf("a1", "b1"), running(chat))
        list("stopped")
        assertEquals("its agent gone, none of them is", setOf("interrupted"), agents(chat).values.toSet())
        assertEquals(emptyList<String>(), running(chat))
        Mesh.sessions["here2"] = listOf(Msg.Session(id = "work", state = "idle"))
        assertEquals("an older host doesn't say", setOf("running"), agents(chat).values.toSet())
        assertEquals("but lists its commands", listOf("a1", "a2"), running(chat))
    }

    /** One the turn waits for has no task's id here till it ends. */
    @Test fun inTheForeground() {
        val chat = Chat("here2", "work")
        val a = Subagent("three", "Check the format", "Explore", "").also { chat.agents.add(it) }
        fun listed(vararg calls: String) {
            Mesh.sessions["here2"] = listOf(Msg.Session(id = "work", state = "working", runningTasks = emptyList(),
                runningSubagents = calls.map { Msg.Subagent(id = it) }))
        }
        listed("three")
        assertEquals("running", agentStatus(chat, a))
        listed()
        assertEquals("interrupted", agentStatus(chat, a))
    }

    /** Its lines read before its host's listing says its agent's up: right once it does. */
    @Test fun aCardReadTooSoon() {
        list("stopped")
        val chat = chat()
        fun state(id: String) = chat.calls.byId.getValue(id).state
        settleTasks(chat.calls, emptyList(), Mesh.session("here2", "work"))
        assertEquals("interrupted", state("sh"))
        list("idle", "a1", "b1")
        settleTasks(chat.calls, emptyList(), Mesh.session("here2", "work"))
        assertEquals(listOf("background", "background", "interrupted"), listOf("sh", "one", "two").map(::state))
        Mesh.take(chat, listOf(Line("task", "", said = JSONObject("""{"task_id":"b1","tool_use_id":"sh","status":"completed"}"""))))
        list("stopped")
        settleTasks(chat.calls, emptyList(), Mesh.session("here2", "work"))
        assertEquals("one that ended is as it ended", "done", state("sh"))
    }

    /** Started this moment: its host hasn't listed it yet, its last listing from before. */
    @Test fun oneJustStarted() {
        Mesh.sessions["here2"] = listOf(Msg.Session(id = "work", state = "working", runningTasks = emptyList(), runningSubagents = emptyList()))
        val chat = chat()
        settleTasks(chat.calls, chat.lines, Mesh.session("here2", "work"))
        assertEquals(setOf("background"), chat.calls.byId.values.map { it.state }.toSet())
        assertEquals(listOf("a1", "a2", "b1"), running(chat))
        Mesh.take(chat, listOf(Line("you", "And the tests?")))
        assertEquals("its turn over, and still not listed", emptyList<String>(), running(chat))
        settleTasks(chat.calls, chat.lines, Mesh.session("here2", "work"))
        assertEquals(setOf("interrupted"), chat.calls.byId.values.map { it.state }.toSet())
    }

    /** What its host lists that isn't in what's read of the chat: there and counted all the same. */
    @Test fun startedBeforeWhatsRead() {
        val listed = Msg.Session(id = "work", state = "idle", runningTasks = listOf("a0", "a1", "a3", "b0"), runningSubagents = listOf(
            Msg.Subagent(id = "zero", task = "a0", what = "Map the routes", kind = "Explore"),
            Msg.Subagent(id = "one", task = "a1", what = "Trace the redirect"),
            Msg.Subagent(id = "in1", task = "a3", what = "Find the token", parent = "one")),
            commands = listOf(Msg.Command(id = "b0", what = "npm run watch", background = true), Msg.Command(id = "call", what = "ls")))
        Mesh.sessions["here2"] = listOf(listed)
        val chat = chat()
        runningListed(chat, listed)
        runningListed(chat, listed)
        assertEquals(listOf("a0", "a1", "a3", "b0"), running(chat))
        assertEquals(listOf("Read the notes" to 0, "Trace the redirect" to 0, "Find the token" to 1, "Map the routes" to 0),
            agentRows(chat.agents.toList()).map { it.agent.description to it.nest.depth })
        assertEquals("before the one read of", listOf("b0", "b1"), chat.chrome.taskOrder.filter { it.startsWith("b") })
        chat.loaded.value = true
        runningListed(chat, Msg.Session(id = "work", state = "working", runningSubagents = listOf(Msg.Subagent(id = "new", what = "Read the tests"))))
        assertEquals("one started since comes first", "Read the tests", chat.agents.first().description)
        startedAs(chat.chrome, "b0", JSONObject().put("tool_use_id", "w").put("output_file", "/tmp/b0.output"))
        assertEquals("its start read later", "/tmp/b0.output", chat.chrome.tasks["b0"]!!.optString("output_file"))
    }

    /** One that ended while the phone was away: its report is all that's heard of it. */
    @Test fun endedUnheard() {
        list("idle")
        val chat = Chat("here2", "work")
        val call = Call("x", "Agent", JSONObject()).also { chat.calls.byId["x"] = it }
        call.bind("a9", "local_agent")
        call.result("The token is refreshed in auth.ts.", false, emptyList())
        settleTasks(chat.calls, emptyList(), Mesh.session("here2", "work"))
        assertEquals("done", call.state)
    }

    /** A listing taken in puts the open chat's cards, its rows and a subagent's own page right. */
    @Test fun aListingComes() {
        val conns = Mesh::class.java.getDeclaredField("conns").apply { isAccessible = true }.get(Mesh) as HashMap<*, *>
        val started = Mesh::class.java.getDeclaredField("started").apply { isAccessible = true }
        val was = started.get(Mesh)
        started.set(Mesh, true)
        list("stopped")
        val chat = chat()
        val page = Mesh.agentPage(chat, chat.agents.first { it.toolUseId == "one" })
        try {
            Mesh.opened.add(chat)
            chat.loaded.value = true
            fun comes(state: String, vararg tasks: String) {
                Mesh::class.java.getDeclaredMethod("heard", Connection::class.java, JSONObject::class.java).apply { isAccessible = true }
                    .invoke(Mesh, conns["here2"], JSONObject().put("op", "sessions").put("sessions", org.json.JSONArray(listOf(
                        JSONObject().put("id", "work").put("state", state).put("running_tasks", org.json.JSONArray(tasks.toList()))
                            .put("running_subagents", org.json.JSONArray(tasks.filter { it.startsWith("a") }.map {
                                JSONObject().put("id", mapOf("a1" to "one", "a2" to "two")[it] ?: it).put("task", it).put("what", "Task $it") }))))))
                org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
            }
            page.calls.byId["in"] = Call("in", "Read", JSONObject())
            comes("idle", "a1", "b1", "a7")
            assertEquals("background", chat.calls.byId.getValue("sh").state)
            assertEquals(listOf("a1", "a7", "b1"), running(chat))
            assertEquals("running", page.calls.byId.getValue("in").state)
            comes("stopped")
            assertEquals(setOf("interrupted"), chat.calls.byId.values.map { it.state }.toSet())
            assertEquals("the page's own calls too", "interrupted", page.calls.byId.getValue("in").state)
        } finally {
            Mesh.leaveAgentPage(page)
            Mesh.opened.remove(chat)
            started.set(Mesh, was)
        }
    }

    /** The small files asked for again when they couldn't be, and of a host that doesn't know them. */
    @Test fun nestedAskedAgain() = kotlinx.coroutines.runBlocking {
        val metas = AgentMetas()
        val chat = chat()
        val asked = ArrayList<JSONObject>()
        val file = meta("a3", """{"toolUseId":"in1","parentAgentId":"a1","description":"Find the token"}""", 9)
        val whole = Msg.SubagentFile(name = "agent-a1.jsonl", size = 5_000_000, next = 2, mtime = 1, data = "e30=")
        val answers = ArrayDeque(listOf(
            WireCheck.refused(WireCheck.INVALID, 1, "subagents.metas: subagents has no such field"),
            Msg.SubagentsReply(session = "work", more = true, files = listOf(whole)).json(),
            Msg.SubagentsReply(session = "work", more = false, files = listOf(meta("a1", """{"toolUseId":"one"}""", 1), file)).json()))
        readNested(metas, { asked.add(metas.files.request("work")); answers.removeFirst() }) { metas.take(chat, it) }
        assertEquals(listOf(true, false, false), asked.map { it.has("metas") })
        assertEquals("said to be had whole", 5_000_000L, asked[2].getJSONObject("have").getJSONArray("agent-a1.jsonl").getLong(0))
        assertEquals("one", chat.agents.first { it.toolUseId == "in1" }.parent.value)
        val again = ArrayDeque(listOf(Msg.Error(error = "the connection went").json(), Msg.SubagentsReply(session = "work", files = emptyList()).json()))
        kotlinx.coroutines.withTimeout(20_000) { readNested(metas, { again.removeFirst() }) { metas.take(chat, it) } }
        assertTrue("asked again once it went", again.isEmpty())
    }

    private fun meta(id: String, said: String, at: Long) = Msg.SubagentFile(name = "agent-$id.meta.json", size = said.length, mtime = at,
        next = said.length, data = Base64.getEncoder().encodeToString(said.toByteArray()))

    /** A subagent's own subagents, which its chat's transcript has nothing of. */
    @Test fun eachUnderTheOneThatStartedIt() {
        list("idle", "a1", "a3")
        val chat = chat()
        val metas = AgentMetas()
        assertTrue("asked on while there's more", metas.take(chat, Msg.SubagentsReply(session = "work", more = true, files = listOf(
            meta("a1", """{"toolUseId":"one","description":"Trace the redirect","agentType":"Explore"}""", 1)))))
        assertFalse(metas.take(chat, Msg.SubagentsReply(session = "work", files = listOf(
            meta("a3", """{"toolUseId":"in1","parentAgentId":"a1","description":"Find the token","agentType":"Explore"}""", 9),
            meta("a4", """{"toolUseId":"in2","parentAgentId":"a1","description":"List the routes","finished":true}""", 5),
            meta("a5", """{"toolUseId":"in3","parentAgentId":"a4","description":"Open the router","finished":true}""", 4)))))
        val rows = agentRows(chat.agents.toList())
        assertEquals(listOf("Read the notes" to 0, "Trace the redirect" to 0, "Find the token" to 1, "List the routes" to 1, "Open the router" to 2),
            rows.map { it.agent.description to it.nest.depth })
        assertEquals("a line goes on past those before the last", listOf(setOf(), setOf(), setOf(0), setOf(), setOf<Int>()), rows.map { it.nest.through })
        assertEquals(listOf(false, true, false, true, false), rows.map { it.nest.starts })
        assertEquals(listOf("interrupted", "running", "running", "completed", "completed"), rows.map { agentStatus(chat, it.agent) })
        assertEquals("what's held isn't sent again", listOf(9L), metas.files.request("work").getJSONObject("have")
            .getJSONArray("agent-a3.meta.json").let { listOf(it.getLong(1)) })
        freshCompose()
        activity.setContent { BaudeTheme { SubagentsPage(chat) } }
        drawn(activity.window.decorView)
        assertEquals(rows.map { it.agent.description },
            parts(activity.window.decorView).flatMap { it.config.getOrNull(SemanticsProperties.Text).orEmpty() }.map { it.text })
    }

    /** One goes into Finished with those it started, five minutes after the last of them ended. */
    @Test fun finishedTogether() {
        val ended = mapOf("a" to 0L, "a1" to 100_000L, "b" to 0L, "c" to 50_000L, "d" to 0L)
        val rows = listOf("a" to 0, "a1" to 1, "a2" to 1, "b" to 0, "c" to 0, "d" to 0)
        fun at(now: Long, more: Map<String, Long> = emptyMap()) = folded(rows, { it.second }, { (ended + more)[it.first] }, now)
            .let { (live, old, due) -> Triple(live.map { it.first }, old.map { it.first }, due) }
        assertEquals(Triple(listOf("a", "a1", "a2", "c"), listOf("b", "d"), 350_000L), at(300_000))
        assertEquals("one of its own still runs", Triple(listOf("a", "a1", "a2"), listOf("c", "b", "d"), null), at(999_000))
        assertEquals("the last to end first", listOf("a", "a1", "a2", "c", "b", "d"), at(999_000, mapOf("a2" to 200_000)).second)
    }
}
