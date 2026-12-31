"""Judges what the tests and the trial wrote down, by contract.md and its three addenda. Reads only files and starts nothing. judge.py EVIDENCE-FOLDER"""
import json
import re
import sys
from pathlib import Path

INPUTS = json.loads((Path(__file__).resolve().parent / "inputs.json").read_text())
TEST = "mac::clipboard::what_was_there_when_pause_ended_stays_out_and_the_next_copy_goes_in"
NOTE = "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
SLOW = 1000  # ms that the user may wait for the menu, for a Resume without a promise, and for one after a promise
HELD = 5000  # ms that a promise is held back
PAUSE = 5  # ms that trial.rs waits between two looks at the menu
SAMPLED = 40  # seconds more for a program that hangs, whose stacks are written down
# Seconds that a whole run needs at least, only from the waits in trial.rs that also a faulty Clept cannot skip. A shorter one did not do them.
LEAST = {"turns": 0.2, "menu": 4.9, "wait": 21.7, "paused-promise": 2.1, "held": 6.4, "held-fresh": 6.4, "cancel": 7.1, "own": 28.7,
         "race": (1400 + sum(at * 37 % 211 + at * 83 % 211 for at in range(200))) / 1000}
# Which program, scenario, and its limit in seconds.
RUNS = [("product", "turns", 240), ("product", "menu", 90), ("product", "wait", 180), ("product", "paused-promise", 60), ("product", "held", 60),
        ("product", "held-fresh", 60), ("product", "cancel", 60), ("product", "own", 180), ("product", "race", 420),
        *((arm, one["scenario"], 180 if one["scenario"] == "wait" else 60) for arm, one in INPUTS["trials"].items())]

# ---- what each scenario writes, line by line ---------------------------------------
MENU = ("on", "resuming", "truth", "sure", "ms")
WATCH = ("looks", "expected", "off", "unsure", "wrong", "slowest", "ms")
MEANWHILE, RELEASED = ("menu meanwhile", WATCH), ("released", ("held", "ms"))
START, END = ("start", ("general_same",)), ("end", ("general", "asked", "unlocked"))
LINES = {
    "turns": [("kept", ("turns", "lower", "higher", "gaps", "filled", "same")), ("app", ("turns", "lower", "higher", "waited", "same"))],
    "menu": [("at first", MENU), ("plain", ("saved",)), ("in Pause", MENU), ("after Resume", ("saved", "paused")), ("after Resume", MENU),
             ("same text again", ("early", "saved")), ("half-written", ("raised", "saved")), ("toggled twice", ("truth", "saved")),
             ("ignore next", ("on", "still", "paused", "ignored", "used", "saved")), ("queued looks", ("paused", "saved"))],
    "wait": [("round", ("case", "valid", "asked", "promised", "excluded", "saved"))] * 45,
    "paused-promise": [("promise in Pause", ("asked", "later", "paused", "saved"))],
    "held": [("in Pause", MENU), ("clicks", ("pause", "resume", "slowest")), ("waiting", MENU), MEANWHILE, RELEASED, ("afterwards", MENU),
             ("history", ("held", "meanwhile", "saved"))],
    "held-fresh": [("in Pause", MENU), ("clicks", ("pause", "resume", "slowest")), ("menu before", WATCH), ("before the copy", MENU), ("after the copy", MENU), MEANWHILE, RELEASED,
                   ("afterwards", MENU), ("history", ("held", "meanwhile", "saved"))],
    "cancel": [("clicks", ("pause", "resume", "again", "slowest")), ("paused again", MENU), MEANWHILE, RELEASED, ("still paused", MENU),
               ("history", ("meanwhile", "later", "resume", "paused", "saved"))],
    "own": [("writes", ("rounds", "written", "met", "own", "saved", "late", "missed", "unread", "empty", "wrong", "looks", "ms"))] + [("round", ("written", "waited", "own", "saved"))] * 40,
    "race": [("round", ("on", "waited", "ms", "saved"))] * 200 + [("paused ones", ("saved",))],
}
# The most that a number can be. One that is not here is a flag, so 0 or 1.
MOST = {"truth": 2, "case": 2, "raised": 10,
        **dict.fromkeys(("turns", "lower", "higher", "gaps", "filled"), 10_000),
        ("writes", "rounds"): 200, ("writes", "written"): 200, ("writes", "met"): 200,
        ("kept", "same"): 10_000, ("app", "same"): 10_000, ("app", "waited"): 10_000, ("writes", "own"): 200, ("writes", "saved"): 200,
        ("writes", "late"): 200, ("writes", "missed"): 200,
        # A look each 60 ms, for one copy in 5 s and for all in the 180 s of the run.
        ("writes", "looks"): 84, ("writes", "unread"): 3000, ("writes", "empty"): 3000, ("writes", "wrong"): 3000,
        ("paused ones", "saved"): 200, ("clicks", "pause"): 2, ("clicks", "resume"): 2, ("clicks", "again"): 2, ("history", "resume"): 2,
        ("round", "on"): 2, ("round", "asked"): 100, ("promise in Pause", "asked"): 100, ("promise in Pause", "later"): 100, ("end", "asked"): 100,
        ("end", "unlocked"): 100}
