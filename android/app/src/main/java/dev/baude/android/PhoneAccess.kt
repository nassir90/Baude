package dev.baude.android

import org.json.JSONObject
import java.io.File
import java.util.UUID

/** What somebody may do on a host: one ladder, each rung containing those before it (Grant's level). */
enum class Level(val wire: String) {
    NONE("none"), BAUDE_READ("baude_read"), HOST_READ("host_read"), BAUDE_WRITE("baude_write"), HOST_WRITE("host_write");

    val said: String get() = when (this) {
        NONE -> Wording.Access.levelNone
        BAUDE_READ -> Wording.Access.levelBaudeRead
        HOST_READ -> Wording.Access.levelHostRead
        BAUDE_WRITE -> Wording.Access.levelBaudeWrite
        HOST_WRITE -> Wording.Access.levelHostWrite
    }
    val means: String get() = when (this) {
        NONE -> Wording.Access.meansNone
        BAUDE_READ -> Wording.Access.meansBaudeRead
        HOST_READ -> Wording.Access.meansHostRead
        BAUDE_WRITE -> Wording.Access.meansBaudeWrite
        HOST_WRITE -> Wording.Access.meansHostWrite
    }
    internal val can: String get() = when (this) {
        NONE -> Wording.Access.canSee
        BAUDE_READ -> Wording.Access.canBaudeRead
        HOST_READ -> Wording.Access.canHostRead
        BAUDE_WRITE -> Wording.Access.canBaudeWrite
        HOST_WRITE -> Wording.Access.canHostWrite
    }

    companion object {
        fun of(wire: String?): Level? = entries.firstOrNull { it.wire == wire }
    }
}

/** What somebody may do with one chat (Share's level). */
enum class ShareLevel(val wire: String) {
    READ("read"), ASK("ask"), WRITE("write");

    val said: String get() = when (this) {
        READ -> Wording.Access.shareRead
        ASK -> Wording.SideQuestions.ask
        WRITE -> Wording.Access.shareWrite
    }
    val means: String get() = when (this) {
        READ -> Wording.Access.shareMeansRead
        ASK -> Wording.Access.shareMeansAsk
        WRITE -> Wording.Access.shareMeansWrite
    }
    internal val can: String get() = when (this) {
        READ -> Wording.Access.canShareRead
        ASK -> Wording.Access.canShareAsk
        WRITE -> Wording.Access.canShareWrite
    }

    companion object {
        fun of(wire: String?): ShareLevel? = entries.firstOrNull { it.wire == wire }
    }
}

/** Who may do what on this phone as a host: its owner (its operator) and this app everything, everybody else what
 * they're granted by name, the highest that applies (docs/operators-design.md). Who somebody is comes from the tunnel
 * they came by: the member that signed it, and the operator whose card that member has shown. An unsigned one is
 * nobody. Kept in phone/access.json, each change in phone/access-log.jsonl; a chat's shares are in its meta. The same
 * code answers what a change would do (explain) and enforces it. */
object PhoneAccess {
    const val EVERY = "operators" // (every operator admitted here: one with a level of their own)
    private const val ONLY = "only" // (the log's was and now, of a change to whether only those it's shared with may read a chat)
    private val grants = LinkedHashMap<String, Msg.Grant>()
    private var file: File? = null
    private var logFile: File? = null

    // ---- who

    fun operator(id: String) = "operator:$id"
    fun machine(id: String) = "machine:$id"

    /** Who names somebody a rule can be for? */
    private fun isWho(who: String?) = who == EVERY || who != null &&
        (who.startsWith("operator:") || who.startsWith("machine:")) && isId(who.substringAfter(":"))

    /** Those a member counts as: its operator, and itself (a level set for the machine by name is its own whoever it
     * acts for). */
    private fun whos(member: String): List<String> = listOfNotNull(Operators.of(member)?.let(::operator), machine(member))

    /** Whose doing head's is: the operator a chat there acts for, where its machine could do it all here anyway (one with
     * less could name anybody), else its machine's own; null: nobody known. */
    fun who(head: Head): String? {
        val member = head.origin ?: return Operators.id
        return head.acting?.takeIf { head.verified && rules().of(member) == Level.HOST_WRITE } ?: Operators.of(member)
    }

