"""judge.py EVIDENCE. The rules of plan.md. Ends with 0 only when the whole study has a sound answer, see succeeds()."""
import hashlib, json, re, sys
from pathlib import Path

TEST = "each_of_several_items_is_pasted"
PROGRAMS = {"control": "5ab9c3c6c231c7f3538183d7211f9ba219d5427de140dc90c2d0bb1d48436ad0",
            "candidate": "7870987c66e4dd7a0dff14e4155fd4130ba4e631313d8b45ffe729d826d6cd60"}
TESTS = "43a2b582ebce6260ca5b05fc006188bfde00e50611577cacffe89ece2b4d33ad"
CLEAN = [(f"clean/{at}-{arm}", arm, "clear") for at, arm in enumerate(
    "candidate control control candidate control candidate candidate control".split(), 1)]
PAIRS = [start for at in range(1, 7) for start in (
    (f"pairs/{at}-control", "control", "clear"), (f"pairs/{at}-candidate", "candidate", "leave" if at % 2 else "clear"))]
ENDINGS = ("found", "act", "before", "program", "log", "after", "exit")
SINGLE = {"kit.sha256", "package.log", "environment.json", "done"}
STATES = ("hid", "session")
MODIFIERS, CMD = 0xFF0000, 0x100000
SECOND_TEXT, LIST = "waited too long for both texts in TextEdit", "waited too long for the list"
SECOND = 10**9
CHECKED = ["package/control.tar", "package/candidate.tar", "package/build.json", "package/tests",
           "control/Clept.app/Contents/MacOS/clept", "candidate/Clept.app/Contents/MacOS/clept"]


class Unfit(Exception):
    """The record does not say what happened."""


def need(true, what):
    if not true:
        raise Unfit(what)


def number(value, most=2**64):
    return type(value) is int and 0 <= value < most


def state(file):
    seen = json.loads(file.read_text())
    need(set(seen) == {"at", "end", "new_v", "running", *STATES}, f"{file.name}: fields")
    need(number(seen["at"]) and number(seen["end"]) and seen["at"] <= seen["end"] and number(seen["new_v"]), f"{file.name}: numbers")
    need(type(seen["running"]) is list and set(seen["running"]) <= {"clept", "TextEdit"}, f"{file.name}: running")
    for name in STATES:
        one = seen[name]
        need(set(one) == {"flags", "keys", "count"} and number(one["flags"]), f"{file.name}: {name}")
        need(type(one["keys"]) is list and all(number(key, 128) for key in one["keys"]), f"{file.name}: {name} keys")
        need(set(one["count"]) == {"down", "up", "flags"} and all(map(number, one["count"].values())), f"{file.name}: {name} count")
    return seen


def held(seen):
    """Modifiers and keys of both states, and the modifiers of a new event."""
    return [(seen[name]["flags"] & MODIFIERS, seen[name]["keys"]) for name in STATES], seen["new_v"] & MODIFIERS


def nothing(seen):
    """No key held. Which programs still run is another matter: at the end of a test they may still be closing."""
    return held(seen) == ([(0, []), (0, [])], 0)


def only_cmd(seen):
    states, new = held(seen)
    # The shipped app sends V alone, marked Cmd. Whether macOS then counts the key itself as down too is not known.
    return new == CMD and all(flags == CMD and set(keys) <= {54, 55} for flags, keys in states)


def counts(seen):
    return [seen[name]["count"] for name in STATES]


# The whole log, so nothing can stand beside its one test, one status and one result. Between the name and the status
# macOS and Rune may write lines of their own.
HEAD = rf"\nrunning 1 test\ntest {TEST} \.\.\. (?P<noise>(?:.*\n)*?)"
TAIL = r"0 ignored; 0 measured; 14 filtered out; finished in (?P<seconds>\d+\.\d\d)s\n\n"
PASSED = re.compile(HEAD + r"ok\n\ntest result: ok\. 1 passed; 0 failed; " + TAIL)
FAILED = re.compile(
    HEAD + rf"\nthread '{TEST}' \(\d+\) panicked at (?P<place>tests/macos\.rs:\d+:\d+):\n(?P<message>(?:.*\n)+?)"
    r"note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n(?P<later>(?:.*\n)*?)"
    rf"FAILED\n\nfailures:\n\nfailures:\n    {TEST}\n\ntest result: FAILED\. 0 passed; 1 failed; " + TAIL)
