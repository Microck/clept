"""Judges the log of observer.py. contract.md has the rules, and this names the one that was broken.

    judge.py --control LOG                                    does the shipped build have the fault?
    judge.py CONTROL CANDIDATE PACKAGE CLEPT CLEPT-WINDOW     is it gone? The last three are SHA-256

Exits with 0 for yes, 1 when the candidate is wrong, and 2 when there is no answer.
"""
import hashlib, json, os, re, sys

ROUNDS = ["held"] * 2 + ["back"] * 2 + ["long"] * 2 + ["away"] * 5
SHIPPED = {"held": "A", "back": "A", "long": None, "away": "B"}
REPAIRED = {**SHIPPED, "away": None}
CONTROL = {
    "package": "436cdb75b69a00b580b65be476102b8527af64737ffac6f2cbd1f8a008ee2af9",
    "clept": "c1b4a94509c807d0565b71345ae65e717ce975c9845af021c940f1d9e0ff0af0",
    "window": "f6123fb2ac1f2259178c515648c95232b7faccb27a09b0eb7488363e81f86f3a",
}
# Ctrl down, V down, V up, Ctrl up, with the modifiers that were down before each.
PASTE = [("KeyPress", 37, 0), ("KeyPress", 55, 4), ("KeyRelease", 55, 4), ("KeyRelease", 37, 4)]


class NoAnswer(Exception):
    pass


# ---- rows ---------------------------------------------------------------------------

def number(value):
    """As X11 has them, in 32 bits."""
    return type(value) is int and 0 <= value < 2**32


def text(value):
    return type(value) is str


def one_of(*values):
    return lambda value: any(type(value) is type(wanted) and value == wanted for wanted in values)


def sha(value):
    return text(value) and re.fullmatch("[0-9a-f]{64}", value) is not None


def place(value):
    """One of the observer's windows, or the number of another one."""
    return value in ("A", "B", "M") if text(value) else number(value)


def program(value):
    return type(value) is list and len(value) == 2 and number(value[0]) and sha(value[1])


def programs(value):
    return type(value) is list and len(value) > 0 and all(map(program, value))


def held_name(value):
    return text(value) and re.fullmatch(r"HELD_[0-9]+_[A-Z0-9_]+", value) is not None


OURS, CLIPBOARD = one_of("M"), one_of("CLIPBOARD")
KEY = {"window": one_of("A", "B"), "code": number, "state": number, "time": number, "sent": one_of(False)}
FOCUS = {"window": one_of("A", "B"), "mode": one_of(0, 1, 2, 3), "detail": one_of(*range(8))}
EVENTS = {
    "KeyPress": KEY, "KeyRelease": KEY, "FocusIn": FOCUS, "FocusOut": FOCUS, "Mapping": {},
    "Property": {"window": one_of("M", "root"), "name": text, "state": one_of(0, 1), "time": number},
    "Selection": {"window": OURS, "name": held_name, "selection": CLIPBOARD, "target": one_of("TIMESTAMP", "UTF8_STRING"),
                  "time": one_of(0), "sent": one_of(True)},
    "Request": {"owner": OURS, "selection": CLIPBOARD, "target": one_of("TARGETS", "UTF8_STRING")},
    "Clear": {"window": OURS, "selection": CLIPBOARD, "time": number},
    "Owner": {"window": OURS, "selection": CLIPBOARD, "owner": place, "time": number, "since": number},
}
ROWS = {
    "start": {"run": lambda value: text(value) and re.fullmatch("[0-9]+", value) is not None, "attempt": one_of("1"),
              "commit": lambda value: text(value) and re.fullmatch("[0-9a-f]{40}", value) is not None,
              "pid": number, "observer": sha, "package": sha, "clept": sha, "window": sha},
    "round": {"round": number, "kind": one_of(*SHIPPED), "clept": program, "windows": programs},
    "snapshot": {"name": held_name, "focus": place, "active": place, "keys": lambda value: type(value) is list and all(map(number, value)),
                 "owner": place, "pid": number},
    "answer": {"name": held_name, "value": number},
    "text": {"put": text, "got": text},
    "void": {"why": text},
    "end": {"alive": one_of(True), "clept": program, "windows": programs},
    "quit": {"asked": one_of(0), "clept": one_of(0)},
    "exit": {"check": one_of(0), "observer": one_of(0)},
}


