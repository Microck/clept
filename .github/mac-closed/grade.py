"""Judges what the tests said, by contract.md. Reads only files and starts nothing.

grade.py units FOLDER | grade.py list FOLDER permanent|probe|resize | grade.py proof FOLDER | grade.py resize FOLDER
"""
import datetime
import json
import re
import sys
from pathlib import Path

INPUTS = json.loads((Path(__file__).resolve().parent / "inputs.json").read_text())
CAT = "a_stopped_process_takes_one_message_from_its_pipe_and_does_nothing_with_it"
PENDING = "a_list_on_its_way_ends_a_paste"
RESIZE = "a_drag_and_then_return_pastes"
# Name of the files, tests, app, test, whether it is ignored without being asked for, what it must do, limit in seconds.
STEPS = [
    ("1-cat", "probe", None, CAT, False, "pass", 60),
    ("2-negative", "probe", "negative", PENDING, True, "fail", 120),
    ("3-candidate", "probe", "candidate", PENDING, True, "pass", 120),
    ("4-picked", "permanent", "candidate", "a_picked_item_is_pasted", True, "pass", 120),
    ("5-several", "permanent", "candidate", "each_of_several_items_is_pasted", True, "pass", 120),
    ("6-elsewhere", "permanent", "candidate", "a_list_opened_elsewhere_ends_a_paste", True, "pass", 120),
]
RESIZE_STEP = ("resize", "resize", "candidate", RESIZE, True, "pass", 90)
# Seen in earlier runs beside a test that passed. Nothing else may be there.
NOISE = re.compile(
    r"rune: GPU setup failed for this window \(no Apple GPU backend is enabled \(enable Rune's `metal-backend` or "
    r"`wgpu-metal-fallback` feature\)\); using the CPU renderer\n"
    r"|Keyboard Layouts: (?:duplicate keyboard layout identifier -\d+|keyboard layout identifier -\d+ has been replaced with -\d+)\.\n")
# Good evidence may only have these beside STARTUP. NOISE stays for message(), so that a failure with them is still a failure.
LAYOUTS = "Keyboard Layouts"
# What macOS wrote in earlier runs at the first start with the list at the text cursor, always these seven lines. That is 4-picked here. See started().
STARTUP = re.compile(
    r"(20[0-9]{2}-[0-9]{2}-[0-9]{2}) (?:[01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\.[0-9]{3} clept\[[1-9][0-9]{0,4}:[1-9][0-9]{0,19}\] "
    + re.escape("TISFileInterrogator updateSystemInputSources false but old data invalid: currentCacheHeaderPtr nonNULL? 0, "
                "->cacheFormatVersion 0, ->magicCookie 00000000, inputSourceTableCountSys 0\n"
                + "".join(f"Keyboard Layouts: duplicate keyboard layout identifier -{old}.\n"
                          f"Keyboard Layouts: keyboard layout identifier -{old} has been replaced with -{new}.\n"
                          for old, new in ((17410, 28673), (30769, 28674), (14934, 28675)))))
# Nobody has shown that STARTUP is harmless. It is known for this app on this image and nowhere else.
MACHINE = {"ImageOS": "macos15", "ImageVersion": "20261215.0602.1", "system": "15.8.3", "RUNNER_ENVIRONMENT": "github-hosted", "RUNNER_ARCH": "ARM64",
           "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/perf/desktop"}
APP = "a0166f4f9848a474d481c83fffe21d0a5a9c4b0b513142b8edf1ecd4ea148d3b"
NOTE = "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
UNDER = "Clept pasted under the list"
# What tests 4 and 6 say when they were too slow themselves.
SLOW = ("the list opened too late", "the way back took too long", "the test took too long to let go of Shift", "TextEdit answered only ")


def ran_once(stdout, test, tests, how, between=""):
    """Whether exactly this test ran, once, and ended like this. `between` is a pattern for what it printed itself."""
    end = r"finished in \d+\.\d\ds\n\n"
    if how == "ok":
        rest = rf"ok\n\ntest result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; {tests - 1} filtered out; {end}"
    else:
        rest = rf"FAILED\n\nfailures:\n\nfailures:\n    {test}\n\ntest result: FAILED\. 0 passed; 1 failed; 0 ignored; 0 measured; {tests - 1} filtered out; {end}"
    return re.fullmatch(rf"\nrunning 1 test\ntest {test} \.\.\. {between}{rest}", stdout)


