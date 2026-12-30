"""Judges the logs that record.py makes of `a_second_opening_does_not_move_a_paste`.

    python3 -I judge.py CONTROL.log CANDIDATE.log    # both on the same system
    python3 -I judge.py --control CONTROL.log        # only: did the control show the fault?

It works out every result again from the raw rows and never takes the test's word for it. Exit code 0 means
proven, 1 a fault in the candidate, 2 that there is no answer. Only 0 is a pass.
"""

import json
import re
import sys

SECOND = "the second item"
TEST = "a_second_opening_does_not_move_a_paste"
MARK = '{"proof":"paste-origin"'
STEPS = ["begin", "desktop", "clept", "keys"]
WANTED = {"none": 2, "A": 5, "B": 5}
FRONT_MS = 500
# How long nobody may have looked, as in the tests.
UNSEEN_MS = 50
# On Windows a look is from a moment rounded down to one rounded up, so the next may seem to begin 1 ms before
# its end. X11 gives one exact time from the server for each look.
ROUNDING_MS = {"windows": 1, "x11": 0}
SHA = "[0-9a-f]{64}"
RUN = {"role": "control|candidate", "package": SHA, "clept": SHA, "window": SHA, "tests": SHA, "binary": SHA,
       "tree": "[0-9a-f]{40}", "commit": "[0-9a-f]{40}", "run_id": "[0-9]+"}
# The sources that a control is built from: the tree of 77389b47 and of bf7e939e.
CONTROL_TREE = "d59468f28efa171bc0bf4d862ddcb6b0bbe06f20"
# The two test files after paste-origin-tests.patch.
TESTS = {
    "windows": "d64cb3f75c7dd990d4a83c619aae32d6ab53507e43d4b33be4b73dd924fab4da",
    "x11": "e7c1375a159a63bad3c8aff4e5c978ff6c5573216f7b879545fb84e76bae92d9",
}
ROUND = {"proof", "step", "os", "number", "reopened", "in_time", "looks", "trail", "pastes", "b_text", "clipboard"}
# Every other test on the desktop, by name. judge_test.py compares them with the sources.
SUITE = {
    "windows": {
        "the_shortcut_reopens_after_the_hidden_window_exits", "copies_are_kept_and_put_back", "a_picked_item_is_pasted",
        "delete_is_for_selected_search_text_first", "the_list_opens_where_the_user_types", "a_history_in_memory_leaves_no_file",
        "copies_from_an_ignored_program_are_not_kept", "win_v_can_be_the_hotkey_or_not",
    },
    "x11": {
        "settings_keep_the_picker_alive_until_both_windows_close", "copies_stay_in_order_while_the_history_is_locked",
        "copies_are_kept_and_put_back", "a_new_copy_has_its_own_privacy_hint", "a_picked_item_is_pasted",
        "deleting_marked_clips_keeps_the_filtered_selection", "delete_is_for_selected_search_text_first",
        "the_list_opens_at_the_pointer_or_near_the_top", "a_history_in_memory_leaves_no_file",
        "copies_from_an_ignored_program_are_not_kept", "another_hotkey_can_be_recorded",
        "the_shortcut_twice_pastes_into_the_same_program",
    },
}


class Invalid(Exception):
    """The rows contradict each other or are not what the test prints."""


def need(true, why):
    if not true:
        raise Invalid(why)


def are_ms(*values):
    return all(type(value) is int and value >= 0 for value in values)


def rows_of(text):
    rows = []
    for line in text.splitlines():
        at = line.find(MARK)
        if at < 0:
            need('"paste-origin"' not in line, f"a damaged row: {line[:80]}")
            continue
        try:
            rows.append(json.loads(line[at:]))
        except ValueError:
            raise Invalid(f"a damaged row: {line[:80]}") from None
    return rows


def could_be(trail, true, start, end):
    """Whether a state for which `true` holds may have been there at some moment from `start` to `end`. It began
    after its own `after` at the earliest, and ended by the next row's `at` at the latest."""
    ends = [seen[1] for seen in trail[1:]] + [float("inf")]
    return any(true(seen) and seen[0] <= end and last >= start for seen, last in zip(trail, ends))