    /** Whose somebody's drafts and read marks are: one operator's on all their machines, or a machine's with none; null,
     * this phone's own (while it has no operator, whoever has Host Write here). */
    fun person(head: Head): String? {
        val member = head.origin ?: return null
        val who = who(head)
        val own = if (Operators.id != null) who == Operators.id else level(head) == Level.HOST_WRITE
        return if (own) null else who?.let(::operator) ?: machine(member)
    }

    /** The same of whoever started a chat (starter's). */
    private fun person(by: String): String? {
        val member = by.takeIf { it.startsWith("machine:") }?.substringAfter(":")
        val op = if (member != null) Operators.of(member) else by.substringAfter(":")
        val own = if (Operators.id != null) op == Operators.id
            else rules().let { r -> member?.let { r.of(it) } ?: r.level(by) } == Level.HOST_WRITE
        return if (own) null else op?.let(::operator) ?: by
    }

    // ---- a host's levels and a chat's shares, as rules (what's kept, or a change tried)

    private class Rules(val levels: Map<String, Level>) {
        fun admits(who: String) = who.startsWith("operator:") && who in levels

        fun level(who: String): Level {
            if (Operators.id != null && who == operator(Operators.id!!)) return Level.HOST_WRITE
            return maxOf(levels[who] ?: Level.NONE, levels[EVERY]?.takeIf { who == EVERY || admits(who) } ?: Level.NONE)
        }

        /** who's level on a chat, from their host level (on) and its shares. started: they started it. */
        fun chat(who: String, on: Level, shares: Map<String, ShareLevel>, only: Boolean, started: Boolean): ShareLevel? {
            if (on == Level.HOST_WRITE || started) return ShareLevel.WRITE
            return listOfNotNull(shares[who], shares[EVERY]?.takeIf { who == EVERY || admits(who) },
                ShareLevel.READ.takeIf { on >= Level.HOST_READ || on >= Level.BAUDE_READ && !only },
                ShareLevel.ASK.takeIf { on >= Level.BAUDE_WRITE && !only }).maxOrNull()
        }
    }

    private fun rules() = synchronized(this) { Rules(grants.mapValues { Level.of(it.value.level) ?: Level.NONE }) }

    private fun Rules.of(member: String) = whos(member).maxOf { level(it) }

    /** What head may do here. One acting for another operator than its machine's (a chat of theirs, as its tunnel's
     * signature says) has the lower of the two, and never more than that chat's own agent may (most). */
    fun level(head: Head): Level = level(head, rules())

    private fun level(head: Head, r: Rules): Level {
        val member = head.origin ?: return Level.HOST_WRITE
        if (!head.verified) return Level.NONE
        val own = minOf(r.of(member), head.most ?: Level.HOST_WRITE)
        val acting = acting(head) ?: return own
        return minOf(own, r.level(operator(acting)))
    }

    /** The operator head acts for, where it isn't its machine's own. */
    private fun acting(head: Head): String? = head.acting?.takeIf { it != Operators.of(head.origin) }

    /** What head may do with a chat (its meta): null, nothing, not even that it's there. */
    fun chat(head: Head, meta: JSONObject): ShareLevel? {
        val member = head.origin ?: return ShareLevel.WRITE
        if (!head.verified) return null
        val r = rules()
        val (shares, only) = shares(meta)
        val starter = starter(meta)
        fun of(whos: List<String>): ShareLevel? {
            val on = whos.maxOf { r.level(it) }
            return whos.mapNotNull { w -> r.chat(w, on, shares, only, w == starter && theirs(meta, on)) }.maxOrNull()
        }
        val acting = acting(head)?.let(::operator)
        val by = meta.optJSONObject("started_by")?.takeIf { it.optBoolean("verified") }
        val itself = by != null && by.str("id") == member && by.str("acting") == head.acting // (one a chat like it started)
        val least = if (itself && head.acting != null && level(head, r) >= Level.BAUDE_WRITE) ShareLevel.WRITE
            else listOfNotNull(whos(member), acting?.let(::listOf)).minOf { of(it) ?: return null }
        val most = when (head.most) {
            Level.NONE -> return null
            Level.BAUDE_READ, Level.HOST_READ -> ShareLevel.READ
            // (a sandboxed agent of somebody's with Host Write: this phone's agents have no sandbox, so writing to one
            // would be its way out)
            Level.BAUDE_WRITE -> if (r.of(member) < Level.HOST_WRITE || acting != null && r.level(acting) < Level.HOST_WRITE ||
                itself && Level.of(by!!.str("most")).let { it != null && it <= Level.BAUDE_WRITE }) ShareLevel.WRITE else ShareLevel.ASK
            Level.HOST_WRITE, null -> ShareLevel.WRITE
        }
        return minOf(least, most)
    }