OFF, ON, ENDING = (0, 0, 0), (1, 0, 1), (1, 1, 2)


class Look:
    """Collects what is broken (NO) and what tells nothing (INCONCLUSIVE), each by a fixed name."""

    def __init__(self):
        self.broken, self.doubts, self.notes = set(), set(), []
        self.seconds = 0  # that the whole run took

    def must(self, holds, name):
        if not holds:
            self.broken.add(name)

    def needs(self, holds, name):
        if not holds:
            self.doubts.add(name)

    def truthful(self, row):
        """What it said was true, or that changed during the look and nobody can tell."""
        self.must(not row["sure"] or (row["on"], row["resuming"], row["truth"]) in (OFF, ON, ENDING), "the menu did not say what is true")
        self.must(row["ms"] < SLOW, "the menu was blocked")

    def menu(self, row, want):
        """Where nothing may change by itself."""
        self.truthful(row)
        self.needs(row["sure"], "Pause changed during a look")
        self.must(not row["sure"] or (row["on"], row["resuming"], row["truth"]) == want, f"the menu or Pause was wrong {row['fact']}")

    def watch(self, row, until, may_end=False, ends=False):
        """Looks at the menu during a promise. `may_end`: Pause could end only if macOS gave up on the promise. `ends`: a new copy may do that."""
        whole = (row["expected"] + row["off"] + row["unsure"] <= row["looks"] and row["wrong"] <= row["looks"] - row["unsure"]
                 and row["looks"] <= row["ms"] / PAUSE + 1 and row["slowest"] <= row["ms"])
        self.needs(whole, "numbers that contradict each other")
        self.needs(row["ms"] >= until, "the promise was not held long enough")
        self.needs(row["expected"] + (row["off"] if ends else 0) >= 20, "too few looks at the menu")
        if may_end and not ends:
            self.needs(row["off"] == 0, "Pause ended during the promise")
        self.must(row["expected"] + row["unsure"] + (row["off"] if may_end else 0) >= row["looks"], "Pause changed by itself")
        self.must(row["slowest"] < SLOW, "the menu was blocked")
        self.must(row["wrong"] == 0, "the menu did not say what is true")

    def released(self, row, watched):
        self.needs(row["held"] >= max(HELD, watched["ms"]), "the promise was not held long enough")
        self.needs(row["held"] <= self.seconds * 1000, "numbers that contradict each other")
        self.must(row["ms"] < SLOW, "Pause took long to end after the promise")


def turns(look, kept, app):
    look.needs(kept["turns"] == app["turns"] == 10_000, "other turns")
    look.needs(app["waited"] == 0, "Resume waited for nobody")
    for row in (kept, app):
        look.must(row["lower"] == 0, "a thread got an old count")
        look.must(row["higher"] == 0, "a thread got a count that nobody noted")
    look.needs(all(row["lower"] + row["higher"] <= row["turns"] for row in (kept, app)), "numbers that contradict each other")
    # With an object for each thread this says nothing about one that both use.
    look.needs(kept["same"] == app["same"] == 10_000, "the threads had two objects")
    look.must(kept["gaps"] == 0, "emptying did not raise the count by one")
    look.must(kept["filled"] == 0, "filling raised the count")
    look.notes.append(f"both threads had the same object in {kept['same']} and {app['same']} of 10000 turns")


