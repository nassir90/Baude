"""File links as chats and notes write them, read one way everywhere (BaudeInternal#556): file:///abs/path,
file://localhost/…, a path, each with a line after it (#L12, #L12-L20, :12, :12:3). No GTK."""
import re
import urllib.parse

_SCHEME = re.compile(r"[a-z][a-z0-9+.-]*:", re.I)
_PREFIX = re.compile(r"^file://(?:localhost)?(?=/)", re.I)
_TARGET = re.compile(r"(.+?)(?:#L?(\d+)(?:-L?\d+)?|:(\d+)(?::\d+)?)?")


def is_web(uri):
    """Whether uri's a URL of another scheme (https:, mailto:…), not a file's: a Windows-less path never has one."""
    uri = uri.strip()
    return bool(_SCHEME.match(uri)) and not uri.lower().startswith("file:") and \
        not re.match(r"[a-z][a-z0-9+.-]*:\d+(?::\d+)?$", uri, re.I)  # (name:12 is a path and its line)


def strip(uri):
    """uri without its file:// (or file://localhost) prefix: the path it names, as written."""
    return _PREFIX.sub("", uri.strip())


def as_path(uri):
    """A file link written as a path with :line after it (file:///a.py#L12 → /a.py:12), as prose names one."""
    return re.sub(r"#L?(\d+)(?:-L?\d+)?$", r":\1", strip(uri))


def split(uri):
    """(path as written, line or None) for a file link or path, None for a web URL. The path's percent-escapes are
    left: spellings gives both."""
    if is_web(uri):
        return None
    m = _TARGET.fullmatch(strip(uri))
    if not m:
        return None
    line = m[2] or m[3]
    return m[1], int(line) if line else None


def spellings(raw):
    """A path as written, then unescaped (%20 → space) if that differs: one with a % in its name tried first."""
    return list(dict.fromkeys((raw, urllib.parse.unquote(raw))))
