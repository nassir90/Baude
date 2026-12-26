"""This phone: the phone's own page, and the question about a host's key. The page here is a web page with a phone's shell made up round it (person.py's `phone`): what the
real shell does with its keystore is test/phone.py's, in the Android app."""
import contextlib
from checks import *
from checks.phone import Finger, HAND, HAND_LIGHT, PHONE, said

LINE = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBMadeUpForATest0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJ= baude@Lantern-7"
PRINT = "SHA256:MadeUpForATest0123456789abcdefghijklmnopqrs"


def handheld(*ids): return check(*ids, ways=(HAND, HAND_LIGHT), web="only")


@contextlib.contextmanager
def phone(p, **is_):
    with Web(p.rig, light=p.light, size=PHONE, touch=True, name="this-phone", phone=True) as q:
        h = Finger(q)
        q.see("New session", 20)
        h.says = lambda **o: q.call("js", code=f"shell('phone', {json.dumps({'name': '', 'device': 'Lantern 7', 'key': '', 'unread': '', 'unmade': '', **o})})")
        h.asked = lambda: q.js("phoneAsked.slice()")
        expect(not q.now.find("=This phone"), "a page that's no phone's has the phone's button")
        h.says(**is_)
        yield q, h


def page(q, h):
    h.tap(q.see("=This phone", 5))
    q.see("Key Material", 5)
    q.settle(0.3, 4)


@handheld("P402-1")
def this_phone_name(p):
    "This phone has its Name in one row, tapped to rename it; an empty one is Android's name for it again; Back is the list"
    with phone(p, key=LINE) as (q, h):
        page(q, h)
        q.see("=Lantern 7")
        q.shot("this-phone.png")
        for typed, sent in (("  The  hall   phone ", "The hall phone"), ("", "")):
            h.tap(q.see("Name: "))
            q.see("Rename Lantern 7" if sent else "Rename The hall phone", 3)
            q.rest(0.4)
            q.key("cmd+a" if sys.platform == "darwin" else "ctrl+a")
            q.type(typed) if typed else q.key("backspace")
            h.tap(q.see("=Rename"))
            q.gone("Cancel", 3)
            q.until(lambda f: h.asked() and h.asked()[-1] == {"do": "rename", "name": sent}, f"the name {sent!r} to be kept: {h.asked()}", 3)
            h.says(key=LINE, name=sent)
            q.see("=" + (sent or "Lantern 7"), 3)
        h.back()
        q.see("New session", 4)


@handheld("P402-1")
def this_phone_key(p):
    "Its key: made with Make Key, shown whole with Copy and New Key, asked about before another's made; one that can't be read says why and isn't made anew"
    with phone(p) as (q, h):
        page(q, h)
        expect(not q.now.find("=New Key") and not q.now.find("=Copy"), "it offers to copy a key it hasn't")
        h.tap(q.see("=Make Key"))
        q.see("Making the key…", 3)
        expect(h.asked() == [{"do": "make"}], f"it asked for {h.asked()}")
        h.says(key=LINE)
        q.see("=New Key", 3)
        whole = "".join(l.text for l in q.now.lines).replace(" ", "")
        expect(LINE.replace(" ", "") in whole, "the key isn't shown whole")
        h.tap(q.see("=Copy"))
        q.until(lambda f: q.copied() == LINE, "the key on the clipboard", 3)
        h.tap(q.see("=New Key"))
        q.see("Make a new key?", 3)
        q.shot("this-phone-new.png")
        h.tap(q.see("=Cancel"))
        q.gone("Make a new key?", 3)
        expect(len(h.asked()) == 1, "Cancel made one")
        h.tap(q.see("=New Key"))
        h.tap(q.see("=Make Key", 3))
        q.until(lambda f: len(h.asked()) == 2, "a new one to be asked for", 3)
        h.says(unread="the keystore is locked")
        q.see("This phone's key couldn't be read: the keystore is locked", 3)
        expect(not q.now.find("=Make Key"), "it would make another in place of one it can't read")
        h.tap(q.see("=Try Again"))
        q.until(lambda f: h.asked()[-1] == {"do": "read"}, "it to be read again", 3)


