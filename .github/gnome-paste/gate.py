"""Decides whether the GNOME 51 diagnostic goes on. Ends with 0 only if everything held.
  gate.py look FILE                     writes down the state of the container, as root, and judges nothing
  gate.py clean FILE empty|absent FIRST judges such a record: seats is an empty folder or absent; FIRST is the first look
  gate.py setup FOLDER                  judges the records of setup.py"""
import hashlib
import json
import os
import pwd
import re
import stat
import subprocess
import sys
from itertools import pairwise
from pathlib import Path

USER = "clept-proof"
FOLDERS = ["/run", "/run/systemd", "/run/systemd/sessions"]
SEATS = "/run/systemd/seats"
# Docker's default rights for root. A container with fewer is fine, one with more is not.
RIGHTS = 0xA80425FB
STEPS = ["begin", "?shell_name", "?shell_ready", "api", "keyboard", "screen", "?gtk_drawn", "?gtk_window", "gtk_held", "window",
         "final", "ended"]
# The limits that setup.py gives its waits, in seconds.
LIMITS = {"shell_name": 60, "shell_ready": 60, "gtk_drawn": 30, "gtk_window": 10}
FILES = {"events.jsonl", "gnome-shell.log", "gtk.log", "screen.png", "window.png", "setup.log", "exit.txt"}


def need(ok, why):
    if not ok:
        sys.exit(f"REFUSED {why}")


def place(path):
    """What is at a path itself, not at the end of a link."""
    try:
        found = os.lstat(path)
    except FileNotFoundError:
        return None
    folder = stat.S_ISDIR(found.st_mode)
    return {"folder": folder, "uid": found.st_uid, "gid": found.st_gid, "mode": oct(found.st_mode),
            "inside": sorted(os.listdir(path)) if folder else None}


def owned(uid, tops=("/", "/dev/shm")):
    """Every file of the user on the container's own disk and in its shared memory."""
    found = {}
    for top in tops:
        disk = os.lstat(top).st_dev
        for folder, below, files in os.walk(top):
            stay = []
            for name in below + files:
                path = os.path.join(folder, name)
                try:
                    one = os.lstat(path)
                    whole = stat.S_ISREG(one.st_mode)
                    if one.st_uid == uid:
                        found[path] = [oct(one.st_mode), hashlib.sha256(Path(path).read_bytes()).hexdigest() if whole else None]
                except FileNotFoundError:
                    continue  # A system service took it away meanwhile.
                if one.st_dev == disk:
                    stay.append(name)
            below[:] = [name for name in below if name in stay]
    return found


def look(target):
    uid = pwd.getpwnam(USER).pw_uid
    processes = []
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                processes.append([int(entry.name), entry.stat().st_uid, (entry / "comm").read_text().strip()])
            except (FileNotFoundError, ProcessLookupError):
                continue  # It ended meanwhile.
    asked = subprocess.run(["gdbus", "call", "--system", "--timeout", "10", "--dest", "org.freedesktop.DBus", "--object-path",
                            "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.NameHasOwner", "org.freedesktop.login1"],
                           capture_output=True, text=True, timeout=20, check=False)
    seen = {
        "uid": uid,
        "status": Path("/proc/self/status").read_text(),
        "profile": Path("/proc/self/attr/current").read_text().strip("\0\n"),
        "mounts": Path("/proc/self/mountinfo").read_text().splitlines(),
        "processes": sorted(processes),
        "login1": [asked.returncode, asked.stdout.strip(), asked.stderr.strip()],
        "places": {path: place(path) for path in [*FOLDERS, SEATS, "/run/systemd/system"]},
        "shared": Path("/proc/sysvipc/shm").read_text().splitlines(),
        "files": owned(uid),
    }
    with open(target, "x", encoding="utf8") as out:
        json.dump(seen, out, indent=1)


def clean(seen, seats, first):
    status = dict(line.split(":", 1) for line in seen["status"].splitlines())
    for kind in "CapEff", "CapPrm", "CapBnd":
        need(int(status[kind], 16) & ~RIGHTS == 0, f"{kind} {status[kind].strip()}")
    need(status["Seccomp"].strip() == "2", "no system call filter")
    need(seen["profile"] == "docker-default (enforce)", f"profile {seen['profile']}")
    points = [line.split()[4] for line in seen["mounts"]]
    need("/" in points and not [one for one in points if one == "/run" or one.startswith("/run/")], "a mount on /run")
    names = {name for _, _, name in seen["processes"]}
    need([1] == [pid for pid, _, _ in seen["processes"] if pid == 1], "no process 1 on the record")
    need(not names & {"systemd", "systemd-logind"}, "systemd or its login service runs")
    need(seen["login1"][:2] == [0, "(false,)"], f"login1 {seen['login1']}")
    places = seen["places"]
    for path in FOLDERS:
        need(places[path] and places[path]["folder"] and places[path]["uid"] == places[path]["gid"] == 0, f"{path} is not root's folder")
    need(places["/run/systemd/sessions"]["inside"] == [], "a login session is on record")
    need(places["/run/systemd/system"] is None, "/run/systemd/system is there")
    found = places[SEATS]
    if seats == "empty":
        need(found and found["folder"] and found["uid"] == found["gid"] == 0 and found["inside"] == [], f"seats {found}")
    else:
        need(seats == "absent" and found is None, f"seats {found}")
    uid = seen["uid"]
    need(uid >= 1000 and uid == first["uid"], "another user")
    left = [one for one in seen["processes"] if one[1] == uid]
    need(not left, f"programs of the proof user: {left}")
    need(not [line for line in seen["shared"][1:] if str(uid) in (line.split()[7], line.split()[9])], "shared memory of the proof user")
    other = sorted(path for path in seen["files"].keys() | first["files"].keys() if seen["files"].get(path) != first["files"].get(path))
    need(not other, f"files of the proof user changed: {other[:20]}")
    return f"OK clean, seats {seats}"


