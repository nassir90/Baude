package dev.baude.android

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONArray
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

private val DAYS = listOf(Wording.Tasks.mon, Wording.Tasks.tue, Wording.Tasks.wed, Wording.Tasks.thu,
    Wording.Tasks.fri, Wording.Tasks.sat, Wording.Tasks.sun)

/** A run's states that are still going. */
private fun going(status: String?) = status == "running" || status == "asking"

/** What fires a trigger, as its row's title says it: 'weekdays at 09:00', 'every 2 hours', 'push to main in ~/site'. */
fun triggerText(t: Msg.TaskTrigger): String {
    if (t.kind == "git_push") return Wording.Tasks.pushTo(branch = t.branch.orEmpty(), repo = t.repo.orEmpty())
    t.every?.let { every ->
        val m = every.toInt()
        return when {
            m == 60 -> Wording.Tasks.everyHour
            m % 60 == 0 && m >= 120 -> Wording.Tasks.everyHours(n = m / 60)
            else -> Wording.Tasks.everyMinutes(n = m)
        }
    }
    val days = t.days.orEmpty().map { it.toInt() }.sorted()
    val said = when (days) {
        listOf(0, 1, 2, 3, 4) -> Wording.Tasks.weekdays
        listOf(5, 6) -> Wording.Tasks.weekends
        (0..6).toList() -> Wording.Tasks.everyDay
        else -> days.joinToString(", ") { DAYS.getOrElse(it) { "?" } }
    }
    return Wording.Tasks.daysAt(days = said, time = t.at.orEmpty())
}

/** A time on the host's clock (its offset): HH:MM today, else 'Mon 03 Nov 14:00'. */
fun hostWhen(t: Double?, offset: Int, short: Boolean = false): String {
    if (t == null || t == 0.0) return Wording.Tasks.never
    val zone = TimeZone.getTimeZone("GMT").apply { rawOffset = offset * 1000 }
    val day = SimpleDateFormat("yyyyMMdd", Locale.ENGLISH).apply { timeZone = zone }
    val at = Date((t * 1000).toLong())
    val pattern = if (day.format(at) == day.format(Date())) "HH:mm" else if (short) "dd MMM HH:mm" else "EEE dd MMM HH:mm"
    return SimpleDateFormat(pattern, Locale.ENGLISH).apply { timeZone = zone }.format(at)
}

private fun typeWord(type: String?) = when (type) {
    "number" -> Wording.Tasks.number
    "bool" -> Wording.Tasks.yesNo
    "choice" -> Wording.Tasks.choice
    else -> Wording.Tasks.text
}

private fun kindWord(kind: String?) = when (kind) {
    "schedule" -> Wording.Tasks.schedule
    "git_push" -> Wording.Tasks.gitPush
    else -> Wording.Tasks.byHand
}

private fun kindIcon(kind: String?) = when (kind) {
    "schedule" -> Adwaita.Alarm
    "git_push" -> Adwaita.MediaPlaylistShuffle
    else -> null
}

/** A variable's type, as its bind dialog's field hints it. */
private fun variableWord(type: String?) = when (type) {
    "model" -> Wording.Common.model
    "decider" -> Wording.Tasks.decider
    "host" -> Wording.NewSession.host
    "browser_host" -> Wording.Tasks.browserHost
    "terminal_host" -> Wording.Tasks.terminalHost
    "kube_context" -> Wording.Tasks.kubeContext
    "pod" -> Wording.Tasks.pod
    "container" -> Wording.Kube.container
    "database" -> Wording.Databases.database
    else -> Wording.Tasks.text
}

/** What a variable's bound to, as its row says it: its label (a model's name, a host's) or value, a model's effort after it. */
fun boundText(b: Msg.TaskBinding?): String = if (b == null) Wording.Tasks.notBound else
    (b.label?.ifBlank { null } ?: b.value.orEmpty()) + (b.effort?.ifBlank { null }?.let { " · $it" } ?: "")

/** A task's warnings, one line each: '<variable>: <why>'. */
private fun warningsText(t: Msg.Task) = t.warnings.orEmpty().entries.joinToString("\n") { (k, w) ->
    Wording.Tasks.variableWarning(name = k, warning = w) }

/** The warning icon (in the warning colour), its tip the warning. */
@Composable
private fun WarningMark(tip: String) {
    Box(Modifier.size(Gap.barButton).tip(tip), contentAlignment = Alignment.Center) {
        Icon(Adwaita.DialogWarning, null, tint = LocalBaude.current.warning, modifier = Modifier.size(16.dp.icon))
    }
}

/** A trigger's payload's keys (what fills an input). */
private fun payloadKeys(kind: String) = if (kind == "git_push") listOf("repo", "branch", "before", "after", "commit", "message", "author")
    else listOf("time")

/** A run to show as its Bot's chat opens (a pending restart's See Thread): [host, the Bot's session, task, run]. */
object TaskLinks {
    var pending by mutableStateOf<List<String>?>(null)
}

/** The chat a message is from (on host, its session), opened; a task's run (run: its run, of task), its Bot's chat
 * on its Tasks page, at that run, its task's page under it. */
fun openSender(host: String, session: String, task: String?, run: String?) {
    val on = Mesh.connOfHost(host) // (host: its own id, not the connection's here; none, it's switched off: as last listed)
    val at = Mesh.listed(session, on)?.first ?: return toast(notListed(on?.let { Mesh.label(it) }))
    if (!run.isNullOrBlank()) TaskLinks.pending = listOf(at, session, task.orEmpty(), run)
    Meta.opener(at, session)
}

/** Has every chat the run started said how its first turn finished, or is the run over long
 * enough ago (an hour) that its page stops looking? */
fun allReported(r: Msg.TaskRun, log: List<Msg.TaskLogLine>): Boolean {
    val finished = log.filter { it.kind == "agent" && (it.over ?: "finished") == "finished" }.mapNotNull { it.session }.toSet()
    val ended = r.ended?.toDouble()
    return finished.containsAll(r.chats.orEmpty()) || ended != null && System.currentTimeMillis() / 1000.0 - ended > 3600
}

/** What the Tasks page shows (the list, the task open, the run open, the dialog up), kept while the chat's open.
 * live false: nothing's asked of a host (a holder filled by hand, as the screenshot rig's fixtures are). */
