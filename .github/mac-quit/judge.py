"""Judges what the tests, the watcher and keys.py left, by contract.md and amendment.md. Reads only files and starts nothing.

judge.py units FOLDER | judge.py list FOLDER | judge.py proof FOLDER
"""
import hashlib
import json
import math
import re
import sys
from pathlib import Path

INPUTS = json.loads((Path(__file__).resolve().parent / "inputs.json").read_text())
ENDS, SAME_TURN = "the_window_ends_with_its_input", "a_quit_in_the_turn_of_a_pick_ends_the_window"
PROGRAM, MODIFIERS = "Clept.app/Contents/MacOS/clept", 0xFF0000
# What a missing or malformed file can raise here.
BROKEN = (OSError, LookupError, TypeError, ValueError, StopIteration, ArithmeticError, AttributeError)
# Name of the files, app, test, what it must do.
STEPS = [("1-old-ends", "old", ENDS, "pass"), ("2-old-same-turn", "old", SAME_TURN, "hang"),
         ("3-candidate-ends", "candidate", ENDS, "pass"), ("4-candidate-same-turn", "candidate", SAME_TURN, "pass")]
# Seen in earlier runs beside a test that passed.
NOISE = re.compile(
    r"rune: GPU setup failed for this window \(no Apple GPU backend is enabled \(enable Rune's `metal-backend` or "
    r"`wgpu-metal-fallback` feature\)\); using the CPU renderer\n"
    r"|Keyboard Layouts: (?:duplicate keyboard layout identifier -\d+|keyboard layout identifier -\d+ has been replaced with -\d+)\.\n")
QUITTING = re.compile(r"rune: still quitting (\d+) ms after the quit started: last step ([\w.]+), \d+ ms ago\n")
NOTE = "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
# The state column of Apple's ps, adv_cmds-235: print.c, state().
STATE = re.compile(r"[RUSITH?][<N]?X?E?V?L?s?\+?")
# As Rust writes (i32, i64, f64, f64) with {:?}.
PANEL = r"\((\d+), (-?\d+), (\d+\.\d+), (\d+\.\d+)\)"
PANELS = re.sub(r"\((?=\\d|-)", "(?:", PANEL)
WAITED = re.compile(
    r"waited too long for the window's process to end; in front: (?:None|Some\(\"[^\"\n]*\"\)), keys pressed so far: \d+, "
    rf"held: 0x([0-9a-f]+), copies so far: \d+, windows of Clept: \[((?:{PANELS}(?:, {PANELS})*)?)\]\n")


def ran_once(stdout, test, ok):
    """Whether exactly this test ran, once, and ended like this."""
    end = rf"{len(INPUTS['tests']) - 1} filtered out; finished in \d+\.\d\ds\n\n"
    if ok:
        rest = rf"ok\n\ntest result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; {end}"
    else:
        rest = rf"FAILED\n\nfailures:\n\nfailures:\n    {test}\n\ntest result: FAILED\. 0 passed; 1 failed; 0 ignored; 0 measured; {end}"
    return re.fullmatch(rf"\nrunning 1 test\ntest {test} \.\.\. {rest}", stdout)


def hold(right, why):
    if not right:
        raise ValueError(why)


def number(one):
    return type(one) in (int, float) and math.isfinite(one) and one >= 0


def whole(one):
    return type(one) is int and one > 0


def look(file):
    """One look of keys.py at the keys, whole."""
    seen = json.loads(file.read_text())
    states = [seen["hid"], seen["session"]]
    hold(all(type(one) is list for one in (seen["running"], *(state["keys"] for state in states))), f"{file.name} is not a look at the keys")
    numbers = [seen["new_v"], *(one for state in states for one in (state["flags"], *state["keys"]))]
    hold(all(type(one) is int and one >= 0 for one in numbers) and whole(seen["at"]) and whole(seen["end"]) and seen["at"] <= seen["end"],
         f"{file.name} is not a look at the keys")
    return seen


def clean(seen):
    """As in keys.py, which only applies it before a test."""
    return not (seen["running"] or seen["new_v"] & MODIFIERS or any(seen[one]["flags"] & MODIFIERS or seen[one]["keys"] for one in ("hid", "session")))


