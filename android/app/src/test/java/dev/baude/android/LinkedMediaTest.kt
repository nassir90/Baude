package dev.baude.android

import androidx.test.core.app.ApplicationProvider
import dev.baude.android.screenshots.FixtureConnection
import java.io.File
import java.util.Base64
import kotlin.concurrent.thread
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** The files a reply links and the media a run of calls read, as they're found, and a host's file read a part at a time. */
@RunWith(RobolectricTestRunner::class)
class LinkedMediaTest {
    private val place = ChatPlace("h1", "/home/dev/garden", "/home/dev", emptyList(), "s1")
    private val film = ByteArray(HostFile.PART * 3 + 100) { (it * 31 % 251).toByte() }
    private val asked = ArrayList<Pair<Long, String>>()

    @Before fun up() {
        val host = Host(id = "h1", name = "workshop", user = "dev", address = "workshop.example")
        Mesh.app = ApplicationProvider.getApplicationContext()
        Mesh.hosts.add(host)
        FixtureConnection.up(Mesh.app, host) { m ->
            when (m.optString("op")) {
                "list_dir" -> JSONObject().put("op", "dir").put("path", m.optString("path")).put("entries", JSONArray(when (m.optString("path")) {
                    "/home/dev/garden" -> listOf("photos")
                    "/home/dev/garden/photos" -> listOf("dawn.jpg", "dusk.jpg", "film.mp4", "birds.m4a", "guide.pdf", "notes.md")
                    else -> emptyList()
                }.map { JSONObject().put("name", it).put("dir", it == "photos").put("size", 10).put("modified", 5) }))
                "read_file" -> {
                    val at = m.optInt("offset")
                    synchronized(asked) { asked.add(at.toLong() to m.optString("session")) }
                    val to = minOf(film.size, at + m.getInt("limit"))
                    JSONObject().put("op", "file").put("size", film.size).put("truncated", to < film.size)
                        .put("data", Base64.getEncoder().encodeToString(film.copyOfRange(at, to)))
                }
                else -> null
            }
        }
    }

    @After fun down() {
        FixtureConnection.down()
        Mesh.hosts.clear()
        File(Mesh.app.cacheDir, "linked").deleteRecursively()
    }

    private fun idle() = shadowOf(android.os.Looper.getMainLooper()).idle()

    /** What's drawn once the folders it names are listed. */
    private fun plan(text: String): Map<Int, List<String>> {
        repeat(3) { LinkedFiles.plan(text, place); idle() }
        return LinkedFiles.plan(text, place).mapValues { (_, l) -> l.map { it.name } }
    }

    @Test fun theSameEndingsAsTheDesktops() {
        val shared = JSONObject(File("../../schema/media.json").readText())
        assertEquals(shared.keys().asSequence().toSet() - "description", MediaKind.entries.map { it.name.lowercase() }.toSet())
        for (k in MediaKind.entries) assertEquals(k.endings, shared.getJSONArray(k.name.lowercase()).let { a -> (0 until a.length()).map(a::getString) }.toSet())
        assertEquals(MediaKind.VIDEO, MediaKind.of("/a/b.c/Film.MP4"))
        assertNull(MediaKind.of("/a/b.mp4/notes"))
    }

    @Test fun eachFileWithTheBlockThatFirstLinksIt() {
        assertEquals(mapOf(0 to listOf("dawn.jpg"), 2 to listOf("film.mp4")),
            plan("See `photos/dawn.jpg`.\n\nNothing here.\n\nAnd [the film](photos/film.mp4), after `photos/dawn.jpg`."))
    }

    @Test fun aListsWithItsLastItem() {
        assertEquals(mapOf(3 to listOf("dawn.jpg", "dusk.jpg")), plan("Three:\n\n- `photos/dawn.jpg`\n- no file\n- `photos/dusk.jpg`"))
    }

    @Test fun onlyWhatsThereAndWhatsShown() {
        assertEquals(emptyMap<Int, List<String>>(), plan("`photos/gone.jpg`, `photos/notes.md`, `photos` and https://example.org/a.jpg"))
        assertEquals(emptyMap<Int, List<String>>(), plan("![dawn](photos/dawn.jpg)\n\nThat's `photos/dawn.jpg`."))
    }

    @Test fun aRunsMedia() {
        val calls = ChatCalls()
        val lines = ArrayList<Line>()
        fun call(id: String, name: String, path: String, state: String = "done"): Call {
            took(calls, lines, Line("call", "", said = JSONObject().put("id", id).put("name", name).put("input", JSONObject().put("file_path", path))))
            return calls.byId[id]!!.also { it.state = state }
        }
        val run = listOf(call("a", "Read", "photos/dawn.jpg").also { it.images.add(HeldPicture("AAAA")) }, call("b", "Read", "photos/film.mp4"),
            call("c", "Read", "photos/notes.md"), call("d", "Read", "photos/birds.m4a", "error"))
        repeat(3) { runMedia(run, place); idle() }
        assertEquals(listOf(MediaKind.IMAGE to "dawn.jpg", MediaKind.VIDEO to "film.mp4"), runMedia(run, place).map { it.kind to it.name })
    }

    /** f on a thread of its own, the main one's work done meanwhile. */
    private fun <T> off(f: () -> T): T {
        var got: Result<T>? = null
        val t = thread { got = runCatching(f) }
        while (t.isAlive) { idle(); Thread.sleep(1) }
        return got!!.getOrThrow()
    }

    @Test fun aHostsFileReadAPartAtATime() {
        val file = HostFiles.of("h1", "/home/dev/garden/photos/film.mp4", "s1", "one")
        val into = ByteArray(1000)
        val far = HostFile.PART * 3L + 20
        assertEquals(80, off { file.read(far, into, 0, 1000) }) // (its end, before what's between)
        assertArrayEquals(film.copyOfRange(far.toInt(), film.size), into.copyOf(80))
        assertEquals(-1, off { file.read(film.size.toLong(), into, 0, 1000) })
        assertEquals(listOf(HostFile.PART * 3L to "s1"), synchronized(asked) { asked.toList() })
        val whole = off { runBlocking { file.bytes(Long.MAX_VALUE) } }
        assertArrayEquals(film, whole)
        assertTrue(file.whole)
        assertEquals("film.mp4", File(Mesh.app.cacheDir, "linked").walk().single { it.isFile }.name)
        assertEquals(4, synchronized(asked) { asked.size }) // (each part once)
        assertNull(off { runBlocking { HostFiles.of("h1", "/home/dev/garden/photos/film.mp4", "s1", "one").bytes(10) } })
    }

    @Test fun aPictureLargerThanOneAnswer() {
        val got = arrayOfNulls<ByteArray>(1)
        CoroutineScope(Dispatchers.Main).launch { got[0] = hostFile("h1", "/x", sid = "s1") }
        val since = System.nanoTime()
        while (got[0] == null && System.nanoTime() - since < 10_000_000_000) { idle(); Thread.sleep(1) }
        assertArrayEquals(film, got[0])
    }
}
