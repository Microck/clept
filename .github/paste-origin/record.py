"""Runs the desktop tests on a throwaway machine of GitHub Actions and writes the log that judge.py reads.

    python3 record.py control|candidate PACKAGE LOG [more arguments for cargo test, such as --config .cargo/linux.toml]

Run it in the root of the repository, on Linux inside the X11 session, in a commit that only adds this proof to
its parent. PACKAGE is the file that the tested programs came from. It runs the rest of the suite first and then
the proof on its own, each with cargo's real exit code. LOG gets what they print and LOG.errors their other
output, which would break the lines. It ends with 0 only when both ended as they should: the suite passes, and
the proof fails in a control (cargo's 101) and passes in a candidate.
"""

import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys

TEST = "a_second_opening_does_not_move_a_paste"


def sha(file):
    return hashlib.sha256(pathlib.Path(file).read_bytes()).hexdigest()


def main(role, package, log, *more):
    # The tests press keys and replace the clipboard, so never on a person's computer.
    if (os.environ.get("GITHUB_ACTIONS"), os.environ.get("RUNNER_ENVIRONMENT")) != ("true", "github-hosted"):
        sys.exit("record.py runs only on a machine that GitHub hosts")
    if role not in ("control", "candidate"):
        sys.exit(__doc__)
    if os.name == "nt":
        name, clept = "windows", pathlib.Path(os.environ["CLEPT_EXE"])
    else:
        name, clept = "linux", pathlib.Path(os.environ["CLEPT_BIN"], "clept")
    window = clept.with_name(clept.name.replace("clept", "clept-window"))
    cargo = ["cargo", "test", *more, "--release", "--locked", "--test", name]

    # Files and not pipes: a program that a test leaves behind would keep a pipe open for ever.
    with open(log, "ab+") as out, open(f"{log}.errors", "ab") as errors:
        def row(step, **facts):
            out.write(b"\n" + json.dumps({"proof": "paste-origin", "step": step, **facts}, separators=(",", ":")).encode() + b"\n")
            out.flush()

        def run(*arguments):
            return subprocess.run([*cargo, "--", *arguments], stdout=out, stderr=errors).returncode

        built = subprocess.run([*cargo, "--no-run", "--message-format=json"], stdout=subprocess.PIPE, stderr=errors, check=True).stdout
        made = [json.loads(line) for line in built.splitlines() if line.startswith(b"{")]
        binaries = [one["executable"] for one in made if one.get("executable") and one["target"]["name"] == name and one["target"]["kind"] == ["test"]]
        if len(binaries) != 1:
            sys.exit(f"cargo built {len(binaries)} files with these tests")
        files = {"package": package, "clept": clept, "window": window, "tests": f"tests/{name}.rs", "binary": binaries[0]}
        hashes = {what: sha(file) for what, file in files.items()}
        tree = subprocess.run(["git", "rev-parse", "HEAD^^{tree}"], stdout=subprocess.PIPE, check=True).stdout.decode().strip()
        row("run", role=role, **hashes, tree=tree, commit=os.environ["GITHUB_SHA"], run_id=os.environ["GITHUB_RUN_ID"])

        listed = subprocess.run([*cargo, "--", "--ignored", "--list"], stdout=subprocess.PIPE, stderr=errors, check=True).stdout.decode()
        tests = re.findall(r"^(\S+): test\r?$", listed, re.M)
        if TEST not in tests:
            sys.exit(f"{TEST} is not among the tests")
        tests.remove(TEST)

        suite = run("--ignored", "--test-threads=1", "--skip", TEST)
        row("suite", exit=suite, tests=sorted(tests))
        # Without --nocapture the rows of a passing test would be lost.
        proof = run("--ignored", "--nocapture", "--test-threads=1", "--exact", TEST)
        if hashes != {what: sha(file) for what, file in files.items()}:
            sys.exit("the files changed during the run")
        row("exit", exit=proof)
    return 0 if (suite, proof) == (0, 101 if role == "control" else 0) else 1


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
