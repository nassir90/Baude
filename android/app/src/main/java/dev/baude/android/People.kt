package dev.baude.android

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Somebody, as they're drawn everywhere: id null, an app on a machine with no operator, by its machine's name. */
class Person(val id: String?, val name: String, val color: Color, val operator: Msg.Operator?, val me: Boolean) {
    /** "Ada (you)", or a name as it is. */
    val named: String get() = if (me) Wording.Operators.youNamed(name = name) else name
}

object People {
    /** The colours an operator with none picked has one of, by their id, the same in every app (client-core's
     * operators::COLORS). */
    val COLORS = listOf("#257DE0", "#F47230", "#00B894", "#F2A600", "#EE7FAC", "#008A17", "#6A4CE2", "#EC4647")

    /** COLORS as a chart on a dark ground draws them. */
    private val ON_DARK = listOf("#338CED", "#E76624", "#00A888", "#D28E05", "#E24D8B", "#0AAC23", "#9887EF", "#EB6263")

    /** An operator's colour as a chart's mark: one of COLORS takes its step for a dark ground (client-core's mark_color). */
    fun markOf(color: Color, dark: Boolean): Color = COLORS.indexOfFirst { dark && hexColor(it) == color }.let { if (it < 0) color else hexColor(ON_DARK[it])!! }

    /** An operator's colour: their own, else one by their id (FNV-1a over it). */
    fun colorOf(id: String, own: String?): Color {
        own?.takeIf { it.length == 7 }?.let(::hexColor)?.let { return it }
        var h = 0x811c9dc5L
        for (b in id.toByteArray(Charsets.UTF_8)) h = ((h xor (b.toLong() and 0xff)) * 0x01000193L) and 0xffffffffL
        return hexColor(COLORS[(h % COLORS.size).toInt()])!!
    }

    /** An operator by their id; one not known here by the name said of them, else their id's start. known: more of
     * them than the mesh has said (a host's own list). */
    fun of(id: String, said: String? = null, known: List<Msg.Operator> = emptyList()): Person {
        val o = Operators.person(id) ?: known.firstOrNull { it.id == id }
        return Person(id, o?.name?.ifBlank { null } ?: said?.ifBlank { null } ?: id.take(8), colorOf(id, o?.color), o, Operators.isMe(id))
    }

    /** A machine's name by its member id; null: not one this phone knows. */
    fun machineNamed(member: String): String? = Mesh.members[member]?.first?.name?.ifBlank { null }
        ?: Mesh.connOfHost(member)?.takeIf { it in Mesh.states }?.let { Mesh.label(it) }
        ?: PhoneLink.nameOf(member).takeIf { it != member.take(8) }

    fun machine(member: String): String = machineNamed(member) ?: PhoneLink.nameOf(member)
}

/** An operator's face: their picture, else their initials on their colour. */
@Composable
fun Face(p: Person, size: Dp, modifier: Modifier = Modifier) {
    Box(modifier) { Avatar(p.name, Operators.picture(p.operator), size, p.color) }
}

/** Who else is in each host's chats and writing in them, as its host says (the presence event: everyone at it, all of
 * it each time), and what this phone says of itself (presence_set, to the host of each chat in front). It lives with
 * the connection: nothing's kept. */
object Presences {
    /** Somebody else in a chat. */
    class Here(val person: Person, val typing: Boolean, val since: Double)

    private val people = mutableStateMapOf<String, List<Msg.Presence>>() // (a connection's id: everyone at its host)
    private var front = mapOf<String, String>()    // (a connection's id: the chat in front on its host)
    private val said = HashMap<String, String?>()  // (what each connection up now was last told)
    private var typing: Pair<String, Long>? = null // (the chat being written in, "conn/sid", and when that was last said)
    private const val TYPING_AGAIN_MS = 3000L      // (its host lets go of it 6 s after it was last said)

    fun heard(conn: String, now: Msg.PresenceNow) { people[conn] = now.people.orEmpty() }

    /** A connection's state changed: down, nobody's known to be there; up, it's told what's in front. */
    fun changed(c: Connection) {
        if (c.state != "up") {
            people.remove(c.id)
            said.remove(c.id)
        } else tell()
    }

    /** Everyone else with a chat in front, once each however many apps they have it open in, whoever came first first.
     * Machines with no operator are told apart only by those who have one: to anybody else they're all you. */
    fun others(conn: String, sid: String): List<Here> {
        val all = people[conn] ?: return emptyList()
        val me = Operators.me(conn)
        return all.filter { p -> p.session == sid && p.member != PhoneHost.id && if (p.operator != null) p.operator != me else me != null }
            .groupBy { it.operator ?: it.member }.values.map { same ->
                val p = same.first()
                val person = p.operator?.let { People.of(it, p.name) } ?: (p.name ?: People.machine(p.member.orEmpty())).let {
                    Person(null, it, People.colorOf(p.member.orEmpty(), null), null, false) }
                Here(person, same.any { it.typing == true }, same.minOf { it.since?.toDouble() ?: 0.0 })
            }.sortedWith(compareBy({ it.since }, { it.person.name }))
    }

    /** The chats in front (each its connection's id and its own), none while the app isn't. */
    fun look(chats: List<Pair<String, String>>) {
        front = chats.asReversed().toMap() // (one a host: the first pane's)
        typing = typing?.takeIf { t -> front.any { (c, s) -> "$c/$s" == t.first } }
        tell()
    }

    private fun tell() {
        for (c in Mesh.states.values.toList()) {
            if (c.state != "up" || said[c.id] == front[c.id] || !takes(c.info, Op.PRESENCE_SET)) continue
            said[c.id] = front[c.id]
            c.send(Msg.PresenceSet(session = front[c.id]).json())
        }
    }

