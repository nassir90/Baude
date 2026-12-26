//! A Bot's tasks and their runs as they're kept (its folder's tasks.json, runs/ and scripts/), and as they're read: by
//! the host, and with no lock over it by this machine's own apps (reads.rs; BaudeInternal#618).

use std::{
    ops::Deref,
    sync::Arc,
};

use arc_swap::ArcSwap;

use super::*;
use baude_wire::Outgoing;

use crate::{flag::Flag, server::Req};

/// What's read of a Bot's tasks.
#[derive(Clone)]
pub(crate) struct Seen {
    pub folder: PathBuf,
    pub(super) tasks: Arc<Vec<KeptTask>>,
    pub(super) runs: BTreeMap<String, Arc<KeptRun>>,
    /// What's said of each task's variables bound to what isn't there now.
    pub(super) warned: BTreeMap<String, BTreeMap<String, String>>,
    /// What's never shown of a run: masked in all that's kept of it.
    pub(super) secrets: BTreeMap<String, Vec<String>>,
}

/// Every Bot's opened store, by its chat's id, as last published.
#[derive(Default)]
pub(crate) struct Published {
    stores: ArcSwap<BTreeMap<String, Arc<Seen>>>,
    written: Flag,
}

impl Published {
    pub(crate) fn get(&self, sid: &str) -> Option<Arc<Seen>> {
        self.stores.load().get(sid).cloned()
    }
}

/// The stores as they are, for who reads from now on: called with the host's lock held, as it's let go of.
pub(crate) fn publish_stores(tasks: &Tasks) {
    if tasks.published.written.take() {
        let seen = tasks.stores.iter().map(|(sid, st)| (sid.clone(), st.seen.clone())).collect();
        tasks.published.stores.store(Arc::new(seen));
    }
}

/// One Bot's tasks, as they're kept in its folder (folder: <bot_dir>/tasks).
pub(crate) struct Store {
    seen: Arc<Seen>,
    published: Arc<Published>,
}

impl Deref for Store {
    type Target = Seen;
    fn deref(&self) -> &Seen {
        &self.seen
    }
}

impl Seen {
    pub(super) fn find(&self, tid: &str) -> Option<usize> {
        self.tasks.iter().position(|t| t.id == tid)
    }

    pub(super) fn script_path(&self, task: &KeptTask) -> PathBuf {
        let ext = match task.runtime {
            wire::TaskRuntime::Python => "py",
            wire::TaskRuntime::Shell => "sh",
            wire::TaskRuntime::Bot => "md",
        };
        self.folder.join("scripts").join(format!("{}.{ext}", task.version))
    }

    pub(super) fn script(&self, task: &KeptTask) -> String {
        fs::read_to_string(self.script_path(task)).unwrap_or_default()
    }

    pub(super) fn latest(&self, tid: Option<&str>, limit: usize) -> Vec<KeptRun> {
        let mut runs: Vec<&KeptRun> = self.runs.values().map(|r| &**r).filter(|r| tid.is_none_or(|t| r.task == t)).collect();
        runs.sort_by(|a, b| b.started.total_cmp(&a.started));
        runs.into_iter().take(limit).cloned().collect()
    }

    pub(super) fn pictures_dir(&self, rid: &str) -> PathBuf {
        self.folder.join("runs").join(format!("{rid}.pictures"))
    }

    pub(super) fn pictures(&self, rid: &str) -> Vec<wire::InboxPictureData> {
        let listed: Vec<wire::InboxPicture> = self
            .read_log(rid, LOG_SHOWN)
            .into_iter()
            .flat_map(|x| x.pictures.unwrap_or_default())
            .collect();
        let listed = &listed[listed.len().saturating_sub(PICTURES_GIVEN)..];
        let mut out = Vec::new();
        let mut room = GIVEN_BYTES;
        for p in listed.iter().rev() {
            // (one too big to be given is left out, those before it not)
            if p.size.as_i64().unwrap_or(0).max(0) as u64 > room {
                continue;
            }
            let Ok(data) = fs::read(self.pictures_dir(rid).join(&p.name)) else {
                continue;
            };
            room = room.saturating_sub(data.len() as u64);
            out.push(wire::InboxPictureData {
                name: p.name.clone(),
                mime: Some(Some(p.mime.clone())),
                data: Some(STANDARD.encode(&data)),
                ..Default::default()
            });
        }
        out.reverse();
        out
    }

