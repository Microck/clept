"""Judges the paste study by rules that were fixed before the first run. plan.md has them in words.

judge.py pilot <evidence of the pilot>
judge.py study <evidence of the six machines> <evidence of the pilot> <evidence of the tests>
A machine is a folder with environment.json. Only a study that meets every rule ends with 0.
"""
import json
import math
import statistics
import sys
from collections import Counter
from pathlib import Path
from urllib.parse import unquote

MS = 10**6
MACHINES = ["1", "2", "3", "4", "5", "6"]
VALID = 5           # machines that must be usable, and gain
GAIN_MS = 20        # by which the median has to improve
SLACK_MS = 5        # by which another time may be worse
LOST_PART = 0.05    # of the shipped build's timed picks, above which a machine is of no use
POST_TO_PASTE_MS = 20
# FRONT + RELEASE + KEYBOARD in src/mac/clipboard.rs. Counted from the later of the release and the closed list.
GIVES_UP_MS = 500 + 1000 + 30
LOST = math.inf

# Milliseconds from pressing to letting go, or from the end of the list where the name says so.
AFTER_PRESS = {"return-0": 0, "return-80": 80, "return-120": 120, "enter-80": 80, "shift-80": 80, "shift-400": 400, "held": 1500}
AFTER_CLOSE = {"close+0": 0, "close+15": 15, "close+30": 30, "close+45": 45}
CELLS = [*(cell for cell in AFTER_PRESS if cell != "held"), *AFTER_CLOSE, "mouse"]
FASTER = ("return-80", "return-120", "enter-80", "shift-80")
SAME = ("return-0", "mouse")
KINDS = {"rich": ["rich"], "plain": ["plain"], "joined": ["one\ntwo"], "mixed": ["picture", "one", "files"]}
FAULTS = ("lost", "twice", "wrong content", "wrong program", "before release", "after a second", "stray key", "stray paste", "clipboard",
          "past its limits", "into Clept", "later-b", "stopped", "left", "left, made after the switch", "late shift", "later-a", "kinds", "finder")
# The candidate may have as many of these as the shipped build, and none of the others.
COMPARED = ("lost", "left", "past its limits")
# What the shipped build is expected to do wrong.
KNOWN = {"later-b", "stopped", "left", "left, made after the switch", "into Clept", "late shift"}
TESTS = [("control", "control", "a_picked_item_is_pasted"), ("candidate", "control", "a_picked_item_is_pasted")] + [
    ("candidate", "candidate", name) for name in (
        "a_picked_item_is_pasted", "quick_copies_after_an_image_stay_in_order", "search_after_a_pause_picks_the_filtered_row",
        "copies_are_kept_and_put_back", "a_history_in_memory_leaves_no_file",
        "saved_clips_prepare_a_hidden_picker_that_exits_when_unused", "the_prepared_picker_accepts_keys_on_first_open",
        "the_shortcut_reopens_after_the_hidden_window_exits", "losing_the_picker_during_recording_restores_the_shortcut")]


def expected(rounds, launch_services):
    """Every row that a block has to have, no more and no fewer."""
    if launch_services:
        return Counter({("begin", None): 1, ("clocks", None): 1, ("timing", "return-80"): 3, ("end", None): 1})
    rows = Counter({("timing", cell): rounds for cell in CELLS})
    rows.update({("timing", "held"): 1, ("begin", None): 1, ("clocks", None): 1, ("end", None): 1, ("finder", None): 1,
                 ("probe", None): 1, ("late-shift", None): 3, ("later-b", None): 3, ("stopped", None): 3, ("later-a", None): 1})
    rows.update({(scene, after): 1 for scene in ("reopened", "left") for after in (0, 10, 20)})
    rows.update({("kinds", cell): 1 for cell in KINDS})
    return rows


