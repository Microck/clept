"""Decides about the rows by contract-1.md to contract-3.md. The drivers only wrote down what happened; all is worked out again here.

usage: judge.py x11|sway <evidence folder>   ends with 0 for PASS, 1 for NO and 2 for INVALID
       judge.py plan x11|sway                prints the rows in their order: name, row and build
"""
import functools
import hashlib
import itertools
import json
import re
import runpy
import sys
import traceback
from pathlib import Path

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "inputs.json").read_text())
KB = 1024
SHIFT, ENTER, CTRL, V = 50, 36, 37, 55
SHIFT_BIT, CTRL_BIT, LOCKS = 1, 4, 2 | 16
PART = 256 * 1024
PNG, TEXT, HTML = "image/png", "UTF8_STRING", "text/html"
TEXTS = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"]
OWN = "application/x-clept"
PAIRED = ["base", "new", "new", "base", "base", "new"]
TWICE = ["base", "new", "new", "base"]
X11 = [(row, arm) for row in ("one", "three", "text") for arm in PAIRED] + [(row, arm) for row in ("readers", "order") for arm in TWICE]
SWAY = [("sway", arm) for arm in TWICE]
# In N, from the plan: a moment, then base and new.
MOMENTS = {
    "one": {"write-1": (2, 1), "after": (1, 1)},
    "three": {"write-1": (4, 3), "write-2": (4, 2), "after": (1, 1)},
    "text": {"write-1": (0, 0), "after": (0, 0)},
}
PEAKS = {"one": (2, 1), "three": (5, 3)}
# How much less new has to hold.
GAINS = {("one", "write-1"): 0.9, ("three", "write-1"): 0.9, ("three", "write-2"): 1.8}
PEAK_GAINS = {"one": 0.9, "three": 1.8}
STEPS = {"a": 1, "b": 2, "c": 3, "c-read": 3, "copied": 2, "closed": 1, "finished": 0}
# The history of each row, its newest clip first, and the names of the fixtures.
CLIPS = {"one": ["a"], "three": ["a", "b", "c"], "text": ["rich"], "readers": ["a", "b", "c", "part", "more", "rich"], "order": ["a", "b", "c"], "sway": ["a", "b", "c"]}
FIXTURES = {("rich", TEXT): "rich.txt", ("rich", HTML): "rich.html", ("part", TEXT): "part.txt", ("more", TEXT): "more.txt",
            **{(clip, PNG): f"{clip}.png" for clip in "abc"}}


@functools.cache
def start_of_b(count):
    """The hash of the first bytes of picture b, which the judge makes itself."""
    return hashlib.sha256(memoryview(fixtures()["make"]("b.png"))[:count]).hexdigest()


@functools.cache
def fixtures():
    return runpy.run_path(str(HERE / "fixtures.py"), run_name="fixtures")


# ---- what a driver has to do, in its order -------------------------------------------
#
# Only what its own thread writes down. Each entry is the event and the fields that name it. Everything else, such as
# sizes, hashes and levels, is a result and judged below.


def head(row):
    seeds = [("seed", {"clip": clip, "type": kind}) for name in CLIPS[row] for (clip, kind) in FIXTURES if clip == name]
    limit = [("limit", {})] if row == "readers" else []
    return [("start", {"row": row}), *limit, *seeds, ("exe", {"program": "clept"}), ("exe", {"program": "clept-window"}), ("allocator", {})]


def asks(reader, clip, kind, waits=False):
    return ("asks", {"reader": reader, "clip": clip, "type": kind, "waits": waits})


def file(reader):
    return ("file", {"reader": reader})


def step(name):
    return ("step", {"name": name})


def script(row):
    done = head(row)
    if row == "sway":
        for at, (clip, name) in enumerate(zip("abc", "abc", strict=True)):
            done += [("before", {"clips": [clip]}), ("listed", {"clip": clip}), *looks(name, ["first", "second"][:at + 1])]
        both = ["first", "second"]
        return [*done, file("third"), *looks("c-read", both), *looks("copied", both), ("pipe-gone", {"reader": "second"}), *looks("closed", ["first"]),
                ("start-of", {"reader": "second", "clip": "b"}), file("first"), ("pipe-gone", {"reader": "first"}), step("finished"), ("end", {})]
    if row != "readers":
        clips = CLIPS[row]
        done += [("before", {"clips": clips, "shift": row in ("one", "text")})]
        if row == "order":
            return [*done, *(asks(f"read-{clip}", clip, PNG) for clip in clips), *(file(f"read-{clip}") for clip in clips), ("end", {})]
        done += [step("after"), ("peak", {}), ("targets", {"clip": clips[-1]})]
        if row == "text":
            return [*done, asks("text", "rich", TEXT), file("text"), asks("html", "rich", HTML), file("html"), ("end", {})]
        return [*done, asks("picture", clips[-1], PNG), file("picture"), ("end", {})]
    pick = lambda clip: ("before", {"clips": [clip], "shift": False})
    return [*done, pick("a"), ("targets", {"clip": "a"}), asks("first", "a", PNG, waits=True), step("a"), pick("b"), asks("second", "b", PNG, waits=True), step("b"),
            pick("c"), step("c"), asks("third", "c", PNG), file("third"), step("c-read"), step("copied"), ("dropped", {}), step("closed"),
            ("start-of", {"reader": "second", "clip": "b"}), file("first"), step("finished"),
            pick("part"), asks("part", "part", TEXT), file("part"), pick("more"), asks("more", "more", TEXT), file("more"),
            pick("rich"), ("targets", {"clip": "rich"}), asks("text", "rich", TEXT), file("text"), asks("html", "rich", HTML), file("html"), ("end", {})]


