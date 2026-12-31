"""The eight steps of selection-close-test on one disposable Mac of GitHub. contract.md has the rules.

job.py STAGE                        those of FLOW for the mode in trees.json: each once, in this order. 0, 1 when a step is FAILED,
                                    2 when a step is otherwise not as asked, 3 when job.py or a command stops
job.py clean                        ends what still runs and puts the keychains back. Always, also after a failure
job.py judge [EVIDENCE COMMIT RUN]  0 SHOWN or PRE-CHECK GOOD, 1 NO, 2 NO ANSWER, 3 it could not start. Only reads, so it also runs
                                    elsewhere on the downloaded files. COMMIT and RUN are then those of GitHub's page
"""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
import re
import secrets
import shutil
import signal
import subprocess
import sys
import time
import traceback
from pathlib import Path

KIT = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("once", KIT / "once.py")
once = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(once)

PINS = json.loads((KIT / "trees.json").read_text())
TREES, MODE = PINS["trees"], PINS["mode"]
PATCHES = {"tests": [], "no-closing": ["control-no-closing.patch"], "no-report": ["control-no-report.patch"]}
FLOW = {"full": ["source", "app", "clippy", "tests", "proofs", "no-closing", "no-report", "refusals", "delete"],
        "precheck": ["source", "core", "clippy", "tests", "headless"]}
STAGES = FLOW[MODE]
# The test program and the app of each step of once.py. The headless ones take no app.
USES = {"1-headless": ("unit", None), "2-ends": ("macos", "tests"), "3-guest": ("macos", "tests"), "4-delete": ("macos", "tests"),
        "5-no-closing-headless": ("unit-no-closing", None), "6-no-closing-guest": ("macos", "no-closing"),
        "7-no-report-guest": ("macos", "no-report"), "8-no-report-ends": ("macos", "no-report")}
FOURTH = "4-delete"  # Last, and with an answer of its own.
# The steps of the first answer. A NO can only come from those of the stage ASKS.
STEPS = [name for name in USES if name != FOURTH] if MODE == "full" else ["1-headless"]
ASKS = "proofs" if MODE == "full" else "headless"
BENCH, HOME = ".github/workflows/bench.yml", ".github/selection-close/"
CHAIN = "close.keychain-db"
LABELS = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_REF": "refs/heads/perf/desktop",
          "GITHUB_EVENT_NAME": "workflow_dispatch", "RUNNER_OS": "macOS", "RUNNER_ARCH": "ARM64", "ImageOS": "macos15"}
SECRETS = ("GH_TOKEN", "GITHUB_TOKEN", "MACOS_CERTIFICATE", "MACOS_CERTIFICATE_PASSWORD", "CLEPT_SIGN_AS", "APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_ISSUER")
MAIN = "Contents/MacOS/clept"
# Clept's own input method, which step 4 installs and macOS starts, and the program that step 4 pastes into.
INPUT, TEXTEDIT = "/Library/Input Methods/Clept Text Cursor.app/", "/System/Applications/TextEdit.app/"


class Stop(Exception):
    """Exit 3."""


class NotAsAsked(Exception):
    """A step's own answer: exit 1 or 2."""


def need(true, why):
    if not true:
        raise Stop(why)


def sha(file):
    return hashlib.sha256(Path(file).read_bytes()).hexdigest()


def say(*command, **more):
    return subprocess.run([str(part) for part in command], check=True, stdout=subprocess.PIPE, text=True, **more).stdout


def do(*command, **more):
    print("$", *command, flush=True)
    subprocess.run([str(part) for part in command], check=True, **more)


def put(file, what):
    file.parent.mkdir(parents=True, exist_ok=True)
    with open(file, "x") as out:
        out.write(what if isinstance(what, str) else json.dumps(what, indent=1) + "\n")


def guard():
    wrong = {name: os.environ.get(name) for name, value in LABELS.items() if os.environ.get(name) != value}
    need(not wrong, f"only for GitHub's own Mac, by hand, on perf/desktop, and once: {wrong}")
    need(not [name for name in SECRETS if os.environ.get(name)], "a secret is set, and nothing here may have one")
    return Path(os.environ["RUNNER_TEMP"]) / "close", Path(os.environ["GITHUB_WORKSPACE"]) / "evidence"


