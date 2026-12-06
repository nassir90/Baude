package dev.baude.android.screenshots

import dev.baude.android.Msg
import dev.baude.android.TasksState
import org.json.JSONObject

/** A Bot's tasks as its host would list them (made up: no host asked), for the Tasks page drawn by the rigs: three
 * tasks, Deploy site's page with its triggers, inputs and runs, and a run of it that failed and was handed to
 * its Bot, Juniper. Times are from now, on a clock at UTC. */
object TaskFixtures {
    private val now get() = System.currentTimeMillis() / 1000.0

    /** Today at hh:mm (UTC), or days back. */
    private fun at(hh: Int, mm: Int, daysBack: Int = 0): Double {
        val day = Math.floor(now / 86_400) * 86_400 - daysBack * 86_400.0
        return day + hh * 3600 + mm * 60
    }

    const val DEPLOY_SCRIPT = """import subprocess
import baudetask as task

@task.main
def deploy(inputs):
    branch = inputs["branch"]
    task.say(f"deploying {branch}")
    subprocess.run(["git", "checkout", branch], check=True)
    subprocess.run(["make", "publish"], check=True)
    if inputs["notify"]:
        task.say("published")"""

    private val form = listOf(
        Msg.TaskField(name = "force", label = "Rebuild and redeploy even when staging has nothing new", type = "bool", default = false),
        Msg.TaskField(name = "notify", label = "Tell the channel once it's published", type = "bool", default = true),
        Msg.TaskField(name = "branch", label = "Branch", type = "text", default = "main"),
        Msg.TaskField(name = "target", label = "Target", type = "choice", choices = listOf("staging", "local", "preview"), default = "local"))
    private val triggers = listOf(
        Msg.TaskTrigger(id = "g1", kind = "git_push", repo = "~/projects/site", branch = "main", pollS = 60, fills = mapOf("branch" to "branch")),
        Msg.TaskTrigger(id = "s1", kind = "schedule", at = "09:00", days = listOf(0, 1, 2, 3, 4)))

    private fun run(id: String, task: String, name: String, status: String, kind: String, started: Double, seconds: Double?,
                    version: String) =
        Msg.TaskRun(id = id, task = task, name = name, status = status, kind = kind, started = started,
            ended = seconds?.let { started + it }, seconds = seconds, version = version)

    private const val V = "3f9c2a7e41b0"
    private const val V_OLD = "8a21d04c77e3"

    val runs get() = listOf(
        run("r4", "t1", "Deploy site", "done", "git_push", now - 2 * 3600, 48.0, V),
        run("r3", "t1", "Deploy site", "failed", "schedule", at(9, 0, 1), 72.0, V),
        run("r2", "t1", "Deploy site", "done", "manual", at(16, 20, 2), 21.0, V_OLD),
        run("r1", "t1", "Deploy site", "done", "schedule", at(9, 0, 3), 186.0, V_OLD))

    val deploy get() = Msg.Task(id = "t1", name = "Deploy site", runtime = "python", script = DEPLOY_SCRIPT, version = V, form = form,
        triggers = triggers, notifyFailure = true, notifyExit = true, paused = false, last = runs.first())

    val tasks get() = listOf(
        deploy,
        Msg.Task(id = "t2", name = "Nightly backup", runtime = "shell", version = "c03b91fe2d48", notifyFailure = true, paused = true,
            triggers = listOf(Msg.TaskTrigger(id = "s2", kind = "schedule", at = "02:30", days = (0..6).toList())),
            last = run("b9", "t2", "Nightly backup", "failed", "schedule", at(2, 30), 14.0, "c03b91fe2d48")),
        Msg.Task(id = "t3", name = "Triage issues", runtime = "bot", version = "51e7aa09bd32", notifyFailure = true, paused = false,
            triggers = listOf(Msg.TaskTrigger(id = "s3", kind = "schedule", every = 120)),
            last = run("i5", "t3", "Triage issues", "running", "schedule", now - 40, null, "51e7aa09bd32")))

    /** Scripts Juniper ran once (inline_task), newest first: one still going, one named, one not. */
    val inline get() = listOf(
        run("n3", "inline", "Wait for the release build", "running", "manual", now - 90, null, "9d04e1b2c6aa"),
        run("n2", "inline", "Check the sign-in page", "done", "manual", now - 50 * 60, 12.0, "e51a7c3f0b19"),
        run("n1", "inline", "Inline script", "failed", "manual", at(11, 5, 1), 3.0, "07bc4f9ad213"))

