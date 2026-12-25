package dev.baude.android

import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import org.json.JSONObject
import java.io.File
import java.util.Base64

/** An operator's card for a machine (OperatorCard), read: who they are, and the member it's for. Only one that checks
 * is ever made (of): their id is their key's own, their profile and the machine's certificate are signed with it, and
 * the machine itself has signed that it takes them (taken), each over the exact text. */
class Card private constructor(val wire: Msg.OperatorCard, val id: String, val key: String, val name: String, val color: String?,
                               val picture: String?, val at: Double, val member: String, val memberKey: String, val certAt: Double) {
    fun operator(machines: List<String> = emptyList()) = Msg.Operator(id = id, name = name, color = color, picture = picture,
        key = key, machines = machines)

    companion object {
        private const val LONGEST = 4096
        private val checked = object : LinkedHashMap<String, Card>(16, 0.75f, true) { // (a card comes again with each
            override fun removeEldestEntry(e: Map.Entry<String, Card>) = size > 256 // record and tunnel: checked once)
        }

        fun of(w: Msg.OperatorCard?): Card? {
            val taken = w?.taken ?: return null
            val texts = listOf(w.profile ?: return null, w.profileSig ?: return null, w.cert ?: return null, w.certSig ?: return null, taken)
            if (texts.any { it.length > LONGEST }) return null
            val whole = texts.joinToString("\n")
            synchronized(checked) { checked[whole]?.let { return it } }
            return try {
                val p = JSONObject(w.profile)
                val c = JSONObject(w.cert)
                val key = p.optString("key")
                val id = p.optString("operator")
                val member = c.optString("member")
                val memberKey = c.optString("key")
                if (id != idOf(key) || c.optString("operator") != id || !isId(member) || !PhoneLink.isKey(memberKey) ||
                    !signed(key, w.profile, w.profileSig) || !signed(key, w.cert, w.certSig) || !signed(memberKey, w.cert, taken)) return null
                val name = shown(p.optString("name")).ifEmpty { id.take(8) }
                Card(w, id, key, name, p.str("color")?.takeIf { it.length == 7 && hexColor(it) != null }, p.str("picture")?.takeIf(::isHash),
                    p.optDouble("at", 0.0), member, memberKey, c.optDouble("at", 0.0))
                    .also { synchronized(checked) { checked[whole] = it } }
            } catch (_: Exception) {
                null
            }
        }

        private fun signed(key: String, text: String, sig: String) = Ed25519.verify(Base64.getDecoder().decode(key),
            text.toByteArray(Charsets.UTF_8), Base64.getDecoder().decode(sig))

        /** The id of the operator with a key: the first 16 bytes of its SHA-256 as a UUID (version 8). */
        fun idOf(key: String): String? {
            if (!PhoneLink.isKey(key)) return null
            val h = java.security.MessageDigest.getInstance("SHA-256").digest(Base64.getDecoder().decode(key)).copyOf(16)
            h[6] = (h[6].toInt() and 0x0f or 0x80).toByte()
            h[8] = (h[8].toInt() and 0x3f or 0x80).toByte()
            val x = h.joinToString("") { "%02x".format(it) }
            return listOf(x.substring(0, 8), x.substring(8, 12), x.substring(12, 16), x.substring(16, 20), x.substring(20)).joinToString("-")
        }

        /** A name as it's shown: one line, with nothing that hides in it or turns the text round. */
        private fun shown(name: String) = tidy(name.filter { ch -> !ch.isISOControl() && ch != '\u00ad' && ch != '\ufeff' &&
            ch !in '\u200b'..'\u200f' && ch !in '\u202a'..'\u202e' && ch !in '\u2060'..'\u206f' }).take(48).trim()

        fun isHash(v: String) = Regex("[0-9a-f]{64}").matches(v)
    }
}

/** The people who use Baude, as this phone knows them. As a host: the card it acts by (mine: whose phone it is), each
 * operator met, and which member acts for whom, all kept in phone/operators.json. A
 * member that's shown a card is that operator's from then on, whatever its record says later: one that leaves its card
 * out gains nothing, till its key's forgotten (keep). As an app: who's who in every host's own words (Info's mesh's operators), and their pictures. */
object Operators {
    private class Known(var card: Card, val machines: MutableMap<String, Double> = LinkedHashMap()) // (a member: its certificate's at)