class TasksState(val live: Boolean = true) {
    val tasks = mutableStateListOf<Msg.Task>()
    /** The latest scripts run once: listed after the tasks, each opening its run. */
    val inline = mutableStateListOf<Msg.TaskRun>()
    var clock by mutableStateOf(Msg.Clock())
    var loaded by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    var reason by mutableStateOf<String?>(null)
    /** list, task or run. */
    var page by mutableStateOf("list")
    /** The task open: as listed till it's read; its latest runs, newest first. */
    var task by mutableStateOf<Msg.Task?>(null)
    val runs = mutableStateListOf<Msg.TaskRun>()
    /** The run open, its log, its Bot's name. */
    var run by mutableStateOf<Msg.TaskRun?>(null)
    val log = mutableStateListOf<Msg.TaskLogLine>()
    var bot by mutableStateOf("")
    /** The dialogs: the task dialog's, the run form's, the trigger dialog's, the inputs dialog's. */
    var editing by mutableStateOf<Msg.Task?>(null)
    var running by mutableStateOf<Msg.Task?>(null)
    var adding by mutableStateOf<Msg.Task?>(null)
    var forming by mutableStateOf<Msg.Task?>(null)
    /** The task whose Delete waits to be confirmed. */
    var deleting by mutableStateOf<Msg.Task?>(null)
    /** The variable being bound (its task, and it), and what its host offers to bind it to. */
    var binding by mutableStateOf<Pair<Msg.Task, Msg.TaskVariable>?>(null)
    val choices = mutableStateListOf<Msg.TaskChoice>()
}

/** A task as it's sent to be saved: the whole of it but its script (left as it is: the Bot's to change). */
private fun whole(t: Msg.Task, form: List<Msg.TaskField>? = t.form,
                  triggers: List<Msg.TaskTrigger>? = t.triggers, failure: Boolean = t.notifyFailure ?: true,
                  exit: Boolean = t.notifyExit ?: false): JSONObject {
    val o = JSONObject().put("name", t.name.orEmpty()).put("runtime", t.runtime ?: "python")
        .put("form", JSONArray(form.orEmpty().map { it.json() }))
        .put("triggers", JSONArray(triggers.orEmpty().map { it.json() }))
        .put("notify_failure", failure).put("notify_exit", exit).put("paused", t.paused == true)
    t.id?.let { o.put("id", it) }
    t.timeoutS?.let { o.put("timeout_s", it) }
    return o
}

/** A run's state as an icon (its word for a description): a tick done, a stop sign failed, a spinner running, an
 * hourglass in the warning colour waiting for input, a square stopped, an arrow skipped; nothing for none. */
@Composable
private fun RunState(status: String?) {
    val c = LocalBaude.current
    val word = Wording.Tasks.status(status = status.orEmpty())
    val mod = Modifier.size(16.dp.icon)
    when (status) {
        "done" -> Icon(Adwaita.ObjectSelect, word, tint = c.success, modifier = mod)
        "failed" -> Icon(Adwaita.ProcessStop, word, tint = c.destructive, modifier = mod)
        "running" -> Box(mod.semantics { contentDescription = word }, contentAlignment = Alignment.Center) { Spinner() }
        "asking" -> Icon(Adwaita.Waiting, word, tint = c.warning, modifier = mod)
        "stopped" -> Icon(Adwaita.MediaPlaybackStop, word, tint = c.dim, modifier = mod)
        "skipped" -> Icon(Adwaita.GoNext, word, tint = c.dim, modifier = mod)
    }
}

/** A group's heading on a task's page, what's at its right after it. */
@Composable
private fun GroupHeading(text: String, end: (@Composable () -> Unit)? = null) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 10.dp, top = 10.dp).heightIn(min = 34.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(text, style = Type.folder, color = c.dim, modifier = Modifier.weight(1f))
        end?.invoke()
    }
}

/** A page's header row: back (its tip), its title in bold, the buttons after it. */
@Composable
private fun PageHeader(back: String, title: String, onBack: () -> Unit, end: @Composable () -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        IconButton(Adwaita.GoPrevious, back, onClick = onBack)
        Text(title, style = Type.bold, color = c.fg, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        end()
    }
}

/** A Bot's tasks (scripts its host runs, by hand or as their triggers fire), as Baude's Tasks page: the list, a task's
 * page, a run's log, and their dialogs. The list's read again every 30 s while it's shown (5 while a run's going) and
 * as a turn of the Bot ends; a task's page every 5 s while a run's going; a run's every second while it's going.
 * state: what it shows (the screenshot rig's, filled by hand). */