def load(path):
    with open(path, encoding="utf-8", newline="") as file:
        lines = file.read().split("\n")
    if lines.pop() != "":
        raise NoAnswer("the log does not end with a whole line")
    rows = []
    for at, line in enumerate(lines):
        try:
            row = json.loads(line)
            # One way to write each row, so no doubled names, spaces or other forms of a number.
            same = type(row) is dict and json.dumps(row, separators=(",", ":")) == line
        except (ValueError, RecursionError):
            same = False
        if not same:
            raise NoAnswer(f"line {at + 1} is not a row")
        kind, event = row.get("row"), row.get("type")
        shapes, key = (EVENTS, event) if kind == "event" else (ROWS, kind)
        shape = shapes.get(key) if text(key) else None
        names = ["row", "n"] + (["type"] if kind == "event" else [])
        if shape is None or list(row) != names + list(shape) or type(row["n"]) is not int or row["n"] != at:
            raise NoAnswer(f"line {at + 1} is not a row that the observer writes there")
        for name, right in shape.items():
            if not right(row[name]):
                raise NoAnswer(f"line {at + 1} has a wrong {name}")
        if event == "Property" and not (held_name(row["name"]) and row["state"] == 0 if row["window"] == "M"
                                        else row["name"] in ("_NET_ACTIVE_WINDOW", "_NET_CLIENT_LIST")):
            raise NoAnswer(f"line {at + 1} has a wrong property")
        rows.append(row)
    return rows


# ---- what holds in the whole log -----------------------------------------------------

def is_key(row):
    return row.get("type") in ("KeyPress", "KeyRelease")


def is_focus(row):
    """Not those of a grab, and not those that only tell where the pointer is."""
    return row.get("type") in ("FocusIn", "FocusOut") and row["mode"] in (0, 3) and row["detail"] < 5


def possible(rows):
    """No server sends anything else, whatever Clept does. So a log without it was damaged, or has a hole."""
    now, front, owner, cleared = 0, None, None, None
    for row in rows:
        where = f"line {row['n'] + 1}"
        if row["row"] != "event":
            continue
        kind = row["type"]
        # The server takes the time of each from one clock when it sends it. That of Clear is the one that the
        # new owner gave, and the time of an answer is that of the question, so 0.
        if "time" in row and kind not in ("Clear", "Selection"):
            if row["time"] < now:
                raise NoAnswer(f"{where}: the server's time went back")
            now = row["time"]
        # Both belong to one request (selection.c:183 and :221), so nothing comes between.
        if cleared is not None and (kind != "Owner" or row["owner"] == "M" or row["since"] != cleared):
            raise NoAnswer(f"{where}: XFixes does not follow SelectionClear")
        # Only the owner before is told, so only the hidden window's loss is heard here, and always.
        if kind == "Clear" and owner != "M":
            raise NoAnswer(f"{where}: SelectionClear without having the clipboard")
        if kind == "Owner" and row["owner"] != "M" and owner == "M" and cleared is None:
            raise NoAnswer(f"{where}: a new owner without SelectionClear")
        if kind == "Owner" and row["since"] > row["time"]:
            raise NoAnswer(f"{where}: an owner from the future")
        owner = row["owner"] if kind == "Owner" else owner
        cleared = row["time"] if kind == "Clear" else None
        if is_focus(row):
            # A window gets the keyboard only when the other one has lost it.
            if front != (row["window"] if kind == "FocusOut" else None):
                raise NoAnswer(f"{where}: {kind} of {row['window']} while {front} has the keyboard")
            front = row["window"] if kind == "FocusIn" else None
        if is_key(row) and row["window"] != front:
            raise NoAnswer(f"{where}: a key in {row['window']} while {front} has the keyboard")


# ---- one round ----------------------------------------------------------------------