    /** What an operator may do here, by their own name. */
    fun levelOf(operator: String): Level = rules().level(operator(operator))

    /** Is a chat its starter's (who, at level on): one they may start, or a side question of theirs? */
    private fun theirs(meta: JSONObject, on: Level) = on >= Level.BAUDE_WRITE || meta.optBoolean("ephemeral")

    /** Did head start the chat? */
    fun started(head: Head, meta: JSONObject): Boolean = head.origin == null ||
        head.verified && acting(head) == null && starter(meta) in whos(head.origin!!)

    /** Is a chat head's to share and delete: it started it and may still start them, or it has Host Write? */
    fun owns(head: Head, meta: JSONObject): Boolean = level(head).let { it == Level.HOST_WRITE || it >= Level.BAUDE_WRITE && started(head, meta) }

    /** Was a chat begun by somebody other than who's at head (null: this phone's own)? */
    fun othersChat(head: Head?, meta: JSONObject): Boolean = starter(meta)?.let { person(it) } != head?.let { person(it) }

    /** Who started a chat, as rules name them; null: this phone's own. */
    fun starter(meta: JSONObject): String? = meta.str("operator")?.let { return if (it == Operators.id) null else operator(it) }
        ?: meta.optJSONObject("started_by")?.takeIf { it.optBoolean("verified") }?.str("id")?.let(::machine)

    /** May head see anything here at all: a level, or a chat shared with it? */
    fun seesAny(head: Head, chats: List<JSONObject>) = level(head) > Level.NONE || chats.any { chat(head, it) != null }

    fun refused(req: Any?, level: Level): JSONObject = WireCheck.refused(WireCheck.DENIED, req,
        Wording.Access.needs(level = level.said, host = PhoneHost.name)).put("denied", level.wire)

    /** What a chat's refusal says is needed: what gives as much on the host. */
    fun refused(req: Any?, share: ShareLevel): JSONObject =
        refused(req, if (share == ShareLevel.READ) Level.BAUDE_READ else if (share == ShareLevel.ASK) Level.BAUDE_WRITE else Level.HOST_WRITE)

    // ---- kept

    @Synchronized fun start(root: File) {
        file = File(root, "access.json")
        logFile = File(root, "access-log.jsonl")
        grants.clear()
        val kept = if (!file!!.exists()) null else try { JSONObject(file!!.readText()) } catch (_: Exception) {
            return // (there, and not to be read: nobody but its owner, and it's left to be mended. As no rules, it'd be
        }          // everybody's)
        if (kept?.has("grants") == true) {
            for (g in kept.optJSONArray("grants").list().map { Msg.Grant.from(it) })
                if (isWho(g.who) && Level.of(g.level) != null) grants[g.who!!] = g
            return
        }
        // (rules from before the ladder: each member they let do something, by name, at the highest level they really
        // reached. A phone with no file had the old defaults, which let everybody do all but change the rules.)
        if (kept != null) file!!.copyTo(File(root, "access-before-operators.json"), overwrite = true)
        for ((who, level) in migrated(kept?.optJSONObject("rules") ?: JSONObject(), PhoneLink.pinned()))
            grants[who] = Msg.Grant(who = who, level = level.wire, by = null, at = now())
        save()
    }

    private val REACHED = listOf(Level.HOST_WRITE to listOf("shell", "access_write"),
        Level.BAUDE_WRITE to listOf("spawn", "manage_write", "providers"), Level.HOST_READ to listOf("kube_read", "docker_read", "databases"),
        Level.BAUDE_READ to listOf("browser_read", "browser_write", "model_files", "manage_read", "kube_write", "docker_write",
            "subscriptions_read", "subscriptions_write", "access_read"))