@Composable
fun TasksPage(hostId: String, sid: String, here: Boolean, state: TasksState? = null) {
    val c = LocalBaude.current
    val st = state ?: remember(hostId, sid) { TasksState() }
    fun ask(msg: JSONObject, doing: String, then: (JSONObject) -> Unit = {}) {
        if (!st.live) return
        Mesh.ask(hostId, msg) { r ->
            when (r.optString("op")) {
                Op.TASKS -> {
                    val got = Msg.TasksReply.from(r)
                    st.tasks.clear()
                    st.tasks.addAll(got.tasks.orEmpty())
                    st.inline.clear()
                    st.inline.addAll(got.inline.orEmpty())
                    st.clock = got.clock ?: st.clock
                    st.loaded = true
                    st.task?.id?.let { id -> got.tasks?.firstOrNull { it.id == id }?.let { st.task = it } } // (as listed now)
                }
                Op.TASK -> {
                    val got = Msg.TaskReply.from(r)
                    if (got.task?.id == st.task?.id) {
                        st.task = got.task
                        st.runs.clear()
                        st.runs.addAll(got.runs.orEmpty())
                    }
                    st.clock = got.clock ?: st.clock
                }
                Op.TASK_RUN -> {
                    val got = Msg.TaskRunReply.from(r)
                    if (got.run?.id == st.run?.id) {
                        st.run = got.run
                        st.log.clear()
                        st.log.addAll(got.log.orEmpty())
                        st.bot = got.bot.orEmpty()
                        val tid = got.run?.task.orEmpty()
                        if (tid == "inline") { // (a script run once: no task to go back to)
                            st.task = null
                            st.runs.clear()
                        } else if (tid.isNotEmpty() && st.task?.id != tid) { // (opened from a link: Back goes to its own task)
                            st.task = st.tasks.firstOrNull { it.id == tid } ?: Msg.Task(id = tid)
                            st.runs.clear()
                            ask(Msg.TaskGet(session = sid, id = tid).json(), "load")
                        }
                    }
                }
                Op.TASK_STARTED -> {}
                Op.TASK_CHOICES -> {
                    st.choices.clear()
                    st.choices.addAll(Msg.TaskChoicesReply.from(r).choices.orEmpty())
                }
                else -> {
                    st.error = Wording.Tasks.couldnt(doing = doing)
                    st.reason = Msg.Error.from(r).said?.ifBlank { null }
                    return@ask
                }
            }
            st.error = null
            st.reason = null
            then(r)
        }
    }
    fun load() = ask(Msg.Tasks(session = sid).json(), "load")
    fun readTask() { st.task?.id?.let { ask(Msg.TaskGet(session = sid, id = it).json(), "load") } }
    fun readRun() { st.run?.id?.let { ask(Msg.TaskRunGet(session = sid, run = it).json(), "load") } }
    fun openTask(t: Msg.Task) {
        if (st.task?.id != t.id) st.runs.clear()
        st.task = t
        st.page = "task"
        readTask()
    }
    fun openRun(r: Msg.TaskRun) {
        if (st.run?.id != r.id) { st.log.clear(); st.bot = "" }
        if (r.task == "inline") { st.task = null; st.runs.clear() } // (its own task at once, not the last one opened)
        else if (r.task != null && st.task?.id != r.task) { st.task = st.tasks.firstOrNull { it.id == r.task }; st.runs.clear() }
        st.run = r
        st.page = "run"
        readRun()
    }
    fun save(task: JSONObject) = ask(Msg.Tasks(session = sid, set = task).json(), "save") { if (st.page == "task") readTask() }
    fun runIt(t: Msg.Task, inputs: JSONObject = JSONObject()) =
        ask(Msg.RunTask(session = sid, id = t.id.orEmpty(), inputs = inputs).json(), "run") {
            load()
            if (st.page == "task") readTask()
        }
    fun runOrAsk(t: Msg.Task) = if (t.form.orEmpty().isNotEmpty()) st.running = t else runIt(t)
    fun bindAsk(t: Msg.Task, v: Msg.TaskVariable) {
        if (st.live) st.choices.clear()
        st.binding = t to v
        if (v.type != "text") ask(Msg.TaskChoices(session = sid, type = v.type ?: "text").json(), "load")
    }
    LaunchedEffect(hostId, sid, TaskLinks.pending) { // (opened from a pending restart's See Thread, or a chat's line
        // from the task's run that started it: at that run)
        val p = TaskLinks.pending ?: return@LaunchedEffect
        if (p[0] != hostId || p[1] != sid) return@LaunchedEffect
        TaskLinks.pending = null
        if (p[2].isNotEmpty()) openTask(st.tasks.firstOrNull { it.id == p[2] } ?: Msg.Task(id = p[2]))
        openRun(Msg.TaskRun(id = p[3], task = p[2], status = "running"))
    }
    LaunchedEffect(here) {
        while (here && st.live) {
            load()
            delay(if (st.tasks.any { going(it.last?.status) } || st.inline.any { going(it.status) }) 5_000 else 30_000)
        }
    }
    LaunchedEffect(here, st.page, st.task?.id) {
        while (here && st.live && st.page == "task") {
            delay(5_000)
            if (st.runs.any { going(it.status) } || going(st.task?.last?.status)) readTask()
        }
    }
    LaunchedEffect(here, st.page, st.run?.id) {
        while (here && st.live && st.page == "run") {
            delay(1_000)
            val r = st.run
            if (going(r?.status) || r != null && !r.chats.isNullOrEmpty() && !allReported(r, st.log) &&
                System.currentTimeMillis() / 1000 % 5 == 0L) readRun() // (what the chats it started said, logged)
        }
    }
    DisposableEffect(hostId, sid) {
        val l: (String, JSONObject) -> Unit = { at, msg ->
            if (at == hostId && msg.optString("op") == Op.TURN_ENDED && Msg.TurnEnded.from(msg).session.orEmpty() == sid) {
                load()
                if (st.page == "task") readTask()
            }
        }
        Mesh.listeners.add(l)
        onDispose { Mesh.listeners.remove(l) }
    }
    androidx.activity.compose.BackHandler(here && st.page != "list") { st.page = if (st.page == "run" && st.task != null) "task" else "list" }
    val offset = st.clock.offset?.toInt() ?: 0
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.weight(1f)) {
            when (st.page) {
                "task" -> st.task?.let { t ->
                    TaskView(t, st.runs.toList(), offset, back = { st.page = "list"; load() }, run = { runOrAsk(t) },
                        change = { st.editing = t }, delete = { st.deleting = t }, addTrigger = { st.adding = t },
                        removeTrigger = { tr -> save(whole(t, triggers = t.triggers.orEmpty().filter { it.id != tr.id })) },
                        editForm = { st.forming = t }, openRun = { openRun(it) }, bind = { v -> bindAsk(t, v) },
                        notify = { failure, on -> save(if (failure) whole(t, failure = on) else whole(t, exit = on)) })
                }
                "run" -> st.run?.let { r ->
                    Mesh.tick.value
                    val chats = r.chats.orEmpty().mapNotNull { Mesh.session(hostId, it) }
                    RunView(r, st.log.toList(), st.bot.ifBlank { Wording.Sidebar.bot }, st.task?.name ?: r.name.orEmpty(), offset, hostId,
                        chats, back = { st.page = if (st.task != null) "task" else "list"; readTask() },
                        stop = { ask(Msg.TaskStop(session = sid, run = r.id.orEmpty()).json(), "stop") },
                        openChat = { Meta.opener(hostId, it) })
                }
                else -> Scrolled {
                    // (the tasks, and the scripts run once still going; then Finished, BaudeInternal#654: every run that's
                    // over, the scripts run once and the tasks' latest, newest first, as Subagents' and Processes' are)
                    val over = (st.inline.filter { !going(it.status) } + st.tasks.mapNotNull { t -> t.last?.takeIf { it.status != null && !going(it.status) } })
                        .sortedByDescending { (it.ended ?: it.started)?.toDouble() ?: 0.0 }
                    BoxedList(st.tasks.toList() + st.inline.filter { going(it.status) }, if (st.loaded || st.error == null) Wording.Tasks.noTasks else "") { row ->
                        if (row is Msg.TaskRun) { RunRow(row, offset, hostId) { openRun(row) }; return@BoxedList }
                        val t = row as Msg.Task
                        ActionRow(t.name.orEmpty().ifBlank { Wording.Tasks.task }, null, onClick = { openTask(t) },
                            prefix = t.last?.let { { RunState(it.status) } }, suffix = {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    if (!t.warnings.isNullOrEmpty()) WarningMark(warningsText(t))
                                    Switch(t.paused != true, { on -> save(whole(t).put("paused", !on)) },
                                        colors = SwitchDefaults.colors(checkedTrackColor = c.accentBg, checkedThumbColor = c.accentFg),
                                        modifier = Modifier.padding(end = 4.dp).semantics { contentDescription = Wording.Tasks.turnOff })
                                    IconButton(Adwaita.MediaPlaybackStart, Wording.Tasks.run) { runOrAsk(t) }
                                }
                            })
                    }
                    if (over.isNotEmpty()) { // (folded at first, as Subagents' and Processes' Finished: FinishedLists)
                        var open by remember(hostId, sid) { mutableStateOf(false) }
                        GroupHead(Wording.Meta.finished, folded = !open) { open = !open }
                        if (open) BoxedList(over, "") { r -> RunRow(r, offset, hostId, st.tasks.firstOrNull { it.id == r.task }?.name) { openRun(r) } }
                    }
                }
            }
        }
        st.error?.let { e ->
            Text(e, style = Type.caption, color = c.dim, modifier = Modifier.fillMaxWidth().padding(10.dp)
                .then(st.reason?.let { Modifier.tip(it) } ?: Modifier))
        }
    }
    st.editing?.let { t ->
        TaskDialog(t) { made -> st.editing = null; if (made != null) save(made) }
    }
    st.running?.let { t ->
        RunForm(t) { inputs -> st.running = null; if (inputs != null) runIt(t, inputs) }
    }
    st.adding?.let { t ->
        TriggerDialog(t, st.clock) { made ->
            st.adding = null
            if (made != null) save(whole(t, triggers = t.triggers.orEmpty() + made))
        }
    }
    st.forming?.let { t ->
        FormDialog(t) { made -> st.forming = null; if (made != null) save(whole(t, form = made)) }
    }
    st.binding?.let { (t, v) ->
        BindDialog(v, t.bindings?.get(v.name.orEmpty()), st.choices.toList()) { done, binding ->
            st.binding = null
            if (done) ask(Msg.TaskBind(session = sid, id = t.id.orEmpty(), name = v.name.orEmpty(), binding = binding).json(), "save") {
                load()
            }
        }
    }
    st.deleting?.let { t ->
        AlertDialog(
            onDismissRequest = { st.deleting = null },
            title = { Text(Wording.Tasks.deleteHeading(name = t.name.orEmpty().ifBlank { Wording.Tasks.task })) },
            confirmButton = {
                Button(Wording.Common.delete, destructive = true) {
                    st.deleting = null
                    ask(Msg.Tasks(session = sid, delete = t.id.orEmpty()).json(), "delete")
                    st.page = "list"
                }
            },
            dismissButton = { Button(Wording.Common.cancel) { st.deleting = null } },
            containerColor = c.dialog,
        )
    }
}

