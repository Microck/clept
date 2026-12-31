"""Judges the later study of six machines. In no pilot kit, so that the candidate can be written in here without changing anything the pilot proved.

study.py EVIDENCE-OF-SIX-MACHINES EVIDENCE-OF-THE-PILOT EVIDENCE-OF-THE-TESTS
The rules for a row, a start and a machine are those of pilot/judge.py, which is only loaded when the whole pilot kit is the one named here.
"""
import hashlib
import importlib.util
import statistics
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
PILOT = HERE.parent / "pilot"
# The SHA-256 of the pilot's kit.sha256, which has the hash of each of its files. Never changes once the pilot is dispatched.
PILOT_KIT = "dcc03102da78f8c8202389d203b99bb67ceb687498bd9c75da863ee22d705653"
# The candidate and the repository's tests of its source. Fixed after the review of the study. Until then no study can end well.
CANDIDATE = CANDIDATE_TESTS = None
# What the machines of the study run besides the pilot kit. run.sh is not written yet, and without it there is no study.
KIT = ("run.sh", "study.py")

MACHINES = ["1", "2", "3", "4", "5", "6"]
ROUNDS = 8
VALID = 5           # machines that must be usable, and gain
GAIN_MS = 20        # by which the median has to improve
SLACK_MS = 5        # by which another time may be worse
LOST_PART = 0.05    # of the control's timed picks, above which a machine is of no use
FASTER = ("return-80", "return-120", "enter-80", "shift-80")
SAME = ("return-0", "mouse")
# The candidate may have as many of these as the control, and none of the others.
COMPARED = ("lost", "left", "past its limits")
SEVERAL, PICKED, ELSEWHERE = "each_of_several_items_is_pasted", "a_picked_item_is_pasted", "a_list_opened_elsewhere_ends_a_paste"
# Whose tests, on which build, and the name.
TESTS = [("control", "control", SEVERAL), ("candidate", "control", PICKED)] + [("candidate", "candidate", name) for name in (
    PICKED, SEVERAL, ELSEWHERE, "quick_copies_after_an_image_stay_in_order", "search_after_a_pause_picks_the_filtered_row",
    "copies_are_kept_and_put_back", "a_history_in_memory_leaves_no_file", "saved_clips_prepare_a_hidden_picker_that_exits_when_unused",
    "the_prepared_picker_accepts_keys_on_first_open", "the_shortcut_reopens_after_the_hidden_window_exits",
    "losing_the_picker_during_recording_restores_the_shortcut")]


def frozen(folder=PILOT):
    """The pilot's judge. Raises unless every file of the kit is what it was."""
    names = ("build.sh", "judge.py", "keys.py", "run.sh", "study.patch")
    text = "".join(f"{hashlib.sha256((Path(folder) / name).read_bytes()).hexdigest()}  {name}\n" for name in names)
    if hashlib.sha256(text.encode()).hexdigest() != PILOT_KIT:
        raise ValueError("the pilot kit is not the one that was dispatched")
    spec = importlib.util.spec_from_file_location("pilot_judge", Path(folder) / "judge.py")
    judge = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(judge)
    return judge


def tests(J, folder, control_tests):
    """True, False when the candidate failed, or None when the tests prove nothing."""
    folder, ended, sound = Path(folder), {}, (Path(folder) / "done").is_file()
    print("\nTests of the repository")
    for at, (whose, arm, test) in enumerate(TESTS, 1):
        app, program = {"control": J.CONTROL, "candidate": CANDIDATE}[arm], {"control": control_tests, "candidate": CANDIDATE_TESTS}[whose]
        record = J.Record(folder / f"{at:02}", [app, program], test)
        ended[whose, arm, test] = record.passed and not record.faults
        sound &= not record.problems
        print(f"  {whose} {arm} {test}: {({True: 'passed', False: 'FAILED', None: 'NO RESULT'})[record.passed]}")
        J.show("faults", record.faults + record.problems)
    failed = [key for key, passed in ended.items() if key[1] == "candidate" and passed is False]
    # The one test that both builds take tells a fault of the check from one of the candidate.
    if failed and not (failed == [("candidate", "candidate", PICKED)] and not ended["candidate", "control", PICKED]):
        return False
    return True if sound and not failed and ended["control", "control", SEVERAL] else None