    /** The old rules (name: {who, members}; a capability's before it was split, both its sides') as levels. What
     * "everybody" had goes to each member known (a key pinned) by name: never to whoever comes next. */
    internal fun migrated(rules: JSONObject, known: Set<String>): Map<String, Level> {
        fun rule(name: String): JSONObject? {
            val cap = name.removeSuffix("_read").removeSuffix("_write")
            return rules.optJSONObject(name) ?: rules.optJSONObject(cap)?.takeIf { cap != "access" || name == "access_write" }
        }
        fun lets(name: String, member: String) = when (rule(name)?.optString("who") ?: if (name == "access_write") "nobody" else "everybody") {
            "everybody" -> member in known
            "chosen" -> members(rule(name)).contains(member)
            else -> false
        }
        val named = REACHED.flatMap { it.second }.flatMap { members(rule(it)) }
        return (known + named).filter { it != PhoneHost.id }.mapNotNull { m ->
            REACHED.firstOrNull { (_, names) -> names.any { lets(it, m) } }?.let { machine(m) to it.first }
        }.toMap(LinkedHashMap())
    }

    private fun members(rule: JSONObject?) = rule?.optJSONArray("members")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty().filter(::isId)

    /** A chat's own old rules as its shares: those chosen to read or write it, and only them. (Everybody's: the
     * host's levels, as with none.) */
    fun migrateChat(meta: JSONObject): Boolean {
        val old = meta.optJSONObject("access") ?: return false
        if (old.has("shares") || old.has("only")) return false
        val read = if (old.has("who")) old else old.optJSONObject("manage_read")
        val write = if (old.has("who")) old else old.optJSONObject("manage_write")
        meta.remove("access")
        val shares = LinkedHashMap<String, Msg.Share>()
        for ((rule, level) in listOf(read to ShareLevel.READ, write to ShareLevel.WRITE))
            if (rule?.optString("who") == "chosen") for (m in members(rule)) shares[machine(m)] = Msg.Share(who = machine(m), level = level.wire, at = now())
        keepShares(meta, shares.values.toList(), read != null && read.optString("who") != "everybody")
        return true
    }

    private fun save() {
        val f = file ?: return
        val tmp = File(f.path + ".new")
        tmp.writeText(JSONObject().put("grants", org.json.JSONArray(grants.values.map { it.json() })).toString())
        tmp.renameTo(f)
    }

    private fun now() = System.currentTimeMillis() / 1000.0

    private fun shares(meta: JSONObject): Pair<Map<String, ShareLevel>, Boolean> = chatOf(meta).let { c ->
        c.shares.orEmpty().mapNotNull { s -> ShareLevel.of(s.level)?.let { s.who.orEmpty() to it } }.toMap() to (c.only == true) }

    /** A chat's shares, as its meta keeps them. */
    fun chatOf(meta: JSONObject): Msg.AccessChat = meta.optJSONObject("access")?.let { Msg.AccessChat.from(it) }
        ?: Msg.AccessChat(shares = emptyList(), only = false)

    private fun keepShares(meta: JSONObject, shares: List<Msg.Share>, only: Boolean) {
        if (shares.isEmpty() && !only) meta.remove("access")
        else meta.put("access", Msg.AccessChat(shares = shares, only = only).json())
    }

    // ---- changed

    /** access_set's change made: what the log keeps of it, or null if it isn't one. meta: the chat's it's to (null: the
     * host's own); undone: the change it puts back. */
    fun set(by: Head, r: Msg.AccessSet, meta: JSONObject?, undoes: String? = null): Msg.AccessChange? = set(who(by), r, meta, undoes)