def token(row, prefix):
    """A word for each row, so that the order of a part of the round can be compared with a pattern."""
    kind = row["type"] if row["row"] == "event" else row["row"]
    name = row["name"][len(prefix):] if row.get("name", "").startswith(prefix) else row.get("name")
    if kind == "Property":
        return "active" if name == "_NET_ACTIVE_WINDOW" else "" if name == "_NET_CLIENT_LIST" else f"put:{name}"
    if kind in ("FocusIn", "FocusOut"):
        way = "in" if kind == "FocusIn" else "out"
        # Where the pointer is does not matter here.
        return "" if row["detail"] > 4 else f"{way}:{row['window']}" if row["mode"] in (0, 3) else f"grab-{way}:{row['window']}"
    if is_key(row):
        return f"{'down' if kind == 'KeyPress' else 'up'}:{row['code']}/{row['state']}:{row['window']}"
    return {
        "Mapping": "", "Selection": f"told:{name}", "Request": f"asks:{row.get('target')}", "Clear": "clear",
        "Owner": f"owner:{'M' if row.get('owner') == 'M' else 'other'}", "snapshot": f"snapshot:{name}", "answer": f"value:{name}",
    }.get(kind, kind)


def judge_round(number, kind, rows, pid, observer):
    """Where Ctrl+V went, None for nowhere, and all that makes the round invalid. `rows` begin after that of the round."""
    wrong = []

    def need(right, what):
        if not right:
            wrong.append(what)
        return right

    voids = [row["why"] for row in rows if row["row"] == "void"]
    if voids:
        return None, [f"the observer waited in vain for {why}" for why in voids]

    # The marks cut the round into parts.
    prefix = f"HELD_{number}_"
    marks, parts, times = ["before"], {"before": []}, {}
    for row in rows:
        name = row["name"][len(prefix):] if row.get("type") == "Property" and row["window"] == "M" and row["name"].startswith(prefix) else ""
        if name and not re.fullmatch("ASK[0-9]+|LAST|TEXT", name):
            marks.append(name)
            times[name] = row["time"]
            parts[name] = []
        else:
            parts[marks[-1]].append(row)
    asks = sum(1 for name in marks if re.fullmatch("ASK[0-9]+_SENT", name))
    late = f"ASK{asks}"
    pair = lambda name: [f"{name}_FROM", f"{name}_SENT"]
    shot = lambda name: [f"{name}_FROM", f"{name}_TO"]
    order = ["before", "BEGIN", *shot("START"), "HOTKEY", "PICK", "READY", *(mark for at in range(asks) for mark in pair(f"ASK{at + 1}")), "STALLED",
             *shot("HOLD"), *(shot("VISIT") if kind == "back" else []), *shot("BEFORE"), "UP", *pair("LAST"), *shot("END"), *pair("TEXT"), "DONE"]
    if not need(marks == order and asks > 0, "the marks are not all there and in order"):
        return None, wrong

    # What has to be in each part. A part without a pattern has to be empty.
    end = "B" if kind == "away" else "A"
    answered = lambda name: f"put:{name} told:{name} "
    told, paste = answered(late), "(?P<keys>((down|up):\\S+ )*)"
    to = lambda out, into: f"out:{out} in:{into} (active )+"
    patterns = {
        # B may have the keyboard already. After that A gets it in each round, and Openbox says so.
        "BEGIN": f"((out:A )?in:B (active )+)?{to('B', 'A')}owner:M asks:TARGETS asks:UTF8_STRING ",
        # The hotkey itself is not for A. Super is, unless the list has the keyboard before it goes up.
        "HOTKEY": "down:133/0:A grab-out:A (grab-in:A )?(up:133/64:A )?out:A (active )+",
        # Openbox says that nobody is in front, and then A. Enter may go up in A. Clept takes the clipboard at any point.
        "PICK": "(active )*(clear owner:other )?(active )*in:A ((active|up:36/1:A|clear owner:other) )*",
        "HOLD_TO": {"held": "", "long": told, "back": to("A", "B"), "away": to("A", "B")}[kind],
        "VISIT_TO": to("B", "A"),
        "UP": f"up:50/1:{end} {paste}{'' if kind == 'long' else told}value:{late} ",
    }
    for name in ("START", "HOLD", "VISIT", "BEFORE", "END"):
        patterns[f"{name}_FROM"] = f"snapshot:{name} "
    words = {name: "".join(word + " " for word in (token(row, prefix) for row in part) if word) for name, part in parts.items()}
    # An answer may come before the mark that follows its question, or half of it.
    for name, after in [(f"ASK{at + 1}", "") for at in range(asks - 1)] + [("LAST", "value:LAST "), ("TEXT", "text ")]:
        begun, words[f"{name}_FROM"] = words[f"{name}_FROM"], ""
        patterns[f"{name}_SENT"] = re.escape(answered(name) + after)
        words[f"{name}_SENT"] = begun + words[f"{name}_SENT"]
        need(after not in begun or not after, f"{name}: read before the mark")
    found = {name: re.fullmatch(patterns.get(name, ""), words[name]) for name in marks}
    for name in marks:
        need(found[name], f"after {name}: {words[name].strip() or 'nothing'}")
    if wrong:
        return None, wrong
    pick = words["PICK"]
    need(pick.count("clear owner:other ") == 1 and pick.count("up:36") <= 1 and "active" in pick.split("in:A ")[1], f"after PICK: {pick.strip()}")

    # The clipboard, and what the server says when it is asked.
    first = next(row for row in parts["BEGIN"] if row.get("type") == "Owner")
    clept = next(row for row in parts["PICK"] if row.get("type") == "Owner")
    need(times["BEGIN"] <= first["since"] and times["PICK"] <= clept["since"], "the clipboard has a copy from before")
    shots = {row["name"][len(prefix):]: row for row in rows if row["row"] == "snapshot"}
    for name, window, keys, owner in (("START", "A", [], ("M", observer)), ("HOLD", "A", [50], (clept["owner"], pid)), ("VISIT", "B", [50], (clept["owner"], pid)),
                                      ("BEFORE", end, [50], (clept["owner"], pid)), ("END", end, [], (clept["owner"], pid))):
        if name in shots:
            row = shots[name]
            need(row["focus"] == window, f"{name}: the focus is not {window}")
            need(row["active"] == window, f"{name}: _NET_ACTIVE_WINDOW is not {window}")
            need(row["keys"] == keys, f"{name}: other keys are down")
            need((row["owner"], row["pid"]) == owner, f"{name}: the clipboard is another one's")
    targets = {row["name"][len(prefix):]: row["target"] for row in rows if row.get("type") == "Selection"}
    need(all(target == ("UTF8_STRING" if name == "TEXT" else "TIMESTAMP") for name, target in targets.items()), "an answer to another question")
    values = [row["value"] for row in rows if row["row"] == "answer"]
    need(values == [clept["since"]] * 2, "the answers are not of this round's copy")
    said = next(row for row in rows if row["row"] == "text")
    need(re.fullmatch(rf"held {number} [0-9a-f]{{16}}", said["put"]) and said["got"] == said["put"], "the clipboard has another text")

    # The wait, by the server's time. Each limit counts from the mark that makes it the stricter one.
    when = {row["name"][len(prefix):]: row["time"] for row in rows if row.get("type") == "Property" and row["window"] == "M"}
    asked, sent, answer = when[f"{late}_FROM"], when[f"{late}_SENT"], when[late]
    keys = [row for row in parts["UP"] if is_key(row)]
    released = keys[0]["time"]
    need(when["STALLED"] - sent >= 100, "no stall of 100 ms")
    need(asked - when["READY"] <= 400, "the stall came too late")
    if kind == "long":
        need(released - sent >= 1500, "Shift was not held for 1.5 s")
        need(answer - sent >= 700 and answer - asked <= 1200, "Clept did not give up after its second")
    else:
        need(released - asked <= 700, "Shift was held too long")
        need(answer - released <= 250, "the late answer came too late")
    need(when["LAST"] - when["LAST_FROM"] <= 100, "Clept was slow at the end too")
    need(when["END_FROM"] - max(keys[-1]["time"], when["LAST"]) >= 1000, "listened for less than 1 s")

    # The keys after Shift.
    pasted = keys[1:]
    where = pasted[0]["window"] if pasted else None
    need(not pasted or [(row["window"], row["type"], row["code"], row["state"]) for row in pasted] == [(where, *key) for key in PASTE],
         "other keys than one Ctrl+V")
    return where, wrong


