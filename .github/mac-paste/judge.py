"""Judges the control-only pilot of the Mac paste. The rules are in contract.md and were fixed before the first run.

judge.py pilot EVIDENCE
Ends with 0 only when every rule holds. later/study.py uses the same rules for the study, from this very file.
"""
import hashlib
import json
import math
import re
import statistics
import sys
from collections import Counter
from pathlib import Path
from urllib.parse import unquote

CONTROL = "7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60"
RECEIVERS = ["841c2eb9370c8b47588a231301bf9e9ba7c1862f91c848dff811bbb9ce00e422", "5421d91ac9e6af8f359478eea6b4124343c96d65c50162366e6caf7bf7b8cd86"]
KIT = ("build.sh", "judge.py", "keys.py", "run.sh", "study.patch")
# What run.sh has to have checked before anything started.
PACKAGE = ["package.zip", "package/candidate.tar", "package/receivers.tar", "control/Clept.app/Contents/MacOS/clept",
           "a.app/Contents/MacOS/receiver", "b.app/Contents/MacOS/receiver", "tests"]
# What there is for each start, and for each machine.
ENDINGS = ("found", "act", "before", "program", "log", "exit", "after", "jsonl", "a.log", "b.log")
ABOUT = ("environment.json", "kit.sha256", "package.log", "done")

MS = 10**6
ROUNDS = 3
POST_TO_PASTE_MS = 20
HANDOFF_MS = 50          # by which a program may write that it lost the keyboard after another one wrote that it has it
LATE_RELEASE_MS = 100   # by which the study may let go later than planned
# In src/mac/clipboard.rs. The whole counts from the later of the release and the closed list.
FRONT_MS, RELEASE_MS = 500, 1000
GIVES_UP_MS = FRONT_MS + RELEASE_MS + 30
LOST = math.inf
MODIFIERS, SHIFT, CMD, FN = 0xFF0000, 0x20000, 0x100000, 0x800000
V, SHIFT_KEY, CMD_KEY, F13 = 9, 56, 55, 105

# Milliseconds from pressing to letting go, or from the end of the list where the name says so.
AFTER_PRESS = {"return-0": 0, "return-80": 80, "return-120": 120, "enter-80": 80, "shift-80": 80, "shift-400": 400, "return-900": 900, "held": 1500}
AFTER_CLOSE = {"close+0": 0, "close+15": 15, "close+30": 30, "close+45": 45}
# In the order of study.rs.
CELLS = ["return-0", "close+0", "close+15", "close+30", "close+45", "return-80", "return-120", "enter-80", "shift-80", "shift-400", "mouse"]
KINDS = {"rich": ["rich"], "plain": ["plain"], "joined": ["one\ntwo"], "mixed": ["picture", "one", "files"]}
QUICK = ("probe", "reopened", "left", "late-shift")
LATER = ("later-b", "later-back", "later-a")
TEXTS = ("one", "two", "three")
FAULTS = ("lost", "twice", "wrong content", "wrong program", "before release", "after a second", "stray key", "stray paste", "clipboard",
          "past its limits", "left held", "shortcut dead", "into Clept", "later-b", "later-back", "later-back, into A", "stopped", "left",
          "left, made after the switch", "left, unknown when", "late shift", "later-a", "kinds", "finder")
# What the control is known or expected to do wrong. V changed none of these.
KNOWN = {"later-b", "later-back", "stopped", "left", "left, made after the switch", "into Clept", "late shift"}
STUDY = "study::paste_study"
UNREADABLE = (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError, RecursionError)


# ---- the record around a program, written by run.sh and keys.py --------------------------------

LOG = re.compile(r"\nrunning 1 test\ntest (?P<name>\S+) \.\.\. (?P<noise>(?:.*\n)*?)(?P<end>ok|FAILED)\n(?P<why>(?:.*\n)*?)"
                 r"\ntest result: (?P<result>ok\. 1 passed; 0 failed|FAILED\. 0 passed; 1 failed); 0 ignored; 0 measured; \d+ filtered out; "
                 r"finished in (?P<seconds>\d+\.\d\d)s\n\n")
FRAME = re.compile(r"test result:|running \d+ tests?\b|\btest \S+ \.\.\.|^\s*(?:ok|FAILED)\s*$", re.M)


def outcome(log, code, test):
    """(passed, seconds). Raises unless the whole log is this one test and the exit of the program says the same."""
    said = LOG.fullmatch(log)
    if not said or said["name"] != test or FRAME.search(said["noise"]) or FRAME.search(said["why"]):
        raise ValueError("the log is not one test with one result")
    passed = said["end"] == "ok"
    if passed != said["result"].startswith("ok") or code != (0 if passed else 101) or passed and said["why"]:
        raise ValueError("the log and the exit disagree")
    return passed, float(said["seconds"])


def strict(text):
    """JSON without a name given twice, of which one would hide the other, and without NaN."""
    def once(pairs):
        if len({name for name, _ in pairs}) != len(pairs):
            raise ValueError("a name is there twice")
        return dict(pairs)
    def no(word):
        raise ValueError(f"{word} is no number")
    return json.loads(text, object_pairs_hook=once, parse_constant=no)


def whole(*values):
    return all(type(value) is int and value >= 0 for value in values)


def held(keys, but=0):
    """Whether keyboard() of study.rs saw a modifier or one of the keys that Clept or the study use. None when it was not written down."""
    if type(keys) is not list or len(keys) != 4 or not whole(*keys):
        return None
    return bool((keys[0] | keys[1]) & MODIFIERS & ~but or keys[2] or keys[3])


