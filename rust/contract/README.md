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
python3 rust/contract/inventory.py --check                    # the inventories match the code
python3 rust/contract/record.py [--only NAME]                 # record again (after a change to the daemon)
```

The daemon command gets `--state DIR --socket PATH --name NAME --group NAME` appended (or put where `{serve}` is in
it). It must listen on that Unix socket and keep its state in that folder, as `baude_headless.py serve` does.

## The sandbox

Each case gets a fresh one (`sandbox.py`): a temp `HOME` and XDG folders, `BAUDE_RUNTIME_DIR` short under `/tmp`,
`BAUDE_SSH=false`, no menu bar, and `PATH` holding only the system's folders (less any with a real `claude`) and the
repo's fakes from `tests/` as `claude`, `kubectl`, `helm`, `docker` and `gh`. `CLAUDE_CONFIG_DIR` is the sandbox's,
so the fake claude's transcripts go there. A daemon is started in its own process group and only that group is
stopped. Setups (`proj`: a git repository with fixed dates, so the same hashes each run; `kube`: the fake cluster's
kubeconfig; `gh`: the fake gh's state) are named in each case and made by the runner.

## Cases

A step is `{daemon, conn, send, answers, wait}`. `send` is sent on that connection (each connection pings every
4 s, as clients do); the step waits for as many answers carrying its `req` as were recorded (and for an event, if
`wait.until` names one), then compares them. Events (messages with no `req`) are compared by signature (`op`, and a
claude event's message type): one every recording saw that's missing is a difference.

Normalising: what differs between runs becomes a placeholder, the same value the same placeholder within a case,
so later steps can send it back (a session id a `start` answered, a run's token): ids as `$id<n>` in the order
they're first seen; the sandbox as `$SB` and `$RUN`; the checkout as `$CHECKOUT`; times as `$time`; pids as `$pid`;
the machine's and user's names as `$hostname`, `$bonjour`, `$computer`, `$user`, `$userhome` (cases are public).
Where the two recordings of a case disagreed, the case has `"*"`, which matches anything. `_bind_file` steps read a
JSON file the daemon's children wrote (a task script's run id and token) into placeholders; `_stop_daemon` steps
stop the daemon (SIGTERM), so the next step starts it again on the same state.

## Coverage

`run.py` ends with the requests sent against the inventory's, and how many of them got past the schema's checks to
the daemon's own handling. The `refusals` case sends every request with an unknown field, a field of the wrong type
and its required fields left out, and an op no daemon takes: the refusals' text is on the wire, so it's part of the
contract. Requests that are only sent there are:

- `browser_open`, `emission`, `emission_watch`: they start Emission (a WebKit browser window) for a Bot's profile.
- `update`: it fetches and fast-forwards the daemon's own checkout, then restarts onto it.
- `restart` with `do: now`: the daemon re-executes itself, out of the sandbox's process group.

`close`, `in`, `kill`, `mcp`, `mcp_close` and `mcp_line` are sent on a connection that isn't an agent run's or a
relay's, which is what's refused there; driving an agent run needs a local model provider (`apple-claude`,
`pi-claude`), which the sandbox doesn't have.