    private val known = LinkedHashMap<String, Known>()
    private var file: File? = null
    /** Whose phone this is, by the card it keeps and publishes; null: nobody's said yet. */
    val mine = mutableStateOf<Card?>(null)
    @Volatile private var own: Card? = null // (the same, for the host's threads)

    val id: String? get() = own?.id
    val card: Msg.OperatorCard? get() = own?.wire

    @Synchronized fun start(root: File) {
        file = File(root, "operators.json")
        known.clear()
        own = null
        val kept = try { JSONObject(file!!.readText()) } catch (_: Exception) { JSONObject() }
        for (o in kept.optJSONArray("known").list()) {
            val c = Card.of(o.optJSONObject("card")?.let { Msg.OperatorCard.from(it) }) ?: continue
            val m = o.optJSONObject("machines") ?: JSONObject()
            known[c.id] = Known(c, m.keys().asSequence().filter(::isId).associateWithTo(LinkedHashMap()) { m.optDouble(it, 0.0) })
        }
        own = Card.of(kept.optJSONObject("mine")?.let { Msg.OperatorCard.from(it) })
        mine.value = own
    }

    private fun save() {
        val f = file ?: return
        val o = JSONObject().put("known", org.json.JSONArray(known.values.map { k ->
            JSONObject().put("card", k.card.wire.json()).put("machines", JSONObject(k.machines as Map<*, *>)) }))
        own?.let { o.put("mine", it.wire.json()) }
        val tmp = File(f.path + ".tmp")
        tmp.writeText(o.toString())
        tmp.renameTo(f)
    }

    /** A member's card as it came (its record's, or inside a tunnel it signed), taken if it checks and is for that
     * member with the key pinned for it. Whether that's news. */
    @Synchronized fun learn(member: String, memberKey: String?, w: Msg.OperatorCard?): Boolean {
        val c = Card.of(w) ?: return false
        if (memberKey == null || c.member != member || c.memberKey != memberKey) return false
        val had = known[c.id]
        val before = of(member)
        val since = known.values.firstNotNullOfOrNull { it.machines[member] }
        if (since != null && c.certAt < since) return false // (an older certificate, told again)
        val k = had ?: Known(c).also { known[c.id] = it }
        val newer = c.at > k.card.at
        if (newer) k.card = c
        if (before == c.id && since == c.certAt && !newer && had != null) return false
        for (x in known.values) x.machines.remove(member)
        k.machines[member] = c.certAt
        save()
        return true
    }

    /** Who the members with no key pinned here any more act for, let go of: whoever comes by an id next isn't who it was. */
    @Synchronized fun keep(pinned: Set<String>) {
        var went = false
        for (k in known.values) if (k.machines.keys.retainAll(pinned)) went = true
        if (went) save()
    }

    /** The operator a member acts for, if it's shown its card. */
    @Synchronized fun of(member: String?): String? = if (member == null) null else if (member == PhoneHost.id) own?.id
        else known.entries.firstOrNull { member in it.value.machines }?.key

    /** Those this phone knows, its own first, as the wire has them. */
    @Synchronized fun list(): List<Msg.Operator> {
        val me = own
        val first = listOfNotNull(me?.let { o -> (known[o.id]?.card?.takeIf { it.at > o.at } ?: o)
            .operator(known[o.id]?.machines?.keys.orEmpty().toList() + PhoneHost.id) })
        return first + known.values.filter { it.card.id != me?.id }.map { it.card.operator(it.machines.keys.toList()) }
    }

    @Synchronized fun knows(id: String) = id in known || id == own?.id

    /** This phone made w's operator's (w: signed for it where their key is): its own signature added, kept, and
     * published with its record. Null if the card isn't for this phone, or doesn't check. */
    fun claim(w: Msg.OperatorCard?): Card? {
        val cert = w?.cert ?: return null
        val c = Card.of(Msg.OperatorCard(profile = w.profile, profileSig = w.profileSig, cert = cert, certSig = w.certSig,
            taken = PhoneLink.signed(cert))) ?: return null
        synchronized(this) {
            if (c.member != PhoneHost.id || c.memberKey != PhoneLink.key) return null
            own = c
            save()
        }
        Mesh.post { mine.value = c }
        return c
    }

    // ---- as an app: anybody any host knows

    /** An operator by their id, as this phone or any host that's said its own knows them; null: not known here. */
    fun person(id: String?): Msg.Operator? {
        id ?: return null
        Mesh.tick.value
        return everyone().firstOrNull { it.id == id }
    }