class Got:
    """What one receiver wrote during a scene."""

    def __init__(self, lines):
        self.commands, self.pastes, self.strays, self.leaks, self.clocks, self.keyboard = [], [], 0, 0, [], []
        self.shift = []
        started, self.unpaired, self.untimed = [], 0, 0
        for line in lines:
            time, kind, *words = line.split(" ")
            time = int(time)
            if kind == "keyboard":
                self.keyboard.append((time, words[0] == "on"))
            elif kind == "typed":
                self.strays += 1
            elif kind == "paste":
                # The rule is about when `paste:` began. The receiver of the first two runs only wrote the time after it
                # had asked the clipboard.
                entered = [int(word[8:]) for word in words if word.startswith("entered=")]
                self.untimed += not entered
                self.unpaired += len(started)
                started = [(entered[0] if entered else time, time)]
            elif kind == "pasted":
                has, *facts = words
                about = dict(fact.split("=", 1) for fact in facts)
                # Each end needs its own start right before it. The time of the end is no substitute.
                entered, noted = started.pop() if started else (None, None)
                if entered is None or not entered <= noted <= time:
                    self.unpaired += 1
                    entered = noted = time
                self.pastes.append({"time": entered, "noted": noted, "has": has, "kept": about["kept"] == "1",
                                    "bold": about["bold"] == "1", "width": int(about["width"]),
                                    "files": unquote(about["files"]), "text": unquote(about["text"])})
            elif kind == "key" and words[0] == "flags" and int(words[1]) in (56, 60):
                self.shift.append((int(words[3]), bool(int(words[2], 16) & 1 << 17)))
            elif kind == "key" and words[0] == "down":
                key, flags, posted = int(words[1]), int(words[2], 16), int(words[3])
                if key == 9 and flags & 1 << 20:
                    self.commands.append((posted, time))
                elif key == 9:
                    self.leaks += 1
                elif key in (36, 76):
                    self.strays += 1
                elif key == 105:
                    self.clocks.append((posted, time))
        self.unpaired += len(started)
        # A Cmd+V without a paste, or a paste without a Cmd+V.
        self.strays += self.unpaired + abs(len(self.commands) - len(self.pastes))
        self.lags = [(paste["time"] - posted) / MS for (posted, _), paste in zip(self.commands, self.pastes)]
        self.noted = [(paste["noted"] - posted) / MS for (posted, _), paste in zip(self.commands, self.pastes)]
        self.any = bool(self.commands or self.pastes)

    def names(self):
        return [name(paste) for paste in self.pastes]


def name(paste):
    """What was pasted, or a description of what should not be."""
    has, text = paste["has"], paste["text"]
    if paste["files"]:
        return "files" if paste["files"] == "first.txt/second.txt" and text else f"files {paste['files']} {text!r}"
    if "p" in has:
        size = {2: "picture", 1600: "photo"}.get(paste["width"])
        return size if size and text == "\ufffc" else f"picture {paste['width']} {text!r}"
    if text == "rich":
        if paste["bold"] and "h" in has and "r" in has:
            return "rich"
        return "plain" if not paste["bold"] and not set("hr") & set(has) else f"half rich {has}"
    return text


def had_keyboard(got, had, time):
    """Whether this receiver had the keyboard then, by its own word."""
    return next((on for at, on in reversed(got.keyboard) if at <= time), had)