def was_in_time(row, picture):
    """in_time() of the tests, line for line."""
    if row["reopened"] == "none":
        return True
    field, trail = row["reopened"], row["trail"]
    if [look[3] for look in row["looks"]] != [field, "list", field, field]:
        return False
    if any(at - after > UNSEEN_MS for _, after, at, _ in row["looks"]):
        return False
    shortcut, _, back, end = row["looks"]
    second = next((seen for seen in trail if seen[3] and seen[1] > picture), None)
    if second is None:
        return False
    limit = second[0] + FRONT_MS
    opened = any(front == "list" and not had and at >= shortcut[2] and at <= second[0] for _, at, front, had in trail)
    lists = [at for at, seen in enumerate(trail) if seen[2] == "list"]
    if not lists:
        return False
    stayed = False
    for before, seen in reversed(list(zip(trail[lists[-1]:], trail[lists[-1] + 1:]))):
        unseen = seen[3] == before[3] or seen[1] - seen[0] > UNSEEN_MS
        if seen[2] != before[2] or (unseen and seen[0] <= limit):
            stayed = seen[2] == field and seen[1] <= limit
            break
    stayed = stayed and all(at <= back[2] or front == field for _, at, front, _ in trail)
    return shortcut[1] >= picture and opened and stayed and back[2] <= limit and end[1] >= second[1]


def check_round(row, number, system):
    """Gives (in time, what is wrong or None)."""
    windows = system == "windows"
    need(set(row) == ROUND | ({"a_text"} if windows else set()), f"round {number} has other fields")
    need(row["number"] == number, f"round {number} is missing or out of order")
    kind = row["reopened"]
    need(kind in WANTED and type(row["in_time"]) is bool, f"round {number} is not one of the three kinds")
    need(all(type(row[name]) is str for name in ("b_text", "clipboard")), f"round {number} has no contents")

    trail, last = row["trail"], (0, 0)
    need(type(trail) is list and trail, f"round {number} did not see who was in front")
    for seen in trail:
        need(type(seen) is list and len(seen) == 4 and are_ms(*seen[:2]), f"round {number} has a damaged trail")
        after, at, front, second = seen
        need(last[0] <= after <= at and last[1] <= at, f"round {number} goes back in time")
        need(front in ("A", "B", "list", "other") and type(second) is bool, f"round {number} has a damaged trail")
        last = (after, at)

    # What the test saw itself, at the moments that count. The trail has to agree.
    looks = row["looks"]
    names = ["end"] if kind == "none" else ["shortcut", "list", "back", "end"]
    need(type(looks) is list and all(type(look) is list and len(look) == 4 for look in looks), f"round {number} has damaged looks")
    need([look[0] for look in looks] == names, f"round {number} did not look at {', '.join(names)}")
    # Each look waits for the one before, so it cannot begin before that one ended.
    earliest = 0
    for name, after, at, front in looks:
        need(are_ms(after, at) and earliest <= after <= at, f"round {number} looked back in time")
        earliest = at - ROUNDING_MS[system]
        # A stall can hide the list from the trail. Then the round is late, see was_in_time(), and never a pass.
        if name == "list" and not any(seen[2] == "list" and seen[1] >= looks[0][2] for seen in trail):
            continue
        need(could_be(trail, lambda seen: seen[2] == front, after, at), f"round {number}: {front} at the {name}, but not in the trail")

    pastes, last = row["pastes"], 0
    need(type(pastes) is list and pastes, f"round {number} has no paste at all")
    for paste in pastes:
        need(type(paste) is list and len(paste) == 3 and are_ms(paste[0]), f"round {number} has a damaged paste")
        at, field, what = paste
        # Mousepad does not say when it gets something. Only its contents count.
        need(field in (("A", "B") if windows else ("A",)) and type(what) is str, f"round {number} has a damaged paste")
        need(last <= at <= looks[-1][2], f"round {number} has a paste out of order")
        # A window without the keyboard cannot get Ctrl+V.
        need(could_be(trail, lambda seen: seen[2] == field, at, at), f"round {number}: {field} got Ctrl+V while something else was in front")
        last = at
    picture = pastes[0][0]
    need(pastes[0][1:] == ["A", "picture"], f"round {number} did not begin with the picture in A")
    need(could_be(trail, lambda seen: not seen[3], picture, picture), f"round {number}: the picture came while the text was on the clipboard")
    second = next((at for at, seen in enumerate(trail) if seen[3] and seen[1] > picture), None)
    need(second is not None, f"round {number} never had the second item on the clipboard")
    need(all(seen[3] for seen in trail[second:]), f"round {number} lost the second item from the clipboard again")
    for at, field, what in pastes:
        need(what != SECOND or at >= trail[second][0], f"round {number}: {field} got the text before it was on the clipboard")

    if windows:
        for field, text in (("A", row["a_text"]), ("B", row["b_text"])):
            told = "".join(what for _, to, what in pastes if to == field and what != "picture")
            need(text == told, f"round {number}: {field} shows {text!r} and was given {told!r}")

    in_time = was_in_time(row, picture)
    need(in_time == row["in_time"], f"round {number}: the test and its rows disagree on whether it was in time")

    to_a = [what for _, field, what in pastes if field == "A"]
    to_b = [what for _, field, what in pastes if field == "B"] if windows else [row["b_text"]] if row["b_text"] else []
    if right(kind, in_time, to_a, to_b, row["clipboard"]):
        return in_time, None
    # The known fault is exactly this. Anything else is another one, whether the round was in time or not.
    known = kind == "B" and in_time and to_a == ["picture"] and to_b == [SECOND] and row["clipboard"] == SECOND
    return in_time, "REDIRECTED" if known else "OTHER FAULT"