    /** Everybody any host has said it knows, you first, each once. */
    fun everyone(): List<Msg.Operator> {
        val me = me()
        val said = (Mesh.states.values.toList().flatMap { it.info?.mesh?.operators.orEmpty() } +
            Mesh.infos.values.toList().flatMap { it.mesh?.operators.orEmpty() } + mineAnd()).filter { it.id != null }
        return said.groupBy { it.id }.values.map { same -> // (each host's machines of theirs, together)
            same.first().let { o -> Msg.Operator(id = o.id, name = o.name, color = o.color, picture = o.picture, key = o.key,
                machines = same.flatMap { it.machines.orEmpty() }.distinct()) }
        }.sortedWith(compareBy({ it.id != me }, { it.name.orEmpty().lowercase() }))
    }

    private fun mineAnd(): List<Msg.Operator> = if (file == null) emptyList() else list()

    /** You: this phone's operator, else (a phone nobody's claimed) the one whose machine you reach over ssh. */
    fun me(hostId: String? = null): String? = mine.value?.id
        ?: hostId?.let { h -> Mesh.conn(h)?.takeIf { it.place is Place.Direct }?.info?.operator }
        ?: Mesh.hosts.firstNotNullOfOrNull { h -> Mesh.conn(h.id)?.info?.operator }

    fun isMe(id: String?, hostId: String? = null) = id != null && id == me(hostId)

    fun nameOf(id: String?): String = person(id)?.name?.ifBlank { null } ?: Wording.Operators.unknownOperator

    /** The operator whose machine a host is (null: none, or it hasn't said). */
    fun ofHost(hostId: String): String? = if (hostId == "phone") mine.value?.id
        else Mesh.conn(hostId)?.info?.operator ?: Mesh.members[hostId.removePrefix("mesh:")]?.first?.operator

    private val pictures = mutableStateMapOf<String, ImageBitmap?>() // (by their hash; null: asked for, not come)

    /** An operator's picture, if it's here; else it's asked of the hosts that know them, one after another. */
    fun picture(o: Msg.Operator?): ImageBitmap? {
        val hash = o?.picture ?: return null
        if (hash !in pictures) Mesh.post { fetch(o.id.orEmpty(), hash) }
        return pictures[hash]
    }

    private fun fetch(id: String, hash: String) {
        if (hash in pictures) return
        pictures[hash] = null
        val kept = file?.let { File(it.parentFile, "operator-pictures/$hash") }
        if (kept?.exists() == true) return show(hash, kept.readBytes())
        val from = Mesh.states.values.filter { it.state == "up" && it.place !is Place.Phone &&
            it.info?.mesh?.operators.orEmpty().any { o -> o.id == id } }.map { it.id }
        fun next(i: Int) {
            val h = from.getOrNull(i) ?: return
            Mesh.ask(h, Msg.OperatorPicture(operator = id).json()) { r ->
                val bytes = Msg.OperatorPictureReply.from(r).picture?.let { try { Base64.getDecoder().decode(it) } catch (_: Exception) { null } }
                if (bytes == null || sha256(bytes) != hash) return@ask next(i + 1) // (not that picture: whoever says it is)
                kept?.let { it.parentFile!!.mkdirs(); it.writeBytes(bytes) }
                show(hash, bytes)
            }
        }
        next(0)
    }

    private fun show(hash: String, bytes: ByteArray) {
        val o = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
        android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)
        o.inSampleSize = generateSequence(1) { it * 2 }.first { minOf(o.outWidth, o.outHeight) / it <= 256 }
        o.inJustDecodeBounds = false
        pictures[hash] = android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size, o)?.asImageBitmap()
    }

    /** (this phone's answer to operator_picture) A picture kept here by its hash, base64. */
    fun pictureOf(id: String): Pair<String?, String?> {
        val hash = synchronized(this) { list().firstOrNull { it.id == id }?.picture } ?: return null to null
        val f = file?.let { File(it.parentFile, "operator-pictures/$hash") }?.takeIf { it.exists() }
        return f?.let { Base64.getEncoder().encodeToString(it.readBytes()) } to hash
    }

    private fun sha256(b: ByteArray) = java.security.MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }

    /** (the tests') A picture as it's drawn, by its hash. */
    internal fun putPicture(hash: String, picture: ImageBitmap) { pictures[hash] = picture }
}