class Record:
    """What the shell wrote around one start of one program."""

    def __init__(self, base, hashes, test):
        self.problems, self.faults, self.passed, self.times, self.seconds = [], [], None, None, 0
        read = {}
        for ending in ("found", "act", "before", "program", "log", "exit", "after"):
            try:
                read[ending] = base.with_name(f"{base.name}.{ending}").read_text()
            except UNREADABLE as why:
                self.problems.append(f"no whole record: {why!r}")
        # Each by itself, so that a missing file does not hide what another one saw.
        seen = {name: self.keys(name, read[name]) for name in ("found", "before", "after") if name in read}
        try:
            # Of Clept, the test and what else took part, before the start and again after the end.
            if None in hashes or [line.split("  ")[0] for line in read["program"].splitlines()] != hashes * 2:
                self.problems.append("another program than planned, or it changed")
            act = strict(read["act"])
            if act["how"] != "clear" or act["posted"] != [[CMD_KEY, 0, 0]]:
                self.problems.append("not let go of Cmd as planned")
            times = [seen["found"]["at"], seen["found"]["end"], act["at"], seen["before"]["at"], seen["before"]["end"], seen["after"]["at"], seen["after"]["end"]]
            if not whole(*times) or times != sorted(times):
                self.problems.append("the clock of the shell went back")
            else:
                self.times = times[4], times[5]
            if seen["before"]["running"] != []:
                self.problems.append("another Clept, receiver or TextEdit was still open")
            self.passed, self.seconds = outcome(read["log"], int(read["exit"]), test)
        except UNREADABLE as why:
            self.problems.append(f"no whole record: {why!r}")

    def keys(self, name, text):
        try:
            seen = strict(text)
            flags = [seen["hid"]["flags"], seen["session"]["flags"], seen["new_v"]]
            keys = [seen["hid"]["keys"], seen["session"]["keys"]]
            if any(type(one) is int and one & MODIFIERS for one in flags) or any(keys):
                # Before the first program nothing of Clept has run, and what a program leaves is in its own `after`.
                (self.faults if name == "after" else self.problems).append("left held" if name == "after" else f"keys were held {name} the start")
            if not whole(*flags) or not all(type(one) is list for one in keys):
                self.problems.append(f"the keys {name} the start or end were not written down")
            return seen
        except UNREADABLE as why:
            self.problems.append(f"no whole record: {name}: {why!r}")
            return {}


# ---- what the study wrote ------------------------------------------------------------------------

def expected(rounds):
    """Every row of a block in its order."""
    rows = [("begin", None), ("clocks", None)]
    rows += [("timing", CELLS[(at + turn * 3) % len(CELLS)]) for turn in range(rounds) for at in range(len(CELLS))]
    rows += [("timing", "return-900"), ("timing", "held"), ("probe", None)]
    rows += [row for after in (0, 10, 20) for row in (("reopened", after), ("left", after), ("late-shift", None))]
    rows += [("kinds", cell) for cell in KINDS] + [("finder", None)]
    return rows + [("later-b", None), ("later-back", None), ("stopped", None)] * 3 + [("later-a", None), ("end", None)]


WORD = "[A-Za-z0-9%]*"
LINE = re.compile(r"(?P<time>\d+) (?:keyboard (?P<keyboard>on|off)|(?P<ready>ready)|(?P<typed>typed)"
                  r"|key (?P<what>down|up|flags) (?P<key>\d+) (?P<flags>[0-9a-f]+) (?P<made>\d+) (?P<raw>[0-9a-f]+) (?P<pid>-?\d+) (?P<state>-?\d+)"
                  r"|paste (?P<paste>[thrpf]*) entered=(?P<entered>\d+)"
                  rf"|pasted (?P<pasted>[thrpf]*) kept=(?P<kept>[01]) bold=(?P<bold>[01]) width=(?P<width>\d+) files=(?P<files>{WORD}) text=(?P<text>{WORD}))", re.A)
# In something that cannot be read: that a V, a paste or a letter came.
SIGN = re.compile(r"paste|typed|key down 9\b")


class Got:
    """What one receiver wrote. A line that cannot be read makes the check useless, and what the others say still counts."""

    def __init__(self, lines, menu=None, own=None):
        # A command is one Cmd+V: when it was made and arrived. A paste has the command it came from, if any.
        self.commands, self.pastes, self.ups, self.clocks, self.shifts, self.keyboard = [], [], [], [], [], []
        self.strays = self.leaks = self.vague = 0
        self.problems, times = [], []
        if type(lines) is not list:
            self.problems.append("a receiver's lines are missing")
            self.vague += bool(SIGN.search(json.dumps(lines)))
            lines = []
        waiting, started = None, None
        for text in lines:
            line = LINE.fullmatch(text) if type(text) is str else None
            if not line:
                self.problems.append(f"unknown line {text!r}")
                self.vague += bool(SIGN.search(str(text)))
                continue
            time = int(line["time"])
            times.append(time)
            if line["keyboard"]:
                self.keyboard.append((time, line["keyboard"] == "on"))
            elif line["typed"]:
                self.strays += 1
            elif line["paste"] is not None:
                if started or not waiting:
                    self.unpaired("a paste without its Cmd+V or its end")
                # The rule is about when `paste:` began. The time in front was taken after a question to the clipboard.
                started = dict(command=waiting, time=int(line["entered"]), noted=time, has=line["paste"])
                waiting = None
                if started["command"] and started["time"] < started["command"]["arrived"]:
                    self.problems.append("a paste began before its Cmd+V arrived")
                if started["time"] > time:
                    self.problems.append("a paste began after it was noted")
            elif line["pasted"] is not None:
                if not started or started["has"] != line["pasted"]:
                    self.unpaired("a paste without its beginning")
                    started = started or dict(command=None, time=time, noted=time)
                self.pastes.append(started | dict(has=line["pasted"], kept=line["kept"] == "1", bold=line["bold"] == "1", width=int(line["width"]),
                                                  files=unquote(line["files"]), text=unquote(line["text"])))
                started = None
            elif line["what"]:
                what, key, flags, made, raw, pid, state = line["what"], int(line["key"]), int(line["flags"], 16), int(line["made"]), int(line["raw"], 16), int(line["pid"]), int(line["state"])
                if made > time:
                    self.problems.append("a key arrived before it was made")
                if (pid, state) not in ((menu, 0), (own, 1)):
                    self.problems.append("a key that is neither from this Clept nor from the study")
                clept = pid != own
                if what == "down" and key == V and (flags | raw) & CMD:
                    if waiting:
                        self.unpaired("a Cmd+V without a paste")
                    waiting = dict(made=made, arrived=time)
                    self.commands.append(waiting)
                    if not clept:
                        self.problems.append("a Cmd+V that is not from this Clept")
                    if flags != CMD or raw != CMD:
                        # With Shift or Option it is another command in most programs.
                        self.problems.append("a Cmd+V with other flags")
                        self.strays += clept
                elif what == "up" and key == V and clept:
                    self.ups.append((made, flags | raw))
                elif key == V:
                    # The study's own Ctrl+Option+V, which macOS takes before any program.
                    self.leaks += 1
                    self.strays += clept
                elif key == F13 and what != "flags" and not clept:
                    self.clocks.append((what, made, time, flags, raw))
                elif key == SHIFT_KEY and what == "flags" and not clept:
                    self.shifts.append((made, flags))
                elif what == "down" or clept:
                    # Return in a receiver, or anything else that Clept pressed. A key of the study can go up here when the list took its down.
                    self.strays += 1
        if times != sorted(times):
            self.problems.append("a receiver's clock went back")
        self.first, self.last = min(times, default=math.inf), max(times, default=0)
        if started:
            self.unpaired("a paste without its end")
        if waiting:
            self.unpaired("a Cmd+V without a paste")
        # Whatever it was, something reached this program.
        self.count = max(len(self.commands), len(self.pastes), self.vague)

    def unpaired(self, why):
        self.problems.append(why)
        self.strays += 1

    def lags(self, which="time"):
        """Milliseconds from when a Cmd+V was made to its paste."""
        return [(paste[which] - paste["command"]["made"]) / MS for paste in self.pastes if paste["command"]]

    def names(self):
        return [name(paste) for paste in self.pastes]

    def has(self, had, time):
        """Whether it had the keyboard then, by its own word."""
        return next((on for at, on in reversed(self.keyboard) if at <= time), had)

    def turned(self, on, start, end):
        return any(way is on and start <= time <= end for time, way in self.keyboard)