    private fun line(kind: String, text: String, error: Boolean? = null, values: JSONObject? = null) =
        Msg.TaskLogLine(at = now, kind = kind, text = text, error = error, values = values)

    /** Run r3's log: output, an error, and the failure handed to Juniper with its answer. */
    val failedLog get() = listOf(
        line("say", "deploying main"),
        line("out", "Already on 'main'"),
        line("out", "Your branch is up to date with 'origin/main'."),
        line("out", "building 14 pages… done"),
        line("out", "uploading public/ to the staging bucket (14 files, 1.2 MB) with cache-control max-age=300 on every page"),
        line("err", "Traceback (most recent call last):"),
        line("err", "  File \"deploy.py\", line 9, in deploy"),
        line("err", "    subprocess.run([\"make\", \"publish\"], check=True)"),
        line("err", "subprocess.CalledProcessError: Command '['make', 'publish']' returned non-zero exit status 2."),
        line("ask", "It failed: make publish exited with 2. Find out why.", error = true),
        line("answer", "The upload's key had expired. I renewed it and ran the task again: that run finished in 51 s."))

    /** The list. */
    fun list() = TasksState(live = false).apply {
        tasks.addAll(TaskFixtures.tasks)
        inline.addAll(TaskFixtures.inline)
        clock = Msg.Clock(zone = "UTC", offset = 0)
        loaded = true
    }

    /** Deploy site's page. */
    fun page() = list().apply {
        task = deploy
        runs.addAll(TaskFixtures.runs)
        page = "task"
    }

    /** The chats a run of Deploy site started on its failure (one done, one still working), as h1 lists them. */
    val started get() = listOf(
        Msg.Session(id = "c1", title = "Why the deploy failed", state = "idle", spawnedBy = "s1",
            taskRun = Msg.TaskRunRef(bot = "s1", task = "t1", run = "r3", name = "Deploy site")),
        Msg.Session(id = "c2", title = "Check the release links", state = "working", spawnedBy = "s1",
            taskRun = Msg.TaskRunRef(bot = "s1", task = "t1", run = "r3", name = "Deploy site")))

    /** That run, falling back to one-shot agents: Started, and what the done one said. */
    fun startedRun() = page().apply {
        run = TaskFixtures.runs[1].let { Msg.TaskRun.from(it.json().put("status", "done").put("offset", 0)
            .put("chats", org.json.JSONArray(listOf("c1", "c2")))) }
        log.addAll(listOf(line("say", "deploying main"), line("err", "upload failed: the key has expired"),
            Msg.TaskLogLine(at = now, kind = "agent", text = "The bucket's key expired yesterday. Renew it, then run the task again.",
                session = "c1")))
        bot = "Juniper"
        page = "run"
    }

    /** A run of Deploy site waiting for input: its script asked Juniper which bucket, the answer not in yet. */
    val waiting get() = run("r5", "t1", "Deploy site", "asking", "manual", now - 25 * 60, null, V)

    /** The list, Deploy site's last run waiting for input. */
    fun waitingList() = list().apply {
        tasks[0] = Msg.Task.from(deploy.json().put("last", waiting.json()))
    }

    /** Deploy site's page, its newest run waiting for input. */
    fun waitingPage() = waitingList().apply {
        task = tasks[0]
        runs.addAll(listOf(waiting) + TaskFixtures.runs)
        page = "task"
    }

    /** That run's page: what it said, and its ask, not answered yet. */
    fun waitingRun() = waitingPage().apply {
        run = Msg.TaskRun.from(waiting.json().put("offset", 0).put("asks", 1))
        log.addAll(listOf(line("say", "deploying main"), line("out", "building 14 pages… done"),
            line("ask", "Which bucket does site go to?\n\nAnswer with only a JSON object with these fields:\n" +
                "- bucket: one of \"staging\", \"production\"")))
        bot = "Juniper"
        page = "run"
    }

    /** The run that failed, its log. */
    fun failedRun() = page().apply {
        run = TaskFixtures.runs[1].let { Msg.TaskRun.from(it.json().put("handed", true).put("exit", 2)
            .put("error", "exited with 2").put("offset", 0)) }
        log.addAll(failedLog)
        bot = "Juniper"
        page = "run"
    }

