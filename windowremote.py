"""windowremote — a Baude window's sessions on the network (WindowRemote), steered through their hosts; and the
mesh's calls in a chat (MESH_CHAT_TOOLS, MeshCard).
"""
import base64
import html
import json
import os
import re
import weakref
import subprocess
import threading
import time
import urllib.parse
from baudelib.claude import claude_env, claude_exe, MODELS, spent_since
from baudelib import deps  # noqa: E402  (what a program run here needs: claude for /logout)
from baudelib import paths  # noqa: E402
from baudelib import claude as claudelib  # (its ClaudeProc: Baude's is it, on the GTK main loop)
from baudelib.transcripts import find_session, history_items, session_file
import baudelib.client  # noqa: E402  (servers on the network and their sessions: see baudelib/client.py)
import baudelib.hosts  # noqa: E402  (this machine's host process, started when it's wanted: see baudelib/hosts.py)
from baudelib import worktree as worktreelib  # noqa: E402  (a chat's worktree that's gone: made again from its branch)
from baudelib import providers as providerslib  # noqa: E402  (every app's model names)
from baudelib.meshtools import NEW_SESSION  # noqa: E402  (a session an agent starts: asked about, #453)
from baudelib import toolnames  # noqa: E402
from baudelib import wording  # noqa: E402  (the words Baude shows: schema/copy, Record's and the Android app's too)
from baudelib.models import model_program  # noqa: E402,F401

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, GLib, Gtk, Pango  # noqa: E402

import pointers  # noqa: E402  (the pointer's shape: Record's too)
from livefeed import LIVE_SECONDS  # noqa: E402
import meta  # noqa: E402  (Meta, the helper in the side panel: Record's too; see meta.py)
import meshui  # noqa: E402  (a daemon's pending restart and what it waits for: Record's too)
import metalook  # noqa: E402
import widgets  # noqa: E402  (what Record draws as Baude does: the links' logos; see widgets.py)
import telemetryview  # noqa: E402  (its chats' activity, told to this machine's host)
from chatparts import AgentBubble, fmt_tokens  # noqa: E402,F401
from widgets import load_settings, pretty_path, save_settings, toast  # noqa: E402,F401
from markdownview import MarkdownView, sel_label  # noqa: E402,F401
from startup import trace  # noqa: E402
from toolcards import (  # noqa: E402
    QuestionForm, StatusSlot, ToolCard, api_error_label, ended_by_stop, summarize_tool, tool_label, tool_input_view,
)
from chatinput import LoginCard, _AUTH_ESCAPES, needs_login  # noqa: E402
from sessionlist import (  # noqa: E402
    HERE_HOST, THIS_MACHINE, _HOST_APART, _LOCAL_SERVER, cached_session_info, chat_group, chat_groups, host_apart,
    host_key, is_desktop, local_host, made_groups, main_folder, network, on_main, remote_info, remote_name,
    session_cost, stopping_said, turn_said,
)
from refpopovers import chat_checkout  # noqa: E402


STARTS_SESSION = ("start_session", "start_subagent")  # (start_subagent: its name before, in older chats' calls)
MESH_CHAT_TOOLS = (*(f"mcp__mesh__{n}" for n in STARTS_SESSION), "mcp__mesh__message_chat")  # (drawn as MeshCard)


def folder_completion(typed, part, names):
    """Tab in a folder's path, as GTK's file chooser and a shell complete: the path typed, part (its last part when
    that isn't a folder, else None) and the folders listed for it (those part begins, or those in it). One: it, with a
    / to go on into it; several: as much as all of them share; nothing more to put: None."""
    if part is None:
        if not typed.endswith("/"):
            return typed + "/"
        typed, part = typed, ""
    elif typed.endswith("/") or not typed.endswith(part):
        return None
    if not names:
        return None
    if len(names) == 1:
        return typed[:len(typed) - len(part)] + names[0] + "/"
    shared = os.path.commonprefix([n.casefold() for n in names])
    if len(shared) <= len(part):
        return None
    return typed[:len(typed) - len(part)] + names[0][:len(shared)]


def folder_keys(keyval, held, complete, pick, picked, into, up, home, hidden):
    """A folder's path field's keys, as file choosers have them: Tab completes it (GTK, shells); Up and Down pick in
    the list under it and Enter goes into the one picked (GTK's location bar, Finder's Go to Folder); Alt+Up or Cmd+Up
    goes to the folder above (Nautilus, Dolphin, GTK; Finder), Alt+Down or Cmd+Down into the one picked or the only
    one; Alt+Home or Cmd+Shift+H home; Ctrl+H, Alt+. or Cmd+Shift+. shows or hides hidden folders. True: taken."""
    mods = held & (Gdk.ModifierType.SHIFT_MASK | Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.ALT_MASK |
                   Gdk.ModifierType.META_MASK)
    shift, ctrl = Gdk.ModifierType.SHIFT_MASK, Gdk.ModifierType.CONTROL_MASK
    alt, cmd = Gdk.ModifierType.ALT_MASK, Gdk.ModifierType.META_MASK
    did = None
    if keyval == Gdk.KEY_Tab and not mods:
        did = complete
    elif keyval in (Gdk.KEY_Up, Gdk.KEY_Down) and not mods:
        did = lambda: pick(-1 if keyval == Gdk.KEY_Up else 1)  # noqa: E731
    elif keyval in (Gdk.KEY_Return, Gdk.KEY_KP_Enter) and not mods and picked():
        did = into
    elif keyval == Gdk.KEY_Up and mods in (alt, cmd):
        did = up
    elif keyval == Gdk.KEY_Down and mods in (alt, cmd):
        did = into
    elif keyval == Gdk.KEY_Home and mods == alt or keyval in (Gdk.KEY_h, Gdk.KEY_H) and mods == cmd | shift:
        did = home
    elif keyval in (Gdk.KEY_h, Gdk.KEY_H) and mods == ctrl or keyval == Gdk.KEY_period and mods == alt or \
            keyval in (Gdk.KEY_period, Gdk.KEY_greater) and mods == cmd | shift:
        did = hidden
    if did is None:
        return False
    did()
    return True


def new_session_line(inp, remote=None):
    """What a session an agent would start says, asked about (Do Here or New Session): its title (else its task's
    first line), its model and its host."""
    task = str(inp.get("prompt") or "").strip()
    what = str(inp.get("title") or "").strip() or (task.splitlines()[0][:80] if task else "")
    listed = ((remote.info or {}).get("models") or []) if remote is not None else []
    model = providerslib.model_name(inp["model"], listed) if inp.get("model") else wording.say("asks.its_default_model")
    host = str(inp.get("host") or "").strip() or (remote_name(remote) if remote is not None else "") or \
        wording.say("asks.this_host")
    return wording.say("asks.wants_new_session", what=what, model=model, host=host)

