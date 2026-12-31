"""Runs the tests of contract.md, each once, and stops at the first miss. Only on the disposable machine of the one job.

prove.py negative ZIP | prove.py main | prove.py resize | prove.py clean
Everything a test leaves is ended by its process number. Nothing is ever ended by its name alone.
"""
import contextlib
import ctypes
import hashlib
import json
import os
import platform
import secrets
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile
from pathlib import Path

import importlib.util

KIT = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("grade", KIT / "grade.py")
grade = importlib.util.module_from_spec(spec)
spec.loader.exec_module(grade)
INPUTS = grade.INPUTS
TEXTEDIT = "/System/Applications/TextEdit.app/Contents/MacOS/TextEdit"


def guard():
    want = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/perf/desktop"}
    wrong = {name: os.environ.get(name) for name, value in want.items() if os.environ.get(name) != value}
    assert not wrong, f"Only for GitHub's own machines, on perf/desktop, and once: {wrong}"
    held = [name for name in ("GH_TOKEN", "GITHUB_TOKEN", "MACOS_CERTIFICATE", "APPLE_API_KEY") if os.environ.get(name)]
    assert not held, f"{held} may not be here"
    return Path(os.environ["RUNNER_TEMP"]) / "closed", Path(os.environ["GITHUB_WORKSPACE"]) / "evidence"


def digest(file):
    return hashlib.sha256(Path(file).read_bytes()).hexdigest()


# ---- processes -------------------------------------------------------------------


def processes():
    """Every process by its number and start: parent, group, user, state and program."""
    # One -o for each, as macOS takes all after the first "=" for the title of that column.
    columns = [part for name in ("pid", "ppid", "pgid", "uid", "lstart", "stat", "comm") for part in ("-o", f"{name}=")]
    said = subprocess.run(["ps", "-axww", *columns], env={**os.environ, "LC_ALL": "C"},
                          stdout=subprocess.PIPE, text=True, check=True).stdout
    rows = {}
    for line in said.splitlines():
        pid, parent, group, user, *start, state, program = (line.split(None, 10) + [""])[:11]
        rows[int(pid), " ".join(start)] = {"parent": int(parent), "group": int(group), "user": int(user), "state": state, "program": program}
    return rows


def owned(group, before, places):
    """What a test started: all of its group, also stopped ones, and what macOS started for it since `before`, whose program is in
    one of these places. TextEdit is no child of the test. A dead one that nobody has collected yet does not count."""
    return {key: row for key, row in processes().items() if not row["state"].startswith("Z") and (
        row["group"] == group
        or key not in before and row["user"] == os.getuid() and row["program"].startswith(tuple(places)))}


def end(group, before, places):
    """Kills them, stopped or not, and says which. Looks again each time, so a number that somebody else has got since is left alone."""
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


def run(command, env, stdout, stderr, limit, places, note=lambda state: None):
    """One start with its real end. The test leads a group of its own, and its children stay in it."""
    before = set(processes())
    began = time.monotonic()
    with open(stdout, "xb") as out, open(stderr, "xb") as err:
        test = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err, start_new_session=True)
        note({"group": test.pid, "before": sorted(before)})
        timed_out = False
        try:
            test.wait(limit)
        except subprocess.TimeoutExpired:
            timed_out = True
        finally:
            # On a limit, and when this program is told to stop.
            killed = left = None
            if test.poll() is None:
                killed, left = end(test.pid, before, places)
                test.wait()
    seconds = round(time.monotonic() - began, 2)
    if killed is None:
        # TextEdit and the list's process may still be ending by themselves.
        for _ in range(100):
            if not owned(test.pid, before, places):
                break
            time.sleep(0.1)
        killed, left = end(test.pid, before, places)
    return {"exit": test.returncode, "timed_out": timed_out, "seconds": seconds, "pid": test.pid, "killed": killed, "left": left}


# ---- the machine -----------------------------------------------------------------


def allowed():
    """Only looks. Nothing here asks for a permission."""
    graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    said = {}
    for name, look in {"post": graphics.CGPreflightPostEventAccess, "accessibility": services.AXIsProcessTrusted}.items():
        look.restype = ctypes.c_bool
        said[name] = look()
    return said