# ---- the source ------------------------------------------------------------------


def kit_is_whole():
    listed = dict(reversed(line.split("  ", 1)) for line in (KIT / "kit.sha256").read_text().splitlines())
    there = {file.name for file in KIT.iterdir()} | {"../workflows/bench.yml"}
    need(there == set(listed) | {"kit.sha256"}, f"other files than in kit.sha256: {sorted(there ^ set(listed))}")
    need(not [name for name, digest in listed.items() if sha(KIT / name) != digest], "a file is not the one in kit.sha256")
    return [name for name in listed if "/" not in name] + ["kit.sha256"]


def commit_is_right(files):
    git = lambda *words: say("git", *words, cwd=os.environ["GITHUB_WORKSPACE"]).strip()
    need(git("rev-parse", "HEAD") == os.environ["GITHUB_SHA"], "another commit")
    need(len(git("rev-list", "--parents", "-n1", "HEAD").split()) == 2, "not one parent")
    parent = git("rev-parse", "HEAD^^{tree}")
    need(parent == TREES["product"], f"the parent has tree {parent}, which is not the product")
    came(git("diff-tree", "-r", "--no-renames", "HEAD^", "HEAD"), files)
    # The ids are made of these texts, so the judge can work them out again.
    return {name: say("git", "cat-file", "commit", at, cwd=os.environ["GITHUB_WORKSPACE"]) for name, at in (("commit", "HEAD"), ("parent", "HEAD^"))}


def came(rows, files):
    """Only new kit files and the one changed workflow, all ordinary files."""
    got = {(row.split("\t")[1], *row.split()[:2], row.split()[4]) for row in rows.splitlines()}
    want = {(HOME + name, ":000000", "100644", "A") for name in files} | {(BENCH, ":100644", "100644", "M")}
    need(got == want, f"this commit changes something else: {sorted(got ^ want)}")


def is_tree(arm, folder, name):
    """Of all files as they are in the folder now, also new ones, without what .gitignore names."""
    do("git", "add", "-A", cwd=folder)
    got = say("git", "write-tree", cwd=folder).strip()
    print(f"{arm}: {got}", flush=True)
    need(got == TREES[name], f"{arm} has to be {TREES[name]}")


def fresh(arm, work, out):
    folder = work / arm
    need(not folder.exists(), f"{folder} is there already")
    do("git", "worktree", "add", "--detach", folder, "HEAD^", cwd=os.environ["GITHUB_WORKSPACE"])
    is_tree(arm, folder, "product")
    if arm == "tests":
        put(out / "source/product.files", say("git", "ls-files", "-s", cwd=folder))
    do("git", "apply", KIT / "tests.patch", cwd=folder)
    is_tree(arm, folder, "tests")
    for patch in PATCHES[arm]:
        do("git", "apply", KIT / patch, cwd=folder)
    is_tree(arm, folder, arm)
    need("!! " not in say("git", "status", "--porcelain", "--ignored", cwd=folder), "something ignored is there before the build")
    put(out / f"source/{arm}.files", say("git", "ls-files", "-s", cwd=folder))


# ---- the programs ----------------------------------------------------------------


def register(name, path, out):
    """Hashes a program, or every file of an app, and keeps a copy of the program."""
    path, program = Path(path), Path(path) / MAIN if Path(path).is_dir() else Path(path)
    files = sorted(file for file in path.rglob("*") if file.is_file()) if path.is_dir() else [path]
    put(out / f"programs/{name}.json", {"path": str(path), "program": str(program), "files": {str(file): sha(file) for file in files}})
    shutil.copyfile(program, out / f"programs/{name}")


def known(out, name):
    return json.loads((out / f"programs/{name}.json").read_text())


def unchanged(out, *names):
    for name in names:
        wrong = [file for file, digest in known(out, name)["files"].items() if not Path(file).is_file() or sha(file) != digest]
        need(not wrong, f"{name} is not as it was built: {wrong}")


