"""Judges the four sessions from their raw records only. Usage: judge.py FOLDER (with one folder for each
session). Exit 0 only for PROVEN. The classes and their order were fixed before any run."""
import json
import re
import sys
from pathlib import Path

PACKAGE = "436cdb75b69a00b580b65be476102b8527af64737ffac6f2cbd1f8a008ee2af9"
FILES = {
    "bin/clept": "c1b4a94509c807d0565b71345ae65e717ce975c9845af021c940f1d9e0ff0af0",
    "bin/clept-window": "f6123fb2ac1f2259178c515648c95232b7faccb27a09b0eb7488363e81f86f3a",
    "metadata.json": "11b7ebf10cca16d9266a3c9f2b36121fa6b1ddb60b6f163609acb7d9e74d25c9",
}
STOCK = "fd2867b1854add33c3156c7b22ce6a47c852d6844d9736a62fe138457e912ac6"
CANDIDATE = "826793c33179bf9c80302fb78be5a934eafa9bbb24f55ed3cc13674783af10ac"
SESSIONS = {"46-stock": "DEFECT", "46-candidate": "PASTED", "51-stock": "PASTED", "51-candidate": "PASTED"}
LIST = "io.github.microck.clept.list"
NAME = "io.github.microck.clept.Shell"
OLD, SENTINEL, TARGET, DECOY = b"OLD", b"x", b"target-A", b"decoy-B"
# What a finished session leaves, and nothing else.
PICTURES = {"list.png", "moved.png", "after.png"}
EVIDENCE = PICTURES | {"events.jsonl", "bus.log", "keyring.log", "gnome-shell.log", "mousepad.log", "clept.log", "driver.log",
                       "packages.txt", "exit.txt"}
PROGRAMS = {"gnome-shell", "xwayland", "mousepad", "xclip", "gnome-keyring", "dbus-daemon", "dbus-bin", "libglib2.0-bin", "procps"}
PNG_START = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + (1280).to_bytes(4, "big") + (800).to_bytes(4, "big")
PNG_END = b"\0\0\0\0IEND\xaeB`\x82"

# Each step and each wait ("?") of a good record, in this order, once.
ORDER = [
    "begin", "identity", "?secrets", "?shell_name", "?shell_ready", "?extension", "shell", "driver_keys", "?receiver_focus",
    "receiver", "file_old", "?sentinel_saved", "file_sentinel", "?clept_hotkey", "clept", "?target_stored", "copied_target",
    "?decoy_stored", "copied_decoy", "ready", "hotkey", "?list_focus", "list_open", "?list_drawn", "list_drawn",
    "?selection_moved", "moved", "enter", "?focus_back", "focus_back", "?answer", "answered", "clipboard", "file_after",
    "evidence_closed",
]
RESCUE = ["rescue", "file_rescued"]
# The class of a wait that ran out, by its name.
WAITS = {
    "secrets": "SETUP", "shell_name": "SETUP", "shell_ready": "SETUP", "extension": "SETUP", "receiver_focus": "SETUP",
    "sentinel_saved": "SETUP", "clept_hotkey": "SETUP", "target_stored": "SETUP", "decoy_stored": "SETUP",
    "list_focus": "LIST", "list_drawn": "LIST", "selection_moved": "LIST", "focus_back": "FOCUS", "answer": "NO_CALL",
}


class Bad(Exception):
    def __init__(self, kind, why):
        super().__init__(why)
        self.kind = kind


def need(ok, kind, why):
    if not ok:
        raise Bad(kind, why)


# The whole first line of a message, as dbus-monitor prints it for each kind.
HEAD = re.compile(
    r"(?P<kind>method call|method return|signal|error) time=[\d.]+ sender=(?P<sender>\S+) -> destination=(?P<to>\S+|\(null destination\))"
    r"(?: serial=(?P<serial>\d+) path=\S+; interface=(?P<interface>\S+); member=(?P<member>\S+)"
    r"| serial=\d+ reply_serial=(?P<returns>\d+)| error_name=(?P<error_name>\S+) reply_serial=(?P<fails>\d+))")
