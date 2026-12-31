"""One session: a fresh GNOME, the packaged Clept, one pick. Started by session.sh as a normal user inside its own
D-Bus session. Writes events.jsonl and raw logs. It never judges and never tries again. Ends with 0 only if it got
to the end, whatever that showed."""
import ast
import contextlib
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).parent))
import judge  # noqa: E402

SESSION, PACKAGE, CANDIDATE, OUT = sys.argv[1], *map(Path, sys.argv[2:5])
MAJOR, VARIANT = SESSION.split("-")
HOME = Path(os.environ["HOME"])
UUID = "clept@microck.github.io"
CTRL, SUPER, A, S, X, V, ENTER, DOWN = 29, 125, 30, 31, 45, 47, 28, 108
SETTINGS = """hotkey Super+V
paste on
at-cursor on
stripes off
ask-delete on
size 560x420
skip-private on
memory-only off
items 500
megabytes 200
days 30
ignore-programs off
"""

events = (OUT / "events.jsonl").open("x", encoding="utf8")
seq = 0
running = []


def log(event, **more):
    global seq
    events.write(json.dumps({"seq": seq, "t": time.monotonic(), "event": event, **more}) + "\n")
    events.flush()
    seq += 1


class Stop(Exception):
    pass


def wait(name, look, limit):
    """Looks until it is true. The limit only ends the session under this name."""
    start, looks = time.monotonic(), 0
    while True:
        looks += 1
        seen = look()
        took = time.monotonic() - start
        if seen or took > limit:
            log("wait", name=name, ok=bool(seen), looks=looks, took=round(took, 3))
            if not seen:
                raise Stop(name)
            return seen
        time.sleep(0.1)


def start(name, args, env=None, stdin=subprocess.DEVNULL):
    out = (OUT / f"{name}.log").open("xb")
    process = subprocess.Popen(args, stdin=stdin, stdout=out, stderr=subprocess.STDOUT, env=env)
    running.append(process)
    return process


def run(args, **more):
    return subprocess.run(args, check=True, capture_output=True, timeout=20, **more).stdout


def shell(code):
    """The value of an expression inside GNOME Shell. Works because of --unsafe-mode, which only this driver uses."""
    answer = run(["gdbus", "call", "--session", "--dest", "org.gnome.Shell", "--object-path", "/org/gnome/Shell",
                  "--method", "org.gnome.Shell.Eval", code], text=True).strip()
    worked, _, text = answer.removeprefix("(").removesuffix(")").partition(", ")
    text = ast.literal_eval(text)
    if worked != "true":
        raise RuntimeError(f"Eval: {text}")
    return json.loads(text) if text else None


def keys(*presses):
    pairs = json.dumps([[key, int(down)] for key, down in presses])
    shell(f"(() => {{ for (const [key, down] of {pairs}) globalThis.cleptProof.keyboard.notify_key("
          "imports.gi.GLib.get_monotonic_time(), key, down); return true; })()")


def tap(key, *held):
    keys(*[(one, True) for one in held], (key, True), (key, False), *[(one, False) for one in reversed(held)])


def focus():
    return shell("(() => { const w = global.display.focus_window; return w && {pid: w.get_pid(), "
                 "wm_class: w.get_wm_class(), client: w.get_client_type(), window: w.get_stable_sequence()}; })()") or {
                     "pid": 0, "wm_class": None, "client": None, "window": None}


def modifiers():
    """Every held key and lock that GNOME knows of, as one number."""
    return shell("global.get_pointer()[2]")


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def tree(root):
    return {str(path.relative_to(root)): sha(path) for path in sorted(root.rglob("*")) if path.is_file()}


