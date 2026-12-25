package dev.baude.android

import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File
import java.util.Base64

/** Who may do what on this phone as a host, from the cards members show to what's allowed. */
@RunWith(RobolectricTestRunner::class)
class OperatorsTest {
    private val root = File.createTempFile("operators", "").let { it.delete(); it.mkdirs(); it }
    private fun b64(b: ByteArray) = Base64.getEncoder().encodeToString(b)

    private inner class Signer(val name: String) {
        val secret = Ed25519.newSecret()
        val key = b64(Ed25519.public(secret))
        val id get() = Card.idOf(key)!!
        fun sign(t: String) = b64(Ed25519.sign(secret, t.toByteArray()))
    }

    private fun card(op: Signer, member: String, machine: Signer, taken: String? = null, id: String = op.id): Msg.OperatorCard {
        val profile = JSONObject().put("operator", id).put("key", op.key).put("name", op.name).put("at", 1.0).toString()
        val cert = JSONObject().put("operator", id).put("member", member).put("key", machine.key).put("at", 1.0).toString()
        return Msg.OperatorCard(profile = profile, profileSig = op.sign(profile), cert = cert, certSig = op.sign(cert), taken = taken ?: machine.sign(cert))
    }

    private class From(override val origin: String?, override val verified: Boolean = true, override val acting: String? = null,
                       override val most: Level? = null) : Head() {
        override fun send(msg: JSONObject) {}
    }

    private val sam = Signer("Sam")
    private val mina = Signer("Mina")
    private val laptop = Signer("laptop")
    private val den = Signer("den")

    @Before fun up() {
        PhoneHost.id = "phone-member"
        Operators.start(root)
        PhoneAccess.start(root)
    }

    @After fun down() {
        PhoneHost.id = ""
        root.deleteRecursively()
    }

    private fun grant(who: String, level: Level) = PhoneAccess.set(From(null), Msg.AccessSet(who = who, level = level.wire), null)

    @Test fun givenACardWhenAnythingInItIsNotItsOwnersThenItCountsForNobody() {
        assertNotNull(Card.of(card(sam, "m1", laptop)))
        assertNull("another's id", Card.of(card(sam, "m1", laptop, id = mina.id)))
        assertNull("not taken by the machine", Card.of(card(sam, "m1", laptop, taken = den.sign("x"))))
        assertFalse("another member's", Operators.learn("m2", laptop.key, card(sam, "m1", laptop)))
        assertFalse("another key than the pinned one", Operators.learn("m1", den.key, card(sam, "m1", laptop)))
        assertTrue(Operators.learn("m1", laptop.key, card(sam, "m1", laptop)))
        assertEquals(sam.id, Operators.of("m1"))
    }

    @Test fun givenAnIdWhenMadeFromAKeyThenItsAVersion8Uuid() {
        val id = java.util.UUID.fromString(sam.id)
        assertEquals(8, id.version())
        assertEquals(2, id.variant())
    }

    @Test fun givenGrantsWhenSomebodyComesThenTheHighestThatAppliesCountsAndNobodyUnsignedHasAny() {
        Operators.learn("m1", laptop.key, card(sam, "m1", laptop))
        Operators.learn("m3", den.key, card(mina, "m3", den))
        grant(PhoneAccess.EVERY, Level.HOST_READ)
        assertEquals("never invited here", Level.NONE, PhoneAccess.level(From("m3")))
        grant(PhoneAccess.operator(sam.id), Level.BAUDE_READ)
        assertEquals(Level.HOST_READ, PhoneAccess.level(From("m1")))
        assertEquals(Level.NONE, PhoneAccess.level(From("m1", verified = false)))
        assertEquals(Level.HOST_WRITE, PhoneAccess.level(From(null)))
    }

    @Test fun givenAChatActingForAnotherWhenItAsksThenItHasTheLeastOfTheThree() {
        Operators.learn("m1", laptop.key, card(sam, "m1", laptop))
        Operators.learn("m3", den.key, card(mina, "m3", den))
        grant(PhoneAccess.operator(sam.id), Level.HOST_WRITE)
        grant(PhoneAccess.operator(mina.id), Level.BAUDE_READ)
        assertEquals(Level.BAUDE_READ, PhoneAccess.level(From("m1", acting = mina.id)))
        assertEquals(Level.BAUDE_READ, PhoneAccess.level(From("m3", acting = sam.id)))
        assertEquals(Level.HOST_READ, PhoneAccess.level(From("m1", most = Level.HOST_READ)))
    }

    @Test fun givenAChatWhenItsSharedThenOnlyItsRightsGrowAndOnlySharedHidesItFromBaudeRead() {
        Operators.learn("m1", laptop.key, card(sam, "m1", laptop))
        Operators.learn("m3", den.key, card(mina, "m3", den))
        grant(PhoneAccess.operator(mina.id), Level.BAUDE_READ)
        val chat = JSONObject().put("id", "s1").put("title", "Notes")
        assertNull(PhoneAccess.chat(From("m1"), chat))
        PhoneAccess.set(From(null), Msg.AccessSet(session = "s1", who = PhoneAccess.operator(sam.id), share = "ask"), chat)
        assertEquals(ShareLevel.ASK, PhoneAccess.chat(From("m1"), chat))
        assertEquals(Level.NONE, PhoneAccess.level(From("m1")))
        assertEquals(ShareLevel.READ, PhoneAccess.chat(From("m3"), chat))
        val only = PhoneAccess.set(From(null), Msg.AccessSet(session = "s1", only = true), chat)!!
        assertNull(PhoneAccess.chat(From("m3"), chat))
        assertEquals(listOf(true, "", null, "only"), listOf(only.only, only.who, only.was, only.now))
        PhoneAccess.set(From(null), PhoneAccess.undoing(only.id!!)!!, chat, only.id)
        assertEquals(ShareLevel.READ, PhoneAccess.chat(From("m3"), chat))
    }