/** A task's page: its header (back, its name, Run, Change, Delete), then its triggers, inputs and runs, each a compact
 * list. */
@Composable
private fun TaskView(t: Msg.Task, runs: List<Msg.TaskRun>, offset: Int, back: () -> Unit, run: () -> Unit, change: () -> Unit,
                     delete: () -> Unit, addTrigger: () -> Unit, removeTrigger: (Msg.TaskTrigger) -> Unit, editForm: () -> Unit,
                     openRun: (Msg.TaskRun) -> Unit, notify: (Boolean, Boolean) -> Unit, bind: (Msg.TaskVariable) -> Unit) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxSize()) {
        PageHeader(Wording.Tasks.title, t.name.orEmpty().ifBlank { Wording.Tasks.task }, back) {
            IconButton(Adwaita.MediaPlaybackStart, Wording.Tasks.run, onClick = run)
            IconButton(Adwaita.DocumentEdit, Wording.Tasks.change, onClick = change)
            IconButton(Adwaita.UserTrash, Wording.Common.delete, onClick = delete)
        }
        Scrolled {
            if (t.runtime != "bot") BoxedList(listOf(true, false), "") { failure ->
                if (failure) SwitchRow(Wording.Tasks.notifyFailure, null, t.notifyFailure ?: true) { on -> notify(true, on) }
                else SwitchRow(Wording.Tasks.notifyExit, null, t.notifyExit ?: false) { on -> notify(false, on) }
            }
            GroupHeading(Wording.Tasks.triggers) { IconButton(Adwaita.ListAdd, Wording.Tasks.addTrigger, onClick = addTrigger) }
            BoxedList(t.triggers.orEmpty(), Wording.Tasks.byHand) { tr ->
                ActionRow(triggerText(tr), null, compact = true, prefix = {
                    kindIcon(tr.kind)?.let { Icon(it, kindWord(tr.kind), tint = c.fg, modifier = Modifier.size(16.dp.icon)) }
                }, suffix = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        tr.error?.ifBlank { null }?.let { e ->
                            Box(Modifier.size(Gap.barButton).tip(e), contentAlignment = Alignment.Center) {
                                Icon(Adwaita.DialogWarning, null, tint = c.warning, modifier = Modifier.size(16.dp.icon))
                            }
                        }
                        IconButton(Adwaita.ListRemove, Wording.Tasks.removeTrigger) { removeTrigger(tr) }
                    }
                })
            }
            GroupHeading(Wording.SignalCard.inputs) { IconButton(Adwaita.DocumentEdit, Wording.Tasks.change, onClick = editForm) }
            BoxedList(t.form.orEmpty(), Wording.SignalCard.noInputs) { f ->
                ActionRow(f.label?.ifBlank { null } ?: f.name.orEmpty(), null, compact = true, suffix = {
                    Text(typeWord(f.type), style = Type.body, color = c.dim)
                })
            }
            if (!t.variables.isNullOrEmpty()) {
                GroupHeading(Wording.Tasks.variables)
                BoxedList(t.variables.orEmpty(), "") { v ->
                    val b = t.bindings?.get(v.name.orEmpty())
                    ActionRow(v.name.orEmpty(), null, onClick = { bind(v) }, compact = true, suffix = {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            t.warnings?.get(v.name.orEmpty())?.takeIf { b != null }?.let { WarningMark(it) }
                            Text(boundText(b), style = Type.body, color = c.dim, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.widthIn(max = 180.dp))
                        }
                    })
                }
            }
            GroupHeading(Wording.Tasks.runs)
            BoxedList(runs, Wording.Tasks.noRuns) { r ->
                val title = hostWhen(r.started?.toDouble(), r.offset?.toInt() ?: offset, short = true)
                ActionRow(title, null, onClick = { openRun(r) }, compact = true, prefix = { RunState(r.status) }, suffix = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        kindIcon(r.kind)?.let { Icon(it, kindWord(r.kind), tint = c.dim, modifier = Modifier.size(16.dp.icon)) }
                        r.version?.let { Text(it, style = Type.mono, color = c.dim) }
                    }
                })
            }
            Spacer(Modifier.padding(bottom = 6.dp))
        }
    }
}

/** Whether a run's output and errors wrap at the page's width (setting task_log_wrap, as Baude's: on unless turned off). */
internal object LogWrap {
    private fun prefs() = Mesh.app.getSharedPreferences("settings", android.content.Context.MODE_PRIVATE)
    var on by mutableStateOf(prefs().getBoolean("task_log_wrap", true))
    fun toggle() {
        on = !on
        prefs().edit().putBoolean("task_log_wrap", on).apply()
    }
}