# What only the test's own frame may say.
FRAME = re.compile(r"test result:|running \d+ tests?\b|\btest \S+ \.\.\.|panicked at|failures:|\bFAILED\b|^\s*ok\s*$", re.M)
# `until` gives up after 15 s. A pass sleeps 2 s in the test itself: 500 ms each for TextEdit in front, after both texts and
# in `expect`, 200 for the list, and 15 for each of 20 key events. Opening, pasting and looking come on top.
TIMEOUT, LEAST = 15, 2


def outcome(log, code):
    """What the test says, as long as the log is whole, its exit says the same and it took the time that this takes."""
    says = PASSED.fullmatch(log) or FAILED.fullmatch(log)
    need(says, "log: not one test with one status and one result")
    parts = says.groupdict()
    need(not any(FRAME.search(parts.get(part) or "") for part in ("noise", "message", "later")), "log: says more than one thing")
    seconds = float(parts["seconds"])
    if says.re is PASSED:
        need(code == 0, "log and exit disagree")
        need(seconds >= LEAST, "log: too quick for a pass")
        return "passed", seconds
    need(code == 101, "log and exit disagree")
    message = parts["message"].splitlines()[0]
    need(not message.startswith("waited too long") or seconds >= TIMEOUT, "log: too quick for this timeout")
    # Another place with the same words is another failure.
    return message if parts["place"] == "tests/macos.rs:111:9" else f"{message} ({parts['place']})", seconds


def start(folder, name, arm, how, last):
    """Reads one start. `last` is the state after the one before."""
    for ending in ENDINGS:
        need((folder / f"{name}.{ending}").is_file(), f"no {ending}")
    file = {ending: folder / f"{name}.{ending}" for ending in ENDINGS}
    program = [line.split("  ", 1) for line in file["program"].read_text().splitlines()]
    need(len(program) == 4 and program[:2] == program[2:], "program: changed or not written twice")
    need(program[0][0] == PROGRAMS[arm] and program[0][1].endswith(f"/{arm}/Clept.app/Contents/MacOS/clept"), "program: not this app")
    need(program[1][0] == TESTS and program[1][1].endswith("/package/tests"), "program: not this test")
    found, before, after = (state(file[one]) for one in ("found", "before", "after"))
    act = json.loads(file["act"].read_text())
    need(set(act) == {"how", "at", "posted"} and act["how"] == how, "act: not as planned")
    need(act["posted"] == ([[55, 0, 0]] if how == "clear" else []), "act: other keys")
    need(found["end"] <= act["at"] <= before["at"] - SECOND and before["end"] <= after["at"], "order of times")
    if last:
        need(last["end"] <= found["at"], "order of times")
        need(held(last) == held(found), "the state changed between two starts")
    need(not before["running"], f"still running: {before['running']}")
    if how == "clear":
        need(nothing(before), "not clean before the start")
    code = file["exit"].read_text()
    need(re.fullmatch(r"\d+\n", code), "exit")
    said, seconds = outcome(file["log"].read_text(errors="replace"), int(code))
    need(after["at"] - before["end"] >= (seconds - 0.01) * SECOND, "the test says it took longer than it did")
    return {"arm": arm, "how": how, "said": said, "seconds": seconds, "found": found, "before": before, "after": after}


def common(folder):
    names = {str(path.relative_to(folder)) for path in folder.rglob("*") if not path.is_dir()}
    wanted = SINGLE | {f"{name}.{ending}" for name, _, _ in CLEAN + PAIRS for ending in ENDINGS}
    need(names <= wanted, f"files that do not belong: {sorted(names - wanted)[:3]}")
    need(SINGLE - {"done"} <= names, f"no {sorted(SINGLE - {'done'} - names)}")
    here = Path(__file__).resolve().parent
    kit = [f"{hashlib.sha256((here / name).read_bytes()).hexdigest()}  {name}" for name in ("keys.py", "run.sh", "judge.py", "plan.md")]
    need((folder / "kit.sha256").read_text().splitlines() == kit, "another kit")
    checked = (folder / "package.log").read_text().splitlines()
    need(checked and checked[0].endswith("/package.zip: OK") and checked[1:] == [f"{name}: OK" for name in CHECKED], "the package was not checked")
    about = json.loads((folder / "environment.json").read_text())
    need(about["permissions"] == {"post": True, "accessibility": True}, "may not press keys")
    need(about["system"].startswith("15."), "not macOS 15")
    need(about["run_attempt"] == "1", "not the first attempt")


PROBLEMS = (Unfit, OSError, ValueError, KeyError, TypeError, AttributeError, IndexError)


def reason(error):
    return str(error) or type(error).__name__