def name(paste):
    """What was pasted, or a description of what should not be."""
    has, text = paste["has"], paste["text"]
    if paste["files"]:
        return "files" if paste["files"] == "first.txt/second.txt" and text else f"files {paste['files']} {text!r}"
    if "p" in has:
        size = {2: "picture", 1600: "photo"}.get(paste["width"])
        return size if size and text == "\ufffc" else f"picture {paste['width']} {text!r}"
    if text == "rich":
        if paste["bold"] and "h" in has and "r" in has:
            return "rich"
        return "plain" if not paste["bold"] and not set("hr") & set(has) else f"half rich {has}"
    return text


class Look:
    """One row. `third` is the text that a pick of the third has to give, None where that is not known."""

    # Every time that a scene can have.
    TIMES = ("down", "gone", "up", "let_go", "shortcut", "opened", "closed", "picked", "clicked", "moved", "back_at", "back", "resumed", "shift_down", "shift_up")

    def __init__(self, row, menu, own, third):
        self.row, self.third, self.faults, self.problems, self.proofs = row, third, [], [], []
        self.scene, self.cell = (row.get(one) if type(row.get(one)) is str else repr(row.get(one)) for one in ("scene", "cell"))
        self.a, self.b = (Got(row.get(who), menu, own) for who in "ab")
        # What Clept's own history had there. When that is no text of the study, the known one counts. A row that is missing before this one can
        # shift the known one, and that is a fault of the check and never of Clept.
        own_text = row.get("expect" if self.scene == "timing" else "first")
        self.want = own_text if own_text in TEXTS else third
        between = row.get("between")
        if type(between) is not list or len(between) != 2:
            self.problems.append("what came before the scene is missing")
            between = [between] if between else []
        self.between = [Got(lines, menu, own) for lines in between]
        # Each by itself: what one of them cannot read keeps no other from its fault. Who got something comes first and needs nothing else.
        steps = [self.strangers, self.keys, self.record]
        if self.scene not in ("begin", "end", "clocks", "aborted"):
            steps += [self.release, self.limits, self.clipboard]
        # By its name, and never by what else a row says, or a made-up one could reach any of these.
        own_step = {"clocks": self.clocks, "timing": self.timing, "probe": self.probe, "reopened": self.reopened, "left": self.left, "late-shift": self.late_shift,
                    "kinds": self.kinds, "finder": self.finder, "later-b": self.later, "later-back": self.later, "later-a": self.later, "stopped": self.stopped}
        if self.scene in own_step:
            steps.append(own_step[self.scene])
        elif self.scene not in ("begin", "end", "aborted"):
            self.problems.append(f"unknown scene {self.scene!r}")
        for step in steps:
            try:
                step()
            except UNREADABLE as why:
                self.problems.append(f"cannot be read: {why!r}")
        if self.problems:
            self.proofs = []

    # ---- helpers

    def time(self, name):
        time = self.row.get(name)
        if not whole(time):
            raise ValueError(f"no {name}")
        return time

    def fault(self, what, count=1):
        self.faults += [what] * int(count)

    def problem(self, what, wrong=True):
        if wrong:
            self.problems.append(f"{self.scene}: {what}")

    def order(self, *names):
        """Whether all of these are there and in this order."""
        times = [self.row.get(name) for name in names]
        if not whole(*times):
            self.problem(f"no {next(name for name, time in zip(names, times) if not whole(time))}")
            return False
        self.problem(f"not in the order {', '.join(names)}", times != sorted(times))
        return times == sorted(times)

    def within(self, what, start, end, ms):
        self.problem(f"{what} took {(end - start) / MS:.0f} ms, over {ms}", end - start > ms * MS)

    def watched(self, since, ms):
        """That a paste which came too late, or once too often, had this long to show."""
        self.problem(f"watched for {(self.time('over') - since) / MS:.0f} ms, not {ms}", self.time("over") - since < ms * MS)

    def early(self, time):
        """The post, the arrival and the paste must each come after it, whoever got them."""
        got = (self.a, self.b)
        self.fault("before release", any(command["made"] < time for one in got for command in one.commands) or any(paste["time"] < time for one in got for paste in one.pastes))

    def exactly_one(self, want):
        got = self.a.names()
        self.fault("lost", not got)
        self.fault("twice", len(got) > 1)
        self.fault("wrong content", want is not None and any(one != want for one in got))
        self.problem("it is not known what had to come", want is None)

    # ---- what every row has

    def strangers(self):
        """What came to someone who may never get it. This needs nothing of the row but its lines."""
        for got in self.between:
            self.fault("stray paste", got.count)
        self.fault("stray key", sum(got.strays for got in (self.a, self.b, *self.between)))
        if self.scene in ("begin", "end", "clocks", "aborted"):
            # An aborted scene can have pasted into A. That is shown, and B may never get anything.
            self.fault("stray paste", self.b.count + (self.a.count if self.scene != "aborted" else 0))
            return
        if self.b.count:
            self.fault(self.scene if self.scene in ("later-b", "later-back", "stopped", "left") else "wrong program")
        if self.scene == "left":
            # Made before B had the keyboard: it was on its way when the user clicked, and is only "left". Made after that, it is a fault for the
            # user as well. When nobody can tell, it is not excused.
            had = self.row.get("had")
            sure = type(had) is list and len(had) == 2 and type(had[1]) is bool and not self.b.problems
            for command in self.b.commands if sure else ():
                self.fault("left, made after the switch", self.b.has(had[1], command["made"]))
            self.fault("left, unknown when", self.b.count if not sure else self.b.count - len(self.b.commands))
        if self.scene == "finder":
            self.fault("wrong program", self.a.count > 0)
        if self.scene == "stopped":
            self.fault("stopped", self.a.count > 0)
        if self.scene == "timing" and self.cell == "held":
            self.fault("after a second", self.a.count > 0)

    def keys(self):
        # Read before the study let go of anything. In late-shift the study itself holds Shift at that moment.
        states = [held(self.row.get("keys"))]
        if self.scene in (*LATER, "probe", "reopened", "late-shift"):
            states.append(held(self.row.get("left_held"), SHIFT if self.scene == "late-shift" else 0))
        # V goes up with what was held before, and that is never Cmd.
        ups = [up for got in (self.a, self.b, *self.between) for up in got.ups]
        self.fault("left held", any(states) or any(flags & CMD for _, flags in ups))
        self.problem("the keys were not written down", None in states)
        self.problem("keys were still held when the next scene began", held(self.row.get("clean")) is not False)
        self.problem("V went up with other keys held", any(flags & MODIFIERS & ~CMD & ~(SHIFT if self.scene == "late-shift" else 0) for _, flags in ups))
        # Each V down has its own V up, before the next V down. In `left` the two can reach different programs.
        ups, downs = sorted(made for made, _ in ups), sorted(command["made"] for got in (self.a, self.b, *self.between) for command in got.commands)
        self.problem("a V did not go up again, or one too often",
                     len(ups) != len(downs) or any(not down <= up <= after for down, up, after in zip(downs, ups, [*downs[1:], math.inf])))

    def record(self):
        all_ = (self.a, self.b, *self.between)
        self.problems += [why for got in all_ for why in got.problems]
        self.problem("a receiver lost text it had", not all(paste["kept"] for got in all_ for paste in got.pastes))
        self.problem("the shortcut reached a receiver", any(got.leaks for got in all_))
        self.problem(f"the run broke off: { {name: self.row.get(name) for name in ('keys', 'menu', 'picker', 'children', 'windows')} }. "
                     f"A had {self.a.names()}, B had {self.b.names()}", self.scene == "aborted")
        start, over, read = self.time("start"), self.time("over"), self.time("read")
        self.problem("its own times are not in order", not start <= over <= read)
        self.problem("a line lies outside its scene", min(self.a.first, self.b.first) < start or max(got.last for got in all_) > read
                     or max((got.last for got in self.between), default=0) >= start)
        for name in self.TIMES:
            time = self.row.get(name)
            self.problem(f"{name} lies outside its scene", time is not None and not (whole(time) and start <= time <= over))
        had = self.row.get("had")
        self.problem("who had the keyboard or the clipboard was not written down", type(had) is not list or [type(one) for one in had] != [bool, bool]
                     or type(self.row.get("clipboard")) is not str)
        if self.scene not in ("begin", "end", "clocks", "aborted"):
            self.problem("the wrong program had the keyboard at the start", self.row.get("had") != ([False, False] if self.scene == "finder" else [True, False]))

    def release(self):
        if self.scene != "stopped":
            self.early(self.time("up"))

    def limits(self):
        if self.scene in ("timing", *QUICK) and self.scene != "reopened":
            # Not a speed. By Clept's own limits it gives up before this, so a later one can surprise the user.
            late = max(self.time("up"), self.time("gone")) + GIVES_UP_MS * MS
            self.fault("past its limits", any(command["made"] > late for got in (self.a, self.b) for command in got.commands))

    def clipboard(self):
        """What the last item leaves there."""
        if self.scene in ("timing", *QUICK):
            want = self.want
            if self.scene == "reopened":
                want = self.row["second"]
        else:
            want = {"later-b": "one", "later-back": "one", "later-a": "one", "stopped": "photo", "finder": "files"}.get(self.scene)
            if self.scene == "kinds":
                last = KINDS[self.cell][-1]
                want = "rich" if last == "plain" else last
        self.fault("clipboard", want is not None and self.row["clipboard"] != want)

    # ---- the scenes

    def clocks(self):
        # The end of a post is not used: macOS can take the event before that or after it.
        self.problem("the wrong program had the keyboard at the start", self.row.get("had") != [True, False])
        self.problem("not the text that was copied last", self.row["clipboard"] != "one")
        posts, seen = self.row["posts"], self.a.clocks
        # By the exact marks that these keys have, and from the study. Any other line is a problem already.
        good = len(posts) == len(seen) == 40 and [one[0] for one in seen] == ["down", "up"] * 20 and all(
            whole(before, after) and before <= made <= arrived <= before + 100 * MS and before <= after and (flags, raw) == (FN, 0)
            for (before, after), (_, made, arrived, flags, raw) in zip(posts, seen))
        self.problem("the study, macOS and the receiver do not have one clock", not good or self.b.clocks != []
                     or posts != sorted(posts) or posts[0][0] < self.time("start") or posts[-1][1] > self.time("over"))

    def picks_third(self, field):
        self.problem("not the third of the known texts", self.third is None or self.row.get(field) != self.third)

    def shift_events(self, down, up):
        """When macOS had Shift go down and up, by A's own word. None when A does not tell."""
        shifts = self.a.shifts
        if [flags for _, flags in shifts] != [SHIFT, 0] or not down <= shifts[0][0] <= down + 50 * MS or not up <= shifts[1][0] <= up + 50 * MS:
            self.problem("Shift did not go down and up in A when the study says so")
            return None
        return shifts[0][0], shifts[1][0]

    def timing(self):
        if self.cell != "held":
            self.exactly_one(self.want)
        self.picks_third("expect")
        self.problem("a key was not down when it was to be let go", self.row.get("held") is not True)
        self.problem("Clept asked something", self.row.get("asks") is not False)
        down, gone, up = (self.time(one) for one in ("down", "gone", "up"))
        self.order("start", "down", "gone")
        self.order("up", "let_go")
        self.within("until the list was gone", down, gone, FRONT_MS)
        if self.cell == "mouse":
            aim = down
        elif self.cell in AFTER_PRESS:
            aim = down + AFTER_PRESS[self.cell] * MS
        else:
            aim = gone + AFTER_CLOSE[self.cell] * MS
        self.problem("a key was let go too early", up < aim)
        # Or a row without a paste, as for `held`, would prove nothing.
        self.problem("the list did not take the keyboard from A and give it back", not self.a.turned(False, self.time("start"), down) or not self.a.turned(True, down, self.time("over")))
        self.within("letting go after its time", aim, up, LATE_RELEASE_MS)
        if self.cell in ("shift-80", "shift-400"):
            shift = self.shift_events(down, up)
            if shift:
                self.early(shift[1])
        if self.cell == "return-900":
            # Or it proves nothing about the second.
            self.within("until the key was let go", gone, up, 950)
        if self.cell == "held":
            self.problem("the key was not held for longer than Clept waits", up - gone < 1100 * MS)
            self.watched(max(up, gone), 1400)
        else:
            self.watched(max(up, gone, *(paste["time"] for paste in self.a.pastes)), 250 if self.a.pastes else 1400)

    def probe(self):
        self.exactly_one(self.want)
        self.fault("shortcut dead", self.row["opened"] is None)
        self.picks_third("first")
        self.order("start", "up", "gone", "shortcut")
        self.within("until the list was gone", self.time("up"), self.time("gone"), FRONT_MS)
        if self.row["opened"] is not None and self.order("shortcut", "opened"):
            # The study looks for 1.5 s.
            self.within("until the list opened", self.time("shortcut"), self.time("opened"), 1600)
        self.problem("the paste came after the shortcut", any(paste["time"] > self.time("shortcut") for paste in self.a.pastes))

    def after_quick(self, step, after):
        """The user's next step, so many ms after the list was gone."""
        self.order("start", "up", "gone", step)
        self.within("until the list was gone", self.time("up"), self.time("gone"), FRONT_MS)
        self.problem("too early", self.time(step) < self.time("gone") + after * MS)
        self.within(f"until {step}", self.time("gone") + after * MS, self.time(step), 10)
        self.picks_third("first")

    def reopened(self):
        first, second, picked = self.want, self.row["second"], self.time("picked")
        self.fault("into Clept", second == self.row.get("first"))
        # By when it was made. One that was on its way when the second was picked belongs to the first.
        def made(paste):
            return paste["command"]["made"] if paste["command"] else paste["time"]
        before = [name(paste) for paste in self.a.pastes if made(paste) < picked]
        later = [name(paste) for paste in self.a.pastes if made(paste) >= picked]
        self.fault("twice", len(before) > 1 or len(later) > 1)
        self.fault("lost", not later)
        self.fault("wrong content", any(one != first for one in before) or any(one != second for one in later))
        self.after_quick("shortcut", self.row["after"])
        if self.order("shortcut", "opened", "picked"):
            self.within("until the list opened again", self.time("shortcut"), self.time("opened"), 1100)
            self.problem("picked before the first could have been typed", picked - self.time("opened") < 1200 * MS)
        self.watched(picked, 1000)

    def left(self):
        got = self.a.names() + self.b.names()
        self.fault("twice", len(got) > 1)
        self.fault("wrong content", any(one != self.want for one in got))
        self.after_quick("clicked", self.row["after"])
        if self.order("clicked", "moved"):
            self.moved_to(self.b, "clicked", "moved")
            self.stays(self.b, self.a, "clicked", [True])
            self.watched(self.time("moved"), 1000)

    def late_shift(self):
        self.exactly_one(self.want)
        self.after_quick("shift_down", 5)
        self.problem("Shift was not really down", self.row.get("held") is not True)
        down, up = self.time("shift_down"), self.time("shift_up")
        # By the study's own clock from when it posted, and by macOS's from when it had the key.
        self.problem("Shift was held for less than 100 ms", up - down < 100 * MS)
        self.within("until Shift was let go", self.time("gone"), up, 950)
        events = self.shift_events(down, up)
        if events:
            self.problem("macOS had Shift down for less than 95 ms", events[1] - events[0] < 95 * MS)
            up = events[1]
        self.fault("late shift", sum(down <= command["made"] < up for command in self.a.commands))
        if self.a.commands:
            self.proofs += ["late shift reached"] * (self.a.commands[0]["made"] > down)
        self.watched(self.time("shift_up"), 1000)

    def moved_to(self, got, start, end):
        """That a click really moved the keyboard there, by that program's own word."""
        self.problem("the clicked program did not get the keyboard", not got.turned(True, self.time(start), self.time(end)))

    def turns(self, got, start):
        return [(time, on) for time, on in got.keyboard if time >= self.time(start)]

    def stays(self, got, other, start, way):
        """That from `start` to the end of the row it had exactly these turns, and that the other one had no keyboard from the first of them on."""
        own = self.turns(got, start)
        since = own[0][0] if own else 0
        self.problem("the clicked program did not keep the keyboard", [on for _, on in own] != way or other.turned(True, since, math.inf)
                     or other.has(other is self.a, since + HANDOFF_MS * MS))

    def a_without(self, until):
        self.problem("A still had the keyboard, or got it back", self.a.has(True, self.time("shortcut")) or self.a.turned(True, self.time("clicked"), until))

    def list_over(self, got, start, had):
        """That the list opened over this program: it had the keyboard at the shortcut and gave it to the list."""
        self.problem("the list did not open over the clicked program", not got.has(had, self.time(start)) or not got.turned(False, self.time(start), self.time("closed")))

    def later(self):
        elsewhere, back = self.scene != "later-a", self.scene == "later-back"
        # The study writes null for a step that this scene does not have. One that is not there at all was lost.
        self.problem("moved or back is missing or not of this scene", any(name not in self.row or (self.row[name] is None) == has for name, has in (("moved", elsewhere), ("back", back))))
        got, other = self.a.names(), self.b.names()
        # Of these two it is known what they have to be, whatever else went wrong.
        self.fault("lost", not got)
        self.fault("wrong content", got[:1] not in ([], ["picture"]))
        self.fault("twice", len(got) + len(other) > 2 or got[:2] == ["picture", "picture"])
        self.fault("wrong content", any(one != "one" for one in other))
        if self.scene == "later-b":
            self.fault("wrong content", len(got) > 1)
        elif back:
            self.fault("later-back, into A", len(got) > 1)
        else:
            self.fault("later-a", got != ["picture", "one"])
        # The known fault needs the list to have opened over B. Anything that B gets before is another one.
        opened = self.row.get("opened") if whole(self.row.get("opened")) else math.inf
        if elsewhere:
            self.fault("wrong program", any(command["made"] < opened for command in self.b.commands) or any(paste["time"] < opened for paste in self.b.pastes))
        elif len(self.a.commands) > 1:
            self.fault("later-a", self.a.commands[-1]["made"] < opened)
        if got[:1] != ["picture"]:
            self.problem("the first item was not the picture")
            return
        first = self.a.pastes[0]["time"]
        self.problem("the first item came after the click", first > self.time("clicked"))
        order = ["start", "up", "clicked", *["moved"] * elsewhere, "shortcut", "opened", "closed", "back_at", *["back"] * back]
        if not self.order(*order):
            return
        # Between the items lie 500 ms, and Clept waits 500 ms more for the program to be in front.
        self.within("until the list opened again", first, self.time("opened"), 450)
        self.within("until all was done", first, self.time("back" if back else "closed"), 900)
        self.watched(self.time("back" if back else "closed"), 2100)
        if elsewhere:
            self.moved_to(self.b, "clicked", "moved")
            self.list_over(self.b, "shortcut", False)
            self.a_without(self.time("back_at") if back else math.inf)
            if back:
                self.moved_to(self.a, "back_at", "back")
                self.stays(self.a, self.b, "back_at", [True])
                # Between the end of the list and the click on A it can have the keyboard once more.
                self.problem("B had the keyboard more often than planned", [on for _, on in self.turns(self.b, "clicked")] not in ([True, False], [True, False] * 2))
            else:
                self.stays(self.b, self.a, "clicked", [True, False, True])
        else:
            self.list_over(self.a, "shortcut", True)
            self.stays(self.a, self.b, "clicked", [False, True])
            self.problem("B had the keyboard", self.b.turned(True, self.time("clicked"), math.inf))
        if "wrong program" not in self.faults:
            self.proofs += [f"{self.scene} reached"] + [self.scene] * (elsewhere and other == ["one"])

    def stopped(self):
        got = self.a.names() + self.b.names()
        self.fault("twice", len(got) > 1)
        self.fault("wrong content", any(one != "photo" for one in got))
        self.fault("wrong program", any(command["made"] < self.time("resumed") for command in self.b.commands))
        self.problem("the menu process was not stopped", type(self.row.get("state")) is not str or not self.row["state"].startswith("T"))
        if self.order("start", "gone", "clicked", "moved", "shortcut", "resumed", "opened", "closed"):
            self.within("from going on until the list closed", self.time("resumed"), self.time("closed"), 500)
            self.moved_to(self.b, "clicked", "moved")
            self.list_over(self.b, "resumed", False)
            self.a_without(math.inf)
            self.stays(self.b, self.a, "clicked", [True, False, True])
            self.watched(self.time("closed"), 1800)
            self.proofs += ["stopped"] * (self.b.names() == ["photo"])

    def kinds(self):
        want = KINDS[self.cell]
        self.fault("kinds", self.a.names() != want)
        self.fault("twice", len(self.a.pastes) > len(want))
        self.watched(max(self.time("up"), *(paste["time"] for paste in self.a.pastes)), 2100)

    def finder(self):
        self.fault("finder", self.row["files"] != [["first.txt", "first"], ["second.txt", "second"]])
        self.watched(self.time("up"), 800)