/** A run's page: its header (back, '<task> · <when>', Wrap, Stop while it's going), one line of its facts (why it failed in
 * place of its state, if it did), Started (the chats it started, as their host lists them now: working, waiting or
 * done, each opened as it's tapped), and its log: the script's output and its errors each in code blocks of their own
 * (errors in the error colour), its asks of the Bot and the Bot's answers as cards, and what each chat it started
 * said as its turn ended, the rest as plain lines. */
/** A run in the list (a script run once, or a task's in Finished): what it does (an inline script's one line, else its
 * task's name), its state, when it ran, and the chat it was run from, a tap away (BaudeInternal#654). */
@Composable
private fun RunRow(r: Msg.TaskRun, offset: Int, hostId: String, task: String? = null, open: () -> Unit) {
    val c = LocalBaude.current
    val title = if (r.task != "inline") task?.ifBlank { null } ?: r.name?.ifBlank { null } ?: Wording.Tasks.task
        else r.description?.ifBlank { null } ?: r.name.orEmpty().takeIf { it.isNotBlank() && it != "inline" } ?: Wording.Tasks.inlineName
    ActionRow(title, null, onClick = open, prefix = { RunState(r.status) }, suffix = {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(hostWhen(r.started?.toDouble(), r.offset?.toInt() ?: offset, short = true), style = Type.body, color = c.dim)
            r.from?.let { from -> IconButton(Adwaita.MailReplySender, Wording.Tasks.openFrom) { Meta.opener(hostId, from) } }
        }
    })
}

@Composable
private fun RunView(r: Msg.TaskRun, log: List<Msg.TaskLogLine>, bot: String, task: String, offset: Int, hostId: String,
                    chats: List<Msg.Session>, back: () -> Unit, stop: () -> Unit, openChat: (String) -> Unit) {
    val c = LocalBaude.current
    Column(Modifier.fillMaxSize()) {
        PageHeader(task, "$task · ${hostWhen(r.started?.toDouble(), r.offset?.toInt() ?: offset)}", back) {
            IconButton(Adwaita.Wrap, Wording.CodeView.wrap, background = if (LogWrap.on) c.fg.copy(alpha = 0.10f) else null) {
                LogWrap.toggle()
            }
            if (going(r.status)) IconButton(Adwaita.MediaPlaybackStop, Wording.Common.stop, onClick = stop)
        }
        Row(Modifier.padding(start = 10.dp, end = 10.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)) { // (its state's icon first, as Baude's run page has it)
            RunState(r.status)
            // (how it went: its icon, and why when it failed)
            Text(listOfNotNull(r.error?.ifBlank { null }, kindWord(r.kind), r.seconds?.let { span(it.toDouble()) })
                .joinToString(" · "),
                style = Type.caption, color = c.dim)
        }
        r.description?.ifBlank { null }?.let { // (an inline script's one line: what it does)
            Text(it, style = Type.body, color = c.fg, modifier = Modifier.padding(start = 10.dp, end = 10.dp, bottom = 6.dp))
        }
        r.from?.let { from -> // (the chat it was run from, a tap away: BaudeInternal#654)
            BoxedList(listOf(from), "") { id ->
                ActionRow(Wording.Tasks.ranFrom(chat = Mesh.session(hostId, id)?.let { chatName(it) } ?: id.take(8)), null,
                    onClick = { openChat(id) }, suffix = { Icon(Adwaita.GoNext, null, tint = c.dim, modifier = Modifier.size(16.dp.icon)) })
            }
        }
        if (chats.isNotEmpty()) {
            GroupHeading(Wording.Tasks.startedChats)
            BoxedList(chats, "") { s ->
                ActionRow(chatName(s) ?: Wording.Tasks.task, null, onClick = { openChat(s.id.orEmpty()) },
                    prefix = { StatusDot(if (s.state == "working") "working" else "done", s.state == "waiting" || !s.asks.isNullOrEmpty()) },
                    suffix = { Icon(Adwaita.GoNext, null, tint = c.dim, modifier = Modifier.size(16.dp.icon)) })
            }
        }
        // (what it says and does in order; its raw output and errors under Output at the foot, folded as a subagent's
        // thinking is, consecutive output lines one block and consecutive errors another: #529)
        val parts = mutableListOf<List<Msg.TaskLogLine>>()
        val output = mutableListOf<List<Msg.TaskLogLine>>()
        for (l in log) {
            if (l.kind == "out" || l.kind == "err") {
                val prev = output.lastOrNull()
                if (prev != null && prev.first().kind == l.kind) output[output.size - 1] = prev + l else output.add(listOf(l))
            } else parts.add(listOf(l))
        }
        val said = log.any { it.kind == "say" }
        var outputOpen by remember(r.id) { mutableStateOf<Boolean?>(null) } // (null: as it is by itself)
        val opened = outputOpen ?: (r.status == "failed" || !said)
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 10.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (p in parts) {
                val l = p.first()
                when (l.kind) {
                    "say" -> MarkdownView(l.text.orEmpty())
                    "ask", "answer", "agent" -> Column(Modifier.fillMaxWidth().card(c), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        val chat = chats.firstOrNull { it.id == l.session }?.let(::chatName) ?: Wording.Tasks.aChat
                        Text(when {
                            l.kind == "agent" && (l.over ?: if (l.error == true) "failed" else "finished") == "stopped" ->
                                Wording.Tasks.agentStopped(name = chat)
                            l.kind == "agent" && (l.over == "failed" || l.over == null && l.error == true) ->
                                Wording.Tasks.agentFailed(name = chat)
                            l.kind == "agent" -> Wording.Tasks.agentDone(name = chat)
                            l.kind == "answer" -> Wording.Tasks.botAnswered(bot = bot)
                            l.error == true -> Wording.Tasks.handedBot(bot = bot)
                            else -> Wording.Tasks.askedBot(bot = bot)
                        }, style = Type.bold, color = c.fg)
                        val values = l.values?.takeIf { it.length() > 0 }
                        Text(l.text.orEmpty().ifBlank { values?.toString(1).orEmpty() }, style = Type.body, color = c.fg)
                    }
                    "warning" -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Icon(Adwaita.DialogWarning, null, tint = c.warning, modifier = Modifier.size(16.dp.icon))
                        Text(l.text.orEmpty(), style = Type.body, color = c.fg)
                    }
                    else -> Text(l.text.orEmpty(), style = Type.body, color = c.fg)
                }
            }
            if (output.isNotEmpty()) {
                Text((if (opened) "▾ " else "▸ ") + Wording.Tasks.outputLines(n = output.sumOf { it.size }), style = Type.bold,
                    color = c.dim, modifier = Modifier.clip(RoundedCornerShape(6.dp)).clickable { outputOpen = !opened }
                        .padding(vertical = 6.dp))
                if (opened) for (p in output) LogBlock(p, LogWrap.on)
            }
            Spacer(Modifier.padding(bottom = 6.dp))
        }
    }
}

