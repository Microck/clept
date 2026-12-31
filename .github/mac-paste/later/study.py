"""Judges the study of six machines, by contract.md and contract-added.md.

study.py EVIDENCE-OF-SIX-MACHINES EVIDENCE-OF-THE-PILOT EVIDENCE-OF-THE-TESTS THE-MACHINE-OF-THE-TESTS
rules.py is the later judge of the kit before, byte for byte, and every one of its rules holds. This adds that a normal launch did the same
everywhere, that every machine had the planned programs, that the pilot is the planned one, that a machine of no use excuses nothing, and
that no block of the candidate broke off. It can turn a yes into a no, and never the other way round.
"""
import hashlib
import importlib.util
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
PILOT = HERE.parent / "pilot"
RULES = "ed8de8cc37e6e9b88cb1cead9ff110c25c73f604566f8fe28e70ab6b6a7d5ec3"
# The SHA-256 of the pilot's kit.sha256. Written by seal.sh, and never changed once the pilot is dispatched.
PILOT_KIT = "ad755d62e265ff0aa6b18f98ba288052a7bfe1f5e862cc292b6a25e02c1e77c6"
# The one run of the pilot, and its commit.
PILOT_RUN = {"run_id": "52873405148", "sha": "7889155c3d4c95e12dfcc8af4a6d4d17ebd1bc69"}
# From the one build of tree 8498f0355ee389fac158a220958a1f6d264ce1d9, as run.sh checks them. None until it is built, and then no study can end well.
PACKAGE = {"candidate.zip": "cb8de5593d464a6937769578743312ae26c5eec37f0d9d143520fd15c703d22f", "candidate.tar": "53e1a2b26b273bfe245db3d6301ed2640dedd7d5ef0190982f0c3389f2ec9158", "candidate": "f9883a5bc24740af0cefb39093aac9df6990d955207034cf82f1c7e9988ff270", "candidate-tests": "75435308ec66459f0bbccb6383bd7697ac6e78f5fed867d2418f75d76ec9c5fa"}


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, file)
    one = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(one)
    return one


def load(folder=PILOT):
    """(the old later judge, the pilot's judge). Raises unless both are what they were."""
    if hashlib.sha256((HERE / "rules.py").read_bytes()).hexdigest() != RULES:
        raise ValueError("rules.py is not the later judge of the kit before")
    normal = module("normal", Path(folder) / "normal.py")
    J = normal.load(folder)
    if hashlib.sha256(J.kit_of(folder).encode()).hexdigest() != PILOT_KIT:
        raise ValueError("the pilot kit is not the one that was dispatched")
    R = module("rules", HERE / "rules.py")
    # They are None in there.
    R.CANDIDATE, R.CANDIDATE_TESTS = PACKAGE["candidate"], PACKAGE["candidate-tests"]
    R.PILOT, R.KIT, R.frozen = Path(folder), ("rules.py", "run.sh", "study.py"), lambda: J
    tests = R.tests

    def whole_tests(J, folder, *rest):
        passed, more = tests(J, folder, *rest), beside(R, folder)
        J.show("files or folders that nobody planned", more)
        # A candidate that failed stays failed.
        return None if passed and more else passed
    R.tests = whole_tests
    J.seen, machine = [], J.machine

    def remembered(folder, *rest):
        found = machine(folder, *rest)
        # The list of problems is the one that rules.py adds to, so afterwards it says whether the machine was usable.
        J.seen.append((folder.name, found[0], found[2]))
        return found
    J.machine = remembered
    return R, J, normal


def beside(R, folder):
    """What nobody planned in the evidence of the repository's tests."""
    planned = {"done", *(f"{at:02}.{ending}" for at in range(1, len(R.TESTS) + 1) for ending in ("found", "act", "before", "program", "log", "exit", "after"))}
    return sorted(str(path.relative_to(folder)) for path in Path(folder).rglob("*") if str(path.relative_to(folder)) not in planned)


def about(J, folder):
    """What a machine says about itself, or nothing."""
    try:
        said = J.strict((Path(folder) / "environment.json").read_text())
        return said if type(said) is dict else {}
    except J.UNREADABLE:
        return {}


