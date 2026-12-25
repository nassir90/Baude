package dev.baude.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.IOException
import java.io.InputStream
import java.util.Base64

/** What a host says read off its link (Lines): each line where it's read, a transcript's bytes never made text, and of a
 * listing said again only what changed made anew (Listing); the listings kept on the phone (LinkCache). */
@RunWith(RobolectricTestRunner::class)
class LinesTest {
    @get:Rule val tmp = TemporaryFolder()

    /** A stream that gives no more than [at] bytes a read, as a network does. */
    private fun slowly(b: ByteArray, at: Int): InputStream = object : InputStream() {
        var i = 0
        override fun read(): Int = if (i < b.size) b[i++].toInt() and 0xff else -1
        override fun read(o: ByteArray, off: Int, len: Int): Int {
            if (i >= b.size) return -1
            val n = minOf(len, at, b.size - i)
            b.copyInto(o, off, i, i + n)
            i += n
            return n
        }
    }

    private fun Lines.text() = String(bytes, from, to - from)

    @Test fun linesHoweverTheyCome() {
        val long = "é".repeat(150_000)
        val said = listOf("one", "", "two\r", long, "after", "x".repeat(65_536), "y".repeat(65_535), "last, with no end")
        for (at in listOf(7, 65_536, 1 shl 20)) {
            val lines = Lines(slowly(said.joinToString("\n").toByteArray(), at))
            for (s in said) {
                assertTrue(lines.next())
                assertEquals(s.removeSuffix("\r"), lines.text())
            }
            assertFalse(lines.next())
        }
    }

    @Test fun aLongLinesBufferIsLetGoOf() {
        val lines = Lines(slowly(("x".repeat(500_000) + "\nshort\nmore\n").toByteArray(), 1 shl 20))
        lines.next()
        assertTrue(lines.bytes.size >= 500_000)
        lines.next()
        assertEquals("short", lines.text())
        lines.next()
        assertEquals("more", lines.text())
        assertEquals(1 shl 16, lines.bytes.size)
    }

    @Test fun aBufferIsKeptWhileLinesAsLongKeepComing() {
        val lines = Lines(slowly(List(4) { "x".repeat(300_000) }.joinToString("\n").toByteArray(), 1 shl 14))
        lines.next()
        val first = lines.bytes
        while (lines.next()) assertSame(first, lines.bytes)
    }

    @Test(expected = IOException::class) fun aLineLongerThanAnyHostsIsAnError() {
        Lines(slowly(ByteArray(300_000) { 'x'.code.toByte() }, 1 shl 16), most = 200_000).next()
    }

    private fun one(s: String) = Lines(slowly((s + "\n").toByteArray(), 1 shl 20)).also { it.next() }

    @Test fun aTranscriptsBytesAreCarried() {
        val rows = ByteArray(100_000) { (it * 7).toByte() }
        val data = Base64.getEncoder().encodeToString(rows)
        for (s in listOf("""{"op":"transcript","req":5,"data":"$data","next":9}""", """{"data": "$data", "next":9,"req":5,"op":"transcript"}""")) {
            val r = one(s).json()!!
            assertTrue(r.get("data") is Carried)
            assertEquals(data, Msg.TranscriptReply.from(r).data) // (what reads it as text has it as ever)
            assertEquals(data, JSONObject(r.toString()).getString("data"))
            assertArrayEquals(rows, carried(r))
            assertEquals(9, Msg.TranscriptReply.from(r).next)
            assertEquals(5, r.getInt("req"))
            assertEquals(0, carried(r).size)
        }
        assertEquals("#".repeat(20_000), one("""{"op":"transcript","data":"${"#".repeat(20_000)}"}""").json()!!.get("data"))
        assertTrue(one("""{"op":"file","data":"$data"}""").json()!!.get("data") is String)
        assertNull(one("Welcome to the workshop").json())
    }

    @Test fun aFramesPictureIsCarried() {
        val jpeg = ByteArray(100_000) { (it * 3).toByte() }
        val r = one("""{"op":"emission_frame","req":1,"frame":4,"w":8,"h":9,"jpeg":"${Base64.getEncoder().encodeToString(jpeg)}","view":[4,5]}""").json()!!
        assertTrue(r.get("jpeg") is Carried)
        assertArrayEquals(jpeg, carried(r, "jpeg"))
        val f = Msg.EmissionFrame.from(r)
        assertEquals(4, f.frame?.toInt())
        assertNull(f.jpeg)
        // (a small one, read as text)
        assertArrayEquals(byteArrayOf(1, 2, 3), carried(one("""{"op":"emission_frame","jpeg":"AQID"}""").json()!!, "jpeg"))
    }

    private fun session(id: String, title: String) = JSONObject().put("id", id).put("title", title).put("size", 5)
    private fun listing(server: String?, vararg s: JSONObject) = one(JSONObject().put("op", "sessions").put("sessions", JSONArray(s.toList()))
        .apply { if (server != null) put("server", JSONObject().put("id", "m").put("name", server)) }.toString())