def message(stderr, test):
    """What the only panic said, or None when there is any other text. Without the lines of NOISE."""
    kept = "".join(line for line in stderr.splitlines(keepends=True) if not NOISE.fullmatch(line))
    found = re.fullmatch(rf"\nthread '{test}' \(\d+\) panicked at tests/macos\.rs:(\d+):\d+:\n(.*\n){re.escape(NOTE)}", kept, re.DOTALL)
    return None if not found or "panicked at" in found[2] else (int(found[1]), found[2])


def started(step, ended, stderr):
    """Whether this is STARTUP from the first letter on, once, then at most lines about the GPU, in 4-picked, and its files name the known app and machine."""
    name, tests, app, test, *_ = step
    found = STARTUP.match(stderr)
    if name != "4-picked" or not found:
        return False
    rest = stderr[found.end():]
    if LAYOUTS in rest or NOISE.sub("", rest):
        return False
    try:
        datetime.date.fromisoformat(found[1])  # The pattern lets 02-31 through.
        machine, before = ended["environment"], ended["hashes"]["before"]
        program = f"/closed/{app}/Clept.app/Contents/MacOS/clept"
        (its_tests, tests_hash), (its_app, app_hash) = sorted(before.items(), key=lambda one: one[0].endswith(program))
        return ({key: machine[key] for key in MACHINE} == MACHINE
                and (ended["test"], ended["app"], ended["killed"], ended["left"]) == (test, app, {}, []) and type(ended["exit"]) is int
                and before == ended["hashes"]["after"] and its_app.endswith(program) and app_hash == APP
                and its_tests.endswith(f"/evidence/package/{tests}-tests") and tests_hash == machine["packages"][f"{tests}-tests"]
                and bool(re.fullmatch("[0-9a-f]{64}", tests_hash)))
    except (AttributeError, KeyError, TypeError, ValueError):
        return False


def judge(step, ended, stdout, stderr):
    """What one test means: "as asked", "NO: why" or "INCONCLUSIVE: why"."""
    name, tests, _, test, _, must, _ = step
    count = len(INPUTS["tests"][tests])
    if ended.get("timed_out") is not False or ended.get("problems") != []:
        return f"INCONCLUSIVE: {name} ran out of time, or: {ended.get('problems')}"
    if ended["exit"] == 0 and ran_once(stdout, test, count, "ok"):
        quiet = not NOISE.sub("", stderr) and LAYOUTS not in stderr or started(step, ended, stderr)
        if must == "pass":
            return "as asked" if quiet else f"INCONCLUSIVE: {name} passed and wrote something unknown"
        return f"INCONCLUSIVE: {name} passed, so the probe proves nothing"
    said = message(stderr, test)
    if ended["exit"] != 101 or not ran_once(stdout, test, count, "failed") or not said:
        return f"INCONCLUSIVE: {name} left an exit or output that is neither a pass nor one plain failure"
    line, text = said
    if must == "fail":
        verdict = f'assertion `left == right` failed: {UNDER}, and the field holds "onetwon"\n  left: 2\n right: 0\n'
        right = text == verdict and line == INPUTS["verdict_line"]
        if right and LAYOUTS in stderr:
            return f"INCONCLUSIVE: {name} failed as asked and wrote something unknown"
        return "as asked" if right else f"INCONCLUSIVE: {name} failed in another way: {text!r}"
    if test == PENDING:
        under = line == INPUTS["verdict_line"] and text.startswith(f"assertion `left == right` failed: {UNDER}, and the field holds ")
        return f"{'NO' if under else 'INCONCLUSIVE'}: {name}: {text!r}"
    if test == CAT or any(text.removeprefix("assertion `left == right` failed: ").startswith(slow) for slow in SLOW):
        return f"INCONCLUSIVE: {name}: {text!r}"
    return f"NO: {name}: {text!r}"