KINDS = {"method call": "member", "signal": "member", "method return": "returns", "error": "fails"}
TEXT = re.compile(r'\s+(?:variant\s+)*(?:string|object path|signature) "(.*)')


def bus_calls(text):
    """The calls to Clept's extension with their answers, from dbus-monitor's text. It prints texts as they are, so
    a text of several lines could look like a message. Such lines belong to the text until its closing quote."""
    messages, in_text = [], False
    for line in text.split("\n"):
        head = None if in_text else HEAD.fullmatch(line)
        if head and head[KINDS[head["kind"]]] is not None:
            messages.append({**head.groupdict(), "body": []})
            continue
        if messages and line:
            messages[-1]["body"].append(line.strip())
        opened = None if in_text else TEXT.fullmatch(line)
        if in_text or opened:
            in_text = not (opened[1] if opened else line).endswith('"')
    calls = []
    for at, call in enumerate(messages):
        if call["kind"] != "method call" or call["interface"] != NAME:
            continue
        answers = [m for m in messages[at + 1:] if m["to"] == call["sender"] and (m["returns"] or m["fails"]) == call["serial"]]
        calls.append({"member": call["member"], "from": call["sender"], "args": call["body"], "answers": answers})
    return calls


def window(row):
    """What tells one window from another: also another one of the same process."""
    return row["pid"], row["wm_class"], row["client"], row["window"]


def judge_files(folder, major):
    """The files around the record."""
    found = {path.name for path in folder.iterdir() if path.is_file() and not path.is_symlink()}
    need(found == EVIDENCE == {path.name for path in folder.iterdir()}, "LOG", f"files differ: {sorted(found ^ EVIDENCE)}")
    for name in PICTURES:
        picture = (folder / name).read_bytes()
        need(picture.startswith(PNG_START) and picture.endswith(PNG_END), "LOG", f"{name} is not a whole picture of the screen")
    packages = dict(line.split(" ", 1) for line in (folder / "packages.txt").read_text(encoding="utf8").splitlines())
    need(packages.keys() >= PROGRAMS, "IDENTITY", f"no package {sorted(PROGRAMS - packages.keys())}")
    need(packages["gnome-shell"].startswith(major + "."), "IDENTITY", f"package gnome-shell {packages['gnome-shell']}")