def salvage(text):
    """The faults in a row that is no whole JSON: whether B, or anyone outside a scene, got something."""
    b, between = re.findall(r'"b"\s*:\s*([^\]]*)', text), re.findall(r'"between"\s*:(.*)', text)
    return ["wrong program"] * any(SIGN.search(one) for one in b) + ["stray paste"] * any(SIGN.search(one) for one in between)


class Block:
    """One start of one build, with the record around it. `builds` has the hash of each build by its name."""

    def __init__(self, base, arm, tests, rounds, builds, launch_services=False, planned=True):
        self.problems, self.faults, self.proofs, self.rows, self.where = [], Counter(), Counter(), [], []
        # Also when only the name of the file or only the block itself says so.
        self.candidate = "candidate" in (arm, base.name.split("-")[-1])
        self.record = Record(base, [builds.get(arm), tests, *RECEIVERS], STUDY)
        self.problems += [f"{base.name}: {why}" for why in self.record.problems]
        self.faults.update(self.record.faults)
        self.where += [f"{base.name} after the end: {fault}" for fault in self.record.faults]
        if self.record.passed is False:
            self.problems.append(f"{base.name}: the study failed")
        path = base.with_name(f"{base.name}.jsonl")
        try:
            lines = path.read_text().splitlines()
        except UNREADABLE as why:
            self.problems.append(f"{path.name} is missing: {why!r}")
            lines = []
        parsed = []
        for line in lines:
            try:
                row = strict(line)
                parsed.append((row, None) if type(row) is dict else (None, "is no row"))
            except UNREADABLE as why:
                parsed.append((None, f"cannot be read: {why!r}"))
        begin = parsed[0][0] or {} if parsed else {}
        pids = begin.get("pids")
        if type(pids) is not list or len(pids) != 4 or not whole(*pids) or len(set(pids)) != 4:
            self.problems.append(f"{path.name} does not say which processes took part")
            pids = [None] * 4
        texts, last, wrote = list(TEXTS), 0, {"a": [], "b": []}
        has = {"a": False, "b": False}
        for number, (line, (row, why)) in enumerate(zip(lines, parsed), 1):
            scene = f"{row.get('scene')} {row.get('cell', row.get('after', ''))}" if row else ""
            if row is None:
                faults, problems = salvage(line), [why]
            else:
                third = texts[2] if row.get("scene") in ("timing", *QUICK) else None
                look = Look(row, pids[0], pids[1], third)
                faults, problems = look.faults, look.problems
                self.proofs.update(look.proofs)
                self.rows.append((row, look.a, look.b))
                # Every pick moves its text to the top, pasted or not.
                if third:
                    texts = [third, *texts[:2]]
                    if row.get("scene") == "reopened" and row.get("second") != third:
                        if row.get("second") != texts[1]:
                            problems.append("the second pick was not the text below the first")
                        texts = [texts[1], texts[0], texts[2]]
                # After everything of the row before was read.
                start, read = row.get("start"), row.get("read")
                if not whole(start, read) or start <= last:
                    problems.append("the clock of the study went back")
                elif row.get("scene") == "end" and start - last < 1600 * MS:
                    problems.append("the end was not waited for")
                last = read if whole(read) else last
                # Nobody copies after the last scene.
                if row.get("scene") == "end" and len(self.rows) > 1 and row.get("clipboard") != self.rows[-2][0].get("clipboard"):
                    faults.append("clipboard")
                between = row.get("between") if type(row.get("between")) is list and len(row["between"]) == 2 else [[], []]
                for at, who in enumerate("ab"):
                    before, own = (one if type(one) is list else [] for one in (between[at], row.get(who)))
                    wrote[who] += before + own
                    turns = Got(before).keyboard
                    has[who] = turns[-1][1] if turns else has[who]
                    # While the first row is written the receivers' windows are still coming.
                    if number > 1 and (type(row.get("had")) is not list or row["had"][at:at + 1] != [has[who]]):
                        problems.append("the receivers do not say who had the keyboard at the start")
                    turns = Got(own).keyboard
                    has[who] = turns[-1][1] if turns else has[who]
            self.faults.update(faults)
            self.where += [f"{path.name}:{number} {scene}: {fault}" for fault in faults]
            self.problems += [f"{path.name}:{number} {scene}: {why}" for why in problems]
        self.whole_logs(base, wrote, pids)
        have = [(row.get("scene"), row.get("cell", row.get("after"))) for row, _, _ in self.rows]
        self.picks = [(row, a) for row, a, _ in self.rows if row.get("scene") == "timing"]
        if launch_services:
            # When the first pastes nothing there is no second.
            wants = [[("begin", None), ("clocks", None), *[("timing", "return-80")] * times, ("end", None)] for times in (1, 3)]
            if have not in wants or (len(self.picks) == 1) != (not self.picks[0][1].pastes):
                self.problems.append(f"{path.name} does not have the planned rows")
        elif have != expected(rounds):
            self.problems.append(f"{path.name} does not have the planned rows in their order")
        program, end = str(begin.get("program")), self.rows[-1][0] if self.rows else {}
        self.candidate |= begin.get("arm") == "candidate" or "/candidate/" in program
        # What nobody planned counts against the candidate, unless all of it says that it was the control.
        self.candidate |= not planned and (arm, begin.get("arm"), begin.get("sha")) != ("control", "control", CONTROL)
        if (begin.get("arm"), begin.get("rounds"), begin.get("launch_services"), begin.get("sha")) != (arm, rounds, launch_services, builds.get(arm)) \
                or not program.endswith(f"/{arm}/Clept.app/Contents/MacOS/clept") or (end.get("program"), end.get("pids")) != (begin.get("program"), begin.get("pids")):
            self.problems.append(f"{path.name} ran something else than it says, or not to its end")
        if self.rows and self.record.times and self.record.passed is not None:
            start = begin.get("start")
            if not whole(start) or not self.record.times[0] <= start <= last <= self.record.times[1] or last - start > (self.record.seconds + 0.01) * 1000 * MS:
                self.problems.append(f"{path.name} does not lie within the time of its program")
        # Of every timed paste, the first one too.
        self.lags = [lag for _, a in self.picks for lag in a.lags()]
        self.noted = [lag for _, a in self.picks for lag in a.lags("noted")]

    def whole_logs(self, base, wrote, pids):
        """The rows against each receiver's own log. Nothing may be missing, doubled or changed, and nothing may come after the last row."""
        for who in "ab":
            name = f"{base.name}.{who}.log"
            try:
                text = base.with_name(name).read_text()
            except UNREADABLE as why:
                self.problems.append(f"{name} is missing: {why!r}")
                continue
            lines, rows = text.splitlines(), wrote[who]
            if not text.endswith("\n"):
                self.problems.append(f"{name} ends in the middle of a line")
            if lines[:len(rows)] == rows:
                rest = lines[len(rows):]
            else:
                self.problems.append(f"{name} and the rows are not the same")
                rest = list((Counter(lines) - Counter(one for one in rows if type(one) is str)).elements())
            got = Got(rest, pids[0], pids[1])
            # In A it can be the right paste of a row that is broken. After the last row there is none that it could belong to.
            if got.count and (who == "b" or lines[:len(rows)] == rows):
                fault = "wrong program" if who == "b" else "stray paste"
                self.faults[fault] += got.count
                self.where.append(f"{name}, in no row: {fault}")
            # After the last row only the study's own Cmd up can come.
            if any(not re.fullmatch(rf"\d+ (?:key flags {CMD_KEY} 0 \d+ 0 {pids[1]} 1|keyboard (?:on|off))", line) for line in rest):
                self.problems.append(f"{name} has lines that are in no row")