class MeshCard(ToolCard):
    """A call of the mesh's tools (baudelib/meshtools.py) that starts a subagent on a host of the mesh, or messages a
    chat there: a line as a subagent's row in the side panel is, [mark] its title over its host and model, ›, the
    whole line opening that chat as the sidebar does (its mark: the chat's state, as its host lists it, else the
    call's); under it, once it's come, what the chat said back. Prompt (Message) opens what it was given."""

    def __init__(self, name, tool_id):
        self.bubble = None  # (message_chat's: AgentBubble, set before anything draws its header)
        self.reply, self.answer_view, self.mark, self.began = {}, None, None, time.time()  # (began: as it's
        super().__init__(name, tool_id)                                                     # made, a live call's start)
        self.add_css_class("mesh-card")
        self.input_toggle.set_label("Prompt" if self.base in STARTS_SESSION else "Message")
        head = self.head = Gtk.Box(spacing=10)
        head.add_css_class("mesh-head")
        self.mark = StatusSlot(self.shown_state())
        head.append(self.mark)
        texts = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True, valign=Gtk.Align.CENTER)
        self.line.remove(self.title)
        self.title.set_ellipsize(Pango.EllipsizeMode.END)
        texts.append(self.title)
        self.sub = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END)
        self.sub.add_css_class("dim-label")
        self.sub.add_css_class("caption")
        texts.append(self.sub)
        head.append(texts)
        self.line.remove(self.toggles)
        head.append(self.toggles)
        chevron = self.chevron = Gtk.Image.new_from_icon_name("go-next-symbolic")
        chevron.add_css_class("soft-icon")
        head.append(chevron)
        self.grid.remove(self.line)
        self.remove(self.grid)
        self.remove_css_class("tool-card")  # (its frame's: what the chat said back goes under that, outside it)
        frame = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        frame.add_css_class("tool-card")
        frame.append(head)
        frame.append(self.grid)
        self.append(frame)
        self.grid.set_margin_start(10)
        self.grid.set_margin_end(10)
        self.grid.set_column_homogeneous(True)  # (what opens under the line as wide as the card: its line's gone)
        self.frame = frame
        if self.base == "message_chat":  # (a message to another chat: drawn as that chat draws it, the same bubble,
            # "to" it at its top and at the left, where this chat's agent's words are: BaudeInternal#427)
            self.said_view = MarkdownView("")
            self.bubble = AgentBubble(self.said_view, outgoing=True)
            self.bubble.who.connect("activate-link", lambda *_: self.open_chat() or True)
            frame.remove_css_class("tool-card")
            head.set_visible(False)
            frame.prepend(self.bubble)
            self.input_toggle.set_visible(False)
        click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY)
        click.connect("released", lambda g, _n, x, y: g.get_widget().contains(x, y) and self.open_chat())
        head.add_controller(click)
        self.refresh_header()

    def has_chat(self):
        """Is there a chat to open: the one messaged, or the subagent started (or being started)?"""
        return self.base == "message_chat" or bool(self.reply.get("session")) or self.state == "running"

    def task_title(self):
        """Its title in the list, as meshtools gives it one."""
        return self.input.get("title") or " ".join(str(self.input.get("prompt") or "").split())[:60]

    def listing(self):
        """The chat as its host lists it (Network.sessions'), if that's known here: by its id, from the reply (or what
        was messaged); a subagent's while it's started, by its title, among the chats this one started."""
        sid = self.reply.get("session") or (self.input.get("session") if self.base == "message_chat" else None)
        if sid:
            r = network().find(sid)
            listed = r.sessions.get(sid) if r is not None else None
            return {**listed, "server": r} if listed is not None else None
        me = getattr(self.get_root(), "session_id", None)
        if not me or self.base not in STARTS_SESSION or self.state != "running" or not self.input_whole:
            return None
        title, host = self.task_title(), self.input.get("host")
        win = self.get_root()
        claimed = {c.listing_id for c in getattr(win, "mesh_cards", ()) if c is not self and c.listing_id}
        found = max((s for s in network().sessions() if s.get("spawned_by") == me and s.get("title") == title
                     and (s.get("created") or 0) >= self.began - 10 and s["id"] not in claimed  # (this call's: not
                     and (not host or host in (s["server"].info.get("id"), remote_name(s["server"])))),  # a run before,
                    key=lambda s: s.get("created") or 0, default=None)                   # nor another card's)
        self.listing_id = found["id"] if found is not None else None
        return found

    listing_id = None  # (the chat found for it while it starts: no other card takes it)

    def shown_state(self, listed=None):
        """The mark's: the chat's own state while it works (or waits on a question), else the call's."""
        if self.state in ("running", "error", "interrupted"):
            return self.state
        if listed is not None and listed.get("state") in ("working", "waiting"):
            return "running"
        return "error" if self.reply.get("error") or self.reply.get("exited") is not None or \
            self.reply.get("lost") or self.reply.get("interrupted") or self.reply.get("expired") else "done"

    def show_status(self):
        self.refresh_header()

    def refresh_header(self):
        if self.mark is None:
            return
        listed = self.listing()
        self.mark.set_state(self.shown_state(listed) if self.asking is None else "done")
        self.mark.set_opacity(1 if self.asking is None else 0)  # (waiting on you: the border says so; its place kept)
        r = listed["server"] if listed is not None else None
        host = self.reply.get("host_name") or (remote_name(r) if r is not None else None) or self.input.get("host")
        from hostfilter import several_hosts
        if not several_hosts() or (r is not None and r.mine):  # (its host said only when it's another of several)
            host = None
        lead = [host] if host else []  # (what it is: its icon and title say)
        if self.base in STARTS_SESSION:
            title = (listed or {}).get("title") or self.task_title() or "Session"
            model = self.input.get("model") or (listed or {}).get("model")
            slug = providerslib.model_slug(model, r.info.get("models") or [] if r is not None else []) if model else None
            if model:
                model = providerslib.model_name(model, r.info.get("models") or [] if r is not None else [])
            bits = lead + ([model] if model else [])
        else:
            bot = ((listed or {}).get("bot") or {}).get("name")
            title = bot or (listed or {}).get("title") or f"Chat {str(self.input.get('session') or '')[:8]}".strip()
            bits = list(lead)
        reply = self.reply
        if self.state == "interrupted" or reply.get("interrupted"):  # (its own turn, or the subagent's, cut short)
            bits.append("interrupted")
        elif reply.get("expired"):
            bits.append("the wait ran out")
        elif self.decision == "denied":
            bits.append("denied")
        elif listed is not None and listed.get("state") == "waiting":
            bits.append("waiting for an answer")
        elif reply.get("still_working"):
            bits.append("stopped waiting for it" if (listed or {}).get("state") != "working" else "still working")
        elif reply.get("sent"):
            pass  # (sent, not waited for: nothing to say, BaudeInternal#404)
        elif reply.get("exited") is not None:
            bits.append(f"its claude exited ({reply['exited']})")
        elif reply.get("lost"):
            bits.append("lost the connection to its host before it answered")
        self.title.set_markup(f"<b>{html.escape(title)}</b>")
        self.sub.set_text(" · ".join(bits))
        if self.bubble is not None:
            plain = self.asking is None  # (asked about: its card's frame and line back, its buttons in it, as any
            (self.frame.remove_css_class if plain else self.frame.add_css_class)("tool-card")  # call's; failed: the
            self.head.set_visible(not plain)  # bubble alone, why under it, BaudeInternal#572)
            failure = getattr(self, "failure", None)
            if failure is not None:
                bits.append(wording.say("senders.not_sent"))
                if getattr(self, "failure_label", None) is None:
                    self.failure_label = Gtk.Label(label=failure, xalign=0, wrap=True, selectable=True,
                                                   wrap_mode=Pango.WrapMode.WORD_CHAR, css_classes=["error", "caption"],
                                                   margin_start=4)
                    self.frame.append(self.failure_label)
                self.failure_label.set_label(failure)
                self.remove_css_class("error")  # (its words as they were: only why it failed in the error colour)
            if self.state == "running":
                bits.append(wording.say("senders.waiting_answer") if self.input.get("wait", True) is not False
                            else wording.say("senders.sending"))
            to = wording.say("senders.to_who", who=f'<a href="chat">{html.escape(title)}</a>')
            self.bubble.who.set_markup(" · ".join([wording.say("senders.on", who=to, where=html.escape(host)) if host else to] +
                                                  [html.escape(b) for b in bits[len(lead):]]))
            listed_bot = (listed or {}).get("bot")
            self.bubble.set_face(title if listed_bot else None, remote_info(listed) if listed_bot else None)
            said = str(self.input.get("text") or "")
            if said != self.said_view.text:
                self.said_view.set_text(said)
        self.sub.set_tooltip_text(slug if self.base in STARTS_SESSION else None)
        self.head_tip(listed, host)

    def head_tip(self, listed, host):
        """The line's pointer, ›, and what it says on hover: opening the chat, if there's one."""
        where, chat = f" on {host}" if host else "", self.has_chat()
        self.chevron.set_visible(chat)
        (self.head.add_css_class if chat else self.head.remove_css_class)("openable")
        pointers.set_pointer(self.head, pointers.HAND if chat else None)
        tip = None if not chat else f"Open this chat{where}" if listed is not None else \
            f"This chat{where} isn't listed here yet"
        if tip != self.head.get_tooltip_text():
            self.head.set_tooltip_text(tip)

    def open_chat(self):
        """Its chat, opened as the sidebar opens one (BaudeWindow.open_mesh_chat); one not listed here, said so."""
        from baudewindow import BaudeWindow  # (here: baudewindow imports this module)
        win, listed = self.get_root(), self.listing()
        if not isinstance(win, BaudeWindow) or not self.has_chat():
            return
        if listed is not None:
            win.open_mesh_chat(listed)
            return
        host = self.reply.get("host_name") or self.input.get("host")
        widgets.toast(win, f"{self.title.get_text()}: its chat isn't listed here yet"
                      + (f" (is {host} reachable from here?)" if host and self.state != "running" else ""))

    def ask(self, buttons):
        super().ask(buttons)
        buttons.set_margin_bottom(8)
        self.refresh_header()  # (a message's bubble: its card's frame and line back while it's asked about)

    def answered(self):
        super().answered()
        self.refresh_header()

    def build_input(self):
        fresh = self.input_box is None
        super().build_input()
        if fresh:
            self.input_box.set_margin_top(0)
            self.input_box.set_margin_bottom(8)

    def output_boxes(self):
        fresh = self._output is None
        out = super().output_boxes()
        if fresh:
            box = self.output_toggle.get_child()
            box.set_margin_top(0)
            box.set_margin_bottom(8)
        return out

    def set_result(self, content, is_error):
        texts = [c.get("text", "") if isinstance(c, dict) else str(c)
                 for c in (content if isinstance(content, list) else [content]) if c]
        try:
            reply = None if is_error else json.loads("\n".join(texts))
        except ValueError:
            reply = None
        failed = is_error or isinstance(reply, dict) and isinstance(reply.get("error"), str)  # (as the tool said)
        if failed and self.bubble is not None:  # (a message that couldn't be sent: its bubble
            why = reply.get("error") if isinstance(reply, dict) else "\n".join(texts)
            self.failure = " ".join(str(why).split()) or wording.say("senders.not_sent")  # as it was, why
            if self.asking is not None:                                                      # under it, once: #572)
                self.answered()
            return self.set_state("error")
        if not isinstance(reply, dict):  # (refused, or failed: as the tool said it, under Error)
            return super().set_result(content, is_error)
        if self.asking is not None:
            self.answered()
        self.reply = reply
        said = reply.get("answer") or reply.get("said_so_far")
        if said and self.answer_view is None:
            box = self.answer_view = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, margin_top=6)
            box.add_css_class("mesh-answer")
            if not reply.get("answer"):
                box.append(sel_label("<span alpha='60%'>What it had said so far</span>"))
            box.append(MarkdownView(said))
            self.append(box)
        self.set_state("done")