def coloured(path):
    """How many points have the icon's own colour."""
    from PIL import Image
    with Image.open(path) as image:
        return sum(r > 230 and g < 25 and b > 230 for r, g, b in image.convert("RGB").getdata())


def setup(folder):
    sys.path.insert(0, str(Path(__file__).parent))
    import judge
    need({path.name for path in folder.iterdir() if path.is_file() and not path.is_symlink()} == FILES
         == {path.name for path in folder.iterdir()}, "other files than wanted")
    need((folder / "exit.txt").read_text() == "0\n", f"the setup ended with {(folder / 'exit.txt').read_text().strip()}")
    rows = [json.loads(line) for line in (folder / "events.jsonl").read_text(encoding="utf8").splitlines()]
    need(["?" + row["name"] if row["event"] == "wait" else row["event"] for row in rows] == STEPS, "steps missing or out of order")
    need([row["seq"] for row in rows] == list(range(len(rows))), "rows missing or repeated")
    need(all(type(row["t"]) in (int, float) and row["t"] >= 0 for row in rows), "a time is no time")
    need(all(one["t"] <= two["t"] for one, two in pairwise(rows)), "time goes back")
    waits = {row["name"]: row for row in rows if row["event"] == "wait"}
    by = {row["event"]: row for row in rows}
    text = (folder / "gnome-shell.log").read_text(encoding="utf8", errors="replace")
    window = (folder / "gtk.log").read_text(encoding="utf8", errors="replace")

    need(by["final"]["gnome_alive"] is True, "2: GNOME ended")
    for bad in "Execution of main.js threw", "free():":
        need(bad not in text, f"2: {bad}")
    for before, row in pairwise(rows):
        if row["event"] == "wait":
            need(row["ok"] is True and type(row["took"]) in (int, float) and 0 <= row["took"] <= LIMITS[row["name"]],
                 f"3: {row['name']} took {row['took']}, in time {row['ok']}")
            need(row["took"] <= row["t"] - before["t"], f"3: {row['name']} took longer than its record allows")
    need(re.fullmatch(r"51(\.\w+)+", by["api"]["version"]) and [by["api"]["context"], by["api"]["default_backend"]] == ["object", "undefined"],
         f"4: {by['api']}")
    need(by["keyboard"]["made"] is True, "5: no virtual keyboard")
    for name in "screen.png", "window.png":
        data = (folder / name).read_bytes()
        need(data.startswith(judge.PNG_START) and data.endswith(judge.PNG_END), f"6: {name} is not a whole picture of the screen")
    said = [json.loads(line) for line in window.splitlines() if line.startswith("{")]
    need(len(said) == 2 and said[1] == {"drawn": True}, "7: not loaded and drawn once")
    need(said[0]["loaded"]["svg"].endswith("/edit-copy-symbolic.svg") and said[0]["loaded"]["icon"] == [64, 64]
         and said[0]["loaded"]["png"] == [48, 48], f"7: {said[0]}")
    need(by["gtk_held"]["windows"] == [{"client": 0, "title": "setup"}] and by["gtk_held"]["alive"] is True
         and by["final"]["gtk_alive"] is True, "7: no lasting Wayland window")
    need(by["gtk_held"]["t"] - waits["gtk_window"]["t"] >= 5, "7: not held for 5 s")
    exits = by["ended"]["exits"]
    need(exits.keys() == {"gnome-shell", "gtk"} and all(type(code) is int for code in exits.values()), f"exits {exits}")
    before, after = coloured(folder / "screen.png"), coloured(folder / "window.png")
    need(before < 10 and after >= 500, f"7: icon points {before}, then {after}")
    line = "Glycin running without sandbox"
    return (f"OK setup, conditions 2 to 7\nicon points {before}, then {after}\n"
            f"shell_ready took {waits['shell_ready']['took']} s, exits {exits}\n"
            f"seen only, glycin without its sandbox: GNOME {line in text}, window {line in window}")


def main(what, *args):
    if what == "look":
        look(*args)
    elif what == "clean":
        path, seats, first = args
        print(clean(json.loads(Path(path).read_text(encoding="utf8")), seats, json.loads(Path(first).read_text(encoding="utf8"))))
    elif what == "setup":
        print(setup(Path(*args)))
    else:
        sys.exit("REFUSED what?")


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except (OSError, ValueError, KeyError, TypeError, IndexError, AttributeError, subprocess.SubprocessError) as broken:
        sys.exit(f"REFUSED {type(broken).__name__}: {broken}")