def look(row, faults, problems, proofs):
    """Adds the faults, the reasons why the row proves nothing, and what it proves. Faults come first, so
    that they stay when the rest of the row cannot be read."""
    scene = row["scene"]
    a, b = Got(row["a"]), Got(row["b"])
    if a.unpaired or b.unpaired:
        problems.append("a paste without its beginning or its end")
    # What came after the row before was written and before this scene began. Nothing may.
    for lines in row.get("between", ()):
        got = Got(lines)
        faults += ["stray paste"] * max(len(got.commands), len(got.pastes)) + ["stray key"] * got.strays
    if scene in ("begin", "end", "clocks", "aborted"):
        # An aborted scene can have pasted into A. That is shown, and B may never get anything.
        for got in (b,) if scene == "aborted" else (a, b):
            faults += ["stray paste"] * max(len(got.commands), len(got.pastes))
        faults += ["stray key"] * (a.strays + b.strays)
    if scene == "aborted":
        about = {name: row.get(name) for name in ("flags", "menu", "picker", "children", "windows")}
        problems.append(f"the run broke off: {about}. A had {a.names()}, B had {b.names()}")
        return
    if scene in ("begin", "end"):
        return

    def early(time):
        """The post, the arrival and the paste must each come after it, whoever got them."""
        return any(min(times) < time for got in (a, b) for times in got.commands) or any(p["time"] < time for got in (a, b) for p in got.pastes)

    def exactly_one(want):
        got = a.names()
        faults.extend(["lost"] * (not got) + ["twice"] * (len(got) > 1) + ["wrong content"] * any(one != want for one in got))

    if scene == "probe":
        # The state of the keyboard only informs. The paste itself has to be right as anywhere else.
        exactly_one(row["first"])
        faults += ["wrong program"] * b.any + ["stray key"] * (a.strays + b.strays) + ["before release"] * early(row["up"])
        faults += ["clipboard"] * (row["clipboard"] != row["first"])
        return
    if row["had"] != ([False, False] if scene == "finder" else [True, False]):
        problems.append("the wrong program had the keyboard at the start")
    if scene == "clocks":
        posts = row["posts"]
        if len(posts) != 20 or len(a.clocks) != 20 or any(
                not before - MS <= made <= after + MS or not made <= arrived <= after + 100 * MS
                for (before, after), (made, arrived) in zip(posts, a.clocks)):
            problems.append("the time in a key event is not of the study's clock")
        return

    def in_order(*names):
        times = [row[one] for one in names]
        if None in times:
            problems.append(f"{scene}: no {names[times.index(None)]}")
            return False
        if times != sorted(times):
            problems.append(f"{scene}: not in the order {', '.join(names)}")
            return False
        return True

    def within(what, start, end, ms):
        if end - start > ms * MS:
            problems.append(f"{scene}: {what} took {(end - start) / MS:.0f} ms, over {ms}")

    def b_came():
        """The click really moved the keyboard, by the other program's own word, and nothing took it away for good."""
        if row["moved"] is None:
            return
        if not any(on and row["clicked"] <= time <= row["moved"] for time, on in b.keyboard) or not b.keyboard[-1][1]:
            problems.append(f"{scene}: the other program did not get and keep the keyboard")

    faults += ["stray key"] * (a.strays + b.strays)
    if a.leaks or b.leaks:
        problems.append("the shortcut reached a receiver")
    if not all(paste["kept"] for got in (a, b) for paste in got.pastes):
        problems.append("a receiver lost text it had")
    if any(lag < 0 for got in (a, b) for lag in got.lags):
        problems.append("a paste came before its Cmd+V")
    if b.any:
        faults.append(scene if scene in ("later-b", "stopped", "left") else "wrong program")
    if scene == "left":
        # Made when B already had the keyboard. The rest of "left" was on its way when the user clicked.
        faults += ["left, made after the switch"] * sum(had_keyboard(b, row["had"][1], posted) for posted, _ in b.commands)

    if scene in ("timing", "left", "late-shift"):
        # Not a speed. By Clept's own limits it gives up before this, so a later one can surprise the user.
        late = max(row["up"], row["gone"]) + GIVES_UP_MS * MS
        faults += ["past its limits"] * any(posted > late for got in (a, b) for posted, _ in got.commands)

    if scene == "timing":
        cell = row["cell"]
        clipboard = row["expect"]
        if not row["held"]:
            problems.append("a key was not down when it was to be let go")
        in_order("start", "down", "gone")
        if cell == "mouse":
            aim = row["down"]
        elif cell in AFTER_PRESS:
            aim = row["down"] + AFTER_PRESS[cell] * MS
        else:
            aim = row["gone"] + AFTER_CLOSE[cell] * MS
        if row["up"] < aim:
            problems.append("a key was let go too early")
        if cell == "held":
            faults += ["after a second"] * a.any
        else:
            exactly_one(row["expect"])
            faults += ["before release"] * early(row["up"])
    elif scene in ("later-b", "later-a"):
        clipboard = "one"
        got = a.names()
        # Of these two it is known what they have to be, whatever else went wrong.
        faults += ["lost"] * (not got) + ["wrong content"] * (got[:1] not in ([], ["picture"]))
        faults += ["twice"] * (len(got) + len(b.names()) > 2 or got[:2] == ["picture", "picture"])
        faults += ["wrong content"] * any(one != "one" for one in b.names())
        if "up" in row:
            faults += ["before release"] * early(row["up"])
        if not a.pastes or got[0] != "picture":
            problems.append(f"{scene}: the first item was not the picture")
        elif "clicked" in row:
            first = a.pastes[0]["time"]
            order = ("clicked", "moved", "shortcut", "opened", "closed") if scene == "later-b" else ("clicked", "shortcut", "opened", "closed")
            if first > row["clicked"]:
                problems.append(f"{scene}: the first item came after the click")
            if in_order(*order):
                # Between the items lie 500 ms, and Clept waits 500 ms more for the program to be in front.
                within("until the list opened again", first, row["opened"], 450)
                within("until it closed again", first, row["closed"], 900)
        if scene == "later-b":
            b_came()
            faults += ["wrong content"] * (len(got) > 1)
            # The known fault needs the list to have opened over B. Anything that B gets before is another one.
            if any(min(times) < (row.get("opened") or math.inf) for times in b.commands) or any(p["time"] < (row.get("opened") or math.inf) for p in b.pastes):
                faults.append("wrong program")
            elif b.names() == ["one"] and not problems:
                proofs.append("later-b")
        else:
            faults += ["later-a"] * (got != ["picture", "one"] or a.commands[-1][0] < (row["opened"] or 0))
    elif scene == "stopped":
        clipboard = "photo"
        if not row["state"].startswith("T"):
            problems.append("stopped: the menu process was not stopped")
        if in_order("gone", "clicked", "moved", "shortcut", "resumed", "opened", "closed"):
            within("from going on until the list closed", row["resumed"], row["closed"], 500)
        b_came()
        if any(min(times) < row["resumed"] for times in b.commands):
            faults.append("wrong program")
        faults += ["stopped"] * a.any + ["twice"] * (len(a.names() + b.names()) > 1)
        faults += ["wrong content"] * any(one != "photo" for one in a.names() + b.names())
        if b.names() == ["photo"] and not problems and b.pastes[0]["time"] > row["resumed"]:
            proofs.append("stopped")
    elif scene in ("reopened", "left", "late-shift"):
        step, after = {"reopened": ("shortcut", row.get("after")), "left": ("clicked", row.get("after")),
                       "late-shift": ("shift_down", 5)}[scene]
        in_order("up", "gone")
        if row[step] < row["gone"] + after * MS:
            problems.append(f"{scene}: too early")
        within(f"until {step}", row["gone"] + after * MS, row[step], 10)
        faults += ["before release"] * early(row["up"])
        clipboard = row["first"]
        if scene == "late-shift":
            exactly_one(row["first"])
            # By macOS itself where the study asked it, else by the events that A received.
            seen = any(on and time < row["shift_up"] for time, on in a.shift) and any(not on for _, on in a.shift)
            if not row.get("held", seen):
                problems.append("late-shift: Shift was not really down")
            if in_order("shift_down", "shift_up") and a.commands:
                posted = a.commands[0][0]
                proofs += ["late shift reached"] * (posted > row["shift_down"])
                faults += ["late shift"] * (row["shift_down"] <= posted < row["shift_up"])
        elif scene == "left":
            in_order("clicked", "moved")
            b_came()
            got = a.names() + b.names()
            faults += ["twice"] * (len(got) > 1) + ["wrong content"] * any(one != row["first"] for one in got)
        else:
            clipboard = row["second"]
            in_order("shortcut", "opened", "picked")
            before = [name(paste) for paste in a.pastes if paste["time"] < row["picked"]]
            later = [name(paste) for paste in a.pastes if paste["time"] >= row["picked"]]
            faults += ["into Clept"] * (row["second"] == row["first"])
            faults += ["twice"] * (len(before) > 1 or len(later) > 1) + ["lost"] * (not later)
            faults += ["wrong content"] * (any(one != row["first"] for one in before) or any(one != row["second"] for one in later))
    elif scene == "kinds":
        want = KINDS[row["cell"]]
        clipboard = {"plain": "rich"}.get(want[-1], want[-1])
        faults += ["kinds"] * (a.names() != want) + ["twice"] * (len(a.pastes) > len(want))
        if "picked" in row:
            faults += ["before release"] * early(row["picked"])
    elif scene == "finder":
        clipboard = "files"
        faults += ["finder"] * (row["files"] != [["first.txt", "first"], ["second.txt", "second"]]) + ["wrong program"] * a.any
    else:
        raise ValueError(f"unknown scene {scene}")
    faults += ["clipboard"] * (row["clipboard"] != clipboard)


