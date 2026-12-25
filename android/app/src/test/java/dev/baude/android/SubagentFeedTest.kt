package dev.baude.android

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.util.Base64

/** Subagent transcript reading (SubagentFeed) and agentId tracking (Mesh): single-file `name` fetches, older-host
 *  fallbacks, `.meta.json` discovery, multi-chunk incremental parsing, thinking/compaction/tool calls, and live/replay
 *  agentId preservation. */
@RunWith(RobolectricTestRunner::class)
class SubagentFeedTest {
    private fun b64(s: String): String = Base64.getEncoder().encodeToString(s.toByteArray(Charsets.UTF_8))

    private fun file(name: String, data: String, offset: Long = 0L, next: Long = offset + data.toByteArray().size,
                     size: Long = next, mtime: Long = 1_000_000L): Msg.SubagentFile =
        Msg.SubagentFile(name = name, size = size, mtime = mtime, offset = offset, next = next,
            data = if (data.isEmpty()) "" else b64(data))

    private fun reply(files: List<Msg.SubagentFile>, more: Boolean = false, session: String = "s1"): Msg.SubagentsReply =
        Msg.SubagentsReply(session = session, files = files, more = more)

    @Test fun parsesThinkingToolCallsResultsRepliesAndCompaction() = runBlocking {
        val agent = Subagent("toolu_sub1", "Inspect code", "Explore", "Check the parser").apply {
            agentId.value = "a12345"
            status.value = "completed"
        }
        val feed = SubagentFeed(agent)

        val req = feed.request("s1")
        assertEquals("agent-a12345.jsonl", req.optString("name"))
        assertEquals(SUBAGENT_CHUNK_LIMIT, req.optInt("limit"))

        val jsonl = listOf(
            """{"type":"user","isSidechain":true,"uuid":"u1","message":{"content":"Check the parser"}}""",
            """{"type":"assistant","isSidechain":true,"uuid":"u2","message":{"content":[{"type":"thinking","thinking":"Let me inspect the source file first."},{"type":"tool_use","id":"toolu_r1","name":"Read","input":{"file_path":"src/main.kt"}}]}}""",
            """{"type":"user","isSidechain":true,"uuid":"u3","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_r1","content":"fun main() {}"}]}}""",
            """{"type":"system","isSidechain":true,"subtype":"compact_boundary","uuid":"u4","compactMetadata":{"trigger":"auto","preTokens":12000}}""",
            """{"type":"user","isSidechain":true,"isCompactSummary":true,"uuid":"u5","message":{"content":"Earlier turns read main.kt."}}""",
            """{"type":"assistant","isSidechain":true,"uuid":"u6","message":{"content":[{"type":"thinking","thinking":"Everything looks solid."},{"type":"text","text":"All checks pass."}]}}"""
        ).joinToString("\n") + "\n"

        val again = feed.take(reply(listOf(file("agent-a12345.jsonl", jsonl)), more = false))
        assertFalse(again)

        val shown = agentLines(feed.page)
        assertEquals(listOf("you", "thinking", "call", "compact", "thinking", "bot"), shown.map { it.kind })
        assertEquals("Check the parser", shown[0].text)
        assertEquals("Let me inspect the source file first.", shown[1].text)
        assertEquals("toolu_r1", shown[2].text)
        assertEquals("Earlier turns read main.kt.", JSONObject(shown[3].text).optString("summary"))
        assertEquals("Everything looks solid.", shown[4].text)
        assertEquals("All checks pass.", shown[5].text)

        val readCall = feed.page.calls.byId["toolu_r1"]!!
        assertEquals("done", readCall.state)
        assertEquals(1, readCall.outputs.size)
        assertEquals("fun main() {}", readCall.outputs[0].text)
    }

