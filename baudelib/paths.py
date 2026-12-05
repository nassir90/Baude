"""The XDG base folders, with parts joined on: $XDG_<KIND>_HOME, or the spec's default where that's unset or empty;
Baude's and Record's settings file (settings_path); and a home folder said as ~ (tilde) and back (untilde).
Read each call, so a test that points one elsewhere is followed. No GTK."""
import os


def _base(var, default, parts):
    return os.path.join(os.environ.get(var) or os.path.expanduser(default), *parts)


def config_dir(*parts):
    return _base("XDG_CONFIG_HOME", "~/.config", parts)


def cache_dir(*parts):
    return _base("XDG_CACHE_HOME", "~/.cache", parts)


def data_dir(*parts):
    return _base("XDG_DATA_HOME", "~/.local/share", parts)


def state_dir(*parts):
    return _base("XDG_STATE_HOME", "~/.local/state", parts)


def settings_path():
    """settings.json, which Baude and Record share (widgets.load_settings, and what reads it without GTK)."""
    return config_dir("baude", "settings.json")


def tilde(path, home=None):
    """A path as people say it: its home folder (this machine's, else home: another's) as ~, what's in it ~/…."""
    home = (os.path.expanduser("~") if home is None else home).rstrip("/")
    if home and path and (path == home or path.startswith(home + "/")):
        return "~" + path[len(home):]
    return path


def untilde(path, home=None):
    """tilde's reverse: a leading ~ as the home folder (this machine's, else home: another's)."""
    if path == "~" or path.startswith("~/"):
        return ((os.path.expanduser("~") if home is None else home).rstrip("/") + path[1:]) or "/"
    return path