/** A run's output, or its errors, a code block's panel (errors in the error colour): its lines wrapped at its width,
 * or scrolled sideways. */
@Composable
private fun LogBlock(lines: List<Msg.TaskLogLine>, wrap: Boolean) {
    val c = LocalBaude.current
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(Gap.codeRadius)).background(c.raised.compositeOver(c.inside))
        .then(if (wrap) Modifier else Modifier.horizontalScroll(rememberScrollState())).padding(horizontal = 8.dp, vertical = 6.dp)) {
        Column {
            for (l in lines) Text(l.text.orEmpty(), style = Type.mono, color = if (l.kind == "err") c.error else c.fg, softWrap = wrap)
        }
    }
}

/** A label over a control, in a dialog. */
@Composable
private fun Label(text: String) {
    Text(text, style = Type.body, color = LocalBaude.current.fg)
}

/** Change Task: its name. */
@Composable
private fun TaskDialog(t: Msg.Task, done: (JSONObject?) -> Unit) {
    val c = LocalBaude.current
    var name by remember { mutableStateOf(t.name.orEmpty()) }
    AlertDialog(
        onDismissRequest = { done(null) },
        title = { Text(Wording.Tasks.changeHeading) },
        text = {
            Column(Modifier.heightIn(max = 520.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Field(name, { name = it }, Wording.Common.name)
            }
        },
        confirmButton = {
            Button(Wording.Common.save, suggested = true) { done(whole(t).put("name", name)) }
        },
        dismissButton = { Button(Wording.Common.cancel) { done(null) } },
        containerColor = c.dialog,
    )
}

/** A field's default as the run form fills it (a number as the host has it). */
internal fun defaultText(f: Msg.TaskField): String = when (val d = f.default) {
    null, JSONObject.NULL -> ""
    else -> d.toString()
}

private val NUMBER = Regex("[+-]?(?:[0-9]+\\.?[0-9]*|\\.[0-9]+)(?:[eE][+-]?[0-9]+)?")

/** Text as the number it is (a Long when whole and small, else a Double): null for text that isn't a finite number in
 * plain digits (not NaN, Infinity, 1e999, 1_000 or 1f), and for empty text. */
internal fun numberOf(text: String): Number? {
    val s = text.trim()
    if (!NUMBER.matches(s)) return null
    val d = s.toDoubleOrNull()?.takeIf { it.isFinite() } ?: return null
    return s.toLongOrNull() ?: d
}

/** A field's default value in a form's state map (Boolean for bool, String for the rest). */
internal fun fieldDefault(f: Msg.TaskField): Any = when (f.type) {
    "bool" -> f.default == true
    "choice" -> defaultText(f).ifBlank { f.choices.orEmpty().firstOrNull().orEmpty() }
    else -> defaultText(f)
}

/** Whether a field's current value is fit to send: a number must be finite, or empty when optional. */
internal fun fieldValid(f: Msg.TaskField, value: Any?): Boolean {
    if (f.type != "number") return true
    val text = value?.toString().orEmpty()
    return if (text.isBlank()) f.required != true else numberOf(text) != null
}

/** A form's values as they're sent: bool as Boolean, number as Number (omitted when empty), rest as String. */
internal fun fieldValuesJson(fields: List<Msg.TaskField>, values: Map<String, Any>): JSONObject = JSONObject().apply {
    for (f in fields) {
        val n = f.name ?: continue
        val x = values[n] ?: continue
        when (f.type) {
            "bool" -> put(n, x == true)
            "number" -> numberOf(x.toString())?.let { put(n, it) }
            else -> put(n, x.toString())
        }
    }
}

/** A list of TaskFields as setting rows: bool as CheckRow, choice as Choice, text as
 * EntryRow; number as an entry at the row's end (suffixNumber) or an EntryRow, highlighted while invalid. */
@Composable
internal fun TaskFormRows(fields: List<Msg.TaskField>, values: SnapshotStateMap<String, Any>,
                          enabled: Boolean = true, suffixNumber: Boolean = false, onEnter: () -> Unit = {}) {
    val c = LocalBaude.current
    Box(Modifier.alpha(if (enabled) 1f else 0.5f)) {
        BoxedList(fields, "", inset = 0.dp) { f ->
            val n = f.name.orEmpty()
            val label = f.label?.ifBlank { null } ?: n
            val text = values[n]?.toString().orEmpty()
            val bad = !fieldValid(f, values[n])
            when {
                f.type == "bool" -> CheckRow(label, values[n] == true, enabled = enabled, titleLines = Int.MAX_VALUE) { values[n] = it }
                f.type == "choice" -> Choice(label, f.choices.orEmpty(), text, { it }, enabled = enabled,
                    titleLines = Int.MAX_VALUE) { values[n] = it }
                f.type == "number" && suffixNumber -> ActionRow(label, null, titleLines = Int.MAX_VALUE, suffix = {
                    Box(Modifier.width(96.dp).clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))
                        .padding(horizontal = 10.dp, vertical = 8.dp)) {
                        BasicTextField(text, { values[n] = it }, enabled = enabled, singleLine = true,
                            textStyle = Type.body.copy(color = if (bad) c.destructive else c.fg), cursorBrush = SolidColor(c.accentBg),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.fillMaxWidth())
                    }
                })
                else -> EntryRow(label, text, if (f.type == "number") KeyboardType.Number else KeyboardType.Text,
                    bad, enabled, onEnter) { values[n] = it }
            }
        }
    }
}

/** Run <task>: a row for each of its inputs as the settings have them (TaskFormRows), titled with its label and filled
 * with its default; Cancel and Run. */
@Composable
private fun RunForm(t: Msg.Task, done: (JSONObject?) -> Unit) {
    val c = LocalBaude.current
    val fields = t.form.orEmpty()
    val values = remember { mutableStateMapOf<String, Any>().apply {
        for (f in fields) put(f.name.orEmpty(), fieldDefault(f))
    } }
    val filledIn = fields.all { fieldValid(it, values[it.name.orEmpty()]) }
    fun filled() = fieldValuesJson(fields, values)
    AlertDialog(
        onDismissRequest = { done(null) },
        title = { Text(Wording.Tasks.runHeading(name = t.name.orEmpty())) },
        text = {
            Column(Modifier.heightIn(max = 520.dp).verticalScroll(rememberScrollState())) {
                TaskFormRows(fields, values, onEnter = { if (filledIn) done(filled()) })
            }
        },
        confirmButton = { Button(Wording.Tasks.run, suggested = true, enabled = filledIn) { done(filled()) } },
        dismissButton = { Button(Wording.Common.cancel) { done(null) } },
        containerColor = c.dialog,
    )
}

