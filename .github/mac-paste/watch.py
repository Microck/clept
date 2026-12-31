"""watch.py BASE: writes BASE.ask, what windows came while the study wrote BASE.jsonl, and what Clept's question says.

Only looks, by the rules of contract.md: the list of windows, with each change of place, and through Accessibility the one window of Clept's menu
process that is new, 100 points or higher and has stopped changing. Presses nothing and asks for no permission. It judges nothing: normal.py does. Only for the machine that run.sh checks for.
"""
import ctypes, json, os, subprocess, sys, time
from ctypes import byref, c_bool, c_char_p, c_double, c_float, c_int32, c_int64, c_long, c_uint32, c_ulong, c_void_p

MS = 10**6
HIGH = 100              # of a question, as in study.rs. The item in the menu bar is lower
STILL_MS = 250          # without a change before it is read, as in normal.py. The window comes at 10 x 10 points and grows
UTF8, INT64, POINT, SIZE = 0x08000100, 4, 1, 2
ON_SCREEN = 1 | 16      # without the desktop, as in tests/macos.rs
ABSENT = (-25205, -25212)   # the element does not have this attribute, or no value for it

frameworks = "/System/Library/Frameworks/"
core = ctypes.CDLL(frameworks + "CoreFoundation.framework/CoreFoundation")
graphics = ctypes.CDLL(frameworks + "CoreGraphics.framework/CoreGraphics")
services = ctypes.CDLL(frameworks + "ApplicationServices.framework/ApplicationServices")
for library, name, result, arguments in [
        (core, "CFRelease", None, [c_void_p]),
        (core, "CFGetTypeID", c_ulong, [c_void_p]),
        (core, "CFStringGetTypeID", c_ulong, []),
        (core, "CFArrayGetTypeID", c_ulong, []),
        (core, "CFStringCreateWithCString", c_void_p, [c_void_p, c_char_p, c_uint32]),
        (core, "CFStringGetLength", c_long, [c_void_p]),
        (core, "CFStringGetCString", c_bool, [c_void_p, c_char_p, c_long, c_uint32]),
        (core, "CFArrayGetCount", c_long, [c_void_p]),
        (core, "CFArrayGetValueAtIndex", c_void_p, [c_void_p, c_long]),
        (core, "CFDictionaryGetValue", c_void_p, [c_void_p, c_void_p]),
        (core, "CFNumberGetValue", c_bool, [c_void_p, c_long, c_void_p]),
        (graphics, "CGWindowListCopyWindowInfo", c_void_p, [c_uint32, c_uint32]),
        (graphics, "CGRectMakeWithDictionaryRepresentation", c_bool, [c_void_p, c_void_p]),
        (services, "AXIsProcessTrusted", c_bool, []),
        (services, "AXUIElementCreateApplication", c_void_p, [c_int32]),
        (services, "AXUIElementCreateSystemWide", c_void_p, []),
        (services, "AXUIElementSetMessagingTimeout", c_int32, [c_void_p, c_float]),
        (services, "AXUIElementGetPid", c_int32, [c_void_p, c_void_p]),
        (services, "AXUIElementCopyAttributeValue", c_int32, [c_void_p, c_void_p, c_void_p]),
        (services, "AXValueGetTypeID", c_ulong, []),
        (services, "AXValueGetValue", c_bool, [c_void_p, c_uint32, c_void_p])]:
    function = getattr(library, name)
    function.restype, function.argtypes = result, arguments

KEYS = {name: c_void_p.in_dll(graphics, "kCGWindow" + key).value for name, key in
        {"id": "Number", "pid": "OwnerPID", "layer": "Layer", "place": "Bounds"}.items()}


def now():
    return time.clock_gettime_ns(time.CLOCK_UPTIME_RAW)