def study(folder, pilot_folder, tests_folder, kit=None):
    if CANDIDATE is None:
        print("INCONCLUSIVE: no candidate is fixed, so there is no study to judge")
        return False
    J = frozen()
    if kit is None:
        kit = J.kit_of(PILOT) + J.kit_of(HERE, KIT)
    ready, normal_start, before = J.pilot(pilot_folder)
    faster, slower, usable, launches = 0, [], 0, Counter()
    builds = {"control": J.CONTROL, "candidate": CANDIDATE}
    total, proofs = ({arm: Counter() for arm in builds} for _ in range(2))
    abouts, found = [], J.find(folder)
    for one in found:
        order = ["control", "candidate", "candidate", "control"]
        if one.name in MACHINES and int(one.name) % 2:
            order = ["candidate", "control", "control", "candidate"]
        blocks, normal, problems, extra, about = J.machine(one, order, ROUNDS, builds, kit)
        abouts.append(about)
        picks = J.timed(blocks["control"], J.CELLS)
        if not problems and sum(J.lateness(pick) == J.LOST for pick in picks) > LOST_PART * len(picks):
            problems.append(f"the control lost more than {LOST_PART:.0%} of its pastes")
        print(f"\nMachine {one.name}: {'NOT USABLE' if problems else 'usable'}")
        J.show("faults of the check", problems)
        for arm in builds:
            J.show(f"{arm}, faults", [line for block in blocks[arm] for line in block.where])
            J.show(f"{arm}, into B", [line for block in blocks[arm] for line in J.into_b(block)])
        J.show("faults of blocks that should not be there", [line for block in extra for line in block.where])
        how = tuple(J.launched(arm, normal[arm]) for arm in builds)
        launches[{(True, True): "both", (True, False): "candidate failed", (True, "nothing"): "candidate failed"}.get(how, "not compared")] += 1
        # All that was seen counts, also from a machine that is of no use for the times.
        for block in [*(block for own in blocks.values() for block in own), *extra]:
            total["candidate" if block.candidate else "control"].update(block.faults)
        for block in normal.values():
            # Whether nothing came is compared above, machine by machine. Anything wrong that did come counts.
            total["candidate" if block.candidate else "control"].update({fault: count for fault, count in block.faults.items() if fault != "lost"})
        if problems:
            continue
        usable += 1
        for arm in builds:
            print(f"  {arm}")
            J.table(blocks[arm])
            for block in blocks[arm]:
                proofs[arm].update(block.proofs)
        old, new = ([J.lateness(pick) for pick in J.timed(blocks[arm], FASTER)] for arm in builds)
        gain = statistics.median(old) - statistics.median(new)
        faster += gain >= GAIN_MS
        print(f"  held keys: the median improves by {gain:.1f} ms, p90 from {J.p90(old):.1f} to {J.p90(new):.1f} ms")
        if not J.p90(new) <= J.p90(old) + SLACK_MS:
            slower.append(f"machine {one.name} p90 of held keys")
        for cell in SAME:
            old, new = (statistics.median(J.lateness(pick) for pick in J.timed(blocks[arm], (cell,))) for arm in builds)
            if not new <= old + SLACK_MS:
                slower.append(f"machine {one.name} {cell}")

    old, new = total["control"], total["candidate"]
    print("\nFaults on all machines, also those of no use")
    for fault in J.FAULTS:
        print(f"  {fault:<28} control {old[fault]:>3}   candidate {new[fault]:>3}")
    tested = tests(J, tests_folder, before.get("tests"))
    print()

    # By what was seen, so that a fault without a line above cannot be missed.
    broken = [fault for fault in new if new[fault] > (old[fault] if fault in COMPARED else 0)]
    if launches["candidate failed"]:
        broken.append("Launch Services")
    if tested is False:
        broken.append("the repository's tests")
    lacking = []
    if not ready:
        lacking.append("a pilot that was ready")
    if [one.name for one in found] != MACHINES:
        lacking.append(f"machines {', '.join(MACHINES)} once each")
    if len({str([about.get(name) for name in ("run_id", "sha", "system")]) for about in abouts}) != 1 \
            or len({str(about.get("runner")) for about in abouts}) != len(abouts) or any(about.get("tests") != before.get("tests") for about in abouts):
        lacking.append("six different machines in one run, with the study program of the pilot")
    if usable < VALID:
        lacking.append(f"{VALID} usable machines, not {usable}")
    if tested is None:
        lacking.append("the repository's tests")
    if normal_start and launches["both"] < VALID:
        lacking.append(f"{VALID} comparisons with Launch Services, not {launches['both']}")
    if broken:
        print("REJECT: the candidate failed", ", ".join(broken))
        if lacking:
            print("Also missing:", "; ".join(lacking))
        return False
    if lacking:
        print("INCONCLUSIVE, missing:", "; ".join(lacking))
        return False
    recipient = proofs["control"]["later-b"] > 0 and proofs["candidate"]["later-b reached"] > 0
    print("RECIPIENT:", "SUPPORTED" if recipient else "NOT PROVEN, as the control did not fail either")
    print("BACK WITHOUT OPENING: no paste in", proofs["candidate"]["later-back reached"], "rows where it could have come. A guard only: the control does not paste into A there either")
    print("RECIPIENT after a stop:", "SUPPORTED" if proofs["control"]["stopped"] else "NOT PROVEN, as the control did not fail either")
    shift = old["late shift"] and proofs["candidate"]["late shift reached"]
    print("LATE SHIFT:", "SUPPORTED" if shift else "NOT PROVEN, as the order was not reached or the control did not fail either")
    print("NORMAL START:", "SUPPORTED, but no times" if normal_start else "NOT TESTED, as the control could not paste that way")
    in_time = faster >= VALID and not slower
    print("TIME, started by the test on a virtual machine:", "SUPPORTED" if in_time else "NOT SUPPORTED",
          f"- {faster} of {usable} machines gained {GAIN_MS} ms or more;", "worse: " + (", ".join(slower) or "none"))
    return recipient and in_time


if __name__ == "__main__":
    sys.exit(not study(*sys.argv[1:4]))