def looks(name, readers):
    """The pipes of all waiting readers, before and after the samples of a step on Sway."""
    return [*(("pipe", {"reader": reader, "step": name, "at": at}) for at in ("start", "end") for reader in readers), step(name)]


# What the other threads write down.
THREADS = {"x11": {"level", "key", "owner", "target-key", "focus", "lost", "incr", "part", "whole", "refused", "closed"}, "sway": {"level", "wayland"}}


class Broken(Exception):
    """The row says nothing."""


class Verdict:
    def __init__(self):
        self.invalid, self.no, self.numbers = [], [], []

    def need(self, true, why):
        """Else the run says nothing about the patch."""
        if not true:
            self.invalid.append(why)

    def product(self, arm, true, why):
        """A miss of base is the fault of the run, and one of new is that of the patch."""
        if not true:
            (self.no if arm == "new" else self.invalid).append(why)

    def end(self):
        for line in self.numbers:
            print(line)
        for name, lines in (("INVALID", self.invalid), ("NO", self.no)):
            for line in lines:
                print(f"{name}: {line}")
        word, code = ("INVALID", 2) if self.invalid else ("NO", 1) if self.no else ("PASS", 0)
        print(f"VERDICT {word}")
        return code


def lines_of(file):
    """The events in the order of their times. The drivers write a key only after they pressed it."""
    def never(word):
        raise ValueError(word)

    try:
        events = [json.loads(line, parse_constant=never) for line in file.read_text().splitlines()]
        if not events or any(not isinstance(event["t"], (int, float)) or not isinstance(event["what"], str) for event in events):
            raise Broken("no events")
    except (OSError, ValueError, KeyError, TypeError) as why:
        raise Broken(f"cannot be read: {why!r}") from why
    return sorted(events, key=lambda event: event["t"])