@handheld("P402-2", "P402-3", "P402-4")
def host_key_asked(p):
    "A host's unseen key is asked about in ssh's words over whatever's there: Yes trusts it, No and a press beside don't, and it isn't asked twice"
    with phone(p, key=LINE) as (q, h):
        def shows(**o): q.call("js", code=f"shell('host_key', {json.dumps({'key': 'ssh:sam@attic', 'address': 'attic', 'kind': 'ssh-ed25519', 'fingerprint': PRINT, **o})})")
        first = "The authenticity of host 'attic (attic)' can't be established."
        def asked():
            q.see("continue connecting?", 4)
            q.settle(0.3, 3)
            said = " ".join(l.text for l in q.now.lines)
            for w in (first, "ED25519 key fingerprint is", "Are you sure you want to continue connecting?"):
                expect(w in " ".join(said.split()), f"it doesn't say {w!r}")
        shows()
        asked()
        q.shot("host-key.png")
        h.tap(q.see("=No"))
        q.gone("continue connecting?", 3)
        shows()
        q.rest(0.6)
        expect(not q.now.find("continue connecting?") and not h.asked(), "asked again after No, or trusted")
        shows(kind="ecdsa-sha2-nistp256", fingerprint=PRINT[:-1] + "x")
        q.see("ECDSA key fingerprint is", 4)
        q.settle(0.3, 3)
        h.tap(Rect(195, 20, 1, 1))
        q.gone("continue connecting?", 3)
        expect(not h.asked(), "a press beside it trusted the key")
        shows(fingerprint=PRINT[:-1] + "y")
        q.see("continue connecting?", 4)
        q.settle(0.3, 3)
        h.tap(q.see("=Yes"))
        q.gone("continue connecting?", 3)
        expect(h.asked() == [{"do": "trust", "key": "ssh:sam@attic", "kind": "ssh-ed25519", "fingerprint": PRINT[:-1] + "y"}], f"Yes asked for {h.asked()}")


@handheld("P366-1")
def meta_pickers_on_phone(p):
    "Over Meta on a phone, under its name: its Model and its Effort as pickers, each kept as Settings has it and said by the row"
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    p.see("=Rotate", 6)
    p.settle(0.3, 4)
    row = lambda f: sorted((c for c in f.controls if c.role == "button" and 30 < c.rect.y < 100 and c.rect.h < 40), key=lambda c: c.rect.x)
    was = [said(c) for c in row(p.now)]
    p.shot("meta-pickers.png")
    expect(len(was) >= 2, f"the row under the name has {was}")
    h.tap(row(p.now)[-2])
    p.see("Sonnet 5.5", 4)
    p.shot("meta-pickers-model.png")
    h.tap(p.now.find("Sonnet 5.5"))
    named = lambda f, what: any(tidy(t.text).strip() == what and 30 < t.rect.y < 100 for t in f.lines)
    p.until(lambda f: named(f, "Sonnet 5.5"), "the row to say the model picked", 4)
    p.rest(0.4)
    h.tap(row(p.now)[-1])
    h.tap(p.see("=High effort", 4))
    p.until(lambda f: named(f, "High effort"), "the row to say the effort picked", 4)


@handheld("P405-1")
def this_phone_trash(p):
    "What's in the phone's own trash is listed under its key, a Bot by its name; Restore asks for that one back, and an empty trash has no heading"
    with phone(p, key=LINE) as (q, h):
        page(q, h)
        expect(not q.now.find("=Trash"), "an empty trash has a heading")
        h.says(key=LINE, trash=[{"id": "gone-0001", "name": "Clock Keeper"}, {"id": "gone-0002", "name": ""}])
        q.see("=Trash", 3)
        q.see("=Clock Keeper")
        q.see("=(untitled)")
        q.shot("this-phone-trash.png")
        backs = sorted((c for c in q.now.controls if c.role == "button" and said(c) == "Restore"), key=lambda c: c.rect.y)
        expect(len(backs) == 2, f"{len(backs)} Restores")
        h.tap(backs[0])
        q.until(lambda f: h.asked() and h.asked()[-1] == {"do": "restore", "session": "gone-0001"}, "that one to be asked for", 3)
        h.says(key=LINE)
        q.gone("=Trash", 3)
