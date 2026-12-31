"""Runs each scenario of contract.md and addendum.md once, and lets judge.py decide. Only on the disposable machine of the one job.

Every program leads a process group of its own, which also has the other programs that it starts. Nothing is ended by its name.
"""
import contextlib
import hashlib
import importlib.util
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

KIT = Path(__file__).resolve().parent
# Seconds from the job's first own step to its end: 80 minutes less 3 for the checkout before, and 5 for the upload.
JOB = 72 * 60
STEP = 35 * 60 - 30  # and a rest for the verdict
spec = importlib.util.spec_from_file_location("judge", KIT / "judge.py")
judge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(judge)


def guard():
    want = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/perf/desktop"}
    wrong = {name: os.environ.get(name) for name, value in want.items() if os.environ.get(name) != value}
    assert not wrong, f"Only for GitHub's own machines, on perf/desktop, and once: {wrong}"
    held = [name for name in ("GH_TOKEN", "GITHUB_TOKEN", "MACOS_CERTIFICATE", "APPLE_API_KEY") if os.environ.get(name)]
    assert not held, f"{held} may not be here"
    return Path(os.environ["RUNNER_TEMP"]) / "pause", Path(os.environ["GITHUB_WORKSPACE"]) / "evidence"


def fits(needs, left):
    """Nothing may begin that could be cut off by the limits of the workflow, as half a run says nothing."""
    if needs > left:
        sys.exit(f"INCONCLUSIVE: {needs:.0f} s needed and {left:.0f} s left")


def digest(file):
    return hashlib.sha256(Path(file).read_bytes()).hexdigest()


def end(group):
    with contextlib.suppress(ProcessLookupError, PermissionError):
        os.killpg(group, signal.SIGKILL)


def run(arm, scenario, limit, work, out):
    name, program = f"{arm}.{scenario}", out / "programs" / f"trial-{arm}"
    folder = work / name
    folder.mkdir(parents=True)
    env = {key: value for key, value in os.environ.items() if not key.startswith(("RUST", "CLEPT"))} | {"CLEPT_DIR": str(folder)}
    began, before, timed_out = time.monotonic(), digest(program), False
    with open(out / "trial" / f"{name}.stdout", "xb") as said, open(out / "trial" / f"{name}.stderr", "xb") as err:
        test = subprocess.Popen([program, scenario], env=env, stdin=subprocess.DEVNULL, stdout=said, stderr=err, start_new_session=True)
        try:
            test.wait(limit)
        except subprocess.TimeoutExpired:
            timed_out = True
            # Where it hangs, from its own stacks.
            subprocess.run(["sample", str(test.pid), "2", "-file", str(out / "trial" / f"{name}.sample")], timeout=30, check=False,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        finally:
            end(test.pid)
            test.wait()
            seconds = round(time.monotonic() - began, 2)
    row = {"exit": test.returncode, "timed_out": timed_out, "seconds": seconds, "same": digest(program) == before, "program": before}
    (out / "trial" / f"{name}.end").write_text(json.dumps(row, indent=1))
    print(name, row, flush=True)


def main():
    work, out = guard()
    began = time.monotonic()
    # Until the end, verdict.txt is the one of build.sh, which says INCONCLUSIVE.
    assert (out / "verdict.txt").read_text().startswith("INCONCLUSIVE")
    fits(35 * 60, JOB - (time.time() - int((work.parent / "began").read_text())))
    # Fails when it was there before, so nothing can run twice.
    (out / "trial").mkdir()
    for arm, scenario, limit in judge.RUNS:
        fits(limit + judge.SAMPLED, STEP - (time.monotonic() - began))
        run(arm, scenario, limit, work, out)
    verdict = judge.verdict(out)
    (out / "verdict.txt").write_text(verdict + "\n")
    print(verdict)
    sys.exit(not verdict.startswith("SHOWN"))


if __name__ == "__main__":
    main()