    @Test fun multiChunkIncrementalDeliveryPreservesCrossChunkCalls() = runBlocking {
        val agent = Subagent("toolu_big", "Large audit", "general-purpose", "Audit all files").apply {
            agentId.value = "abig01"
            status.value = "completed"
        }
        val feed = SubagentFeed(agent)

        val chunk1 = listOf(
            """{"type":"user","isSidechain":true,"uuid":"u1","message":{"content":"Audit all files"}}""",
            """{"type":"assistant","isSidechain":true,"uuid":"u2","message":{"content":[{"type":"thinking","thinking":"Step one"},{"type":"tool_use","id":"toolu_c1","name":"Bash","input":{"command":"echo ok"}}]}}"""
        ).joinToString("\n") + "\n"
        val chunk2 = listOf(
            """{"type":"user","isSidechain":true,"uuid":"u3","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":"ok"}]}}""",
            """{"type":"assistant","isSidechain":true,"uuid":"u4","message":{"content":[{"type":"tool_use","id":"toolu_nested","name":"Agent","input":{"description":"Helper","prompt":"Check helper"}}]}}""",
            """{"type":"user","isSidechain":true,"uuid":"u5","toolUseResult":{"agentId":"anest99"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_nested","content":"Helper completed cleanly."}]}}""",
            """{"type":"assistant","isSidechain":true,"uuid":"u6","message":{"content":[{"type":"text","text":"Audit done."}]}}"""
        ).joinToString("\n") + "\n"

        val c1Len = chunk1.toByteArray().size.toLong()
        val total = c1Len + chunk2.toByteArray().size.toLong()

        // Chunk 1: more = true -> must NOT prematurely settle toolu_c1 to interrupted!
        val again1 = feed.take(reply(listOf(file("agent-abig01.jsonl", chunk1, offset = 0, next = c1Len, size = total)), more = true))
        assertTrue(again1)
        assertEquals("running", feed.page.calls.byId["toolu_c1"]!!.state)

        // Next request carries have offset = c1Len and name = agent-abig01.jsonl
        val req2 = feed.request("s1")
        assertEquals("agent-abig01.jsonl", req2.optString("name"))
        assertEquals(c1Len, req2.getJSONObject("have").getJSONArray("agent-abig01.jsonl").getLong(0))

        // Chunk 2: offset = c1Len, more = false
        val again2 = feed.take(reply(listOf(file("agent-abig01.jsonl", chunk2, offset = c1Len, next = total, size = total)), more = false))
        assertFalse(again2)
        assertEquals("done", feed.page.calls.byId["toolu_c1"]!!.state)
        assertEquals("done", feed.page.calls.byId["toolu_nested"]!!.state)
        assertEquals("anest99", feed.page.agents.first { it.toolUseId == "toolu_nested" }.agentId.value)
        assertEquals(listOf("you", "thinking", "call", "call", "bot"), agentLines(feed.page).map { it.kind })
        assertEquals("Audit done.", agentLines(feed.page).last().text)
    }

    @Test fun discoversAgentIdFromMetaJsonInSameReplyEvenAfterJsonl() = runBlocking {
        val agent = Subagent("toolu_fg1", "Foreground task", "Explore", "Inspect tree")
        // agentId is null (e.g. running foreground subagent opened mid-run)
        val feed = SubagentFeed(agent)

        val req1 = feed.request("s1")
        assertFalse(req1.has("name"))

        val jsonl = listOf(
            """{"type":"user","isSidechain":true,"message":{"content":"Inspect tree"}}""",
            """{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"thinking","thinking":"Looking around"},{"type":"text","text":"Found 3 files."}]}}"""
        ).joinToString("\n") + "\n"
        val meta = """{"toolUseId":"toolu_fg1","agentType":"Explore"}"""

        // Alphabetical order on host: .jsonl comes BEFORE .meta.json!
        val again = feed.take(reply(listOf(
            file("agent-afg100.jsonl", jsonl),
            file("agent-afg100.meta.json", meta)
        ), more = false))

        assertFalse(again)
        assertEquals("afg100", agent.agentId.value)
        assertEquals(listOf("you", "thinking", "bot"), agentLines(feed.page).map { it.kind })
        assertEquals("Found 3 files.", agentLines(feed.page).last().text)
        // Subsequent poll now asks specifically by name
        assertEquals("agent-afg100.jsonl", feed.request("s1").optString("name"))
    }