    @Test fun givenAWriteShareWhenTheChatIsSomebodyElsesThenItIsntTheirsToDeleteOrShare() {
        assertTrue(Operators.learn("m1", laptop.key, card(sam, "m1", laptop)))
        val sams = JSONObject().put("operator", sam.id)
        val minas = JSONObject().put("operator", mina.id)
        PhoneAccess.set(From(null), Msg.AccessSet(who = PhoneAccess.operator(sam.id), share = "write"), minas)
        assertEquals(ShareLevel.WRITE, PhoneAccess.chat(From("m1"), minas))
        assertFalse(PhoneAccess.owns(From("m1"), minas))
        grant(PhoneAccess.operator(sam.id), Level.HOST_READ)
        assertFalse("started, but may start none now", PhoneAccess.owns(From("m1"), sams))
        grant(PhoneAccess.operator(sam.id), Level.BAUDE_WRITE)
        assertTrue(PhoneAccess.owns(From("m1"), sams))
        assertFalse(PhoneAccess.owns(From("m1"), minas))
        assertTrue("another's, never opened: not unread", PhoneAccess.othersChat(From("m1"), minas) && PhoneAccess.othersChat(null, sams))
        assertFalse(PhoneAccess.othersChat(From("m1"), sams) || PhoneAccess.othersChat(null, JSONObject()))
        grant(PhoneAccess.operator(sam.id), Level.HOST_WRITE)
        assertTrue(PhoneAccess.owns(From("m1"), minas))
    }

    @Test fun givenBaudeWriteOnAHostWhenAChatIsStartedThereThenOnlyWhatAHeldAgentMayHaveIsAsked() {
        @Suppress("UNCHECKED_CAST")
        val known = Levels.javaClass.getDeclaredField("known").apply { isAccessible = true }.get(Levels) as MutableMap<String, Level>
        known["mesh:m1"] = Level.BAUDE_WRITE
        try {
            assertEquals(listOf("default", "default", "default", "plan", "acceptEdits"),
                listOf("auto", "bypassPermissions", "dontAsk", "plan", "acceptEdits").map { Levels.mode("mesh:m1", it) })
            assertEquals(listOf("default", "acceptEdits", "plan"), Levels.modes("mesh:m1", MODES).map { it.first })
            assertEquals(listOf(true, false, false, false), listOf("opus", "codex/gpt-5", "antigravity/x", "ollama/y").map { Levels.runs("mesh:m1", it) })
            assertFalse("Sam's", Levels.owns("mesh:m1", Msg.Session(id = "s", operator = sam.id, can = "write")))
            known["mesh:m1"] = Level.HOST_WRITE
            assertEquals("auto", Levels.mode("mesh:m1"))
            assertTrue(Levels.owns("mesh:m1", Msg.Session(id = "s", operator = sam.id)))
        } finally { known.remove("mesh:m1") }
    }

    @Test fun givenAChangeWhenTriedThenItsSaidAndNothingChanges() {
        Operators.learn("m1", laptop.key, card(sam, "m1", laptop))
        val who = PhoneAccess.operator(sam.id)
        val said = PhoneAccess.explain(Msg.AccessExplain(set = Msg.AccessTry(who = who, level = "baude_read")), null)
        assertEquals(listOf(who, "none", "baude_read"), said.changes!!.single().let { listOf(it.who, it.was, it.now) })
        assertEquals(Level.NONE, PhoneAccess.level(From("m1")))
    }

    @Test fun givenOldRulesWhenMigratedThenEverybodyIsEachMachineKnownByNameAndNobodyElse() {
        val rules = JSONObject().put("shell", JSONObject().put("who", "chosen").put("members", JSONArray(listOf("m1"))))
        val levels = PhoneAccess.migrated(rules, setOf("m1", "m2"))
        assertEquals(mapOf("machine:m1" to Level.HOST_WRITE, "machine:m2" to Level.BAUDE_WRITE), levels)
    }

    @Test fun givenAnOperatorWithNoColourWhenDrawnThenItsTheOneEveryAppPicks() {
        // (client-core's color_of, FNV-1a: "a" is 0xe40c292c, the fifth of eight)
        assertEquals(hexColor(People.COLORS[(0xe40c292cL % 8).toInt()]), People.colorOf("a", null))
    }

    @Test fun givenTwoHostsUsageWhenAddedUpThenCacheReadsArentCountedAndWhatsNotRecordedIsLast() {
        fun day(d: String, n: Int, cached: Int) = Msg.TelemetryDay(day = d, tokens = n, cacheRead = cached)
        val u = Usage(mapOf(
            "a" to Msg.TelemetryUsage(operators = listOf(Msg.TelemetryOperator(operator = "ada", days = listOf(day("2026-12-02", 900, 0), day("2026-12-23", 1100, 1000))),
                Msg.TelemetryOperator(operator = "sam", days = listOf(day("2026-12-24", 300, 0)))), rate = listOf(Msg.TelemetryRate(at = 6000, operator = "ada", tokens = 600))),
            "b" to Msg.TelemetryUsage(days = listOf(day("2026-12-25", 5000, 0)))))
        val today = java.time.LocalDate.parse("2026-12-25")
        assertEquals(listOf("sam" to 300L, "ada" to 100L, null to 5000L), u.leaders(Usage.Period.WEEK, today).map { it.whose to it.tokens })
        assertEquals(6300L, u.total(Usage.Period.MONTH, today))
        assertEquals(600L, u.minutes(6030).last().sum())
        assertEquals(Usage.MINUTES, u.minutes(6030).size)
    }
}
