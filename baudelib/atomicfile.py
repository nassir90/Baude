"""Files written whole: to a temporary file beside the path, then put in its place, so a reader never sees half of one
and a failure leaves the one before. A full disk (ENOSPC, EDQUOT) doesn't raise: the write's given up, the one before
kept, said once (log) and remembered (full: when), so Baude goes on in memory, as its chats do, while its own state
can't be saved (BaudeInternal#537). Any other failure raises, as it did."""
import errno
import json
import marshal
import os
import threading
import time

FULL = (errno.ENOSPC, errno.EDQUOT)
_said, _lock = set(), threading.Lock()
full = None  # (when a write last failed for want of room)
log = None  # (where a full disk's said: the host's log, set by the host; stderr else)


def write(path, data, mode=None, sync=False, strict=False):
    """data (str or bytes) written to path whole. False if the disk's full (the file as it was), True else; strict:
    raised then, as any failure is (what a caller must say didn't happen: an access rule, a Bot's memory)."""
    global full
    folder = os.path.dirname(path)
    tmp = os.path.join(folder, f".{os.path.basename(path)}.{os.getpid()}.{threading.get_ident()}.tmp")
    try:
        os.makedirs(folder or ".", exist_ok=True)
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o666 if mode is None else mode)
        with os.fdopen(fd, "wb" if isinstance(data, bytes) else "w", **({} if isinstance(data, bytes) else
                                                                          {"encoding": "utf-8"})) as f:
            f.write(data)
            if sync:  # (on the disk before it's put in place: notes)
                f.flush()
                os.fsync(f.fileno())
        os.replace(tmp, path)
        if _said:
            with _lock:
                _said.discard(path)  # (saved again: a later failure's said again)
        return True
    except OSError as e:
        try:
            os.remove(tmp)
        except OSError:
            pass
        if e.errno not in FULL or strict:
            raise
        full = time.time()
        with _lock:
            first = path not in _said
            _said.add(path)
        if first:
            said = f"disk full: {path} not saved (kept in memory; the one before stays)"
            try:  # (a log that's a file on the same full disk: not this write's failure too)
                (log or (lambda t: print(t, file=__import__("sys").stderr)))(said)
            except Exception:  # noqa: BLE001
                pass
        return False


def write_json(path, data, mode=None, sync=False, strict=False, **dump):
    """data as JSON (json.dumps' dump args: indent…) written to path whole: write's."""
    return write(path, json.dumps(data, **dump), mode, sync, strict)


_fresh, _fresh_lock = {}, threading.Lock()  # (read_json_fresh's: path -> ((mtime_ns, size, inode), its marshal))


def read_json_fresh(path, default=None):
    """read_json's data, as a copy of its own each call, the file parsed again only once it's changed (by its
    modification time, size and inode: a write's put in place as a new file): a file read on every redraw or network
    change (settings.json, servers.json) costs a stat, not a read and a parse. default if it isn't there or isn't
    JSON (a dict of its own: the caller's to change)."""
    try:
        with open(path, "rb") as f:
            st = os.fstat(f.fileno())
            stamp = (st.st_mtime_ns, st.st_size, st.st_ino)
            with _fresh_lock:
                kept = _fresh.get(path)
            if kept is not None and kept[0] == stamp:
                return marshal.loads(kept[1])
            data = json.loads(f.read())
    except (OSError, ValueError):
        return default
    try:
        packed = marshal.dumps(data)
    except ValueError:  # (nothing JSON gives that marshal can't: kept unpacked, read again next time)
        return data
    with _fresh_lock:
        _fresh[path] = (stamp, packed)
    return data


def read_json(path, default=None):
    """A JSON file's data, or default if it isn't there or isn't JSON (write_json's counterpart)."""
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return default
