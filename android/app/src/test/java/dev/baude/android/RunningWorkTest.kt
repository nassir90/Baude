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

    private fun agents(chat: Chat) = chat.agents.associate { it.description to agentStatus(chat, it) }

    @Test fun asItsHostListsThem() {
        list("idle", "a1", "b1")
        val chat = chat()
        assertEquals(mapOf("Read the notes" to "interrupted", "Trace the redirect" to "running"), agents(chat))
        assertEquals("the status bar's: the subagent too", listOf("a1", "b1"), runningTasks(chat).map { it.optString("task_id") }.sorted())
        list("stopped")
        assertEquals("its agent gone, none of them is", setOf("interrupted"), agents(chat).values.toSet())
        assertEquals(emptyList<JSONObject>(), runningTasks(chat))
        Mesh.sessions["here2"] = listOf(Msg.Session(id = "work", state = "idle"))
        assertEquals("an older host doesn't say", setOf("running"), agents(chat).values.toSet())
        assertEquals("but lists its commands", listOf("a1", "a2"), runningTasks(chat).map { it.optString("task_id") }.sorted())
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
        settleTasks(chat.calls, Mesh.session("here2", "work"))
        assertEquals("interrupted", state("sh"))
        list("idle", "a1", "b1")
        settleTasks(chat.calls, Mesh.session("here2", "work"))
        assertEquals(listOf("background", "background", "interrupted"), listOf("sh", "one", "two").map(::state))
        Mesh.take(chat, listOf(Line("task", "", said = JSONObject("""{"task_id":"b1","tool_use_id":"sh","status":"completed"}"""))))
        list("stopped")
        settleTasks(chat.calls, Mesh.session("here2", "work"))
        assertEquals("one that ended is as it ended", "done", state("sh"))
    }

    private fun meta(id: String, said: String, at: Long) = Msg.SubagentFile(name = "agent-$id.meta.json", size = said.length, mtime = at,
        next = said.length, data = Base64.getEncoder().encodeToString(said.toByteArray()))

    /** A subagent's own subagents, which its chat's transcript has nothing of. */
    @Test fun eachUnderTheOneThatStartedIt() {
        list("idle", "a1", "a3")
        val chat = chat()
        val metas = AgentMetas(chat)
        assertTrue("asked on while there's more", metas.take(Msg.SubagentsReply(session = "work", more = true, files = listOf(
            meta("a1", """{"toolUseId":"one","description":"Trace the redirect","agentType":"Explore"}""", 1)))))
        assertFalse(metas.take(Msg.SubagentsReply(session = "work", files = listOf(
            meta("a3", """{"toolUseId":"in1","parentAgentId":"a1","description":"Find the token","agentType":"Explore"}""", 9),
            meta("a4", """{"toolUseId":"in2","parentAgentId":"a1","description":"List the routes","finished":true}""", 5),
            meta("a5", """{"toolUseId":"in3","parentAgentId":"a4","description":"Open the router","finished":true}""", 4)))))
        val rows = agentRows(chat.agents.toList())
        assertEquals(listOf("Read the notes" to 0, "Trace the redirect" to 0, "Find the token" to 1, "List the routes" to 1, "Open the router" to 2),
            rows.map { it.agent.description to it.nest.depth })
        assertEquals("a line goes on past those before the last", listOf(setOf(), setOf(), setOf(0), setOf(), setOf<Int>()), rows.map { it.nest.through })
        assertEquals(listOf(false, true, false, true, false), rows.map { it.nest.starts })
        assertEquals(listOf("interrupted", "running", "running", "completed", "completed"), rows.map { agentStatus(chat, it.agent) })
        assertEquals("what's held isn't sent again", listOf(9L), metas.request().getJSONObject("have")
            .getJSONArray("agent-a3.meta.json").let { listOf(it.getLong(1)) })
        assertFalse("a host too old for it sends transcripts: not asked on", metas.take(Msg.SubagentsReply(session = "work", more = true,
            files = listOf(Msg.SubagentFile(name = "agent-a1.jsonl", size = 9)))))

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
