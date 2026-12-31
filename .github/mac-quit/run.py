"""Runs the four steps of contract.md and amendment.md, each once, and stops at the first miss. Only on the disposable machine of the one job.

run.py old ZIP | run.py main | run.py clean
Everything a test leaves is ended by its process number. Nothing is ever ended by its name alone.
"""
import contextlib
import ctypes
import hashlib
import importlib.util
import json
import os
import platform
import re
import signal
import subprocess
import sys
import tarfile
import threading
import time
import zipfile
from pathlib import Path

KIT = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("judge", KIT / "judge.py")
judge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(judge)
INPUTS, LIMIT = judge.INPUTS, 90
# Apple builds a second one, ps_lowpriv, which knows no processor time.
PS = "/bin/ps"


def now():
    """The clock of keys.py. Linux, for the checks only, names it otherwise."""
    return time.clock_gettime_ns(getattr(time, "CLOCK_UPTIME_RAW", time.CLOCK_MONOTONIC))


def guard():
    want = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/perf/desktop"}
    wrong = {name: os.environ.get(name) for name, value in want.items() if os.environ.get(name) != value}
    assert not wrong, f"Only for GitHub's own machines, on perf/desktop, and once: {wrong}"
    held = [name for name in ("GH_TOKEN", "GITHUB_TOKEN", "MACOS_CERTIFICATE", "APPLE_API_KEY") if os.environ.get(name)]
    assert not held, f"{held} may not be here"
    return Path(os.environ["RUNNER_TEMP"]) / "quit", Path(os.environ["GITHUB_WORKSPACE"]) / "evidence"


def digest(file):
    return hashlib.sha256(Path(file).read_bytes()).hexdigest()


def seconds(text):
    """The processor time as macOS's ps writes it: minutes:seconds.hundredths. Fails for anything else."""
    found = re.fullmatch(r"(\d+):([0-5]\d\.\d\d)", text)
    if not found:
        raise ValueError(f"no processor time: {text!r}")
    return int(found[1]) * 60 + float(found[2])


def processes():
    """Every process by its number and start."""
    # One -o for each, as macOS takes all after the first "=" for the title of that column.
    columns = [part for name in ("pid", "ppid", "pgid", "uid", "lstart", "stat", "time", "comm") for part in ("-o", f"{name}=")]
    said = subprocess.run([PS, "-axww", *columns], env={**os.environ, "LC_ALL": "C"}, stdout=subprocess.PIPE, text=True, check=True).stdout
    rows = {}
    for line in said.splitlines():
        pid, parent, group, user, *start, state, used, program = (line.split(None, 11) + [""])[:12]
        rows[int(pid), " ".join(start)] = {"parent": int(parent), "group": int(group), "user": int(user), "state": state, "used": used, "program": program}
    return rows


def owned(group, before, places):
    """What a test started and what still runs of it, also stopped. A dead one that nobody has collected yet does not count."""
    return {key: row for key, row in processes().items() if not row["state"].startswith("Z") and (
        row["group"] == group or key not in before and row["user"] == os.getuid() and row["program"].startswith(tuple(places)))}


def end(group, before, places):
    """Kills them and says which. Looks again each time, so a number that somebody else has got since is left alone."""
    killed = {}
    for _ in range(50):
        left = owned(group, before, places)
        if not left:
            break
        for (pid, start), row in left.items():
            killed[f"{pid} {start}"] = row
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)
        time.sleep(0.1)
    return killed, [str(key) for key in owned(group, before, places)]


def watch(group, program, over, seen, wrong, began):
    """Notes [asked, processor time, state, answered] of each window's process, and touches none. An error makes the step void."""
    try:
        while not over.wait(0.25):
            asked, rows = (now() - began) / 1e9, processes()
            answered = (now() - began) / 1e9
            for (pid, start), row in rows.items():
                if row["group"] == group and row["program"] == program and not row["state"].startswith("Z"):
                    one = seen.setdefault((pid, start), {"pid": pid, "start": start, "parent": row["parent"], "program": program, "rows": []})
                    one["rows"].append([asked, seconds(row["used"]), row["state"], answered])
    except Exception as error:
        wrong.append(f"the watcher failed: {error!r}")


def run(command, env, stdout, stderr, limit, places, program, note=lambda state: None):
    """One start with its real end. The test leads a group of its own, and its children stay in it."""
    before = set(processes())
    seen, wrong, over = {}, [], threading.Event()
    with open(stdout, "xb") as out, open(stderr, "xb") as err:
        began = now()
        test = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err, start_new_session=True)
        watcher = threading.Thread(target=watch, args=(test.pid, program, over, seen, wrong, began))
        watcher.start()
        timed_out = False
        try:
            note({"group": test.pid, "before": sorted(before)})
            test.wait(limit)
        except subprocess.TimeoutExpired:
            timed_out = True
        finally:
            over.set()
            # The test waits for its window itself, so nothing may be left here.
            killed, left = end(test.pid, before, places)
            test.wait()
            watcher.join()
    return {"exit": test.returncode, "timed_out": timed_out, "began": began, "ended": now(), "pid": test.pid, "program": program, "killed": killed, "left": left,
            "windows": list(seen.values()), "watcher": wrong}


def allowed():
    """Only looks. Nothing here asks for a permission."""
    graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    said = {}
    for name, look in {"post": graphics.CGPreflightPostEventAccess, "accessibility": services.AXIsProcessTrusted}.items():
        look.restype = ctypes.c_bool
        said[name] = look()
    return said


