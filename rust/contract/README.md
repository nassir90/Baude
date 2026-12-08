# The daemon's contract

What a Baude daemon says and keeps, pinned down so another daemon (the Rust one) can be checked against the Python
one (`baude_headless.py serve`). Nothing here knows which language the daemon is in: it talks to its socket and
looks at its folders.

| File | What it is |
| --- | --- |
| `inventory.json` | Every request a daemon takes, with its fields, the answers it was seen to give, the access rule it's checked for and the modules that handle it; every reply, event and frame; the error codes; the inner op tables (multiplex's and emission's calls, the notebook edits); the protocol's constants. |
| `files.json` | Every file the daemon reads or writes under its state, XDG and runtime folders: its path as a pattern, its format and keys as the recordings saw them, and where the code names it. |
| `cases/*.json` | Recorded traffic: each case is one sandboxed run of the Python daemon, its requests and the answers to each, normalised. `cases/_files.json` is what those runs left on disk. |
| `run.py` | Replays the cases against any daemon and reports differences. |
| `record.py`, `scenarios.py` | Record the cases from the Python daemon (each scenario run twice and merged). |
| `inventory.py` | Writes `inventory.json` and `files.json` from `schema/`, the code and the cases; `--check` fails if they've drifted. |
| `sandbox.py`, `driver.py`, `cases.py`, `files_seen.py` | The sandbox, the step runner, normalisation and comparison, the file snapshot. |

## Running it

```sh
python3 rust/contract/run.py                                  # against the Python daemon
python3 rust/contract/run.py --daemon "target/debug/baude-daemon serve"
python3 rust/contract/run.py --only core_chat,mesh_two_hosts  # some cases
python3 rust/contract/run.py --daemon "python3 /other/checkout/baude_headless.py serve" --checkout /other/checkout
python3 rust/contract/run.py --daemon "target/debug/baude-daemon serve" --beta-daemon python \
    --only mesh_mixed,mesh_two_hosts                          # a mesh of mixed daemons (and the other way round)
python3 rust/contract/inventory.py --check                    # the inventories match the code
python3 rust/contract/record.py [--only NAME]                 # record again (after a change to the daemon)
```

`--beta-daemon` starts the second daemon of a two-daemon case (beta) with its own command (`python`: the Python
daemon), so the mesh cases run with a Rust host and a Python one linked; their answers are still the Python pair's.
A Rust daemon built in another checkout says that checkout as its own: give it this one's (`env BAUDE_CHECKOUT=...`)
for the hellos to match.

The daemon command gets `--state DIR --socket PATH --name NAME --group NAME` appended (or put where `{serve}` is in
it). It must listen on that Unix socket and keep its state in that folder, as `baude_headless.py serve` does.

## The sandbox