def bundle(arm, work, out):
    folder = work / arm
    do("scripts/build-core.sh", cwd=folder)
    do("scripts/bundle-macos.sh", cwd=folder)
    signed = subprocess.run(["codesign", "-dvvv", "target/Clept.app"], cwd=folder, check=True, capture_output=True, text=True).stderr
    put(out / f"build/{arm}.codesign", signed)
    need("\nSignature=adhoc\n" in signed, "not an ad-hoc signature")
    register(f"app-{arm}", folder / "target/Clept.app", out)
    apps = [sha(file) for file in out.glob("programs/app-*") if not file.suffix]
    need(len(set(apps)) == len(apps), "two of the apps are the same program")
    is_tree(arm, folder, arm)


def test_program(name, arm, target, work, out, *more):
    said = say("cargo", "test", "--release", "--locked", *more, "--no-run", "--message-format=json", cwd=work / arm)
    put(out / f"build/{name}.cargo", said)
    path = say(sys.executable, "-I", "-B", KIT / "once.py", "built", out / f"build/{name}.cargo", target).strip()
    need(Path(path).is_relative_to(work / arm), f"{path} is not of this arm")
    register(name, path, out)
    put(out / f"build/{name}.list", say(path, "--list"))
    is_tree(arm, work / arm, arm)


# ---- the steps -------------------------------------------------------------------


def step(name, out):
    program, arm = USES[name]
    uses = [program] + ([f"app-{arm}"] if arm else [])
    unchanged(out, *uses)
    app = known(out, f"app-{arm}")["path"] if arm else None
    env = {key: value for key, value in os.environ.items() if not key.startswith("RUST_")}
    (out / "proof").mkdir(parents=True, exist_ok=True)  # once.py and keys.py only open files in it.
    code = subprocess.run([sys.executable, "-I", "-B", str(KIT / "once.py"), "run", name, known(out, program)["program"], str(out / "proof"), *([app] if app else [])], env=env).returncode
    put(out / f"proof/{name}.start", {"program": program, "app": app, "exit": code})
    unchanged(out, *uses)
    if code:
        ended = out / f"proof/{name}.json"
        need(ended.exists(), f"{name} did not run")
        raise NotAsAsked(name, json.loads(ended.read_text())["verdict"])


def keys(name, out, check=True):
    (out / "proof").mkdir(parents=True, exist_ok=True)
    subprocess.run([sys.executable, "-I", "-B", str(KIT / "keys.py"), "start", str(out / f"proof/{name}.keys"), "clear"], check=check)


def chains():
    """The user's list of keychains, and the default one. Without a default security fails, and there is none to put back."""
    default = subprocess.run(["security", "default-keychain", "-d", "user"], stdout=subprocess.PIPE, text=True).stdout
    return {"list": re.findall(r'"([^"]+)"', say("security", "list-keychains", "-d", "user")), "default": (re.findall(r'"([^"]+)"', default) + [None])[0]}


