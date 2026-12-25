package dev.baude.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** ChatGPT Sites on the Artifacts page, as Claude's artifacts are (C-812-sites-in-artifacts). */
@RunWith(RobolectricTestRunner::class)
class SitesTest {
    private val garden = "https://garden-planner-12.example-0001.chatgpt.site"

    private fun row(type: String, block: JSONObject) = JSONObject().put("type", type).put("uuid", "u${block.hashCode()}")
        .put("message", JSONObject().put("content", JSONArray().put(block))).toString()

    private fun call(id: String, action: String, input: JSONObject = JSONObject()) = row("assistant", JSONObject().put("type", "tool_use")
        .put("id", id).put("name", "mcp__codex_apps__sites.$action").put("input", input))

    private fun result(id: String, text: String) = row("user", JSONObject().put("type", "tool_result").put("tool_use_id", id)
        .put("content", JSONArray().put(JSONObject().put("type", "text").put("text", text))))

    private fun reply(text: String) = row("assistant", JSONObject().put("type", "text").put("text", text))

    private fun Chat.read(vararg rows: String) =
        parse(rows.joinToString("\n", postfix = "\n").toByteArray()).forEach { Mesh.noted(this, it) }

    @Test fun aSiteIsListedAsAnArtifactIs() {
        val chat = Chat("h1", "a")
        chat.read(call("1", "create_site", JSONObject().put("title", "Garden planner").put("slug", "garden-planner-12")), result("1", "Site created."),
            call("2", "save_version_and_deploy_private"), result("2", "Deployment pending."))
        assertTrue(chat.artifacts.isEmpty())
        chat.read(call("3", "get_deployment_status"), result("3", "Site URL: $garden"), reply("[The beds]($garden/beds.html), or $garden/."))
        assertEquals(listOf(garden to "Garden planner"), chat.artifacts.map { it.url to it.title })
    }

    @Test fun aSiteMadeInAnotherChatHasTheTitleItsHostSays() {
        val chat = Chat("h1", "a")
        chat.read(reply("See $garden."))
        assertEquals(listOf("ChatGPT Site"), chat.artifacts.map { it.title })
        chat.read(call("1", "deploy_site_version"), result("1", "Site URL: $garden\nSite title: Garden planner"), call("2", "get_deployment_status"), result("2", "Site URL: $garden"))
        assertEquals(listOf("Garden planner"), chat.artifacts.map { it.title })
    }

    @Test fun onlyASitesOwnAddressIsOne() {
        assertEquals(garden, artifactAddress("$garden/"))
        assertNull(artifactAddress("$garden/beds.html"))
        for (yes in listOf("$garden/@ana", "$garden?week=2", "**$garden/**", "($garden).", "${garden}で公開"))
            assertEquals(yes, garden, ARTIFACT_URL.find(yes)?.value)
        for (no in listOf("https://chatgpt.site", "https://a.chatgpt.site.example.com", "https://a.chatgpt.site@example.com",
            "https://a.chatgpt.site:x@example.com", "https://a.chatgpt.site:@example.com", "https://a.chatgpt.site&x@example.com",
            "https://a.chatgpt.sites", "https://example.com/a.chatgpt.site"))
            assertNull(no, ARTIFACT_URL.find(no))
    }
}
