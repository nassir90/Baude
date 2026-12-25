# Operators

Baude was made for one person on several machines. This makes it work for several people. An **operator** is a person
who uses Baude: a name, a colour, a picture and a key. Every machine, app connection, message, chat and access rule
belongs to one. The aim is shared context: seeing who is where, reading what somebody's agent knows, and asking it.

The wire types are in `schema/types` (`Operator`, `Grant`, `Share`, `Presence`, `AgentPolicy` and the ops named below).

## Identity

- An operator is an Ed25519 key and a profile `{id, name, color, picture, at}` signed with it. The key stays on the
  machine where the operator was made (`operator-key`, readable only by its user).
- One with no colour of their own has the same one in every app: FNV-1a (32 bits) over their id's text, modulo 8, into
  `#257DE0 #F47230 #00B894 #F2A600 #EE7FAC #008A17 #6A4CE2 #EC4647`.
- A machine acts for **one** operator. Its card (`OperatorCard`), carried in its mesh record, holds the signed profile
  and a certificate: "this member, with this key, acts for this operator". Records pass through other people's hosts,
  so a host believes a card only if both signatures check, the certificate names the member and key it has pinned, and
  the operator's id is their key's.
- **Your own machines:** the machine with your key signs a card for another of your machines (`operator_claim`). That
  machine takes it from its own user, or, while it has no operator, from one who already has Host Write there.
- **Somebody new:** `operator_invite` makes a code for one use within a day, carrying the level they'll have.
  `operator_join` on their machine uses it. Their machine links to the host that made it; no ssh account is involved.
- **A machine that links here over ssh** has a shell here, so it's given Host Write by name, which says no more than is so.
- **Who a connection is:** an app on the machine itself, over ssh, or through a Baude server paired with it is the
  machine's operator: it could read the files anyway. One through the mesh is the operator of the signed tunnel's
  member. An unsigned tunnel is nobody, and gets nothing.
- **A machine passes nobody on.** A connection that came through the mesh can't be relayed further: it would arrive as
  this machine. What a chat here does elsewhere carries, inside the signed tunnel, the operator it acts for, and the
  other host allows the lower of the two.
- **Hearing of somebody isn't admitting them.** Records spread through the mesh, so your hosts learn of your friend's
  friends. They get nothing. Only an invitation, or a level set by name, admits an operator to a host.
- A machine has one operator because its OS user does. Two people sharing one OS account can't be told apart by
  anything Baude checks, so it doesn't pretend to.

### What's signed, exactly

Every host has to agree on these, whatever it's written in.

- **An operator's id**: the first 16 bytes of the SHA-256 of their public key (its 32 bytes, not its base64), as a UUID
  with version 8 and the RFC 9562 variant set. An id either is that key's or it isn't.
- **A card**: `profile` and `cert` are JSON texts, each signed as it is, by the operator's key (`profile_sig`,
  `cert_sig`). `taken` is the member's own signature of the same `cert` text: nobody can make another's machine theirs.
  All three must check, the certificate must name the member and the key pinned for it, and its operator must be the
  profile's. The newest `at` of each is kept. A record that comes without its card changes nothing: the last card stays.
- **A tunnel's `signed`** also has `card` (the opener's), `acting` (the id of the operator a chat there acts for, when a
  chat opened it) and `most` (that chat's level). What's allowed is the least of what the opening machine may do, what
  `acting` may do and `most`. `sender` only names; nothing is allowed by it.
- **`acting` is the opening machine's word.** What's done is recorded as that operator's only if the machine itself has
  Host Write here (it could do it all anyway); otherwise it's the machine's own operator's.
- **`acts: true`** in a host's `HostHello` and its record says it goes by `acting` and `most`. A tunnel that has either is
  never opened to a host that doesn't say so: it would take the chat's tools for the machine's own user.
- **A card lasts as long as its machine's key is pinned.** Once the key is forgotten or the machine unlinked, the card goes,
  and with an unlink whatever its id was given, on the host and in chats, so nobody who comes by the id later is taken for it. A card kept for a
  machine with no pinned key is dropped at start.

### An invitation, exactly

- **The code**: base64url without padding of the JSON `{"v": 1, "id", "key", "name", "addresses", "invite", "secret",
  "until"}`: the inviting member's id, its key (base64), its name, where it listens (`tailnet` addresses), the
  invitation's id, 16 random bytes (base64url without padding), and when it runs out in seconds.
- **The joiner** pins that key for that id, dials an address, and says the meeting's first line with two things more:
  `{"meet": <its id>, "nonce", "invite": {"id": <the invitation's>, "host": <its HostHello, with its card>, "proof"}}`.
  `proof` is the base64 of HMAC-SHA256, keyed with the secret's 16 bytes, of these lines joined with `\n` (none after the
  last): `baude invite 1`, the inviter's id, the joiner's id, the joiner's key (base64), the nonce of this line.
