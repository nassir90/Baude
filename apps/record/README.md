# Record

Notebooks of pages, and the chats read beside them. It's a second app, not a second code: `desktop/baude` is Record when its bundle's
id begins `dev.baude.Record` (or with `BAUDE_APP=record`, for the tests), and then `views.Model.record` is true.

**Shared.** The window, tabs, tiles, menus, palette, toasts, settings and shortcuts are `views/frame`; chats and Meta are drawn by
`views/chat` and `views/meta`; Files and Git are their own areas; hosts, chats and what they say come by `client`. A page is written in with
Memory's `Sheet` (`views/memory/sheet.blood`), which draws Markdown, tables, links and waiting changes.

**Record's own.**

- `apps/record` (this package): the notebooks. `book.blood` reads and writes the file as the Rust Record has it, keeping whatever it
  doesn't know; `pages.blood` has names, the tree, and links that follow a page to its new name; `edits.blood`, `meta.blood` and
  `tools.blood` are what Meta proposes, changes and is told; `headings.blood` moves headings; `passages.blood` keeps passages of chats;
  `zip.blood` exports. Nothing here draws or asks anything.
- `views/record`: the left column, the title over a page, the questions asked, and when things are saved; what's over Meta's box, chats
  read beside the notes, the + and @ lists, other machines' notebooks (read only), and its rows in Settings.
- `desktop/native/notes.m`: the disk, on a queue of its own.

**The notebooks' file** is `records.json`, in the form the Rust Record keeps it, so either app can open it. But for now the two don't
share one: a fault here could cost the person notes.

- This one writes in `~/Library/Application Support/Record Blood/` (or `RECORD_BLOOD_DATA`) and nowhere else. At its first start, with
  no notebooks there yet, it copies the other's `records.json` from `~/Library/Application Support/Record/` (or `RECORD_DATA`). That's the
  only thing it ever does there: it reads that one file once, without even changing when it was last read. `copy-of.json` says it did,
  and the header says "A copy of your Record notes".
- What's written afterwards in either isn't in the other. To copy again: quit, and move `Record Blood` away.
- If the other's can't be read, or its folder is this one's own by any name or link, nothing's opened and nothing's written.
- It never speaks to a running Record, so both can be open.
- `SHARES` in `desktop/native/notes.m` is the one switch for sharing the folder instead, one Record at a time. Off till the owner says so.
- Checked by `theirs_untouched` in `test/checks/record.py`: names, bytes, dates and modes of a made-up original, after everything here.

How it's written:

- Written 250 ms after a change and as the app quits: whole, to a file beside it, synced, then put in its place. So killed at any
  moment there's the old file or the new one.
- Before that, if the newest in `backups/` is older than 10 minutes, the old one is copied there; 50 are kept.
- 10 minutes after a change the notebooks are in `notebooks-backup.zip` too, as Export makes them.
- Each page is also a file to read, `pages/<notebook>/<page>.md`; it's never read back.
- One that can't be read is put aside as `records.unreadable-….json` and never written over.
- A second start of this app hands over to the one that runs, by `record.sock` in its own folder, and ends.

Try it: `python3 -I test/rig.py up`, then `python3 -I test/desktop.py --record /tmp/notes 'rest 500' words`, on made-up notes only.
Checks: `python3 -I test/day.py record --app`. They start this copy's `desktop/baude` and no other Record.
