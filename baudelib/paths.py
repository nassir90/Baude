"""The XDG base folders, with parts joined on: $XDG_<KIND>_HOME, or the spec's default where that's unset or empty.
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