def selected(name):
    """Size and height of the selected row, by its colour, as linux-desktops.yml finds it."""
    path = OUT / f"{name}.png"
    path.unlink(missing_ok=True)
    run(["gdbus", "call", "--session", "--dest", "org.gnome.Shell.Screenshot", "--object-path", "/org/gnome/Shell/Screenshot",
         "--method", "org.gnome.Shell.Screenshot.Screenshot", "false", "false", str(path)])
    with Image.open(path) as image:
        picture = image.convert("RGB")
    width = picture.width
    rows = [at // width for at, (r, g, b) in enumerate(picture.getdata()) if abs(r - 2) < 15 and abs(g - 120) < 15 and abs(b - 125) < 15]
    return {"selected": len(rows), "y": round(sum(rows) / len(rows)) if rows else -1}


def clipboard(env):
    return run(["xclip", "-selection", "clipboard", "-o"], env=env).hex()


def main():
    log("begin", session=SESSION, attempt=int(os.environ["PROOF_ATTEMPT"]))
    unpacked = HOME / "unpacked"
    unpacked.mkdir()
    run(["tar", "-xJf", str(PACKAGE), "-C", str(unpacked)])
    root, = unpacked.iterdir()
    prefix = HOME / ".local"
    run(["sh", str(root / "install.sh"), str(prefix)])
    extension = prefix / "share/gnome-shell/extensions" / UUID
    if VARIANT == "candidate":
        shutil.copyfile(CANDIDATE, extension / "extension.js")
    # install.sh writes the full path into the desktop file, which is meant.
    was, now = tree(root), tree(prefix)
    changed = [Path(name).name for name in sorted(was.keys() | now.keys())
               if was.get(name) != now.get(name) and name not in ("install.sh", "share/applications/io.github.microck.clept.desktop")]
    log("identity", package=sha(PACKAGE), changed=changed, installed={
        "bin/clept": sha(prefix / "bin/clept"), "bin/clept-window": sha(prefix / "bin/clept-window"),
        "metadata.json": sha(extension / "metadata.json"), "extension.js": sha(extension / "extension.js")})
    data = HOME / ".local/share/Clept"
    data.mkdir()
    (data / "settings.txt").write_text(SETTINGS)

    bus = start("bus", ["dbus-monitor", "--session", f"type='method_call',interface='{judge.NAME}'", "type='method_return'", "type='error'"])
    ring = start("keyring", ["gnome-keyring-daemon", "--foreground", "--unlock", "--components=secrets"], stdin=subprocess.PIPE)
    ring.stdin.write(b"proof")
    ring.stdin.close()

    def owned(name):
        return b"true" in run(["gdbus", "call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus",
                               "--method", "org.freedesktop.DBus.NameHasOwner", name])

    wait("secrets", lambda: owned("org.freedesktop.secrets"), 30)
    for schema, key, value in (
        ("org.gnome.shell", "disable-user-extensions", "false"),
        ("org.gnome.shell", "enabled-extensions", f"['{UUID}']"),
        ("org.gnome.shell", "welcome-dialog-last-shown-version", "'999'"),
        ("org.gnome.desktop.interface", "enable-hot-corners", "false"),
    ):
        run(["gsettings", "set", schema, key, value])
    desktop = {**os.environ, "XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "GNOME"}
    gnome = start("gnome-shell", ["gnome-shell", "--headless", "--unsafe-mode", "--virtual-monitor", "1280x800"],
                  {**desktop, "LIBGL_ALWAYS_SOFTWARE": "1"})
    wait("shell_name", lambda: owned("org.gnome.Shell"), 60)

    def shell_ready():
        with contextlib.suppress(subprocess.SubprocessError, RuntimeError):
            shell("!Main.layoutManager._startingUp && Main.overview.visible && Main.overview.hide()")
            return shell("!Main.layoutManager._startingUp && !Main.overview.visible && Main.modalCount === 0")

    wait("shell_ready", shell_ready, 60)
    wait("extension", lambda: shell(f"Main.extensionManager.lookup('{UUID}')?.state") == 1, 30)
    log("shell", version=run(["gnome-shell", "--version"], text=True).split()[-1],
        extension=shell(f"Main.extensionManager.lookup('{UUID}').state"),
        context=shell("typeof global.stage.context"), default_backend=shell("typeof imports.gi.Clutter.get_default_backend"))

    # Before any program starts, as headless GNOME offers a keyboard only once it has one.
    backend = "imports.gi.Clutter.get_default_backend()" if MAJOR == "46" else "global.stage.context.get_backend()"
    shell("(() => { const {InputDeviceType} = imports.gi.Clutter; "
          f"const seat = {backend}.get_default_seat(); globalThis.cleptProof = {{"
          "keyboard: seat.create_virtual_device(InputDeviceType.KEYBOARD_DEVICE), "
          "pointer: seat.create_virtual_device(InputDeviceType.POINTER_DEVICE)}; "
          # Away from the list, so that no row comes under the pointer.
          "globalThis.cleptProof.pointer.notify_absolute_motion(imports.gi.GLib.get_monotonic_time(), 1270, 790); return true; })()")
    log("driver_keys")
    seen = shell("['DISPLAY', 'WAYLAND_DISPLAY', 'XAUTHORITY'].map(name => [name, imports.gi.GLib.getenv(name)])")
    desktop.update({name: value for name, value in seen if value})

    file = HOME / "field.txt"
    file.write_bytes(judge.OLD)
    memory = {**desktop, "GSETTINGS_BACKEND": "memory", "GDK_BACKEND": "wayland"}
    editor = start("mousepad", ["mousepad", "--disable-server", str(file)], memory)

    def receiver():
        # Only here, before the test. After the hotkey nothing helps the focus.
        shell(f"global.get_window_actors().map(a => a.meta_window).find(w => w.get_pid() === {editor.pid})"
              "?.activate(global.get_current_time())")
        now = focus()
        return now if now["pid"] == editor.pid else None

    got = wait("receiver_focus", receiver, 30)
    eol = run(["gsettings", "get", "org.xfce.mousepad.preferences.file", "add-last-end-of-line"], env=memory, text=True).strip()
    log("receiver", **got, last_eol=eol)
    log("file_old", file=file.read_bytes().hex())

    def read():
        tap(S, CTRL)
        time.sleep(0.3)
        return file.read_bytes()

    tap(A, CTRL)
    tap(X)
    wait("sentinel_saved", lambda: read() == judge.SENTINEL, 15)
    log("file_sentinel", file=file.read_bytes().hex())

    clept = start("clept", [str(prefix / "bin/clept")], desktop)

    def calls(member):
        text = (OUT / "bus.log").read_text(encoding="utf8", errors="replace")
        # An answer counts once its body is written too.
        whole = text[:text.rfind("\n") + 1]
        return [call for call in judge.bus_calls(whole) if call["member"] == member and call["answers"] and call["answers"][0]["body"]]

    wait("clept_hotkey", lambda: any("boolean true" in call["answers"][0]["body"] for call in calls("SetHotkey")), 30)
    log("clept", pid=clept.pid)

    def stored():
        found = [path for path in data.rglob("*") if path.is_file() and path.name != "settings.txt"]
        return {str(path): (path.stat().st_size, path.stat().st_mtime_ns) for path in found}

    for name, text in ("target", judge.TARGET), ("decoy", judge.DECOY):
        before = stored()
        subprocess.run(["xclip", "-selection", "clipboard", "-i"], input=text, env=desktop, check=True, timeout=10,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        wait(f"{name}_stored", lambda before=before: stored() != before, 15)
        log(f"copied_{name}", clipboard=clipboard(desktop))
        # Clept saves on its own thread. The list later shows whether both are there.
        time.sleep(0.5)

    tap(A, CTRL)
    log("ready", focus=focus(), file=read().hex(), modifiers=modifiers())

    tap(V, SUPER)
    log("hotkey")
    wait("list_focus", lambda: focus()["wm_class"] == judge.LIST, 15)
    log("list_open", focus=focus())
    drawn = wait("list_drawn", lambda: (row := selected("list")) and row["selected"] > 5000 and row, 15)
    log("list_drawn", **drawn)
    tap(DOWN)
    moved = wait("selection_moved", lambda: (row := selected("moved")) and row["selected"] > 5000 and row["y"] >= drawn["y"] + 10 and row, 10)
    log("moved", **moved, focus=focus())
    tap(ENTER)
    log("enter")
    wait("focus_back", lambda: focus()["pid"] == editor.pid, 10)
    log("focus_back", focus=focus())
    answered = wait("answer", lambda: calls("Paste"), 10)[0]["answers"][0]
    log("answered", kind=answered["kind"], body=answered["body"], error_name=answered["error_name"])
    log("clipboard", clipboard=clipboard(desktop))

    # Three reads that agree. After a good answer, first as many as the receiver needs to ask for the text.
    reads = []
    good = answered["body"] == ["boolean true"]
    until = time.monotonic() + (15 if good else 0)
    while True:
        reads.append(read())
        if reads[-1] != judge.SENTINEL or time.monotonic() > until:
            break
    for _ in range(2):
        time.sleep(1)
        reads.append(read())
    log("file_after", reads=[one.hex() for one in reads])
    selected("after")
    log("evidence_closed", focus=focus())

    if answered["kind"] == "error":
        tap(V, CTRL)
        log("rescue")
        until = time.monotonic() + 15
        while (last := read()) == judge.SENTINEL and time.monotonic() < until:
            pass
        time.sleep(1)
        last = read()
        log("file_rescued", file=last.hex())
    log("final", modifiers=modifiers(), shell_alive=gnome.poll() is None,
        clept_alive=clept.poll() is None, bus_alive=bus.poll() is None)


status = 1
try:
    main()
    status = 0
except Stop as why:
    with contextlib.suppress(Exception):
        selected("stopped")
    log("stopped", why=str(why))
except Exception as why:  # Recorded with its text. The judge makes it SETUP or LOG, never a result.
    log("note", error=f"{type(why).__name__}: {why}", output=str(getattr(why, "stderr", ""))[-2000:])
    log("stopped", why="error")
finally:
    log("end")
    for process in reversed(running):
        process.terminate()
    for process in reversed(running):
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:
            process.kill()
sys.exit(status)