- **The inviter** finds the invitation by its id, checks the proof, and refuses if the joiner has no card that checks,
  or another key is pinned for its id. The meeting then goes on as any other: each end signs both nonces with its key.
  Only once the joiner's signature checks is its key pinned, its card taken, its operator given the level, and the
  invitation gone. A copy of the first line is no use to anybody without the joiner's key.
- The inviter keeps the secret (it's needed to check the proof) in a file only its user can read.
- A host with no Tailscale address can't invite: it says so (`operators.no_address`).

### Files, exactly

What a host keeps in its state folder, so any daemon can open it. A field that's empty may be left out, one not known is
left alone, and one entry that can't be read doesn't lose the others. Times are seconds since the epoch, levels and rights
the wire's words (`none`, `baude_read`, `host_read`, `baude_write`, `host_write`; `read`, `ask`, `write`), and `who` is
`operator:<id>`, `machine:<member id>` or `operators`.

- **`sessions/<id>.json`**, beside what it had: `operator` (who it was started for), `turn_by` (whose message began the
  turn), `shares` (`[{who, level, by, at}]`), `only`, `profile`, `policy` (`{sandbox, level}`), `asks` (true: a copy that
  only answers questions), `drafts` (operator id to draft) and `seen_by` (operator id to `{uuid, size}`). The machine's
  own operator isn't in those last two: theirs stay in `composer` and `seen`, where a host from before reads them.
  Until the host has an operator, those two are also whoever has Host Write here's. A machine with no operator and less
  has its own, by its member id.
  `started_by` has, beside `id` and `verified`, the `operator`, `acting`, `most`, `chat`, `ours` and `session` (the chat
  whose tools they were) of the connection. One whose machine isn't known at the changeover is dropped: that chat is
  this machine's own.
  `access`, the older rules of a chat, is read once, as `access.json` is changed over, and left where it is.
- **A Bot's `tasks/tasks.json`**: each task has `set_by` (as `started_by` above) where its script was last changed by
  somebody else than this machine's own user; saving it as that user takes it away. It isn't in any reply. Its triggers run
  it only while they have Host Write; a trigger that didn't says so in its `error`. Running it by hand asks for Host Write
  of whoever does.
- **An ask's `answer`** has `operator`, the id of the person who answered; `by` stays a Bot's name.
- **Files sent with messages** are in `attachments/<chat id>` in the state folder or, for a chat whose agent is contained,
  in the folder beside it with the same name and `-files` after it: that agent may read nothing of the state folder.
- **Pictures an agent shows by their file** (asks, a task's output) are copied by the host, so the host keeps to what the
  agent's sandbox would: none from the private folders, by a link or otherwise, but a Bot's own docs.
- **`senders/<id>.json`**: as before, by message uuid; `kind` may be `operator`, with `operator` its id.
- **`access.json`**: `{"grants": [{who, level, by, at}]}`. One without `grants` is an older host's: its rules are made into
  grants (`none` too, where they left a machine nothing) and it's kept as `access-before-operators.json`. One that's there
  and can't be read gives nobody anything but the owner, and is left as it is. The owner isn't in it: they're whoever this machine's own
  certificate is from.
- **`access-log.jsonl`**: a line for each change, oldest first: `{id, at, by, session, title, who, was, now, undoes}`.
  `was` and `now` are a level or a right, null for none; with `who` null it's `only` that changed, and they're `"only"` or
  null.
- **`agent-profiles.json`**: `[{name, policy}]`, those made here. The built-in ones aren't in it.
- **`operators.json`**: `{"profiles": {<operator id>: {text, sig}}, "certs": {<member id>: {"cert": {text, sig}, taken}}}`:
  the card's texts as they were signed, byte for byte, with their signatures. This machine's own certificate is among them.
- **`operator-key`**: the 32-byte Ed25519 seed in hex, readable by its user only. Only on the machine the operator was
  set up on.
- **`operator-invites.json`**, readable by its user only: `{<invitation id>: {secret, level, until, by}}`.
- **`operator-pictures/<sha-256 in hex>`**: a picture's bytes.

## Access: one ladder

The 17 capabilities pretended to separate things that aren't separate. Docker could be refused to somebody with a
shell; Access Rules could be refused to somebody who could edit the file they're in. What can really be told apart is
four levels, and each contains the ones before it because it can reach them anyway:

| Level | What it is | Why it contains the one before |
|---|---|---|
| **Baude Read** | Chats, transcripts, Bots' browsers watched, usage, these rules read | |
| **Host Read** | Files, Git, Kubernetes, Docker and databases read, and Claude Code's own chats: not the folders of keys and sign-ins | Transcripts are files on the machine |
| **Baude Write** | Start chats, whose agents are sandboxed; ask questions of others'; use its models | An agent reads the machine for whoever it works for |
| **Host Write** | A shell, any agent without a sandbox, writing in every chat, making Bots and tasks, driving its browsers, writing Shared docs, changing clusters, containers, subscriptions, themes, updates, and these rules | A shell can do all of it, and can edit the rules |

A host has an owner (its operator, never refused) and a list of grants: an operator, every operator admitted here, or
one named machine, each with a level. There are no denials and no order: the highest that applies counts.

**Baude Write only means something because of the sandbox.** Chats started at that level get a sandboxed policy the
starter can't loosen, on a program whose sandbox keeps the machine's keys from it: Claude Code. Codex's keeps what's
written in the chat's folder but is believed to read the whole disk (still to be checked), so it's refused there with the
reason, as programs with no sandbox are. A chat's owner with Host Write may still choose it for their own. They may not start in the home folder or above it, nor where the
programs' settings or keys are. What's left is said wherever the level is offered: files changed in
the chat's folder run when somebody runs them.

**Old rules** become grants when a host first starts with this: each member gets the highest level their old
capabilities really reached (Shell or Access Rules write: Host Write; Agent Spawn, Agent Management write or
Providers: Baude Write; Kubernetes, Docker or Databases read: Host Read; the rest: Baude Read). "Everybody" becomes one
grant for each machine the host already knows, by name. It never becomes a rule for machines with no operator: anyone
could then have it by leaving their card out. A machine that once showed a card is never treated as having none.

**Baude Write spends the owner's subscriptions**, and the level says so. Accounts of each operator's own on a shared
host are a later step.

## Sharing a chat or a Bot

Shares add to what the host allows, for one chat, or for a Bot with its memory and past threads:

| Share | What they get |
|---|---|
| **Read** | All of it, live |
| **Ask** | Read, and questions answered on the side by a copy of the chat with no tools. Nothing enters the chat or its context, so its owner isn't interrupted |
| **Write** | Message it, answer it, stop it. Its agent then does for them whatever it can do for its owner |

- Ask is `/btw` for somebody else: an ephemeral fork. The host itself forces plan mode and no tools for it, because a
  copy with tools would make Ask the same as Host Read.
- Write lends the agent. If the agent has no sandbox that is Host Write on that machine, and the dialog says so.
- **Only people it's shared with** keeps a chat from those with Baude Read. It can't keep it from Host Read or above.
- **The chat's owner** is whoever started it, while they have Baude Write there, or anyone with Host Write. Sharing it,
  deleting it, moving it to another folder and rewinding it are the owner's: a Write share isn't enough.
- An Ask copy is started with no tools, no MCP servers, no hooks and no browser, by its command line, so nothing it's
  told can turn them on.

## Agents

An agent acts for the operator who started its chat, never with more than they have. Its own `AgentPolicy` narrows
that: `sandbox` (none, workspace, read only) and `level`, the most its mesh tools may do. A policy comes from a named
profile kept on the host, or is the chat's own. Built in: **Unrestricted** (what every agent has today), **Workspace**
and **Read Only**.

- An agent with no sandbox has Host Write on its machine whatever its level says: it can run a shell, and a shell can
  open the host's socket. The app shows that instead of the level.
- **A contained agent** is started with Baude's settings and nobody else's (not the project's or the user's: their hooks
  and MCP servers run outside the sandbox, and their lists of exceptions would be added to it), an environment cut down to a short list, no way to the host's socket, and the folders
  of keys denied to its commands and its file tools. What it may do is worked out again at every launch. When a level is
  lowered, an agent running with less round it than it may now have is stopped at once.
- **A contained agent only asks of chats with no sandbox**, even its own operator's: writing in one would be its way out.
  It writes in itself and in the contained chats started like it.
- **Git reads a chat's folder with nothing the repository names** (hooks, its file monitor, its own filters): whoever may
  write there may write its config. A contained chat's folder that's gone isn't made again by itself.
- **A permission answered** by somebody below Host Write is rebuilt from the prompt itself: they can say yes or no to what
  was asked, not change it, nor allow more like it.
- The CLIs have sandboxes of their own. `SandboxState` says what the running program really does (`on`, `by`, `why`),
  apart from what the policy asks, so the two are never confused.

## Asking what a rule means

`access_explain` answers, on the host, from the same code that enforces:

- who may do what on a host or with a chat, and why (`people`);
- what a change would do, without making it (`set` → `changes`: what each person gains and loses);
- what else to know (`warnings`: an agent with no sandbox, machines with no operator).

Settings shows it under a change before it's made. Agents have it as the mesh tool `access`, so "who can use this?"
and "what happens if I give Sam Baude Write?" work in Meta and in any chat. The tool reads and tries; it doesn't set.
Every change is kept in `access-log.jsonl` with who made it, and any one can be undone.

## What belongs to whom

| Per operator | The chat's, shared | Per connection, never stored |
|---|---|---|
| Draft in the box; read and unread; notifications; settings | Transcript, queue, mode, model, title, permission prompts | Presence, typing |

- **Authorship.** Each message's sender is already kept by its uuid beside the chat (`senders/<chat>.json`, from #314):
  that is the way to attach data to a chat's messages without touching the agent's transcript. Senders get the kind
  `operator`. A message's operator is always recorded, its owner's too; each app decides which are "you".
- **The agent is told** who is speaking when it isn't its owner, in the hidden line Bots' messages have.
- **Prompts** (permission, questions) go to everybody who may write. The first answer counts and says who gave it.
- **Drafts** are per operator, so two people writing in one chat don't overwrite each other.

- **Unread**: a chat of somebody else's that you've never opened isn't unread to you. Once you have, it is when it goes on.
- **Asks** in the Inbox are for the operator whose message began the turn, or the chat's own. Others who may write can
  answer; it says who did.
- **Notifications** are silenced only by your own app being in front, never by somebody else looking at the chat.
- **Shared docs** and notebooks from another operator's host are never told to your agents or made skills by themselves:
  that would let one person write another's agents' instructions. They're taken only from machines that have Host Write
  here, and writing them needs it.

## Presence

An app says which chat is in front and whether its box is being written in (`presence_set`). The host tells every app
that may read that chat (`presence`). It lives with the connection: closing the app or losing the link ends it, and
typing ends 6 seconds after it was last said. Nothing of it is written down.

## Usage

A turn's tokens are kept with the operator whose message began it. `usage` adds them up by operator and day, and by
minute for the last hour, each turn spread over the time it took. Apps add up the hosts they may read: burn rate now;
week, month and year; a leaderboard.

## Which hosts show where

- **New session:** hosts where you have Baude Write or more.
- **Mesh:** every host of every operator, grouped by operator, with your level on each.

## What this doesn't cover yet

- **A host between two others can read what it passes on.** Tunnels are signed when they open, not encrypted from end to
  end. Links are direct where they can be; sealing the relayed ones is its own piece of work.
- **A Baude server's account** is the paired host's owner. Accounts for several operators need the account carried to
  the host.
- **Subscriptions per operator** on one host, and a burn rate that counts a turn before it ends.