def programs(J, R, folder, tests_machine):
    """Which machines did not have the planned programs. The frozen list of what run.sh checked has no place for the candidate."""
    return [name for name, one in [*((f"machine {name}", Path(folder) / name) for name in R.MACHINES), ("the machine of the tests", tests_machine)]
            if about(J, one).get("package") != PACKAGE]


def tested_where(J, folder, tests_machine, kit):
    """What is wrong with the machine of the tests, by the rules of J.machine for the others."""
    said, first, why = about(J, tests_machine), about(J, Path(folder) / "1"), []
    if (said.get("permissions"), said.get("run_attempt"), said.get("hosted"), said.get("machine")) != ({"post": True, "accessibility": True}, "1", "github-hosted", "tests") \
            or not all(said.get(name) for name in ("system", "cpu", "image", "runner")):
        why.append("not a first attempt on a machine of GitHub that may press keys")
    if not said.get("run_id") or [said.get(name) for name in ("run_id", "sha", "tests")] != [first.get(name) for name in ("run_id", "sha", "tests")]:
        why.append("another run, commit or study program than on machine 1")
    try:
        if (Path(tests_machine) / "kit.sha256").read_text() != kit:
            why.append("another kit than this one")
        if (Path(tests_machine) / "package.log").read_text() != "".join(f"{name}: OK\n" for name in J.PACKAGE):
            why.append("the package was not checked")
        more = sorted(path.name for path in Path(tests_machine).iterdir() if path.name not in ("environment.json", "kit.sha256", "package.log"))
        if more:
            why.append(f"files that nobody planned: {', '.join(more)}")
    except J.UNREADABLE as fault:
        why.append(f"no whole record: {fault!r}")
    return why


def excused(J, R):
    """The compared faults of which the candidate has more than the control on the usable machines alone."""
    total = {arm: Counter() for arm in ("control", "candidate")}
    for name, blocks, problems in J.seen:
        for arm in total if name in R.MACHINES and not problems else ():
            for block in blocks[arm]:
                total[arm].update(block.faults)
    return [f"{fault}: control {total['control'][fault]}, candidate {total['candidate'][fault]}" for fault in R.COMPARED if total["candidate"][fault] > total["control"][fault]]


def broken_off(J, R):
    """What is wrong with the records of the candidate's own blocks, on every machine. A candidate that crashed must not pass as a machine of no use."""
    return [why for name, blocks, _ in J.seen if name in R.MACHINES for block in blocks["candidate"] for why in (f"machine {name}, {one}" for one in block.problems)]


def study(folder, pilot_folder, tests_folder, tests_machine, kit=None, loaded=None):
    R, J, normal = loaded or load()
    J.seen.clear()
    J.outcomes.clear()
    if None in PACKAGE.values():
        R.CANDIDATE = None
    kit = J.kit_of(PILOT) + J.kit_of(HERE, R.KIT) if kit is None else kit
    fit = R.study(folder, pilot_folder, tests_folder, kit)
    pilot = J.outcomes.get(("0", "control"), normal.UNKNOWN)
    others = {(machine, arm): J.outcomes.get((machine, arm), normal.UNKNOWN) for machine in R.MACHINES for arm in ("control", "candidate")}
    wrong = {
        f"normal launches that are unknown or not as in the pilot ({pilot})": [f"machine {machine} {arm}: {outcome}" for (machine, arm), outcome in others.items() if outcome != pilot],
        "another pilot than the planned one": [f"{name} {about(J, Path(pilot_folder) / '0').get(name)}" for name, value in PILOT_RUN.items() if about(J, Path(pilot_folder) / "0").get(name) != value],
        "not the planned programs": programs(J, R, folder, tests_machine),
        "the machine of the tests": tested_where(J, folder, tests_machine, kit),
        "blocks of the candidate that are not whole": broken_off(J, R),
        "more faults of the candidate on the usable machines alone": excused(J, R),
    }
    for what, lines in wrong.items():
        J.show(what, lines)
    fit = fit and pilot != normal.UNKNOWN and not any(wrong.values())
    print("STUDY:", "YES, as far as the lines above say" if fit else "NO. No line above may be used as a result")
    return fit


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit("usage: study.py MACHINES PILOT TESTS TESTS-MACHINE")
    sys.exit(not study(*sys.argv[1:5]))