def menu(look, first, plain, inside, after, off, again, half, twice, ignore, queued):
    look.menu(first, OFF)
    look.menu(inside, ON)
    look.menu(off, OFF)
    look.must(plain["saved"] and after["saved"] and again["saved"] and twice["saved"] and queued["saved"], "a copy was lost")
    look.must(not (after["paused"] or again["early"] or ignore["paused"] or queued["paused"]), "a copy made in Pause was saved")
    look.must(half["raised"] == 0, "filling raised the count")
    look.must(half["saved"] == 0, "a half-written copy was saved")
    look.needs(twice["truth"] in (0, 2), "the clicks did nothing")
    look.needs(ignore["on"] == 1, "the clicks did nothing")
    look.must(ignore["still"] == 1 and ignore["ignored"] == 0 and ignore["used"] == 1 and ignore["saved"] == 1, "Ignore Next Copy took another copy")


def wait(look, *rows):
    for at, row in enumerate(rows):
        look.needs(row["case"] == at % 3, "other rounds")
    valid = [row for row in rows if row["valid"]]
    counts = [sum(row["case"] == case for row in valid) for case in range(3)]
    look.needs(min(counts) >= 8, "too few valid rounds")
    look.must(not any(row["excluded"] for row in valid), "an excluded copy was saved")
    # Made after Pause had begun, so never saved in any round. In a late one, a read from before Pause may still have asked for it.
    look.must(not any(row["asked"] and (row["valid"] or row["promised"]) for row in rows), "a promise made in Pause was read")
    look.must(not any(row["promised"] for row in rows), "a copy made in Pause was saved")
    look.needs(not any(row["asked"] or row["promised"] for row in rows if row["case"] != 1), "a promise that nobody made")
    look.must(all(row["saved"] for row in rows), "a copy was lost")
    unclear = sum(row["asked"] > 0 and not row["valid"] and not row["promised"] for row in rows)
    # What is certainly wrong stays so, whatever another round leaves open.
    look.needs(not unclear or look.broken, "a promise was asked for in a late round")
    look.notes.append(f"valid rounds {counts}, a promise asked for and not saved in {unclear} late rounds")


def paused_promise(look, row):
    look.must(row["asked"] == row["later"] == 0, "a promise made in Pause was read")
    look.must(row["paused"] == 0, "a copy made in Pause was saved")
    look.must(row["saved"] == 1, "a copy was lost")


def held(look, inside, clicks, *rest):
    look.menu(inside, ON)
    look.needs(clicks["pause"] == 1 and clicks["resume"] == 2, "Resume met no read")
    look.must(clicks["slowest"] < SLOW, "the menu was blocked")
    # With a copy during the wait: looks before it, and what the menu said just before and after.
    fresh = len(rest) == 7
    if fresh:
        look.watch(rest[0], HELD / 2, may_end=True)
    waiting, after = (rest[1], rest[2]) if fresh else (rest[0], None)
    meanwhile, released, off, history = rest[-4:]
    look.needs(waiting["truth"] == 2, "Resume met no read")
    look.needs(waiting["sure"], "Pause changed during a look")
    look.truthful(waiting)
    shows = (waiting["on"], waiting["resuming"]) == ENDING[:2]
    if fresh:
        look.must(shows or history["meanwhile"], "the menu was off while a copy was lost")
        look.must(not (shows and history["meanwhile"]), "a copy was saved while the menu said Resuming")
        look.truthful(after)
        look.must(after["truth"] != 1, "Pause changed by itself")
    else:
        look.must(shows, "the menu did not say what is true")
        look.needs(history["meanwhile"] == 0, "a copy that nobody made")
    look.watch(meanwhile, HELD, may_end=True, ends=fresh)
    look.released(released, meanwhile)
    look.menu(off, OFF)
    look.must(history["held"] == 0, "the promised value was saved")
    look.must(history["saved"] == 1, "a copy was lost")
    look.notes.append(f"promise held {released['held']} ms, Pause ended {released['ms']} ms after it, slowest look at the menu {meanwhile['slowest']} ms, "
                      f"{meanwhile['off']} of {meanwhile['looks']} looks after an early end")


