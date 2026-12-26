"""What a host with several people on it answers about access, invitations and who used how much: a small model that behaves (a change tried
does nothing, applied it holds, undone it's as before), for test/operators.py to answer with till a host does. docs/operators-design.md says how it goes.

    a = Access(people, owner=ada, host_name="Workshop")
    a.answer({"op": "access_set", "who": "operator:…", "level": "host_read"}, asker=ada)     # what the host would say, without `req`; None: not its own
    a.amend(request, reply, asker)                                                         # a real host's answer with what this adds to it
"""
import base64, copy, hashlib, json, math, pathlib, random, re, secrets, time

LADDER = ["none", "baude_read", "host_read", "baude_write", "host_write"]
SHARES = ["none", "read", "ask", "write"]
SANDBOXES = ["none", "workspace", "read_only"]
BUILT_IN = [("Unrestricted", "none", "host_write"), ("Workspace", "workspace", "baude_write"), ("Read Only", "read_only", "host_read")]


def words(name):
    """The words of schema/copy/<name>.json, as words/ has them: w("changed", by, who, level)."""
    text = (pathlib.Path(__file__).resolve().parent.parent / f"words/{name}.blood").read_text()
    said = {n: ([a.split(":")[0].strip() for a in args.split(",") if a.strip()], t) for n, args, t in re.findall(r'pub fn (?:r#)?(\w+)\((.*?)\) -> str \{ "(.*)" \}', text)}

    def w(key, *given):
        args, t = said[key]
        for a, x in zip(args, given):
            t = t.replace("${" + a + "}", str(x))
        return t.replace('\\"', '"')
    return w


A, O = words("access"), words("operators")


class No(Exception):
    def __init__(self, why, code="access_denied"):
        super().__init__(why)
        self.code = code


def made_id(key):
    """An operator's id, from their key: 16 bytes of its SHA-256 as a version 8 UUID."""
    b = bytearray(hashlib.sha256(key).digest()[:16])
    b[6], b[8] = b[6] & 15 | 0x80, b[8] & 0x3F | 0x80
    h = b.hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