# ---- a whole log --------------------------------------------------------------------

def judge_log(path, identity):
    """All rounds, as (kind, where, wrong), and whether Ctrl or V ever came to B."""
    rows = load(path)
    begins = [row["n"] for row in rows if row["row"] == "round"]
    if len(begins) != len(ROUNDS) or [row["row"] for row in rows[-3:]] != ["end", "quit", "exit"]:
        raise NoAnswer("the log is not whole")
    for name in ("start", "end", "quit", "exit"):
        if sum(row["row"] == name for row in rows) != 1:
            raise NoAnswer(f"not one row {name}")
    start, end = rows[0], rows[-3]
    if start["row"] != "start":
        raise NoAnswer("the log does not begin with the programs")
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "observer.py"), "rb") as file:
        observer = hashlib.sha256(file.read()).hexdigest()
    for name, wanted in {"observer": observer, **identity}.items():
        if start[name] != wanted:
            raise NoAnswer(f"another {name}: {start[name]}")
    pid = end["clept"][0]
    if pid == start["pid"]:
        raise NoAnswer("Clept has the observer's process")
    for row in [rows[at] for at in begins] + [end]:
        if row["clept"] != [pid, identity["clept"]] or any(window[1] != identity["window"] for window in row["windows"]):
            raise NoAnswer(f"line {row['n'] + 1}: other programs ran")
    if any(row["row"] != "event" or row["type"] not in ("Property", "FocusIn", "FocusOut", "Mapping") or row.get("window") == "M" for row in rows[1:begins[0]]):
        raise NoAnswer("something happened before the first round")
    possible(rows)

    # The last round's rows go on until the tail's mark, as late keys count.
    ends = begins[1:] + [end["n"]]
    tail = rows[end["n"] - 1]
    if tail.get("name") != f"HELD_{len(ROUNDS) + 1}_TAIL":
        raise NoAnswer("nobody listened after the last round")
    ends[-1] -= 1
    done = [row["time"] for row in rows if row.get("name") == f"HELD_{len(ROUNDS)}_DONE"]
    if len(done) != 1 or tail["time"] - done[0] < 2000:
        raise NoAnswer("listened for less than 2 s after the last round")

    rounds = []
    for at, kind in enumerate(ROUNDS):
        row = rows[begins[at]]
        if (row["round"], row["kind"]) != (at + 1, kind):
            raise NoAnswer(f"round {at + 1} is another one")
        rounds.append((kind, *judge_round(at + 1, kind, rows[begins[at] + 1:ends[at]], pid, start["pid"])))
    puts = [row["put"] for row in rows if row["row"] == "text"]
    if len(set(puts)) != len(puts):
        raise NoAnswer("two rounds have the same text")
    return rounds, any(is_key(row) and row["window"] == "B" and row["code"] in (37, 55) for row in rows)