def cancel(look, clicks, again, meanwhile, released, still, history):
    look.needs(clicks["pause"] == 1 and clicks["resume"] == 2, "Resume met no read")
    look.must(clicks["again"] == 1, "Pause did not come back")
    look.must(clicks["slowest"] < SLOW, "the menu was blocked")
    look.menu(again, ON)
    look.watch(meanwhile, HELD)
    look.released(released, meanwhile)
    look.menu(still, ON)
    look.must(history["meanwhile"] == history["later"] == history["paused"] == 0, "a copy made in Pause was saved")
    look.needs(history["resume"] in (0, 2), "the clicks did nothing")
    look.must(history["saved"] == 1, "a copy was lost")
    look.notes.append(f"promise held {released['held']} ms")


def own(look, writes, *rows):
    look.needs(writes["rounds"] == writes["written"] == 200 and all(row["written"] for row in rows), "a write failed")
    look.needs(writes["met"] >= 20, "Resume met too few writes")
    look.needs(not any(row["waited"] for row in rows[::2]), "a Resume that nobody chose")
    look.must(not (writes["own"] or any(row["own"] for row in rows)), "an own write was saved")
    look.must(writes["saved"] == writes["rounds"] and all(row["saved"] for row in rows), "a copy was lost")
    look.must(writes["wrong"] == 0, "a look after an own write read another text")
    lost = writes["rounds"] - writes["saved"]
    early = writes["late"] + writes["missed"]
    odd = early + writes["unread"] + writes["empty"] + writes["wrong"]
    # Who missed a copy never finds it later. Each lost one has a reason and took the whole 5 s, and so has each second look, 60 ms after the first.
    look.needs(early <= writes["rounds"] and writes["missed"] <= lost <= odd and (not lost or writes["ms"] >= 5000)
               and (writes["looks"] > 1) <= (odd > 0) <= (writes["looks"] > 1 or lost > 0)
               and writes["looks"] >= 1 and writes["ms"] >= max(30, (writes["looks"] - 1) * 60), "numbers that contradict each other")
    look.notes.append(f"Resume met the write itself {writes['met']} times of 200, and with the clipboard thread a write or a look "
                      f"{sum(row['waited'] for row in rows)} times of 20")
    look.notes.append(f"copies after it: {lost} lost. The first look got an old count {writes['late']} times and missed a copy {writes['missed']} times. "
                      f"Looks that gave up reading {writes['unread']}, read no text {writes['empty']}, another text {writes['wrong']}. "
                      f"At most {writes['looks']} looks and {writes['ms']} ms for one copy")


def race(look, *rows):
    *rows, late = rows
    look.needs(all(row["on"] == 1 for row in rows), "the clicks did nothing")
    look.needs(all(row["waited"] or not row["ms"] for row in rows), "numbers that contradict each other")
    look.must(all(row["saved"] for row in rows), "a copy was lost")
    look.must(late["saved"] == 0, "a copy made in Pause was saved")
    look.must(max(row["ms"] for row in rows) < SLOW, "Resume took long without a promise")
    look.notes.append(f"Resume waited {sum(row['waited'] for row in rows)} times of 200, at most {max(row['ms'] for row in rows)} ms")


CHECKS = {"turns": turns, "menu": menu, "wait": wait, "paused-promise": paused_promise, "held": held, "held-fresh": held, "cancel": cancel, "own": own, "race": race}


def pairs(rows):
    names = [name for name, _ in rows]
    if len(set(names)) != len(names):
        raise ValueError("a name twice")
    return dict(rows)


def possible(row, limit):
    """Every number is whole and one that trial.rs can write."""
    most = lambda key: limit * 1000 if key in ("ms", "slowest", "held") else limit * 1000 // PAUSE + 1 if key in ("looks", "expected", "off", "unsure", "wrong") else 1
    top = {key: MOST.get((row["fact"], key), MOST.get(key, most(key))) for key in row}
    # The promised value in the history, and not a time.
    top["held"] = 1 if row["fact"] == "history" else top.get("held")
    return all(type(value) is int and (key == "general" or 0 <= value <= top[key]) for key, value in row.items() if key != "fact")