Each case gets a fresh one (`sandbox.py`): a temp `HOME` and XDG folders, `BAUDE_RUNTIME_DIR` short under `/tmp`,
`BAUDE_SSH=false`, no menu bar, and `PATH` holding only the system's folders (one holding a real agent CLI, `claude`, `codex`, `agy`, `gemini`, `ollama`…, swapped for a folder of symlinks to all its other files) and the
repo's fakes from `tests/` as `claude`, `kubectl`, `helm`, `docker` and `gh`. `CLAUDE_CONFIG_DIR` is the sandbox's,
so the fake claude's transcripts go there. A daemon is started in its own process group and only that group is
stopped. Setups (`proj`: a git repository with fixed dates, so the same hashes each run; `kube`: the fake cluster's
kubeconfig; `gh`: the fake gh's state) are named in each case and made by the runner. `TMPDIR` is the sandbox's too (the fake claude's sign-in mark), and
`BAUDE_HIDE_DEPS` hides `codex` and `antigravity`, which have no fake: the Python daemon widens `PATH` with
`/opt/homebrew/bin` and the like, and looks for `agy` in its app's folder. A `_fixture` step changes the sandbox
between steps as a user would (`sandbox.FIXTURES`: a newer commit on the checkout's origin, a plain folder).

## Cases

A step is `{daemon, conn, send, answers, events, wait}`. `send` is sent on that connection (each connection pings
every 4 s, as clients do); the step waits for as many answers carrying its `req` as were recorded (and for an event,
if `wait.until` names one). Then three things are compared:

- **Answers**, in order and as parsed values (dict key order, JSON whitespace, error wording and Python exception/type
  names are ignored; fields, types, error codes and non-error values are compared in full). More or fewer than recorded
  is a difference (`answers_most` only where the two recordings themselves sent different numbers).
- **Events** (messages with no `req`, on any connection), in full, as a multiset per step: each must match one
  recorded body, one to one, so an extra, a duplicate or a missing event is a difference, and so is a changed field
  (a `turn_ended` with another `is_error` or `cost`). One that came a step early or late is matched with its step.
  `sessions` listings are the one exception: the daemon sends one a moment after changes and coalesces them, so how
  many come and which in-between states they show depends on timing. Each must have the shape of one of the case's recorded listings
  (the same keys at every level, the same types), and there must be at least one where one was recorded (the Python
  daemon itself sometimes sends the same listing twice in a row as a turn starts, so repeats aren't counted); the
  sessions themselves are compared in full where answers carry them (`started`, `attached`, `subscribe`,
  `renamed`…).
- **Files**, at the case's end: what the daemon left in its state, XDG and runtime folders (`files_seen.py`), by path
  pattern, format and top-level keys. A file not recorded, one missing, another format, or an extra or missing key
  (one more key in `access.json`) is a difference. Files written on a timer (`cases.TIMED_FILES`: telemetry's
  samples, the heartbeat) are there only if the case ran long enough, so they're compared only when both have them.

Answers that come after their step has ended are compared too.

Normalising: what differs between runs becomes a placeholder that says its shape, the same value the same placeholder
within a case, so later steps can send it back: `$uuid_<n>`, `$hex<len>_<n>` (lowercase hex of that length),
`$id_<n>` (another value under one of the keys that hold ids, `cases.ID_KEYS`), `$int_<n>` (an mtime sent back). An
event's own new ids are `$e…` placeholders of its own. Ids are bound only from those keys (and UUIDs anywhere);
once bound, a value is its placeholder in any text too. A number is `$time` only under a time's key and in an
epoch's range; pids, ports and durations are `$int` or `$number` (their type is still checked). The sandbox is
`$SB`, `$RUN` and `$SB_DASHED` (claude's project folder name for it), the checkout `$CHECKOUT` and its commit
`$COMMIT`, the machine's and user's names `$hostname`, `$bonjour`, `$computer`, `$user`, `$userhome` (cases are
public). Where the two recordings disagreed, the case has a type marker (`$string`, `$int`, `$number`, `$bool`,
`$object`, `$array`): only a value of that type matches it; `"*"` only where they disagreed on the type as well.
`cases.VOLATILE` and `cases.VOLATILE_OPS` list the exact paths compared by type only (a process's memory, notes and
edits stamps, a transcript's size in bytes, in a session or a `turn_ended`). `_bind_file` steps read a JSON file the daemon's children wrote (a task script's run id
and token) into placeholders; `_stop_daemon` steps stop the daemon (SIGTERM), so the next step starts it again on the
same state.

## Coverage

`run.py` ends with the requests sent against the inventory's, how many got past the schema's checks to the daemon's
own handling, and how many were answered with no error at all. The `refusals` case sends every request with an
unknown field, a field of the wrong type and its required fields left out, and an op no daemon takes: the refusals'
text is on the wire, so it's part of the contract.

### Not covered here: the Rust daemon must test these itself

Sent only in `refusals` (so only their schema checks are compared):

- `browser_open`, `emission`, `emission_watch`: they start Emission (a WebKit browser window) for a Bot's profile.
- `update` onto a newer commit: it fast-forwards the daemon's own checkout, then builds and restarts onto it.
  `update_sandboxed` covers what it says with nothing newer and with a newer commit but a changed checkout: the
  daemon's checkout there is a clone in the sandbox (`checkout` setup; `BAUDE_CHECKOUT` for the Rust daemon, the
  Python one run from the clone), its origin a bare repository beside it, never the real one.
- `restart` with `do: now`: the daemon re-executes itself, out of the sandbox's process group.

Sent only where they're refused:

- `close`, `in`, `kill`, `mcp`, `mcp_close` and `mcp_line`: sent on a connection that isn't an agent run's or a
  relay's; driving an agent run needs a local model provider (`apple-claude`, `pi-claude`), which the sandbox
  doesn't have.
- `files`, `mcp_relay`: asked of a model file or agent run that isn't there.
- `agent`: refused for a Claude model and one this host can't run (`infer_ollama`); running one needs `pi-claude`.
  `infer` is answered by a fake Ollama (`ollama` setup: a stand-in server on a free port, `OLLAMA_HOST` its
  address, said as `$OLLAMA`).