    @Test fun discoversAgentIdFromMetaJsonInLaterChunkAndRefetchesFromZero() = runBlocking {
        val agent = Subagent("toolu_late", "Split discovery", "general-purpose", "Run checks")
        val feed = SubagentFeed(agent)

        val chunk1 = """{"type":"user","isSidechain":true,"message":{"content":"Run checks"}}""" + "\n"
        val chunk2 = """{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"thinking","thinking":"Checking now"},{"type":"text","text":"Checks green."}]}}""" + "\n"
        val c1Len = chunk1.toByteArray().size.toLong()
        val total = c1Len + chunk2.toByteArray().size.toLong()

        // Reply 1: .jsonl chunk 1 arrives before .meta.json is seen -> skipped, held records offset c1Len
        val again1 = feed.take(reply(listOf(
            file("agent-alate9.jsonl", chunk1, offset = 0, next = c1Len, size = total)
        ), more = true))
        assertTrue(again1)
        assertNull(agent.agentId.value)
        assertTrue(feed.page.lines.isEmpty())

        // Reply 2: .jsonl chunk 2 (offset = c1Len) AND .meta.json arrive -> agentId discovered, must refetch from 0!
        val again2 = feed.take(reply(listOf(
            file("agent-alate9.jsonl", chunk2, offset = c1Len, next = total, size = total),
            file("agent-alate9.meta.json", """{"toolUseId":"toolu_late"}""")
        ), more = false))
        assertTrue(again2)
        assertEquals("alate9", agent.agentId.value)

        // Request 3 must ask by name AND NOT claim to have agent-alate9.jsonl in `have`
        val req3 = feed.request("s1")
        assertEquals("agent-alate9.jsonl", req3.optString("name"))
        assertFalse(req3.getJSONObject("have").has("agent-alate9.jsonl"))

        // Reply 3 delivers full file from offset 0
        val again3 = feed.take(reply(listOf(
            file("agent-alate9.jsonl", chunk1 + chunk2, offset = 0, next = total, size = total)
        ), more = false))
        assertFalse(again3)
        assertEquals(listOf("you", "thinking", "bot"), agentLines(feed.page).map { it.kind })
        assertEquals("Checks green.", agentLines(feed.page).last().text)
    }

    @Test fun externalAgentIdDiscoveryDropsUnparsedHeldOffset() = runBlocking {
        val agent = Subagent("toolu_ext", "Live agent", "general-purpose", "Do work")
        val feed = SubagentFeed(agent)

        val jsonl = """{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"Working"}]}}""" + "\n"
        feed.take(reply(listOf(file("agent-aext7.jsonl", jsonl)), more = false))
        assertTrue(feed.page.lines.isEmpty())
        assertTrue("agent-aext7.jsonl" in feed.held)

        // Live event populates agentId externally
        agent.agentId.value = "aext7"
        val req = feed.request("s1")
        assertEquals("agent-aext7.jsonl", req.optString("name"))
        assertFalse(req.getJSONObject("have").has("agent-aext7.jsonl"))
    }

