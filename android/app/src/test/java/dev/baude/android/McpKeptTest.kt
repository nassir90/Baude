package dev.baude.android

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** BaudeInternal#699: an Antigravity chat's MCP call kept as a command (Bash, {ServerName, ToolName, Arguments}, no
 * command) reads as the MCP tool it was, as client-core's ToolCall::new reads it. */
@RunWith(RobolectricTestRunner::class)
class McpKeptTest {
    @Test fun keptAsCommandIsItsTool() {
        val kept = JSONObject("""{"Arguments": {"host": "Mac"}, "ServerName": "mesh", "ToolName": "chats", "description": "MCP Tool chats"}""")
        val (name, input) = McpNames.normalizeCall("Bash", kept)
        assertEquals("mcp__mesh__chats", name)
        assertEquals("Mac", input.getString("host"))
        assertEquals(1, input.length())
        assertEquals("Mesh / Chats", McpNames.label(name))
        val titled = JSONObject("""{"Arguments": "{\"host\": \"Mac\"}", "ServerName": "mesh", "ToolName": "chats"}""")
        assertEquals("mcp__mesh__chats" to "Mac", McpNames.normalizeCall("MCP Tool chats", titled).let { it.first to it.second.getString("host") })
        val command = JSONObject("""{"command": "ls", "ServerName": "mesh", "ToolName": "chats"}""")
        assertEquals("Bash", McpNames.normalizeCall("Bash", command).first)
    }
}