    /** A run whose script says what it found (#529): its says as messages, its raw output folded under Output. */
    fun reportRun() = page().apply {
        run = TaskFixtures.runs[0]
        log.addAll(listOf(line("say", "Benchmarked **main @ 8f3c2a1** against last night's run.")) +
            (0 until 40).map { line("out", "bench tokenize: iteration $it 2.1${it % 10} s") } +
            listOf(line("err", "warning: parse is 1.8% slower"),
                line("say", "| Bench | Last night | Tonight |\n|---|---|---|\n| tokenize | 3.02 s | **2.14 s** |\n| parse | 1.10 s | 1.12 s |"),
                line("say", "**tokenize is 29% faster** (the flat merge array). Nothing slower than 5%.")))
        bot = "Juniper"
        page = "run"
    }

    /** Translate notes: its variables, two models (one this host doesn't serve: warned of), a host, one not bound, text. */
    val translate get() = Msg.Task(id = "t4", name = "Translate notes", runtime = "python", version = "5b0e19c4d2aa",
        notifyFailure = true, paused = false,
        variables = listOf(Msg.TaskVariable(name = "Translation Model", type = "model"),
            Msg.TaskVariable(name = "Worker Agent Model", type = "model"),
            Msg.TaskVariable(name = "Terminal Host", type = "terminal_host"),
            Msg.TaskVariable(name = "Browser Host", type = "browser_host"), Msg.TaskVariable(name = "Glossary", type = "text")),
        bindings = mapOf("Translation Model" to Msg.TaskBinding(value = "sonnet", label = "Sonnet 5.5", effort = "low"),
            "Worker Agent Model" to Msg.TaskBinding(value = "ollama/gpt-oss:20b", label = "GPT OSS", effort = "low", host = "mac-mini"),
            "Terminal Host" to Msg.TaskBinding(value = "workshop", label = "workshop"),
            "Glossary" to Msg.TaskBinding(value = "docs/glossary.md")),
        warnings = mapOf("Worker Agent Model" to "Not served on this host"),
        last = run("v1", "t4", "Translate notes", "done", "manual", now - 600, 6.0, "5b0e19c4d2aa"))

    /** The list with Translate notes, warned of. */
    fun variablesList() = list().apply { tasks.add(0, translate) }

    /** Translate notes' page: its Variables. */
    fun variablesPage() = variablesList().apply {
        task = translate
        runs.add(run("v1", "t4", "Translate notes", "done", "manual", now - 600, 6.0, "5b0e19c4d2aa"))
        page = "task"
    }

    /** Bind Translation Model: the host's models offered under it. */
    fun bind() = variablesPage().apply {
        val levels = listOf("low", "medium", "high")
        choices.addAll(listOf(
            Msg.TaskChoice(binding = Msg.TaskBinding(value = "opus", label = "Opus 5.5"), efforts = levels),
            Msg.TaskChoice(binding = Msg.TaskBinding(value = "sonnet", label = "Sonnet 5.5"), efforts = levels),
            Msg.TaskChoice(binding = Msg.TaskBinding(value = "claude-haiku-4-5", label = "Haiku 4.5")),
            Msg.TaskChoice(binding = Msg.TaskBinding(value = "agent/m1/mlx/qwen3-4b", label = "Qwen3 4B", host = "mac-mini"),
                detail = "mac-mini / MLX")))
        binding = translate to translate.variables!![0]
    }

    /** Its run: the warning first in its log, then the script's own fallback. */
    fun variablesRun() = variablesPage().apply {
        run = Msg.TaskRun.from(run("v1", "t4", "Translate notes", "done", "manual", now - 600, 6.0, "5b0e19c4d2aa").json().put("offset", 0))
        log.addAll(listOf(Msg.TaskLogLine(at = now, kind = "warning", text = "Worker Agent Model: Not served on this host",
                variable = "Worker Agent Model"),
            line("say", "translating with Sonnet 5.5 low"),
            line("say", "worker model: Not served on this host - using Sonnet 5.5"),
            line("say", "done: Traduit: notes de version 2.4.")))
        bot = "Juniper"
        page = "run"
    }
}
