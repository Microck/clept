"""What Clept did when Launch Services started it, by contract.md: PASTES, REFUSED BY MACOS or UNKNOWN.

normal.py pilot EVIDENCE
judge.py is the judge of run 52858270270, byte for byte, and still decides everything else. This answers its question about Launch Services,
where nothing at all is no answer any more, and asks more of the record around every start. It only makes things stricter. later/study.py uses
the same.
"""
import hashlib
import importlib.util
import math
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
JUDGE = "430e1f3bf32df2ab49ddb0d7842b89e3bf1bc534ba62271114c975f49c1f1de0"
# The study program of run 52858270270. It is not built again.
TESTS = "6493e229da24807a65a6b1354baf7b25ef049133e4b80e05fc7e4662cf5824cd"
KIT = ("judge.py", "keys.py", "normal.py", "run.sh", "watch.py")
PASTES, REFUSED, UNKNOWN = "PASTES", "REFUSED BY MACOS", "UNKNOWN"
# In src/mac/clipboard.rs, reached only when macOS does not trust Clept with Accessibility.
QUESTION = ("Press ⌘V to paste this", "macOS lets Clept paste only a single line of text by itself. To have it paste everything, turn on Clept in the "
            "list in System Settings.")
BUTTONS = ("Open System Settings", "Not Now")
GAP_MS = 100
HIGH = 100
STILL_MS = 250   # as in watch.py
# How the hash list of a start names what took part: Clept, the test, and for the study both receivers.
PLACES = ("/Clept.app/Contents/MacOS/clept", "", "/a.app/Contents/MacOS/receiver", "/b.app/Contents/MacOS/receiver")


def load(folder=HERE):
    """The frozen judge with this answer in it. Raises unless it is the frozen one."""
    file = Path(folder) / "judge.py"
    if hashlib.sha256(file.read_bytes()).hexdigest() != JUDGE:
        raise ValueError("judge.py is not the judge of run 52858270270")
    spec = importlib.util.spec_from_file_location("frozen_judge", file)
    J = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(J)
    J.outcomes = {}   # by machine and build
    launched, machine = J.launched, J.machine

    class Record(J.Record):
        def __init__(self, base, hashes, test):
            super().__init__(base, hashes, test)
            self.problems += unclean(J, base, len(hashes), self.passed)

    class Block(J.Block):
        def __init__(self, base, *rest, **more):
            super().__init__(base, *rest, **more)
            self.base, self.about = base, {}

    def kit_of(folder, names=KIT):
        return "".join(f"{hashlib.sha256((Path(folder) / name).read_bytes()).hexdigest()}  {name}\n" for name in names)

    def with_about(folder, *rest):
        blocks, normal, problems, extra, about = machine(folder, *rest)
        if about.get("tests") != TESTS:
            problems.append("another study program than in run 52858270270")
        for block in normal.values():
            block.about = about
        return blocks, normal, problems, extra, about

    def answer(arm, block):
        how = launched(arm, block)
        outcome, why = judged(J, block, how)
        J.outcomes[block.base.parent.parent.name, arm] = outcome
        print(f"  NORMAL LAUNCH, {arm}: {outcome}")
        J.show("why it is not known", why)
        if outcome != UNKNOWN:
            return True if outcome == PASTES else "nothing"
        # A fault that was seen stays one.
        return False if block.faults else None

    J.Record, J.Block, J.kit_of, J.machine, J.launched = Record, Block, kit_of, with_about, answer
    J.ENDINGS = (*J.ENDINGS, "ask")
    J.PACKAGE = ["study.zip", *J.PACKAGE]
    return J


def unclean(J, base, count, passed):
    """What the frozen judge lets pass around a start: no names in the hash list, a panic in a log that says ok, a program that stayed open."""
    why = []
    try:
        lines = base.with_name(f"{base.name}.program").read_text().splitlines()
        paths = [re.fullmatch("[0-9a-f]{64}  (/.+)", line)[1] for line in lines]
        if lines[:count] != lines[count:] or len(set(paths[:count])) != count \
                or not all(path.endswith(place) for path, place in zip(paths[:count], PLACES)):
            why.append("not the same list of programs with their paths before and after")
        # After a failure both can be, and then the failure counts.
        if passed and "panicked" in base.with_name(f"{base.name}.log").read_text():
            why.append("the log says ok and has a panic")
        if passed and J.strict(base.with_name(f"{base.name}.after").read_text())["running"] != []:
            why.append("Clept, a receiver or TextEdit was still open after the end")
    except J.UNREADABLE as fault:
        why.append(f"no whole record: {fault!r}")
    return why


