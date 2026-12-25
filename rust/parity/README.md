# Parity ledger

The checklist of what the Rust suite does. `ledger.jsonl` holds what every merged PR on this repo added or changed, one row per
user-visible feature or behaviour. A row that a later PR replaced, removed or reversed names that PR in `overridden_by`.
Every row with `overridden_by: null` (a **live** row) must be in the final Rust build.

## Rows

One JSON object per line:

| field | what it holds |
|---|---|
| `id` | `P<pr>-<n>`: the n-th row of that PR. `B-<n>`: a baseline row (below). Ids never change and are never reused. |
| `pr` | the PR that added or changed it; `null` for a baseline row |
| `area` | `daemon`, `desktop`, `Record`, `Emission`, `Multiplex`, `phone-only`, `theme`, `build` or `process` |
| `feature` | the feature or behaviour, in one line |
| `overridden_by` | the later PR that replaced, removed or reversed it, or `null` |
| `why` | only on some overridden rows: what made it obsolete, where the PR's number alone doesn't say (GTK-only rows, gone with #1720) |
| `schema_ui` | the `schema/ui` entry that covers it (`Inbox.page`, `Sidebar.region`…), or `null` |

- **Areas.** `daemon` is the host process, the wire, the mesh, providers, tasks and the MCP tools: what every head
  relies on. `desktop` is Baude, plus what Baude and Record share. `Record`, `Emission` and `Multiplex` are those apps
  alone. `phone-only` is Android work: the phone's own features, and phone ports of desktop features. The Android app
  isn't being rewritten, so the Rust daemon ticks these rows by serving the phone unchanged. `theme` is theme packages,
  skins and scenes. `build` is the schema, generated code and packaging. `process` is agent docs, tests, specs and
  refactors with no behaviour change. Those rows are a record only and never count.
- **Baseline rows** (`B-…`) cover what the apps did before the first merged PR (#93): the first public commit and the
  direct commits before it. Most come from that README's feature list. The rest are `schema/ui` surfaces no PR
  introduced.
- **Overridden rows** stay in the ledger, so nobody brings the old behaviour back. Where a later PR changed only part
  of a row, the row was split: the part that survived stays live, and the part that went is overridden.
- **Cross-check.** Every `schema/ui` entry maps to at least one live row, and to one row per user-visible item it
  lists (each menu item, settings row, dialog action), so ticking one row can't stand for a whole surface. A new
  `schema/ui` entry or part needs its rows too.
- **Banners.** The chat banner shows one message at a time. Its rows each name one banner and where it stands in the
  precedence row (P759-2).

## Ticking rows from a Rust PR

Put a line in the PR's body naming the rows it covers, by id, separated by commas or spaces:

```
Parity: P124-1, P131-2, P131-3, B-12
```

The list can carry on over the next lines, or be written as bullets under `Parity:`. The key is matched in any case,
but only at the start of a line or a bullet, never mid-sentence. You can use more than one `Parity:` line. A row
counts as ticked once a **merged** PR names it. Tick a row only when the Rust code does everything the row says: for a
`desktop` row, in both Rust frontends. Don't tick overridden rows. Follow the later PR's row instead.

## Checking coverage

```
python3 rust/parity/coverage.py              # live rows no merged PR has ticked, then a count per area (stderr)
python3 rust/parity/coverage.py --summary    # counts only
python3 rust/parity/coverage.py --area daemon --json
```

It reads the merged PRs' bodies with `gh` (or `--prs-json FILE`, gh's JSON with `number` and `body`). It warns about
ids that aren't in the ledger, about ticks on overridden rows, and when it read no PR bodies at all. An unknown
`--area` is an error (exit 2). It exits 0 once every counted row is ticked.

## The Web column

Baude for the Web (`rust/web`) is measured against the same ledger. A web PR ticks the rows it covers with `Web:`
lines, written as `Parity:` lines are. Its rows are the live rows of the areas a browser head must have: `desktop`,
`Record`, `Emission`, `Multiplex` and `theme` (the daemon's rows are the host's, the phone's own are the phone's).
Tick a row only when the web does everything the row says, at desktop and phone width.

```
python3 rust/parity/coverage.py --web             # web rows no merged PR has ticked, then a count per area
python3 rust/parity/coverage.py --web --summary
```

## Checks

A check says, for one feature or fix, how to tell it works, written for any head (GPUI, web, iOS). Each new one is a file
of its own, `checks/<id>.json`, so two PRs that each add one never conflict. It holds one JSON object: `id` (`C-` and the
issue or PR number with a word or two, `C-756-copy-while-scrolled`: never reused, and the file's name), `rows` (the ledger
rows it covers, may be empty for a fix no row names), `feature` (one line), `check` (given / when / then, in what a person
sees and does, never in a head's widget names), and `gpui` (the scene, test or command that shows it in frontend-gpui, or
`""`). The checks from before 25 December 2026 are in `checks.jsonl`, one to a line: change one there, and add none. Some
have a `gtk` field, from when Baude had a GTK desktop; it's kept as history. Every PR that fixes or adds something adds or
updates its check in the same PR.