def with_password(what, password, chain):
    """An error of subprocess.run would name the whole command, and so the password. What security says is dropped too."""
    code = subprocess.run(["security", what, "-p", password, str(chain)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode
    need(code == 0, f"security {what} ended with {code}")


def foreign(state):
    """Whether these are keychains of the machine and not the one that is made here."""
    return all(Path(one).name != CHAIN for one in (*state["list"], state["default"] or ""))


def open_chain(work):
    """As the Mac step of build.yml does it. The password is not kept anywhere."""
    chain, password, was = work / CHAIN, secrets.token_hex(32), chains()
    need(foreign(was), f"{CHAIN} is there before it was made")
    put(work / "chains.json", was)
    with_password("create-keychain", password, chain)
    say("security", "set-keychain-settings", "-lut", "21600", chain)
    with_password("unlock-keychain", password, chain)
    say("security", "list-keychains", "-d", "user", "-s", chain)
    say("security", "default-keychain", "-d", "user", "-s", chain)
    now = chains()
    need(now["default"] and all(Path(one).name == chain.name for one in (now["default"], *now["list"])), f"the new keychain is not the one in use: {now}")


def close_chain(work, out):
    """Also after a failure in open_chain, and once."""
    chain, state = work / CHAIN, work / "chains.json"
    if not state.exists():
        return
    was = json.loads(state.read_text())
    say("security", "list-keychains", "-d", "user", "-s", *was["list"])
    if was["default"]:
        say("security", "default-keychain", "-d", "user", "-s", was["default"])
    if chain.exists():
        say("security", "delete-keychain", chain)
    now = chains()
    need(now["list"] == was["list"] and (now["default"] == was["default"] or not was["default"]) and foreign(now) and not chain.exists(), f"the keychains are not back: {was} {now}")
    state.unlink()
    put(out / "proof/keychain.json", {"before": was, "after": now, "gone": True})


def steps(names, out):
    for name in names:
        if USES[name][1]:
            keys(name[0], out)
        step(name, out)


def refusals(work, out):
    steps(STEPS[3:], out)
    keys("end", out)
    for arm in PATCHES:
        is_tree(arm, work / arm, arm)
    # A crash report takes a moment.
    time.sleep(5)
    seen = {"running": ours(work), "crashes": crashes()}
    put(out / "proof/end.json", seen)
    need(not seen["running"] and not seen["crashes"], f"before step 4: {seen}")


def delete(work, out):
    """The answer to the question is complete before this."""
    keys("4", out)
    try:
        open_chain(work)
        step(FOURTH, out)
    finally:
        try:
            close_chain(work, out)
        finally:
            # Kept for the judge. After a failure something may well be held or running.
            keys("4-end", out, check=False)


def inner(stage, work, out):
    if stage == "source":
        files = kit_is_whole()
        for name, text in commit_is_right(files).items():
            put(out / f"source/{name}.txt", text)
        # Before an hour of building. Only looks, and asks for nothing. The pre-check presses no keys.
        once.guard(MODE == "full")
        work.mkdir()
        put(out / "source/about.json", {**{name: os.environ.get(name) for name in (*LABELS, "GITHUB_SHA", "GITHUB_RUN_ID", "ImageVersion", "RUNNER_NAME")},
                                        "pins": PINS, "kit": sha(KIT / "kit.sha256")})
        fresh("tests", work, out)
    elif stage in ("app", "core"):
        lines = [f"$ {' '.join(command)}\n" + subprocess.run(command, cwd=work / "tests", stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True).stdout for command in (
            ["sw_vers"], ["uname", "-mv"], ["xcodebuild", "-version"], ["xcrun", "--show-sdk-version"], ["rustc", "-Vv"], ["cargo", "-V"], ["blood", "--version"], ["python3", "--version"])]
        put(out / "build/machine.txt", "".join(lines))
        if stage == "app":
            bundle("tests", work, out)
        else:
            do("scripts/build-core.sh", cwd=work / "tests")
            is_tree("tests", work / "tests", "tests")
    elif stage == "clippy":
        do("cargo", "clippy", "--release", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings", cwd=work / "tests")
        is_tree("tests", work / "tests", "tests")
    elif stage == "tests":
        # Step 1 runs the one that is left out, so that its failure is an answer and not a broken build.
        do("cargo", "test", "--release", "--locked", "--workspace", "--", "--skip", once.HEADLESS, cwd=work / "tests")
        test_program("unit", "tests", "clept-window", work, out, "-p", "clept-window")
        test_program("macos", "tests", "macos", work, out, "--test", "macos")
    elif stage == ASKS:
        steps(STEPS[:3], out)
    elif stage in ("no-closing", "no-report"):
        fresh(stage, work, out)
        bundle(stage, work, out)
        if stage == "no-closing":
            test_program("unit-no-closing", stage, "clept-window", work, out, "-p", "clept-window")
    else:
        {"refusals": refusals, "delete": delete}[stage](work, out)


def outer(stage, out, command):
    """Starts a stage once and only after the others, and keeps its real output and exit."""
    folder = out / "stages"
    folder.mkdir(parents=True, exist_ok=True)
    for before in STAGES[:STAGES.index(stage)]:
        ended = folder / f"{before}.exit"
        need(ended.is_file() and ended.read_text() == "0\n", f"{before} has to end well first")
    with open(folder / f"{stage}.log", "xb") as log:
        code = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT).returncode
    put(folder / f"{stage}.exit", f"{code}\n")
    print(*(folder / f"{stage}.log").read_text(errors="replace").splitlines()[-60:], sep="\n")
    return code


def crashes():
    return sorted(file.name for home in (Path.home(), Path("/")) for file in (home / "Library/Logs/DiagnosticReports").glob("[Cc]lept*"))


def ours(work):
    """What runs from here, by number and start. The machine had no TextEdit and no Clept before: keys.py looked."""
    places = (f"{work}/", f"{Path.home()}{INPUT}", TEXTEDIT)
    rows = [line.split(None, 7) for line in say("/bin/ps", "-axww", "-o", "pid=", "-o", "lstart=", "-o", "stat=", "-o", "comm=", env={**os.environ, "LC_ALL": "C"}).splitlines()]
    return {f"{row[0]} {' '.join(row[1:6])}": row[7] for row in rows if len(row) == 8 and not row[6].startswith("Z") and row[7].startswith(places)}


def clean(work, out):
    """Says all in one record and looks at nothing after it. The judge decides what it means."""
    killed = {}
    for _ in range(50):
        left = ours(work)
        if not left:
            break
        killed.update(left)
        for one in left:
            with contextlib.suppress(ProcessLookupError):
                os.kill(int(one.split()[0]), signal.SIGKILL)
        time.sleep(0.1)
    try:
        close_chain(work, out)
        state = "back"
    except Exception as wrong:
        state = f"{wrong}"
    put(out / "clean.json", {"killed": killed, "keychains": state, "crashes": crashes(), "left": ours(work)})


# ---- the verdict -----------------------------------------------------------------


class Void(Exception):
    pass


# What broken evidence can do to the judge. AssertionError is once.built's.
BROKEN = (Void, OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, AssertionError)
LONGEST = 30  # Seconds. The 10 of once.py, and two looks by a slow ps.


def sure(true, why):
    if not true:
        raise Void(why)


def listed_tree(text):
    """git's id of the files that `git ls-files -s` named, so that modes and contents are those of the pinned tree."""
    rows, below = [], {}
    for line in text.splitlines():
        about, path = line.split("\t")
        mode, blob, stage = about.split()
        sure(stage == "0" and mode in ("100644", "100755"), line)
        head, _, rest = path.partition("/")
        if rest:
            below.setdefault(head, []).append(f"{about}\t{rest}")
        else:
            rows.append((head.encode(), mode.encode(), head.encode(), bytes.fromhex(blob)))
    rows += [(name.encode() + b"/", b"40000", name.encode(), bytes.fromhex(listed_tree("\n".join(lines)))) for name, lines in below.items()]
    body = b"".join(mode + b" " + name + b"\0" + digest for _, mode, name, digest in sorted(rows))
    return hashlib.sha1(b"tree %d\0" % len(body) + body).hexdigest()


def key_records(proof, names):
    last = 0
    for name in names:
        found, act, before = (json.loads((proof / f"{name}.keys.{part}").read_text()) for part in ("found", "act", "before"))
        sure(act["how"] == "clear" and act["posted"] == [[55, 0, 0]], f"{name}: Cmd was not lifted")
        sure(last < found["at"] <= found["end"] <= act["at"] <= before["at"] <= before["end"], f"{name}: the times of the keys are out of order")
        sure(before["running"] == [] and not before["new_v"] & 0xFF0000, f"{name}: something ran or was held")
        sure(all(before[state]["keys"] == [] and not before[state]["flags"] & 0xFF0000 for state in ("hid", "session")), f"{name}: a key was held")
        last = before["end"]


def one_step(out, name):
    """once.py's verdict on a step, worked out again, and whether it is the one that was asked for."""
    load = lambda file: json.loads((out / file).read_text())
    program, arm = USES[name]
    end, start, listed = load(f"proof/{name}.json"), load(f"proof/{name}.start"), re.findall(r"^(.+): test$", (out / f"build/{program}.list").read_text(), re.M)
    test, wanted = once.STEPS[name]
    guest = ["--ignored"] if arm else []
    sure(listed.count(test) == 1, f"{name}: its test is not in the list once")
    sure(set(end) == {"command", "exit", "timed_out", "left", "waited", "verdict"} and type(end["exit"]) is int, f"{name}: another record")
    sure(end["command"] == [load(f"programs/{program}.json")["program"], *guest, "--exact", "--nocapture", "--test-threads=1", test], f"{name}: another command")
    sure(start["program"] == program and start["app"] == (load(f"programs/app-{arm}.json")["path"] if arm else None), f"{name}: another program or app")
    sure(type(end["waited"]) in (int, float) and 0 <= end["waited"] <= LONGEST and (name == FOURTH or end["waited"] == 0), f"{name}: waited {end['waited']}")
    its = once.judge(name, end, *((out / f"proof/{name}.{part}").read_text() for part in ("out", "err")), len(listed))
    sure(its == end["verdict"], f"{name}: recorded as {end['verdict']}, and it is {its}")
    as_asked = its == ("CONFIRMED" if wanted else "PASSED")
    sure(start["exit"] == (not as_asked), f"{name}: exit {start['exit']} with {its}")
    return its, as_asked


def named(text):
    """The id of a commit, its tree and its one parent, from its text."""
    found = re.match(r"tree ([0-9a-f]{40})\nparent ([0-9a-f]{40})\n(?!parent )", text)
    sure(found, "not a commit with one parent")
    data = text.encode()
    return hashlib.sha1(b"commit %d\0" % len(data) + data).hexdigest(), *found.groups()


def commits(out, about):
    """Both commits are what their ids say: the product, and on it nothing but this kit."""
    text = lambda name: (out / f"source/{name}").read_text()
    commit, tree, parent = named(text("commit.txt"))
    sure(commit == about["GITHUB_SHA"], "the text is of another commit")
    before = re.match(r"tree ([0-9a-f]{40})\n", text("parent.txt"))
    data = text("parent.txt").encode()
    sure(hashlib.sha1(b"commit %d\0" % len(data) + data).hexdigest() == parent and before and before[1] == TREES["product"], "the parent is not the product")
    product = text("product.files")
    sure(listed_tree(product) == TREES["product"], "the files of the product are not those of its tree")
    blob = lambda data: hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()
    names = [line.split("  ", 1)[1] for line in (KIT / "kit.sha256").read_text().splitlines()]
    rows = [f"100644 {PINS['bench']} 0\t{BENCH}" if row.endswith(f"\t{BENCH}") else row for row in product.splitlines()]
    rows += [f"100644 {blob((KIT / name).read_bytes())} 0\t{HOME}{name}" for name in [*names, "kit.sha256"] if "/" not in name]
    sure(listed_tree("\n".join(rows)) == tree, "the commit is not the product with this kit")


def fourth(out, cleaned):
    """The answer of step 4. Nothing here can change the first one."""
    try:
        proof = out / "proof"
        sure((proof / f"{FOURTH}.json").exists(), "it did not run")
        its, _ = one_step(out, FOURTH)
        sure(its in ("PASSED", "FAILED"), "once.py says so")
        sure((out / "stages/delete.exit").read_text() == ("0\n" if its == "PASSED" else "1\n"), "its stage ended otherwise")
        key_records(proof, ["end", "4"] + (["4-end"] if its == "PASSED" else []))
        chain = json.loads((proof / "keychain.json").read_text())
        sure(cleaned["keychains"] == "back" and chain["gone"] is True and foreign(chain["before"]) and foreign(chain["after"]) and chain["before"]["list"] == chain["after"]["list"]
             and chain["before"]["default"] in (None, chain["after"]["default"]), "the keychains are not back")
        sure(cleaned["crashes"] == [], f"crashed: {cleaned['crashes']}")
        # A failed test sends TextEdit away and does not wait for it.
        known = (INPUT, TEXTEDIT) if its == "FAILED" else (INPUT,)
        over = [program for program in (*cleaned["killed"].values(), *cleaned["left"].values()) if not any(one in program for one in known)]
        sure(over == [], f"left over: {over}")
        return its
    except BROKEN as wrong:
        return f"INCONCLUSIVE: {wrong}"


def noticed(out):
    """What was held or running when keys.py came, before it lifted Cmd and waited. It may be gone since."""
    said = []
    for file in sorted((out / "proof").glob("*.keys.found")):
        try:
            seen = json.loads(file.read_text())
            what = {f"{state} {part}": seen[state][part] for state in ("hid", "session") for part in ("flags", "keys")} | {"running": seen["running"]}
            what = {name: hex(value & 0xFF0000) if name.endswith("flags") else value for name, value in what.items() if (value & 0xFF0000 if name.endswith("flags") else value)}
        except BROKEN as wrong:
            what = repr(wrong)
        if what:
            said.append(f"NOTE: found at {file.name.removesuffix('.keys.found')}, before Cmd was lifted: {what}")
    return said


def verdict(out, commit=None, run=None):
    """The answer and its exit, or Void with the reason. Believes the raw output, and the records only where they agree with it."""
    proof, load, full = out / "proof", lambda name: json.loads((out / name).read_text()), MODE == "full"
    ran = [name for name in STEPS if (proof / f"{name}.json").exists()]
    sure(ran and ran == STEPS[:len(ran)], "no step, or one is missing")
    for name in ran:
        its, as_asked = one_step(out, name)
        sure(as_asked or name == ran[-1], f"{name} was not as asked, and more ran after it")
    whole = ran == STEPS and as_asked
    sure(whole or its == "FAILED", f"stopped after {ran[-1]}: {its}")

    # Exactly the files of a run that got this far.
    stages = [one for one in STAGES if one != "delete"] if whole else STAGES[:STAGES.index(ASKS) + 1]
    arms = list(PATCHES) if whole and full else ["tests"]
    units = ["unit", "macos"] + (["unit-no-closing"] if whole and full else [])
    apps = [f"app-{arm}" for arm in arms] if full else []
    held = [name[0] for name in ran if USES[name][1]] + (["end"] if whole and full else [])
    looks = lambda names: {f"proof/{one}.keys.{part}" for one in names for part in ("found", "act", "before")}
    want = {"clean.json", "source/about.json", "source/commit.txt", "source/parent.txt", "source/product.files", "build/machine.txt", *(f"stages/{one}.{part}" for one in stages for part in ("log", "exit")),
            *(f"source/{arm}.files" for arm in arms), *(f"build/{arm}.codesign" for arm in arms if full), *(f"build/{one}.{part}" for one in units for part in ("cargo", "list")),
            *(f"programs/{one}{part}" for one in units + apps for part in ("", ".json")), *(f"proof/{one}.{part}" for one in ran for part in ("out", "err", "json", "start")),
            *looks(held), *(["proof/end.json"] if whole and full else [])}
    # Step 4 may have stopped anywhere. What it left is looked at by itself.
    more = {"stages/delete.log", "stages/delete.exit", "proof/keychain.json", *looks(["4", "4-end"]), *(f"proof/{FOURTH}.{part}" for part in ("out", "err", "json", "start"))} if whole and full else set()
    sure(not [file for file in out.rglob("*") if file.is_symlink()], "a link")
    got = {str(file.relative_to(out)) for file in out.rglob("*") if file.is_file()} - {"verdict.txt"}
    sure(want <= got <= want | more, f"other files: {sorted(want - got)} are missing, {sorted(got - want - more)} are too many")
    for one in stages:
        sure((out / f"stages/{one}.exit").read_text() == ("0\n" if whole or one != ASKS else "1\n"), f"{one} ended otherwise")

    about = load("source/about.json")
    sure(all(about[name] == value for name, value in LABELS.items()), "another machine, branch or attempt")
    sure(about["pins"] == PINS and about["kit"] == sha(KIT / "kit.sha256"), "another kit")
    sure(commit in (None, about["GITHUB_SHA"]) and run in (None, about["GITHUB_RUN_ID"]), "another commit or run")
    commits(out, about)
    for arm in arms:
        sure(listed_tree((out / f"source/{arm}.files").read_text()) == TREES[arm], f"the files of {arm} are not those of its tree")
        sure(not full or "\nSignature=adhoc\n" in (out / f"build/{arm}.codesign").read_text(), f"{arm}: another signature")
    paths = set()
    for one in units + apps:
        about_it = load(f"programs/{one}.json")
        arm = one.removeprefix("app-") if one in apps else "no-closing" if one == "unit-no-closing" else "tests"
        sure(sha(out / f"programs/{one}") == about_it["files"][about_it["program"]], f"{one}: the kept program is another one")
        sure(f"/close/{arm}/target/" in about_it["program"] and (one not in apps or about_it["program"] == f"{about_it['path']}/{MAIN}"), f"{one}: from another arm")
        if one in units:
            with contextlib.redirect_stdout(io.StringIO()) as built:
                once.built(out / f"build/{one}.cargo", "macos" if one == "macos" else "clept-window")
            sure(built.getvalue() == about_it["program"] + "\n", f"{one}: cargo built another program")
        paths.add(about_it["program"])
    sure(len(paths) == len({sha(out / f"programs/{one}") for one in units + apps}) == len(units + apps), "two programs are the same")
    key_records(proof, held)
    cleaned = load("clean.json")
    sure(set(cleaned) == {"killed", "left", "crashes", "keychains"}, "another record of the end")
    if whole and full:
        sure(load("proof/end.json") == {"running": {}, "crashes": []}, "left or crashed before step 4")
    if not got & more:
        sure(cleaned == {"killed": {}, "left": {}, "crashes": [], "keychains": "back"}, f"left or crashed: {cleaned}")
    if not whole:
        return [f"NO: {ran[-1]} FAILED"] + ["step 4: INCONCLUSIVE: it did not run"] * full, 1
    if not full:
        return ["PRE-CHECK GOOD: it compiles without warnings, and the headless test passes. This shows nothing on a real panel"], 0
    return ["SHOWN: steps 1, 2, 3, 5, 6, 7 and 8 as asked", f"step 4: {fourth(out, cleaned)}"], 0


def judge(out, *more):
    """The lines of the verdict, and the exit."""
    try:
        said, code = verdict(out, *more)
    except BROKEN as wrong:
        said, code = [f"NO ANSWER: {wrong}" if isinstance(wrong, Void) else f"NO ANSWER: {wrong!r}"] + ["step 4: INCONCLUSIVE: the steps before it have no answer"] * (MODE == "full"), 2
    return "\n".join(said + noticed(out)) + "\n", code


def main(what="", *more):
    if what == "judge" and more:
        said, code = judge(Path(more[0]), *more[1:])
        print(said, end="")
        return code
    work, out = guard()
    if what == "judge":
        said, code = judge(out, os.environ["GITHUB_SHA"], os.environ["GITHUB_RUN_ID"])
        put(out / "verdict.txt", said)
        print(said, end="")
        fourth_line = [line for line in said.splitlines() if line.startswith("step 4: ") and line != "step 4: PASSED"]
        print(*(f"::warning::{line}" for line in fourth_line if code == 0), sep="\n")
        return code
    if what == "clean":
        return clean(work, out)
    if what == "inner":
        need(more and more[0] in STAGES, __doc__)
        return inner(more[0], work, out)
    need(what in STAGES, __doc__)
    return outer(what, out, [sys.executable, "-I", "-B", __file__, "inner", what])


def ended(*words):
    """main() with the exits of the contract. Python itself would give 1 for an error, which is a NO here."""
    try:
        return main(*words) or 0
    except NotAsAsked as step:
        print(f"{step.args[0]} is not as asked: {step.args[1]}", file=sys.stderr)
        return 1 if step.args[1] == "FAILED" else 2
    except Stop as why:
        print(f"STOPPED: {why}", file=sys.stderr)
    except BaseException:
        traceback.print_exc()
    return 3


if __name__ == "__main__":
    sys.exit(ended(*sys.argv[1:]))