def security(*args):
    return subprocess.run(["security", *args], stdout=subprocess.PIPE, text=True, check=True).stdout


def quoted(text):
    return [line.strip().strip('"') for line in text.splitlines() if line.strip()]


@contextlib.contextmanager
def keychain(work):
    """A new one for the tests, and the old order afterwards."""
    chain, word = work / "closed.keychain-db", secrets.token_hex(32)
    old, first = quoted(security("list-keychains", "-d", "user")), quoted(security("default-keychain", "-d", "user"))
    (work / "keychain.json").write_text(json.dumps({"list": old, "default": first}))
    try:
        security("create-keychain", "-p", word, str(chain))
        security("unlock-keychain", "-p", word, str(chain))
        security("set-keychain-settings", "-lut", "21600", str(chain))
        security("list-keychains", "-d", "user", "-s", str(chain))
        security("default-keychain", "-d", "user", "-s", str(chain))
        yield
    finally:
        restore_keychain(work)


def restore_keychain(work):
    saved = work / "keychain.json"
    if saved.exists():
        old = json.loads(saved.read_text())
        security("list-keychains", "-d", "user", "-s", *old["list"])
        if old["default"]:
            security("default-keychain", "-d", "user", "-s", old["default"][0])
        if (work / "closed.keychain-db").exists():
            security("delete-keychain", str(work / "closed.keychain-db"))
        saved.unlink()


def unpack_negative(archive, to):
    """V+A+B from run 52874535404. Stops at the first wrong hash, and nothing in it is started here."""
    to.mkdir(parents=True)
    pins = INPUTS["negative"]
    assert digest(archive) == pins["zip"], "wrong ZIP"
    with zipfile.ZipFile(archive) as packed:
        for name in ("candidate.tar", "candidate.files.sha256"):
            (to / name).write_bytes(packed.read(name))
    assert digest(to / "candidate.tar") == pins["tar"], "wrong TAR"
    assert digest(to / "candidate.files.sha256") == pins["files"], "wrong list of files"
    unpack(to / "candidate.tar", to, (to / "candidate.files.sha256").read_text())
    assert digest(to / "Clept.app/Contents/MacOS/clept") == INPUTS["negative_program"], "wrong program"


def unpack(tar, to, names):
    want = {name: sha for sha, name in (line.split(None, 1) for line in names.splitlines())}
    with tarfile.open(tar) as packed:
        rows = packed.getmembers()
        assert all(row.isfile() or row.isdir() for row in rows), "something other than files and folders"
        assert sorted(row.name for row in rows if row.isfile()) == sorted(want), "other files than in the list"
    subprocess.run(["tar", "xf", str(tar), "-C", str(to)], check=True)
    wrong = [name for name, sha in want.items() if digest(to / name) != sha]
    assert not wrong, f"wrong files: {wrong}"


# ---- one test --------------------------------------------------------------------


def start(step, work, out, proof):
    name, tests, app, test, ignored, _, limit = step
    program, problems = out / "package" / f"{tests}-tests", []
    parts = [program] + ([work / app / "Clept.app/Contents/MacOS/clept"] if app else [])
    hashes = {"before": {str(part): digest(part) for part in parts}}
    # Writes down what is held, lets go of Cmd, writes it down again, and fails when something is still held or running.
    keys = [sys.executable, "-I", "-B", str(KIT / "keys.py")]
    if subprocess.run([*keys, "start", str(proof / name), "clear"]).returncode:
        problems.append("keys were held or a program was running before")
    ended = {}
    if not problems:
        env = {key: value for key, value in os.environ.items() if not key.startswith("RUST")}
        env.pop("CLEPT_APP", None)
        if app:
            env["CLEPT_APP"] = str(work / app / "Clept.app")
        command = [str(program), *(["--ignored"] if ignored else []), "--exact", "--nocapture", "--test-threads=1", test]
        ended = run(command, env, proof / f"{name}.stdout", proof / f"{name}.stderr", limit, [TEXTEDIT, f"{work}/"],
                    lambda state: (work / "running.json").write_text(json.dumps(state)))
        (work / "running.json").unlink()
        # A killed test leaves its history and settings behind.
        shutil.rmtree(Path(tempfile.gettempdir()) / f"clept test {ended['pid']}", ignore_errors=True)
        if ended["killed"] or ended["left"]:
            problems.append("processes were left over")
        subprocess.run([*keys, "read", str(proof / f"{name}.after")], check=True)
        if not clean(json.loads((proof / f"{name}.after").read_text())):
            problems.append("keys were held or a program was running after")
    hashes["after"] = {str(part): digest(part) for part in parts}
    if hashes["before"] != hashes["after"]:
        problems.append("a program changed")
    (proof / f"{name}.end").write_text(json.dumps({**ended, "test": test, "app": app, "hashes": hashes, "problems": problems}, indent=1))
    said = grade.read(proof, name)
    print(f"--- {name}: exit {ended.get('exit')}\n{said[1]}{said[2]}", flush=True)
    return said