def lateness(pick):
    """Milliseconds from letting go to the right paste. A lost or wrong one counts as endless."""
    row, a = pick
    return (a.pastes[0]["time"] - row["up"]) / MS if a.names()[:1] == [row["expect"]] else LOST


def timed(blocks, cells):
    return [pick for block in blocks for pick in block.picks if pick[0].get("cell") in cells]


def p90(values):
    """The smallest value that at least 90 of 100 do not exceed."""
    return sorted(values)[math.ceil(0.9 * len(values)) - 1]


def table(blocks):
    for cell in (*CELLS, "return-900"):
        picks = timed(blocks, (cell,))
        late = [lateness(pick) for pick in picks]
        closed = [value + (row["up"] - row["gone"]) / MS for value, (row, _) in zip(late, picks)]
        print(f"    {cell:<11} n {len(late):>3}  release to paste: median {statistics.median(late):6.1f}  p90 {p90(late):6.1f}"
              f"  max {max(late):6.1f}   list gone to paste: median {statistics.median(closed):6.1f} ms")


def show(title, lines):
    if lines:
        print(f"  {title}:", *(f"\n    {line}" for line in lines), sep="")


def into_b(block):
    """For what B got: when it was made, when it arrived and when B had the keyboard, from the click on."""
    for row, _, b in block.rows:
        zero = next((row[one] for one in ("clicked", "start") if whole(row.get(one))), 0)
        turns = ", ".join(f"{'on' if on else 'off'} {(time - zero) / MS:.1f}" for time, on in b.keyboard) or "nothing"
        for paste in b.pastes:
            command = paste["command"]
            made = f"made {(command['made'] - zero) / MS:.1f}, arrived {(command['arrived'] - zero) / MS:.1f}, " if command else ""
            yield f"{row.get('scene')} {row.get('after', '')}: {name(paste)!r} {made}pasted {(paste['time'] - zero) / MS:.1f} ms after the click; B's keyboard: {turns}"