def judge_session(folder, name):
    major, variant = name.split("-")
    try:
        lines = (folder / "events.jsonl").read_text(encoding="utf8").splitlines(keepends=True)
        need(lines and all(line.endswith("\n") for line in lines), "LOG", "empty or cut")
        rows = [json.loads(line) for line in lines]
        bus = (folder / "bus.log").read_text(encoding="utf8", errors="replace")
    except (OSError, ValueError) as why:
        raise Bad("LOG", f"unreadable: {why}") from None
    need(all(isinstance(row, dict) for row in rows), "LOG", "a row is not an object")
    need([row.get("seq") for row in rows] == list(range(len(rows))), "LOG", "rows missing or repeated")
    times = [row["t"] for row in rows]
    need(times == sorted(times), "LOG", "time goes back")
    need(rows[-1]["event"] == "end", "LOG", "no end")
    steps = [row for row in rows if row["event"] not in ("wait", "note")]
    by = {row["event"]: row for row in steps}
    need(len(by) == len(steps), "LOG", "a step twice")
    waits = [row for row in rows if row["event"] == "wait"]
    late = [row for row in waits if not row["ok"]]

    begin = by.get("begin", {})
    need((begin.get("session"), begin.get("attempt")) == (name, 1), "LOG", "another session or attempt")
    order = ["?" + row["name"] if row["event"] == "wait" else row["event"] for row in rows if row["event"] != "note"]
    if "identity" in by:
        got = by["identity"]
        need(got["package"] == PACKAGE, "IDENTITY", "package")
        need(got["installed"] == {**FILES, "extension.js": STOCK if variant == "stock" else CANDIDATE}, "IDENTITY", "installed files")
        need(got["changed"] == ([] if variant == "stock" else ["extension.js"]), "IDENTITY", "more than the extension differs")
    if "shell" in by:
        shell = by["shell"]
        need(shell["version"].split(".")[0] == major, "IDENTITY", f"GNOME {shell['version']}")
        shape = {"46": ["undefined", "function"], "51": ["object", "undefined"]}[major]
        need([shell["context"], shell["default_backend"]] == shape, "IDENTITY", f"API {shell['context']}, {shell['default_backend']}")
    if "stopped" in by:
        why = by["stopped"]["why"]
        done = order[:order.index("stopped")]
        need(done == [*ORDER, *RESCUE][:len(done)] and order[len(done):] == ["stopped", "end"], "LOG", "steps out of order")
        if late:
            need(len(late) == 1 and late[0]["name"] == why and done[-1] == "?" + why, "LOG", "stopped for another reason")
        raise Bad(WAITS.get(why, "SETUP") if late else "SETUP", f"stopped at {why}")
    need(not late, "LOG", "went on after a wait that ran out")
    rescued = "rescue" in by
    need(order == [*ORDER, *(RESCUE if rescued else []), "final", "end"], "LOG", "steps or waits missing, repeated or out of order")
    need(len(rows) == len(order), "LOG", "a note in a finished record")

    # Before the hotkey.
    need(by["shell"]["extension"] == 1, "SETUP", "the extension is not on")
    me = window(by["receiver"])
    need(me[0] > 0 and "mousepad" in me[1].lower(), "SETUP", "the receiver is not Mousepad")
    need(by["receiver"]["client"] == 0, "SETUP", "the receiver is not a Wayland window")
    need(by["receiver"]["last_eol"] == "false", "SETUP", "the receiver adds a last newline")
    need(bytes.fromhex(by["file_old"]["file"]) == OLD, "SETUP", "the file did not start as OLD")
    need(bytes.fromhex(by["file_sentinel"]["file"]) == SENTINEL, "SETUP", "the driver's keys did not write x")
    need(bytes.fromhex(by["copied_target"]["clipboard"]) == TARGET, "SETUP", "target-A not copied")
    need(bytes.fromhex(by["copied_decoy"]["clipboard"]) == DECOY, "SETUP", "decoy-B not copied")
    ready = by["ready"]
    need(window(ready["focus"]) == me and bytes.fromhex(ready["file"]) == SENTINEL, "SETUP", "not ready before the hotkey")
    need(type(ready["modifiers"]) is int and ready["modifiers"] == 0, "SETUP", f"modifiers {ready['modifiers']} before the hotkey")

    # The pick.
    need(by["list_open"]["focus"]["wm_class"] == LIST and by["list_open"]["focus"]["pid"] != me[0], "LIST", "the list has no focus")
    need(by["list_drawn"]["selected"] > 5000, "LIST", "no selected row")
    need(by["moved"]["selected"] > 5000 and by["moved"]["y"] >= by["list_drawn"]["y"] + 10, "LIST", "Down moved nothing")
    need(by["moved"]["focus"]["wm_class"] == LIST, "LIST", "the list lost focus before Enter")
    need(window(by["moved"]["focus"]) == window(by["list_open"]["focus"]), "LIST", "another list window before Enter")
    need(window(by["focus_back"]["focus"]) == me, "FOCUS", "another window has the keyboard")

    clipboard = bytes.fromhex(by["clipboard"]["clipboard"])
    files = [bytes.fromhex(read) for read in by["file_after"]["reads"]]
    need(files, "LOG", "the file was not read")
    need(clipboard != DECOY and DECOY not in files, "WRONG_ITEM", "decoy-B")
    need(clipboard == TARGET, "CLIPBOARD", f"{clipboard!r}")

    # What Clept asked the extension, from the bus itself.
    calls = bus_calls(bus)
    pastes = [call for call in calls if call["member"] == "Paste"]
    need(pastes, "NO_CALL", "no Paste on the bus")
    need(len(pastes) == 1, "LOG", f"{len(pastes)} calls of Paste")
    paste, = pastes
    need(paste["args"] == ["boolean false"], "LOG", f"Paste {paste['args']}")
    need(len(paste["answers"]) == 1, "NO_CALL" if not paste["answers"] else "LOG", f"{len(paste['answers'])} answers")
    answer, = paste["answers"]
    final = by["final"]

    if answer["kind"] == "error":
        text = " ".join(answer["body"])
        kind = answer["error_name"]
        need(kind == "org.gnome.gjs.JSError.TypeError" and len(answer["body"]) == 1 and text.startswith('string "')
             and text.endswith('global.stage.context is undefined"'), "OTHER_ERROR", f"{kind} {text}")
        need(all(read == SENTINEL for read in files), "BYTES", "the file changed though Paste failed")
        need(len(files) >= 3, "LOG", "too few reads of the unchanged file")
        need(window(by["evidence_closed"]["focus"]) == me, "FOCUS", "the receiver lost the keyboard")
        need(rescued, "LOG", "no rescue after the defect")
        need(bytes.fromhex(by["file_rescued"]["file"]) == TARGET, "RESCUE", "the driver's Ctrl+V did not paste")
        verdict = "DEFECT"
    else:
        need(not rescued, "LOG", "the driver pasted after a good answer")
        need(answer["body"] in (["boolean true"], ["boolean false"]), "LOG", f"answer {answer['body']}")
        need(answer["body"] == ["boolean true"], "REFUSED", "Paste answered false")
        # Early reads may still see x, as the receiver asks for the text by itself. Nothing else may show.
        need(any(read != SENTINEL for read in files), "NO_TEXT", "the file kept x")
        kept = 0
        while files[kept] == SENTINEL:
            kept += 1
        need(all(read == TARGET for read in files[kept:]), "BYTES", f"{files[kept:]!r}")
        need(len(files) - kept >= 3, "LOG", "too few reads after the paste")
        need(window(by["evidence_closed"]["focus"]) == me, "FOCUS", "the receiver lost the keyboard")
        verdict = "PASTED"
    need(type(final["modifiers"]) is int and final["modifiers"] == 0, "KEYS_HELD", str(final["modifiers"]))
    for part in "shell_alive", "clept_alive", "bus_alive":
        need(final[part] is True, "SETUP", f"{part} is not true")

    # The record against the bus, the exit and the files.
    said = by["answered"]
    need((said["kind"], said["body"], said["error_name"]) == (answer["kind"], answer["body"], answer["error_name"]),
         "LOG", "the driver saw another answer than the bus")
    owners = {one["sender"] for call in calls if call["member"] == "SetHotkey" and call["from"] == paste["from"]
              for one in call["answers"] if one["body"] == ["boolean true"]}
    need(owners == {answer["sender"]}, "LOG", "Paste was answered by another program than the hotkey")
    judge_files(folder, major)
    ended = (folder / "exit.txt").read_text(encoding="utf8")
    need(ended == "0\n", "SETUP", f"the driver ended with {ended.strip()}")
    return verdict


def main(folder):
    good = True
    found = {path.name for path in folder.iterdir()} if folder.is_dir() else set()
    if found - set(SESSIONS):
        print("LOG not one of the sessions:", sorted(found - set(SESSIONS)))
        good = False
    for name, wanted in SESSIONS.items():
        try:
            need(name in found, "LOG", "missing")
            kind, why = judge_session(folder / name, name), ""
        except Bad as bad:
            kind, why = bad.kind, str(bad)
        except (KeyError, TypeError, ValueError, AttributeError, IndexError, OSError) as broken:
            kind, why = "LOG", f"{type(broken).__name__}: {broken}"
        good &= kind == wanted
        print(f"{name}: {kind} (wanted {wanted}) {why}".rstrip())
    print("PROVEN" if good else "NOT PROVEN")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1])))