    private fun tellTyping(conn: String, sid: String, on: Boolean) {
        if (front[conn] != sid || !takes(conn, Op.PRESENCE_SET)) return
        Mesh.conn(conn)?.takeIf { it.state == "up" }?.send(Msg.PresenceSet(session = sid, typing = on).json())
    }

    /** Something was written in a chat's box: said as it starts, and every 3 seconds of it. */
    fun typed(conn: String, sid: String) {
        val now = SystemClock.elapsedRealtime()
        if (front[conn] != sid || typing?.let { it.first == "$conn/$sid" && now - it.second < TYPING_AGAIN_MS } == true) return
        typing = "$conn/$sid" to now
        tellTyping(conn, sid, true)
    }

    /** The box was emptied, sent or left: said at once. */
    fun stopped(conn: String, sid: String) {
        if (typing?.first != "$conn/$sid") return
        typing = null
        tellTyping(conn, sid, false)
    }

    /** "Sam is here". */
    fun hereLine(here: List<Here>): String? = when (here.size) {
        0 -> null
        1 -> Wording.Operators.here(name = here[0].person.name)
        2 -> Wording.Operators.hereTwo(first = here[0].person.name, second = here[1].person.name)
        else -> Wording.Operators.hereMore(first = here[0].person.name, second = here[1].person.name, n = here.size - 2)
    }

    /** "Sam is typing". */
    fun typingLine(here: List<Here>): String? = here.filter { it.typing }.let { t -> when (t.size) {
        0 -> null
        1 -> Wording.Operators.typing(name = t[0].person.name)
        2 -> Wording.Operators.typingTwo(first = t[0].person.name, second = t[1].person.name)
        else -> Wording.Operators.typingMore(n = t.size)
    } }
}

/** The faces of everyone else in a chat, overlapped, three at most, then how many more; nothing with nobody there. */
@Composable
fun PresenceFaces(conn: String, sid: String, size: Dp, modifier: Modifier = Modifier) {
    val here = Presences.others(conn, sid)
    if (here.isEmpty()) return
    val c = LocalBaude.current
    Row(modifier.semantics { contentDescription = Presences.hereLine(here).orEmpty() }, verticalAlignment = Alignment.CenterVertically) {
        for ((i, h) in here.take(FACES).withIndex()) // (each ringed in the ground's colour, over the one before)
            Box(Modifier.offset(x = -(size / 4) * i).clip(CircleShape).background(c.frame).padding(1.5.dp)) { Face(h.person, size) }
        if (here.size > FACES) Text("+${here.size - FACES}", style = Type.caption, color = c.dim, maxLines = 1)
    }
}

private const val FACES = 3

/** "Sam is typing", over the box, with their face; nothing while nobody is. */
@Composable
fun TypingLine(chat: Chat) {
    val here = Presences.others(chat.hostId, chat.sid).filter { it.typing }
    val line = Presences.typingLine(here) ?: return
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().padding(horizontal = Gap.chatH), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for (h in here.take(FACES)) Face(h.person, 16.dp.icon)
        Text(line, style = Type.caption, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** What you may do on each host, as it last said (access's level): asked as its connection comes up. */
object Levels {
    private val known = mutableStateMapOf<String, Level>()

    /** Null: not said (an older host, one just reached). It isn't held back: it refuses what it won't do, with why. */
    fun of(conn: String): Level? = if (conn == "phone" || Mesh.conn(conn)?.place is Place.Direct) Level.HOST_WRITE else known[conn]

    fun has(conn: String, level: Level): Boolean = of(conn)?.let { it >= level } ?: true

    fun changed(c: Connection) {
        if (c.place !is Place.Member) return
        if (c.state != "up") { known.remove(c.id); return }
        if (takes(c.info, Op.ACCESS_EXPLAIN)) Mesh.ask(c.id, Msg.Access().json()) { r -> // (a host with the ladder)
            Level.of(Msg.AccessReply.from(r).state?.level)?.let { known[c.id] = it }
        }
    }

    /** Is a chat its owner's, you: one you started where you may still start them, or any with Host Write? Sharing it, moving
     * it to the Trash and taking it back to an earlier message are its owner's: a Write share isn't enough. */
    fun owns(conn: String, s: Msg.Session?): Boolean = has(conn, Level.HOST_WRITE) ||
        has(conn, Level.BAUDE_WRITE) && Operators.isMe(s?.operator, conn)

    /** Are the agents you start on a host held in a sandbox there: you've less than Host Write? */
    fun held(conn: String?): Boolean = conn != null && !has(conn, Level.HOST_WRITE)

    /** The modes a held agent may be in: those that ask before what its sandbox doesn't keep in. */
    private val HELD_MODES = setOf("default", "acceptEdits", "plan")

    fun modes(conn: String?, all: List<Pair<String, String>>) = if (held(conn)) all.filter { it.first in HELD_MODES } else all

    /** The mode to start a chat on a host in, of the one wanted. */
    fun mode(conn: String?, wanted: String = "auto") = if (held(conn) && wanted !in HELD_MODES) "default" else wanted

    /** May a held agent run on a model: Claude Code's own, whose sandbox keeps the host's keys from it? */
    fun runs(conn: String?, model: String) = !held(conn) || program(model) == "claude" && providerOf(model) == null

    /** May you write in an open chat: as its host lists it, and as it said when it was attached to? */
    fun writes(chat: Chat): Boolean = chat.chrome.writes.value && can(Mesh.session(chat.hostId, chat.sid)) == ShareLevel.WRITE

    /** What you may do with a chat, as its host lists it: one that doesn't say takes everything, as it did. */
    fun can(s: Msg.Session?): ShareLevel = ShareLevel.of(s?.can) ?: ShareLevel.WRITE
}