class Block:
    """One start of one build."""

    def __init__(self, path, arm, rounds, launch_services=False):
        self.problems, self.faults, self.proofs, self.rows, self.sha = [], Counter(), Counter(), [], None
        self.where, self.strays = [], []
        # Also when only the name of the file or only the block itself says so.
        self.candidate = "candidate" in (arm, path.stem.split("-")[-1])
        if not path.is_file():
            self.problems.append(f"{path.name} is missing")
            return
        for number, line in enumerate(path.read_text().splitlines(), 1):
            faults, problems, proofs = [], [], []
            try:
                row = json.loads(line)
            except ValueError as why:
                self.problems.append(f"{path.name}:{number} cannot be read: {why!r}")
                continue
            try:
                look(row, faults, problems, proofs)
                self.rows.append(row)
                self.strays += [f"{path.name}:{number} {one}" for one in into_b(row)]
            except (ValueError, KeyError, IndexError, TypeError, AttributeError) as why:
                problems.append(f"cannot be read: {why!r}")
                proofs = []
            scene = f"{row.get('scene')} {row.get('cell', row.get('after', ''))}" if isinstance(row, dict) else ""
            self.faults.update(faults)
            self.where += [f"{path.name}:{number} {scene}: {fault}" for fault in faults]
            self.problems += [f"{path.name}:{number} {why}" for why in problems]
            self.proofs.update(proofs)
        have = Counter((row["scene"], row.get("cell", row.get("after"))) for row in self.rows)
        want = expected(rounds, launch_services)
        for key in sorted(have.keys() | want.keys(), key=str):
            if have[key] != want[key]:
                self.problems.append(f"{path.name} has {have[key]} rows of {key}, not {want[key]}")
        scenes = [row["scene"] for row in self.rows]
        starts = [row["start"] for row in self.rows]
        if scenes[:1] != ["begin"] or scenes[-1:] != ["end"] or starts != sorted(starts):
            self.problems.append(f"{path.name} is not one whole run")
        if scenes[:1] == ["begin"]:
            about = self.rows[0]
            self.sha = about["sha"]
            self.candidate |= about["arm"] == "candidate" or "/candidate/" in about["program"]
            if (about["arm"], about["rounds"], about["launch_services"]) != (arm, rounds, launch_services) or f"/{arm}/Clept.app/" not in about["program"]:
                self.problems.append(f"{path.name} ran something else than it says")