class WindowRemote:
    """A window's sessions on the network, steered through their hosts."""

    def cancel_agent_draft(self):
        """Leave an unstarted Bot child draft without creating a remote session."""
        self.agent_draft = None
        self.agent_starting = False
        self.agent_start_attempt = None
        self.agent_send_pending = None
        self.composer_box.gate("agent-starting", False)

    # ---- sessions on the network (baudelib.server): opened from their transcripts' mirrors here, steered through
    # their servers (start_remote_proc), started from the sidebar while a group on the network is shown
    def open_remote_soon(self, info):
        """Open a cached network session at once; fetch an uncached one's transcript before showing it.
        A cached one's new lines arrive in the background, or it opens as last seen if its host is gone."""
        r = info["remote"]
        self.opening_remote = info["id"]
        if r.state != "alive":
            if r.mine:  # (this machine's host process, gone after a long idle: started again, and taken up then)
                self.local_server(lambda _r: None)
            self.switch_to(lambda: self.resume_session(info))
            return

        # A mirror already has a usable chat. Show it without waiting for the host to answer again;
        # the ordinary network update fetches anything that arrived since its last listing.
        if r.mirrored(info["id"]):
            self.switch_to(lambda: self.resume_session(info))
            if (r.sessions.get(info["id"]) or {}).get("size") != r.mirrored(info["id"]):
                self.sync_remote(r, info["id"])
            return

        def fetched():
            if self.opening_remote == info["id"] and not getattr(self, "let_go_done", False):
                self.switch_to(lambda: self.resume_session(info), show=False)
        self.sync_remote(r, info["id"], fetched)

    def new_agent_session(self, parent):
        """A chat's sidebar → New session: an empty child draft whose host and model are chosen in the normal header."""
        r = parent.get("remote")
        if r is not None and (r.state != "alive" or r.deactivated):
            return
        listed = (r.sessions.get(parent["id"]) or {}) if r is not None else {}
        bot = listed.get("bot") or parent.get("bot")
        parent_bot_of = listed.get("bot_of") or parent.get("bot_of")
        if bot and r is not None:
            bot_of = {"id": parent["id"], "name": bot.get("name") or "Bot",
                      "host": (r.info or {}).get("id") or r.key}
        elif isinstance(parent_bot_of, dict) and baudelib.wire.is_id(parent_bot_of.get("id") or ""):
            bot_of = dict(parent_bot_of)
        else:
            bot_of = None
        target = r if r is not None else local_host()
        tkey = host_key(r) if r is not None else HERE_HOST
        tname = remote_name(r) if r is not None else THIS_MACHINE
        cwd = listed.get("cwd") or parent.get("cwd") or self.run_cwd
        group = listed.get("group") if r is not None else (chat_group(parent) or None)
        model = listed.get("model") or parent.get("model") or self.model
        self.agent_draft = {"parent": parent["id"], "parent_remote": target, "host": target,
                            "host_key": tkey, "host_name": tname, "cwd": cwd,
                            "group": group,
                            "account": (listed.get("account") or {}).get("id") or "",  # (the parent's own, as its
                            # host would give it: shown picked, so another's picked for it is: BaudeInternal#452)
                            "account_program": model_program(model),
                            "bot_of": bot_of}
        self.model = model
        self.effort = listed.get("effort") or self.effort
        self.draft_group = self.agent_draft["group"] or ""
        here = (r is None or baudelib.client.is_here(r.info)) and cwd and os.path.isdir(cwd)
        self.show_chat()
        self.new_session(group=self.draft_group, agent=True, run_in=cwd if here else None)

    def new_agent_host_changed(self, key):
        """In a Bot child draft the host picker changes the destination, without filtering the visible chat list."""
        agent = getattr(self, "agent_draft", None)
        if agent is None:
            return
        if getattr(self, "agent_starting", False):
            self.sidebar.host_dd.select(agent["host_key"])
            return
        r = local_host() if key == HERE_HOST else next((r for r in network().remotes() if host_key(r) == key), None)
        if key != HERE_HOST and (r is None or r.state != "alive" or r.deactivated):
            toast(self.sidebar, wording.say("hosts.looking", host=dict(self.sidebar.new_hosts()).get(key, key)))
            self.sidebar.host_dd.select(agent["host_key"])
            return
        target_cwd = ((r.sessions.get(agent["parent"]) or {}).get("cwd")
                      if r is not None and r is agent["parent_remote"] else None) or \
            (self.run_cwd if key == HERE_HOST else None)
        agent.update(host=r, host_key=key, host_name=dict(self.sidebar.new_hosts()).get(key, key),
                     cwd=target_cwd, account=None)
        models = (r.info or {}).get("models", []) if r is not None else self.claude_models or []
        candidates = [m for m in models if isinstance(m, dict) and m.get("value") not in (None, "default", "codex/default")]
        if candidates and not any(self.model in (m.get("value"), m.get("resolvedModel")) for m in candidates):
            self.model = candidates[0]["value"]
        self.sync_models(models)
        self.sync_local()

    def start_agent_draft(self, text, again=None):
        """Create the nested remote draft only when its first composer message is sent, then deliver that message."""
        agent = getattr(self, "agent_draft", None)
        if agent is None or getattr(self, "agent_starting", False):
            return False
        self.agent_starting = True
        attempt = self.agent_start_attempt = object()
        self.composer_box.gate("agent-starting", True)
        self.input.get_buffer().set_text(text)  # (kept in the box, the composer off, till the new session's open)

        def start(r):
            if self.agent_draft is not agent or not self.agent_starting or self.agent_start_attempt is not attempt:
                return
            effort = (self.local_effort if model_program(self.model) == "pi" else self.effort) \
                if self.effort_dd.get_sensitive() else None
            params = {"op": "start", "prompt": "", "draft": True, "cwd": self.agent_folder(), "model": self.model,
                      "effort": effort, "mode": self.mode, "group": agent.get("group"), "spawned_by": agent["parent"],
                      **({"bot_of": agent["bot_of"]} if agent.get("bot_of") else {}),  # (the Bot's chat, on whichever host it's started: #413)
                      **({"env": claude_env()} if r.mine else {}),
                      **({"account": account} if (account := self.draft_account(agent)) is not None else {})}

            def started(reply):
                if self.agent_draft is not agent or self.agent_start_attempt is not attempt:
                    return
                if reply.get("op") != "started":
                    self.agent_starting = False
                    self.agent_start_attempt = None
                    self.composer_box.gate("agent-starting", False)
                    return self.remote_started(r, reply)
                self.agent_send_pending = (reply["session"]["id"], text, again)
                self.remote_started(r, reply, carry=True)

            r.request(params, started)

        target = agent.get("host")
        if target is not None:
            start(target)
        else:
            waiting_host = local_host() is None
            self.local_server(start)
            if waiting_host:
                waiting_for = agent

                def give_up():
                    if getattr(self, "agent_starting", False) and self.agent_draft is waiting_for:
                        self.agent_starting = False
                        self.agent_start_attempt = None
                        self.composer_box.gate("agent-starting", False)
                    return False

                GLib.timeout_add_seconds(22, give_up)
        return True


    def open_remote(self, info, focus=True):
        """A session on a server on the network: shown from its transcript's mirror here (Remote.mirror) as a chat
        Baude isn't running is, followed as its server writes it (on_network: sync_remote), and talked to through its
        server (start_remote_proc) as Baude's own claude is. Its folder is this window's only when its server is on
        this machine: links to files elsewhere are fetched from it (open_remote_link)."""
        r = info["remote"]
        opened = self.remote_opened = object()
        self.left_remote.pop(info["id"], None)  # (open here again: what it does is seen)
        self.draft_group = ""  # (a new chat's group: not another's)
        carry = getattr(self, "carry_box", None) == (info["id"], self.session_id)  # (the box for its new conversation)
        self.carry_box = None
        self.remember_own_writes()
        if self.busy and self.proc is not None:
            self.detach_proc()  # (the turn goes on: detach_proc)
        self.clear_transcript(keep_box=carry)
        self.let_go_proc()  # (the chat before's: its draft, queue and messages not taken as this one's till it's
        # attached, BaudeInternal#564)
        self.switching_chat = True
        cwd = info.get("cwd")
        if baudelib.client.is_here(r.info) and cwd and os.path.isdir(cwd):
            MarkdownView.remote = None
            self.set_cwd(cwd)
        elif cwd:
            MarkdownView.remote = None if baudelib.client.is_here(r.info) else r
            MarkdownView.base_dir = cwd  # (its relative links are its server's: not one of this machine's files)
        else:
            MarkdownView.remote = None if baudelib.client.is_here(r.info) else r
        self.reset_stream_state()
        self.session_id, self.remote, self.desktop_chat = info["id"], r, False
        self.shown_rotated = (r.sessions.get(info["id"]) or {}).get("rotated")  # (a Bot rotated since: on_network)
        path = r.mirror(info["id"])
        if not os.path.exists(path) and not r.local:  # (one on this machine is read where it is, once it's there)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            open(path, "a").close()
        self.apply_chat_model({**info, "path": path})
        self.signal_pending, self.switching_chat = None, False
        self.ref_checkout = None
        self.apply_chat_signal()
        self.sync_senders()  # (who its messages from others are from, if what's here of that's older: senders_came)
        self.view_session(path)
        self.show_title(info.get("title"))
        self.show_held()
        self.show_listed_context(again=True)
        self.default_mode()
        if r.state == "alive" and (r.sessions.get(info["id"]) or {}).get("state") in ("working", "waiting") \
                and not self.live_elsewhere():  # (at a turn: live, as it goes on, Stop and all; attached once, so
            sid = info["id"]
            def attached():
                if self.remote is r and self.session_id == sid and self.remote_opened is opened:
                    self.begin_resume(synced=True, attach_async=True)
            if (job := self.remote_syncing.get((r.key, sid))) is not None:
                job["then"].append(attached)  # show the cached chat now, catch up before the live feed takes over
            elif (r.sessions.get(sid) or {}).get("size") != r.mirrored(sid):
                self.sync_remote(r, sid, attached)
            else:
                attached()
            self.set_busy(True)
        else:
            self.restart_proc(resume=True, remote_async=True)  # (start_remote_proc: what it asks, its models; all it says once you write)
        if not carry:
            self.take_draft()
        self.apply_read_only()
        self.update_status()  # (its host, and its folder there)
        self.sidebar.fill()
        if focus:
            self.focus_composer()
        pending = getattr(self, "agent_send_pending", None)
        if pending is not None and pending[0] == info["id"]:
            self.agent_send_pending = None
            _sid, text, again = pending

            def deliver():
                if self.session_id == info["id"] and widgets.typed_text(self.input).strip() == text.strip():
                    self.input.get_buffer().set_text("")  # (sent from the box, as it is if it's still what was written)
                    self.send_text(text, again)
                return False
            GLib.idle_add(deliver)

    def sync_remote(self, r, sid, then=None):
        """Fetch what a network session's transcript has that its mirror here hasn't, on a thread; then() after (its
        subagents' are fetched after that, not waited for). One fetch at a time: one asked for meanwhile is made after
        it."""
        key = (r.key, sid)
        if (job := self.remote_syncing.get(key)) is not None:
            job["again"] = True
            job["then"] += [then] if then else []
            return
        job = self.remote_syncing[key] = {"again": False, "then": [then] if then else []}

        def work():
            try:
                r.sync(sid, subagents=False)
            finally:  # (whatever went wrong, the next fetch isn't held up by this one)
                on_main(done)
            if r.subagents_behind(sid):
                r.sync_subagents(sid)

        def done():
            if job["again"]:
                job["again"] = False
                threading.Thread(target=work, daemon=True).start()
                return
            self.remote_syncing.pop(key, None)
            for fn in job["then"]:
                fn()
            if self.remote is r and self.session_id == sid:
                self.tell_seen()  # (fetched up to its turn's end, in front of you: seen)
        threading.Thread(target=work, daemon=True).start()

    def on_network(self):
        """The network changed: the open network session's transcript fetched as it grows (its subagents' too), its
        title as it's listed (renamed in another window, or elsewhere), the banner as it is now, and the chats its
        mesh cards name as they are now."""
        if getattr(self, "let_go_done", False):
            return
        self.watch_left_remote()
        self.send_left_queues()  # (a chat left with a queue, its turn over: what's queued sent to it)
        self.check_host_version()
        if (app := self.get_application()) is not None:
            app.show_update_bars()  # (This Mac's host process waiting on its commands to restart: info's update)
        if (host := local_host()) is not None and "models" in host.info:
            meta.set_codex_catalog(host.info["models"])
        codex_changed = self.merge_codex_models()
        if codex_changed or self.providers_listed() != getattr(self, "providers_seen", None):
            self.sync_providers()
        if codex_changed:
            self.sync_effort_choices()
            self.sync_local()
        self.mesh_cards = [c for c in getattr(self, "mesh_cards", ()) if c.get_parent() is not None]  # (a reverted
        # one's gone; one in history not shown yet, kept)
        for card in self.mesh_cards:  # (the chats they started or messaged: as their hosts list them now)
            card.refresh_header()
        self.sender_waits()  # (a task's ask its run waits on: said on its from line, while it waits)
        self.refresh_inbox()  # (the Inbox: its count, its tab and each ask's, as the hosts say them)
        self.show_held()
        self.show_listed_context()
        if self.remote is None and self.proc is not None and not self.busy \
                and (self.desktop_chat or is_desktop(self.session_id)) and self.host_took_up():
            self.restart_proc()  # (a Desktop chat this machine's host took up: its own claude let go, written in
            # through the host from now on: runs_here)
        if self.remote is None:
            return
        self.sync_senders()
        if (git := getattr(getattr(self, "panel", None), "git_page", None)) is not None:
            git.show_autofix()  # (Auto-fix turned on or off elsewhere: its agent, the phone)
        listed = self.remote.sessions.get(self.session_id)
        if listed and not getattr(self, "rotating", False) and \
                (listed.get("rotated") or 0) > (getattr(self, "shown_rotated", None) or 0):  # (the Bot rotated
            self.shown_rotated = listed.get("rotated")                                 # since: its new conversation
            # shown, not for a listing older than the one shown)
            info = remote_info({**listed, "server": self.remote})
            GLib.idle_add(lambda: self.session_id == info["id"] and self.open_remote(info, focus=False) and False)
            return
        if listed and (listed.get("title") or getattr(self, "session_title", None)) and \
                (self.bot_name() or listed.get("title") or self.session_title) != self.title_label.get_text():
            self.show_title(listed.get("title") or self.session_title)  # (a new title, or made a Bot or renamed one)
        if self.resume_pending and self.remote.local and self.remote.direct(self.session_id) and \
                self.view_path != self.remote.mirror(self.session_id):  # (on this machine: its transcript's there now)
            self.view_session(self.remote.mirror(self.session_id))
        if listed and self.remote.state == "alive" and \
                ((listed.get("size") or 0) != self.remote.mirrored(self.session_id) or
                 self.remote.subagents_behind(self.session_id)):
            self.sync_remote(self.remote, self.session_id)
        if listed and self.proc is not None and getattr(self.proc, "session", None) == self.session_id:
            self.withdraw_asks({a.get("request_id") for a in listed.get("asks") or []})
        if listed and self.missing_session == self.session_id:  # (its host has it again: attached again, below)
            self.missing_session = self.missing_reason = None
        if self.proc is None and self.resume_pending and self.remote.state == "alive" and \
                self.missing_session != self.session_id and getattr(self, "remote_attaching", None) is None and \
                time.monotonic() - getattr(self, "remote_tried", 0.0) > 10:
            self.start_remote_proc(async_=True)  # (its server's there again, or at last: what it asks, its models;
            # attached on a thread, as reaching a host through the mesh can take seconds the main loop can't wait)
        self.update_banner()
        self.update_session_state()
        if bool(self.cut_state()) != (getattr(self, "cut_row", None) is not None):
            self.show_cut(self.cut_state())
        if self.resume_state() != getattr(self, "resume_shown", None):
            self.show_resume(self.resume_state())
        self.tell_seen()  # (its turn's end listed, in front of you: seen)

    def remote_view(self):
        """A network session with nothing of its server's attached (gone, or not there): watched from its mirror again,
        as it's fetched, the banner saying why there's nothing to write in."""
        if self.remote is None or self.resume_pending:
            self.update_banner()
            return
        path = self.remote.mirror(self.session_id)
        self.resume_pending, self.view_path = True, path
        try:
            self.tail.start(path, os.path.getsize(path))
        except OSError:
            self.tail.start(path, 0)
        self.update_banner()

    def host_form(self):
        """Add a host's field and what it does, Add a host…'s (ask_add_host) and Meta's add_host form's: where ssh goes
        (an alias in ~/.ssh/config, a host, or user@host), which runs ~/.local/bin/baude-headless there
        (wire.HOST_COMMAND). Kept from then on, reached or not."""
        dest = Gtk.Entry(placeholder_text=wording.say("new_session.host_placeholder"), activates_default=True,
                         width_chars=30)
        where = lambda: dest.get_text().strip() if baudelib.wire.is_dest(dest.get_text().strip()) else None  # noqa: E731

        def submit():
            if (to := where()) is None:
                raise ValueError("Where ssh goes: user@host, or an alias in ~/.ssh/config")
            network().add({"via": "ssh", "dest": to}, by_hand=True)
            toast(self.sidebar, wording.say("hosts.looking_for_baude", dest=to))
            return f"looking for Baude on {to}"
        heading = wording.say("new_session.add_host")
        return metalook.Form(heading, dest, [("destination", "user@host, or an alias in ~/.ssh/config", dest)],
                             lambda: None if where() else "Where ssh goes: user@host, or an alias in ~/.ssh/config",
                             submit, verb=wording.say("common.add"), said=False)

    def ask_add_host(self):
        """New session's host right-clicked → Add Host…: another machine's host, by where ssh goes, as host_form has it."""
        form = self.host_form()
        dest = form.fields[0][2]
        dlg = Adw.AlertDialog(heading=form.heading, extra_child=form.child, default_response="add",
                              close_response="cancel", body=form.body)
        dlg.add_response("cancel", wording.say("common.cancel"))
        dlg.add_response("add", form.verb)
        dlg.set_response_appearance("add", Adw.ResponseAppearance.SUGGESTED)
        dest.connect("changed", lambda *_: dlg.set_response_enabled("add", form.check() is None))
        dlg.set_response_enabled("add", False)
        dlg.connect("response", lambda _dlg, response: response == "add" and form.check() is None and form.submit())
        self.dialog = self.add_server_dialog = dlg
        dlg.present(self)
        dest.grab_focus()
        return dest

    def pick_agent_folder(self):
        """Set the local folder on an unstarted Bot child draft."""
        if getattr(self, "agent_draft", None) is None:
            return self.pick_folder()
        dlg = self.cwd_dialog()

        def done(d, result):
            try:
                folder = d.select_folder_finish(result).get_path()
            except GLib.Error:
                return
            if getattr(self, "agent_draft", None) is not None:
                self.agent_draft["cwd"] = folder
                self.set_cwd(folder)
        dlg.select_folder(self, None, done)

    def ask_host_folder(self, r, agent_draft=False):
        """Open folder… with another host picked: "Open a folder on <host>", a folder there typed or browsed, from the
        one last used there (else its home). Under the path, the folders the host lists (list_dir) as it's typed: those
        in the folder typed, else those of its parent that its last part begins (.. first, for the one above); one
        clicked is gone into. Open: a blank chat there, in it (new_session_on). Keys as file choosers have them
        (folder_keys): Tab completes, Up and Down pick in the list, Alt+Up goes up, Ctrl+H shows hidden folders."""
        home = r.info.get("home") or "/"
        entry = Gtk.Entry(text=(load_settings().get("remote_folders") or {}).get(r.key) or home, activates_default=True,
                          width_chars=44)
        rows = Gtk.ListBox(selection_mode=Gtk.SelectionMode.SINGLE)
        rows.add_css_class("boxed-list")
        scroll = Gtk.ScrolledWindow(child=rows, hscrollbar_policy=Gtk.PolicyType.NEVER, min_content_height=240,
                                    max_content_height=240)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        box.append(entry)
        box.append(scroll)
        asked = [0]
        state = {"part": None, "names": [], "listed": None, "hidden": False, "then": None}  # (what's listed for the
        # path as typed: its last part when that isn't a folder, the names; listed: the ask it's for; then: a key's
        # doing, waiting for it)

        def full():  # (the path typed, absolute: ~ the host's home)
            t = entry.get_text().strip() or "~"
            return paths.untilde(t, home)

        def put(path):  # (a folder gone into: its path, with a / to list what's in it)
            entry.set_text(path.rstrip("/") + "/" if path.rstrip("/") else "/")
            entry.grab_focus_without_selecting()
            entry.set_position(-1)
        rows.connect("row-activated", lambda _l, row: put(row.path))

        def show(folder, names, part=None):
            while (row := rows.get_row_at_index(0)) is not None:
                rows.remove(row)
            state.update(part=part, names=names, listed=asked[0])
            above = [("..", os.path.dirname(folder.rstrip("/")) or "/")] if folder.rstrip("/") else []
            for name, path in above + [(n, os.path.join(folder, n)) for n in names]:
                line = Gtk.Box(spacing=8, margin_start=10, margin_end=10, margin_top=6, margin_bottom=6)
                line.append(Gtk.Image.new_from_icon_name("go-up-symbolic" if name == ".." else "folder-symbolic"))
                line.append(Gtk.Label(label=name, xalign=0, ellipsize=Pango.EllipsizeMode.MIDDLE, hexpand=True))
                row = Gtk.ListBoxRow(child=line)
                row.path, row.up = path, name == ".."
                rows.append(row)
            rows.unselect_all()
            if (then := state["then"]) is not None:
                state["then"] = None
                then()

        def look(*_):
            asked[0] += 1
            n, t = asked[0], full()
            if not t.startswith("/"):
                return show("", [])

            def got(reply, folder, part):
                if n != asked[0]:  # (typed on since: that one's answer's wanted)
                    return
                if reply.get("op") == "dir" and not reply.get("error"):
                    show(folder, [e["name"] for e in reply.get("entries") or [] if e.get("dir") and
                                  e["name"].casefold().startswith((part or "").casefold()) and
                                  (not e["name"].startswith(".") or (part or "").startswith(".") or state["hidden"])],
                         part)
                elif part is None:  # (not a folder: its parent's, that its last part begins)
                    parent, part = os.path.split(t.rstrip("/"))
                    r.request({"op": "list_dir", "path": parent or "/"}, lambda rep: got(rep, parent or "/", part))
                else:
                    show(folder, [], part)
            r.request({"op": "list_dir", "path": t}, lambda rep: got(rep, t, None))
        entry.connect("changed", look)

        def listed(then):  # (a key's doing, once the folders for the path as typed are listed)
            if state["listed"] == asked[0]:
                return then()
            state["then"] = then

        def complete():  # (Tab: the one folder the path begins, else as much as all of them share; none, a bell)
            t = entry.get_text()
            done = folder_completion(t, state["part"], state["names"]) if full().startswith("/") else None
            if done is None:
                entry.error_bell()
            else:
                entry.set_text(done)
                entry.set_position(-1)

        def pick(step):  # (Up and Down: a folder in the list picked, the path still typed in)
            row = rows.get_selected_row()
            if row is not None:
                row = rows.get_row_at_index(max(row.get_index() + step, 0))
            elif step < 0:
                row = rows.get_last_child()
            else:  # (the first folder, past ..)
                first = rows.get_row_at_index(0)
                row = rows.get_row_at_index(1) if first is not None and first.up else first
                row = row or first
            if row is None:
                return
            rows.select_row(row)
            ok, box_ = row.compute_bounds(rows)
            adj = scroll.get_vadjustment()
            if ok and box_.get_y() < adj.get_value():
                adj.set_value(box_.get_y())
            elif ok and box_.get_y() + box_.get_height() > adj.get_value() + adj.get_page_size():
                adj.set_value(box_.get_y() + box_.get_height() - adj.get_page_size())

        def into():  # (the folder picked in the list, else the only one there)
            row = rows.get_selected_row()
            if row is None and len(state["names"]) == 1:
                row = rows.get_last_child()
            if row is None:
                return entry.error_bell()
            put(row.path)

        def hidden():
            state["hidden"] = not state["hidden"]
            look()

        def up():  # (from the folder listed: the one typed, else the one its last part is in)
            t = full().rstrip("/")
            if state["part"] is not None:
                t = os.path.dirname(t)
            if full().startswith("/") and t.rstrip("/"):
                put(os.path.dirname(t.rstrip("/")) or "/")
        keys = Gtk.EventControllerKey(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        keys.connect("key-pressed", lambda _c, keyval, _code, held: folder_keys(
            keyval, held, complete=lambda: listed(complete), pick=pick,
            picked=lambda: rows.get_selected_row() is not None, into=lambda: listed(into), up=up, home=lambda: put(home), hidden=hidden))
        entry.add_controller(keys)
        look()
        dlg = Adw.AlertDialog(heading=wording.say("sidebar.open_folder_on", host=remote_name(r)), extra_child=box,
                              default_response="open", close_response="cancel")
        if hasattr(dlg, "set_prefer_wide_layout"):  # (libadwaita 1.6: room for a folder's whole path)
            dlg.set_prefer_wide_layout(True)
        dlg.add_response("cancel", wording.say("common.cancel"))
        dlg.add_response("open", wording.say("common.open"))
        dlg.set_response_appearance("open", Adw.ResponseAppearance.SUGGESTED)
        def opened(_d, response):
            if response != "open":
                return
            folder = os.path.normpath(full()) if full().startswith("/") else full()
            if agent_draft:
                pending = getattr(self, "agent_draft", None)
                if pending is None or pending.get("host") is not r:
                    return
                pending["cwd"] = folder
                pending["host_key"] = host_key(r)
                save_settings(remote_folders={**(load_settings().get("remote_folders") or {}), r.key: folder})
                return
            self.new_session_on(r, folder)
        dlg.connect("response", opened)
        self.dialog = self.folder_dialog = dlg
        self.folder_parts = (entry, rows)
        dlg.present(self)
        entry.grab_focus_without_selecting()
        entry.set_position(-1)

    def spawn_form(self, servers):
        """Meta's spawn_agent form's fields and what they do: the host (servers: those to pick from; None, this
        machine's host process, started as it's needed), what runs on it (the models it offers: its own, or the top
        bar's), the folder (the one last used on that host, else its home; empty: its home, ~), the group and the
        prompt; the effort and mode the top bar has. Started, it's opened (remote_started)."""
        grid = Gtk.Grid(row_spacing=8, column_spacing=12, width_request=420)
        rows = []

        def field(label, widget, top=False):
            name = Gtk.Label(label=label, xalign=1, valign=Gtk.Align.START if top else Gtk.Align.CENTER)
            name.add_css_class("dim-label")
            widget.set_hexpand(True)
            grid.attach(name, 0, len(rows), 1, 1)
            grid.attach(widget, 1, len(rows), 1, 1)
            rows.append(widget)
        named = lambda r: THIS_MACHINE if r is None or host_key(r) == HERE_HOST else \
            wording.say("new_session.host_named", name=remote_name(r), host=r.host)  # noqa: E731
        def offered(r):
            host = r or local_host()
            listed = host.info.get("models", []) if host is not None else []
            return [(m["value"], providerslib.model_name(m["value"], listed), providerslib.model_slug(m["value"], listed))
                    for m in listed if m["value"] != "codex/default"] or [(v, n, v) for v, n in MODELS]
        servers_dd = Gtk.DropDown.new_from_strings([named(r) for r in servers])
        field(wording.say("new_session.host"), servers_dd)
        server = lambda: servers[servers_dd.get_selected()]  # noqa: E731
        agent_dd = Gtk.DropDown.new_from_strings([label for _value, label, _slug in offered(servers[0])])
        field(wording.say("common.model"), agent_dd)
        def slug_tip(*_):  # (the model's slug, on hover only)
            listed = offered(server())
            at = agent_dd.get_selected()
            agent_dd.set_tooltip_text(listed[at][2] if at < len(listed) else None)
        agent_dd.connect("notify::selected", slug_tip)
        slug_tip()
        last = load_settings().get("remote_folders") or {}
        place = lambda r: HERE_HOST if r is None or host_key(r) == HERE_HOST else r.key  # noqa: E731
        home = lambda r: self.cwd if place(r) == HERE_HOST else r.info.get("home")  # noqa: E731
        where = Gtk.Entry(text=last.get(place(servers[0])) or home(servers[0]) or "~")
        field(wording.say("common.folder"), where)
        group_entry = Gtk.Entry(text=(servers[0].info.get("group") if servers[0] is not None else None) or "")
        field(wording.say("new_session.group"), group_entry)
        prompt = Gtk.TextView(wrap_mode=Gtk.WrapMode.WORD_CHAR, accepts_tab=False, top_margin=6, bottom_margin=6,
                              left_margin=8, right_margin=8)
        frame = Gtk.ScrolledWindow(child=prompt, min_content_height=96, hscrollbar_policy=Gtk.PolicyType.NEVER)
        frame.add_css_class("card")
        field(wording.say("common.prompt"), frame, top=True)
        effort = lambda: (self.local_effort if model_program(self.model) == "pi" else self.effort) \
            if self.effort_dd.get_sensitive() else None  # noqa: E731  (the top bar's as it's started)
        runs = " · ".join(x for x in (self.effort_dd.label() if effort() else "", self.mode_dd.label()) if x)

        def picked_server(*_):  # (another server: the folder last used on it, else its home; what it runs)
            r = server()
            where.set_text((load_settings().get("remote_folders") or {}).get(place(r)) or home(r) or "~")
            agent_dd.set_model(Gtk.StringList.new([label for _value, label, _slug in offered(r)]))
        servers_dd.connect("notify::selected", picked_server)

        def check():
            if agent_dd.get_selected_item() is None:
                return f"{named(server())} offers nothing to run"
            return None

        def submit():
            if (problem := check()) is not None:
                raise ValueError(problem)
            buf = prompt.get_buffer()
            r = server()
            model = offered(r)[agent_dd.get_selected()][0]
            params = {"op": "start", "prompt": buf.get_text(buf.get_start_iter(), buf.get_end_iter(), True).strip(),
                      "cwd": where.get_text().strip() or "~", "model": model, "effort": effort(),
                      "mode": "default" if model_program(model) == "codex" else self.mode,
                      "group": group_entry.get_text().strip() or None}
            save_settings(remote_folders={**(load_settings().get("remote_folders") or {}), place(r): params["cwd"]})
            start = lambda r: r.request(params, lambda reply: self.remote_started(r, reply))  # noqa: E731
            if r is None:
                self.local_server(start)
            else:
                start(r)
            return f"starting it on {named(r)}"
        fields = [("host", "the host it runs on", servers_dd), ("agent", "what runs it: one of the host's", agent_dd),
                  ("folder", "the folder it starts in, on that host", where), ("group", "its group (or empty)", group_entry),
                  ("prompt", "what it's asked first", prompt)]
        return metalook.Form(wording.say("new_session.start_chat"), grid, fields, check, submit,
                             verb=wording.say("new_session.start"), body=f"With the top bar's {runs}" if runs else "")

    def group_form(self):
        """New Group's field and what it does, as the sidebar asks for one (ask_group_name), for Meta's new_group
        form."""
        entry = Gtk.Entry(activates_default=True, placeholder_text=wording.say("meta_app.its_name"))
        name = lambda: " ".join(entry.get_text().split())  # noqa: E731

        def known():  # (the sidebar's, once the window has one: a form's drawn as the side panel is made, first)
            if (sidebar := getattr(self, "sidebar", None)) is not None:
                return {k for k, *_ in sidebar.known_groups()}
            return {*made_groups(), *chat_groups().values()} - {""}

        def check():
            if not name():
                return wording.say("new_session.group_needs_name")
            if name() in known():
                return wording.say("new_session.group_exists", name=name())
            return None

        def submit():
            if (problem := check()) is not None:
                raise ValueError(problem)
            self.sidebar.make_group(name())
            return f"made group {name()}"
        return metalook.Form(wording.say("new_session.new_group"), entry, [("name", "the group's name", entry)], check,
                         submit, verb=wording.say("common.create"), body=wording.say("new_session.group_body"))

    def check_host_version(self):
        """This Mac's host process on other code than Baude (an update one has picked up and the other hasn't, or
        another checkout's): looked at (host_apart), and said in every window's banner once it's lasted, with the
        restart that puts them on the same code."""
        if (app := self.get_application()) is not None:
            host_apart(app).look(local_host())

    def host_apart_said(self):
        """(apart, title, button label) for the banner, or None (meshui.HostApart.now)."""
        app = self.get_application()
        if app is None or not _HOST_APART:
            return None
        return _HOST_APART[0].now(local_host(), "Baude", app.updater is not None and bool(app.updater.ready))

    def act_host_apart(self):
        if (said := self.host_apart_said()) is not None:
            app = self.get_application()
            _HOST_APART[0].act(said[0], app.restart, lambda then=None: self.restart_host(then=then))

    def restart_host(self, then=None, now=False):
        """This Mac's host process stopped and started again (a newer one, after an update): kept by it as its restart
        (restart free) till nothing it runs blocks it (meshui.restart_dialog says what), as stopping it would stop
        that; now: at once, those stopped. Every head toasts it pending (meshui.RestartToasts). A
        turn that's only the model writing is cut short, said so (cut), and carried on with Continue. Its claudes
        stop, their transcripts kept, and each of its sessions resumes as it's next written to (the windows on them
        reattach as it's back). then: what's done once it's gone, in place of waiting for it back (Baude restarted
        too: the new Baude reaches it). One on older code is asked as it was then (meshui.ask_restart)."""
        r = local_host()
        if r is None:  # (none running: started, as the restart would)
            if then is not None:
                return then()
            return self.local_server(lambda _r: toast(self.sidebar, wording.say("hosts.daemon_restarted")), quiet=True)
        meshui.ask_restart(r, now, lambda text: toast(self.sidebar, text),
                           lambda grace: self.wait_host_gone(r, then, grace))

    def wait_host_gone(self, r, then=None, grace=5):
        """r (This Mac's host process) restarting: once it's gone, then(), or it back (local_server), said; given up
        on if, grace seconds on, its restart's dropped and it's still there. One wait at a time."""
        r.restart_until = max(getattr(r, "restart_until", 0), time.monotonic() + grace)
        if getattr(r, "restart_waited", False):
            return
        r.restart_waited = True

        def gone():  # (the old one gone: the new one, as it started itself, reached as any is: local_server)
            if r.state == "alive" and (r.info.get("restart") or time.monotonic() < r.restart_until):
                return True
            r.restart_waited = False
            if r.state == "alive":
                return False
            if then is not None:
                then()
                return False
            self.local_server(lambda _r: toast(self.sidebar, wording.say("hosts.daemon_restarted")), quiet=True)
            return False
        GLib.timeout_add(250, gone)

    def show_restart_blockers(self, key=None):
        """Details on a pending restart's toast (key: its host's): what that daemon's restart waits for
        (meshui.restart_dialog), the restart held meanwhile; See Thread on one shows it (see_blocker), the toast back
        saying it's paused (RestartToasts.hold)."""
        r = next((r for r in network().alive() if r.key == key), None) if key is not None else local_host()
        if r is None or not r.info.get("restart"):
            return

        def ask(now):
            if r.mine:
                return self.restart_host(now=now)
            meshui.ask_restart(r, now, lambda text: toast(self.sidebar, text))
        meshui.restart_dialog(r, self, ask, lambda b: self.see_blocker(r, b),
                              lambda: self.sidebar.restart_toasts.hold(r.key))

    def see_blocker(self, r, b):
        """What r's restart waits for, shown (See Thread): a chat, opened (an agent run's: the chat on its host it's
        for); a task's run, its Bot's chat opened on its Tasks page, at that run; a terminal, ☰ → Terminal on it."""
        if b.get("kind") == "terminal":
            return self.terminal.show(r.where, remote_name(r), b["terminal"])
        sid = b.get("session")
        on = next((x for x in network().remotes() if x.info.get("id") == b["host"]), None) if b.get("host") else r
        on = on if on is not None and sid in on.sessions else network().find(sid)
        if on is None:
            return
        self.open_mesh_chat({**on.sessions[sid], "server": on})
        if b.get("kind") != "task" or not b.get("run"):
            return
        tasks, end = self.panel.tasks, time.monotonic() + 10

        def at_run():  # (once the chat's open, its Tasks page reading its Bot's: the run)
            if tasks.sid != sid:
                return time.monotonic() < end
            self.show_panel(True, "tasks")
            if b.get("task"):
                tasks.open_task(b["task"])
            tasks.open_run({"id": b["run"], "name": b.get("name"), "status": "running"})
            return False
        GLib.timeout_add(100, at_run)

    def local_server(self, then, wait_s=20, quiet=False):
        """This machine's host process (local_host), which runs every chat of Baude's: then(it), on the main loop, once
        it's there. The one that's there, else one started (baudelib.hosts.start_here: baude_headless.py, in a process
        of its own that goes on after Baude does, its output in its state folder's host.log; one running whose socket's
        gone, told to listen again). Waited for once, for every window that wants it. quiet: nothing said of it."""
        net = network()
        if (r := local_host()) is not None:
            then(r)
            return
        if _LOCAL_SERVER["wanted"] is not None:
            _LOCAL_SERVER["wanted"].append(then)
            return
        # (as the command-line heads start it: one that's running but lost its socket nudged)
        threading.Thread(target=baudelib.hosts.start_here, daemon=True, name="start-host").start()
        if not quiet:
            toast(self.sidebar, f"Starting {THIS_MACHINE}'s host process…")
        _LOCAL_SERVER["wanted"] = [then]
        end = time.monotonic() + wait_s

        def look():
            net.here()  # (its socket's there as it binds: no need to wait for the next look)
            net.look()
            r = local_host()
            if r is None and time.monotonic() < end:
                return True
            wanted, _LOCAL_SERVER["wanted"] = _LOCAL_SERVER["wanted"], None
            if r is None and (pid := baudelib.hosts.wedged_pid()) is not None:  # (there, not answering: ended and
                self.set_host_error(wording.say("hosts.wedged", host=THIS_MACHINE, pid=pid), global_=True,  # started
                                    action=(wording.say("hosts.restart_wedged"), lambda: self.restart_wedged(pid)))
            elif r is None:
                self.set_host_error(f"{THIS_MACHINE}'s host process didn't answer: "
                                    f"{pretty_path(baudelib.hosts.log_path())} may say why", global_=True)
            else:
                self.set_host_error(None)
            for fn in wanted:
                r is not None and fn(r)
            return False
        GLib.timeout_add(250, look)

    def new_session_on(self, r, folder=None, keep=True):
        """New session, on another host (r, picked beside it), a folder's + there, Open folder… there or /new in a chat
        there: a blank chat there, opened to be written in, in folder (kept as the one last used there, unless not
        keep), else the folder last used there (else its home), on the top bar's model if it's Claude's (else the
        host's own); listed once it's written in, as a new chat here is."""
        self.cancel_agent_draft()
        self.show_chat()  # (as it's asked for, from the Feedback tab or a file's code: not once it's started)
        group = self.sidebar.new_group(host_key(r))
        model = self.model if self.model and model_program(self.model) == "claude" else None
        if folder and keep:
            save_settings(remote_folders={**(load_settings().get("remote_folders") or {}), r.key: folder})
        r.request({"op": "start", "prompt": "", "cwd": folder or (load_settings().get("remote_folders") or {}).get(r.key) or "~",
                   "model": model, "effort": self.effort if model else None, "mode": "auto", "group": group,
                   **self.fast_param(), "draft": True, **({"env": claudelib.claude_env()} if r.mine else {})},
                  lambda reply: self.remote_started(r, reply))

    def remote_new_conversation(self, model):
        """Another kind of model picked in a network session (Claude's to Apple's, say): as in a chat here, a new
        conversation, but on the same server, in the same folder and group, opened to be written in."""
        r, listed, was = self.remote, self.remote.sessions.get(self.session_id) or {}, self.session_id
        effort = self.local_effort if model_program(model) == "pi" else self.effort
        mode = "default" if "codex" in (model_program(model), model_program(self.model)) else self.mode
        r.request({"op": "start", "prompt": "", "cwd": listed.get("cwd") or "~", "model": model, "effort": effort,
                   "mode": mode, "group": listed.get("group"), "draft": True,
                   **({"env": claudelib.claude_env()} if r.mine else {})},
                  lambda reply: self.remote_started(r, reply, carry_from=was))

    def remote_rotate_to(self, model):
        """Another kind of model picked in a Bot: its conversation rotated on its host (archived as a past thread, if
        anything's been said) and the Bot carried on afresh on that model, shown as its host lists it then."""
        r, sid = self.remote, self.session_id
        effort = self.local_effort if model_program(model) == "pi" else self.effort
        self.rotating = True  # (its host's listing of it not shown till its reply: done opens it)
        self.composer_box.gate("rotating", True)  # (nothing sent till its new conversation is open)

        def done(reply):
            self.rotating = False
            self.composer_box.gate("rotating", False)
            if reply.get("op") != "rotated":
                self.set_host_error(wording.say("trash.host_refused", host=remote_name(r), op="rotate",
                                                why=baudelib.wire.said(reply)))
                return
            for listed in (reply.get("session"), reply.get("thread")):
                if isinstance(listed, dict) and baudelib.wire.is_id(listed.get("id") or ""):
                    r.forget_mirror(listed["id"])
                    r.sessions[listed["id"]] = listed
            here = self.remote is r and self.session_id == sid and isinstance(reply.get("session"), dict)
            if here:
                self.shown_rotated = reply["session"].get("rotated")  # (opened here, not again by on_network)
            r.network.changed()
            if here:
                self.open_remote(remote_info({**reply["session"], "server": r}))
                self.note(wording.say("chat_header.model_note_new", name=self.model_said(model)))
        r.request({"op": "rotate", "session": sid, "model": model, **({"effort": effort} if effort else {})}, done)

    def remote_started(self, r, reply, carry_from=None, carry=False):
        """A server started a session asked for here: its group listed, and it opened (another host's isn't listed till
        that host's picked beside New session: Meta's button:host). carry_from: the chat whose box it opens with, if
        that's still the one open (a new conversation for another kind of model: open_remote); carry: keep the box
        from an unsaved child draft (session_id None)."""
        if reply.get("op") != "started":
            self.set_host_error(wording.say("new_session.host_refused", host=remote_name(r),
                                            why=baudelib.wire.said(reply)), global_=True)
            return
        self.carry_box = (reply["session"]["id"], carry_from) if (carry_from or carry) else None
        r.sessions[reply["session"]["id"]] = reply["session"]  # (listed before the server next says what it has)
        sb, info = self.sidebar, remote_info({**reply["session"], "server": r})
        groups, group = sb.group_filter(), chat_group(info)  # (and its group, if ⋮ leaves it out)
        sb.filtered(sidebar_groups=sorted(groups | {group}) if groups is not None else None)
        self.open_remote_soon(info)

    def open_remote_link(self, uri):
        """A link in a network session to a file on its server, not this machine: fetched from it (shown in a Code tab
        if text, or prompted to download across the mesh if binary/large). False for web URLs or local sessions."""
        r = self.remote
        if r is None or baudelib.client.is_here(r.info):
            return False
        import codeview
        home = r.info.get("home") or "/"
        cwd = (r.sessions.get(self.session_id) or {}).get("cwd") or home
        hit = codeview.resolve_remote_uri(uri, cwd, home)
        if hit is None:
            return False
        self.show_remote_file(r, hit[0], hit[1], session=self.session_id)
        return True

    def show_remote_file(self, r, path, line=None, session=None):
        """A file on r's host, fetched from it (read_file): text shown in a tab (with Download), binary/large downloaded."""
        import codeview
        codeview.open_remote_file(self, r, path, line, session=session or self.session_id, host_label=remote_name(r))

    def show_sessions(self):
        self.sidebar_slide.set_shown(True)
        self.sidebar.focus_search()

    def resume_session(self, info):
        self.agent_draft = None
        self.agent_starting = False
        self.agent_start_attempt = None
        self.composer_box.gate("agent-starting", False)
        pending = getattr(self, "agent_send_pending", None)
        if pending is not None and pending[0] != info.get("id"):
            self.agent_send_pending = None
        if info.get("remote") is not None:
            return self.open_remote(info)
        self.draft_group = ""  # (a new chat's group: not another's)
        self.remember_own_writes()  # before the view switches to the other session
        if self.busy and self.proc is not None:
            self.detach_proc()  # (the turn goes on: detach_proc; a host's chat's let go of, before it's not this one)
        self.remote, self.desktop_chat = None, bool(info.get("desktop")) or is_desktop(info.get("id"))
        MarkdownView.remote = None
        MarkdownView.base_dir = self.run_cwd  # (not a network session's folder, whatever's set below)
        cwd = info.get("cwd")
        self.clear_transcript()
        self.switching_chat = True  # (its own switches come below: not the chat before's, in its folder)
        self.gone_tree = None
        if cwd and os.path.isdir(cwd):  # (where it was recorded, a worktree too: --resume finds it in that folder's
            self.set_cwd(cwd)           # project, so claude runs there; the window's folder is its repository's)
        elif cwd:
            if (folder := main_folder(cwd)[0]) != cwd and os.path.isdir(folder):
                self.set_cwd(folder)  # (a worktree that's gone: its repository, till it's made again)
            if worktreelib.restorable(cwd):  # (removed, as Claude Desktop does as it archives a chat: made again from
                self.gone_tree = (info["id"], cwd, info.get("path"))  # its branch as it's written in, as Desktop does)
                self.note(wording.say("chat_notes.worktree_removed",
                                      name=os.path.basename(main_folder(cwd)[1] or cwd)))
            else:
                self.note(f"{pretty_path(cwd)} no longer exists; resuming in {self.short_cwd()}")
        self.reset_stream_state()
        self.session_id = info["id"]  # (before the history: Signal files its replies under it)
        self.seen_chat()
        self.apply_chat_model(info)  # (the model it was on, not the chat before's)
        self.signal_pending, self.switching_chat = None, False
        tree = main_folder(self.run_cwd)[1]  # (the checkout it works in, before Signal starts: from what it did, else
        self.ref_checkout = chat_checkout(self.cwd, info["path"]) or (tree if tree and os.path.isdir(tree) else None)  # the worktree it runs in)
        self.apply_chat_signal()  # (this chat's own switches)
        self.follow_checkout(info["path"])
        self.view_session(info["path"])
        if info.get("title"):
            self.show_title(info["title"])
        self.default_mode()
        if (left := self.take_background(info["id"])) is not None:  # (left mid-turn, still at it: its own claude again)
            self.attach_proc(left)
        else:
            self.restart_proc(resume=True)  # a fresh helper: resume_pending keeps --resume off
        self.take_draft()
        self.apply_read_only()
        self.sidebar.fill()
        self.focus_composer()

    def view_session(self, path):
        """Show a saved session read-only and follow it as it grows (it may be running elsewhere)."""
        try:
            st = os.stat(path)
        except OSError:
            st = None
        live = st is not None and time.time() - st.st_mtime < LIVE_SECONDS
        self.total_cost = session_cost(path)  # (claude's, as it last exited)
        self.update_status()
        self.load_history(path, live=live)
        self.resume_pending, self.view_path = True, path
        self.tail.start(path, self.history.loaded_end)
        self.tail.read()
        if st is not None and st.st_mtime <= self.own_mtimes.get(path, -1) + 1:
            self.tail.last_written, self.tail.turn_open = 0.0, False  # baude's own writes, not another program's
        self.update_banner()
        self.follow_checkout(path)

    def recorded_cost(self, session_id):
        """What the session's transcript says claude had spent on it when it last exited (its last cost-state), which a
        claude --resume'd on it counts on from; 0 for none."""
        info = cached_session_info(path) if session_id and (path := session_file(session_id)) else None
        return (info or {}).get("cost") or 0.0

    def remember_own_writes(self):
        """Note how baude's own claude left the session it ran, so coming back to it isn't
        mistaken for another program having just written it."""
        if self.resume_pending or not self.session_id:
            return
        if (info := find_session(self.session_id)) is not None:
            try:
                self.own_mtimes[info["path"]] = os.stat(info["path"]).st_mtime
            except OSError:
                pass

    def drop(self, running):
        """A host's session's connection dropped (on_exit's "lost"): "Connection to <host> dropped…" in the banner, its
        send button off, till it's attached again (start_remote_proc, tried every 10 s or so); its host off the network
        meanwhile: the banner says that instead. running: its claude was running (written in from here), so if it's
        gone by then, the next message resumes it, and says so."""
        self.drop_running, self.drop_session = running, self.session_id
        if self.drop_timer is None:
            self.drop_timer = GLib.timeout_add_seconds(2, self.watch_drop)

    def watch_drop(self):
        if getattr(self, "let_go_done", False):  # (the window's gone)
            self.drop_timer = None
            return False
        if self.drop_running is None or self.remote is None or self.drop_session != self.session_id:
            self.drop_running = self.drop_session = self.drop_timer = None
            self.update_banner()
            return False
        if self.proc is None and self.resume_pending and self.remote.state == "alive" and \
                self.missing_session != self.session_id and getattr(self, "remote_attaching", None) is None and \
                time.monotonic() - getattr(self, "remote_tried", 0.0) > 10:  # (a try waits seconds for its host, as
            # on_network's: on a thread)
            self.start_remote_proc(async_=True)
        return True

    def show_retry(self, msg):
        """claude retrying the model's API (its api_retry: the provider overloaded or failing, or not answering): said in
        the banner, an ellipsis going, till what it says next comes, or the turn's over (msg None)."""
        if msg is None and self.retrying is None:
            return
        self.retrying = msg
        self.update_banner()

    def set_host_error(self, text, *, global_=False, gate=False, action=None):
        """Show a daemon or host error in the top chat banner instead of appending a note at the bottom of the chat.
        action: (its button's label, what it does), if there's something to do about it."""
        self.host_error = (None if global_ else self.session_id, text, gate, action) if text else None
        self.update_banner()

    def restart_wedged(self, pid):
        """This machine's host process, there but not answering (hosts.wedged_pid): ended and another started, off
        the main loop; the chat reached again once it's there (local_server)."""
        self.set_host_error(f"Restarting {THIS_MACHINE}'s host process…", global_=True)

        def run():
            baudelib.hosts.restart_wedged(pid)
            GLib.idle_add(lambda: self.get_root() is not None and  # (the window still there)
                          self.local_server(lambda _r: self.set_host_error(None), quiet=True) and False)
        threading.Thread(target=run, daemon=True, name="restart-host").start()

    def banner_text(self, kind):
        """What the banner says (update_banner's kind), as markup: one waiting something out with its ellipsis."""
        if kind == "apart":
            text = (self.host_apart_said() or (None, ""))[1]
        elif kind in ("gone", "drop") and (said := stopping_said(self.remote)) is not None:
            text = said
        elif kind == "gone":
            name = "daemon" if self.remote.mine else remote_name(self.remote)  # (this machine's: over its socket,
            # not the network)
            text = wording.say("hosts.down", host=name) if self.remote.state == "dead" else \
                "Looking for daemon…" if self.remote.mine else wording.say("hosts.looking", host=name)
        elif kind == "host_err":
            text = self.host_error[1]
        elif kind == "live":
            text = wording.say("chat_banner.active_elsewhere")
        elif kind == "disabled":
            name = (self.chat_account_info() or {}).get("name") or wording.say("subscriptions.cli_default")
            spent = self.subscription_exhausted()
            if spent is None:
                text = wording.say("subscriptions.disabled_chat", name=name)
            else:
                import subscriptionparts
                resets = subscriptionparts.resets_in(spent[0])
                text = wording.say("subscriptions.exhausted_chat", name=name, resets=resets) if resets else \
                    wording.say("subscriptions.exhausted_chat_open", name=name)
        elif kind == "missing":  # (its host there, but with no such session: session_missing)
            name = "Daemon" if self.remote.mine else remote_name(self.remote)
            text = wording.say("chat_banner.missing_because", name=name, reason=self.missing_reason) \
                if self.missing_reason else wording.say("chat_banner.missing", name=name)
        elif kind == "drop":
            text = f"Connection to {'daemon' if self.remote.mine else remote_name(self.remote)} dropped"
        else:
            m = self.retrying or {}
            what = wording.say("chat_banner.api_status", status=m["error_status"]) if m.get("error_status") else \
                wording.say("chat_banner.api_silent")
            text = wording.say("chat_banner.retrying_attempt", what=what, attempt=m["attempt"], max=m["max_retries"]) \
                if m.get("attempt") and m.get("max_retries") else wording.say("chat_banner.retrying", what=what)
        if kind not in ("drop", "retry"):
            return GLib.markup_escape_text(text)
        n = self.banner_dots or 1
        return GLib.markup_escape_text(text) + "." * n + f'<span alpha="1">{"." * (3 - n)}</span>'

    def tick_banner(self):
        if self.banner_kind not in ("drop", "retry") or getattr(self, "let_go_done", False):
            self.banner_timer = None
            return False
        self.banner_dots = self.banner_dots % 3 + 1
        self.banner.set_title(self.banner_text(self.banner_kind))
        return True

    def update_banner(self):
        """What's in the way of this chat from outside it, said in the banner till it's gone. Another program (not Baude:
        live_elsewhere) has the session: no text box (show_composer), as two writers would interleave two
        conversations in one transcript. Its host isn't there, or its connection's dropped (drop): its send button off
        (Composer.gate), as there's no one to send to. The subscription it runs on disabled on its host: its send
        button off too, till it's enabled or another's picked. claude's retrying the model's API (show_retry). Those waited out
        here (dropped, retrying) with an ellipsis going."""
        live = self.live_elsewhere()
        gone = self.remote is not None and (self.resume_pending and self.remote.state != "alive" or
                                            stopping_said(self.remote) is not None)  # (stopping: as good as gone)
        dropped = self.drop_running is not None and self.remote is not None and self.drop_session == self.session_id
        missing = self.remote is not None and self.proc is None and self.missing_session == self.session_id
        apart = self.host_apart_said()  # (this Mac's host process on other code: said when nothing of the chat's is)
        off = self.subscription_off()
        spent = self.subscription_exhausted()
        program = model_program(self.model)
        account_id = (self.chat_account_info() or {}).get("id") or ""
        shown_off = (self.remote, self.session_id, program, account_id)
        prev = getattr(self, "shown_subscription_off", None)
        self.shown_subscription_off = (shown_off, off)
        if prev is not None and prev[0] == shown_off and prev[1] != off:
            if self.remote is not None:
                self.refresh_host_accounts(self.remote, force=True)
            self.sync_providers()
        elif self.remote is not None and (prev is None or prev[0] != shown_off) and \
                program in ("claude", "codex", "antigravity") and not self.chat_account_gone():
            said = getattr(self.remote, "accounts_said", None)
            if said is not None:
                from baudelib import accounts as accountslib
                cached = accountslib.usage_key(program, account_id) in (said[2] if len(said) > 2 else set())
                if cached != off:
                    self.refresh_host_accounts(self.remote, force=True)
        raw_err = getattr(self, "host_error", None)
        host_err = raw_err if raw_err is not None and raw_err[0] in (self.session_id, None) else None
        kind = "gone" if gone else "missing" if missing else "host_err" if host_err else "live" if live else \
            "drop" if dropped else "disabled" if off or spent is not None else \
            "retry" if self.retrying is not None else \
            "apart" if apart is not None else None
        self.banner_kind = kind
        if kind is not None:
            self.banner.set_title(self.banner_text(kind))
        if kind in ("drop", "retry") and self.banner_timer is None:
            self.banner_timer = GLib.timeout_add(widgets.WorkingDots.STEP_MS, self.tick_banner)
        self.banner.set_button_label(wording.say("chat_banner.new_chat") if kind == "missing" else
                                     wording.say("subscriptions.title") if kind == "disabled" else
                                     apart[2] if kind == "apart" else
                                     host_err[3][0] if kind == "host_err" and host_err[3] else None)
        self.banner.set_revealed(kind is not None)
        if getattr(self, "exhausted_timer", None) is not None:
            GLib.source_remove(self.exhausted_timer)
            self.exhausted_timer = None
        if spent is not None and spent[0] is not None:  # (gone as its limit resets)
            def reset():
                self.exhausted_timer = None
                self.update_banner()
            self.exhausted_timer = GLib.timeout_add_seconds(max(1, int(min(spent[0] - time.time(), 3600)) + 1), reset)
        self.locked = live
        if hasattr(self, "composer_box"):
            self.composer_box.gate("network", dropped)
            self.composer_box.gate("host", gone or missing or bool(host_err and host_err[2] and self.proc is None))
            self.composer_box.gate("disabled", off and self.remote is None)  # (a host's chat, its subscription out:
            # what's sent's queued there, send_box; one this window runs itself has no queue to wait in)
        self.show_composer()

    def tail_lines(self, lines):
        """Draw what other programs appended to the viewed session."""
        if not (self.resume_pending and self.view_path):
            return
        items = history_items(lines, first=self.history.first if self.history is not None else None)
        if items:
            if self.history is not None:
                self.history.shown += len(items)
            self.render_history(items, final=False)
        self.update_banner()
        self.update_session_state()
        self.follow_checkout(self.view_path)

    def settle_kept_compaction(self):
        """A compaction kept going through a dropped connection (compact_kept), its turn over on its host now: what its
        transcript says of it drawn first (its marker finished: render_history), then ended if it didn't finish."""
        if not self.compact_kept:
            return
        if self.remote is not None and self.remote.state == "alive" and self.resume_pending and self.view_path:
            self.remote.sync(self.session_id, timeout=3, subagents=False)  # (once: on the main loop, as begin_resume)
            self.tail.read()
        self.compact_ended()

    def poll_tail(self):
        """Once a second: let 'live' and 'working' expire when the writes stop."""
        if self.compact_kept and self.proc is not None and self.session_state() not in ("working", "waiting"):
            self.settle_kept_compaction()  # (attached again, its turn's over there)
        if self.resume_pending and self.view_path:
            self.read_subagents()
            self.update_banner()
            self.update_session_state()
        return True

    def begin_resume(self, synced=False, attach_async=False):
        """The first message: stop viewing, start `claude --resume` on the session."""
        if self.remote is not None and self.remote.state == "alive" and self.view_path:
            # (a network session: what its server's written since it was last fetched, drawn now, not lost to the
            # live chat that takes over: the end of a turn answered while it was watched, say)
            if not synced:
                self.remote.sync(self.session_id, timeout=3, subagents=False)  # (on the main loop: only what's drawn)
            self.tail.read()
        self.resume_pending, self.view_path = False, None
        self.tail.stop()
        self.update_banner()
        reason = self.resume_reason[1] if self.resume_reason and self.resume_reason[0] == self.session_id else None
        left = self.take_background(self.session_id)  # (left mid-turn in a window, still at it)
        if left is None and reason:  # (its claude gone meanwhile: drop, on_exit; said even if it's running again)
            self.note(wording.say("chat_notes.resumed_from", reason=reason))
        elif left is None and self.resumed_note and not self.agent_running():  # (said only where its agent's started
            # again: one still running, at a turn or between them, is attached to, not resumed)
            self.note(wording.say("chat_notes.resumed"))
        self.resumed_note, self.resume_reason = False, None
        if left is not None:
            self.attach_proc(left)
            return
        self.restart_proc(resume=True, remote_async=attach_async)

    def agent_running(self):
        """Is a network session's agent running on its host (listed working, waiting or idle, not stopped)?"""
        listed = (self.remote.sessions.get(self.session_id) or {}) if self.remote is not None else {}
        return listed.get("state") not in (None, "stopped")

    def h_result(self, msg):
        self.compact_ended()
        if self.send_after_result is not None:  # (the turn a revert stopped, ended: what's in the box sent, after this)
            GLib.idle_add(self.send_reverted)
        GLib.idle_add(lambda: self.follow_checkout() and False)  # (the turn may have moved into a worktree)
        if self.proc is not None:
            self.proc.asks.clear()  # (the turn's over: what it asked and wasn't answered can't be now)
        if self.proc is not None and not hasattr(self.proc, "cost_seen"):  # (what --resume counted on from, read now,
            self.proc.cost_seen = self.recorded_cost(getattr(self.proc, "resumed", None))  # not as it started: the
        self.total_cost += spent_since(self.proc, msg)  # claude before writes its cost-state as it exits, after that)
        self.blocks.clear()
        cut = self.cut_short()
        u = msg.get("usage", {})
        tok = (u.get("input_tokens", 0) + u.get("cache_read_input_tokens", 0)
               + u.get("cache_creation_input_tokens", 0))
        said, self.said_last = getattr(self, "said_last", None), None
        stop_asked = getattr(self.proc, "stop_asked", False)
        if self.proc is not None:
            self.proc.stop_asked = False
        if msg.get("is_error") and stop_asked and ended_by_stop(msg):
            if stop_asked is True and self.send_after_result is None and not cut:  # (said already, stop_stuck; one
                self.note(wording.say("chat_notes.interrupted"))  # a revert stopped: gone from the chat; a call it
                # stopped: its card says so)
        elif msg.get("is_error"):
            shown = msg.get("result")
            if (gone := msg.get("gone")) and self.remote is not None and not self.remote.mine:  # (no /cd there)
                shown = f"{gone.get('why')}: start a new chat " + (f"in {gone['folder']} " if gone.get("folder") else "") \
                    + f"on {remote_name(self.remote)} to carry on"
            if (msg.get("result") or "").strip().removeprefix("⚠").strip() != said and self.login_ask(msg) is None:
                self.note(wording.say("chat_notes.turn_error", why=str(shown or msg.get("subtype"))))
            if meta.OVERFLOW_RE.search(msg.get("result") or ""):
                self.outgrown = True
            if (why := self.login_ask(msg)) is not None and not getattr(self, "login_asked", False):
                self.login_prompt(why)
        self.end_turn()
        self.tell_desktop(self.session_id, turn_said(msg), turn={"uuid": msg.get("uuid")})
        self.update_status(wording.say("status_bar.last_turn", turns=msg.get("num_turns", 0),
                                       seconds=f"{msg.get('duration_ms', 0) / 1000:.1f}", used=fmt_tokens(tok),
                                       written=fmt_tokens(u.get("output_tokens", 0))))

    def end_turn(self, proc=None):
        """A turn's over (its result; or stopped here, stop_stuck: proc, the claude it ran in): the chat not busy, and
        what waited for its end done."""
        proc = self.proc if proc is None else proc
        if any(not t.hosted for t in self.queued) and self.send_after_result is None and self.queue_upto is None:
            self.queue_upto = "all"  # (its host's queue its host sends: hostqueue)
        self.set_busy(False)
        self.login_asked, self.turn_sent = False, None  # (login_prompt's, send_text's: the next turn's own)
        self.keep_chat_model()
        if getattr(self, "restart_after_turn", False):  # (signed in while it ran: on the new sign-in now)
            self.restart_after_turn = False
            GLib.idle_add(lambda: self.restart_claude() and False)
        move, self.move_after_turn = getattr(self, "move_after_turn", None), None
        if move is not None and move[0] is proc:  # (a model or provider picked while it ran: that model now)
            GLib.idle_add(lambda: self.on_model_changed(move[1]) and False)
        self.refresh_context()
        self.sidebar.refresh()  # the session file just changed (first save, newer time)

    def cut_short(self):
        """A turn's over (stopped with Esc, say) and its calls still running never will be: interrupted, not spinning
        for ever. A background subagent's calls go on after the turn: left running. Whether any was."""
        cut = False
        for tid, card in list(self.tool_cards.items()):
            if card.state != "running":
                continue
            parent = self.tool_parent.get(tid)
            while parent is not None and not self.goes_on(parent):
                parent = self.tool_parent.get(parent)
            if parent is None:
                card.answered()  # (asked whether to allow it: nothing to answer now)
                card.set_state("interrupted")
                cut = True
        return cut

    def goes_on(self, tool_id):
        """Whether a subagent's call goes on after its turn: run in the background (its card says so, or, its card
        not running in the turn, a running task's is it), or not drawn here, so not known to have stopped."""
        card = self.tool_cards.get(tool_id)
        if card is None or card.state == "background":
            return True
        return card.state != "running" and any(
            t.get("tool_use_id") == tool_id and t.get("status") == "running" for t in self.tasks.values())

    def h_control_response(self, msg):
        r = msg.get("response", {})
        callback, refused = self.pending.pop(r.get("request_id"), (None, None))
        if r.get("request_id") == self.proc.init_rid and r.get("subtype") == "success":
            trace("claude ready")  # (its commands, models and modes are known)
            resp = r.get("response") or {}
            self.completer.set_commands(resp.get("commands") or [])
            self.sync_models(resp.get("models"))
            self.sync_mode(resp.get("current_permission_mode"))
            self.refresh_effort()
            self.refresh_context()
        elif callback and r.get("subtype") == "success":
            callback(r.get("response") or {})
        elif r.get("subtype") == "error" and refused:
            refused(r.get("error") or "")
        elif r.get("subtype") == "error" and not callback:
            self.note(wording.say("chat_notes.control_error", why=str(r.get("error"))))

    def h_control_request(self, msg):
        rid, req = msg["request_id"], msg.get("request", {})
        if req.get("subtype") != "can_use_tool":
            self.proc.send({"type": "control_response", "response": {
                "subtype": "error", "request_id": rid, "error": f"baude: unsupported {req.get('subtype')}"}})
            return
        name, inp = req.get("tool_name"), req.get("input", {})
        if name in self.allowed_in(self.session_id) and name != "AskUserQuestion" and model_program(self.model) == "claude":  # (a model on this Mac: always asked)
            self.proc.asks.pop(rid, None)  # (one held while its chat was left: answered now)
            self.proc.respond(rid, {"behavior": "allow", "updatedInput": inp})
            return
        self.proc.asks[rid] = msg  # (asked again here if the chat's left and opened again before it's answered)
        self.permission_card(rid, name, inp, req.get("tool_use_id"))
        self.tell_desktop(self.session_id, wording.say("asks.has_question_for_you", name="Claude")
                          if name == "AskUserQuestion"
                          else wording.say("asks.allow_tool", tool=toolnames.permission_title(name, inp)
                                           or wording.say("asks.a_tool")))

    def sign_in(self, args=(), ask=None, login=None):
        """/login (or a turn that failed for want of it: ask, its error; a host's chat's sign-in as its host has it:
        login): claude auth login on the machine the chat runs on, as a card (LoginCard): Baude's own chat's here; a
        host's chat's by that host process, for the chat, so its host has the card's state for every head. One card a
        chat: what its host says of its sign-in after is said in that card (h_login)."""
        elsewhere = self.remote is not None and not self.remote.local
        account = self.chat_account_info()  # (a chat under a Claude account: that account signed in to there instead)
        kept = self.host_keeps_login()
        card = LoginCard(self, args, where=self.remote.where if kept or elsewhere else None,
                         host=remote_name(self.remote) if elsewhere else None, ask=ask, login=login,
                         session=self.session_id if kept else None,
                         retry=getattr(self, "turn_sent", None) if ask is not None or login is not None else None,
                         account=account if (account or {}).get("kind") in ("token", "folder") else None,
                         account_where=self.remote.where if self.remote is not None else {"via": "local"})
        was = getattr(self, "login_card", None)  # (the chat's card before: this one in its place)
        if was is not None and was.get_parent() is not None and was.chat == card.chat and was.proc is None:
            self.leave_login_card(was)
        self.login_card = card
        self.add(card)
        self.stick_bottom = True
        return card

    def host_keeps_login(self):
        """Whether the open chat's sign-in is its host's to keep (a host's chat, its host one that keeps it: attach's
        answer says so); else the card's this head's own, as an older host's heads had it."""
        return self.remote is not None and getattr(self.proc, "keeps_login", True)

    def h_login(self, msg):
        """A host's chat's sign-in, as its host has it (login_state, or attach's answer): said in the chat's sign-in
        card, the same on every head; a card made if there's none, in place of the failed turn's error line. Another
        turn that failed for want of it: the card moved to that turn."""
        login, card = msg.get("login"), getattr(self, "login_card", None)
        if card is not None and card.get_root() is self and card.chat == (self.remote, self.session_id):
            if (login or {}).get("state") == "needed" and login.get("turn") != (card.login or {}).get("turn") and \
                    card.get_parent() is not None:
                why = self.drop_login_line() or getattr(self, "login_why", None)
                self.move_login_card(card)
                card.stands_for = why
                self.stick_bottom = True
                card.retry, card.resent = getattr(self, "turn_sent", None) or card.retry, False
            card.show(login)
            if card.gone:  # (another head's sign-in, with nothing to sign in for, cancelled: nothing to say)
                self.login_card = None
            return
        if login is None:
            return
        why = self.drop_login_line() or (getattr(self, "login_why", None) if login.get("state") == "needed" else None)
        self.login_asked = True
        card = self.sign_in(login=login)
        card.from_host, card.stands_for = True, why

    def move_login_card(self, card):
        """The chat's sign-in card moved to the end, for a later turn that failed for want of signing in: the error it
        stood in for at the turn before drawn there again, as a head opening the chat later draws it."""
        self.leave_login_card(card)
        self.add(card)

    def leave_login_card(self, card):
        """A sign-in card taken out of the chat: the error it stood in for drawn where it was."""
        if (parent := card.get_parent()) is not None:
            if getattr(card, "stands_for", None):
                parent.insert_child_after(api_error_label(card.stands_for), card)
            parent.remove(card)

    def drop_login_line(self):
        """The last turn's error, drawn from history, when it's one signing in again would fix (claude's line for it,
        or its words drawn as a reply): its sign-in card goes in its place (as it does in a live turn's)."""
        child = self.transcript.get_last_child()
        while child is not None and not child.get_visible():
            child = child.get_prev_sibling()
        text = child.get_text() if isinstance(child, Gtk.Label) else getattr(child, "text", None)
        if child is not None and isinstance(text, str) and needs_login(text):
            self.transcript.remove(child)
            return text
        return None

    def login_standing_in(self, content):
        """The chat's sign-in card, if its host says the chat needs signing in and content (a message of claude's,
        drawn from history after the card was made) is the error it stands in for; else None."""
        card = getattr(self, "login_card", None)
        if card is None or not self.host_keeps_login() or card.get_parent() is None or \
                card.chat != (self.remote, self.session_id) or (card.login or {}).get("state") != "needed":
            return None
        text = "".join(c.get("text", "") for c in content if isinstance(c, dict) and c.get("type") == "text") \
            if isinstance(content, list) else str(content or "")
        return card if needs_login(text) else None

    def at_chat(self, chat):
        """Whether chat (a sign-in card's, its host and session) is the one open."""
        return chat == (self.remote, self.session_id)

    def signed_in(self, chat=None):
        """Signed in afresh: the chat's claude started again on it (after the turn, if one's running). chat: the one
        a sign-in card was made in, if another's open now: its host stops its claude, to start again on its next
        message."""
        if chat is not None and not self.at_chat(chat):
            if chat[0] is not None and chat[1]:
                chat[0].request({"op": "stop", "session": chat[1], "restart": True})
            return
        if self.busy:
            self.restart_after_turn = True
        else:
            self.restart_claude()

    def restart_claude(self):
        """The chat's claude started again (signed in or out since, or another account picked at its turn): Baude's own, here (restart_proc); a host process's
        (this machine's, or the one the chat runs on), stopped there, so its next message starts it again, as it's
        signed in now."""
        if self.remote is not None and self.session_id:
            self.remote.request({"op": "stop", "session": self.session_id, "restart": True})
        else:
            self.take_account()  # (an account picked at the turn: taken now)
        self.restart_proc(resume=True)

    def send_again(self, sent):
        """A sign-in card's Send again: what a turn that failed for want of signing in sent (its text and its
        attachments, and no others), sent again, unless a turn's going or the box can't send. Whether it was."""
        if self.busy or self.composer_box.gates or self.live_elsewhere():
            return False
        self.send_text(sent[0], again=sent[1])
        return True

    def sign_out(self):
        """/logout: claude auth logout, said in the chat; the chat's claude started again (signed out, as it is)."""
        self.note(wording.say("chat_notes.signing_out"))

        def run():
            try:
                deps.need("claude", "report.claude")
                r = subprocess.run([claude_exe(), "auth", "logout"], capture_output=True, text=True, timeout=60,
                                   stdin=subprocess.DEVNULL, env=claude_env())
                said = _AUTH_ESCAPES.sub("", (r.stdout + r.stderr)).strip().splitlines()
                text = wording.say("chat_notes.signed_out") if r.returncode == 0 else \
                    wording.say("chat_notes.sign_out_failed", why=str(said[-1] if said else r.returncode))
            except deps.Missing as e:  # (no claude here: what to install, as Settings → Dependencies says it)
                text = str(e)
            except (OSError, subprocess.SubprocessError) as e:
                text = wording.say("chat_notes.sign_out_failed", why=str(e))
            GLib.idle_add(lambda: (self.note(text), self.signed_in()) and False)
        threading.Thread(target=run, daemon=True).start()

    def login_prompt(self, why):
        """A turn that failed for want of signing in (why: its error): said in a card in place of the error, with Sign
        in, on whichever machine the chat runs on (sign_in); once a turn. A host's chat's is its host's to say
        (login_state: h_login), so every head shows the same card."""
        self.login_asked, self.login_why = True, why
        if not self.host_keeps_login():
            self.sign_in(ask=why)

    def withdraw_asks(self, listed):
        """A host's chat's asks as its host lists them (listed: their request ids): one asked here that it doesn't
        list any more was answered on another head (or can't be now), so it isn't waiting on you here either, as on
        every head."""
        withdraw = getattr(self.proc, "withdraw", None) or {}
        seen = self.proc.__dict__.setdefault("asks_listed", set())  # (one not listed yet may be in a listing on its
        seen |= listed & set(withdraw)  # way: only one its host has listed, then doesn't, is answered)
        for rid in [r for r in withdraw if r in seen and r not in listed]:
            seen.discard(rid)
            if rid in self.proc.asks:
                withdraw.pop(rid)()
            else:
                withdraw.pop(rid)

    def permission_card(self, rid, name, inp, tool_use_id):
        """Asks whether to allow a call: in the call's own card, when it's in the chat (ToolCard.ask); else (no card for
        it yet, or it's a subagent's, drawn elsewhere) in a box of its own here, saying what it would run."""
        card = self.tool_cards.get(tool_use_id)
        if card is not None and tool_use_id in self.tool_parent:
            card = None
        row = Gtk.Box(spacing=6)
        box = None
        asking = name == "AskUserQuestion" and isinstance(inp.get("questions"), list)
        shown = toolnames.permission_title(name, inp) or wording.say("asks.a_tool")
        if card is None:
            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            box.add_css_class("perm-card")
        if card is None and asking:
            box.append(sel_label(f"<b>{html.escape(wording.say('asks.has_question', name='Claude'))}</b>"))
            box.append(row)
        elif card is None:
            summary = summarize_tool(name, inp)
            box.append(sel_label(f"<b>{html.escape(wording.say('asks.allow_tool', tool=shown))}</b>" +
                                 (f"  <span alpha='60%'>{html.escape(summary)}</span>" if summary else "")))
            box.append(tool_input_view(name, inp))
            box.append(row)
        waiting = card if card is not None else box
        self.waiting_cards.add(waiting)
        if self.reverting is not None:  # (asked mid-turn while a revert's pending: shown, once it's in the chat)
            GLib.idle_add(lambda: self.show_waiting(waiting) and False)
        self.update_session_state()
        proc = self.proc

        def decide(_b, behavior, always=False):  # (answering: always is the answers)
            if always is True:
                allowed = self.allowed_in(self.session_id)
                allowed.add(name)
                if self.remote is not None and self.session_id:  # (its host allows it too, a head attached or not:
                    # added to its list; refused, not always allowed here either)
                    def kept(reply, allowed=allowed):
                        if reply.get("op") == "error":
                            allowed.discard(name)
                            self.note(wording.say("asks.not_always_allowed", tool=tool_label(name),
                                                  why=baudelib.wire.said(reply)))
                    self.remote.request({"op": "always_allow", "session": self.session_id, "add": [name]}, kept)
            proc.asks.pop(rid, None)
            if behavior == "allow":
                proc.respond(rid, {"behavior": "allow", "updatedInput": inp})
            elif behavior == "answer":
                proc.respond(rid, {"behavior": "allow", "updatedInput": {**inp, "answers": always}})
                if tool_use_id in self.tool_cards:  # (its card says what was answered)
                    self.tool_cards[tool_use_id].set_input({**inp, "answers": always})
                behavior, always = "allow", False
            elif behavior == "here":  # (Do Here: no new session; this chat does it, #453)
                proc.respond(rid, {"behavior": "deny", "message": "The user wants this done here, in this chat, not "
                                   "in a new session: do it yourself now."})
                behavior = "deny"
            elif asking:
                proc.respond(rid, {"behavior": "deny", "message": "The user chose not to answer. Carry on without "
                                   "their answers, or ask in your reply."})
            else:
                proc.respond(rid, {"behavior": "deny", "message": "The user denied this tool use."})
            if card is not None:
                card.answered()
            else:
                box.get_parent() and box.get_parent().remove(box)
            self.waiting_cards.discard(waiting)
            self.update_session_state()
            decision = ("always allowed" if always else "allowed") if behavior == "allow" else \
                "not answered" if asking else "done here" if name == NEW_SESSION else "denied"
            if tool_use_id in self.tool_cards:
                self.tool_cards[tool_use_id].set_decision(decision)  # keeps tool groups together
            elif behavior != "allow" and decision != "done here":  # (allowed, it runs: nothing to say; Do Here:
                # the chat goes on with it)
                self.note(wording.say("tool_calls.denied_tool" if decision == "denied" else "tool_calls.not_answered_tool",
                                      tool=tool_label(name)))

        choices = [(wording.say("common.allow"), "allow", False, "suggested-action"),
                   (wording.say("asks.always_allow", tool=shown), "allow", True, None),
                   (wording.say("common.deny"), "deny", False, "destructive-action")]
        if model_program(self.model) != "claude" and not self.host_lists("always_allow"):  # (Apple's model, or one on
            del choices[1]  # this Mac: each call asked, no always; a host's that keeps it, as a phone's: offered)
        if name == NEW_SESSION:  # (a session it'd start that the person didn't ask for: Do Here or New Session, one
            # line saying what, on which model and host, as Claude Code's own choice is: BaudeInternal#453)
            choices = [(wording.say("asks.do_here"), "here", False, "suggested-action"),
                       (wording.say("asks.new_session"), "allow", False, "flat")]
            row.append(Gtk.Label(label=wording.say("asks.wants_a_session") if card is not None else  # (its card
                                 new_session_line(inp, self.remote), xalign=0, hexpand=True, wrap=True,  # says what,
                                 css_classes=["dim-label"]))  # on which model and host: not said twice)
        if asking:  # (claude's questions: answered in a form, sent back as the call's answers)
            choices = []
            row.set_orientation(Gtk.Orientation.VERTICAL)
            form = QuestionForm(inp["questions"], lambda answers: decide(None, "answer", answers),
                                lambda: decide(None, "deny"))
            row.append(form)
            if self.remote is not None and self.session_id:  # (its host's ask for them, as the Inbox shows it, in the
                import inboxview  # form's place once it's there: one form, answered here or in the Inbox, #477)
                row.append(inboxview.AskInChat(None, lambda on: form.set_visible(not on),
                                               question=(self.remote, self.session_id, rid)))
        row.set_sensitive(self.writes_chat())  # (one its host lets this head only read: nothing to answer with)
        for label, beh, always, css in choices:
            b = Gtk.Button(label=label)
            b.get_child().set_ellipsize(Pango.EllipsizeMode.END)  # (a long tool's name: cut, the button no wider)
            b.get_child().set_max_width_chars(48)
            if css:
                b.add_css_class(css)
            b.connect("clicked", decide, beh, always)
            row.append(b)
        def withdrawn():  # (answered on another head: its host lists it no more; the buttons go, as there)
            proc.asks.pop(rid, None)
            if card is not None:
                card.answered()
            elif box.get_parent() is not None:
                box.get_parent().remove(box)
            self.waiting_cards.discard(waiting)
            self.update_session_state()
        proc.withdraw = {**getattr(proc, "withdraw", {}), rid: withdrawn}
        if card is not None:
            # (however it stops asking, answered or not, it isn't waiting on you any more; the window held weakly, as the
            # card's listeners outlive its handlers)
            me = weakref.ref(self)
            card.listeners.append(lambda c: c.asking is None and (proc.asks.pop(rid, None), True) and (w := me()) is not None
                                  and c in w.waiting_cards and (w.waiting_cards.discard(c), w.update_session_state()))
            card.ask(row)
        else:
            self.add(box)
        self.stick_bottom = True
