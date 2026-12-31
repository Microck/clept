"""Runs one test once and judges it. Only for a disposable Mac of GitHub Actions.

once.py built JSON TARGET               prints the one test program that cargo's JSON names
once.py run STEP PROGRAM OUT [APP]      STEP is a key of STEPS. OUT gets new files STEP.*. Exit 0 only for the verdict that step asks for.
"""
import contextlib
import ctypes
import json
import os
import platform
import re
import signal
import subprocess
import sys
import time
from pathlib import Path

HEADLESS = "tests::a_show_in_the_turn_of_a_close_opens_the_list_again"
GUEST = "a_show_in_the_turn_of_a_pick_opens_the_list_again"
ENDS = "the_window_ends_with_its_input"
DELETE = "delete_is_for_selected_search_text_first"
SAME = "assertion `left == right` failed"
# The test, and the end of a control's one panic. None has to pass.
STEPS = {
    "1-headless": (HEADLESS, None),
    "2-ends": (ENDS, None),
    "3-guest": (GUEST, None),
    "4-delete": (DELETE, None),
    "5-no-closing-headless": (HEADLESS, rf"{SAME}\n  left: \(Some\(Hide\), Some\(Focus\)\)\n right: \(Some\(Open\(None\)\), None\)\n"),
    "6-no-closing-guest": (GUEST, r"LOST: the Show did not open the list again\n"),
    "7-no-report-guest": (GUEST, rf'{SAME}: NOT TOLD: the tray does not hear of the close\n  left: Err\(Timeout\)\n right: Ok\("closed 2"\)\n'),
    "8-no-report-ends": (ENDS, rf'{SAME}\n  left: \["pick"\]\n right: \["pick", "closed"\]\n'),
}
LIMIT = 90
# Seconds for what a test left to end by itself. This one kills the tray, and its picker ends a moment later.
PATIENCE = {"4-delete": 10}
PANIC = re.compile(r"^thread '[^\n]*' (?:\(\d+\) )?panicked at [^\n]+:\d+:\d+:\n", re.M)
# What says that the test never got to its question. An idle window: the machine was slower than 15 seconds.
VOID = re.compile(r'INCONCLUSIVE|left: Ok\("idle |waited too long for (?:the list|the window to read the Show);')


def ran_once(said, test, listed, ok):
    """Whether exactly this test ran, once, and ended like this. The headless one writes its pick to the real stdout."""
    noise = r"(?:pick 0 [0-9a-f]+\n)?" if test == HEADLESS else ""
    end = rf"{listed - 1} filtered out; finished in \d+\.\d\ds\n\n"
    rest = (rf"ok\n\ntest result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; {end}" if ok else
            rf"FAILED\n\nfailures:\n\nfailures:\n    {test}\n\ntest result: FAILED\. 0 passed; 1 failed; 0 ignored; 0 measured; {end}")
    return re.fullmatch(rf"\nrunning 1 test\ntest {test} \.\.\. {noise}{rest}", said) is not None


def judge(step, end, said, erred, listed):
    test, wanted = STEPS[step]
    if end["timed_out"] or end["left"] or end["exit"] not in (0, 101):
        return "INCONCLUSIVE"
    ok = end["exit"] == 0
    if not ran_once(said, test, listed, ok):
        return "INCONCLUSIVE"
    panics = list(PANIC.finditer(erred))
    if ok:
        # A panic of a thread does not fail a test by itself.
        return "INCONCLUSIVE" if panics or wanted else "PASSED"
    if len(panics) != 1 or VOID.search(erred):
        return "INCONCLUSIVE"
    if wanted is None:
        return "FAILED"
    return "CONFIRMED" if re.match(wanted, erred[panics[0].end():]) else "INCONCLUSIVE"


def names(program, *more):
    said = subprocess.run([program, "--list", *more], stdout=subprocess.PIPE, text=True, check=True, timeout=60).stdout
    return re.findall(r"^(.+): test$", said, re.M)


def alive(group):
    """The processes of a group that still run. A dead one that nobody has collected yet does not count."""
    said = subprocess.run(["/bin/ps", "-axo", "pid=,pgid=,stat="], stdout=subprocess.PIPE, text=True, check=True).stdout
    rows = [line.split() for line in said.splitlines()]
    return [int(pid) for pid, its, state in rows if int(its) == group and not state.startswith("Z")]


def start(command, out, step, env, limit=LIMIT, patience=None):
    """In a group of its own, which its windows share. Whatever is left of that is an end that proves nothing."""
    patience = PATIENCE.get(step, 0) if patience is None else patience
    with open(out / f"{step}.out", "xb") as said, open(out / f"{step}.err", "xb") as erred:
        test = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=said, stderr=erred, start_new_session=True)
        timed_out = False
        try:
            test.wait(limit)
        except subprocess.TimeoutExpired:
            timed_out = True
        ended = time.monotonic()
        left = [] if timed_out else alive(test.pid)
        waited = 0
        while left and waited < patience:
            time.sleep(0.1)
            left = alive(test.pid)
            waited = round(time.monotonic() - ended, 2)
        with contextlib.suppress(ProcessLookupError, PermissionError):
            os.killpg(test.pid, signal.SIGKILL)
        test.wait()
    return {"command": command, "exit": test.returncode, "timed_out": timed_out, "left": left, "waited": waited}


def guard(guest):
    want = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1"}
    wrong = {name: os.environ.get(name) for name, value in want.items() if os.environ.get(name) != value}
    assert platform.system() == "Darwin" and not wrong, f"Only for a disposable Mac of GitHub, and once: {wrong}"
    if guest:
        # Only looks, and asks for nothing.
        graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
        for look in (graphics.CGPreflightPostEventAccess, services.AXIsProcessTrusted):
            look.restype = ctypes.c_bool
            assert look(), "INCONCLUSIVE: this program may not press keys"


def main(step, program, out, app=None):
    test, wanted = STEPS[step]
    guest = test != HEADLESS
    guard(guest)
    assert (app is not None) == guest, "The guest tests need an app, and the headless one takes none"
    assert not guest or (Path(app) / "Contents/MacOS/clept").is_file(), app
    listed, ignored = names(program), names(program, "--ignored")
    assert listed.count(test) == 1 and ignored.count(test) == guest, f"{test} is not in the list once"
    command = [program, *(["--ignored"] if guest else []), "--exact", "--nocapture", "--test-threads=1", test]
    out = Path(out)
    end = start(command, out, step, {**os.environ, **({"CLEPT_APP": app} if guest else {})})
    end["verdict"] = judge(step, end, *((out / f"{step}.{part}").read_text() for part in ("out", "err")), len(listed))
    (out / f"{step}.json").write_text(json.dumps(end, indent=1) + "\n")
    print(f"{step}: {end['verdict']}")
    return end["verdict"] != ("CONFIRMED" if wanted else "PASSED")


def built(file, target):
    rows = [json.loads(line) for line in Path(file).read_text().splitlines() if line.startswith("{")]
    found = [row["executable"] for row in rows if row.get("executable") and row["target"]["name"] == target and row["profile"]["test"]]
    assert len(found) == 1, found
    print(found[0])


if __name__ == "__main__":
    if sys.argv[1:2] == ["built"]:
        built(*sys.argv[2:])
    else:
        assert sys.argv[1:2] == ["run"], __doc__
        sys.exit(main(*sys.argv[2:]))
