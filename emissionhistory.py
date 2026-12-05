"""emissionhistory — what an Emission profile's tabs have been to (BaudeInternal#533), as other browsers keep it: a row
a page, its title, how many times it's been loaded and when last, noted as each tab's address settles; and what the
address bar offers as something's typed in it, best first: an address whose site begins with what's typed (Firefox's
and Chrome's inline match), then by frecency (Firefox's: its visits, weighted by how recent the last was), any whose
address or title has it. No GTK: one SQLite file a profile, beside its pages to open again."""
import os
import sqlite3
import time
from urllib.parse import urlsplit

WAIT_S = 0.2  # (another process writing it: waited for this long at most, then let be)
KEPT = 5000  # (pages kept a profile: the least frecent go past it)
SHOWN = 8  # (what the address bar offers at most)
# (Firefox's frecency buckets: a visit's weight by how many days ago the last one was)
BUCKETS = ((4, 100), (14, 70), (31, 50), (90, 30))
OLDEST = 10


def path_for(folder, pid):
    return os.path.join(folder, "profiles", pid + ".history.sqlite")


class History:
    """A profile's history, in folder (emissionlink.data_home()), its profile's id pid."""

    def __init__(self, folder, pid):
        self.path = path_for(folder, pid)
        self.db = None

    def _open(self):
        if self.db is None:
            os.makedirs(os.path.dirname(self.path), exist_ok=True)
            db = sqlite3.connect(self.path, timeout=WAIT_S)  # (another Emission of the profile's writing: not waited
            try:                                              # for long, on the window's thread)
                db.execute("PRAGMA journal_mode=WAL")
                db.execute("CREATE TABLE IF NOT EXISTS pages (url TEXT PRIMARY KEY, title TEXT, visits INTEGER, "
                           "last REAL)")
            except sqlite3.Error:
                db.close()
                raise
            self.db = db
        return self.db

    def note(self, url, title="", when=None, visit=True):
        """A page loaded (visit) or its title come since: kept. Only the web's (http, https): not about:, data:,
        file: nor Emission's own pages."""
        if not isinstance(url, str) or urlsplit(url).scheme not in ("http", "https"):
            return
        when = time.time() if when is None else when
        db = self._open()
        with db:
            if visit:
                db.execute("INSERT INTO pages (url, title, visits, last) VALUES (?, ?, 1, ?) ON CONFLICT(url) DO "
                           "UPDATE SET visits = visits + 1, last = excluded.last, title = COALESCE(NULLIF(excluded.title, "
                           "''), title)", (url, title or "", when))
            elif title:
                db.execute("UPDATE pages SET title = ? WHERE url = ?", (title, url))
            if visit and db.execute("SELECT COUNT(*) FROM pages").fetchone()[0] > KEPT:
                rows = db.execute("SELECT url, visits, last FROM pages").fetchall()
                rows.sort(key=lambda r: frecency(r[1], r[2], when))
                db.executemany("DELETE FROM pages WHERE url = ?", [(r[0],) for r in rows[:len(rows) - KEPT]])

    def suggest(self, typed, now=None, n=SHOWN):
        """What the address bar offers for typed: [{url, title}], best first."""
        typed = (typed or "").strip().lower()
        if not typed or not os.path.exists(self.path):
            return []
        now = time.time() if now is None else now
        like = "%" + typed.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%"
        try:
            rows = self._open().execute("SELECT url, title, visits, last FROM pages WHERE lower(url) LIKE ? ESCAPE '\\' "
                                        "OR lower(title) LIKE ? ESCAPE '\\'", (like, like)).fetchall()
        except sqlite3.Error:  # (being written by another just now: nothing offered this once)
            return []
        rows.sort(key=lambda r: (not site_begins(r[0], typed), -frecency(r[2], r[3], now)))
        return [{"url": r[0], "title": r[1] or ""} for r in rows[:n]]

    def close(self):
        if self.db is not None:
            self.db.close()
            self.db = None


def frecency(visits, last, now):
    days = max(0.0, (now - (last or 0)) / 86400)
    weight = next((w for d, w in BUCKETS if days <= d), OLDEST)
    return (visits or 0) * weight


def site_begins(url, typed):
    """Does url's site (its host, www. aside), or its address after the scheme, begin with typed?"""
    host = (urlsplit(url).hostname or "").lower()
    bare = url.split("://", 1)[-1].lower()
    return host.startswith(typed) or host.removeprefix("www.").startswith(typed) or bare.startswith(typed) or \
        bare.removeprefix("www.").startswith(typed)


def forget(folder, pid):
    """A profile's history gone with it (removed)."""
    for end in ("", "-wal", "-shm", "-journal"):
        try:
            os.unlink(path_for(folder, pid) + end)
        except OSError:
            pass