def judge(folder):
    """The report, the clean set's verdict, the diagnostic's, and what is missing from the whole record."""
    lines, failed, starts, broken, last, shared = [], [], {}, {}, None, None
    try:
        common(folder)
    except PROBLEMS as error:
        shared = reason(error)
    for name, arm, how in CLEAN + PAIRS:
        try:
            one = starts[name] = start(folder, name, arm, how, last)
        except PROBLEMS as error:
            broken[name] = reason(error)
            # The next start has nothing to be compared with.
            last = None
            lines.append(f"{name:20} UNFIT: {broken[name]}")
            continue
        last = one["after"]
        was, left = ("nothing" if nothing(one[when]) else "only Cmd" if only_cmd(one[when]) else str(held(one[when])) for when in ("before", "after"))
        lines.append(f"{name:20} held before: {was}; {one['said']}, {one['seconds']} s; held after: {left}")
        one["right"] = (one["said"] == "passed" and nothing(one["after"]) if arm == "candidate" else
                        one["said"] == SECOND_TEXT and only_cmd(one["after"]))
        if arm == "candidate" and how == "clear" and not one["right"]:
            failed.append(name)
    unsound = [shared] if shared else []
    for name, arm, how in CLEAN + PAIRS:
        in_set = (name, arm, how) in CLEAN
        # A lost candidate start from a clean state could have been a failure, so without it there is no pass.
        if name in broken and (in_set or arm == "candidate" and how == "clear"):
            unsound.append(f"{name}: {broken[name]}")
        elif in_set and arm == "control" and not starts[name]["right"]:
            unsound.append(f"{name}: the shipped app did something else")
    # Without its shared record no start counts, a failed one neither.
    if failed and not shared:
        clean = "THE CLEAN SET FAILS: " + ", ".join(failed)
    elif unsound or failed:
        clean = "THE CLEAN SET IS INCONCLUSIVE"
    else:
        clean = "THE CLEAN SET PASSES"
    lines += [f"  problem: {what}" for what in unsound]
    missing = [*([shared] if shared else []), *broken, *([] if (folder / "done").is_file() else ["no end marker"])]
    said, why = diagnostic(starts, missing, lines)
    return lines, clean, f"THE DIAGNOSTIC: {said}{why}", missing


def succeeds(clean, diagnostic, missing):
    """Only a clean set that passes and a diagnostic with an answer, from all 20 starts and the end marker."""
    return clean == "THE CLEAN SET PASSES" and diagnostic.split(": ")[1] in ("SHOWN", "REFUTED") and not missing


def diagnostic(starts, missing, lines):
    if missing:
        return "INCONCLUSIVE", ", not all of it is there and sound"
    if not all(starts[f"pairs/{at}-control"]["right"] for at in range(1, 7)):
        return "INCONCLUSIVE", ", the shipped app did something else"
    dirty = [(starts[f"pairs/{at}-control"], starts[f"pairs/{at}-candidate"]) for at in (1, 3, 5)]
    for shipped, candidate in dirty:
        if not (only_cmd(candidate["found"]) and only_cmd(candidate["before"])):
            return "INCONCLUSIVE", ", Cmd was not held until the start"
        if not counts(shipped["after"]) == counts(candidate["found"]) == counts(candidate["before"]):
            return "INCONCLUSIVE", ", there was a key event in between"
    # A counter that does not see the test's own keys says nothing by standing still. Then only run.sh vouches for that.
    blind = [name for at, name in enumerate(STATES) if any(
        counts(one["before"])[at]["down"] >= counts(one["after"])[at]["down"] for one in starts.values())]
    lines.append(f"  key counters: {'see no posted keys in ' + ' and '.join(blind) if blind else 'see posted keys in both states'}")
    # A pass that leaves something held is none.
    after_cmd = [candidate["said"] if candidate["said"] != "passed" or candidate["right"] else "passed, but left keys held" for _, candidate in dirty]
    after_nothing = [starts[f"pairs/{at}-candidate"]["right"] for at in (2, 4, 6)]
    if after_cmd == [LIST] * 3 and all(after_nothing):
        return "SHOWN", ": with the Cmd of the shipped app held the candidate opens no list, and after one key up of Cmd it passes"
    if after_cmd == ["passed"] * 3:
        return "REFUTED", ": the candidate passes with the Cmd of the shipped app held"
    return "INCONCLUSIVE", f", after Cmd: {after_cmd}, after nothing: {after_nothing}"


if __name__ == "__main__":
    report, clean, extra, missing = judge(Path(sys.argv[1]))
    print("\n".join([*report, "", clean, extra, f"THE RECORD IS INCOMPLETE: {', '.join(missing)}" if missing else "THE RECORD IS COMPLETE: 20 starts",
                     "The verdict of run 52834730291 stays THE FIX FAILS."]))
    sys.exit(not succeeds(clean, extra, missing))