    @Test fun onlyWhatChangedInAListingIsMadeAnew() {
        val l = Listing()
        val a = session("a", "Tidy — the café"); val b = session("b", "Two")
        val first = l.read(listing("shop", a, b))!!.said
        assertEquals(listOf("Tidy — the café", "Two"), first.sessions!!.map { it.title })
        assertEquals("shop", first.server!!.name)
        val again = l.read(listing("shop", a, b))!!.said
        assertSame(first.sessions, again.sessions)
        assertSame(first.server, again.server)
        val moved = l.read(listing("barn", session("b", "Two, renamed"), a, session("c", "New")))!!.said
        assertEquals(listOf("Two, renamed", "Tidy — the café", "New"), moved.sessions!!.map { it.title })
        assertSame(first.sessions!![0], moved.sessions!![1])
        assertNotSame(first.sessions!![1], moved.sessions!![0])
        assertEquals("barn", moved.server!!.name)
        assertNull(l.read(one("""{"op":"sessions","server":{"id":"m"}}"""))!!.said.sessions) // (its info alone)
        assertEquals(0, l.read(listing(null))!!.said.sessions!!.size)
        assertNull(l.read(one("""{"op":"sessions","req":4,"sessions":[]}"""))) // (an answer: read as one)
        assertNull(l.read(one("""{"op":"sessions","sessions":[5]}""")))
        assertEquals("sessions", l.read(listing("shop", a))!!.getString("op"))
    }

    @Test fun aListingInPartsIsWhatHasComeTillItsLast() {
        val l = Listing()
        fun at(id: String, title: String, said: Int) = session(id, title).put("said", said)
        fun said(o: JSONObject) = l.read(one(o.put("op", "sessions").toString()))!!
        fun part(more: Boolean, vararg s: JSONObject) = said(JSONObject().put("more", more).put("changed", JSONArray(s.toList())))
        fun titles(s: List<Msg.Session>) = s.map { it.title }
        val before = l.read(listing("shop", at("old", "Old", 90), at("a", "A", 10), at("e", "E", 50)))!!.said.sessions!!
        val first = part(true, at("d", "D", 80), at("c", "C", 70))
        assertEquals(listOf("D", "C"), titles(first.said.sessions!!))
        assertTrue(first.coming!!.says("d") && !first.coming!!.says("a"))
        assertEquals(listOf("Old", "D", "C", "E", "A"), titles(first.coming!!.with(first.said.sessions!!, before))) // (till they've all come)
        // (said meanwhile, ahead of the part that has them as they were)
        val meanwhile = said(JSONObject().put("changed", JSONArray(listOf(at("b", "B, said again", 100)))).put("gone", JSONArray(listOf("e"))))
        assertTrue(meanwhile.coming!!.says("b"))
        assertEquals(listOf("B, said again", "Old", "D", "C", "A"), titles(meanwhile.coming!!.with(meanwhile.said.sessions!!, before)))
        assertNull(said(JSONObject().put("server", JSONObject().put("id", "m"))).said.sessions) // (its info alone)
        val next = part(true, at("b", "B", 60), at("e", "E", 50))
        assertFalse(next.coming!!.says("b"))
        assertEquals(listOf("B, said again", "D", "C"), titles(next.said.sessions!!))
        val last = part(false, at("a", "A", 10))
        assertNull(last.coming)
        assertEquals(listOf("B, said again", "D", "C", "A"), titles(last.said.sessions!!)) // (what was in none of them is gone)
        assertEquals(listOf("D", "C", "A"), titles(said(JSONObject().put("gone", JSONArray(listOf("b")))).said.sessions!!))
        // (a host with none)
        Listing().read(one("""{"op":"sessions","more":false,"changed":[]}"""))!!.let { assertTrue(it.coming == null && it.said.sessions!!.isEmpty()) }
    }

    @Test fun onlyWhatsChangedInAListingIsSaid() {
        val l = Listing()
        fun at(id: String, title: String, said: Int) = session(id, title).put("said", said)
        fun said(o: JSONObject) = l.read(one(o.put("op", "sessions").toString()))!!.said
        val first = l.read(listing("shop", at("a", "One", 30), at("b", "Two", 20), at("c", "Three", 10)))!!.said.sessions!!
        val moved = said(JSONObject().put("changed", JSONArray(listOf(at("c", "Three, said again", 40), at("d", "New", 25)))))
        assertEquals(listOf("Three, said again", "One", "New", "Two"), moved.sessions!!.map { it.title }) // (newest first)
        assertSame(first[0], moved.sessions!![1])
        assertNull(moved.server) // (as it was)
        assertEquals(listOf("c", "d", "b"), said(JSONObject().put("gone", JSONArray(listOf("a")))).sessions!!.map { it.id })
        assertNull(said(JSONObject().put("server", JSONObject().put("id", "m"))).sessions) // (its info alone)
        assertEquals(listOf("c", "d"), said(JSONObject().put("gone", JSONArray(listOf("b", "never")))).sessions!!.map { it.id })
        assertNull(l.read(one("""{"op":"sessions","gone":[5]}""")))
        // (its answer to another subscribe: all there is)
        assertEquals(listOf("Two"), l.read(listing(null, at("b", "Two", 20)))!!.said.sessions!!.map { it.title })
    }

    @Test fun theListingsKept() {
        LinkCache.start(tmp.root)
        val f = java.io.File(tmp.root, "link-cache/sessions.json")
        val s = listOf(session("a", "Tidy — \"the\" café"), session("b", "Two")).map { Msg.Session.from(it) }
        LinkCache.keepSessions(mapOf("h1" to s, "h2" to emptyList()))
        LinkCache.keepNow()
        val until = System.currentTimeMillis() + 5_000
        while (!f.exists() && System.currentTimeMillis() < until) Thread.sleep(10)
        assertEquals(2, JSONObject(f.readText()).getJSONArray("h1").length()) // (as it was ever written)
        val got = LinkCache.sessions(listOf("h1", "h2", "h3"))
        assertEquals(setOf("h1", "h2"), got.keys)
        assertEquals(listOf("Tidy — \"the\" café", "Two"), got["h1"]!!.map { it.title })
        assertTrue(got["h2"]!!.isEmpty())
        f.writeText("""{"h1":[""")
        assertEquals(emptyMap<String, Any>(), LinkCache.sessions(listOf("h2")))
    }
}
