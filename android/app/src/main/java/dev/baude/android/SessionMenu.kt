package dev.baude.android

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.ui.unit.dp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.unit.DpOffset
import org.json.JSONObject

/** What the phone keeps of a group deleted, for Undo (Baude's delete_group's state). */
class GroupSnapshot(val made: List<String>, val groups: List<String>, val chatGroups: Map<String, String?>)

/** The groups as this phone has them (Baude's move_to_group, make_group, rename_group, delete_group and
 * restore_group_state), over what HomePrefs keeps. */
object Groups {
    /** Every group's name, alphabetical case-insensitively. */
    fun names(): List<String> = MetaTools.groupNames()

    fun move(key: String, g: String) {
        HomePrefs.chatGroups[key] = g
        HomePrefs.save()
    }

    fun make(name: String) {
        if (name !in HomePrefs.made) HomePrefs.made.add(name)
        HomePrefs.save()
    }

    /** The chats ("host/session") in group g. */
    fun members(g: String): List<String> {
        val moved = HomePrefs.chatGroups.filterValues { it == g }.keys
        val own = Mesh.sessions.flatMap { (h, list) -> list.filter { s -> "$h/${s.id.orEmpty()}" !in HomePrefs.chatGroups && groupOf(h, s) == g }
            .map { "$h/${it.id.orEmpty()}" } }
        return (moved + own).toList()
    }

    fun rename(old: String, new: String) {
        if (old == new || old.isBlank() || new.isBlank()) return
        for (k in members(old)) HomePrefs.chatGroups[k] = new
        val i = HomePrefs.made.indexOf(old)
        if (i >= 0) HomePrefs.made.removeAt(i)
        if (new !in HomePrefs.made) HomePrefs.made.add(new)
        val j = HomePrefs.groups.indexOf(old)
        if (j >= 0) {
            HomePrefs.groups.removeAt(j)
            if (new !in HomePrefs.groups) HomePrefs.groups.add(new)
        }
        HomePrefs.save()
    }

    fun delete(name: String): GroupSnapshot {
        val keys = members(name)
        val snap = GroupSnapshot(HomePrefs.made.toList(), HomePrefs.groups.toList(), keys.associateWith { HomePrefs.chatGroups[it] })
        for (k in keys) HomePrefs.chatGroups[k] = ""
        HomePrefs.made.remove(name)
        HomePrefs.groups.remove(name)
        HomePrefs.save()
        return snap
    }

    fun restore(snap: GroupSnapshot) {
        HomePrefs.made.clear()
        HomePrefs.made.addAll(snap.made)
        HomePrefs.groups.clear()
        HomePrefs.groups.addAll(snap.groups)
        for ((k, v) in snap.chatGroups) if (v == null) HomePrefs.chatGroups.remove(k) else HomePrefs.chatGroups[k] = v
        HomePrefs.save()
    }

    /** A group listed, if groups are picked (Baude's put_in): a chat made in g is shown. */
    fun putIn(g: String) {
        if ((HomePrefs.groups.isNotEmpty() || HomePrefs.noGroups.value) && g !in HomePrefs.groups) {
            HomePrefs.groups.add(g)
            HomePrefs.allIfEvery()
            HomePrefs.noGroups.value = false
            HomePrefs.save()
        }
    }
}

/** How a row's menu opens a chat (host, session): the home list's or the Inbox's own. */
val LocalOpenChat = compositionLocalOf<(String, String) -> Unit> { { _, _ -> } }

/** A chat's New session (Baude's new_agent_session): a blank chat nested under chat s on its host h, in its folder and
 * group on its model and effort, a draft till it's written in, opened once its host has it. */
fun newChildSession(h: String, s: Msg.Session, open: (String, String) -> Unit) {
    hostState(h)?.let { toast(it); return }
    val group = s.group.orEmpty()
    val cwd = s.cwd?.ifBlank { null } ?: HomePrefs.folder(Mesh.app, h) ?: Mesh.conn(h)?.info?.home?.ifBlank { null } ?: "~"
    val msg = Msg.Start(prompt = "", cwd = cwd, model = s.model?.ifBlank { null }, effort = s.effort?.ifBlank { null },
        mode = Levels.mode(h), draft = true, group = group.ifBlank { null }, spawnedBy = s.id).json()
    Mesh.ask(h, msg) { r ->
        val id = Msg.Started.from(r).session?.id
        if (r.optString("op") == Op.STARTED && id != null) {
            if (group.isNotBlank()) Groups.putIn(group)
            open(h, id)
        } else toast(Wording.NewSession.hostRefused(host = Mesh.label(h),
            why = Msg.Error.from(r).said.orEmpty().ifBlank { Wording.BotBrowser.hostSaidNo }))
    }
}

