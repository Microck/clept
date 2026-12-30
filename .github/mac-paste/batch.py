"""Judges the batch test of cmd_held in study.rs, by rules that were fixed before any run. plan.md has them in words.

batch.py <folder of the run>. Ends with 0 only when the run answers the question, whatever the answer is.
"""
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from judge import Got

MS = 10**6
SHA = "5ab9c3c6c231c7f3538183d7211f9ba219d5427de140dc90c2d0bb1d48436ad0"  # the shipped build
TEST = "study::cmd_held"
BATCH = ["picture", "one", "files"]
ARMS = [*("alone", "cmd-up", "sham"), *("sham", "alone", "cmd-up"), *("cmd-up", "sham", "alone"),
        *("alone", "sham", "cmd-up"), *("cmd-up", "alone", "sham"), *("sham", "cmd-up", "alone")]
CMD, HELD = 1 << 20, 0xF << 17   # Shift, Ctrl, Option and Cmd
CLIPBOARD, HISTORY = 5, 6   # where a look has the count of the clipboard and the time of the history
KEYS = 0b00111        # V, Return and Enter. Whether macOS also shows a Cmd key as down is only told.
WATCH_MS = 8000
GAP_MS = 250          # between two looks, so that at least one falls between two items
AFTER_V_MS = (100, 200)  # from V going up until the injection
SETTLED_MS = 50       # until macOS has counted an event, and between the look before an injection and the injection
LATE_LOOK_MS = 5      # a change is seen by the first look after it, so a wait counted from it can seem this much too short
BETWEEN_MS = 500      # what Clept waits between two items, by its source
RELEASE_MS = (1000, 1700)  # from putting an item on the clipboard until giving up on the keys, and not on the front
YES, NO, OPEN = "CMD KEEPS THE NEXT ITEM", "THE BATCH IS NOT STOPPED", "INCONCLUSIVE"


class Unfit(Exception):
    """The attempt says nothing."""


def need(true, why):
    if not true:
        raise Unfit(why)


def events(lines):
    """Key events of a receiver: when made and when arrived, what, key, flags as posted, and by whom."""
    found = []
    for line in lines:
        arrived, kind, *words = line.split(" ")
        if kind == "key":
            what, key, _, made, flags, pid, _ = words
            found.append({"made": int(made), "arrived": int(arrived), "what": what, "key": int(key), "flags": int(flags, 16), "pid": int(pid)})
    return found


def steps(looks, column):
    """When this changed. What changes within 60 ms is one change."""
    times = [new[0] for old, new in zip(looks, looks[1:]) if old[column] != new[column]]
    return [time for at, time in enumerate(times) if not at or time - times[at - 1] > 60 * MS]


def state(looks, time):
    """The last look at or before this time."""
    return next(look for look in reversed(looks) if look[0] <= time)


def held(look):
    """The modifiers that count as held for both sources, or None when the two differ."""
    return look[1] & HELD if look[1] & HELD == look[2] & HELD else None


def quiet(lines):
    """Whether this receiver got no paste, and no key but the Cmd up with which the study ends a scene."""
    got = Got(lines)
    return not (got.any or got.strays or got.leaks) and all((one["key"], one["what"], one["flags"] & HELD) == (55, "flags", 0) for one in events(lines))