    @Test fun olderHostFallbackWhenNameIgnoredOrRefused() = runBlocking {
        val agent = Subagent("toolu_old", "Older host", "Explore", "Find symbols").apply {
            agentId.value = "azzz99"
            status.value = "completed"
        }
        val feed = SubagentFeed(agent)

        // Case A: older host refuses `name` with INVALID error
        val req1 = feed.request("s1")
        assertEquals("agent-azzz99.jsonl", req1.optString("name"))
        val err = WireCheck.refused(WireCheck.INVALID, 1, "subagents.name: subagents has no such field")
        assertTrue(feed.refused(err))
        assertFalse(feed.useName)

        // Retry omits `name`
        val req2 = feed.request("s1")
        assertFalse(req2.has("name"))

        // Case B: older host returns other files first with more = true, then target file
        val other = """{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"text","text":"Other"}]}}""" + "\n"
        val mine = """{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"thinking","thinking":"Target thought"},{"type":"text","text":"Target answer"}]}}""" + "\n"
        assertTrue(feed.take(reply(listOf(file("agent-aaaa01.jsonl", other)), more = true)))
        assertTrue(feed.page.lines.isEmpty())
        // `have` advances past agent-aaaa01.jsonl
        assertTrue(feed.request("s1").getJSONObject("have").has("agent-aaaa01.jsonl"))

        assertFalse(feed.take(reply(listOf(file("agent-azzz99.jsonl", mine)), more = false)))
        assertEquals(listOf("you", "thinking", "bot"), agentLines(feed.page).map { it.kind })
        assertEquals("Target answer", agentLines(feed.page).last().text)
    }

    @Test fun asksForMetasAloneTillItsAgentIdIsKnown() = runBlocking {
        val agent = Subagent("toolu_m", "Metas", "Explore", "Look")
        val feed = SubagentFeed(agent)
        val req = feed.request("s1")
        assertTrue(req.getBoolean("metas"))
        assertFalse(req.has("name"))
        assertEquals(SUBAGENT_METAS_LIMIT, req.getInt("limit"))

        val again = feed.take(reply(listOf(
            file("agent-aother.meta.json", """{"toolUseId":"toolu_x"}"""),
            file("agent-am1.meta.json", """{"toolUseId":"toolu_m"}""")), more = false))
        assertTrue(again)
        assertEquals("am1", agent.agentId.value)
        // (known: its transcript alone, and metas no more)
        val next = feed.request("s1")
        assertEquals("agent-am1.jsonl", next.optString("name"))
        assertFalse(next.has("metas"))
        assertEquals(SUBAGENT_CHUNK_LIMIT, next.getInt("limit"))
    }

    @Test fun olderHostRefusingMetasIsAskedWithout() = runBlocking {
        val feed = SubagentFeed(Subagent("toolu_r", "Refused", "Explore", "Look"))
        assertTrue(feed.request("s1").has("metas"))
        assertTrue(feed.refused(WireCheck.refused(WireCheck.INVALID, 1, "subagents.metas: subagents has no such field")))
        val req = feed.request("s1")
        assertFalse(req.has("metas"))
        assertEquals(SUBAGENT_OLD_HOST_LIMIT, req.getInt("limit"))
        // (refused again: nothing left to go without, so not asked at once for ever)
        assertFalse(feed.refused(WireCheck.refused(WireCheck.INVALID, 2, "subagents: refused")))
        // (its own found: asked for by name still, as a host can know name and not metas)
        assertTrue(feed.take(reply(listOf(file("agent-ar1.meta.json", """{"toolUseId":"toolu_r"}""")), more = false)))
        assertEquals("agent-ar1.jsonl", feed.request("s1").optString("name"))
    }

    @Test fun olderHostIgnoringMetasIsToldTheTranscriptsAreHad() = runBlocking {
        val agent = Subagent("toolu_i", "Ignored", "Explore", "Look")
        val feed = SubagentFeed(agent)
        // Its first answer is the start of a transcript of 5 MB: said to be had whole, so no more of it comes
        assertTrue(feed.take(reply(listOf(file("agent-abig.jsonl", "{}\n", size = 5_000_000L)), more = true)))
        val req = feed.request("s1")
        assertEquals(5_000_000L, req.getJSONObject("have").getJSONArray("agent-abig.jsonl").getLong(0))
        assertEquals(SUBAGENT_OLD_HOST_LIMIT, req.getInt("limit"))
        // Its own it turns out: read from its start
        assertTrue(feed.take(reply(listOf(file("agent-abig.meta.json", """{"toolUseId":"toolu_i"}""")), more = false)))
        val own = feed.request("s1")
        assertEquals("agent-abig.jsonl", own.optString("name"))
        assertFalse(own.getJSONObject("have").has("agent-abig.jsonl"))
        assertEquals(SUBAGENT_CHUNK_LIMIT, own.getInt("limit"))
    }