def left_held(blocks):
    """How often macOS still counted Cmd as held after a scene in which A got a paste. Only informs."""
    rows = [row for block in blocks for row in block.rows if "flags" in row and Got(row["a"]).pastes]
    held = [row for row in rows if any(flags & 1 << 20 for flags in row["flags"])]
    print(f"    Cmd still counted as held at the end of {len(held)} of {len(rows)} scenes with a paste")
    for row in (row for block in blocks for row in block.rows if row["scene"] == "probe"):
        said = {name: [hex(one) for one in row[name]] for name in ("after_paste", "after_shortcut", "after_cmd_up")}
        print(f"    shortcut after a paste: {'opened' if row['without'] else 'DID NOT OPEN'}, after Cmd up:"
              f" {'opened' if row['with'] else 'DID NOT OPEN'}; flags {said}")


def into_b(row):
    """For each thing that B got: when it was made, when it arrived and when B had the keyboard."""
    if row["scene"] in ("begin", "end", "clocks"):
        return
    b, zero = Got(row["b"]), row.get("clicked") or row["start"]
    since = "the click" if row.get("clicked") else "the start"
    turns = ", ".join(f"{'on' if on else 'off'} {(time - zero) / MS:.1f}" for time, on in b.keyboard) or "nothing"
    for at in range(max(len(b.commands), len(b.pastes))):
        made, came = b.commands[at] if at < len(b.commands) else (None, None)
        paste = b.pastes[at] if at < len(b.pastes) else None
        times = [("made", made), ("arrived", came), ("pasted", paste and paste["time"])]
        yield (f"{row['scene']} {row.get('after', row.get('cell', ''))}: {name(paste) if paste else 'no paste'!r}, ms from {since}: "
               + ", ".join(f"{what} {'-' if time is None else format((time - zero) / MS, '.1f')}" for what, time in times)
               + f"; B's keyboard: {turns}")


