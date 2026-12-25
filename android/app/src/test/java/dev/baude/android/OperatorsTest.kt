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

    private val folder = PhoneHost.javaClass.getDeclaredField("root").apply { isAccessible = true }
    private val was: Any? = folder.get(PhoneHost)

    @Before fun up() {
        PhoneHost.id = "phone-member"
        Operators.start(root)
        PhoneAccess.start(root)
    }

    @After fun down() {
        PhoneHost.id = ""
        folder.set(PhoneHost, was) // (a test after this one has no host here, as before it)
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

    @Test fun givenATunnelThatNamesAnotherWhenItsMachineHasLessThanHostWriteThenItsWordIsntTaken() {
        assertTrue(Operators.learn("m1", laptop.key, card(sam, "m1", laptop)))
        grant(PhoneAccess.operator(mina.id), Level.HOST_WRITE)
        grant(PhoneAccess.operator(sam.id), Level.BAUDE_WRITE)
        val head = From("m1", acting = mina.id)
        assertEquals(sam.id, PhoneAccess.who(head))
        assertEquals(PhoneAccess.operator(sam.id), PhoneAccess.person(head))
        assertEquals(Level.BAUDE_WRITE, PhoneAccess.level(head))
        grant(PhoneAccess.operator(sam.id), Level.HOST_WRITE)
        assertEquals(mina.id, PhoneAccess.who(head))
        assertEquals("the least it may do is a chat's, not its machine's", mina.id, PhoneAccess.who(From("m1", acting = mina.id, most = Level.BAUDE_READ)))
        assertEquals("unsigned", sam.id, PhoneAccess.who(From("m1", verified = false, acting = mina.id)))
        assertEquals(mina.id, PhoneAccess.set(head, Msg.AccessSet(who = PhoneAccess.EVERY, level = "baude_read"), null)!!.by)
    }

    @Test fun givenASandboxedAgentOfSomebodyWithHostWriteWhenAChatHereIsntItsOwnThenItMayOnlyAsk() {
        assertTrue(Operators.learn("m1", laptop.key, card(sam, "m1", laptop)))
        grant(PhoneAccess.operator(sam.id), Level.HOST_WRITE)
        grant(PhoneAccess.operator(mina.id), Level.HOST_WRITE)
        fun by(acting: String?, most: String?) = JSONObject().put("operator", sam.id)
            .put("started_by", JSONObject().put("id", "m1").put("verified", true).put("acting", acting).put("most", most))
        val free = by(null, null)
        assertEquals(ShareLevel.WRITE, PhoneAccess.chat(From("m1"), free))
        val held = From("m1", most = Level.BAUDE_WRITE)
        assertEquals(ShareLevel.ASK, PhoneAccess.chat(held, free))
        assertEquals("started by a chat like it", ShareLevel.WRITE, PhoneAccess.chat(held, by(null, "baude_write")))
        assertEquals(ShareLevel.READ, PhoneAccess.chat(From("m1", most = Level.HOST_READ), free))
        assertNull(PhoneAccess.chat(From("m1", most = Level.NONE), free))
        val minas = From("m1", acting = mina.id, most = Level.BAUDE_WRITE)
        assertEquals("another's agent's", ShareLevel.ASK, PhoneAccess.chat(minas, by(null, "baude_write")))
        assertEquals(ShareLevel.WRITE, PhoneAccess.chat(minas, by(mina.id, "baude_write")))
        // (somebody with less writes where it's shared with them, as before)
        grant(PhoneAccess.operator(sam.id), Level.BAUDE_WRITE)
        val minasChat = JSONObject().put("operator", mina.id)
        PhoneAccess.set(From(null), Msg.AccessSet(who = PhoneAccess.operator(sam.id), share = "write"), minasChat)
        assertEquals(ShareLevel.WRITE, PhoneAccess.chat(held, minasChat))
    }

    @Test fun givenItsHelloAndRecordWhenToldThenTheySayItGoesByWhoATunnelActsForAndAnothersIsPassedOn() {
        folder.set(PhoneHost, root)
        assertEquals(true, PhoneLink.hello().json().opt("acts"))
        assertEquals(true, PhoneLink.record().json().getJSONObject("info").opt("acts"))
        fun passed(acts: Any?) = PhoneLink.cut(JSONObject().put("id", "m1").put("seq", 1)
            .put("info", JSONObject().put("id", "m1").put("acts", acts)).put("links", JSONArray()))!!.json().getJSONObject("info")
        assertEquals(true, passed(true).opt("acts"))
        assertFalse(passed(null).has("acts") || passed("yes").has("acts"))
    }

    @Test fun givenAMachineWhenItsKeyIsForgottenThenItsCardAndItsOwnLevelGoToo() {
        val (m, other) = "forgotten-1" to "kept-1"
        assertTrue(PhoneLink.met(m, laptop.key, card(sam, m, laptop)))
        assertTrue(PhoneLink.met(other, den.key, card(mina, other, den)))
        grant(PhoneAccess.operator(sam.id), Level.BAUDE_READ)
        grant(PhoneAccess.machine(m), Level.HOST_WRITE)
        grant(PhoneAccess.machine(other), Level.HOST_READ)
        assertFalse("another key than its own", PhoneLink.met(m, den.key, null))
        PhoneLink.forget(m)
        assertNull(Operators.of(m))
        assertEquals(Level.NONE, PhoneAccess.level(From(m)))
        assertEquals(listOf(mina.id to Level.HOST_READ), listOf(Operators.of(other) to PhoneAccess.level(From(other))))
        assertEquals(listOf(PhoneAccess.machine(m), "host_write", null), PhoneAccess.log().first().let { listOf(it.who, it.was, it.now) })
        Operators.start(root)
        PhoneAccess.start(root)
        assertEquals("kept so", listOf(null, Level.NONE), listOf(Operators.of(m), PhoneAccess.level(From(m))))
        assertTrue("whoever comes by its id next is met anew", PhoneLink.met(m, den.key, null))
        assertEquals(Level.NONE, PhoneAccess.level(From(m)))
        PhoneLink.forget(m)
        // (at load: a card of a member with no key pinned)
        assertTrue(Operators.learn("m1", laptop.key, card(sam, "m1", laptop)))
        Operators.start(root)
        assertEquals(sam.id, Operators.of("m1"))
        Operators.keep(PhoneLink.pinned())
        assertEquals(listOf(null, mina.id), listOf(Operators.of("m1"), Operators.of(other)))
        PhoneLink.forget(other)
    }

    @Test fun givenChatsSharedWithAMachineWhenItsRemovedThenItsSharesGoAndOneAShareNamesKeepsItsKey() {
        val (m, other) = "lent-1" to "lent-2"
        assertTrue(PhoneLink.met(m, laptop.key, null) && PhoneLink.met(other, den.key, null))
        folder.set(PhoneHost, root)
        @Suppress("UNCHECKED_CAST") val sessions = PhoneHost.javaClass.getDeclaredField("sessions").apply { isAccessible = true }
            .get(PhoneHost) as MutableMap<String, PhoneSession>
        fun share(meta: JSONObject, who: String) =
            assertNotNull(PhoneAccess.set(From(null), Msg.AccessSet(session = meta.getString("id"), who = PhoneAccess.machine(who), share = "ask"), meta))
        fun chat(id: String) = JSONObject().put("id", id).put("title", id)
        val (both, untouched, binned) = Triple(chat("both"), chat("untouched"), chat("binned"))
        for (c in listOf(both, binned)) share(c, m)
        for (c in listOf(both, untouched)) share(c, other)
        for (d in listOf("sessions", "trash/binned")) File(root, d).mkdirs()
        val trashed = File(root, "trash/binned/meta.json").apply { writeText(binned.toString()) }
        for (c in listOf(both, untouched)) sessions[c.getString("id")] = PhoneSession(c)
        try {
            assertEquals(ShareLevel.ASK, PhoneAccess.chat(From(m), both))
            val before = PhoneAccess.log().size
            PhoneLink.forget(m)
            fun kept(f: File) = PhoneAccess.chatOf(JSONObject(f.readText())).shares.orEmpty().map { it.who }
            assertEquals(listOf(null, ShareLevel.ASK), listOf(PhoneAccess.chat(From(m), both), PhoneAccess.chat(From(other), both)))
            assertEquals("kept so", listOf<String?>(PhoneAccess.machine(other)), kept(File(root, "sessions/both.json")))
            assertEquals("put back, it isn't shared with it", emptyList<String?>(), kept(trashed))
            assertFalse("not its: left alone", File(root, "sessions/untouched.json").exists())
            val log = PhoneAccess.log()
            assertEquals("each logged", setOf("both", "binned"), log.take(log.size - before).map { it.session }.toSet())
            assertTrue(log.take(2).all { it.who == PhoneAccess.machine(m) && it.was == "ask" && it.now == null })
            assertEquals("only a share names it", setOf(other), PhoneLink.pinned().filter { it in setOf(m, other) }.toSet())
            assertFalse("so another can't come by its id", PhoneLink.met(other, laptop.key, null))
        } finally {
            sessions.clear()
            PhoneLink.forget(other)
        }
    }

    @Test fun givenRulesThatCantBeReadWhenLoadedThenNobodyElseIsLetInAndTheyreLeftAsTheyAre() {
        val m = "pinned-1"
        assertTrue(PhoneLink.met(m, laptop.key, null))
        val f = File(root, "access.json")
        for (broken in listOf("{\"grants\": [{\"who\"", "[]", "null", "")) {
            f.writeText(broken)
            PhoneAccess.start(root)
            assertEquals(broken, Level.NONE, PhoneAccess.level(From(m)))
            assertEquals(Level.HOST_WRITE, PhoneAccess.level(From(null)))
            assertEquals(broken, f.readText())
        }
        f.delete()
        PhoneAccess.start(root)
        assertEquals("none kept yet: what a phone had before", Level.HOST_WRITE, PhoneAccess.level(From(m)))
        PhoneLink.forget(m)
    }

    @Test fun givenAPhoneWithNoOperatorWhenSomebodyWithHostWriteReadsThenThePhonesOwnMarksAreTheirs() {
        assertNull(Operators.id)
        grant(PhoneAccess.machine("m1"), Level.HOST_WRITE)
        grant(PhoneAccess.machine("m2"), Level.HOST_READ)
        assertNull(PhoneAccess.person(From("m1")))
        assertEquals(PhoneAccess.machine("m2"), PhoneAccess.person(From("m2")))
        assertEquals("held to less, it isn't its user", PhoneAccess.machine("m1"), PhoneAccess.person(From("m1", most = Level.HOST_READ)))
        fun by(m: String) = JSONObject().put("started_by", JSONObject().put("id", m).put("verified", true))
        assertFalse(PhoneAccess.othersChat(null, by("m1")) || PhoneAccess.othersChat(From("m1"), JSONObject()) || PhoneAccess.othersChat(From("m2"), by("m2")))
        assertTrue(PhoneAccess.othersChat(null, by("m2")) && PhoneAccess.othersChat(From("m2"), JSONObject()))
        assertTrue(Operators.learn("m2", laptop.key, card(sam, "m2", laptop)))
        assertEquals(PhoneAccess.operator(sam.id), PhoneAccess.person(From("m2")))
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
        // (client-core's test of color_of says the same of the same id)
        assertEquals(hexColor("#EE7FAC"), People.colorOf("sam", null))
    }

    @Test fun givenAnOperatorsColourWhenItsAChartsMarkOnADarkGroundThenOnlyOneOfOursTakesItsStep() {
        val (ours, own) = hexColor("#257DE0")!! to hexColor("#102030")!!
        assertEquals(hexColor("#338CED"), People.markOf(ours, dark = true))
        assertEquals(ours, People.markOf(ours, dark = false))
        assertEquals(own, People.markOf(own, dark = true))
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