def slow(block):
    return any(not 0 <= lag <= POST_TO_PASTE_MS for lag in block.lags)


def kit_of(folder, names=KIT):
    return "".join(f"{hashlib.sha256((Path(folder) / name).read_bytes()).hexdigest()}  {name}\n" for name in names)


def machine(folder, order, rounds, builds, kit):
    """The blocks by build, those that Launch Services started, the reasons why the machine is of no use, blocks that should not be there, and
    what it says about itself."""
    problems, about = [], {}
    try:
        about = strict((folder / "environment.json").read_text())
        if about["permissions"] != {"post": True, "accessibility": True} or about["run_attempt"] != "1" or about["hosted"] != "github-hosted" \
                or about["machine"] != folder.name or not all(about[name] for name in ("system", "cpu", "image", "run_id", "sha", "runner")) \
                or not re.fullmatch("[0-9a-f]{64}", about["tests"]):
            problems.append("not a first attempt on a machine of GitHub that may press keys")
        if (folder / "kit.sha256").read_text() != kit:
            problems.append("another kit than this one")
        if (folder / "package.log").read_text() != "".join(f"{name}: OK\n" for name in PACKAGE):
            problems.append("the package was not checked")
    except UNREADABLE as why:
        problems.append(f"nothing is known about the machine: {why!r}")
        about = about if type(about) is dict else {}
    tests = about.get("tests")
    planned = [Block(folder / f"{at}-{arm}", arm, tests, rounds, builds) for at, arm in enumerate(order, 1)]
    blocks = {arm: [block for block, own in zip(planned, order) if own == arm] for arm in builds}
    normal = {arm: Block(folder / "launch-services" / arm, arm, tests, 1, builds, True) for arm in builds}
    bases = [folder / f"{at}-{arm}" for at, arm in enumerate(order, 1)] + [folder / "launch-services" / arm for arm in builds]
    known = {base.with_name(f"{base.name}.{ending}") for base in bases for ending in ENDINGS} | {folder / name for name in ABOUT}
    more = sorted(path for path in folder.rglob("*") if path.is_file() and path not in known)
    if more:
        problems.append(f"there are files that nobody planned: {', '.join(str(path.relative_to(folder)) for path in more[:5])}")
    # They prove nothing, but what went wrong in them still did.
    extra = [Block(path.with_suffix(""), path.stem.split("-")[-1], tests, rounds, builds, planned=False) for path in more if path.suffix == ".jsonl"]
    if not (folder / "done").is_file():
        problems.append("the run did not reach its end")
    turns = [block.record.times for block in [*planned, *normal.values()] if block.record.times]
    if any(before[1] > after[0] for before, after in zip(turns, turns[1:])):
        problems.append("the programs did not run one after the other as planned")
    for block in planned:
        problems += block.problems
        if slow(block):
            problems.append(f"a timed Cmd+V took {max(block.lags):.1f} ms to become a paste, not 0 to {POST_TO_PASTE_MS}")
    return blocks, normal, problems, extra, about


