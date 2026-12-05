"""videos — an ask's MP4, silent and looping, as something any Gtk.Picture shows (Video.paintable), the large view's as
well as the ask's: GTK's own media file where GTK has a media module (Linux's GStreamer), else its frames as ffmpeg
decodes them (macOS's GTK has none, so a Gtk.Video there shows nothing). VideoActions: what a click on one does.
"""
import os
import shutil
import subprocess
import threading
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, GObject, Gio, Graphene, Gtk  # noqa: E402

from baudelib import imagehead, wording  # noqa: E402
from imageviews import ImageActions, image_cache_path, make_image_interactive, toast  # noqa: E402

FPS = 30  # (its frames decoded at this rate, whatever the clip's own: ffmpeg's fps filter evens them out)
LONGEST = 1280  # (decoded no larger along its longest side: the large view scales it up past that)
FFMPEG = shutil.which("ffmpeg") or next(  # (an app started from the Dock has no Homebrew on its PATH)
    (p for p in ("/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg") if os.access(p, os.X_OK)), None)
_NATIVE = []


def native():
    """Whether GTK plays video itself (it has a media module)."""
    if not _NATIVE:
        _NATIVE.append(GObject.type_name(Gtk.MediaFile.new().__gtype__) != "GtkNoMediaFile")
    return _NATIVE[0]


class Frames(GObject.Object, Gdk.Paintable):
    """A video as ffmpeg decodes it: the latest frame, drawn at the size asked; the clip's own size its intrinsic one
    (its frames are decoded LONGEST at most). Dark until the first frame's here."""

    __gtype_name__ = "BaudeVideoFrames"

    def __init__(self, width, height):
        super().__init__()
        self.width, self.height, self.frame = width, height, None

    def do_get_intrinsic_width(self):
        return self.width

    def do_get_intrinsic_height(self):
        return self.height

    def do_get_intrinsic_aspect_ratio(self):
        return self.width / self.height

    def do_snapshot(self, snap, width, height):
        if self.frame is not None:
            self.frame.snapshot(snap, width, height)
            return
        dark = Gdk.RGBA()
        dark.parse("#202020")
        snap.append_color(dark, Graphene.Rect().init(0, 0, width, height))


class Video:
    """One of an ask's clips, played while something showing it holds it (hold/release: its widget while it's mapped,
    the large view while it's the one shown), from the start each time; its last frame kept as it stops. size: (width,
    height) as it's shown, from its bytes (imagehead.mp4_size), 16:9 if they don't say."""

    def __init__(self, data):
        self.data, self.holds, self.gen, self.proc, self.pending = data, 0, 0, None, None
        self.size = imagehead.mp4_size(data) or (1280, 720)
        if native():
            stream = Gio.MemoryInputStream.new_from_bytes(GLib.Bytes.new(data))
            self.paintable = Gtk.MediaFile.new_for_input_stream(stream)
            self.paintable.set_muted(True)
            self.paintable.set_loop(True)
        else:
            self.paintable = Frames(*self.size)
        w, h = self.size
        k = min(1.0, LONGEST / max(w, h))
        self.decoded = (max(2, round(w * k / 2) * 2), max(2, round(h * k / 2) * 2))

    def hold(self):
        self.holds += 1
        if self.holds == 1:
            self.play()

    def release(self):
        self.holds = max(0, self.holds - 1)
        if not self.holds:
            self.stop()

    def play(self):
        if native():
            self.paintable.play()
            return
        if FFMPEG is None:
            return
        self.gen += 1
        threading.Thread(target=self.decode, args=(self.gen,), daemon=True).start()

    def stop(self):
        if native():
            self.paintable.pause()
            return
        self.gen += 1
        proc, self.proc = self.proc, None
        if proc is not None:
            proc.kill()

    def decode(self, gen):
        """ffmpeg's frames, each at its time (FPS a second, looping), the latest handed to the main thread. Off it."""
        w, h = self.decoded
        try:
            path = image_cache_path(self.data)
            proc = subprocess.Popen([FFMPEG, "-v", "error", "-nostdin", "-stream_loop", "-1", "-i", path, "-an",
                                     "-vf", f"fps={FPS},scale={w}:{h}", "-f", "rawvideo", "-pix_fmt", "rgba", "-"],
                                    stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        except OSError:
            return
        if gen == self.gen:
            self.proc = proc
        else:  # (stopped as it started)
            proc.kill()
        n, start, i = w * h * 4, time.monotonic(), 0
        while gen == self.gen:
            buf = proc.stdout.read(n)
            if len(buf) < n:
                break
            wait = start + i / FPS - time.monotonic()
            if wait > 0:
                time.sleep(wait)
            elif wait < -0.5:  # (fallen behind, the machine busy: on from here, not hurried to catch up)
                start = time.monotonic() - i / FPS
            i += 1
            if self.pending is None:
                GLib.idle_add(self.show, gen)
            self.pending = buf
        proc.kill()
        proc.wait()

    def show(self, gen):
        buf, self.pending = self.pending, None
        if buf is not None and gen == self.gen:
            w, h = self.decoded
            self.paintable.frame = Gdk.MemoryTexture.new(w, h, Gdk.MemoryFormat.R8G8B8A8, GLib.Bytes.new(buf), w * 4)
            self.paintable.invalidate_contents()
        return GLib.SOURCE_REMOVE


class VideoActions(ImageActions):
    """A clip's click and menu, as a picture's: the large view (it plays there too, stepped to among the pictures),
    copied (the file), opened in the default app, shown in its folder."""

    def __init__(self, widget, video, name=None):
        super().__init__(widget, video.data, None, name)
        self.video, self.no_original = video, True

    def texture(self):
        return self.video.paintable

    def original(self):
        return None

    def copy(self):
        files = GObject.Value(Gdk.FileList, Gdk.FileList.new_from_array([self.file()]))
        self.widget.get_clipboard().set_content(Gdk.ContentProvider.new_union([
            Gdk.ContentProvider.new_for_value(files),
            Gdk.ContentProvider.new_for_bytes("video/mp4", GLib.Bytes.new(self.data))]))
        toast(self.widget, wording.say("images.copied"))


def show(widget, data, alt):
    """An ask's clip played in widget (a Gtk.Picture) while it's on screen, sized as it is if widget's sized by a shape
    (inboxview.WidePicture's), a click opening it large."""
    video = widget.video = Video(data)
    widget.set_paintable(video.paintable)
    if hasattr(widget, "shape") and tuple(widget.shape) != video.size:
        widget.shape = video.size
        widget.queue_resize()
    widget.connect("map", lambda *_: video.hold())
    widget.connect("unmap", lambda *_: video.release())
    if widget.get_mapped():
        video.hold()
    make_image_interactive(widget, data, name=alt, acts=VideoActions(widget, video, alt))
    return video