    @Synchronized private fun set(author: String?, r: Msg.AccessSet, meta: JSONObject?, undoes: String?): Msg.AccessChange? {
        val who = if (r.only != null) "" else r.who
        val was: String?
        val now: String?
        if (r.only != null) {
            val c = chatOf(meta ?: return null)
            was = ONLY.takeIf { c.only == true }
            now = ONLY.takeIf { r.only }
            keepShares(meta, c.shares.orEmpty(), r.only)
        } else {
            if (!isWho(who) || Operators.id?.let { who == operator(it) } == true) return null // (an owner's never refused)
            if (meta != null) {
                now = r.share as? String
                if (now != null && ShareLevel.of(now) == null || r.level is String) return null
                val c = chatOf(meta)
                was = c.shares.orEmpty().firstOrNull { it.who == who }?.level
                keepShares(meta, c.shares.orEmpty().filter { it.who != who } +
                    listOfNotNull(now?.let { Msg.Share(who = who, level = it, by = author, at = now()) }), c.only == true)
            } else {
                now = r.level as? String
                if (now != null && Level.of(now) == null || r.share is String) return null
                was = grants[who]?.level
                if (now == null) grants.remove(who) else grants[who!!] = Msg.Grant(who = who, level = now, by = author, at = now())
                save()
            }
        }
        return Msg.AccessChange(id = UUID.randomUUID().toString(), at = now(), by = author, session = meta?.optString("id"),
            title = meta?.str("title"), who = who, was = was, now = now, undoes = undoes, only = true.takeIf { r.only != null })
            .also { logFile?.appendText(it.json().toString() + "\n") }
    }

    /** A machine let go of here: what its own id was given goes too, on the phone (meta: null) or of a chat, as another
     * could come by the id. Whether it had been given any. */
    @Synchronized fun unlinked(member: String, meta: JSONObject? = null): Boolean {
        val who = machine(member)
        val given = if (meta == null) who in grants else chatOf(meta).shares.orEmpty().any { it.who == who }
        return given && set(Operators.id, Msg.AccessSet(who = who), meta, null) != null
    }

    /** What put a change back is, as an access_set of its own. */
    fun undoing(id: String): Msg.AccessSet? = log().firstOrNull { it.id == id }?.let { c -> when {
        c.only == true -> Msg.AccessSet(session = c.session, only = c.was == ONLY)
        c.session != null -> Msg.AccessSet(session = c.session, who = c.who, share = c.was)
        else -> Msg.AccessSet(who = c.who, level = c.was)
    } }

    /** The changes made, the latest first (a chat's: session). */
    fun log(session: String? = null): List<Msg.AccessChange> = try {
        logFile?.takeIf { it.exists() }?.readLines().orEmpty().asReversed().asSequence()
            .mapNotNull { try { Msg.AccessChange.from(JSONObject(it)) } catch (_: Exception) { null } }
            .filter { session == null || it.session == session }.take(LOGGED).toList()
    } catch (_: java.io.IOException) { emptyList() }

    private const val LOGGED = 200

    // ---- said

    private fun nameOf(who: String): String = when {
        who == EVERY -> Wording.Access.everyOperator
        who.startsWith("operator:") -> who.substringAfter(":").let { id -> Operators.list().firstOrNull { it.id == id }?.name ?: id.take(8) }
        else -> PhoneLink.nameOf(who.substringAfter(":"))
    }

    /** As the wire's AccessState has it, for head. */
    fun state(head: Head): Msg.AccessState {
        val g = synchronized(this) { grants.values.toList() }
        val level = level(head)
        val named = g.mapNotNull { it.who?.takeIf { w -> w.startsWith("machine:") }?.substringAfter(":") }
        val machines = (PhoneLink.members() + PhoneLink.pinned()).filter { Operators.of(it) == null } + named
        return Msg.AccessState(host = PhoneHost.name, owner = Operators.id, grants = g, operators = Operators.list(),
            machines = machines.filter { it != PhoneHost.id }.distinct().map { Msg.AccessMember(id = it, name = PhoneLink.nameOf(it)) },
            level = level.wire, editable = level == Level.HOST_WRITE)
    }

    /** Everybody a host's rules are about: its owner, each somebody granted, and those it knows of. */
    private fun people(r: Rules, shares: Map<String, ShareLevel>): List<String> = (listOfNotNull(Operators.id?.let(::operator)) + r.levels.keys +
        shares.keys + Operators.list().map { operator(it.id.orEmpty()) } +
        PhoneLink.members().filter { Operators.of(it) == null && it != PhoneHost.id }.map(::machine)).distinct()