def launched(arm, block):
    """Whether the build pastes when Launch Services starts it: True, False, "nothing" when not one Cmd+V or paste came, as where macOS does
    not allow it, or None when the check itself failed."""
    show(f"Launch Services, {arm}, faults", block.where)
    show(f"Launch Services, {arm}, faults of the check", block.problems)
    if block.problems or slow(block):
        return None
    if not any(a.count or b.count for _, a, b in block.rows):
        return "nothing" if set(block.faults) == {"lost"} else False
    return not block.faults


def find(folder):
    """The machines. Everything counts, so that nothing beside them goes unseen."""
    return sorted(Path(folder).iterdir(), key=lambda path: path.name)


def pilot(folder):
    """(ready, whether the control pastes when Launch Services starts it, what the machine says about itself)."""
    found = find(folder)
    if [path.name for path in found] != ["0"]:
        print("PILOT NOT READY: expected the folder of machine 0 only")
        return False, None, {}
    blocks, normal, problems, _, about = machine(found[0], ["control"], ROUNDS, {"control": CONTROL}, kit_of(Path(__file__).parent))
    block, = blocks["control"]
    print("Pilot, control only: V without A+B")
    show("faults", block.where)
    show("into B", list(into_b(block)))
    show("faults of the check", problems)
    how = launched("control", normal["control"])
    bad = {fault: count for fault, count in block.faults.items() if fault not in KNOWN}
    count, lags = ROUNDS * len(CELLS) + 1, block.lags
    ready = {
        "every row is there and proves something": not problems,
        f"nothing went wrong but what is known {bad or ''}": not bad,
        f"each of {count} timed Cmd+V, the first too, became a paste in 0 to {POST_TO_PASTE_MS} ms": len(lags) == count and not slow(block),
        "the control fails later-b": block.proofs["later-b"] > 0,
        "Launch Services: right pastes, or nothing at all": how in (True, "nothing"),
    }
    for what, passed in ready.items():
        print("yes" if passed else "NO ", what)
    fit = all(ready.values())
    if fit:
        print(f"  Cmd+V to paste: first {lags[0]:.1f}, worst {max(lags):.1f} ms. Read after the question to the clipboard, as before: first"
              f" {block.noted[0]:.1f}, worst {max(block.noted):.1f} ms, {sum(lag > POST_TO_PASTE_MS for lag in block.noted)} over {POST_TO_PASTE_MS}")
        table([block])
        for what in ("later-back", "stopped", "late shift", "left", "left, made after the switch", "into Clept"):
            print("yes" if block.faults[what] else "no ", f"the control fails {what} (only informs)")
        print("NORMAL START:", "pastes" if how is True else "NOT TESTED, not one Cmd+V came")
    print("PILOT", "READY" if fit else "NOT READY: mend the check, change no limit")
    return fit, how is True, about


if __name__ == "__main__":
    if sys.argv[1:2] != ["pilot"] or len(sys.argv) != 3:
        sys.exit("usage: judge.py pilot EVIDENCE")
    sys.exit(not pilot(sys.argv[2])[0])
