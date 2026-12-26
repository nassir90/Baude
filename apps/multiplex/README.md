# Multiplex

Baude's terminal as an app of its own: a window of terminals in tabs, "Multiplex" over the picked one's host. The same program as Baude and
Record: `native_app()` says which it is (its bundle's id begins `dev.baude.Multiplex`, or `BAUDE_APP=multiplex` for the tests), and then
`views.Model.multiplex` is true. Its terminals are Baude's own (`views/terminal`), and so is its window: the one ☰ → Terminal moves out to.

- The terminals run on the host on this computer, which has to be running: what's typed before it's there is kept till it is.
- Quit, they go on running there for a while (`TERMINAL_KEEP_S`), and the next start has the same tabs with the same programs. One that has
  ended by then is a new shell in the folder it began in.
- Closing a tab, or the window, ends what runs in it. The last tab's end is the app's.
- Its settings and windows are in `~/.config/multiplex-blood`.

`desktop/bundle.sh` makes `out/Multiplex Blood.app`. Checks: `python3 -I test/day.py multiplex --app`.