def read(folder, name):
    """The end and both outputs of one test. Never fails for a missing or broken file, which is no result."""
    try:
        ended = json.loads((folder / f"{name}.end").read_text())
        stdout, stderr = (folder / f"{name}.stdout").read_text(), (folder / f"{name}.stderr").read_text()
        if STARTUP.match(stderr):
            # read_text() makes \r\n and \r into \n. STARTUP is only known letter for letter, so here the real line ends count.
            with open(folder / f"{name}.stderr", newline="") as exact:
                stderr = exact.read()
            # judge() sees no files, so what started() asks of the machine goes with the end. A broken one is as good as none.
            try:
                machine = json.loads((folder / "environment.json").read_text())
            except (OSError, ValueError):
                machine = None
            if isinstance(ended, dict):
                ended["environment"] = machine
        return ended, stdout, stderr
    except (OSError, ValueError):
        return {"problems": ["its files are missing or broken"]}, "", ""


def proof(folder):
    """All of it, from the files alone. A test after the first miss may not have run."""
    for at, step in enumerate(STEPS):
        said = judge(step, *read(folder, step[0]))
        if said != "as asked":
            later = [one[0] for one in STEPS[at + 1:] if any(folder.glob(one[0] + ".*"))]
            return said if not later else f"INCONCLUSIVE: {later} ran after a miss. {said}"
    return "PROVEN"


def resize(ended, stdout, stderr):
    """By the table of addendum-resize.md, in its order."""
    line = r"\nRESIZE (\{[^\n]*\})\n"
    found = ran_once(stdout, RESIZE, len(INPUTS["tests"]["resize"]), "ok", line)
    if ended.get("timed_out") is not False or ended.get("problems") != [] or ended.get("exit") != 0 or not found or NOISE.sub("", stderr):
        return "INCONCLUSIVE: it did not end by itself with its one line"
    try:
        saw = json.loads(found[1])
        (width, height), during, after = saw["before"], saw["during"], saw["after"]
        dragged = [width, height] == [560, 420] == saw["saved_before"] and during[0] <= width - 40 and during[1] == height and during[0] >= 360
        if not dragged or after != during:
            return f"INCONCLUSIVE: no proven drag: {saw}"
        if saw["held"]:
            return f"KEYS HELD: {saw}"
        if saw["field"] not in ("", "one") or saw["clipboard"] != "one":
            return f"WRONG: {saw}"
        if LAYOUTS in stderr:
            return "INCONCLUSIVE: it wrote something unknown"
        kept = abs(saw["saved_after"][0] - during[0]) <= 1 and saw["saved_after"][1] == 420
        if not saw["field"]:
            return f"ONLY COPIED, size {'' if kept else 'not '}saved: {saw}"
        return f"PASTED, SIZE {'' if kept else 'NOT '}SAVED: {saw}"
    except (KeyError, TypeError, ValueError, IndexError):
        return "INCONCLUSIVE: its line cannot be read"


def units(stdout, code):
    """What is wrong with the unit tests, or None."""
    if code != "0":
        return f"cargo test ended with {code}"
    results = re.findall(r"^test result: (.*)$", stdout, re.MULTILINE)
    counts = [re.fullmatch(r"ok\. (\d+) passed; 0 failed; (\d+) ignored; 0 measured; 0 filtered out; finished in .*", one) for one in results]
    if not results or not all(counts) or re.search(r"\bFAILED\b", stdout):
        return "a result is missing or not ok"
    if not sum(int(one[1]) for one in counts):
        return "no test ran"
    missing = [name for name in INPUTS["new_units"] if len(re.findall(rf"^test {re.escape(name)} \.\.\. ok$", stdout, re.MULTILINE)) != 1]
    return f"not exactly once and ok: {missing}" if missing else None


def listed(text, names):
    lines = "".join(f"{name}: test\n" for name in sorted(names))
    return text == f"{lines}\n{len(names)} tests, 0 benchmarks\n"


def main():
    what, folder = sys.argv[1], Path(sys.argv[2])
    if what == "units":
        wrong = units((folder / "units.log").read_text(), (folder / "units.exit").read_text().strip())
    elif what == "list":
        tests = INPUTS["tests"][sys.argv[3]]
        plain = [name for name in tests if name != CAT]
        program = folder / f"{sys.argv[3]}-tests"
        good = listed(Path(f"{program}.list").read_text(), tests) and listed(Path(f"{program}.ignored").read_text(), plain)
        wrong = None if good else "the names are not the expected ones"
    elif what in ("proof", "resize"):
        said = proof(folder) if what == "proof" else resize(*read(folder, "resize"))
        print(said)
        sys.exit(said != "PROVEN" and what == "proof")
    else:
        wrong = "what?"
    print(wrong or "good")
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
