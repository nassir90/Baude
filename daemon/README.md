# Baude's host

The program every Baude app talks to: it keeps the chats, runs Claude and the other agents, links machines, and answers over a socket.
It keeps the same files and says the same lines as the Rust host before it, so either can take over from the other.

## How it's built

One thread, the loop, owns all state (`daemon.Host`) and is the only one that touches it. It waits on everything at once: the
socket, connections, children's pipes, terminals, links, timers, finished jobs. No locks. What's slow is a job: it's given all
it needs by value, runs on another thread, and its result comes back to the loop as a message.

A part is one folder `daemon/<part>/` (one Blood package `daemon`, files in batches), with:

| | |
|---|---|
| `State` | what it keeps, a field of `Host`; every field with a default |
| `start(mut h)` | reads its files, sets its timers |
| `on(mut h, who, m)` | the requests it answers (`daemon/route.blood`: `part_of` sends each op to one part) |
| `child(mut h, id, tag, ev)` | what a program it started or a connection it dialled says: `Ev.Line`, `.Bytes`, `.Closed`, `.Exit`… |
| `done(mut h, tag, got)` | `Done.Job` (its own `Got`), `.Ran` (a program's whole output), `.Http` |
| `tick(mut h, tag)` | a timer it set |
| `look(mut h)` | twice a second |
| `gone(mut h, conn)` | a connection's gone |
| `info(h)` `blockers(h)` `keeps(h)` `stopping(mut h)` | its fields of Info; what a restart would cut short; whether it keeps an unused host up; the host's ending |
| `Work`, `Got`, `work(w)` | its jobs: `h.job(tag, .Chats { work: .Scan { … } })` puts `work` on another thread with all it needs in `w`, and what it gives comes to `done` as `.Job { got }` |

`chats` also has `listing`, `running`, `shared` (whose a chat is, and its shares) and `started_by`; `bots` has `hello`, `mesh` has `head_came` and `known`.

What a part asks the host for is in `daemon/host.blood`, and none of it waits or touches the machine: it's queued, and the loop
(`loop.blood`) does it before it waits again. So a part's tested with a `Host.blank()`, and what it asked for read in `h.todo` and
in connections' queues (`route_tests.blood` does so).

| | |
|---|---|
| Answers | `h.reply(who, value)` `h.reply_line(who, json)` (its `req` is put in), `h.fail(who, text)`, `h.refuse(who, code, what, why)`, `h.denied(who, level)`, `h.no_op(who, op)` |
| Others told | `h.send_line(conn, json)`, `h.event_line(chat, json, live, except)` to those `h.attach`ed to it, `h.tell_all(json)`, `h.changed()` (the listing), `h.info_changed()` |
| Who may | `h.level(conn)`, `h.reach(conn, chat)`, `h.owns(conn, chat)`, `h.allowed(conn, level, chat)`, `h.operator(conn)` (whose act it is), `h.reader(conn)` (whose drafts and unread marks: "" is this machine's own user) |
| Programs | `h.child(part, tag, command)` gives an id for `h.write` `h.pending` `h.close_input` `h.term` `h.kill` `h.end` `h.pause`; `h.run(part, tag, command, timeout_ms, input)` for one's whole output |
| Connections | `h.dial` `h.listen` `h.take` (after join or relay), `h.serve` with `h.given` `h.taken` `h.hang_up` (one with no socket) |
| Later | `h.job(tag, work)`, `h.http(part, tag, request)`, `h.after(part, tag, ms)`, `h.cancel(part, tag)` |

**Never another's place.** Only the word `serve` serves; no word, or one it doesn't know, prints the usage. A build that isn't
installed serves and connects only with a data folder and a socket both given (`--state`/`XDG_DATA_HOME`, `--socket`/
`BAUDE_RUNTIME_DIR`), neither the installed one's, and no build takes a socket somebody answers on (guard.blood;
`test/places.py`). Even so, run it only by `test/host.py` or `test/mesh.py`.

**Typed, from here on.** What's ours to define is a struct, never a field named by a string: what's said on the wire
(`wire/`, one set of types for the host and every app), and what the host keeps in its own files. A request is read with
`wire.X.read(m.at())`, a reply is `h.reply_line(who, wire.XReply { … }.write())` (`chat_size` in chats/reading.blood is one). A
reply with no writer yet gets one by its name in `ANSWERED` (tools/generate.py), and the compiler shows where the apps read it.
A new reply is typed, and so is an old one when it's changed much; the rest are left as they are, for parity comes first.
`json.Value`, `Fields` and reads by name stay for:
- what others define: Claude's stream and transcripts, Codex, Antigravity, pi, gh, kubectl, docker, MCP. Read at the edge into a
  struct of ours, where it's used more than once.
- what's passed on or kept as it came: a tool's input, a schema, a field of a file that we don't know.
- a long line of which one or two fields are wanted: a `Cursor` reads them where they are, and makes nothing.

Landing refuses a change that has more of these than before. A line that's one of the three says which, `// (untyped: Claude's
own)`; a file that's all such says it at its top, `/// Untyped: …`.

**No files on the loop.** The disk may take seconds. What's read is a job (or kept in memory once read), but for what's read before
the host serves: `Here` has no `std.sys.Fs`, so the compiler refuses a file on the loop; `Starting` has it for a part's `start`, and
`Away` for a job. The host's own C calls that go to the disk are `OnDisk`, which `Here` hasn't
either; a program is started, and a socket's file made, by one of four threads (loop.blood `Beginning`), and what's asked of it
meanwhile (a signal, a size, its input) waits for it. `test/host.py stuck` holds a file up and times `hello`. A write is `h.keep(path, text)`, or `h.put(…)`
for the other kinds (daemon/disk.blood): one thread does them, in order. What a reply promises to be kept is `h.must_put(…,
refusal)`: the reply goes once it's on the disk, or says the refusal, and the part's `unkept` puts back what it had.

**Every op has a level.** `needs` (route.blood) says what each needs, and it's judged before the part sees it. Both it and
`part_of` match on `Op` with no other arm, so a request added to the wire doesn't build here till it has a part and a level.
Those it gives `.None` are for their part to judge, and it must. Who somebody is comes from their connection alone.
After anything that changes who may what (a grant, a link, a chat's shares), call `daemon.core.rules_changed(mut h)`: listings
are told again and an agent with less round it than it'd now get is stopped. How an agent's to be held is
`daemon.chats.policy(h, id)` (chats/policy.blood); whoever starts one keeps its sandbox in `Agent.sandbox`.

`h.http` runs `daemon.fetch` on a thread of its own and comes back to the part's `done` as `.Http`. With `stream` it goes to threads
kept for long answers, so they never hold up the others; its body still comes whole.

Shared helpers are in `daemon/base/`: JSON read where it is (json.blood), values made (value.blood, `daemon.js`), the wire's schema,
copy, text, paths, files (whole writes, modes, ids), programs run inside a job. Look there before writing one.