/** A row to type in (Adw.EntryRow): its title small over what's typed, a pencil after; bad highlights title and text in
 * the error colour. */
@Composable
internal fun EntryRow(title: String, value: String, keyboard: KeyboardType = KeyboardType.Text, bad: Boolean = false,
                      enabled: Boolean = true, enter: () -> Unit = {}, set: (String) -> Unit) {
    val c = LocalBaude.current
    Row(Modifier.fillMaxWidth().heightIn(min = 50.dp).padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, style = Type.caption, color = if (bad) c.destructive else c.dim)
            BasicTextField(value, set, enabled = enabled, singleLine = true,
                textStyle = Type.body.copy(color = if (bad) c.destructive else c.fg),
                cursorBrush = SolidColor(c.accentBg), modifier = Modifier.fillMaxWidth(),
                keyboardOptions = KeyboardOptions(keyboardType = keyboard, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { enter() }))
        }
        Icon(Adwaita.DocumentEdit, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
    }
}

/** Add Trigger: a schedule (every so many minutes or hours, or at a time of day on the days picked) or a git push (a
 * repo's folder on the host and its branch), and which of its payload's keys fills each field of the form. */
@Composable
private fun TriggerDialog(t: Msg.Task, clock: Msg.Clock, done: (Msg.TaskTrigger?) -> Unit) {
    val c = LocalBaude.current
    var kind by remember { mutableStateOf("schedule") }
    var atTime by remember { mutableStateOf(true) }
    var hours by remember { mutableStateOf(true) }
    var count by remember { mutableStateOf("1") }
    var at by remember { mutableStateOf("09:00") }
    val days = remember { mutableStateListOf(0, 1, 2, 3, 4) }
    var repo by remember { mutableStateOf("") }
    var branch by remember { mutableStateOf("main") }
    val fields = t.form.orEmpty().mapNotNull { it.name }
    val fills = remember { mutableStateOf(mapOf<String, String>()) } // (a field: the key picked; else its own name's, if any)
    val keys = payloadKeys(kind)
    fun from(field: String) = fills.value[field]?.takeIf { it == "" || it in keys } ?: field.takeIf { it in keys } ?: ""
    AlertDialog(
        onDismissRequest = { done(null) },
        title = { Text(Wording.Tasks.triggerHeading) },
        text = {
            Column(Modifier.heightIn(max = 520.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Picker(if (kind == "git_push") Wording.Tasks.gitPush else Wording.Tasks.schedule, Wording.Tasks.triggerHeading,
                    listOf(Wording.Tasks.schedule to "schedule", Wording.Tasks.gitPush to "git_push"), kind) { kind = it }
                if (kind == "schedule") {
                    Picker(if (atTime) Wording.Tasks.atATime else Wording.Tasks.every, Wording.Tasks.schedule,
                        listOf(Wording.Tasks.every to "every", Wording.Tasks.atATime to "at"), if (atTime) "at" else "every") { atTime = it == "at" }
                    if (!atTime) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Box(Modifier.width(80.dp)) { NumberField(count) { count = it.filter(Char::isDigit).take(4) } }
                        Picker(if (hours) Wording.Tasks.hours else Wording.Tasks.minutes, Wording.Tasks.every,
                            listOf(Wording.Tasks.minutes to "m", Wording.Tasks.hours to "h"), if (hours) "h" else "m") { hours = it == "h" }
                    } else {
                        Text(clock.zone?.ifBlank { null }?.let { Wording.Tasks.timesIn(zone = it) } ?: Wording.Tasks.hostClock,
                            style = Type.caption, color = c.dim)
                        Box(Modifier.width(90.dp)) { NumberField(at, "HH:MM") { at = it.filter { ch -> ch.isDigit() || ch == ':' }.take(5) } }
                        Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                            DAYS.forEachIndexed { i, d ->
                                val on = i in days
                                Text(d, style = Type.caption, color = if (on) c.accentFg else c.fg, modifier = Modifier
                                    .clip(RoundedCornerShape(6.dp)).background(if (on) c.accentBg else c.fg.copy(alpha = 0.10f))
                                    .clickable { if (on) days.remove(i) else days.add(i) }.padding(horizontal = 6.dp, vertical = 6.dp))
                            }
                        }
                    }
                } else {
                    Label(Wording.Tasks.repo)
                    Field(repo, { repo = it }, "")
                    Label(Wording.Lookup.branch)
                    Field(branch, { branch = it }, "")
                }
                if (fields.isNotEmpty()) {
                    Text(Wording.Tasks.fills, style = Type.folder, color = c.dim, modifier = Modifier.padding(top = 4.dp))
                    for (f in fields) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(Wording.Tasks.fillsField(field = f), style = Type.body, color = c.fg, modifier = Modifier.weight(1f))
                        val picked = from(f)
                        Picker(picked.ifBlank { Wording.Tasks.nothing }, Wording.Tasks.fillsField(field = f),
                            listOf(Wording.Tasks.nothing to "") + keys.map { it to it }, picked) { fills.value = fills.value + (f to it) }
                    }
                }
            }
        },
        confirmButton = {
            Button(Wording.Common.save, suggested = true) {
                val map = fields.associateWith { from(it) }.filterValues { it.isNotEmpty() }
                done(if (kind == "git_push") Msg.TaskTrigger(kind = kind, repo = repo, branch = branch.ifBlank { "main" }, fills = map)
                    else if (atTime) Msg.TaskTrigger(kind = kind, at = at, days = days.sorted(), fills = map)
                    else Msg.TaskTrigger(kind = kind, fills = map, every = (count.toIntOrNull() ?: 1).let { n -> // (as the host takes it)
                        if (hours) n.coerceIn(1, 744) * 60 else n.coerceIn(5, 44640) }))
            }
        },
        dismissButton = { Button(Wording.Common.cancel) { done(null) } },
        containerColor = c.dialog,
    )
}

/** One input in the inputs dialog, as it's being written. */
private class FieldDraft(name: String, type: String, choices: String, default: String, val label: String?) {
    var name by mutableStateOf(name)
    var type by mutableStateOf(type)
    var choices by mutableStateOf(choices)
    var default by mutableStateOf(default)
}