def clean(seen):
    """As in keys.py, which only applies it before a test."""
    return not (seen["running"] or seen["new_v"] & 0xFF0000 or any(seen[one]["flags"] & 0xFF0000 or seen[one]["keys"] for one in ("hid", "session")))


def main():
    work, out = guard()
    what, proof = sys.argv[1], out / "proof"
    # Told to stop, it still ends what it started.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("told to stop"))
    if what == "clean":
        return tidy(work, out)
    may = allowed()
    assert all(may.values()), f"INCONCLUSIVE: this machine may not press keys: {may}"
    if what == "negative":
        return unpack_negative(Path(sys.argv[2]), work / "negative")
    if what == "resize":
        assert (proof / "verdict.txt").read_text() == "PROVEN\n", "only after PROVEN"
        diagnostic = out / "resize"
        diagnostic.mkdir()
        with keychain(work):
            said = grade.resize(*start(grade.RESIZE_STEP, work, out, diagnostic))
        (diagnostic / "outcome.txt").write_text(said + "\n")
        return print(said)
    assert what == "main"
    # Fails when it was there before, so no test can run twice.
    proof.mkdir()
    (work / "candidate").mkdir()
    unpack(out / "package/candidate.tar", work / "candidate", (out / "package/files.sha256").read_text())
    names = ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_SHA", "GITHUB_REF", "GITHUB_REPOSITORY", "RUNNER_NAME", "RUNNER_ENVIRONMENT", "RUNNER_ARCH",
             "ImageOS", "ImageVersion")
    about = {**{name: os.environ.get(name) for name in names}, "permissions": may, "system": platform.mac_ver()[0], "inputs": digest(KIT / "inputs.json"),
             "cpu": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
             "packages": {file.name: digest(file) for file in sorted((out / "package").iterdir())}}
    (proof / "environment.json").write_text(json.dumps(about, indent=1))
    with keychain(work):
        for step in grade.STEPS:
            said = grade.judge(step, *start(step, work, out, proof))
            print(f"{step[0]}: {said}", flush=True)
            if said != "as asked":
                break
    verdict = grade.proof(proof)
    (proof / "verdict.txt").write_text(verdict + "\n")
    print(verdict)
    sys.exit(verdict != "PROVEN")


def tidy(work, out):
    """After everything, also when the step before was killed. Ends what the last test left and Clept's input method, by the same rules."""
    did = {}
    state = work / "running.json"
    if state.exists():
        saw = json.loads(state.read_text())
        did["killed"], did["left"] = end(saw["group"], {tuple(key) for key in saw["before"]}, [TEXTEDIT, f"{work}/"])
    palette = Path.home() / "Library/Input Methods/Clept Text Cursor.app"
    did["input_method"], did["input_method_left"] = end(-1, set(), [f"{palette}/"])
    if work.exists():
        restore_keychain(work)
    (out / "clean.json").parent.mkdir(exist_ok=True)
    (out / "clean.json").write_text(json.dumps(did, indent=1))
    print(did)


if __name__ == "__main__":
    main()