def windows():
    """Those on the screen, by their number and process."""
    found, all_ = {}, graphics.CGWindowListCopyWindowInfo(ON_SCREEN, 0)
    assert all_, "macOS gives no list of windows"
    for at in range(core.CFArrayGetCount(all_)):
        about, one = core.CFArrayGetValueAtIndex(all_, at), {}
        for name in ("id", "pid", "layer"):
            number = c_int64()
            assert core.CFNumberGetValue(core.CFDictionaryGetValue(about, KEYS[name]), INT64, byref(number)), name
            one[name] = number.value
        place = (c_double * 4)()
        assert graphics.CGRectMakeWithDictionaryRepresentation(core.CFDictionaryGetValue(about, KEYS["place"]), byref(place)), "place"
        found[one["id"], one["pid"]] = one | {"place": list(place)}
    core.CFRelease(all_)
    return found


class Unreadable(Exception):
    pass


NAMES = {}
SAID = []       # all texts of the read that is going on, for when it fails


def attribute(element, name):
    """Its value, which the caller releases, or None when the element has none."""
    if name not in NAMES:
        NAMES[name] = core.CFStringCreateWithCString(None, name.encode(), UTF8)
    value = c_void_p()
    error = services.AXUIElementCopyAttributeValue(element, NAMES[name], byref(value))
    if error in ABSENT:
        return None
    if error or not value.value:
        raise Unreadable(f"{name}: {error}")
    return value.value


def text(element, name, other):
    """Its text. When it has something else there, the name goes to `other`, which is only written down."""
    value = attribute(element, "AX" + name)
    if value is None:
        return None
    try:
        if core.CFGetTypeID(value) != core.CFStringGetTypeID():
            other.append(name)
            return None
        room = ctypes.create_string_buffer(core.CFStringGetLength(value) * 4 + 1)
        if not core.CFStringGetCString(value, room, len(room), UTF8):
            raise Unreadable(f"{name}: no text")
        SAID.append([name, room.value.decode()])
        return SAID[-1][1]
    finally:
        core.CFRelease(value)


def pair(element, name, kind):
    value = attribute(element, name)
    if value is None:
        raise Unreadable(f"{name}: none")
    try:
        two = (c_double * 2)()
        if core.CFGetTypeID(value) != services.AXValueGetTypeID() or not services.AXValueGetValue(value, kind, byref(two)):
            raise Unreadable(f"{name}: another kind")
        return list(two)
    finally:
        core.CFRelease(value)


def each(element, name, work):
    """work for each element of this list. The elements live as long as the list."""
    value = attribute(element, name)
    if value is None:
        return []
    try:
        if core.CFGetTypeID(value) != core.CFArrayGetTypeID():
            raise Unreadable(f"{name}: no list")
        return [work(core.CFArrayGetValueAtIndex(value, at)) for at in range(core.CFArrayGetCount(value))]
    finally:
        core.CFRelease(value)


def tree(element, depth=0):
    if depth > 12:
        raise Unreadable("too deep")
    other = []
    said = {name: text(element, name, other) for name in ("Role", "Subrole", "Title", "Value", "Description")}
    return said | {"other": other, "inside": each(element, "AXChildren", lambda one: tree(one, depth + 1))}


def window(element):
    pid = c_int32()
    if services.AXUIElementGetPid(element, byref(pid)):
        raise Unreadable("no process")
    return {"pid": pid.value, "place": pair(element, "AXPosition", POINT) + pair(element, "AXSize", SIZE), "tree": tree(element)}


def read(menu):
    """What the menu process says of its windows now. When it fails, what it said before that is kept too."""
    SAID.clear()
    program, one = services.AXUIElementCreateApplication(menu), {"start": now()}
    try:
        one["windows"] = each(program, "AXWindows", window)
    except Unreadable as why:
        one |= {"error": str(why), "before": list(SAID)}
    core.CFRelease(program)
    return one | {"end": now()}


def step(one, before, seen):
    """How a window is from now on. `before` is the start of the last look at which it was not so yet, `seen` the end of the first at which it was."""
    return {"absent": before, "seen": seen, "layer": one["layer"], "place": one["place"]}


