"""keys.py read FILE | keys.py start BASE clear|leave

Reads which keys macOS counts as held. Asks for no permission and never watches the keyboard. The only thing it
can post is one key up of Cmd without modifiers, with `clear`. Only for the disposable machine that run.sh checks for.
"""
import ctypes, json, subprocess, sys, time

graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
for name, result, arguments in [
        ("CGEventSourceFlagsState", ctypes.c_uint64, [ctypes.c_int32]),
        ("CGEventSourceKeyState", ctypes.c_bool, [ctypes.c_int32, ctypes.c_uint16]),
        ("CGEventSourceCounterForEventType", ctypes.c_uint32, [ctypes.c_int32, ctypes.c_uint32]),
        ("CGEventSourceCreate", ctypes.c_void_p, [ctypes.c_int32]),
        ("CGEventCreateKeyboardEvent", ctypes.c_void_p, [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_bool]),
        ("CGEventGetFlags", ctypes.c_uint64, [ctypes.c_void_p]),
        ("CGEventSetFlags", None, [ctypes.c_void_p, ctypes.c_uint64]),
        ("CGEventPost", None, [ctypes.c_uint32, ctypes.c_void_p])]:
    function = getattr(graphics, name)
    function.restype, function.argtypes = result, arguments

STATES = {"hid": 1, "session": 0}
KINDS = {"down": 10, "up": 11, "flags": 12}
MODIFIERS = 0xFF0000
V, CMD = 9, 55


def event(key, down):
    made = graphics.CGEventCreateKeyboardEvent(graphics.CGEventSourceCreate(STATES["hid"]), key, down)
    assert made, "no event"
    return made


def now():
    return time.clock_gettime_ns(time.CLOCK_UPTIME_RAW)


def running():
    return [name for name in ("clept", "TextEdit", "receiver") if subprocess.run(["pgrep", "-x", name], stdout=subprocess.DEVNULL).returncode == 0]


def read(file):
    seen = {"at": now()}
    for name, state in STATES.items():
        seen[name] = {"flags": graphics.CGEventSourceFlagsState(state),
                      "keys": [key for key in range(128) if graphics.CGEventSourceKeyState(state, key)],
                      "count": {kind: graphics.CGEventSourceCounterForEventType(state, number) for kind, number in KINDS.items()}}
    # What the test's key_event adds to its shortcut. Made as it makes it, and never posted.
    seen["new_v"] = graphics.CGEventGetFlags(event(V, True))
    seen["running"] = running()
    seen["end"] = now()
    with open(file, "x") as out:
        json.dump(seen, out)
    return seen


def clean(seen):
    return not (seen["running"] or seen["new_v"] & MODIFIERS
                or any(seen[state]["flags"] & MODIFIERS or seen[state]["keys"] for state in STATES))


def start(base, how):
    read(base + ".found")
    did = {"how": how, "at": now(), "posted": []}
    if how == "clear":
        up = event(CMD, False)
        graphics.CGEventSetFlags(up, 0)
        graphics.CGEventPost(0, up)
        did["posted"].append([CMD, 0, 0])
    with open(base + ".act", "x") as out:
        json.dump(did, out)
    # The same pause for both, and the last test's TextEdit may still be ending.
    time.sleep(1)
    for _ in range(20):
        if not running():
            break
        time.sleep(0.5)
    seen = read(base + ".before")
    if how == "clear" and not clean(seen):
        sys.exit(f"NOT CLEAN before {base}: {seen}")


if __name__ == "__main__":
    if sys.argv[1] == "read":
        read(sys.argv[2])
    else:
        assert sys.argv[3] in ("clear", "leave")
        start(sys.argv[2], sys.argv[3])