    /** access_explain: who may do what here, or with a chat (meta), and why; with a change tried, what it'd do to each.
     * Nothing's kept. */
    fun explain(ask: Msg.AccessExplain, meta: JSONObject?): Msg.AccessExplained {
        val now = rules()
        val (shares, only) = meta?.let { shares(it) } ?: (emptyMap<String, ShareLevel>() to false)
        val t = ask.set
        val then = if (t != null && meta == null && t.who != null) Rules(with(now.levels, t.who, Level.of(t.level as? String))) else now
        val thenShares = if (t != null && meta != null && t.who != null) with(shares, t.who, ShareLevel.of(t.share as? String)) else shares
        val thenOnly = if (meta != null) t?.only ?: only else false
        val title = meta?.str("title")
        val starter = meta?.let { starter(it) }
        val all = people(then, thenShares).union(people(now, shares)).filter { ask.who == null || it == ask.who }
        fun chat(who: String, r: Rules, s: Map<String, ShareLevel>, o: Boolean) =
            r.chat(who, r.level(who), s, o, who == starter && theirs(meta!!, r.level(who)))
        val who = all.map { w ->
            if (meta == null) now.level(w).let { l -> Msg.AccessWho(who = w, name = nameOf(w), level = l.wire, why = why(w, now),
                can = can(l), cannot = Level.entries.filter { it > l }.map { it.can }) }
            else chat(w, now, shares, only).let { l -> Msg.AccessWho(who = w, name = nameOf(w), level = l?.wire ?: Level.NONE.wire,
                why = whyChat(w, now, shares, w == starter), can = can(l), cannot = ShareLevel.entries.filter { l == null || it > l }.map { it.can }) }
        }.sortedByDescending { p -> if (meta == null) Level.of(p.level)!!.ordinal else ShareLevel.of(p.level)?.ordinal ?: -1 }
        val changes = if (t == null) null else all.mapNotNull { w ->
            val (a, b) = if (meta == null) now.level(w).let { it.wire to can(it) } to then.level(w).let { it.wire to can(it) }
                else chat(w, now, shares, only).let { (it?.wire ?: Level.NONE.wire) to can(it) } to
                    chat(w, then, thenShares, thenOnly).let { (it?.wire ?: Level.NONE.wire) to can(it) }
            if (a.first == b.first) null else Msg.AccessDiff(who = w, name = nameOf(w), session = meta?.optString("id"), title = title,
                was = a.first, now = b.first, gains = b.second - a.second.toSet(), loses = a.second - b.second.toSet())
        }
        val warnings = listOfNotNull(if (meta != null && (t == null || ShareLevel.of(t.share as? String) == ShareLevel.WRITE))
            Wording.Access.warnNoSandbox(chat = title ?: Wording.Common.untitled) else null)
        return Msg.AccessExplained(host = PhoneHost.name, people = who, changes = changes, warnings = warnings)
    }

    private fun <T> with(m: Map<String, T>, who: String, v: T?): Map<String, T> = if (v == null) m - who else m + (who to v)

    private fun can(l: Level) = Level.entries.filter { it <= l && (it != Level.NONE || l == Level.NONE) }.map { it.can }

    private fun can(l: ShareLevel?) = ShareLevel.entries.filter { l != null && it <= l }.map { it.can }

    private fun why(who: String, r: Rules): String = when {
        Operators.id != null && who == operator(Operators.id!!) -> Wording.Access.whyOwner
        r.levels[who] != null && r.levels[who] == r.level(who) -> Wording.Access.whyGrant
        r.level(who) > Level.NONE -> Wording.Access.whyEvery
        else -> Wording.Access.whyNone
    }

    private fun whyChat(who: String, r: Rules, shares: Map<String, ShareLevel>, started: Boolean): String {
        val on = r.level(who)
        return when {
            Operators.id != null && who == operator(Operators.id!!) -> Wording.Access.whyOwner
            on == Level.HOST_WRITE -> Wording.Access.whyHost(level = on.said)
            started && on == Level.BAUDE_WRITE -> Wording.Access.whyStarted
            shares[who] != null -> Wording.Access.whyShare
            on > Level.NONE -> Wording.Access.whyHost(level = on.said)
            else -> Wording.Access.whyNone
        }
    }
}