def ready(folder, at):
    """Whether this step may start, by its key files. Fails if not, else gives the time. The runner asks this right before the test."""
    name = STEPS[at][0]
    found, act, before = look(folder / f"{name}.found"), json.loads((folder / f"{name}.act").read_text()), look(folder / f"{name}.before")
    hold(act["how"] == "clear" and act["posted"] == [[55, 0, 0]] and whole(act["at"]), "Cmd was not let go of as planned")
    hold(found["end"] <= act["at"] <= before["at"], "the key files are out of order")
    hold(not at or look(folder / f"{STEPS[at - 1][0]}.after")["end"] <= found["at"], "it began before the last step was over")
    hold(clean(before), "keys were held or a program was running before")
    return before["end"]


def identity(folder, step, ended):
    """Fails unless the right programs ran, by path and hash."""
    name, app, test, _ = step
    hold(ended["app"] == app and ended["test"] == test, "it belongs to another step")
    package, program = folder.parent / "package", ended["program"]
    hold(program.endswith(f"/quit/{app}/{PROGRAM}"), "the program of another arm")
    listed = [line.split(None, 1)[0] for line in (package / "files.sha256").read_text().splitlines() if line.split(None, 1)[1:] == [PROGRAM]]
    hold(len(listed) == 1 and re.fullmatch("[0-9a-f]{64}", listed[0]) and listed[0] != INPUTS["old"]["program"], "no candidate of its own in the package")
    tests = [path for path in ended["hashes"]["before"] if path.endswith("/package/tests")]
    want = {program: INPUTS["old"]["program"] if app == "old" else listed[0], **{path: hashlib.sha256((package / "tests").read_bytes()).hexdigest() for path in tests}}
    hold(len(tests) == 1 and ended["hashes"] == {"before": want, "after": want}, "other programs than packed")


def windows(ended):
    """What the watcher saw of the window's processes, only the rows that ps could read. Fails if that is no use."""
    seen, took = ended["windows"], (ended["ended"] - ended["began"]) / 1e9
    hold(whole(ended["pid"]) and len({one["pid"] for one in seen} | {ended["pid"]}) == len(seen) + 1, "two processes with one number")
    good = []
    for one in seen:
        hold(whole(one["pid"]) and one["parent"] == ended["pid"] and one["program"] == ended["program"], "a window of somebody else")
        hold(type(one["start"]) is str and one["start"].strip(), "a window without a start")
        for asked, used, state, answered in one["rows"]:
            hold(all(map(number, (asked, used, answered))) and asked <= answered <= took, "a time that cannot be")
            hold(type(state) is str and STATE.fullmatch(state), "a state that ps does not print")
        hold(all(a[3] <= b[0] and a[0] < b[0] for a, b in zip(one["rows"], one["rows"][1:])), "its times go back")
        # ps writes "?" and no time for a process that it could not read, as when it is just ending.
        rows = [row for row in one["rows"] if row[2][0] != "?"]
        hold(rows and all(a[1] <= b[1] for a, b in zip(rows, rows[1:])), "its processor time goes back")
        hold(all(b[0] - a[0] <= 2 for a, b in zip(rows, rows[1:])), "the watcher looked away for over 2 s")
        good.append({**one, "rows": rows})
    return good


def busy(rows):
    """Hundredths of a second that it ran between two rows which both lie in its last 10 s, as ps wrote them."""
    first = next(row for row in rows if rows[-1][3] - row[0] <= 10)
    return round((rows[-1][1] - first[1]) * 100)


def hang(code, seen, stdout, stderr, test):
    """(points 1 and 4, why it is not the whole signature or None)."""
    quits = QUITTING.findall(stderr)
    kept = "".join(line for line in stderr.splitlines(keepends=True) if not NOISE.fullmatch(line) and not QUITTING.fullmatch(line))
    panic = re.fullmatch(rf"\nthread '{test}' \(\d+\) panicked at tests/macos\.rs:(\d+):\d+:\n(.*\n){re.escape(NOTE)}", kept, re.DOTALL)
    if code != 101 or not ran_once(stdout, test, False) or not panic:
        return False, "neither a pass nor one plain failure"
    waited = WAITED.fullmatch(panic[2])
    if int(panic[1]) != INPUTS["until_line"] or not waited:
        text = panic[2]
        if '"pick", "closed"' in text and test == SAME_TURN:
            return False, "the quit came a turn later"
        if "assertion failed: alone.is_open()" in text:
            return False, "the pick was not held back, or the list closed otherwise"
        return False, f"it failed in another way: {text!r}"
    if int(waited[1], 16) & MODIFIERS:
        return False, f"keys were held at the end: 0x{waited[1]}"
    if len(seen) != 1 or seen[0]["rows"][-1][0] - seen[0]["rows"][0][0] < 14:
        return False, "not one window process that stayed"
    panels = re.findall(PANEL, waited[2])
    if len(panels) != 1 or int(panels[0][0]) != seen[0]["pid"] or panels[0][1] == "0" or float(panels[0][3]) < 240:
        return True, "it hangs, but its list is not the one still on the screen"
    times = [int(ms) for ms, _ in quits]
    gaps = [b - a for a, b in zip([0, *times], times)]
    if len(quits) not in (4, 5) or {step for _, step in quits} != {"quit.start"} or not all(3000 <= gap < 3500 for gap in gaps):
        return True, f"it hangs, but not after the start of a quit: {quits}"
    ran = busy(seen[0]["rows"])
    if ran < 500:
        return True, f"it hangs, but waits: it ran {ran / 100:.2f} s of its last 10"
    return True, None