def show(title, rounds, wanted):
    print(title)
    for at, (kind, where, wrong) in enumerate(rounds, 1):
        said = "not valid: " + "; ".join(wrong) if wrong else f"Ctrl+V in {where}" if where else "no Ctrl+V"
        print(f"  {at:2} {kind:5} {said}{'' if wrong or where == wanted[kind] else ', which is WRONG'}")


def main(arguments):
    if len(arguments) == 2 and arguments[0] == "--control":
        control, candidate = arguments[1], None
    elif len(arguments) == 5 and all(map(sha, arguments[2:])):
        control, candidate = arguments[:2]
    else:
        print(__doc__)
        return 2
    try:
        rounds, _ = judge_log(control, CONTROL)
        show("The shipped build", rounds, SHIPPED)
        if any(wrong or where != SHIPPED[kind] for kind, where, wrong in rounds):
            raise NoAnswer("the control is not as wanted")
        if candidate is None:
            print("THE FAULT IS SHOWN: Ctrl+V went to B in 5 of 5 rounds")
            return 0
        identity = dict(zip(("package", "clept", "window"), arguments[2:]))
        if identity["clept"] == CONTROL["clept"]:
            raise NoAnswer("the candidate is the shipped build")
        rounds, in_b = judge_log(candidate, identity)
        show("The candidate", rounds, REPAIRED)
        if in_b or any(not wrong and where != REPAIRED[kind] for kind, where, wrong in rounds):
            print("THE CANDIDATE IS WRONG")
            return 1
        if any(wrong for _, _, wrong in rounds):
            raise NoAnswer("not all of the candidate's rounds are valid")
        print("REPAIRED: 11 of 11 rounds, and Clept got through the wait in each")
        return 0
    except NoAnswer as why:
        print(f"NO ANSWER: {why}")
        return 2
    except Exception as why:  # A log that this cannot read is no answer either, and never exit 1.
        print(f"NO ANSWER: the judge failed on it: {type(why).__name__}: {why}")
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