def attempt(row, arm):
    """What happened: "stopped" after the first item with Cmd held all along, "complete", or other words. And whether Cmd
    was seen held from each V until the injection, and free only after it. Raises Unfit when the attempt was not what it
    should be."""
    need(row["scene"] == "batch" and row["arm"] == arm, f"not a batch of {arm}")
    menu, study, front = row["pids"]
    looks, up, down = row["looks"], row["up"], row["down"]
    times = [look[0] for look in looks]
    need(all(len(look) == 7 and all(type(one) is int for one in look) for look in looks), "a look is not whole")
    need(row["start"] < times[0] <= down < up < row["watched"] == times[-1] and all(a < b for a, b in zip(times, times[1:])), "times are out of order")
    need(looks[1][0] >= up, "no look right after Return")
    need(all(a[column] <= b[column] for a, b in zip(looks, looks[1:]) for column in (CLIPBOARD, HISTORY)), "the clipboard or the history went back")
    for who in "ab":
        logged = [int(line.split(" ")[0]) for line in row[who]]
        need(logged == sorted(logged) and all(row["start"] <= time <= row["watched"] for time in logged), "a receiver's times are out of order")
    need(len(row["flags"]) == 2 and held([0, *row["flags"]]) == held(looks[-1]) is not None, "the state at the end is missing or another one")
    need(row["watched"] >= up + WATCH_MS * MS, "not watched long enough")
    need(0 < row["gap"] <= GAP_MS * MS, f"{row['gap'] / MS:.0f} ms without a look")
    need(row["had"] == [True, False], "the wrong program had the keyboard at the start")
    need(row["before"][:1] == ["two"] and sorted(row["before"]) == sorted(["one", "two", "three", "picture", "files"]), "not the history that was wanted")
    need(not any(flags & HELD for flags in looks[0][1:3]) and looks[0][3:5] == [0, 0], "a key counted as held before Return")

    # What else came to the receivers.
    a, b = Got(row["a"]), Got(row["b"])
    need(not (b.any or b.strays or b.leaks or events(row["b"])), "something reached B")
    # Got counts a Cmd+V without its paste as a stray too.
    need(not (a.strays or a.leaks), "A got a stray key, or a Cmd+V without its paste")
    need(not a.untimed, "a paste without the time at which it began")
    need(all(paste["kept"] for paste in a.pastes), "A lost text it had")
    need(row["front"] == front and not row["open"], "A was not in front at the end")

    # Every event from Return on is one of Clept's V, one of ours, or Return itself.
    since = [one for one in events(row["a"]) if one["made"] >= down]
    commands = [one for one in since if one["key"] == 9]
    ours = [one for one in since if one["key"] == 55]
    need(all(one["key"] in (9, 55) or (one["key"], one["what"], one["pid"]) == (36, "up", study) for one in since), "another key came to A")
    need([one["what"] for one in commands] == ["down", "up"] * (len(commands) // 2) and commands, "no whole Cmd+V came to A")
    # Clept's in all of the attempt, also before Return.
    need(len(a.commands) == len(commands) // 2, "a Cmd+V came before Return")
    need(all(one["pid"] == menu and one["flags"] & HELD == CMD for one in commands), "a V was not Clept's Cmd+V")
    need(all(one["pid"] == study for one in ours), "another program sent Cmd")
    need(len(commands) == 2 * len(a.pastes), "not every Cmd+V became a paste")
    downs, ups = commands[::2], commands[1::2]
    need([one["made"] for one in commands] == sorted(one["made"] for one in commands) and all(one["made"] <= one["arrived"] for one in since), "keys are out of order")
    # Away for the list and back before the first V, and never again.
    need([on for _, on in a.keyboard] == [False, True] and a.keyboard[0][0] < down < a.keyboard[1][0] < downs[0]["made"],
         "A did not have the keyboard back before the first Cmd+V, or lost it")
    need(all(v["made"] <= v["arrived"] <= paste["time"] and paste["time"] - v["made"] < 200 * MS for v, paste in zip(downs, a.pastes)),
         "a paste does not belong to its Cmd+V")
    need(up < downs[0]["made"], "the first Cmd+V came before Return was up")
    before = state(looks, downs[0]["made"] - MS)
    need(before[0] >= down and not any(flags & HELD for flags in before[1:3]) and before[3:5] == [0, 0], "a key counted as held at the first Cmd+V")

    # The injections. Each came after its V, before the next item, and did what it was for.
    first, *puts = steps(looks, CLIPBOARD) or [0]
    need(down < first < downs[0]["made"], "the first item was not put on the clipboard before its Cmd+V")
    posts = row["posts"]
    # In `alone` these are only the times at which the others send something.
    need(len(posts) == min(len(ups), 2), "not one moment after each of the first two V")
    need(len(ours) == (0 if arm == "alone" else len(posts)), "not the injections of this arm")
    # Whether each injection found Cmd held and, in `cmd-up`, freed it. Not asked of a batch that finishes by itself.
    shown = arm != "alone"
    for at, (start, end) in enumerate(posts):
        need(AFTER_V_MS[0] * MS <= start - ups[at]["arrived"] <= AFTER_V_MS[1] * MS and start <= end, "an injection was not 100 ms after its V")
        need(at < len(puts) and end + SETTLED_MS * MS < puts[at], "an injection was not before the next item")
        need(state(looks, start)[0] >= start - SETTLED_MS * MS, "no look right before an injection")
        # From a moment after the V, and the look right before the injection.
        settled = ups[at]["made"] + SETTLED_MS * MS
        before = [state(looks, settled), *(look for look in looks if settled < look[0] <= start)]
        shown &= all(held(look) == CMD for look in before)
        # From a moment after our event until the next item is put down and, if it comes, until its V.
        until = downs[at + 1]["made"] - MS if len(downs) > at + 1 else puts[at]
        after = [state(looks, end + SETTLED_MS * MS), *(look for look in looks if end + SETTLED_MS * MS < look[0] <= until)]
        if arm != "alone":
            sent = ours[at]
            need(start - MS <= sent["made"] <= end + MS and sent["what"] == "flags" and sent["arrived"] < puts[at], "an injection did not reach A in time")
            need(sent["flags"] & HELD == (CMD if arm == "sham" else 0), "an injection had other flags")
        if arm == "sham":
            need(all(held(look) == CMD for look in after), "the sham changed what counts as held")
        if arm == "cmd-up":
            need(all(held(look) == 0 for look in after), "Cmd still counted as held after the injection")

    names = a.names()
    promoted = row["after"][:3] == BATCH[::-1] and sorted(row["after"]) == sorted(row["before"])
    ends = steps(looks, HISTORY)
    need(promoted and len(ends) == 1 and ends[0] > ups[0]["made"], "not all three were picked, or the batch had no one end")
    end = ends[0]
    if names == BATCH and row["clipboard"] == "files" and len(puts) == 2 and end > downs[2]["made"]:
        for item in (1, 2):
            need(ups[item - 1]["made"] + BETWEEN_MS * MS <= puts[item - 1] < downs[item]["made"], "the items are not in Clept's order")
        return "complete", shown
    if names == BATCH[:1] and row["clipboard"] == "one" and len(puts) == 1:
        need(puts[0] >= ups[0]["made"] + BETWEEN_MS * MS, "the second item came too early")
        # From a moment after the V until the last look, with no key that is really down.
        rest = [look for look in looks if look[0] > ups[0]["made"] + SETTLED_MS * MS] + [state(looks, ups[0]["made"] + SETTLED_MS * MS)]
        if not all(held(look) == CMD and not (look[3] | look[4]) & KEYS for look in rest):
            return "stopped without Cmd", shown
        waited = (end - puts[0]) / MS
        return "stopped" if RELEASE_MS[0] - LATE_LOOK_MS <= waited <= RELEASE_MS[1] else f"stopped after {waited:.0f} ms", shown
    return f"pasted {names} with {row['clipboard']!r} left on the clipboard", shown


def ended_well(log, ended):
    """Whether the one test ran, said so and ended with 0."""
    lines = log.splitlines()
    results = [line for line in lines if line.startswith("test result:")]
    tests = [line for line in lines if re.match(r"test (?!result:)", line)]
    return ended.split() == ["0", TEST] and "running 1 test" in lines and len(tests) == 1 and tests[0].startswith(f"test {TEST} ... ") \
        and len(results) == 1 and results[0].startswith("test result: ok. 1 passed; 0 failed; 0 ignored;") and not re.search(r"FAILED|panicked at", log)


def verdict(rows, log, ended, program):
    """(the answer, the reasons why there is none, a line for each attempt)"""
    why, told = [], []
    if not ended_well(log, ended):
        why.append("not the one test, or it did not end well")
    want = ["begin", "clocks", *["batch"] * len(ARMS), "end"]
    if [row.get("scene") for row in rows] != want:
        why.append(f"not one whole run: {[row.get('scene') for row in rows]}")
    else:
        about = rows[0]
        if (about["arm"], about["sha"], about["rounds"], about["launch_services"]) != ("control", SHA, len(ARMS) // 3, False) \
                or program.rstrip("\n").split(maxsplit=1) != [SHA, about["program"]] or not about["program"].endswith("/paste/control/Clept.app/Contents/MacOS/clept"):
            why.append("not the shipped build")
        posts, clocks = rows[1]["posts"], Got(rows[1]["a"]).clocks
        if len(posts) != 20 or len(clocks) != 20 or any(
                not before - MS <= made <= after + MS or not made <= arrived for (before, after), (made, arrived) in zip(posts, clocks)):
            why.append("the time in a key event is not of the study's clock")
        starts = [row["start"] for row in rows]
        ends = [row.get("watched", row["start"]) for row in rows]
        if any(end > start for end, start in zip(ends, starts[1:])) or len({tuple(row["pids"]) for row in rows[2:-1]}) != 1:
            why.append("the attempts are not one after the other in one start of Clept")
        if any(Got(row[who]).any or Got(row[who]).strays or Got(row[who]).leaks for row in (rows[0], rows[1], rows[-1]) for who in "ab") \
                or any(len(row["between"]) != 2 or not all(map(quiet, row["between"])) for row in rows):
            why.append("a paste or a key came outside of the attempts")
    results, seen = {arm: [] for arm in ("alone", "sham", "cmd-up")}, {}
    for number, (row, arm) in enumerate(zip([row for row in rows if row.get("scene") == "batch"], ARMS), 1):
        try:
            result, seen[number] = attempt(row, arm)
        except Unfit as reason:
            result = f"UNFIT: {reason}"
        except (ValueError, KeyError, IndexError, TypeError, AttributeError, StopIteration) as reason:
            result = f"UNFIT: cannot be read, {reason!r}"
        results[arm].append(result)
        told.append(f"{number:>2} {arm:<7} {result}   (flags at the end {[hex(one) for one in row.get('flags') or []]}, keys {(row.get('looks') or [[]])[-1][3:5]})")
        if result.startswith("UNFIT"):
            why.append(f"attempt {number} is unfit")
    sets = {arm: set(found) for arm, found in results.items()}
    if not why:
        if sets == {"alone": {"stopped"}, "sham": {"stopped"}, "cmd-up": {"complete"}}:
            unseen = [number for number, shown in seen.items() if not shown and ARMS[number - 1] != "alone"]
            if not unseen:
                return YES, why, told
            why.append(f"Cmd was not seen held until the injection in {unseen}, so clearing it explains nothing")
            return OPEN, why, told
        if sets["alone"] == sets["cmd-up"] == {"complete"}:
            return NO, why, told
        why.append("the attempts do not agree, or another cause is at work")
    return OPEN, why, told


def main(folder):
    folder = Path(folder)
    rows, why = [], []
    path = folder / "batch.jsonl"
    for number, line in enumerate(path.read_text().splitlines() if path.is_file() else [], 1):
        try:
            row = json.loads(line)
            assert isinstance(row, dict)
            rows.append(row)
        except (ValueError, AssertionError):
            why.append(f"line {number} cannot be read")
    log, ended, program = ((folder / f"batch.{kind}").read_text() if (folder / f"batch.{kind}").is_file() else "" for kind in ("log", "exit", "program"))
    try:
        answer, more, told = verdict(rows, log, ended, program)
    except (ValueError, KeyError, IndexError, TypeError, AttributeError) as reason:
        answer, more, told = OPEN, [f"cannot be read, {reason!r}"], []
    why += more
    if why:
        answer = OPEN
    print(*told, *(f"NOT GOOD: {one}" for one in why), answer, sep="\n")
    return answer


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]) == OPEN)