def programs(folder):
    """The digest of every program that build.sh made, right after it did."""
    rows = [re.fullmatch(r"([0-9a-f]{64})  ([\w-]+)", line) for line in (folder / "build/programs.sha256").read_text().splitlines()]
    want = ["units-product", *(f"units-{name}" for name in INPUTS["units"]), "trial-product", *(f"trial-{name}" for name in INPUTS["trials"])]
    if not all(rows) or [row[2] for row in rows] != want or len({row[1] for row in rows}) != len(want):
        raise ValueError("other programs than build.sh makes, or two alike")
    return {row[2]: row[1] for row in rows}


def scenario(folder, arm, name):
    """Look at one run."""
    look, file = Look(), folder / "trial" / f"{arm}.{name}"
    read = lambda what: Path(f"{file}.{what}").read_text()
    try:
        out, err, ended = read("stdout"), read("stderr"), json.loads(read("end"))
        # Killed in the middle of a line, that one says nothing.
        whole = out[:out.rfind("\n") + 1]
        rows = [json.loads(line, object_pairs_hook=pairs) for line in whole.splitlines()]
        facts = [row["fact"] for row in rows]
        code, timed_out, same, seconds, program = (ended[key] for key in ("exit", "timed_out", "same", "seconds", "program"))
        built = programs(folder)[f"trial-{arm}"]
        if type(code) is not int or type(timed_out) is not bool or type(seconds) not in (int, float) or not 0 <= seconds < float("inf"):
            raise ValueError("an end that cannot be")
    except (OSError, ValueError, KeyError, TypeError) as why:
        look.doubts.add(f"no whole evidence: {why!r}")
        return look
    limit = next(limit for one, what, limit in RUNS if (one, what) == (arm, name))
    look.needs(same is True and program == built, "the program changed")
    # It is only stopped at its limit, and then never ends by itself.
    look.needs(limit <= seconds <= limit + SAMPLED and code == -9 if timed_out else seconds <= limit + 1, "a time or an exit that cannot be")
    look.needs(facts[:1] == ["start"], "the trial did not begin")
    if look.doubts:
        return look
    if "panicked at" in err:
        ours = re.search(r"panicked at src/mac/clipboard/trial\.rs", err)
        (look.doubts if ours else look.broken).add("a fault of the trial" if ours else "Clept's code panicked")
    elif facts[-1] == "never came" and code == 1 and not timed_out:
        look.broken.add("Pause never ended, or did not stay")
    elif timed_out:
        look.broken.add("it hung")
    elif code < 0 and out == whole and (facts[-1], tuple(rows[-1])[1:]) == END:
        look.doubts.add(f"it ended with {code} after its last line")
    elif code != 0:
        (look.broken if code < 0 else look.doubts).add(f"it ended with {code}")
    elif out != whole or [(row["fact"], tuple(row)[1:]) for row in rows] != [START, *LINES[name], END] \
            or not all(possible(row, limit) for row in rows):
        look.doubts.add("other lines than expected")
    elif rows[-1]["general"] != 0:
        look.doubts.add("the general pasteboard changed")
    elif rows[-1]["asked"] != (name != "turns") or rows[-1]["unlocked"] > rows[-1]["asked"]:
        look.doubts.add("the clipboard thread did not ask once for the pasteboard")
    elif seconds < LEAST[name]:
        look.doubts.add("it was too fast to have waited")
    else:
        look.must(rows[-1]["unlocked"] == 0, "the pasteboard was asked for without the lock")
        look.notes.append(f"{seconds} s, the real general pasteboard was {'the same object' if rows[0]['general_same'] else 'another object'} for a second thread")
        look.seconds = seconds
        CHECKS[name](look, *rows[1:-1])
    return look


# ---- the product's own test ----------------------------------------------------------


