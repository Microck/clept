"""watch.py BASE: writes BASE.ask, what windows came while the study wrote BASE.jsonl, and what Clept's question says.

Only looks, by the rules of contract.md: the list of windows, and through Accessibility the one window of Clept's menu process that is new and
100 points or higher. Presses nothing and asks for no permission. It judges nothing: normal.py does. Only for the machine that run.sh checks for.
"""
import ctypes, json, os, subprocess, sys, time
from ctypes import byref, c_bool, c_char_p, c_double, c_float, c_int32, c_int64, c_long, c_uint32, c_ulong, c_void_p

MS = 10**6
HIGH = 100              # of a question, as in study.rs. The item in the menu bar is lower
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
    """Those on the screen, by their number."""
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
        found[one["id"]] = one | {"place": list(place)}
    core.CFRelease(all_)
    return found


class Unreadable(Exception):
    pass


NAMES = {}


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


def text(element, name):
    value = attribute(element, name)
    if value is None:
        return None
    try:
        if core.CFGetTypeID(value) != core.CFStringGetTypeID():
            return None
        room = ctypes.create_string_buffer(core.CFStringGetLength(value) * 4 + 1)
        if not core.CFStringGetCString(value, room, len(room), UTF8):
            raise Unreadable(f"{name}: no text")
        return room.value.decode()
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
    said = {name: text(element, "AX" + name) for name in ("Role", "Subrole", "Title", "Value", "Description")}
    return said | {"inside": each(element, "AXChildren", lambda one: tree(one, depth + 1))}


def window(element):
    pid = c_int32()
    if services.AXUIElementGetPid(element, byref(pid)):
        raise Unreadable("no process")
    return {"pid": pid.value, "place": pair(element, "AXPosition", POINT) + pair(element, "AXSize", SIZE), "tree": tree(element)}


def read(menu):
    """What the menu process says of its windows: read until two in a row are the same, for at most 2 s. Nothing of it is left out."""
    program, reads, until = services.AXUIElementCreateApplication(menu), [], now() + 2000 * MS
    while now() < until:
        one = {"start": now()}
        try:
            one["windows"] = each(program, "AXWindows", window)
        except Unreadable as why:
            one["error"] = str(why)
        reads.append(one | {"end": now()})
        if len(reads) > 1 and "windows" in one and one["windows"] == reads[-2].get("windows"):
            break
        time.sleep(0.05)
    core.CFRelease(program)
    return reads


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
    about |= {"menu": menu, "program": begin["program"], "first": look, "had": [one for one in there.values() if one["pid"] == menu], "looks": 1}
    came, open_, reads, over = [], {}, None, False
    while not over and now() < until:
        # The last looks are after the last row was written, as the study ends Clept only then.
        over = rows(base + ".jsonl")[-1]["scene"] in ("end", "aborted")
        before, look = look, now()
        shown = windows()
        seen = now()
        about["looks"] += 1
        for number, one in shown.items():
            if number in open_:
                open_[number]["last"] = look
            elif number not in there and (one["pid"] == menu or one["place"][3] >= HIGH):
                # `absent` is before the last look without it, and `seen` after the first one with it.
                open_[number] = one | {"absent": before, "seen": seen, "last": look}
                came.append(open_[number])
        for number in [number for number in open_ if number not in shown]:
            del open_[number]
        there = {number: one for number, one in there.items() if number in shown}
        for one in came:
            if one["pid"] not in programs:
                programs[one["pid"]] = who(one["pid"], "command=")
        if reads is None and any(one["pid"] == menu and one["place"][3] >= HIGH for one in came):
            reads = read(menu)
        time.sleep(0.002)
    about |= {"came": came, "programs": programs, "reads": reads or [], "over": over, "end": now()}
    # Only whole, or not at all.
    with open(base + ".part", "x") as file:
        json.dump(about, file)
    os.rename(base + ".part", base + ".ask")


if __name__ == "__main__":
    main(sys.argv[1])