/** A session row's menu (Baude's show_menu; a Bot's in its bot_menu's groups), opened at the finger by a long-press: a
 * Bot's New session, Bot Settings…, Edit ▸ (Rename…, Change Photo…), Turn Back into a Chat; Demote, Rotate; a chat's
 * Rename…, Promote…; then Move to Group ▸ (its list in place of the items, a back row first), Access…, Stop; Archive,
 * Move to Trash…; Delete alone while its host's gone. at: where it was pressed, in the row. */
@Composable
fun SessionMenu(item: Item, open: Boolean, at: DpOffset, dismiss: () -> Unit) {
    val s = item.s
    val h = item.hostId
    val sid = s.id.orEmpty()
    var page by remember { mutableStateOf("items") }
    var renaming by remember { mutableStateOf(false) }
    var anyway by remember { mutableStateOf<Pair<Boolean, String>?>(null) } // (a rotate refused as it's listed running
    // something in the background: (demote, what), to rotate anyway)
    var trashing by remember { mutableStateOf(false) }
    var botting by remember { mutableStateOf(false) }
    var grouping by remember { mutableStateOf(false) }
    var accessing by remember { mutableStateOf(false) }
    val openChat = LocalOpenChat.current
    LaunchedEffect(open) { if (!open) page = "items" }
    fun said(r: JSONObject) = Msg.Error.from(r).said.orEmpty()
    val alive = Mesh.conn(h)?.state == "up" && !off(h)
    val gone = dead(h) || !alive
    val top = item.depth == 0 && s.forkFrom.isNullOrBlank()
    val active = !dead(h) && s.state in listOf("working", "waiting")
    val archived = s.archived == true
    val writes = Levels.can(s) == ShareLevel.WRITE // (one shared with you to read or ask: nothing of it changed)
    val owns = Levels.owns(h, s)
    val starts = Levels.has(h, Level.BAUDE_WRITE)
    val canBot = alive && takes(h, "bot") && Levels.has(h, Level.HOST_WRITE) && (s.bot != null || program(s.model) in listOf("claude", "pi", "codex")) // (a Bot on
    // any model: its settings)
    Popover(open, dismiss, offset = at, ticks = if (page == "groups") Ticks.END else Ticks.NONE) {
        if (page == "groups") {
            MenuBack(Wording.Sidebar.moveToGroup) { page = "items" }
            MenuDivider()
            val now = groupOf(h, s)
            for (g in Groups.names()) MenuChoice(g, now == g) { dismiss(); Groups.move("$h/$sid", g) }
            MenuChoice(Wording.Sidebar.noGroupItem, now == "") { dismiss(); Groups.move("$h/$sid", "") }
            MenuDivider()
            MenuChoice(Wording.Sidebar.newGroupEllipsis, false) { dismiss(); grouping = true }
            return@Popover
        }
        if (page == "edit") { // (a Bot's Edit ▸: Rename…, Change Photo…, as the desktop's submenu)
            MenuBack(Wording.BotMemory.edit) { page = "items" }
            MenuDivider()
            MenuChoice(Wording.Common.rename, false) { dismiss(); renaming = true }
            MenuChoice(Wording.Sidebar.changePhoto, false) { dismiss(); botting = true }
            return@Popover
        }
        val canRotate = !gone && writes && s.bot != null && takes(h, "rotate")
        fun rotate(demote: Boolean = false) {
            dismiss()
            rotateBot(h, sid, demote, false) { what -> anyway = demote to what }
        }
        // (in groups, as the desktop's bot_menu: what it is; its conversation; where it's kept; it gone)
        if (s.bot != null && !gone) {
            if (starts) MenuChoice(Wording.Sidebar.newSession, false) { dismiss(); newChildSession(h, s, openChat) }
            if (canBot) MenuChoice(Wording.BotSettings.settings, false) { dismiss(); botting = true }
            if (canBot) MenuRow(Wording.BotMemory.edit) { page = "edit" } else if (writes)
                MenuChoice(Wording.Common.rename, false) { dismiss(); renaming = true }
            if (canBot) MenuChoice(Wording.Sidebar.unbot, false) {
                dismiss()
                Mesh.ask(h, Msg.Bot(session = sid, bot = null).json().put("bot", JSONObject.NULL)) { r ->
                    if (r.optString("op") == Op.ERROR) toast(Wording.BotSettings.failed(why = said(r)))
                }
            }
            if (canRotate) {
                MenuDivider()
                MenuChoice(Wording.Sidebar.demote, false, enabled = !active) { rotate(demote = true) }
                MenuChoice(Wording.Sidebar.rotate, false, enabled = !active) { rotate() }
            }
        } else {
            if (!gone && writes) MenuChoice(Wording.Common.rename, false) { dismiss(); renaming = true }
            if (!gone && starts) MenuChoice(Wording.Sidebar.newSession, false) { dismiss(); newChildSession(h, s, openChat) }
            if (!gone && canBot && (top || s.botOf?.id != null && !archived)) // (a Bot's chat promoted: a sub-Bot, under it: #451)
                MenuChoice(Wording.BotSettings.promote, false) { dismiss(); botting = true }
        }
        if (!gone) MenuDivider() // (gone: nothing's over it)
        MenuRow(Wording.Sidebar.moveToGroup) { page = "groups" }
        if (gone) MenuChoice(Wording.Common.delete, false) {
            dismiss()
            HomePrefs.hide(h, s, dead(h) || off(h))
        } else {
            if (s.takenUp != false && takes(h, Op.ACCESS_EXPLAIN) && owns)
                MenuChoice(Wording.FileView.share, false) { dismiss(); accessing = true } // (a
            // Claude Desktop chat only listed: the host's rule, till it's written in)
            if (active && writes) MenuChoice(Wording.Common.stop, false) {
                dismiss()
                Mesh.conn(h)?.request(Msg.Stop(session = sid).json()) {}
            }
            if (writes) MenuDivider()
            if (writes && s.botChildArchiveAt != null) MenuChoice(Wording.Sidebar.persist, false) { // (a Bot's finished chat kept:
                dismiss()                                                                     // off its archive clock, #566)
                Mesh.ask(h, Msg.Persist(session = sid).json()) { r ->
                    if (r.optString("op") == Op.ERROR) toast(Msg.Error.from(r).said.orEmpty())
                }
            }
            if (archived && writes) MenuChoice(Wording.Sidebar.unarchive, false) {
                dismiss()
                Mesh.ask(h, Msg.Unarchive(session = sid).json()) { r ->
                    if (r.optString("op") != "unarchived") toast(Wording.Trash.hostRefused(host = Mesh.label(h), op = "unarchive", why = said(r)))
                }
            } else if (writes) MenuChoice(Wording.Sidebar.archive, false, enabled = !active) {
                dismiss()
                Mesh.ask(h, Msg.Archive(session = sid).json()) { r ->
                    if (r.optString("op") != "archived") toast(Wording.Trash.hostRefused(host = Mesh.label(h), op = "archive", why = said(r)))
                }
            }
            if (owns) MenuChoice(Wording.Trash.move, false) { dismiss(); trashing = true }
        }
    }
    if (renaming) RenameSession(item) { renaming = false }
    anyway?.let { (demote, what) ->
        val c = LocalBaude.current
        AlertDialog(
            onDismissRequest = { anyway = null },
            title = { Text(Wording.Sidebar.rotateAnywayHeading) },
            // (what's running, as the Processes page lists it, each with its Stop, BaudeInternal#616; the host's own words
            // where this phone doesn't know of them, its chat not read here)
            text = {
                // (what's running, as the host lists it (its commands in the background), drawn as the Processes page's
                // rows, each with its Stop; the host's own words where its listing has none)
                val rows = Mesh.session(item.hostId, item.s.id.orEmpty())?.commands.orEmpty().filter { it.background == true }
                if (rows.isEmpty()) Text(Wording.Sidebar.rotateAnywayBody(what = what), style = Type.body, color = c.fg)
                else Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(Wording.Sidebar.rotateAnywayStops, style = Type.body, color = c.fg)
                    RunningRows(item.hostId, item.s.id.orEmpty(), rows)
                }
            },
            confirmButton = { Button(Wording.Sidebar.rotateAnyway, destructive = true) {
                anyway = null
                rotateBot(item.hostId, item.s.id.orEmpty(), demote, true) { _ -> }
            } },
            dismissButton = { Button(Wording.Common.cancel) { anyway = null } },
            containerColor = c.dialog,
        )
    }
    if (trashing) MoveToTrash(item) { trashing = false }
    if (botting) BotSettings(item) { botting = false }
    if (grouping) GroupName(new = true, moveKey = "$h/$sid") { grouping = false }
    if (accessing) ChatAccess(item) { accessing = false }
}


/** A Bot's conversation rotated (demote: made a chat of its own under the Bot, #373) on its host; anyway: even while
 * it's listed as running something in the background. A refusal for that calls refused with what's listed (to offer
 * Rotate Anyway); any other's toasted. */
fun rotateBot(h: String, sid: String, demote: Boolean, anyway: Boolean, refused: (String) -> Unit) {
    val msg = Msg.Rotate(session = sid).json()
    if (demote) msg.put("demote", true)
    if (anyway) msg.put("anyway", true)
    Mesh.ask(h, msg) { r ->
        when {
            r.optString("op") == "rotated" -> {}
            r.optString("code") == "background_running" -> refused(r.optString("detail"))
            else -> toast(Wording.Trash.hostRefused(host = Mesh.label(h), op = "rotate", why = Msg.Error.from(r).said.orEmpty()))
        }
    }
}