def lateness(row):
    """Milliseconds from letting go to the right paste. A lost or wrong one counts as endless."""
    got = Got(row["a"])
    return (got.pastes[0]["time"] - row["up"]) / MS if got.names()[:1] == [row["expect"]] else LOST


def timed(blocks, cells):
    return [row for block in blocks for row in block.rows if row["scene"] == "timing" and row["cell"] in cells]


def p90(values):
    """The smallest value that at least 90 of 100 do not exceed."""
    return sorted(values)[math.ceil(0.9 * len(values)) - 1]


def table(blocks):
    for cell in CELLS:
        rows = timed(blocks, (cell,))
        if not rows:
            continue
        late = [lateness(row) for row in rows]
        closed = [value + (row["up"] - row["gone"]) / MS for value, row in zip(late, rows)]
        print(f"    {cell:<11} n {len(late):>3}  release to paste: median {statistics.median(late):6.1f}  p90 {p90(late):6.1f}"
              f"  max {max(late):6.1f}   list gone to paste: median {statistics.median(closed):6.1f} ms")


def show(title, lines):
    if lines:
        print(f"  {title}:", *(f"\n    {line}" for line in lines), sep="")


def machine(folder, order, rounds):
    """The blocks by build, and reasons why the machine is of no use."""
    names = [f"{at}-{arm}.jsonl" for at, arm in enumerate(order, 1)]
    blocks = {arm: [] for arm in dict.fromkeys(order)}
    problems = []
    for at, arm in enumerate(order, 1):
        blocks[arm].append(Block(folder / f"{at}-{arm}.jsonl", arm, rounds))
    extra = [path for path in sorted(folder.glob("*.jsonl")) if path.name not in names]
    if extra:
        problems.append(f"the blocks are not {', '.join(names)}")
    # They prove nothing, but what went wrong in them still did.
    extra = [Block(path, path.stem.split("-")[-1], rounds) for path in extra]
    if not (folder / "done").exists():
        problems.append("the run did not reach its end")
    built = {line.split()[0] for line in (folder / "programs.sha256").read_text().splitlines()} if (folder / "programs.sha256").exists() else set()
    shas = {arm: {block.sha for block in own} for arm, own in blocks.items()}
    if any(len(one) != 1 or None in one for one in shas.values()) or not set().union(*shas.values()) <= built or len(built) != 2 \
            or len(set().union(*shas.values())) != len(shas):
        problems.append("the programs are not the two that were built")
    problems += [why for own in blocks.values() for block in own for why in block.problems]
    return blocks, problems, shas, extra


def launched(folder, arm, shas):
    """The block, and whether a build pastes when Launch Services starts it: True, False, "nothing" when not one
    paste or Cmd+V came, as where macOS does not allow it, or None when the check itself failed."""
    block = Block(folder / "launch-services" / f"{arm}.jsonl", arm, 1, True)
    if block.sha not in shas[arm]:
        block.problems.append("not the program of the blocks")
    show(f"Launch Services, {arm}, faults", block.where)
    show(f"Launch Services, {arm}, faults of the check", block.problems)
    show(f"Launch Services, {arm}, into B", block.strays)
    if block.problems:
        return block, None
    nothing = not any(Got(row[who]).any for row in block.rows for who in "ab")
    return block, "nothing" if nothing else not block.faults


def find(folder):
    paths = [*Path(folder).rglob("environment.json"), *Path(folder).rglob("*.jsonl")]
    return sorted({path.parent for path in paths if path.parent.name != "launch-services"}, key=lambda path: path.name)