/** Change Inputs: a row for each input (its name, its type, a choice's choices, its default, remove), and Add input. */
@Composable
private fun FormDialog(t: Msg.Task, done: (List<Msg.TaskField>?) -> Unit) {
    val c = LocalBaude.current
    val drafts = remember { mutableStateListOf<FieldDraft>().apply { addAll(t.form.orEmpty().map { f ->
        FieldDraft(f.name.orEmpty(), f.type ?: "text", f.choices.orEmpty().joinToString(", "), defaultText(f), f.label) }) } }
    val types = listOf("text", "number", "bool", "choice").map { typeWord(it) to it }
    AlertDialog(
        onDismissRequest = { done(null) },
        title = { Text(Wording.Tasks.inputsHeading) },
        text = {
            Column(Modifier.heightIn(max = 520.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                for (d in drafts.toList()) Column(Modifier.fillMaxWidth().card(c), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Box(Modifier.weight(1f)) { Field(d.name, { d.name = it.filter { ch -> ch.isLetterOrDigit() || ch == '_' } }, Wording.Common.name) }
                        Picker(typeWord(d.type), typeWord(d.type), types, d.type) { d.type = it }
                        IconButton(Adwaita.ListRemove, Wording.Tasks.removeInput) { drafts.remove(d) }
                    }
                    if (d.type == "choice") Field(d.choices, { d.choices = it }, Wording.Tasks.choices)
                    if (d.type == "bool") Row(Modifier.fillMaxWidth().clickable { d.default = (d.default != "true").toString() },
                        verticalAlignment = Alignment.CenterVertically) {
                        Spacer(Modifier.weight(1f))
                        Switch(d.default == "true", { d.default = it.toString() },
                            colors = SwitchDefaults.colors(checkedTrackColor = c.accentBg, checkedThumbColor = c.accentFg))
                    } else Field(d.default, { d.default = it }, "")
                }
                Button(Wording.Tasks.addInput) { drafts.add(FieldDraft("", "text", "", "", null)) }
            }
        },
        confirmButton = {
            Button(Wording.Common.save, suggested = true) {
                done(drafts.filter { it.name.isNotBlank() }.map { d ->
                    val choices = d.choices.split(',').map { it.trim() }.filter { it.isNotEmpty() }
                    Msg.TaskField(name = d.name, label = d.label, type = d.type, choices = if (d.type == "choice") choices else null,
                        default = when (d.type) {
                            "bool" -> d.default == "true"
                            "number" -> d.default.toLongOrNull() ?: d.default.toDoubleOrNull()
                            else -> d.default.ifBlank { null }
                        })
                })
            }
        },
        dismissButton = { Button(Wording.Common.cancel) { done(null) } },
        containerColor = c.dialog,
    )
}

@Composable
private fun NumberField(value: String, hint: String = "", set: (String) -> Unit) {
    val c = LocalBaude.current
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.fg.copy(alpha = 0.08f))
        .padding(horizontal = 10.dp, vertical = 9.dp)) {
        if (value.isEmpty()) Text(hint, style = Type.body, color = c.dim)
        BasicTextField(value, set, singleLine = true, textStyle = Type.body.copy(color = c.fg), cursorBrush = SolidColor(c.accentBg),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), modifier = Modifier.fillMaxWidth())
    }
}

/** Bind <variable>: what's typed, over what its host has of its type (each word typed found in its name or where it is),
 * one tapped to pick it, or whatever's typed; a model's effort beside it. Clear unbinds it. done(false, _): cancelled. */
@Composable
private fun BindDialog(v: Msg.TaskVariable, bound: Msg.TaskBinding?, choices: List<Msg.TaskChoice>,
                       done: (Boolean, Msg.TaskBinding?) -> Unit) {
    val c = LocalBaude.current
    fun shown(b: Msg.TaskBinding?) = b?.label?.ifBlank { null } ?: b?.value.orEmpty()
    var text by remember { mutableStateOf(shown(bound)) }
    var picked by remember { mutableStateOf(bound) }
    var effort by remember { mutableStateOf(bound?.effort.orEmpty()) }
    val pickedShown = picked != null && text == shown(picked)
    val words = if (pickedShown) emptyList() else text.lowercase().split(' ').filter { it.isNotBlank() }
    val hits = choices.filter { ch ->
        val hay = listOfNotNull(ch.binding?.label, ch.binding?.value, ch.detail).joinToString(" ").lowercase()
        words.all { it in hay }
    }.take(100)
    val efforts = (choices.firstOrNull { it.binding?.value == picked?.value }?.efforts.orEmpty() +
        listOfNotNull(effort.ifBlank { null })).distinct()
    fun made(): Msg.TaskBinding? {
        val typed = text.trim()
        val same = choices.firstOrNull { ch -> ch.binding?.label.equals(typed, true) || ch.binding?.value.equals(typed, true) }?.binding
        val base = if (pickedShown) picked else same ?: typed.ifBlank { null }?.let { Msg.TaskBinding(value = it) }
        return if (base == null || v.type != "model") base else Msg.TaskBinding(value = base.value, label = base.label,
            host = base.host, effort = effort.ifBlank { null })
    }
    AlertDialog(
        onDismissRequest = { done(false, null) },
        title = { Text(Wording.Tasks.bindHeading(name = v.name.orEmpty())) },
        text = {
            Column(Modifier.heightIn(max = 520.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Field(text, { text = it; if (picked != null && it != shown(picked)) picked = null }, variableWord(v.type))
                if (hits.isNotEmpty()) Column(Modifier.heightIn(max = 260.dp).verticalScroll(rememberScrollState())) {
                    BoxedList(hits, "", inset = 0.dp) { ch ->
                        ActionRow(shown(ch.binding), null, compact = true, onClick = {
                            picked = ch.binding
                            text = shown(ch.binding)
                        }, suffix = {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                ch.detail?.ifBlank { null }?.let { Text(it, style = Type.body, color = c.dim, maxLines = 1,
                                    overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 140.dp)) }
                                if (picked?.value == ch.binding?.value) Icon(Adwaita.ObjectSelect, null, tint = c.fg, modifier = Modifier.size(16.dp.icon))
                            }
                        })
                    }
                }
                if (v.type == "model") Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(Wording.MetaSettings.effort, style = Type.body, color = c.fg, modifier = Modifier.weight(1f))
                    Picker(effort.ifBlank { Wording.MetaSettings.effortDefault }, Wording.MetaSettings.effort,
                        listOf(Wording.MetaSettings.effortDefault to "") + efforts.map { it to it }, effort) { effort = it }
                }
            }
        },
        confirmButton = { Button(Wording.Common.save, suggested = true) { done(true, made()) } },
        dismissButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(Wording.Common.cancel) { done(false, null) }
                if (bound != null) Button(Wording.Common.clear) { done(true, null) }
            }
        },
        containerColor = c.dialog,
    )
}