class Row:
    def __init__(self, file, row, arm, verdict):
        self.name, self.row, self.arm, self.verdict = file.stem, row, arm, verdict
        self.events = lines_of(file)
        self.levels = self.all("level")
        if row != "sway":
            # These come from outside of Clept, and only their order says what happened. Both lists are of one thread.
            self.heard = [event for event in self.events if event["what"] in ("focus", "target-key")]

    def all(self, what, **wanted):
        return [event for event in self.events if event["what"] == what and all(event.get(name) == value for name, value in wanted.items())]

    def one(self, what, **wanted):
        found = self.all(what, **wanted)
        if len(found) != 1:
            raise Broken(f"{len(found)} times {what} {wanted or ''}")
        return found[0]

    def need(self, true, why):
        self.verdict.need(true, f"{self.name}: {why}")

    def product(self, true, why):
        self.verdict.product(self.arm, true, f"{self.name}: {why}")

    def seed(self, clip, kind):
        return self.one("seed", clip=clip, type=kind)

    def level(self, name, start, end):
        """The middle one of the samples of a moment, in bytes."""
        inside = [event["kb"] * KB for event in self.levels if start <= event["t"] <= end]
        self.need(len(inside) >= 6, f"{len(inside)} samples in {name}")
        if not inside:
            raise Broken(f"no samples in {name}")
        self.need(max(inside) - min(inside) <= 2_000_000, f"the samples of {name} are {(max(inside) - min(inside)) / 1e6:.1f} MB apart")
        return sorted(inside)[len(inside) // 2]

    def number(self, name, got, want, limit):
        """In N, against the plan's own number."""
        self.verdict.numbers.append(f"{self.name} {name}: {got:.3f} N, planned {want} N")
        self.product(abs(got - want) <= limit, f"{name} is {got:.3f} N and not {want} N")

    def common(self, programs):
        """What has to be true of each start of Clept."""
        self.played()
        self.need(self.one("allocator")["set"] == [], "the C library has settings")
        for program, sha in programs.items():
            self.need(self.one("exe", program=program)["sha"] == sha, f"{program} is not the packaged one")
        self.need(self.levels and all(event["swap"] == 0 for event in self.levels), "swap in use, or no samples")
        for seed in self.all("seed"):
            pin = PINS["fixtures"][FIXTURES[seed["clip"], seed["type"]]]
            self.need((seed["bytes"], seed["sha"]) == (pin["bytes"], pin["sha"]), f"{seed['clip']} is not the pinned {seed['type']}")
        for lost in self.all("lost"):
            self.product(False, f"reader {lost['reader']} was lost")

    def played(self):
        """That the driver did all it had to, once and in this order, and nothing else."""
        other = THREADS["sway" if self.row == "sway" else "x11"]
        did, want = [event for event in self.events if event["what"] not in other], script(self.row)
        for at, (event, planned) in enumerate(itertools.zip_longest(did, want)):
            what, fields = planned or ("nothing more", {})
            found = event and {name: event.get(name) for name in fields}
            if event is None or event["what"] != what or found != fields:
                raise Broken(f"line {at + 1} of the driver has to be {what} {fields} and is {event and event['what']} {found or ''}")
        for event in self.all("before"):
            last = [level for level in self.levels if event["t"] - 500 <= level["t"] <= event["t"]]
            self.need(last and max(level["kb"] for level in last) - min(level["kb"] for level in last) <= 1000, "Clept was not quiet before Enter")
            # The driver looked a moment before it wrote this down.
            self.need(any(level["kb"] == event["kb"] for level in self.levels if event["t"] - 1000 <= level["t"] <= event["t"]), "the level before Enter is not one of the samples")

    def before(self, big):
        """The level before the first Enter."""
        level = self.all("before")
        if not level:
            raise Broken("nothing before Enter")
        kept = level[0]["kb"] * KB
        self.need(kept <= 0.3 * big, f"{kept / 1e6:.1f} MB before Enter")
        return kept

    # ---- X11 readers -------------------------------------------------------------

    def bytes_of(self, reader, ends=True):
        """That a reader got the right bytes in the right parts, by what it wrote down."""
        asks = self.one("asks", reader=reader)
        seed = self.seed(asks["clip"], asks["type"])
        parts = self.all("part", reader=reader)
        small = seed["bytes"] <= PART
        if not self.all("lost", reader=reader):
            course = [event for event in self.events if event.get("reader") == reader and event["what"] not in ("asks", "start-of")]
            order = [what for what, _ in itertools.groupby(event["what"] for event in course)]
            self.product(order == (["whole", "file"] if small else ["incr", "part", "file" if ends else "closed"]), f"{reader} went through {order}")
            times = [asks["t"], *(time for event in course for time in ([event["came"]] if "came" in event else []) + [event["t"]])]
            self.need(times == sorted(times), f"the times of {reader} go back")
        if small:
            whole = self.all("whole", reader=reader)
            self.product(len(whole) == 1 and not parts, f"{reader} did not come at once")
            self.product([(event["bytes"], event["type"]) for event in whole] == [(seed["bytes"], asks["type"])], f"{reader} has another size or type")
        else:
            incr = self.all("incr", reader=reader)
            self.product([event["announced"] for event in incr] == [seed["bytes"]], f"{reader} was announced as {incr}")
            full, rest = divmod(seed["bytes"], PART)
            want = [PART] * full + [rest] * (rest > 0) + [0]
            got = [event["bytes"] for event in parts]
            self.need([event["n"] for event in parts] == list(range(len(parts))), f"parts of {reader} are missing in the log")
            self.product(got == want if ends else got == want[:len(got)] and len(got) >= 2, f"{reader} got parts of {sorted(set(got))}, {len(got)} of {len(want)}")
            self.product(all(event["type"] == asks["type"] for event in parts), f"{reader} got a part of another type")
        if ends:
            file = self.all("file", reader=reader)
            self.product([(event["bytes"], event["sha"]) for event in file] == [(seed["bytes"], seed["sha"])], f"{reader} did not get the bytes of {asks['clip']}")
        else:
            start = self.one("start-of", reader=reader)
            self.need(start["bytes"] == sum(event["bytes"] for event in parts), f"the file of {reader} is not its parts")
            self.need(start["want"] == start_of_b(start["bytes"]), "the driver compared with another start of b")
            self.product(start["sha"] == start["want"], f"{reader} got other bytes")

    def waited(self, reader, steps, until):
        """That Clept was held up by it: a part lay ready, and each was taken long before the 30 s."""
        parts = self.all("part", reader=reader)
        held = [event for event in parts if event["held"]]
        self.need(len(parts) > 2 and held and all(event["t"] - event["came"] >= 3000 for event in held), f"{reader} was not waiting with a part ready")
        self.need(all(event["held"] == (event["n"] >= 2) for event in parts if event["t"] <= until), f"{reader} took a part without waiting")
        for name in steps:
            now = self.one("step", name=name)
            self.need(len([event for event in parts if event["t"] <= now["from"]]) >= 2 and any(event["t"] >= now["to"] for event in parts + self.all("closed", reader=reader)),
                      f"{reader} was not in the middle at {name}")
        times = [event["t"] for event in parts if event["t"] <= until] + [until]
        self.need(max(after - before for before, after in zip(times, times[1:], strict=False)) <= 10_000, f"{reader} took nothing for over 10 s")

    def targets(self, clip, want):
        got = self.one("targets", clip=clip)["types"]
        self.product(got == want, f"TARGETS of {clip} are {got}")


    # ---- X11 keys ----------------------------------------------------------------

    def driver_keys(self, picked):
        """That the driver pressed Enter once, and with it held Shift or not."""
        got = [(event["key"], event["down"]) for event in self.all("key") if event["t"] >= picked["t"]]
        shift = picked["shift"]
        self.need(got == [(ENTER, True), (ENTER, False)] + [(SHIFT, False)] * shift, f"the driver pressed {got} after it was ready")
        earlier = [event["down"] for event in self.all("key", key=SHIFT) if event["t"] < picked["t"]]
        self.need(earlier == [True] * shift, "the driver did not hold Shift as planned")

    def chords(self, picked, count):
        """That the target heard Ctrl+V for each write and nothing else, and had the keyboard each time."""
        heard = [event for event in self.heard if event["t"] >= picked["t"]]
        keys = [(event["key"], event["down"], event["state"] & ~LOCKS) for event in heard if event["what"] == "target-key"]
        held = SHIFT_BIT * picked["shift"]
        # The list closes on the press of Enter, so whoever has the keyboard then can hear its release.
        if keys[:1] == [(ENTER, False, held)]:
            keys = keys[1:]
        want = [(SHIFT, False, SHIFT_BIT)] * picked["shift"] + [(CTRL, True, 0), (V, True, CTRL_BIT), (V, False, CTRL_BIT), (CTRL, False, CTRL_BIT)] * count
        self.product(keys == want, f"the target heard {keys} and not {count} times Ctrl+V")
        inside = False
        for event in heard:
            # Not what a grab or the pointer changes for a moment.
            if event["what"] == "focus" and event["mode"] in (0, 3) and event["detail"] < 5:
                inside = event["in"]
            elif event["what"] == "target-key" and (event["key"], event["down"]) == (CTRL, True):
                self.need(inside, "the target did not have the keyboard for a paste")


# ---- rows of X11 -------------------------------------------------------------------


def writes_and_pastes(row):
    """Of a row that pastes: the pick, every write and every V, which have to be as many as the clips."""
    clips = CLIPS[row.row]
    picked = row.one("before")
    writes = [event for event in row.all("owner") if event["t"] > picked["t"]]
    row.need(len(writes) == len(clips) and len({event["window"] for event in writes}) == 1, f"{len(writes)} writes for {len(clips)} clips")
    if len(writes) != len(clips):
        raise Broken("without all writes there are no moments")
    pastes = [event for event in row.all("target-key", key=V, down=True) if event["t"] > picked["t"]]
    row.driver_keys(picked)
    row.chords(picked, len(clips))
    if not picked["shift"]:
        row.product(len(pastes) == len(writes), f"{len(pastes)} pastes for {len(writes)} writes")
        order = [event["what"] for event in sorted(writes + pastes, key=lambda event: event["t"])]
        row.product(order == ["owner", "target-key"] * len(writes), "a paste and its write are not in turn")
        if len(pastes) != len(writes):
            raise Broken("without all pastes there are no moments")
    return picked, writes, pastes


def memory(row, verdict):
    """Checks one row and answers its moments in N, or in bytes for the text."""
    pictures, shift = CLIPS[row.row], row.row != "three"
    big = row.seed(pictures[0], "image/png")["bytes"] if row.row != "text" else 44_200_000
    before = row.before(big)
    picked, writes, pastes = writes_and_pastes(row)
    if shift:
        up = row.one("key", key=SHIFT, down=False)
        row.need(up["t"] - writes[0]["t"] <= 900, f"Shift went up {up['t'] - writes[0]['t']:.0f} ms after the write")
        held = [event for event in row.levels if picked["t"] <= event["t"] <= up["t"]]
        row.need(held and all(event["shift"] for event in held), "Shift was not down all the time")
        heard = [event for event in row.all("target-key", key=SHIFT, down=False) if event["t"] > picked["t"]]
        focus = [event for event in row.all("focus") if picked["t"] < event["t"] <= up["t"]]
        row.need(len(heard) == 1 and any(event["in"] for event in focus), "the target had no focus for the release")
        row.product(len(pastes) == 1 and all(paste["stamp"] >= release["stamp"] for paste in pastes for release in heard), f"{len(pastes)} pastes, or one before the release")
        ends = [up["t"]]
    else:
        # Clept waits 500 ms after a paste. Then base copies the next picture before it announces it.
        ends = [event["t"] + 400 for event in pastes]
    after = row.one("step", name="after")
    row.need(after["from"] - max([event["t"] for event in pastes + writes]) >= 900, "the last moment is too early")
    moments = {f"write-{at + 1}": row.level(f"write-{at + 1}", write["t"] + 150, end) - before
               for at, (write, end) in enumerate(zip(writes, ends, strict=False))}
    moments["after"] = row.level("after", after["from"], after["to"]) - before
    peak = (row.one("peak")["kb"] - picked["rss"]) * KB
    base = row.arm == "base"
    for name, want in MOMENTS[row.row].items():
        row.number(name, moments[name] / big, want[0 if base else 1], 0.1)
    if row.row in PEAKS:
        row.number("peak", peak / big, PEAKS[row.row][0 if base else 1], 0.15)
        row.targets(pictures[-1], ["TARGETS", "TIMESTAMP", "image/png", OWN])
        row.bytes_of("picture")
    else:
        row.targets("rich", ["TARGETS", "TIMESTAMP", *TEXTS, OWN])
        row.bytes_of("text")
        course = [event["what"] for event in row.all("refused", reader="html") + row.all("whole", reader="html") + row.all("incr", reader="html")]
        row.product(course == ["refused"] and row.one("file", reader="html")["bytes"] == 0, "Shift+Enter kept the formatting")
    return {**{name: value / big for name, value in moments.items()}, "peak": peak / big, "big": big}


def order(row, _):
    """Three pictures, and who asks after each paste gets that one. No memory is judged."""
    row.before(row.seed("a", PNG)["bytes"])
    _, writes, pastes = writes_and_pastes(row)
    for at, clip in enumerate(CLIPS["order"]):
        reader = f"read-{clip}"
        row.bytes_of(reader)
        asked, answers = row.one("asks", reader=reader), row.all("incr", reader=reader)
        row.need(asked["t"] >= pastes[at]["t"] and all(answer["t"] < after["t"] for answer in answers for after in writes[at + 1:at + 2]), f"{reader} was not answered between two writes")


def pairs(row, runs, verdict):
    """base against new, in the three pairs that ran beside each other."""
    for at in range(0, 6, 2):
        two = dict(zip(PAIRED[at:at + 2], runs[at:at + 2], strict=True))
        base, new = two["base"], two["new"]
        if base is None or new is None:
            continue
        name = f"{row} pair {at // 2 + 1}"
        for moment in MOMENTS[row]:
            less = base[moment] - new[moment]
            verdict.numbers.append(f"{name} {moment}: base less new {less:.3f} N")
            gain = GAINS.get((row, moment))
            if gain:
                verdict.product("new", less >= gain, f"{name}: {less:.3f} N less at {moment}, needed {gain}")
            elif row == "text":
                verdict.product("new", abs(less) * base["big"] <= 2_000_000, f"{name}: the text differs by {abs(less) * base['big'] / 1e6:.1f} MB at {moment}")
            else:
                verdict.product("new", abs(less) <= 0.1, f"{name}: {moment} differs by {less:.3f} N")
        if row in PEAK_GAINS:
            less = base["peak"] - new["peak"]
            verdict.numbers.append(f"{name} peak: base less new {less:.3f} N")
            verdict.product("new", less >= PEAK_GAINS[row], f"{name}: the peak is {less:.3f} N lower, needed {PEAK_GAINS[row]}")


def steps(row, before, big):
    for name, want in STEPS.items():
        step = row.one("step", name=name)
        row.number(name, (row.level(name, step["from"], step["to"]) - before) / big, want, 0.1)


def readers(row, verdict):
    limit = row.one("limit")
    row.need(limit["part"] == PART == min(limit["bytes"] - 64, PART), f"the server takes {limit['bytes']} bytes at once")
    row.need(not any(event["shift"] for event in row.levels), "Shift was down")
    # Every pick is one write by Clept, and the other program writes once between two of them.
    writes = [event for event in row.events if event["what"] in ("before", "owner")]
    writes = writes[next((at for at, event in enumerate(writes) if event["what"] == "before"), 0):]
    row.need([event["what"] for event in writes] == ["before", "owner"] * 3 + ["owner"] + ["before", "owner"] * 3, "a pick without its one write, or a write too many")
    windows = [event["window"] for event in writes if event["what"] == "owner"]
    row.need(len(windows) == 7 and len({*windows[:3], *windows[4:]}) == 1 and windows[3] != windows[0], "another program wrote")
    row.need(len(windows) == 7 and row.one("step", name="c-read")["t"] <= row.all("owner", window=windows[3])[-1]["t"] <= row.one("step", name="copied")["from"], "the other program did not write after c was read")
    row.product(not row.all("target-key", key=V, down=True), "it pasted, though that is off")
    row.need([(event["key"], event["down"]) for event in row.all("key") if event["key"] in (ENTER, SHIFT)] == [(ENTER, True), (ENTER, False)] * 6, "the driver did not press Enter once for each pick")
    big = row.seed("a", "image/png")["bytes"]
    steps(row, row.before(big), big)
    row.need((row.seed("part", "UTF8_STRING")["bytes"], row.seed("more", "UTF8_STRING")["bytes"]) == (PART, PART + 1), "the texts have other sizes")
    for reader in ("first", "third", "part", "more", "text", "html"):
        row.bytes_of(reader)
    row.bytes_of("second", ends=False)
    closed, dropped = row.one("closed", reader="second"), row.one("dropped")
    row.waited("first", ["a", "b", "c", "c-read", "copied", "closed"], row.one("step", name="closed")["to"])
    row.waited("second", ["b", "c", "c-read", "copied"], closed["t"])
    row.need(closed["t"] <= dropped["t"], "reader 2 was dropped before its window closed")
    row.product(dropped["t"] - closed["t"] <= 31_000, f"reader 2 was kept for {(dropped['t'] - closed['t']) / 1000:.1f} s after its window")
    verdict.numbers.append(f"{row.name}: reader 2 was dropped {(dropped['t'] - closed['t']) / 1000:.2f} s after its window closed")
    row.targets("a", ["TARGETS", "TIMESTAMP", "image/png", OWN])
    row.targets("rich", ["TARGETS", "TIMESTAMP", *TEXTS, "text/html", OWN])


# ---- rows of Sway ------------------------------------------------------------------


# The lines about a source, whole, as wayland-backend 0.3.17 writes them: src/debug.rs, and Argument in src/protocol.rs.
# A text is an Option there, so a name comes as Some("..."). There is no second form.
NUMBER = "[1-9][0-9]*"
PROTOCOL = "(?P<protocol>ext|zwlr)_data_control"
BY, SOURCE = f"_v1@(?P<by>{NUMBER})", f"_source_v1@(?P<source>{NUMBER})"
SAME_SOURCE = f"(?P=protocol)_data_control{SOURCE}"
NAME = r'Some\("(?P<name>[ !#-\[\]-~]+)"\)'
WIRE = {call: re.compile(r"\[(?= *[0-9]+\.)[ 0-9]{7}\.[0-9]{3}\]\[rs\] " + form) for call, form in {
    "create_data_source": rf"-> {PROTOCOL}_manager{BY}\.create_data_source\({SAME_SOURCE}\)",
    "offer": rf"-> {PROTOCOL}{SOURCE}\.offer\({NAME}\)",
    "set_selection": rf"-> {PROTOCOL}_device{BY}\.set_selection\({SAME_SOURCE}\)",
    "send": rf"<- {PROTOCOL}{SOURCE}\.send, \({NAME}, [0-9]+\)",
    "cancelled": rf"<- {PROTOCOL}{SOURCE}\.cancelled, \(\)",
    "destroy": rf"-> {PROTOCOL}{SOURCE}\.destroy\(\)",
}.items()}
# When a call can come, and what the source is after it. That one was cancelled before it is destroyed is judged in sway.
TURNS = {"offer": (["made"], "made"), "set_selection": (["made"], "set"), "send": (["set"], "set"), "cancelled": (["set"], "cancelled"), "destroy": (["set", "cancelled"], "gone")}


def sources(row):
    """Every clipboard source of the tray: what it offered, and when it was set and cancelled. An id can come again."""
    found, current, same = [], {}, {}
    for event in row.all("wayland"):
        for call, form in WIRE.items():
            if match := form.fullmatch(event["line"]):
                break
        else:
            raise Broken(f"cannot be read as a line of a source: {event['line']!r}")
        about = match.groupdict()
        # One protocol, one manager and one device.
        if same.setdefault("protocol", about["protocol"]) != about["protocol"] or same.setdefault(call, about.get("by")) != about.get("by"):
            raise Broken(f"another protocol, manager or device: {event['line']}")
        source = current.get(about["source"])
        if call == "create_data_source":
            if source and source["is"] != "gone":
                raise Broken(f"the source is there already: {event['line']}")
            current[about["source"]] = {"is": "made", "offers": [], "set": None, "cancelled": None}
            found.append(current[about["source"]])
            continue
        before, after = TURNS[call]
        if source is None or source["is"] not in before:
            raise Broken(f"{call} of a source that is {source and source['is']}: {event['line']}")
        source["is"] = after
        if call == "offer":
            source["offers"].append(about["name"])
        elif call == "set_selection":
            source["set"] = event["t"]
        elif call == "cancelled":
            source["cancelled"] = event["t"]
    if any(source["is"] == "made" for source in found):
        raise Broken("a source was made and never set")
    return found


def sway(row, verdict):
    big = row.seed("a", "image/png")["bytes"]
    steps(row, row.before(big), big)
    marks = {name: row.one("step", name=name) for name in STEPS}
    enters = [event["t"] for event in row.all("before")]
    set_ones = [source for source in sources(row) if source["set"] is not None]
    row.need(len(set_ones) == 3 and all(source["set"] > enter for source, enter in zip(set_ones, enters, strict=False)), f"{len(set_ones)} writes for 3 clips")
    if len(set_ones) != 3:
        raise Broken("without all writes there are no steps")
    for clip, source, listed in zip("abc", set_ones, (row.one("listed", clip=clip) for clip in "abc"), strict=True):
        row.product(source["offers"] == ["image/png", OWN], f"{clip} was offered as {source['offers']}")
        row.product(listed["types"] == source["offers"], f"wl-paste lists {clip} as {listed['types']}")
    # Whoever still reads a picture, its source has to be gone by then.
    for clip, source, name in zip("abc", set_ones, ("b", "c", "copied"), strict=True):
        row.need(source["cancelled"] is not None and source["cancelled"] <= marks[name]["from"], f"no cancelled for {clip} before {name}")
    for reader, names in (("first", ("a", "b", "c", "c-read", "copied", "closed")), ("second", ("b", "c", "c-read", "copied"))):
        inodes = set()
        for name in names:
            pipes = row.all("pipe", reader=reader, step=name)
            row.need(all(marks[name]["from"] - 1000 <= event["t"] <= marks[name]["to"] + 1000 for event in pipes), f"the pipe of {reader} was looked at long before or after {name}")
            for event in pipes:
                row.need(event["clept_writes"] == 1 and event["reader_reads"] >= 1, f"{reader} had no open pipe from Clept in {name}")
                row.need(1000 <= event["taken"] < 1_000_000, f"{reader} has taken {event['taken']} bytes in {name}")
                inodes.add(event["inode"])
        row.need(len(inodes) == 1, f"{reader} had {len(inodes)} pipes")
    for reader in ("first", "second"):
        gone = row.one("pipe-gone", reader=reader)
        row.product(gone["clept_writes"] == 0, f"Clept keeps the pipe of {reader}")
    for reader, clip in (("first", "a"), ("third", "c")):
        seed, file = row.seed(clip, "image/png"), row.one("file", reader=reader)
        row.product((file["bytes"], file["sha"], file["exit"]) == (seed["bytes"], seed["sha"], 0), f"{reader} did not get the bytes of {clip}")
    start = row.one("start-of", reader="second")
    row.need(start["want"] == start_of_b(1000), "the driver compared with another start of b")
    row.product(start["bytes"] == 1000 and start["sha"] == start["want"], "second got other bytes")


# ---- the whole ---------------------------------------------------------------------


def crashed(text):
    """A panic of Rust or an exception of Python, also in a thread that did not end the program. Not a warning."""
    return re.search(r"panicked at |^Traceback |^Exception in thread ", text, re.M)


def ended(text, count):
    """The word and the numbers of the last line of libtest, when it ran this many tests, once."""
    began = re.findall(r"^running (\d+) tests?$", text, re.M)
    last = re.findall(r"^test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; \d+ filtered out; finished in [\d.]+s$", text, re.M)
    if began != [str(count)] or len(last) != 1 or len(re.findall(r"^test result:", text, re.M)) != 1 or not text.rstrip().splitlines()[-1].startswith("test result:"):
        return None
    return (last[0][0], *map(int, last[0][1:]))


def logs(folder, name, row, verdict):
    """The files beside the events of a row."""
    texts = {}
    for end in ("log", "err", "exit", *(["wayland"] if row == "sway" else [])):
        try:
            texts[end] = (folder / f"{name}.{end}").read_text(errors="replace")
        except OSError:
            verdict.need(False, f"{name}: no {end}")
            texts[end] = ""
    verdict.need(texts["exit"].strip() == "0", f"{name}: exit {texts['exit'].strip() or 'missing'}")
    for end in ("log", "err", "wayland"):
        verdict.need(not crashed(texts.get(end, "")), f"{name}: something crashed, see its {end}")
    if row != "sway":
        verdict.need(ended(texts["log"], 1) == ("ok", 1, 0, 0, 0) and re.search(r"^test restore_proof \.\.\. ", texts["log"], re.M), f"{name}: its output is not that of one passed test")
    return texts


def tests(folder, verdict):
    """The product's own X11 tests, once and on new."""
    names = PINS["tests"]
    try:
        code, out = (folder / "tests.exit").read_text().strip(), (folder / "tests.log").read_text()
        listed, errors = (folder / "tests.list").read_text(), (folder / "tests.err").read_text(errors="replace")
    except OSError as why:
        return verdict.need(False, f"existing tests: {why}")
    verdict.need(sorted(re.findall(r"^(\S+): test$", listed, re.M)) == sorted(names), "the list of existing tests is another one")
    results_of = dict.fromkeys(names)
    # With --nocapture a test can print between its name and its result, so results count in their order.
    started = re.findall(r"^test (\S+) \.\.\. ", out, re.M)
    results = re.findall(r"(?:\.\.\. |^)(ok|FAILED|ignored)$", out, re.M)
    if len(started) == len(results):
        results_of.update(zip(started, results, strict=True))
    verdict.need(set(results_of) == set(names) and len(started) == len(names), f"{len(started)} existing tests were started")
    for name, result in results_of.items():
        if result == "FAILED":
            verdict.product("new", False, f"existing test {name} fails on new")
        else:
            verdict.need(result == "ok", f"existing test {name}: {result}")
    failed = sum(result == "FAILED" for result in results_of.values())
    want = ("FAILED" if failed else "ok", len(names) - failed, failed, 0, 0)
    got = ended(out, len(names))
    verdict.need(got == want, f"existing tests end with {got} and not {want}")
    verdict.need(code == ("101" if failed else "0"), f"existing tests: exit {code}")
    # A failed test panics, and that is a NO.
    verdict.need(failed or not crashed(out + "\n" + errors), "something crashed in the existing tests")


def machine(folder, verdict, stages):
    """What ran, by the files of the job itself."""
    try:
        facts = json.loads((folder / "bound.json").read_text())
    except (OSError, ValueError) as why:
        verdict.need(False, f"bound.json: {why}")
        return None
    for name in ("base_tree", "product_tree", "new_tree"):
        verdict.need(facts.get(name) == PINS[name], f"{name} is {facts.get(name)}")
    programs = facts.get("programs", {})
    names = {f"{arm}/{program}" for arm in ("base", "new") for program in ("clept", "clept-window")}
    verdict.need(set(programs) == names and all(re.fullmatch("[0-9a-f]{64}", str(sha)) for sha in programs.values()), "not the four programs")
    if set(programs) != names:
        return None
    verdict.need(programs["base/clept"] != programs["new/clept"], "clept is the same in both builds")
    verdict.need(programs["base/clept-window"] == programs["new/clept-window"], "clept-window differs")
    verdict.need(facts.get("attempt") == "1" and facts.get("commit") and facts.get("run"), "not the first attempt of a known run")
    for stage in stages:
        try:
            code = (folder / f"{stage}.exit").read_text().strip()
        except OSError:
            code = "missing"
        verdict.need(code == "0", f"stage {stage}: exit {code}")
    return programs


def plan_of(job):
    """The name of each row's files, the row and the build."""
    return [(f"{at + 1:02}-{row}-{arm}", row, arm) for at, (row, arm) in enumerate({"x11": X11, "sway": SWAY}[job])]


def judge(job, folder):
    verdict = Verdict()
    plan = plan_of(job)
    programs = machine(folder, verdict, ["source", "base", "new", "driver"] if job == "x11" else ["bundle"])
    names = [name for name, _, _ in plan]
    there = sorted(file.stem for file in (folder / "rows").glob("*.jsonl"))
    verdict.need(there == names, f"rows {sorted(set(there) ^ set(names))} are missing or too many")
    moments = {}
    for name, row, arm in plan:
        texts = logs(folder / "rows", name, row, verdict)
        try:
            one = Row(folder / "rows" / f"{name}.jsonl", row, arm, verdict)
            one.common({program: (programs or {}).get(f"{arm}/{program}") for program in ("clept", "clept-window")})
            if row == "sway":
                raw = [line for line in texts["wayland"].split("\n") if "data_control_source_v1" in line]
                one.need(raw == [event["line"] for event in one.all("wayland")], "the events are not the raw log of the protocol")
            found = {"readers": readers, "order": order, "sway": sway}.get(row, memory)(one, verdict)
        except (Broken, KeyError, TypeError) as why:
            verdict.need(False, f"{name}: {why!r}")
            found = None
        moments.setdefault(row, []).append(found)
    if job == "x11":
        for row in MOMENTS:
            pairs(row, moments[row], verdict)
        tests(folder, verdict)
    return verdict.end()


def main(words):
    match words:
        case ["plan", ("x11" | "sway") as job]:
            for row in plan_of(job):
                print(*row)
            return 0
        case [("x11" | "sway") as job, folder]:
            return judge(job, Path(folder))
    print(__doc__)
    return 2


if __name__ == "__main__":
    try:
        CODE = main(sys.argv[1:])
    except Exception:  # noqa: BLE001 - Python would end with 1, which means NO here.
        traceback.print_exc()
        print("VERDICT INVALID")
        CODE = 2
    sys.exit(CODE)
