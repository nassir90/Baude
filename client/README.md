# client

What the app knows and what the person can do, with no window, no clock and no I/O. Everything is a plain function over `App`: a shell hands
in what came, an area calls what the person did, and what's to be done outside is left in `App.out`. So a test needs no host
(`./sandboxed-blood test client -k WORDS`).

## The shell's side

- `App.new(seed, server)`, then `opened(key)`, `line(key, text)`, `closed(key, why)`, `tick(now_ms)`; `next_tick()` says when `tick` next has something to do.
- After each: carry out `out` (`shell.blood` says what each `Do` is, its data and its answer), `called_back(id, body, error)`, and hand `replies` and `heard` on (`views.settle`).
- Before a quit: `leaving()`, then `out` once more.

## The state

- `hosts`: each with `sessions` (its chats as it lists them), `info` (what it says of itself), `inbox`, `link` (there or not, `why`). A host that's away keeps its list.
- `talks`: the chats open here. `talks[i].talk` is the chat as it's read: `pieces`, in order, each with a `sort`, a key that stays its own (`next_key`, `at`) and a `rev`
  that goes up as it changes. `calls`, `senders`, `marks`, `notes`, `pictures` are what a piece's `n` points at; `stream` is what's being written now. Draw only what's in sight.
- `outbox`: what's been sent and not answered for, chats being started, queues. `prefs`: settings, with their defaults. `listings` goes up when anything a list is made of changed.

## What an area calls

| To | Call |
| --- | --- |
| Show a chat, and stop | `see(host, chat)`, `unsee`; `read_older` near the top; `seen_to_end` with its end on screen |
| Send | `send_to(host, chat, text, files)`; a new session `start_chat(host, from, start, text, files)`; a stop `interrupt` |
| Draw what's sent | `outgoing(host, chat, from)` after the talk, then `queue_of(host, chat)`. A message is in one of the talk and these two, never in none |
| A queued message | `drop_queued`, `send_now`, `take_back`; one its host hasn't answered for `cancel_send` |
| Take back a message | `revert`, `revert_off`, `hidden_from` |
| Words given back | `outbox.returned`, at the `.Composer` reply "outbox" |
| Why a chat can't be written to | `can_send`, `chat_line` (`banner.blood`) |
| Ask a host something | `ask(host, area, tag, body)`: the answer's a `Reply` with that area and tag, also when the connection goes. `tell` where none is wanted |
| Ask the shell | `call(area, tag, what, data)`, answered the same way |
| Change a setting | change `prefs`, then `keep_prefs()` |
| Hosts | `add_host`, `rename_host`, `remove_host`, `activate_host`, `there` |

Areas with more to them hold a state of their own, given `hosts` and what came, and give back a `Did` that `App.carry(area, did)` does: `inbox.blood`,
`asks.blood` (permissions and questions), `tasks.blood` (tasks, side questions), `docs.blood` (a Bot's memory, Shared), `restart.blood`, `accounts.blood`.
Others give rows ready to draw: `list.blood` (the left bar), `rowmenu.blood`, `models.blood` (pickers), `tools.blood` (a call's card), `search.blood`,
`work.blood`, `git.blood`, `telemetry.blood`. Each file's first lines say what it's for.

## Rules it keeps

- A message has one id from the press on. Its host takes an id once, so an unanswered one is sent again as itself, never as another.
- What's sent is kept (`drafts.json`'s `unsent`) till the transcript kept here has it, so it's in sight after a quit with its host away. One its host has said it has is
  never sent again, by its id. If its host turns out not to have it, it's `unsure`: it says it isn't confirmed, and Cancel gives its words back. At most 40 messages and
  16 MB, gone with their chat.
- Sent to a host that was there since the app was started and isn't now, a message is in its chat at once and waits (`comes_back`), over a quit too. With the host
  back, what waits goes in the order it was written, once the chat on screen is attached to again, so nothing said of it is missed. To a host that's turned off, or
  hasn't been there yet, nothing's sent: `can_send` is false and the words stay in the box.
- This computer's host and the mesh's are tried every 1 to 1.5 s for as long as they're away; one by ssh or a server's less and less, every 30 s at the least.
- A host is silent after 16 s with nothing from it, but not for time this app was held up in: a late `tick` counts none of that, and lets what's waiting be read first.
- A transcript is read from its end up, 256 KB first, then as it's scrolled. Its end is kept on disk (`mirror.blood`) and held against the host's before it's gone on with.
- Lists, queues and lines come in any order, late or twice: the end is the same (`any_order_tests.blood`, `talk_order_tests.blood`).

## What it costs

`speed_tests.blood`, built `--release`, on a busy Mac: the newest 256 KB of a 10,000-turn chat 4 ms, 1 MB of it 15 ms, all 9.4 MB 0.5 s, a line more 4 µs. A page is
read on the drawing thread; nothing asks for all of a chat at once. If something comes to, it belongs on a thread of the shell's, a page at a time into a `Talk` of its
own, joined with `prepend`.
