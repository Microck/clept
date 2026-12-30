"""Judges whether the change in v-release.patch works, by rules that were fixed before the run. plan.md has them in words.

judge.py <folder with trial/ and checks/>. Ends with 0 only for THE FIX WORKS.
No rule uses the time in a key event. The study and the receivers read the same clock themselves, CLOCK_UPTIME_RAW.
"""
import json
import re
import sys
from pathlib import Path
from urllib.parse import unquote

MS = 10**6
CONTROL = "5ab9c3c6c231c7f3538183d7211f9ba219d5427de140dc90c2d0bb1d48436ad0"  # the shipped program
BASE = "fba321b38f83a5a73bf922c74fa329d39f6c7e5d"
CHANGED = ["src/mac/clipboard.rs", "tests/macos.rs"]
PATCH = "58f6ed50e855dfce5523ce5ceac86e68861e4a567d6a03696accd628ad57a4af"
STUDY_PATCH = "a1cad299fc568b88a5a55ddd476e85a68ef5f2a7d4b321082f702aaadf79df2a"
STUDY = "release::paste_release"
TRIAL = ["control", "candidate", "candidate", "control", "candidate", "control", "control", "candidate", "control", "candidate", "candidate", "control"]
USUAL = ["control", "candidate", "candidate", "control"]
TESTS = ["each_of_several_items_is_pasted", "a_picked_item_is_pasted"]
BATCH, TEXTS = ["picture", "one", "files"], ["one", "picture", "two"]
HISTORY = {"batch": ["files", "picture", "one", "two", "three"], "usual": ["rich", "files", "picture", "one", "two", "three"]}
# What is picked, and what each has to become. None: nothing may be pasted, only be on the clipboard.
SCENES = {"rich": (["rich"], ["rich"]), "plain": (["rich"], ["plain"]), "joined": (["one", "two"], ["one\ntwo"]), "files": (["files"], ["files"]),
          "held": (["three"], None), "shift": (["two"], ["two"]), "caps": (["one"], ["one"]), "late-shift": (["two"], ["two"]),
          "textedit": (BATCH, None), "terminal": (TEXTS, None), "batch": (BATCH, BATCH)}
ROWS = {"batch": ["batch"], "usual": ["rich", "plain", "joined", "files", "held", "shift", "caps", *["late-shift"] * 6, "textedit", "terminal"]}
# What the two real programs show in the end: all of it, and only the first. % is a picture or a file.
SHOWN = {"textedit": ("%one%%", "%"), "terminal": (b"onetwo".hex(), b"one".hex())}
CAPS, SHIFT, CONTROL_KEY, OPTION, CMD = (1 << bit for bit in range(16, 21))
HELD = CAPS | SHIFT | CONTROL_KEY | OPTION | CMD
HARDWARE, SESSION, CLIPBOARD, HISTORY_AT = 1, 2, 5, 6   # places in a look
GAP_MS, SETTLED_MS = 250, 50   # as in cmd-held/batch.py
WATCH_MS = {3: 8000, 1: 2500, 2: 2500}
WORKS, FAILS, OPEN = "THE FIX WORKS", "THE FIX FAILS", "INCONCLUSIVE"
KEY = re.compile(r"(\d+) key (down|up|flags) (\d+) ([0-9a-f]+) (\d+) ([0-9a-f]+) (-?\d+) (-?\d+)")
PASTE = re.compile(r"(\d+) paste ([thrpf]*) entered=(\d+)")
PASTED = re.compile(r"(\d+) pasted ([thrpf]*) kept=([01]) bold=([01]) width=(\d+) files=(\S*) text=(\S*)")
OTHER = re.compile(r"(\d+) (keyboard on|keyboard off|ready|typed)")


class Unfit(Exception):
    """The record is not whole or not what the study should have made. It says nothing about Clept."""


def need(true, why):
    if not true:
        raise Unfit(why)