class Access:
    def __init__(self, people, owner, host_name, asker_has=None):
        self.people, self.owner, self.host = people, owner, host_name
        self.key_here = True                         # (False: this machine's operator has their key on another)
        others = [p["id"] for p in people if p["id"] != owner]
        # Somebody only heard of through others: nothing's theirs here till they're named.
        key = b"Theo of the rig"
        self.heard = [{"id": made_id(key), "name": "Theo Marsh", "color": "#2A9D8F", "picture": None, "key": base64.b64encode(hashlib.sha256(key).digest()).decode(), "machines": ["theos-laptop"]}]
        self.machines = [{"id": "greenhouse-pi", "name": "Greenhouse"}]
        now = time.time()
        self.grants = [{"who": f"operator:{o}", "level": l, "by": owner, "at": now - d * 86400} for o, l, d in zip(others, ("baude_read", "baude_write"), (9, 4))]
        self.grants.append({"who": "machine:greenhouse-pi", "level": "baude_read", "by": owner, "at": now - 20 * 86400})
        self.shares, self.only, self.policies, self.titles, self.sandboxed, self.starters = {}, set(), {}, {}, {}, {}
        self.log = []
        for o, was, level, d in [(x, None, "baude_read", 9) for x in others[:1]] + [(x, w, l, d) for x in others[1:2] for w, l, d in ((None, "host_read", 6), ("host_read", "baude_write", 4))]:
            self.log.insert(0, {"id": secrets.token_hex(8), "at": now - d * 86400, "by": owner, "session": None, "title": None, "who": f"operator:{o}", "was": was, "now": level, "undoes": None})
        self.profiles = [{"name": n, "policy": {"sandbox": s, "level": l}, "built_in": True} for n, s, l in BUILT_IN] + [{"name": "Reviewer", "policy": {"sandbox": "read_only", "level": "baude_read"}, "built_in": False}]
        self.invites, self.claimed = {}, {}
        # A real machine's operators seen from here: what an app may ask of this one alone.
        self.me = next(p for p in people if p["id"] == owner)

    # Who may do what.
    def named(self, op):
        return next((p for p in self.people + self.heard if p["id"] == op), None)

    def name(self, who):
        if who == "operators":
            return A("every_operator")
        kind, _, i = who.partition(":")
        p = self.named(i) if kind == "operator" else next((m for m in self.machines if m["id"] == i), None)
        return p["name"] if p else O("unknown_operator")

    def grant(self, who, grants=None):
        return next((g["level"] for g in (self.grants if grants is None else grants) if g["who"] == who), None)

    def admitted(self, grants=None):
        """The operators named here, invited or given a level."""
        return [g["who"][9:] for g in (self.grants if grants is None else grants) if g["who"].startswith("operator:")]

    def level(self, op, grants=None):
        grants = self.grants if grants is None else grants
        if op == self.owner:
            return "host_write"
        mine = [self.grant(f"operator:{op}", grants) or "none"] if op else ["none"]
        if op in self.admitted(grants):
            mine.append(self.grant("operators", grants) or "none")
        return max(mine, key=LADDER.index)

    def share(self, op, session, state=None):
        """A chat's level for one: their share, or what their level on the host comes to."""
        shares, only = state or (self.shares.get(session, []), session in self.only)
        host = self.level(op)
        if op and (op == self.starters.get(session, self.owner)):
            return "write"
        got = max([s["level"] for s in shares if s["who"] == f"operator:{op}" or s["who"] == "operators" and op in self.admitted()] or ["none"], key=SHARES.index)
        by_host = {"host_write": "write", "baude_write": "read", "host_read": "read", "baude_read": "none" if only else "read", "none": "none"}[host]
        if only and host == "baude_write":
            by_host = "read"                         # (it has Host Read, and the transcript is a file)
        return max([got, by_host], key=SHARES.index)

    def why(self, op, session=None, state=None, grants=None):
        if session:
            if op == self.starters.get(session, self.owner):
                return A("why_started")
            shares = (state or (self.shares.get(session, []), False))[0]
            if any(s["who"] == f"operator:{op}" for s in shares):
                return A("why_share")
            return A("why_host", A("level_" + self.level(op))) if self.share(op, session, state) != "none" else A("why_none")
        if op == self.owner:
            return A("why_owner")
        own, every = self.grant(f"operator:{op}", grants), self.grant("operators", grants)
        if every and op in self.admitted(grants) and LADDER.index(every) > LADDER.index(own or "none"):
            return A("why_every")
        return A("why_grant") if own else A("why_none")

    @staticmethod
    def can(ladder, was, now, prefix):
        """What's between two levels, in words."""
        a, b = sorted((ladder.index(was), ladder.index(now)))
        return [A(prefix + x) for x in ladder[a + 1:b + 1]]

    def sandbox(self, session):
        return self.sandboxed.get(session, {"on": None, "by": None, "why": A("sandbox_unknown")})

    def policy(self, session):
        p = self.policies.get(session)
        if not p:
            return {"profile": "Unrestricted", "policy": {"sandbox": "none", "level": "host_write"}}
        return p

    # What it answers.
    def answer(self, m, asker=None):
        f = getattr(self, "do_" + str(m.get("op")), None)
        if not f:
            return None
        try:
            return f(m, asker)
        except No as e:
            return {"op": "error", "error": str(e), "code": e.code}

    def wants(self, asker, level):
        if LADDER.index(self.level(asker)) < LADDER.index(level):
            raise No(A("needs", A("level_" + level), self.host))

    def state(self, asker):
        level = self.level(asker)
        known = sorted(self.people, key=lambda p: p["id"] != self.owner) + self.heard
        return {"host": self.host, "owner": self.owner, "grants": copy.deepcopy(self.grants), "operators": copy.deepcopy(known), "machines": self.machines, "level": level, "editable": level == "host_write"}

    def chat(self, session):
        return {"shares": copy.deepcopy(self.shares.get(session, [])), "only": session in self.only} if session else None

    def do_access(self, m, asker):
        self.wants(asker, "baude_read")
        r = {"op": "access", "state": self.state(asker), "session": m.get("session"), "chat": self.chat(m.get("session"))}
        if m.get("log"):
            r["log"] = self.log[:200]
        return r

    def changed(self, t):
        """What `t` (a set or a try) would leave: (grants, a chat's (shares, only)), and what's logged of it."""
        s, who = t.get("session"), t.get("who") or ""
        if s:
            shares, only = copy.deepcopy(self.shares.get(s, [])), s in self.only
            if t.get("only") is not None:
                return None, (shares, bool(t["only"])), {"who": "", "was": "only" if only else None, "now": "only" if t["only"] else None, "only": True}
            if not who:
                raise No(A("bad_change"), "bad_request")
            was = next((x["level"] for x in shares if x["who"] == who), None)
            shares = [x for x in shares if x["who"] != who] + ([{"who": who, "level": t["share"]}] if t.get("share") else [])
            return None, (shares, only), {"who": who, "was": was, "now": t.get("share")}
        if not who:
            raise No(A("bad_change"), "bad_request")
        if who == f"operator:{self.owner}":
            raise No(A("owner_set", self.name(who)))
        if who != "operators" and self.name(who) == O("unknown_operator"):
            raise No(A("not_known"), "not_found")
        was, level = self.grant(who), t.get("level")
        grants = copy.deepcopy(self.grants)
        at = next((i for i, g in enumerate(grants) if g["who"] == who), None)
        new = {"who": who, "level": level}
        if at is not None:
            grants[at:at + 1] = [new] if level else []
        elif level:
            grants.append(new)
        return grants, None, {"who": who, "was": was, "now": level}

    def do_access_explain(self, m, asker):
        t = m.get("set")
        s = (t or m).get("session")
        self.wants(asker, "none" if s else "baude_read")
        r = {"op": "access_explain", "host": self.host, "changes": [], "warnings": []}
        everyone = [self.owner] + [o for o in dict.fromkeys(self.admitted() + ([t["who"][9:]] if t and (t.get("who") or "").startswith("operator:") else []) + [x["who"][9:] for x in self.shares.get(s, []) if x["who"].startswith("operator:")]) if o != self.owner]
        grants, chat, note = self.changed(t) if t else (None, None, None)
        if s:
            prefix, ladder = "can_share_", SHARES
            now = {o: self.share(o, s) for o in everyone}
            then = {o: self.share(o, s, chat) if chat else now[o] for o in everyone}
        else:
            prefix, ladder = "can_", LADDER
            now = {o: self.level(o) for o in everyone}
            then = {o: self.level(o, grants) if grants is not None else now[o] for o in everyone}
        if t:
            for o in everyone:
                if now[o] != then[o]:
                    more = ladder.index(then[o]) > ladder.index(now[o])
                    said = self.can(ladder, now[o], then[o], prefix)
                    r["changes"].append({"who": f"operator:{o}", "name": self.name(f"operator:{o}"), "session": s, "title": self.titles.get(s), "was": now[o], "now": then[o], "gains": said if more else [], "loses": [] if more else said})
            if note["who"].startswith("machine:") and note["was"] != note["now"]:
                a, b = note["was"] or "none", note["now"] or "none"
                more = LADDER.index(b) > LADDER.index(a)
                said = self.can(LADDER, a, b, "can_")
                r["changes"].append({"who": note["who"], "name": self.name(note["who"]), "session": None, "title": None, "was": a, "now": b, "gains": said if more else [], "loses": [] if more else said})
            gained = [c for c in r["changes"] if c["gains"]]
            if s and any(c["now"] == "write" for c in gained) and self.sandbox(s)["on"] is not True and self.policy(s)["policy"]["sandbox"] == "none":
                r["warnings"].append(A("warn_no_sandbox", self.titles.get(s) or A("own_policy")))
            if not s and any(c["now"] == "baude_write" or c["was"] in LADDER[:3] and c["now"] == "host_write" for c in gained):
                r["warnings"].append(A("warn_payer", self.name(f"operator:{self.owner}")))
            if not s and note["who"].startswith("machine:") and any(c["gains"] for c in r["changes"]):
                r["warnings"].append(A("warn_machine", self.name(note["who"])))
        people = []
        for o in everyone:
            l = then[o]
            n = ladder.index(l)
            first = 1
            people.append({"who": f"operator:{o}", "name": self.name(f"operator:{o}"), "level": l, "why": self.why(o, s, chat, grants), "can": [A(prefix + x) for x in ladder[first:n + 1]], "cannot": [A(prefix + x) for x in ladder[n + 1:]]})
        if m.get("who"):
            people = [p for p in people if p["who"] == m["who"]]
        r["people"] = sorted(people, key=lambda p: -ladder.index(p["level"]))
        return r

    def do_access_set(self, m, asker):
        s = m.get("session")
        undoes = None
        if m.get("undo"):
            c = next((c for c in self.log if c["id"] == m["undo"]), None)
            if not c:
                raise No(A("no_change_id"), "not_found")
            undoes, s = c["id"], c["session"]
            m = {"session": s, "only": c["was"] == "only"} if c.get("only") else {"session": s, "who": c["who"], "share" if s else "level": c["was"]}
        if not (s and self.starters.get(s, self.owner) == asker):
            self.wants(asker, "host_write")
        grants, chat, note = self.changed(m)
        now = time.time()
        if chat:
            old = {x["who"]: x for x in self.shares.get(s, [])}
            self.shares[s] = [old[x["who"]] if old.get(x["who"], {}).get("level") == x["level"] else {**x, "by": asker, "at": now} for x in chat[0]]
            (self.only.add if chat[1] else self.only.discard)(s)
        else:
            old = {g["who"]: g for g in self.grants}
            self.grants = [old[g["who"]] if old.get(g["who"], {}).get("level") == g["level"] else {**g, "by": asker, "at": now} for g in grants]
        c = {"id": secrets.token_hex(8), "at": now, "by": asker, "session": s, "title": self.titles.get(s) if s else None, "undoes": undoes, **note}
        self.log.insert(0, c)
        return {"op": "access_set", "state": self.state(asker), "session": s, "chat": self.chat(s), "change": c}

    def do_agent_profiles(self, m, asker):
        self.wants(asker, "host_write" if m.get("set") or m.get("remove") else "baude_read")
        if m.get("set"):
            p = m["set"]
            name = str(p.get("name") or "").strip()
            if not name or name in [b[0] for b in BUILT_IN]:
                raise No(A("bad_profile"), "bad_request")
            p = {"name": name, "policy": {"sandbox": p["policy"]["sandbox"], "level": p["policy"]["level"]}, "built_in": False}
            at = next((i for i, x in enumerate(self.profiles) if x["name"] == name), None)
            self.profiles[at if at is not None else len(self.profiles):None if at is None else at + 1] = [p]
        if m.get("remove"):
            if any(p.get("profile") == m["remove"] for p in self.policies.values()):
                raise No(A("profile_used"), "in_use")
            if not any(x["name"] == m["remove"] and not x["built_in"] for x in self.profiles):
                raise No(A("no_profile"), "not_found")
            self.profiles = [x for x in self.profiles if x["name"] != m["remove"]]
        return {"op": "agent_profiles", "profiles": copy.deepcopy(self.profiles)}

    def do_agent_policy_set(self, m, asker):
        self.wants(asker, "host_write")
        s, policy, name = m["session"], m.get("policy"), m.get("profile")
        if name:
            policy = next((p["policy"] for p in self.profiles if p["name"] == name), None)
            if not policy:
                raise No(A("no_profile"), "not_found")
        self.policies[s] = {"profile": name, "policy": policy} if policy else self.policies.pop(s, None) and None or {"profile": "Unrestricted", "policy": {"sandbox": "none", "level": "host_write"}}
        self.sandboxed.pop(s, None)                  # (its agent hasn't been started with it yet)
        return {"op": "agent_policy_set", "session": s, **self.policies[s], "sandbox": self.sandbox(s)}

    # The people.
    def reply(self, p, **more):
        return {"op": "operator", "operator": copy.deepcopy(p), **more}

    def do_operator_set(self, m, asker):
        if not self.key_here:
            raise No(O("key_elsewhere"), "no_key")
        me = self.me
        if m.get("name") is not None:
            if not m["name"].strip():
                raise No(O("no_name"), "bad_request")
            me["name"] = m["name"].strip()
        if "color" in m:
            me["color"] = m["color"]
        if m.get("picture") is not None:
            data = base64.b64decode(m["picture"])
            if data and (len(data) > 256 << 10 or not data.startswith((b"\x89PNG", b"\xff\xd8"))):
                raise No(O("bad_picture"), "bad_request")
            me["bytes"] = m["picture"]
            me["picture"] = hashlib.sha256(data).hexdigest() if data else None
        return self.reply({k: v for k, v in me.items() if k != "bytes"})

    def do_operator_picture(self, m, asker):
        p = self.named(m["operator"])
        if not p:
            raise No(O("unknown"), "not_found")
        return {"op": "operator_picture", "operator": p["id"], "picture": p.get("bytes") or None, "hash": p.get("picture")}

    def do_operator_invite(self, m, asker):
        self.wants(asker, "host_write")
        until = time.time() + 86400
        i, secret = secrets.token_hex(8), base64.urlsafe_b64encode(secrets.token_bytes(16)).decode().rstrip("=")
        code = {"v": 1, "id": "workshop", "key": base64.b64encode(hashlib.sha256(self.host.encode()).digest()).decode(), "name": self.host, "addresses": ["100.64.0.7:47010"], "invite": i, "secret": secret, "until": int(until)}
        self.invites[i] = {"level": m["level"], "until": until}
        return {"op": "operator_invite", "code": base64.urlsafe_b64encode(json.dumps(code, separators=(",", ":")).encode()).decode().rstrip("="), "until": until}

    def do_operator_join(self, m, asker):
        try:
            text = m["code"].strip()
            code = json.loads(base64.urlsafe_b64decode(text + "=" * (-len(text) % 4)))
            good = code["v"] == 1 and code["until"] > time.time() and code["invite"]
        except (ValueError, KeyError, TypeError):
            good = False
        if not good:
            raise No(O("bad_code"), "bad_request")
        return self.reply({k: v for k, v in self.me.items() if k != "bytes"})

    def do_operator_claim(self, m, asker):
        me = {k: v for k, v in self.me.items() if k != "bytes"}
        card = {"profile": json.dumps({"operator": me["id"], "name": me["name"]}), "profile_sig": "", "cert": json.dumps({"operator": me["id"], "member": m.get("member")}), "cert_sig": ""}
        if m.get("member"):
            if not self.key_here:
                raise No(O("no_key"), "no_key")
            if any(m["member"] in p.get("machines", []) for p in self.people if p is not self.me):
                raise No(O("taken"))
            self.machines = [x for x in self.machines if x["id"] != m["member"]]
            if m["member"] not in self.me["machines"]:
                self.me["machines"].append(m["member"])
            return self.reply(self.me, card=card)
        return self.reply(me)

    # Who used how much: made up, the same each time it's asked.
    def amend(self, m, reply, asker=None):
        if m.get("op") == "telemetry_read" and "usage" in (m.get("what") or []) and reply.get("op") == "telemetry_read":
            reply = {**reply, "usage": {**(reply.get("usage") or {"days": [], "models": [], "combos": []}), **self.usage(m["from"], m.get("to") or time.time())}}
        return reply

    def usage(self, start, end):
        those = [p["id"] for p in self.people]
        ops = [{"operator": o, "days": [d for d in (self.day(o, n, math.floor(end / 86400) == n) for n in range(max(math.floor(start / 86400), math.floor(end / 86400) - 370), math.floor(end / 86400) + 1)) if d]} for o in those]
        ops.sort(key=lambda o: -sum(d["tokens"] for d in o["days"]))
        days = {}
        for o in ops:
            for d in o["days"]:
                t = days.setdefault(d["day"], {**{k: 0 for k in d}, "day": d["day"]})
                for k in d:
                    if k != "day":
                        t[k] += d[k]
        first = math.floor(end / 60) - 59
        rate = [{"at": n * 60, "operator": o, "tokens": t, "output": t // 5} for n in range(first, first + 60) for o in those for t in [self.minute(o, n)] if t]
        return {"days": [days[k] for k in sorted(days)], "operators": ops, "rate": rate}

    def dice(self, *of):
        return random.Random(":".join(map(str, (self.host, *of))))

    def share_of(self, op):
        return {0: 1.0, 1: 0.55, 2: 0.8}.get(next((i for i, p in enumerate(self.people) if p["id"] == op), 0), 0.4)

    def day(self, op, n, today):
        r = self.dice(op, n)
        weekday = (n + 3) % 7                        # (Monday is 0)
        if r.random() < (0.62 if weekday > 4 else 0.08) or (self.share_of(op) == 0.8 and n < math.floor(time.time() / 86400) - 130):
            return None
        size = self.share_of(op) * r.lognormvariate(0, 0.55) * (0.5 if weekday > 4 else 1) * (0.45 if today else 1)
        out, put, wrote = int(420_000 * size), int(260_000 * size), int(1_900_000 * size)
        read = int(38_000_000 * size * r.uniform(0.7, 1.3))
        return {"day": time.strftime("%Y-%m-%d", time.gmtime(n * 86400)), "tokens": out + put + wrote + read, "turns": max(1, int(70 * size)), "input": put, "cache_write": wrote, "cache_read": read, "output": out, "input_with_cache": 0}

    def minute(self, op, n):
        """Each turn's tokens, over the minutes it took."""
        total = 0.0
        for lane, k in [(lane, k) for lane in range(4) for k in (n // 9 - 1, n // 9)]:
            r = self.dice(op, "turn", lane, k)
            if r.random() > 0.1 + 0.4 * self.share_of(op):
                continue
            began, long = k * 9 + r.randrange(9), r.randint(1, 8)
            if began <= n < began + long:
                total += r.lognormvariate(10.4, 0.7) / long
        return int(total)


if __name__ == "__main__":
    people = [{"id": made_id(n.encode()), "name": n, "color": c, "picture": None, "machines": [m]} for n, c, m in (("Ada Byrne", "#3584E4", "workshop"), ("Sam Okafor", "#E66100", "sams-mini"), ("Mina Park", "#9141AC", "minas-air"))]
    ada, sam, mina = (p["id"] for p in people)
    a = Access(people, ada, "Workshop")
    ask = lambda op, by=ada, **m: a.answer({"op": op, **m}, by)
    before = a.level(sam)
    t = ask("access_explain", set={"who": f"operator:{sam}", "level": "baude_write"})
    assert t["changes"][0]["gains"] and t["warnings"] and a.level(sam) == before == "baude_read", t
    c = ask("access_set", who=f"operator:{sam}", level="baude_write")["change"]
    assert a.level(sam) == "baude_write" and c["was"] == "baude_read"
    ask("access_set", undo=c["id"])
    assert a.level(sam) == "baude_read" and a.log[0]["undoes"] == c["id"]
    assert ask("access_set", by=sam, who=f"operator:{mina}", level=None)["code"] == "access_denied"
    assert ask("access_explain", set={"who": "operators", "level": "baude_read"})["changes"] == []
    a.titles["x"] = "Fix the slow clock"
    t = ask("access_explain", set={"session": "x", "who": f"operator:{sam}", "share": "write"})
    assert "Host Write" in t["warnings"][0] and t["changes"][0]["was"] == "read", t
    ask("access_set", session="x", who=f"operator:{sam}", share="ask")
    assert a.share(sam, "x") == "ask"
    ask("access_set", session="x", only=True)
    assert a.share(mina, "x") == "read" and a.chat("x")["only"]
    code = ask("operator_invite", level="baude_read")["code"]
    assert ask("operator_join", code=code)["op"] == "operator" and ask("operator_join", code="x")["op"] == "error"
    u = a.amend({"op": "telemetry_read", "what": ["usage"], "from": time.time() - 366 * 86400}, {"op": "telemetry_read"})["usage"]
    assert len(u["operators"]) == 3 and u["rate"] and u["operators"] == a.usage(time.time() - 366 * 86400, time.time())["operators"]
    print("access_model: all well")