def judged(J, block, how):
    """(outcome, why it is not known)."""
    try:
        said = J.strict(block.base.with_name(f"{block.base.name}.ask").read_text())
        why = watched(J, block, said)
        if how is True:
            why += ["a window of Clept that nobody explained"] * bool(new(said)) + ["a question was read, but all was pasted"] * bool(said["reads"])
        else:
            why += refused(J, block, said)
    except J.UNREADABLE as fault:
        why = [f"no whole record of the windows: {fault!r}"]
    return (UNKNOWN if why else PASTES if how is True else REFUSED), why


def new(said):
    return [one for one in said["came"] if one["pid"] == said["menu"]]


def high(step):
    return step["place"][3] >= HIGH


def possible(J, said, one):
    """Whether what is written of a window can be true: its steps in the order of time, each another one, all while somebody looked."""
    before = {"absent": -1, "seen": -1, "layer": None, "place": None}
    for step in one["steps"]:
        if not J.whole(step["absent"], step["seen"]) or not said["first"] <= step["absent"] <= step["seen"] <= said["end"] \
                or not (before["absent"] < step["absent"] and before["seen"] < step["seen"]) \
                or [step[name] for name in ("layer", "place")] == [before[name] for name in ("layer", "place")] \
                or len(step["place"]) != 4 or not all(type(number) in (int, float) and math.isfinite(number) for number in step["place"]):
            return False
        before = step
    return J.whole(one["last"]) and before["absent"] <= one["last"] <= said["end"]


def watched(J, block, said):
    """What holds for each outcome: who looked at whom, and that every window is explained."""
    begin, end, about, why = block.rows[0][0], block.rows[-1][0], block.about, []
    def bad(what, wrong):
        if wrong:
            why.append(what)
    bad("the watcher was in another run", [said[name] for name in ("run_id", "run_attempt", "sha")] != [about.get(name) for name in ("run_id", "run_attempt", "sha")])
    bad("the watcher looked at another process", (said["menu"], said["program"]) != (begin["pids"][0], begin["program"]) or said["pid"] in begin["pids"])
    bad("the watcher was not trusted", said["trusted"] is not True)
    pick = block.picks[0][0] if block.picks else {}
    bad("the watcher did not look from before the first pick to the end", not J.whole(said["first"], said["end"]) or said["over"] is not True or not begin["read"] <= said["first"] < pick.get("start", 0)
        or said["end"] < end["read"])
    bad("Clept had a window from the start", any(high(step) for one in said["had"] for step in one["steps"]))
    came, programs = said["came"], said["programs"]
    bad("fewer looks than it takes", not J.whole(said["looks"]) or said["looks"] < 1 + max(1, len({step["seen"] for steps in [*(one["steps"] for one in came), *(one["steps"][1:] for one in said["had"])] for step in steps})))
    bad("not the programs of the menu process and of each that opened a window", set(programs) != {str(said["menu"]), *(str(one["pid"]) for one in came)})
    bad("the menu process is another program", (programs.get(str(said["menu"])) or [None, None])[1] != begin["program"])
    lists, last = [], {}
    for one in [*said["had"], *came]:
        bad("a window has no steps that can be true", not possible(J, said, one))
        bad("a window came again before it was gone", one["steps"][0]["absent"] < last.get(one["id"], 0))
        last[one["id"]] = one["last"]
    for one in came:
        if one["pid"] != said["menu"]:
            known = programs.get(str(one["pid"])) == [said["menu"], f"{begin['program']} picker"]
            bad(f"a window that nobody explained: {one}, {programs.get(str(one['pid']))}", not known)
            lists += [one["steps"][0]["seen"]] * known
    bad("the list of a pick was not seen", any(not any(row["start"] <= seen <= row["gone"] for seen in lists) for row, _ in block.picks))
    bad("a read with windows and an error, or with neither", any(("windows" in one) == ("error" in one) for one in said["reads"]))
    return why