def lines_of(lines):
    """What a receiver wrote, in its order. A line of any other form is not from it."""
    out = []
    for line in lines:
        if found := KEY.fullmatch(line):
            at, what, key, shown, stamp, flags, pid, _ = found.groups()
            need(not (int(shown, 16) ^ int(flags, 16)) & HELD, "AppKit and Core Graphics disagree about the modifiers of a key")
            out.append({"at": int(at), "kind": "key", "what": what, "key": int(key), "flags": int(flags, 16), "pid": int(pid), "stamp": int(stamp)})
        elif found := PASTE.fullmatch(line):
            out.append({"at": int(found[1]), "kind": "paste", "has": found[2], "entered": int(found[3])})
        elif found := PASTED.fullmatch(line):
            at, has, kept, bold, width, files, text = found.groups()
            out.append({"at": int(at), "kind": "pasted", "has": has, "kept": kept == "1", "bold": bold == "1", "width": int(width), "files": files, "text": unquote(text)})
        else:
            found = OTHER.fullmatch(line)
            need(found, f"a line that no receiver writes: {line!r}")
            out.append({"at": int(found[1]), "kind": found[2]})
        out[-1]["n"] = len(out)
    need([one["at"] for one in out] == sorted(one["at"] for one in out), "a receiver's times are out of order")
    return out


def name(paste):
    """What was pasted, or a description of what should not be."""
    has, text = paste["has"], paste["text"]
    if paste["files"] or "f" in has:
        # As the receiver writes it, so that a name with other letters in it is another name.
        return "files" if (paste["files"], text) == ("first%2Etxt%2Fsecond%2Etxt", "\ufffc\ufffc") else f"files {paste['files']} {text!r}"
    if "p" in has:
        return "picture" if (paste["width"], text) == (2, "\ufffc") else f"picture {paste['width']} {text!r}"
    if text == "rich":
        return "rich" if paste["bold"] and {"h", "r"} <= set(has) else "plain" if has == "t" and not paste["bold"] else f"half rich {has}"
    return text if has == "t" else f"{has} {text!r}"


def count(look, flags):
    """Whether these flags count as held for the hardware, and for the session."""
    return look[HARDWARE] & flags, look[SESSION] & flags


def during(looks, since, end):
    """The state from a moment after this until then. Only changes are written down, so the last look before says how it was at first."""
    since += SETTLED_MS * MS
    return [look for look in looks if look[0] <= since][-1:] + [look for look in looks if since < look[0] < end]


def clean(look, flags=0):
    """Whether exactly these modifiers, Caps Lock among them, count for both, and none of V, Return, Enter and Cmd is down."""
    return count(look, HELD) == (flags, flags) and look[3:5] == [0, 0]


def between(lines, study, since):
    """What the two receivers wrote between two scenes. The study clicks then, and says once that every key is up. Anything else came too late."""
    need(len(lines) == 2 and all(isinstance(one, list) for one in lines), "no lines from between the scenes")
    both = [one for of in lines for one in lines_of(of)]
    keys = [one for one in both if one["kind"] not in ("ready", "keyboard on", "keyboard off")]
    need(all(one["at"] > since for one in both), "a line from before the last scene ended")
    need(len(keys) < 2 and all((one["kind"], one.get("key"), one.get("what"), one.get("pid")) == ("key", 55, "flags", study) and not one["flags"] & HELD for one in keys),
         f"something came between two scenes: {keys}")
    return both


def keys_of_study(a, sent, start, up, study):
    """The keys of the study in A, each matched with one that it sent, in the same order. The others went to the list. Any more could
    have told macOS that Cmd is up. Raises Unfit, or gives those that only the list should have had."""
    opening = [(59, "flags", CONTROL_KEY, start), (58, "flags", CONTROL_KEY | OPTION, start), (58, "flags", CONTROL_KEY, start), (59, "flags", 0, start)]
    planned = opening + [(key, "flags" if key in (56, 57) else "down" if down else "up", flags, at) for key, down, flags, at, _ in sent]
    v = next((one for one in a if one["kind"] == "key" and one["pid"] != study), None)
    at, wrong, pairs = 0, [], []
    for one in a:
        if one["kind"] != "key" or one["pid"] != study:
            continue
        found = next((n for n in range(at, len(planned)) if planned[n][:3] == (one["key"], one["what"], one["flags"] & HELD) and one["at"] >= planned[n][3]), None)
        need(found is not None, f"a key of the study that it did not send, not then or not twice: {one['key']} {one['what']} {one['flags'] & HELD:x}")
        need(found >= len(opening) or one["at"] < sent[0][3], "a key that opened the list came after the pick")
        # Keys arrive in the order in which they were posted. So one from before the keys were up comes before a V from after that.
        need(not v or one["n"] < v["n"] or planned[found][3] > min(up, v["at"]), "a key of the study from before the pick came after V")
        at = found + 1
        if (one["key"], one["what"]) == (36, "down"):
            wrong.append("A got the Return that the list should have had")
        if found >= len(opening):
            pairs.append((one["stamp"] - planned[found][3], one["at"] - one["stamp"]))
    return wrong, pairs