def pilot(folder):
    """(ready, whether the shipped build pastes when Launch Services starts it)."""
    found = find(folder)
    if [path.name for path in found] != ["0"]:
        print("PILOT NOT READY: expected the folder of machine 0 only")
        return False, None
    blocks, problems, shas, _ = machine(found[0], ["control"], 3)
    block, = blocks["control"]
    print("Pilot, shipped build only")
    table([block])
    left_held([block])
    show("faults", block.where)
    show("into B", block.strays)
    show("faults of the check", problems)
    lags = [lag for row in timed([block], CELLS) for lag in Got(row["a"]).lags]
    noted = [lag for row in timed([block], CELLS) for lag in Got(row["a"]).noted]
    # Only informs. A run that failed by the old measure stays failed.
    print(f"  from Cmd+V to paste:, first {lags[:1]}, worst {max(lags, default=LOST):.1f} ms. As the first two runs measured it: first {noted[:1]},"
          f" worst {max(noted, default=LOST):.1f} ms, {sum(lag > POST_TO_PASTE_MS for lag in noted)} over {POST_TO_PASTE_MS}")
    bad = {fault: count for fault, count in block.faults.items() if fault not in KNOWN}
    untimed = sum(Got(row[who]).untimed for row in block.rows for who in "ab")
    ready = {
        "every paste has the time at which paste: began": not untimed,
        "every row is there and proves something": not problems,
        "nothing went wrong but what is known": not bad,
        f"every Cmd+V became a paste in 0 to {POST_TO_PASTE_MS} ms (max {max(lags, default=LOST):.1f})":
            len(lags) == 3 * len(CELLS) and 0 <= min(lags) and max(lags) <= POST_TO_PASTE_MS,
        "the shipped build fails later-b": block.proofs["later-b"] > 0,
    }
    for what, passed in ready.items():
        print("yes" if passed else "NO ", what)
    for what in ("stopped", "late shift"):
        print("yes" if block.faults[what] else "no ", f"the shipped build fails {what} (only informs)")
    normal = launched(found[0], "control", shas)[1]
    print({True: "yes", False: "NO ", "nothing": "no, not one Cmd+V came:", None: "?  "}[normal], "the shipped build pastes when Launch Services starts it (decides whether the study asks for it)")
    print("PILOT", "READY" if all(ready.values()) else "NOT READY: mend the check, change no limit")
    return all(ready.values()), normal is True


def tests(folder):
    """True, False when the candidate failed, or None when the tests prove nothing."""
    files = list(Path(folder).rglob("tests.txt"))
    rows = [tuple(line.split()) for line in files[0].read_text().splitlines()] if len(files) == 1 else []
    ended = {row[:3]: row[3] for row in rows if len(row) == 4}
    print("\nTests of the repository")
    for key in TESTS:
        print(f"  {' '.join(key)}: {ended.get(key, 'MISSING')}")
    if len(rows) != len(TESTS) or set(ended) != set(TESTS) or not set(ended.values()) <= {"passed", "failed"}:
        return None
    mine = [key for key in TESTS if key[1] == "candidate" and ended[key] == "failed"]
    # The one test that both builds take tells a fault of the check from one of the candidate.
    if mine == [TESTS[2]] and ended[TESTS[1]] == "failed":
        return None
    return not mine