    /// The run rid's log's last limit lines (those that are its lines).
    pub(super) fn read_log(&self, rid: &str, limit: usize) -> Vec<wire::TaskLogLine> {
        let Ok(text) = fs::read(self.folder.join("runs").join(format!("{rid}.log"))) else {
            return Vec::new();
        };
        // (its last line may be half written: not one of its lines yet)
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        lines[lines.len().saturating_sub(limit)..]
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub(super) fn mask_form(&self, rid: &str, form: &[wire::TaskField]) -> Vec<wire::TaskField> {
        mask_form(form, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    pub(super) fn mask_str(&self, rid: &str, text: &str) -> String {
        mask_text(text, self.secrets.get(rid).map_or(&[][..], Vec::as_slice))
    }

    /// A line in the run rid's log, written as it's said now: its text (and its values) masked.
    pub(super) fn log(&self, rid: &str, line: wire::TaskLogLine) {
        let path = self.folder.join("runs").join(format!("{rid}.log"));
        if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
            return;
        }
        let secrets = self.secrets.get(rid).map_or(&[][..], Vec::as_slice);
        let line = wire::TaskLogLine {
            at: number(round3(now())),
            text: cut(&self.mask_str(rid, &line.text), 20000),
            values: line.values.map(|v| {
                v.map(|v| v.into_iter().map(|(k, v)| (k, masked(&v, secrets))).collect())
            }),
            ..line
        };
        let _ = crate::platform::mkdir_mode(path.parent().unwrap(), true, 0o700);
        let mut opts = fs::OpenOptions::new();
        opts.append(true).create(true);
        crate::platform::open_mode(&mut opts, 0o666);
        if let Ok(mut f) = opts.open(&path) {
            let _ = f.write_all(format!("{}\n", serde_json::to_string(&line).unwrap_or_default()).as_bytes());
        }
    }

    /// A task as the wire shows it: its warnings, its last run, when it's next due, and its script if asked for.
    pub(super) fn shown(&self, task: &KeptTask, script: bool) -> wire::Task {
        // (the kept task has the wire's field names: retyped, then what's worked out added)
        let mut out: wire::Task = from_json(task);
        out.fallback = Some(Some(task.notify_failure));
        if let Some(warned) = self.warned.get(&task.id) {
            let warned: BTreeMap<String, String> =
                warned.iter().filter(|(k, _)| task.bindings.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
            if !warned.is_empty() {
                out.warnings = Some(Some(warned));
            }
        }
        out.last = Some(self.latest(Some(&task.id), 1).first().map(KeptRun::shown));
        let next = task
            .triggers
            .iter()
            .filter(|t| t.kind == wire::TaskTriggerKind::Schedule)
            .filter_map(|t| t.next.filter(|n| *n != 0.0))
            .reduce(f64::min);
        out.next = Some(next.filter(|_| !task.paused).map(number));
        if script {
            out.script = Some(Some(self.script(task)));
        }
        out
    }

    /// tasks' answer, for the Bot sid.
    pub(super) fn listing(&self, sid: &str, saved: Option<String>, req: Req) -> Outgoing {
        wire::TasksReply {
            req,
            session: sid.to_owned(),
            tasks: Some(self.tasks.iter().map(|t| self.shown(t, false)).collect()),
            inline: Some(self.latest(Some(INLINE), INLINE_LISTED).iter().map(KeptRun::shown).collect()),
            clock: Some(clock()),
            saved: saved.map(Some),
            ..Default::default()
        }
        .into()
    }

    /// A task as task and task_bind answer it: with its latest runs.
    pub(super) fn task_reply(&self, sid: &str, task: &KeptTask, script: bool, req: Req) -> Outgoing {
        wire::TaskReply {
            req,
            session: sid.to_owned(),
            task: Some(self.shown(task, script)),
            runs: Some(self.latest(Some(&task.id), RUNS_SHOWN).iter().map(KeptRun::shown).collect()),
            clock: Some(clock()),
            ..Default::default()
        }
        .into()
    }

    /// A run as task_run and task_stop answer it, with its log, and the pictures it gave if they're asked for.
    pub(super) fn run_reply(&self, sid: &str, bot: Option<&str>, rid: &str, pictures: bool, req: Req) -> Result<Outgoing, String> {
        let run = self.runs.get(rid).ok_or_else(|| copy("host_errors.no_run"))?;
        Ok(wire::TaskRunReply {
            req,
            session: sid.to_owned(),
            run: run.shown(),
            // (each line as its run wrote it: its log's lines are the wire's TaskLogLine)
            log: Some(self.read_log(rid, LOG_SHOWN)),
            bot: Some(bot.map(str::to_owned)),
            pictures: pictures.then(|| self.pictures(rid)),
            ..Default::default()
        }
        .into())
    }

    /// The answer to one of the requests that only read the tasks of the Bot sid. None for another request.
    pub(crate) fn answer(&self, sid: &str, bot: Option<&str>, request: &Request) -> Option<Outgoing> {
        let req = Some(request.req().cloned());
        let answer = match request {
            Request::Tasks(_) if reads(request) => Ok(self.listing(sid, None, req.clone())),
            Request::TaskGet(g) => match self.find(&g.id) {
                Some(i) => Ok(self.task_reply(sid, &self.tasks[i], g.script == Some(true), req.clone())),
                None => Err(copy("host_errors.no_task")),
            },
            Request::TaskRunGet(g) => self.run_reply(sid, bot, &g.run, g.pictures.flatten() == Some(true), req.clone()),
            _ => return None,
        };
        Some(answer.unwrap_or_else(|e| crate::server::failed(req, e).into()))
    }
}

impl Store {
    /// What's read, to write to: copied first if a reader has it, and published as the host's lock is let go of.
    fn change(&mut self) -> &mut Seen {
        self.published.written.set();
        Arc::make_mut(&mut self.seen)
    }

    /// The tasks, to write to.
    pub(super) fn tasks_mut(&mut self) -> &mut Vec<KeptTask> {
        Arc::make_mut(&mut self.change().tasks)
    }

    /// A task's trigger at, as it is now (if it's there still). By its place: nothing keeps two from having one id.
    pub(super) fn set_trigger(&mut self, tid: &str, at: usize, trigger: KeptTrigger) {
        let Some(i) = self.find(tid) else { return };
        if self.tasks[i].triggers.get(at).is_some_and(|t| t.id == trigger.id) {
            self.tasks_mut()[i].triggers[at] = trigger;
        }
    }

    /// Its Bot's folder is another now (renamed).
    pub(super) fn moved(&mut self, folder: PathBuf) {
        self.change().folder = folder;
    }

    /// What's said of a task's variables now: is it other than it was?
    pub(super) fn warn(&mut self, tid: &str, said: &BTreeMap<String, String>) -> bool {
        let same = self.warned.get(tid).map_or(said.is_empty(), |was| was == said);
        if !same {
            self.change().warned.insert(tid.to_owned(), said.clone());
        }
        !same
    }

    pub(super) fn open(folder: PathBuf, published: Arc<Published>) -> Self {
        /// tasks.json: each task read alone (one this version can't read is left out, not the rest with it).
        #[derive(Default, Deserialize)]
        struct Kept {
            #[serde(default, deserialize_with = "given::each")]
            tasks: Vec<KeptTask>,
        }
        let kept: Kept = fs::read(folder.join("tasks.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        let tasks: Vec<KeptTask> = kept.tasks.into_iter().filter(|t| !t.id.is_empty()).collect();
        let mut runs = BTreeMap::new();
        let dir = folder.join("runs");
        let mut names: Vec<String> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names.iter().filter(|n| n.ends_with(".json")) {
            let Some(mut r) = fs::read(dir.join(n))
                .ok()
                .and_then(|text| serde_json::from_slice::<KeptRun>(&text).ok())
                .filter(|r| !r.id.is_empty())
            else {
                continue;
            };
            if r.going() {
                reap(&r, &folder);
                r.status = wire::TaskRunStatus::Stopped;
                r.ended = r.ended.filter(|e| *e != 0.0).or(Some(r.started));
                r.error = r.error.filter(|e| !e.is_empty()).or_else(|| Some(copy("tasks.host_stopped")));
            }
            runs.insert(r.id.clone(), Arc::new(r));
        }
        published.written.set();
        Self { seen: Arc::new(Seen { folder, tasks: Arc::new(tasks), runs, warned: BTreeMap::new(), secrets: BTreeMap::new() }), published }
    }

    pub(super) fn save(&self) {
        let _ = write_json_indented(&self.folder.join("tasks.json"), &json!({"tasks": *self.tasks}));
    }

    pub(super) fn put_script(&self, task: &KeptTask, script: &str) -> io::Result<()> {
        let path = self.script_path(task);
        if !path.exists() {
            crate::platform::mkdir_mode(path.parent().unwrap(), true, 0o700)?;
            crate::state::write_strict(&path, script.as_bytes(), None)?;
        }
        Ok(())
    }

    /// A run with its secrets masked in what it shows.
    pub(super) fn masked_run(&self, mut run: KeptRun) -> KeptRun {
        let Some(secrets) = self.secrets.get(&run.id).filter(|s| !s.is_empty()) else {
            return run;
        };
        let text = |t: String| mask_text(&t, secrets);
        run.name = run.name.map(text);
        run.error = run.error.map(text);
        run.inputs = run.inputs.map(|v| {
            v.into_iter()
                .map(|(k, v)| {
                    let v = match v {
                        forms::FieldValue::Text(t) => forms::FieldValue::Text(text(t)),
                        other => other,
                    };
                    (k, v)
                })
                .collect()
        });
        run.payload = run.payload.map(|e| e.into_iter().map(|(k, v)| (k, text(v))).collect());
        if let Some(on) = run.stopped_on.as_mut() {
            on.pattern = mask_text(&on.pattern, secrets);
            on.line = mask_text(&on.line, secrets);
        }
        run
    }

    pub(super) fn put_run(&mut self, run: KeptRun) {
        let run = self.masked_run(run);
        let rid = run.id.clone();
        let _ = write_json_indented(&self.folder.join("runs").join(format!("{rid}.json")), &run);
        let task = run.task.clone();
        self.change().runs.insert(rid, Arc::new(run));
        let mut mine: Vec<&Arc<KeptRun>> = self.runs.values().filter(|r| r.task == task).collect();
        if mine.len() > RUNS_KEPT {
            mine.sort_by(|a, b| a.started.total_cmp(&b.started));
            let over = mine.len() - RUNS_KEPT;
            let old: Vec<String> = mine[..over].iter().filter(|r| !r.going()).map(|r| r.id.clone()).collect();
            self.drop_runs(&old);
            if task == INLINE {
                self.sweep();
            }
        }
    }

    pub(super) fn drop_runs(&mut self, runs: &[String]) {
        for rid in runs {
            self.change().runs.remove(rid);
            self.change().secrets.remove(rid);
            for ext in ["json", "log"] {
                let _ = fs::remove_file(self.folder.join("runs").join(format!("{rid}.{ext}")));
            }
            let _ = fs::remove_dir_all(self.pictures_dir(rid));
        }
    }

    /// A script's pictures (a list of them, any JSON) kept with its run: their listings, or why they can't be.
    pub(super) fn keep_pictures(&self, rid: &str, given: &[wire::InboxPictureData], copied: Option<&Copied>) -> Result<Vec<wire::InboxPicture>, String> {
        let folder = self.pictures_dir(rid);
        let mut have: BTreeSet<String> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let Some(given) = Some(given).filter(|g| have.len() + g.len() <= PICTURES_KEPT) else {
            return Err(say_with("tasks.pictures_max", &[("n", PICTURES_KEPT.into())]));
        };
        let mut out = Vec::new();
        for p in given {
            let original = p.name.clone();
            if !picture_name_ok(&original) {
                return Err(say_with("inbox.bad_name", &[("name", original.into())]));
            }
            let picture = pictures::Given::of(p, copied)?;
            let about = picture.about();
            if !about.mime.starts_with("image/") {
                return Err(say_with("inbox.bad_picture", &[("name", original.into())]));
            }
            let (mut name, mut n) = (original.clone(), 1);
            while have.contains(&name) {
                n += 1;
                name = format!("{n}-{original}");
            }
            have.insert(name.clone());
            crate::platform::mkdir_mode(&folder, true, 0o700)
                .map_err(|e| os_text(&e, Some(&folder)))?;
            picture.put(&folder.join(&name)).map_err(|e| os_text(&e, None))?;
            out.push(wire::InboxPicture {
                name,
                mime: about.mime.to_owned(),
                size: (about.size as i64).into(),
                width: Some(about.shape.map(|s| i64::from(s.0).into())),
                height: Some(about.shape.map(|s| i64::from(s.1).into())),
            });
        }
        Ok(out)
    }

    pub(super) fn forget(&mut self, tid: &str) {
        let old: Vec<String> = self
            .runs
            .values()
            .filter(|r| r.task == tid && !r.going())
            .map(|r| r.id.clone())
            .collect();
        self.drop_runs(&old);
        self.sweep();
    }

    pub(super) fn sweep(&self) {
        let mut used: BTreeSet<String> = self
            .tasks
            .iter()
            .map(|t| {
                self.script_path(t)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        used.extend(self.runs.values().filter_map(|r| r.version.clone()));
        let folder = self.folder.join("scripts");
        for e in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !used.contains(&n) && !used.contains(n.split('.').next().unwrap_or_default()) {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    pub(super) fn keep_secret(&mut self, rid: &str, value: &str) -> Result<bool, String> {
        let Some(value) = Some(value).filter(|v| v.trim().chars().count() >= SECRET_MIN) else {
            return Ok(false);
        };
        let mut parts = vec![value.to_owned()];
        parts.extend(
            value
                .lines()
                .filter(|l| l.trim().chars().count() >= SECRET_MIN)
                .map(str::to_owned),
        );
        let have = self.secrets.get(rid).cloned().unwrap_or_default();
        let mut new: Vec<String> = Vec::new();
        for p in parts {
            if !have.contains(&p) && !new.contains(&p) {
                new.push(p);
            }
        }
        if have.len() + new.len() > SECRETS_MAX {
            return Err(say_with("host_errors.secrets_max", &[("n", SECRETS_MAX.into())]));
        }
        let mut all = [have, new].concat();
        all.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
        self.change().secrets.insert(rid.to_owned(), all);
        if let Some(run) = self.runs.get(rid).map(|run| (**run).clone()) {
            self.put_run(run);
        }
        Ok(true)
    }

    /// The run rid changed by how, and kept.
    pub(super) fn update(&mut self, rid: &str, how: impl FnOnce(&mut KeptRun)) -> KeptRun {
        let mut run = self.runs.get(rid).map(|run| (**run).clone()).unwrap_or_default();
        how(&mut run);
        self.put_run(run.clone());
        run
    }
}