def right(kind, in_time, to_a, to_b, clipboard):
    """right() of the tests."""
    both, first = to_a == ["picture", SECOND], to_a == ["picture"]
    a = both if kind == "none" else both or first if not in_time else both if kind == "A" else first
    return a and not to_b and clipboard == SECOND


def results_of(text):
    """What libtest itself printed: [(test, "ok" or "FAILED" or None)] and the counts of each run. A child of a
    test may write between its name and its result, so the result can be on a line of its own."""
    parts = re.split(r"^test (\w+) \.\.\. ", text, flags=re.M)
    tests = []
    for name, said in zip(parts[1::2], parts[2::2]):
        said = said.split("\ntest result: ")[0]
        ends = re.findall(r"^(ok|FAILED|ignored\b.*)\r?$", said, re.M)
        tests.append((name, ends[0] if len(ends) == 1 else None))
    counts = re.findall(r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;", text, re.M)
    return tests, [(word, *map(int, numbers)) for word, *numbers in counts]


def missing(text, rows, system, faults):
    """Why the run is not a whole one, or None: the suite beside this test, and what cargo said."""
    run = rows[0]
    if run["tests"] != TESTS[system]:
        return "it ran other tests than the patch has"
    if run["role"] == "control" and run["tree"] != CONTROL_TREE:
        return "the control is not the shipped code"
    suite = next((row for row in rows if row.get("step") == "suite"), None)
    if suite is None or type(suite.get("exit")) is not int:
        return "nothing says how the other tests went"
    if suite.get("tests") != sorted(SUITE[system]):
        return "the other tests were not the whole suite"
    if suite["exit"] != 0:
        return f"the other tests did not all pass (cargo ended with {suite['exit']})"
    code = next((row.get("exit") for row in rows if row.get("step") == "exit"), None)
    if type(code) is not int:
        return "nothing says how cargo ended"
    if code != (101 if faults else 0):
        return f"cargo ended with {code}, which does not agree with {faults} faults"

    # The rows only say what record.py saw. This is what the tests said.
    before, after = text.split('"step":"suite"', 1)
    tests, counts = results_of(before)
    if sorted(tests) != [(name, "ok") for name in sorted(SUITE[system])] or counts != [("ok", len(tests), 0, 0)]:
        return "the log does not show that each of the other tests passed"
    result = "FAILED" if faults else "ok"
    if results_of(after) != ([(TEST, result)], [(result, 0 if faults else 1, 1 if faults else 0, 0)]):
        return "the log does not show the same result of this test"
    return None


def judge(text):
    """Gives (outcome, why, facts) for one log. facts["missing"] is None only for a whole run."""
    facts = {"os": None, "run": None, "rounds": {}, "missing": "the run did not come to its end"}
    found = facts["rounds"]

    def total(what):
        return sum(tally[what] for tally in found.values())

    def invalid(why):
        # What came before the damage stays worth knowing.
        seen = f" ({total('REDIRECTED')} redirected and {total('OTHER FAULT')} otherwise wrong rounds before that)" if found else ""
        return "INVALID", why + seen, facts

    try:
        every = rows_of(text)
        if not every:
            return "ABSENT", "the log has no row of this test", facts
        need(all(type(row) is dict for row in every), "a row is no object")
        order = [row.get("step") for row in every]
        need(order[0] == "run" and order.count("run") == 1, "the first row has to say which files ran, and no other")
        need("suite" not in order[2:] and order.count("suite") <= 1, "the suite is out of order")
        need("exit" not in order[:-1], "a row comes after cargo's end")
        run = facts["run"] = every[0]
        need(set(run) == {"proof", "step", *RUN}, "the row about the files has other fields")
        for name, shape in RUN.items():
            need(type(run[name]) is str and re.fullmatch(shape, run[name]), f"the row about the files has no good {name}")
        rows = [row for row in every if row.get("step") not in ("run", "suite", "exit")]

        steps = [row.get("step") for row in rows]
        begun = [step for step in steps if step in STEPS]
        need(begun == STEPS[: len(begun)] and steps[: len(begun)] == begun, "the steps are out of order")
        if len(begun) < len(STEPS):
            need(len(steps) == len(begun), "there are rounds without a beginning")
            last = begun[-1] if begun else "nothing"
            kind = "SETUP ERROR" if last == "desktop" else "NO ACCESS" if begun else "ABSENT"
            return kind, f"it stopped after step {last!r}", facts

        system = facts["os"] = rows[0].get("os")
        need(system in SUITE and all(row.get("os") == system for row in rows), "the rows are from two systems")
        rounds = [row for row in rows if row["step"] == "round"]
        ends = [row for row in rows if row["step"] == "end"]
        need(len(begun) + len(rounds) + len(ends) == len(rows) and len(ends) <= 1, "there is an unknown or a second row")
        need(not ends or rows[-1] is ends[0], "a row comes after the end")

        kinds = []
        for number, row in enumerate(rounds, 1):
            in_time, wrong = check_round(row, number, system)
            kind = row["reopened"]
            if kind not in kinds:
                # The next kind begins when the one before has enough rounds in time, or has used up its tries.
                need(not kinds or found[kinds[-1]]["in time"] == WANTED[kinds[-1]] or found[kinds[-1]]["all"] == 2 * WANTED[kinds[-1]],
                     f"a round is missing before round {number}")
                kinds.append(kind)
            need(kinds[-1] == kind and kinds == list(WANTED)[: len(kinds)], f"round {number} is out of order")
            tally = found.setdefault(kind, {"all": 0, "in time": 0, "REDIRECTED": 0, "OTHER FAULT": 0})
            need(tally["in time"] < WANTED[kind] and tally["all"] < 2 * WANTED[kind], f"round {number} is one too many")
            tally["all"] += 1
            tally["in time"] += in_time
            if wrong:
                tally[wrong] += 1

        redirected, other = total("REDIRECTED"), total("OTHER FAULT")
        late = [kind for kind, wanted in WANTED.items() if found.get(kind, {"in time": 0})["in time"] < wanted]
        if ends:
            faults = redirected + other + len(late)
            need(set(ends[0]) == {"proof", "step", "os", "rounds", "faults"}, "the last row has other fields")
            need(are_ms(ends[0]["rounds"], ends[0]["faults"]), "the last row has no numbers")
            need((ends[0]["rounds"], ends[0]["faults"]) == (len(rounds), faults), "the last row does not agree with the rounds")
            facts["missing"] = missing(text, every, system, faults)
    except Invalid as why:
        return invalid(str(why))
    except (KeyError, TypeError, AttributeError, ValueError) as why:
        return invalid(f"a row lacks something: {why!r}")

    # Faults first: a run that stopped later still saw them.
    if found.get("none", {"OTHER FAULT": 0})["OTHER FAULT"]:
        return "SETUP ERROR", "both items did not arrive even without a second opening", facts
    if other:
        kind = next(kind for kind, tally in found.items() if tally["OTHER FAULT"])
        return "OTHER FAULT", f"{other} rounds went wrong in another way, first when opened again in {kind}", facts
    if redirected:
        return "REDIRECTED", f"{redirected} of {found['B']['in time']} rounds in time pasted into B", facts
    if not ends:
        return "SETUP ERROR", f"it stopped in round {len(rounds) + 1}", facts
    if late:
        return "NOT REACHED", f"too few rounds were in time when opened again in {', '.join(late)}", facts
    return "CLEAN", "every round kept the second item out of B", facts


def shows_fault(outcome, facts):
    """Each of the five has to fail, in a whole run. If one did not, a clean candidate would prove nothing."""
    found = facts["rounds"]
    enough = all(found.get(kind, {}).get("in time") == wanted for kind, wanted in WANTED.items())
    return outcome == "REDIRECTED" and facts["missing"] is None and enough and found["B"]["REDIRECTED"] == WANTED["B"]


def verdict(control, candidate=None):
    """Gives (exit code, the lines to print)."""
    outcome, why, facts = judge(control)
    lines = [f"control: {outcome}: {why}"] + ([f"control: not a whole run: {facts['missing']}"] if facts["missing"] else [])
    proven = shows_fault(outcome, facts) and facts["run"]["role"] == "control"
    unproven = "NO ANSWER: the control is not a whole run that shows the fault in every round"
    if candidate is None:
        return (0, lines + ["The control shows the fault in every round. The test can judge a candidate."]) if proven else (2, lines + [unproven])

    new, why, after = judge(candidate)
    lines += [f"candidate: {new}: {why}"] + ([f"candidate: not a whole run: {after['missing']}"] if after["missing"] else [])
    # Counts whatever the control did: an item in the wrong window is wrong by itself.
    if new in ("REDIRECTED", "OTHER FAULT"):
        return 1, lines + ["FAULT in the candidate"]
    if not proven:
        return 2, lines + [unproven]
    if new != "CLEAN" or after["missing"]:
        return 2, lines + ["NO ANSWER: the candidate has no clean and whole run"]
    old, run = facts["run"], after["run"]
    if run["role"] != "candidate" or facts["os"] != after["os"]:
        return 2, lines + ["NO ANSWER: the two logs do not belong together"]
    if old["tests"] != run["tests"] or old["clept"] == run["clept"] or old["tree"] == run["tree"]:
        return 2, lines + ["NO ANSWER: it takes the same tests and another clept"]
    return 0, lines + ["PASS: the control fails and the candidate does not"]


def main(arguments):
    only_control = arguments[:1] == ["--control"]
    names = arguments[only_control:]
    if len(names) != 2 - only_control:
        print(__doc__)
        return 2
    texts = []
    for name in names:
        try:
            with open(name, encoding="utf-8-sig", errors="replace") as file:
                texts.append(file.read())
        except OSError:
            texts.append("")
        if "made up" in texts[-1].lower():
            print(f"NO ANSWER: {name} says that it is made up")
            return 2
    code, lines = verdict(*texts)
    print("\n".join(lines))
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