def unit(folder, name):
    """What is wrong with the test of this product, or None."""
    try:
        out, err, code = ((folder / "units" / f"{name}.{what}").read_text() for what in ("stdout", "stderr", "exit"))
    except OSError as why:
        return f"no whole evidence: {why!r}"
    # All others of the library, by name in inputs.json. No try takes a minute.
    done = rf"0 ignored; 0 measured; {len(INPUTS['tests'][0]['ok']) - 1} filtered out; finished in (\d?\d\.\d\d)s\n\n"
    if name == "product":
        # Its twenty tries at an empty pasteboard alone take 0.6 s.
        good = code == "0\n" and (ran := re.fullmatch(rf"\nrunning 1 test\ntest {TEST} \.\.\. ok\n\ntest result: ok\. 1 passed; 0 failed; {done}", out)) and float(ran[1]) >= 0.6
        return None if good and "panicked" not in err else "it did not pass"
    failed = rf"\nrunning 1 test\ntest {TEST} \.\.\. FAILED\n\nfailures:\n\nfailures:\n    {TEST}\n\ntest result: FAILED\. 0 passed; 1 failed; {done}"
    want = INPUTS["units"][name]
    # AppKit may write lines of its own, but there is one panic and it is this one.
    said = rf"(?m)^thread '{TEST}' \(\d+\) panicked at src/mac/clipboard\.rs:{want['line']}:\d+:\n{re.escape(want['text'])}{re.escape(NOTE)}"
    return None if code == "101\n" and re.fullmatch(failed, out) and re.search(said, err) and err.count("panicked at") == 1 else "it did not fail exactly as asked"


def tests(said):
    """Whether these are exactly the product's tests on macOS, each program in its order. Other lines are what the tests print."""
    parts = re.split(r"(?m)^running (\d+) tests?$", said)
    if len(parts) != 2 * len(INPUTS["tests"]) + 1 or re.search(r"(?m)^test ", parts[0]):
        return False
    for number, part, want in zip(parts[1::2], parts[2::2], INPUTS["tests"], strict=True):
        ok = re.findall(r"(?m)^test (\S+) \.\.\. ok$", part)
        ignored = re.findall(r"(?m)^test (\S+) \.\.\. ignored, .+$", part)
        lines = re.findall(r"(?m)^test .*$", part)
        result = re.fullmatch(r"test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured; 0 filtered out; finished in \d?\d\.\d\ds", lines[-1]) if lines else None
        if not result or [int(result[1]), int(result[2])] != [len(want["ok"]), len(want["ignored"])] or len(lines) != int(number) + 1 \
                or int(number) != len(ok) + len(ignored) or sorted(ok) != want["ok"] or sorted(ignored) != want["ignored"]:
            return False
    return True


def build(folder):
    """What is wrong with the build, Clippy, the programs or all tests, or None."""
    try:
        codes = {one: (folder / "build" / f"{one}.exit").read_text() for one in ("source", "core", "clippy", "tests", "units", "controls", "trial")}
        said = (folder / "build/units.log").read_text()
        programs(folder)
    except (OSError, ValueError) as why:
        return f"no whole evidence: {why!r}"
    if set(codes.values()) != {"0\n"}:
        return f"not all ended well: {codes}"
    return None if tests(said) else "a test is missing, not ok or not known"


def verdict(folder):
    lines, faults, no, unknown = [], [], [], []

    def add(name, wrong, to):
        lines.append(f"{name}: {wrong or 'as asked'}")
        if wrong:
            to.append(name)

    add("build, Clippy and all tests", build(folder), faults)
    add("own test", unit(folder, "product"), faults)
    for name in INPUTS["units"]:
        add(f"own test without {name}" if name != "old" else "own test on f893b51e", unit(folder, name), faults)
    for arm, name, _ in RUNS:
        look = scenario(folder, arm, name)
        if arm == "product":
            add(name, "; ".join([*(f"NO: {one}" for one in sorted(look.broken)), *(f"INCONCLUSIVE: {one}" for one in sorted(look.doubts))]),
                unknown if look.doubts else no)
        else:
            exact = not look.doubts and look.broken == set(INPUTS["trials"][arm]["broken"])
            add(f"{name} with {arm}", "" if exact else f"broken {sorted(look.broken)}, unclear {sorted(look.doubts)}", faults)
        lines += [f"    {note}" for note in look.notes]
    first = (f"INCONCLUSIVE: {', '.join(faults)}" if faults else f"NO: {', '.join(no)}" if no else f"INCONCLUSIVE: {', '.join(unknown)}" if unknown
             else "SHOWN")
    return "\n".join([first, "", *lines])


if __name__ == "__main__":
    said = verdict(Path(sys.argv[1]))
    print(said)
    sys.exit(not said.startswith("SHOWN"))