    @Test fun meshPreservesAgentIdAcrossLiveEventsTranscriptReplayAndToolUseResult() {
        val chat = Chat("h1", "s1")

        // 1. Live task_started arrives before transcript read
        Mesh.task(chat, JSONObject()
            .put("type", "system").put("subtype", "task_started")
            .put("task_type", "local_agent").put("task_id", "alive123")
            .put("tool_use_id", "toolu_live1").put("description", "Live agent"))
        assertEquals(1, chat.agents.size)
        val live = chat.agents[0]
        assertEquals("alive123", live.agentId.value)

        // 2. Transcript replay reads tool_use ("use"): must keep same Subagent and its agentId, filling prompt/kind!
        val transcriptUse = """{"type":"assistant","uuid":"a1","message":{"content":[{"type":"tool_use","id":"toolu_live1","name":"Agent","input":{"description":"Live agent","subagent_type":"Explore","prompt":"Check live"}}]}}""" + "\n"
        Mesh.take(chat, parse(transcriptUse.toByteArray()))
        assertEquals(1, chat.agents.size)
        assertTrue(chat.agents[0] === live)
        assertEquals("alive123", live.agentId.value)
        assertEquals("Explore", live.kind)
        assertEquals("Check live", live.prompt)

        // 3. Synchronous tool_result arrives WITHOUT "agentId: ..." in text: must NOT wipe agentId to null!
        val transcriptResult = """{"type":"user","uuid":"u1","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_live1","content":"Finished without agentId line"}]}}""" + "\n"
        Mesh.take(chat, parse(transcriptResult.toByteArray()))
        assertEquals("alive123", live.agentId.value)
        assertEquals("completed", live.status.value)

        // 4. Transcript-only Agent whose result carries toolUseResult.agentId (no agentId in text)
        val transcript2 = listOf(
            """{"type":"assistant","uuid":"a2","message":{"content":[{"type":"tool_use","id":"toolu_tur","name":"Agent","input":{"description":"From TUR","prompt":"Do TUR"}}]}}""",
            """{"type":"user","uuid":"u2","toolUseResult":{"agentId":"atur456"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_tur","content":"Done cleanly."}]}}"""
        ).joinToString("\n") + "\n"
        Mesh.take(chat, parse(transcript2.toByteArray()))
        val tur = chat.agents.first { it.toolUseId == "toolu_tur" }
        assertEquals("atur456", tur.agentId.value)
        assertEquals("completed", tur.status.value)

        // 5. <task-notification> populates agentId when matched by tool_use_id
        val transcript3 = listOf(
            """{"type":"assistant","uuid":"a3","message":{"content":[{"type":"tool_use","id":"toolu_note","name":"Agent","input":{"description":"Notified","prompt":"Wait"}}]}}""",
            """{"type":"user","uuid":"u3","message":{"content":"<task-notification><task-id>anote789</task-id><tool-use-id>toolu_note</tool-use-id><status>completed</status><summary>Agent finished</summary></task-notification>"}}"""
        ).joinToString("\n") + "\n"
        Mesh.take(chat, parse(transcript3.toByteArray()))
        val noted = chat.agents.first { it.toolUseId == "toolu_note" }
        assertEquals("anote789", noted.agentId.value)
        assertEquals("completed", noted.status.value)
    }

    @Test fun findAgentIdHandlesHyphensAndWhitespace() {
        assertEquals("abc-123_XY", findAgentId("Async agent launched.\nagentId:   abc-123_XY (internal ID)"))
        assertNull(findAgentId("No agent identifier here"))
    }
}