def asked(what, pid):
    """What ps says of a process. -ww, or it may cut a long line."""
    return subprocess.run(["ps", "-ww", "-o", what, "-p", str(pid)], capture_output=True, text=True).stdout.strip()


def who(pid, what):
    """[parent, what] of a process, or None when it is gone."""
    said = asked("ppid=", pid), asked(what, pid)
    return [int(said[0]), said[1]] if all(said) else None


def rows(file):
    """The whole rows of the study so far."""
    try:
        return [json.loads(line) for line in open(file).read().split("\n")[:-1]]
    except FileNotFoundError:
        return []


def main(base):
    system = services.AXUIElementCreateSystemWide()
    # For every element that this process asks, or one that does not answer takes 6 s.
    services.AXUIElementSetMessagingTimeout(system, 0.5)
    about = {"trusted": services.AXIsProcessTrusted(), "pid": os.getpid(), **{name: os.environ["GITHUB_" + name.upper()] for name in ("run_id", "run_attempt", "sha")}}
    until = now() + 90_000 * MS
    while not rows(base + ".jsonl"):
        assert now() < until, "the study wrote nothing"
        time.sleep(0.005)
    begin = rows(base + ".jsonl")[0]
    menu = begin["pids"][0]
    # As the study asks for it: only the program, as Launch Services may add something to the command.
    programs = {menu: who(menu, "comm=")}
    look = now()
    there = windows()
    seen = now()
    # Those that are followed, as long as they are on the screen.
    open_ = {key: {"id": one["id"], "pid": menu, "steps": [step(one, look, seen)], "last": look} for key, one in there.items() if one["pid"] == menu}
    about |= {"menu": menu, "program": begin["program"], "first": look, "had": list(open_.values()), "looks": 1}
    came, reads, over = [], [], False
    while not over and now() < until:
        # The last looks are after the last row was written, as the study ends Clept only then.
        over = rows(base + ".jsonl")[-1]["scene"] in ("end", "aborted")
        before, look = look, now()
        shown = windows()
        seen = now()
        about["looks"] += 1
        for key, one in shown.items():
            if key in open_:
                open_[key]["last"] = look
                if [one["layer"], one["place"]] != [open_[key]["steps"][-1][name] for name in ("layer", "place")]:
                    open_[key]["steps"].append(step(one, before, seen))
            elif key not in there and (one["pid"] == menu or one["place"][3] >= HIGH):
                open_[key] = {"id": one["id"], "pid": one["pid"], "steps": [step(one, before, seen)], "last": look}
                came.append(open_[key])
        for key in [key for key in open_ if key not in shown]:
            del open_[key]
        there = {key: one for key, one in there.items() if key in shown}
        for one in came:
            if one["pid"] not in programs:
                programs[one["pid"]] = who(one["pid"], "command=")
        # One read between two looks, so that the list says how the window was before and after it.
        now_ = [one["steps"][-1] for one in came if one["pid"] == menu and open_.get((one["id"], menu)) is one]
        still = any(one["place"][3] >= HIGH for one in now_) and all(look - one["seen"] >= STILL_MS * MS for one in now_)
        twice = len(reads) > 1 and "windows" in reads[-1] and reads[-1]["windows"] == reads[-2].get("windows") and all(one["seen"] <= reads[-2]["start"] for one in now_)
        if still and not twice and (not reads or reads[-1]["end"] + 50 * MS <= now() < reads[0]["start"] + 2000 * MS):
            reads.append(read(menu))
        time.sleep(0.002)
    about |= {"came": came, "programs": programs, "reads": reads, "over": over, "end": now()}
    # Only whole, or not at all.
    with open(base + ".part", "x") as file:
        json.dump(about, file)
    os.rename(base + ".part", base + ".ask")


if __name__ == "__main__":
    main(sys.argv[1])