def study(folder, pilot_folder, tests_folder):
    ready, normal = pilot(pilot_folder)
    faster, slower, usable, launches = 0, [], 0, Counter()
    total = {arm: Counter() for arm in ("control", "candidate")}
    proofs = {arm: Counter() for arm in total}
    shas = set()
    found = find(folder)
    for one in found:
        order = ["control", "candidate", "candidate", "control"]
        if one.name in MACHINES and int(one.name) % 2:
            order = ["candidate", "control", "control", "candidate"]
        blocks, problems, own, extra = machine(one, order, 8)
        if any("between" not in row for own_blocks in blocks.values() for block in own_blocks for row in block.rows):
            problems.append("what came between the scenes was not written down")
        picks = timed(blocks["control"], CELLS)
        if sum(lateness(row) == LOST for row in picks) > LOST_PART * len(picks):
            problems.append(f"the shipped build lost more than {LOST_PART:.0%} of its pastes")
        print(f"\nMachine {one.name}: {'NOT USABLE' if problems else 'usable'}")
        show("faults of the check", problems)
        for arm in total:
            print(f"  {arm}")
            table(blocks[arm])
            left_held(blocks[arm])
            show("faults", [line for block in blocks[arm] for line in block.where])
            show("into B", [line for block in blocks[arm] for line in block.strays])
            for block in blocks[arm]:
                if not problems:
                    proofs[arm].update(block.proofs)
        show("faults of blocks that should not be there", [line for block in extra for line in block.where])
        normal_blocks, with_launch = zip(*(launched(one, arm, own) for arm in total))
        launches[{(True, True): "both", (True, False): "candidate failed", (True, "nothing"): "candidate failed"}
                 .get(with_launch, "not compared")] += 1
        # All that was seen counts, also from a machine that is of no use for the times.
        for block in [*(block for own_blocks in blocks.values() for block in own_blocks), *extra]:
            total["candidate" if block.candidate else "control"].update(block.faults)
        for block in normal_blocks:
            # Whether nothing came is compared above, machine by machine. Anything wrong that did come counts.
            total["candidate" if block.candidate else "control"].update(
                {fault: count for fault, count in block.faults.items() if fault != "lost"})
        if problems:
            continue
        usable += 1
        shas.add(tuple(min(own[arm]) for arm in total))
        old, new = ([lateness(row) for row in timed(blocks[arm], FASTER)] for arm in total)
        gain = statistics.median(old) - statistics.median(new)
        faster += gain >= GAIN_MS
        print(f"  held keys: the median improves by {gain:.1f} ms, p90 from {p90(old):.1f} to {p90(new):.1f} ms")
        if not p90(new) <= p90(old) + SLACK_MS:
            slower.append(f"machine {one.name} p90 of held keys")
        for cell in SAME:
            old, new = (statistics.median(lateness(row) for row in timed(blocks[arm], (cell,))) for arm in total)
            if not new <= old + SLACK_MS:
                slower.append(f"machine {one.name} {cell}")

    old, new = total["control"], total["candidate"]
    print("\nFaults on all machines, also those of no use")
    for fault in FAULTS:
        print(f"  {fault:<15} control {old[fault]:>3}   candidate {new[fault]:>3}")
    tested = tests(tests_folder)
    print()

    broken = [fault for fault in FAULTS if new[fault] > (old[fault] if fault in COMPARED else 0)]
    if launches["candidate failed"]:
        broken.append("Launch Services")
    if tested is False:
        broken.append("the repository's tests")
    lacking = []
    if not ready:
        lacking.append("a pilot that was ready")
    if [one.name for one in found] != MACHINES:
        lacking.append(f"machines {', '.join(MACHINES)} once each")
    if usable < VALID:
        lacking.append(f"{VALID} usable machines, not {usable}")
    if len(shas) > 1:
        lacking.append("the same two programs on every machine")
    if tested is None:
        lacking.append("the repository's tests")
    if normal and launches["both"] < VALID:
        lacking.append(f"{VALID} comparisons with Launch Services, not {launches['both']}")
    if broken:
        print("REJECT: the candidate failed", ", ".join(broken))
        if lacking:
            print("Also missing:", "; ".join(lacking))
        return False
    if lacking:
        print("INCONCLUSIVE, missing:", "; ".join(lacking))
        return False
    recipient = proofs["control"]["later-b"] > 0
    print("RECIPIENT:", "SUPPORTED" if recipient else "NOT PROVEN, as the shipped build did not fail either")
    print("RECIPIENT after a stop:", "SUPPORTED" if proofs["control"]["stopped"] else "NOT PROVEN, as the shipped build did not fail either")
    shift = old["late shift"] and proofs["candidate"]["late shift reached"]
    print("LATE SHIFT:", "SUPPORTED" if shift else "NOT PROVEN, as the order was not reached or the shipped build did not fail either")
    print("LAUNCH SERVICES:", "SUPPORTED" if normal else "NOT TESTED, as the shipped build could not paste that way")
    in_time = faster >= VALID and not slower
    print("TIME:", "SUPPORTED" if in_time else "NOT SUPPORTED", f"- {faster} of {usable} machines gained {GAIN_MS} ms or more;",
          "worse: " + (", ".join(slower) or "none"))
    return recipient and in_time


if __name__ == "__main__":
    if sys.argv[1] == "pilot":
        sys.exit(not pilot(sys.argv[2])[0])
    sys.exit(not study(*sys.argv[2:5]))