def judge(folder, at):
    """What step `at` means, from its files alone: "as asked", "NO: why" or "INCONCLUSIVE: why"."""
    step = name, app, test, must = STEPS[at]
    try:
        ended = json.loads((folder / f"{name}.end").read_text())
        if ended["problems"] != [] or ended.get("timed_out") is not False or ended["left"] != [] or ended["killed"] != {}:
            return f"INCONCLUSIVE: {name} ran out of time, or: {ended['problems']}"
        stdout, stderr = ((folder / f"{name}.{kind}").read_text() for kind in ("stdout", "stderr"))
        identity(folder, step, ended)
        after = look(folder / f"{name}.after")
        hold(whole(ended["began"]) and whole(ended["ended"]) and ready(folder, at) <= ended["began"] < ended["ended"] <= after["at"], "the key files are out of order")
        hold(clean(after), "keys were held or a program was running after")
        hold(type(ended["exit"]) is int, "no exit")
        seen = windows(ended)
        if ended["exit"] == 0 and ran_once(stdout, test, True):
            if NOISE.sub("", stderr):
                return f"INCONCLUSIVE: {name} passed and wrote something unknown"
            if not 1 <= len(seen) <= (2 if test == ENDS else 1):
                return f"INCONCLUSIVE: {name} passed with other windows than expected"
            return "as asked" if must == "pass" else f"INCONCLUSIVE: {name} passed, so the fault does not show here"
        hangs, why = hang(ended["exit"], seen, stdout, stderr, test)
        if must == "hang":
            return "as asked" if hangs and not why else f"INCONCLUSIVE: {name}: {why}"
        if hangs and app == "candidate":
            return f"NO: {name}: the candidate does not end either ({why or 'the same signature'})"
        return f"INCONCLUSIVE: {name}: {why or 'it hangs'}"
    except BROKEN as wrong:
        return f"INCONCLUSIVE: {name}: its files do not hold: {wrong!r}"


def proof(folder):
    """All of it, from the files alone."""
    for at, step in enumerate(STEPS):
        said = judge(folder, at)
        if said != "as asked":
            later = [one[0] for one in STEPS[at + 1:] if any(folder.glob(one[0] + ".*"))]
            return said if not later else f"INCONCLUSIVE: {later} ran after a miss. {said}"
    return "SHOWN"


def units(stdout, code):
    """What is wrong with the unit tests, or None."""
    results = re.findall(r"^test result: (.*)$", stdout, re.MULTILINE)
    counts = [re.fullmatch(r"ok\. (\d+) passed; 0 failed; \d+ ignored; 0 measured; 0 filtered out; finished in .*", one) for one in results]
    if code != "0" or not results or not all(counts) or re.search(r"\bFAILED\b", stdout):
        return "a result is missing or not ok"
    passed = sum(int(one[1]) for one in counts)
    return None if passed == INPUTS["units"] else f"{passed} passed and not {INPUTS['units']}"


def main():
    what, folder = sys.argv[1], Path(sys.argv[2])
    if what == "units":
        wrong = units((folder / "units.log").read_text(), (folder / "units.exit").read_text().strip())
    elif what == "list":
        want = "".join(f"{name}: test\n" for name in INPUTS["tests"]) + f"\n{len(INPUTS['tests'])} tests, 0 benchmarks\n"
        wrong = None if all((folder / f"tests.{kind}").read_text() == want for kind in ("list", "ignored")) else "the names are not the expected ones"
    elif what == "proof":
        said = proof(folder)
        print(said)
        sys.exit(said != "SHOWN")
    else:
        wrong = "what?"
    print(wrong or "good")
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