def words(tree):
    """(role, text) of a window and everything in it that has a title or a text."""
    yield from ((tree["Role"], tree[name]) for name in ("Title", "Value") if tree[name])
    for one in tree["inside"]:
        yield from words(one)


def refused(J, block, said):
    """Why it is not proven that macOS did not trust Clept. Nothing when it is."""
    why = []
    def bad(what, wrong):
        if wrong:
            why.append(what)
    scenes = [row.get("scene") for row, _, _ in block.rows]
    bad("other rows than one pick", scenes != ["begin", "clocks", "timing", "end"])
    # As the frozen judge says it, and nothing beside it.
    asked = f"{block.base.name}.jsonl:3 timing return-80: timing: Clept asked something"
    bad("something else is wrong with the check, or Clept did not ask", block.problems != [asked])
    bad("another fault than a lost paste", dict(block.faults) != {"lost": 1})
    bad("something reached a receiver", any(got.count or got.strays for _, *both in block.rows for got in both))
    asks = new(said)
    bad("not exactly one new window of Clept", len(asks) != 1)
    bad("the window was never seen at its size", not any(high(step) for one in asks for step in one["steps"]))
    if why:
        return why
    ask, (row, a, b), end = asks[0], block.rows[2], block.rows[3][0]
    steps = ask["steps"]
    # It can come small and grow. When it came is when it was first there at any size.
    first, last, grown = steps[0], steps[-1], next(at for at, step in enumerate(steps) if high(step))
    bad("the window did not come after Return went up", not row["up"] <= first["absent"])
    bad("nobody looked when the window came", first["seen"] - first["absent"] > GAP_MS * J.MS)
    bad("nobody looked when the window grew", steps[grown]["seen"] - steps[grown]["absent"] > GAP_MS * J.MS)
    bad("the window grew after the study had seen it", steps[grown]["absent"] > row["read"])
    bad("the window was small again", not all(map(high, steps[grown:])))
    bad("the window did not stay", ask["last"] < end["start"] - GAP_MS * J.MS)
    # It can get it from the list only after Return went up, and loses it then.
    turns = [(time, on) for time, on in a.keyboard if time >= row["up"]]
    bad("A did not lose the keyboard to the window", [on for _, on in turns] not in ([False], [True, False]) or abs(turns[-1][0] - first["seen"]) > GAP_MS * J.MS)
    bad("a receiver had the keyboard again", b.keyboard != [] or any(got.keyboard for got in block.rows[3][1:]))
    reads = said["reads"]
    good = [one for one in reads if "windows" in one]
    bad("the question was not read twice", len(good) < 2 or reads[-2:] != good[-2:])
    bad("it was not read while the study ran", not all(J.whole(one["start"], one["end"]) and one["start"] <= one["end"] for one in reads)
        or any(one["end"] > two["start"] for one, two in zip(reads, reads[1:])) or not reads or not first["seen"] <= reads[0]["start"] or reads[-1]["end"] > end["read"])
    bad("the window changed after the first read", bool(reads) and last["seen"] > reads[0]["start"])
    for one in good:
        bad("a read while the window did not stand still", not last["seen"] + STILL_MS * J.MS <= one["start"] or not one["end"] <= ask["last"])
        if len(one["windows"]) != 1:
            bad("Accessibility knows not exactly one window", True)
            continue
        window, = one["windows"]
        bad("Accessibility read something else than a window", window["tree"]["Role"] != "AXWindow")
        bad("Accessibility read another window", window["pid"] != said["menu"] or any(abs(x - y) > 1 for x, y in zip(window["place"], last["place"], strict=True)))
        found = sorted(words(window["tree"]))
        wanted = sorted([*(("AXStaticText", text) for text in QUESTION), *(("AXButton", text) for text in BUTTONS)])
        bad(f"another question: {found}", found != wanted)
    bad("the question changed", any(one["windows"] != good[0]["windows"] for one in good))
    return why


if __name__ == "__main__":
    if sys.argv[1:2] != ["pilot"] or len(sys.argv) != 3:
        sys.exit("usage: normal.py pilot EVIDENCE")
    sys.exit(not load().pilot(sys.argv[2])[0])