def unpack(tar, to, names):
    want = {name: sha for sha, name in (line.split(None, 1) for line in names.splitlines())}
    with tarfile.open(tar) as packed:
        rows = packed.getmembers()
        assert all(row.isfile() or row.isdir() for row in rows), "something other than files and folders"
        assert sorted(row.name for row in rows if row.isfile()) == sorted(want), "other files than in the list"
    subprocess.run(["tar", "xf", str(tar), "-C", str(to)], check=True)
    wrong = [name for name, sha in want.items() if digest(to / name) != sha]
    assert not wrong, f"wrong files: {wrong}"


def unpack_old(archive, to):
    """70c2decc from run 52909899400. Stops at the first wrong hash, and nothing in it is started here."""
    to.mkdir(parents=True)
    pins = INPUTS["old"]
    assert digest(archive) == pins["zip"], "wrong ZIP"
    with zipfile.ZipFile(archive) as packed:
        for name in ("candidate.tar", "files.sha256"):
            (to / name).write_bytes(packed.read(f"package/{name}"))
    assert digest(to / "candidate.tar") == pins["tar"], "wrong TAR"
    assert digest(to / "files.sha256") == pins["files"], "wrong list of files"
    unpack(to / "candidate.tar", to, (to / "files.sha256").read_text())
    assert digest(to / "Clept.app/Contents/MacOS/clept") == pins["program"], "wrong program"


def start(at, work, out, proof):
    name, app, test, _ = judge.STEPS[at]
    tests, program, problems = out / "package/tests", work / app / "Clept.app/Contents/MacOS/clept", []
    hashes = {"before": {str(part): digest(part) for part in (tests, program)}}
    # Writes down what is held, lets go of Cmd, writes it down again, and fails when something is still held or running.
    keys = [sys.executable, "-I", "-B", str(KIT / "keys.py")]
    if subprocess.run([*keys, "start", str(proof / name), "clear"]).returncode:
        problems.append("keys were held or a program was running before")
    try:
        judge.ready(proof, at)
    except judge.BROKEN as wrong:
        problems.append(f"it may not start: {wrong!r}")
    ended = {}
    if not problems:
        env = {key: value for key, value in os.environ.items() if not key.startswith("RUST")}
        env["CLEPT_APP"] = str(work / app / "Clept.app")
        command = [str(tests), "--ignored", "--exact", "--nocapture", "--test-threads=1", test]
        ended = run(command, env, proof / f"{name}.stdout", proof / f"{name}.stderr", LIMIT, [f"{work}/"], str(program),
                    lambda state: (work / "running.json").write_text(json.dumps(state)))
        (work / "running.json").unlink()
        problems += ended["watcher"]
        if ended["killed"] or ended["left"]:
            problems.append("processes were left over")
        subprocess.run([*keys, "read", str(proof / f"{name}.after")], check=True)
    hashes["after"] = {str(part): digest(part) for part in (tests, program)}
    if hashes["before"] != hashes["after"]:
        problems.append("a program changed")
    (proof / f"{name}.end").write_text(json.dumps({**ended, "test": test, "app": app, "hashes": hashes, "problems": problems}, indent=1))
    for kind in ("stdout", "stderr") if ended else ():
        print(f"--- {name}.{kind}\n{(proof / f'{name}.{kind}').read_text(errors='replace')}", flush=True)


def main():
    work, out = guard()
    what, proof = sys.argv[1], out / "proof"
    # Told to stop, it still ends what it started.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("told to stop"))
    if what == "clean":
        return tidy(work, out)
    may = allowed()
    assert all(may.values()), f"INCONCLUSIVE: this machine may not press keys: {may}"
    if what == "old":
        # So that no build is wasted on a ps that cannot read a program of this user or writes its times differently.
        [mine] = [row for (pid, _), row in processes().items() if pid == os.getpid()]
        assert mine["state"][0] != "?" and seconds(mine["used"]) >= 0, mine
        return unpack_old(Path(sys.argv[2]), work / "old")
    assert what == "main"
    # Fails when it was there before, so no test can run twice.
    proof.mkdir()
    (work / "candidate").mkdir()
    unpack(out / "package/candidate.tar", work / "candidate", (out / "package/files.sha256").read_text())
    names = ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_SHA", "GITHUB_REF", "RUNNER_NAME", "RUNNER_ENVIRONMENT", "RUNNER_ARCH", "ImageOS", "ImageVersion")
    about = {**{name: os.environ.get(name) for name in names}, "permissions": may, "system": platform.mac_ver()[0],
             "packages": {file.name: digest(file) for file in sorted((out / "package").iterdir())}, "contract": INPUTS["contract"], "amendment": INPUTS["amendment"]}
    (proof / "environment.json").write_text(json.dumps(about, indent=1))
    for at, step in enumerate(judge.STEPS):
        start(at, work, out, proof)
        said = judge.judge(proof, at)
        print(f"{step[0]}: {said}", flush=True)
        if said != "as asked":
            break
    verdict = judge.proof(proof)
    (proof / "verdict.txt").write_text(verdict + "\n")
    print(verdict)
    sys.exit(verdict != "SHOWN")


def tidy(work, out):
    """After everything, also when the step before was killed. Ends what the last test left, by the same rules."""
    did, state = {}, work / "running.json"
    if state.exists():
        saw = json.loads(state.read_text())
        did["killed"], did["left"] = end(saw["group"], {tuple(key) for key in saw["before"]}, [f"{work}/"])
    out.mkdir(exist_ok=True)
    (out / "clean.json").write_text(json.dumps(did, indent=1))
    print(did)


if __name__ == "__main__":
    main()