# What a question of Clept in front may change, and nothing else.
KEYBOARD, FRONT = "A did not lose the keyboard once to the list and then get it back for good", "another program is in front at the end"


def row_of(row, scene, arm, history):
    """(the faults of Clept, what it did, facts to tell). Raises Unfit."""
    need(row["scene"] == scene, f"{row['scene']} instead of {scene}")
    picks, wanted = SCENES[scene]
    in_a, late = scene not in SHOWN, scene == "late-shift"
    need(len(row["pids"]) == 4 == len(set(row["pids"])) and all(type(one) is int and one > 0 for one in row["pids"]), "not four processes")
    menu, study, a_is, b_is = row["pids"]
    looks, sent, up, start, watched = row["looks"], row["sent"], row["up"], row["start"], row["watched"]
    need(len(looks) >= 3 and all(len(look) == 7 and all(type(one) is int for one in look) for look in looks), "a look is not whole")
    times = [look[0] for look in looks]
    need(all(a < b for a, b in zip(times, times[1:])) and start < times[0] and times[-1] == watched, "the looks are out of order")
    need(all(a[at] <= b[at] for a, b in zip(looks, looks[1:]) for at in (CLIPBOARD, HISTORY_AT)), "the clipboard or the history went back")
    need(watched >= up + WATCH_MS[len(picks)] * MS, "not watched long enough")
    need(0 < row["gap"] <= GAP_MS * MS, f"{row['gap'] / MS:.0f} ms without a look")
    need(row["before"] == history, f"another history: {row['before']}")

    # The study's own keys: these, in this order, and nothing else while it watched.
    keys = {"plain": [[56, 1, SHIFT], [36, 1, SHIFT], [36, 0, SHIFT], [56, 0, 0]], "shift": [[56, 1, SHIFT], [36, 1, SHIFT], [36, 0, SHIFT], [56, 0, 0]],
            "caps": [[57, 1, CAPS], [36, 1, CAPS], [36, 0, CAPS]], "late-shift": [[36, 1, 0], [36, 0, 0], [56, 1, SHIFT], [56, 0, 0]]}
    need([one[:3] for one in sent] == keys.get(scene, [[36, 1, 0], [36, 0, 0]]), "the study sent other keys")
    when = [time for one in sent for time in one[3:]]
    need(when == sorted(when) and start < when[0] and when[-1] <= watched, "the study's keys are out of order")
    last_up = sent[1][3] if late else sent[-1][3]
    need(up == last_up, "`up` is not when the last key went up")
    pressed = next(one[3] for one in sent if one[:2] == [36, 1])
    need(times[0] <= pressed < times[1], "no look before Return")
    need(clean(looks[0], SHIFT if scene in ("plain", "shift") else count(looks[0], CAPS)[0] if scene == "caps" else 0), "not the wanted keys right before Return")
    # Whether macOS takes a posted Caps Lock at all is not known. If not, that scene shows nothing about it.
    base = count(looks[0], CAPS)[0]
    holding = row["holding"]
    if scene == "held":
        need(sent[1][3] - sent[0][4] >= 1500 * MS, "Return was not held long enough")
        need(len(holding) == 7 and sent[0][4] <= holding[0] <= sent[1][3] and count(holding, HELD) == (0, 0) and holding[3:5] == [2, 2], "Return did not count as held until it went up")
    else:
        need(holding == [], "a look from another scene")
    if scene == "shift":
        need(sent[3][3] - sent[2][3] >= 400 * MS and all(clean(look, SHIFT) for look in during(looks, sent[2][4], sent[3][3])), "Shift was not held long enough")
    if late:
        need(sent[3][3] - sent[2][3] >= 1500 * MS, "the late Shift was not held long enough")

    a, b = lines_of(row["a"]), lines_of(row["b"])
    need(all(start <= one["at"] <= watched for one in a + b), "a line of a receiver from another time")
    faults = []

    def fault(true, what):
        if true:
            faults.append(what)

    if in_a:
        need(row["had"] == [True, False], "A did not have the keyboard at the start")
    else:
        need(row["had"] == [False, False], "a receiver had the keyboard and not the real program")
        fault(bool(a), "something reached A")
    fault(bool(b), "something reached B")
    fault(row["open"], "the list is open at the end")
    front = {"textedit": "TextEdit", "terminal": "Terminal"}.get(scene)
    fault(row["front_name"] != front if front else row["front"] != a_is, FRONT)

    # Keys in A. Of the study the ones it sent, of Clept only Cmd+V.
    wrong, stamps = keys_of_study(a, sent, start, up, study)
    faults += wrong
    fault(any(one["kind"] == "typed" for one in a), "a letter was typed into A")
    vs = [one for one in a if one["kind"] == "key" and one["pid"] != study]
    need(all(one["pid"] == menu for one in vs), "a key of another program")
    need([one["what"] for one in vs] == ["down", "up"] * (len(vs) // 2), "V did not go down and up in turn")
    fault(any(one["key"] != 9 for one in vs), "Clept sent another key than V")
    downs, ups = vs[::2], vs[1::2]
    # How a program sees a Cmd+V while Caps Lock is on is not known, and not what the change is about.
    fault(any(one["flags"] & HELD & ~base != CMD for one in downs), "V went down without exactly Cmd")
    fault(any(one["at"] < up for one in downs), "pasted before the keys were up")
    keyboard = [one for one in a if one["kind"].startswith("keyboard")]
    if in_a:
        fault([one["kind"] for one in keyboard] != ["keyboard off", "keyboard on"] or not keyboard[0]["at"] < pressed <= keyboard[1]["at"] or
              bool(vs) and vs[0]["n"] < keyboard[1]["n"], KEYBOARD)

    # Each paste between V going down and the next one, with its own beginning.
    pastes, entered, order = [], [], [one for one in a if one["kind"] in ("paste", "pasted") or one in downs]
    for at in range(0, len(order), 3):
        three = order[at:at + 3]
        if [one["kind"] for one in three] != ["key", "paste", "pasted"] or not three[0]["at"] <= three[1]["entered"] <= three[1]["at"] <= three[2]["at"]:
            faults.append("a Cmd+V without its paste, or a paste without its Cmd+V")
            break
        need(three[1]["has"] == three[2]["has"], "a paste changed its types")
        pastes.append(three[2])
        entered.append(three[1]["entered"])
    fault(not all(paste["kept"] for paste in pastes), "A lost text it had")
    got = [name(paste) for paste in pastes]

    # Each new clipboard, by the first look that shows it.
    puts = [at for at in range(1, len(looks)) if looks[at][CLIPBOARD] != looks[at - 1][CLIPBOARD]]
    # A clip is cleared and written in one go, which a look can come between.
    puts = [at for n, at in enumerate(puts) if not n or looks[at][0] - looks[puts[n - 1]][0] > 60 * MS]
    need(puts, "nothing was put on the clipboard")

    def earliest(at):
        """A look can see a change late by the longest time between two looks. The first one after Return has all the keys before it."""
        return pressed if at == 1 else looks[at][0] - row["gap"]

    for at, put in enumerate(puts):
        need(at >= len(downs) or earliest(put) <= downs[at]["at"], f"V came before item {at + 1} was on the clipboard")
        need(not at or at > len(entered) or entered[at - 1] <= looks[put][0], f"item {at + 1} was on the clipboard before the last paste began")
    # Clept moves them up right after it pressed the last V, which can be before A got that. So this is about the last item only.
    moves = [look[0] for before, look in zip(looks, looks[1:]) if look[HISTORY_AT] != before[HISTORY_AT]]
    need(not moves or moves[0] >= earliest(puts[-1]), "the history changed before the last item was on the clipboard")
    moved = picks[::-1] + [one for one in history if one not in picks]
    fault(row["after"] != moved or moved != history and not moves, "the picked ones did not move up in order")
    everything = 3 if len(picks) == 3 else 1
    on = row["clipboard"]
    told = {"got": got, "puts": len(puts), "clipboard": on, "shown": row["shown"], "flags": [f"{one['flags'] & 0xFFFFFF:x}" for one in ups], "stamps": stamps}

    # Of the real programs only this is known: Clept writes the history once it has pressed the last V.
    after_all = during(looks, moves[0], watched + 1) if moves else looks[-1:]
    complete = len(puts) == everything and on == {"rich": "rich", "plain": "rich", "joined": "one\ntwo"}.get(scene, picks[-1])
    if scene == "held":
        did = "waited" if complete and not vs else "other"
    elif late and complete and not vs and not pastes:
        did = "gave up"
    elif complete and (got == wanted if in_a else row["shown"] == SHOWN[scene][0]):
        did = "complete"
    else:
        # The first item only, the second on the clipboard and Cmd held until the end: what the shipped build is expected to do.
        from_v = during(looks, downs[0]["at"], watched + 1) if downs else [] if in_a else after_all
        stopped = everything == 3 and len(puts) == 2 and on == picks[1] and bool(from_v) and \
            all(count(look, HELD) == (CMD, CMD) and not (look[3] | look[4]) & 0b111 for look in from_v) and \
            (got == picks[:1] if in_a else row["shown"] == SHOWN[scene][1])
        did = "stopped" if stopped else "other"

    # What still counts once V is up. A look reads the keys before the clipboard, so in one that does not show the next item
    # yet Clept had not pressed the next V.
    need(len(row["flags"]) == 2 and all(type(one) is int for one in row["flags"]), "no flags from after the last look")
    fault([one & HELD for one in row["flags"]] != [*count(looks[-1], HELD)], "the keys changed after the last look")
    residue, after_v = [], []
    if late:
        # By the lines of A alone: whether it had Shift, and had it no more, before it got V.
        shift, let_go = (next((one["n"] for one in a if one["kind"] == "key" and one["key"] == 56 and one["flags"] & HELD == flags), None) for flags in (SHIFT, 0))
        told["hit"] = bool(vs) and shift is not None and shift < vs[0]["n"] and not (let_go and let_go < vs[0]["n"])
        for down, v in zip(downs, ups):
            gone = let_go is not None and let_go < down["n"]
            right = {SHIFT} if told["hit"] else {0} if gone or shift and shift > v["n"] else {0, SHIFT}
            if v["flags"] & HELD not in right:
                residue.append("V did not go up with what was held before")
        since = max([sent[2][4], *(one["at"] for one in downs if one["at"] < sent[3][3])])
        after_v = during(looks, since, sent[3][3])
        told["kept"] = not residue and all(clean(look, SHIFT) for look in after_v)
        if not told["kept"]:
            residue.append("a Shift that the user held was lost, or another key counts as held with it")
        after_v = after_v + during(looks, max([sent[3][4], *(one["at"] for one in downs)]), watched + 1)
        if not all(clean(look) for look in during(looks, sent[3][4], watched + 1)):
            residue.append("a key counts as held after Shift went up")
    else:
        for at, (down, one) in enumerate(zip(downs, ups)):
            # Clept posts both at once, so this does not wait for A to handle the second.
            here = during(looks, down["at"], looks[puts[at + 1]][0] if len(puts) > at + 1 else watched + 1)
            after_v += here
            if one["flags"] & HELD != base:
                residue.append("V did not go up with what was held before")
            if not all(clean(look, base) for look in here):
                residue.append("a key counts as held after V went up")
        if not vs and in_a and not all(clean(look, base) for look in during(looks, sent[-1][4], watched + 1)):
            residue.append("a key counts as held although no V came")
        if not in_a:
            after_v = after_all
            if not all(clean(look) for look in [*after_all, *(looks[at - 1] for at in puts[1:])]):
                residue.append("a key counts as held before the next item or after the last")
    if not clean(looks[-1], base):
        residue.append("a key counts as held at the end")
    fault(any((look[3] | look[4]) & 0b111 for look in [*after_v, looks[-1]]), "V, Return or Enter counts as down after V went up")
    if arm == "control":
        # It always sent both like this. Without that the known fault would have another cause.
        fault(any(one["flags"] & HELD & ~base != CMD for one in ups), "the shipped V went up without exactly Cmd")
    if scene == "caps":
        told["caps"] = "a key counts as held at the end" not in residue and all(one["flags"] & CAPS for one in ups) if base else None
    told["residue"] = sorted(set(residue))
    # The one thing a normal start may do instead: no key at all, the first item on the clipboard, and perhaps a question in front.
    told["silent"] = scene == "batch" and not vs and not pastes and set(faults) <= {KEYBOARD, FRONT} and not residue and len(puts) == 1 and on == picks[0]
    return faults, did, told


def test_log(log, ended, test):
    """(how it ended, whether the log is that of exactly this one test)"""
    lines = log.splitlines()
    results = [line for line in lines if line.startswith("test result:")]
    names = [line for line in lines if re.match(r"test (?!result:)", line)]
    whole = "running 1 test" in lines and len(names) == 1 and names[0].startswith(f"test {test} ... ") and len(results) == 1
    good = whole and ended.split() == ["0", test] and results[0].startswith("test result: ok. 1 passed; 0 failed; 0 ignored;") and not re.search(r"FAILED|panicked at", log)
    bad = whole and ended.split() == ["101", test] and results[0].startswith("test result: FAILED. 0 passed; 1 failed; 0 ignored;") and log.count("panicked at") == 1
    return "passed" if good else "failed" if bad else "neither"


def program_of(text, arm, sha):
    """The hash of the app before and after, as the script saw it."""
    lines = [line.split(maxsplit=1) for line in text.splitlines()]
    need(len(lines) == 2 and lines[0] == lines[1] and len(lines[0]) == 2 and lines[0][0] == sha and lines[0][1].endswith(f"/paste/{arm}/Clept.app/Contents/MacOS/clept"),
         "not the program of this arm, or it changed")
    return lines[0][1]


def start_of(path, arm, sha, part, opened=False):
    """The rows of one start of Clept, each judged."""
    texts = {kind: Path(f"{path}.{kind}").read_text() for kind in ("jsonl", "log", "exit", "program")}
    program = program_of(texts["program"], arm, sha)
    need(test_log(texts["log"], texts["exit"], STUDY) == "passed", "the study did not end well")
    rows = [json.loads(line) for line in texts["jsonl"].splitlines()]
    need([row["scene"] for row in rows] == ["begin", *ROWS[part], "end"], f"not one whole start: {[row['scene'] for row in rows]}")
    about = rows[0]
    need((about["arm"], about["sha"], about["part"], about["launch_services"], about["program"]) == (arm, sha, part, opened, program), "the study had another program")
    rest, study = rows[1:-1], rows[1]["pids"][1]
    need(len({tuple(row["pids"]) for row in rest}) == 1, "Clept or a receiver was started again")
    ends = [row.get("watched", row["start"]) for row in rows]
    need(all(end < row["start"] for end, row in zip(ends, rows[1:])), "the scenes are not one after the other")
    for since, row in zip(ends, rows[1:]):
        came = between(row["between"], study, since)
    end = rows[-1]
    need(all(one["kind"].startswith("keyboard") for one in lines_of(end["a"]) + lines_of(end["b"])), "something came after the last scene")
    need([one & HELD for one in end["flags"]] == [0, 0], "a key counts as held after the study cleaned up")
    history, out = HISTORY[part], []
    for row in rest:
        out.append((row["scene"], *row_of(row, row["scene"], arm, history)))
        history = row["after"]
    # The real programs of the other part are closed by then, and a question of Clept can be in front.
    need(part != "batch" or out[0][3]["silent"] or end["had"] == [True, False] and not end["a"] + end["b"] and all(one["kind"] == "key" for one in came),
         "A did not keep the keyboard until the end")
    return rest, out


def judge(folder):
    """(the answer, why it is open, faults of the candidate, what to tell). The answer takes both parts, trial and checks. Each
    also has one of its own, so that a side check that could not be made does not hide what the trial showed."""
    folder = Path(folder)
    why, bad, told, stamps = [], [], [], []

    def attempt(where, act):
        try:
            return act()
        except Unfit as reason:
            why.append(f"{where}: {reason}")
        except (OSError, ValueError, KeyError, IndexError, TypeError, AttributeError) as reason:
            why.append(f"{where}: cannot be read, {reason!r}")

    def setting():
        builds, places = [], []
        for part in ("trial", "checks"):
            builds.append(json.loads((folder / part / "build.json").read_text()))
            place = json.loads((folder / part / "environment.json").read_text())
            need(place["permissions"]["post"] is True and place["permissions"]["accessibility"] is True, "the machine may not press keys")
            need(str(place["run_attempt"]) == "1" and place["system"].startswith("15."), "not the first attempt on macOS 15")
            need((folder / part / "tests.sha256").read_text().strip() == builds[-1]["tests"], "other tests than were built")
            places.append((place["run_id"], place["sha"]))
        need(builds[0] == builds[1] and places[0] == places[1], "the two parts are not of one run")
        build = builds[0]
        need((build["base"], build["patch"], build["study_patch"]) == (BASE, PATCH, STUDY_PATCH), "not built from this base and these patches")
        need(build["changed"].split() == CHANGED and build["study"].split() == [*CHANGED, "tests/paste/release.rs"], "the patches changed other files")
        need(re.fullmatch("[0-9a-f]{64}", build["candidate"]) and build["candidate"] != CONTROL, "the candidate is the shipped program")
        told.append(f"built again here, the shipped source gives {'the same program' if build['control_again'] == CONTROL else 'another program, so the two apps also differ by where they were built'}")
        return {"control": CONTROL, "candidate": build["candidate"]}

    shas = attempt("setting", setting)
    if not shas:
        return OPEN, why, bad, told
    starts = [(f"trial/{at:02}-{arm}", arm) for at, arm in enumerate(TRIAL, 1)] + [(f"checks/usual/{at}-{arm}", arm) for at, arm in enumerate(USUAL, 1)]
    normal = [(f"checks/normal/{arm}", arm) for arm in ("control", "candidate")]
    tests = [(f"checks/tests/{test}-{arm}", arm, test) for test in TESTS for arm in ("control", "candidate")]
    files = {f"{path}.{kind}" for path, _ in starts + normal for kind in ("jsonl", "log", "exit", "program")} | \
        {f"{path}.{kind}" for path, *_ in tests for kind in ("log", "exit", "program")} | \
        {f"{part}/{file}" for part in ("trial", "checks") for file in ("build.json", "environment.json", "tests.sha256", "done")}
    found = {str(path.relative_to(folder)) for path in folder.rglob("*") if path.is_symlink() or not path.is_dir()}
    why += [f"{file}: missing or too many" for file in sorted(found ^ files)]

    hits, caps = {"control": [], "candidate": []}, {"control": [], "candidate": []}
    for path, arm in starts:
        rows = attempt(path, lambda: start_of(folder / path, arm, shas[arm], "batch" if path.startswith("trial") else "usual"))
        for scene, faults, did, facts in rows[1] if rows else []:
            where = f"{path} {scene}"
            stamps += facts.pop("stamps")
            told.append(f"{where}: {did} {facts}" + "".join(f" FAULT: {one}" for one in faults))
            if "hit" in facts:
                hits[arm].append((facts["hit"], facts.get("kept")))
            if "caps" in facts:
                caps[arm].append(facts["caps"])
            # When Shift comes at once, Clept waits for it and may give up.
            wanted = {"held": ["waited"], "late-shift": ["complete", "gave up"]}.get(scene, ["complete"])
            if arm == "candidate":
                bad.extend(f"{where}: {one}" for one in [*faults, *facts["residue"], *([] if did in wanted else [f"{did}, {facts}"])])
            elif faults or did not in (["stopped"] if len(SCENES[scene][0]) == 3 else wanted):
                # The shipped build has to show the one fault, and to be right otherwise, or the test itself is wrong.
                why.append(f"{where}: the shipped build did something else than it should: {did} {faults} {facts}")

    results = {}
    for path, arm, test in tests:
        def one():
            program_of((folder / f"{path}.program").read_text(), arm, shas[arm])
            log = (folder / f"{path}.log").read_text()
            return test_log(log, (folder / f"{path}.exit").read_text(), test), 'waited too long for both texts in TextEdit' in log
        ended, there = attempt(path, one) or ("neither", False)
        told.append(f"{path}: {ended}{' where expected' if there else ''}")
        results[test, arm] = ended
        if ended == "neither":
            why.append(f"{path}: not a whole log of this one test")
        elif arm == "candidate" and ended == "failed":
            # When both fail, the test has another reason.
            (bad if test == TESTS[0] or results[test, "control"] == "passed" else why).append(f"{path}: failed")
        elif arm == "control" and test == TESTS[0] and not (ended == "failed" and there):
            why.append(f"{path}: the regression test does not fail on the shipped build where it should")
        elif arm == "control" and test == TESTS[1] and ended != "passed":
            why.append(f"{path}: the usual paste test fails on the shipped build")

    # What a normal start allows is up to the machine's permissions. Only one that whole and clean did nothing is no reason against it.
    launched = {}
    for path, arm in normal:
        rows = attempt(path, lambda: start_of(folder / path, arm, shas[arm], "batch", True))
        if not rows:
            launched[arm] = "not usable"
            continue
        _, faults, did, facts = rows[1][0]
        stamps += facts.pop("stamps")
        launched[arm] = f"pressed no key, its windows: {rows[0][0]['boxes']}" if facts["silent"] else did
        if not facts["silent"] and (did != {"control": "stopped", "candidate": "complete"}[arm] or faults or arm == "candidate" and facts["residue"]):
            launched[arm] += " with faults"
            (bad if arm == "candidate" else why).append(f"{path}: {did} {faults} {facts}")
    shown = launched == {"control": "stopped", "candidate": "complete"}
    told.append(f"NORMAL START: {'SHOWN' if shown else 'NOT SHOWN'} {launched}")

    def side(title, seen, nothing):
        """seen: whether it stayed, once for each time it was put to the test."""
        told.append(f"{title}: {f'LOST in {seen.count(False)} of {len(seen)}' if False in seen else f'SHOWN in {len(seen)}' if seen else f'NOT SHOWN, {nothing}'}")

    side("SHIFT PRESSED JUST BEFORE V STAYS", [kept for was, kept in hits["candidate"] if was], "none came just before a V")
    side("CAPS LOCK STAYS", [one for one in caps["candidate"] if one is not None], "macOS did not take a posted one")
    told.append(f"the same in the shipped build, for the record: Shift {[kept for was, kept in hits['control'] if was]}, Caps Lock {caps['control']}")
    if stamps:
        told.append(f"for the record, {len(stamps)} keys of the study: stamped {min(a for a, _ in stamps) / MS:.3f} to {max(a for a, _ in stamps) / MS:.3f} ms after the post began, "
                    f"and {min(b for _, b in stamps) / MS:.3f} to {max(b for _, b in stamps) / MS:.3f} ms before A had it")

    def of(part):
        mine = [any(one.startswith(f"{part}/") for one in some) for some in (why, bad)]
        return OPEN if mine[0] else FAILS if mine[1] else WORKS

    parts = {part: of(part) for part in ("trial", "checks")}
    told += [f"{part.upper()}: {answer}" for part, answer in parts.items()]
    if any(not one.startswith(("trial/", "checks/")) for one in why):
        return OPEN, why, bad, told
    return FAILS if FAILS in parts.values() else OPEN if OPEN in parts.values() else WORKS, why, bad, told


if __name__ == "__main__":
    answer, why, bad, told = judge(sys.argv[1])
    print(*told, *(f"CANDIDATE: {one}" for one in bad), *(f"NOT GOOD: {one}" for one in why), answer, sep="\n")
    sys.exit(answer != WORKS)
