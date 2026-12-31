"""Starts GNOME 51 once, as the frozen driver does, but without Clept, Mousepad, xclip or any key. Started by run-51.sh
as the proof user inside its own D-Bus session. Writes events.jsonl, two pictures and raw logs. gate.py judges them.
Usage: setup.py FOLDER"""
import ast
import contextlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

OUT = Path(sys.argv[1])
# The icon in a colour that GNOME does not use. A symbolic SVG and a PNG, as Mousepad's window needs both kinds.
GTK = """
{
    imports.gi.versions.Gdk = '3.0';
    imports.gi.versions.Gtk = '3.0';
    const {Gdk, GdkPixbuf, Gtk} = imports.gi;
    Gtk.init(null);
    const colour = new Gdk.RGBA();
    colour.parse('#ff00ff');
    const info = Gtk.IconTheme.get_default().lookup_icon('edit-copy-symbolic', 64, Gtk.IconLookupFlags.FORCE_SIZE);
    const [icon] = info.load_symbolic(colour, null, null, null);
    const png = GdkPixbuf.Pixbuf.new_from_resource('/org/gtk/libgtk/icons/48x48/status/image-missing.png');
    print(JSON.stringify({loaded: {gtk: Gtk.get_minor_version(), svg: info.get_filename(),
        icon: [icon.get_width(), icon.get_height()], png: [png.get_width(), png.get_height()]}}));
    const box = new Gtk.Box({spacing: 24});
    box.add(Gtk.Image.new_from_pixbuf(icon));
    box.add(Gtk.Image.new_from_pixbuf(png));
    // GTK looks this one up itself, as it does for Mousepad.
    box.add(Gtk.Image.new_from_icon_name('edit-copy-symbolic', Gtk.IconSize.DIALOG));
    // Not "window", which GJS keeps for itself.
    const frame = new Gtk.Window({title: 'setup', default_width: 400, default_height: 300});
    frame.add(box);
    let drawn = false;
    frame.connect_after('draw', () => {
        if (!drawn)
            print(JSON.stringify({drawn: true}));
        drawn = true;
        return false;
    });
    frame.show_all();
    Gtk.main();
}
"""

events = (OUT / "events.jsonl").open("x", encoding="utf8")
seq = 0
running = {}


def log(event, **more):
    global seq
    events.write(json.dumps({"seq": seq, "t": time.monotonic(), "event": event, **more}) + "\n")
    events.flush()
    seq += 1


class Stop(Exception):
    pass


def wait(name, look, limit):
    """What is seen too late does not count, also when one look itself took too long. The time is written as measured."""
    start_, looks = time.monotonic(), 0
    while True:
        looks += 1
        seen = look()
        took = time.monotonic() - start_
        if seen or took > limit:
            in_time = bool(seen) and took <= limit
            log("wait", name=name, ok=in_time, looks=looks, took=took)
            if not in_time:
                raise Stop(name)
            return seen
        time.sleep(0.1)


def start(name, args, env):
    out = (OUT / f"{name}.log").open("xb")
    running[name] = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT, env=env)
    return running[name]


def run(args):
    return subprocess.run(args, check=True, capture_output=True, timeout=20, text=True).stdout


def shell(code):
    """The driver's way to ask GNOME Shell."""
    answer = run(["gdbus", "call", "--session", "--dest", "org.gnome.Shell", "--object-path", "/org/gnome/Shell",
                  "--method", "org.gnome.Shell.Eval", code]).strip()
    worked, _, text = answer.removeprefix("(").removesuffix(")").partition(", ")
    text = ast.literal_eval(text)
    if worked != "true":
        raise RuntimeError(f"Eval: {text}")
    return json.loads(text) if text else None


def picture(name):
    run(["gdbus", "call", "--session", "--dest", "org.gnome.Shell.Screenshot", "--object-path", "/org/gnome/Shell/Screenshot",
         "--method", "org.gnome.Shell.Screenshot.Screenshot", "false", "false", str(OUT / name)])


def main():
    log("begin")
    # What the driver sets before its start, without the lines that turn on Clept's extension.
    for schema, key, value in (("org.gnome.shell", "welcome-dialog-last-shown-version", "'999'"),
                               ("org.gnome.desktop.interface", "enable-hot-corners", "false")):
        run(["gsettings", "set", schema, key, value])
    desktop = {**os.environ, "XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "GNOME"}
    gnome = start("gnome-shell", ["gnome-shell", "--headless", "--unsafe-mode", "--virtual-monitor", "1280x800"],
                  {**desktop, "LIBGL_ALWAYS_SOFTWARE": "1"})
    wait("shell_name", lambda: "true" in run(["gdbus", "call", "--session", "--dest", "org.freedesktop.DBus", "--object-path",
                                              "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.NameHasOwner", "org.gnome.Shell"]), 60)

    def shell_ready():
        with contextlib.suppress(subprocess.SubprocessError, RuntimeError):
            shell("!Main.layoutManager._startingUp && Main.overview.visible && Main.overview.hide()")
            return shell("!Main.layoutManager._startingUp && !Main.overview.visible && Main.modalCount === 0")

    wait("shell_ready", shell_ready, 60)
    log("api", version=run(["gnome-shell", "--version"]).split()[-1],
        context=shell("typeof global.stage.context"), default_backend=shell("typeof imports.gi.Clutter.get_default_backend"))
    # Made as the driver makes it, and never used.
    log("keyboard", made=shell("(() => { const {InputDeviceType, VirtualInputDevice} = imports.gi.Clutter; "
                               "const seat = global.stage.context.get_backend().get_default_seat(); "
                               "globalThis.cleptSetup = seat.create_virtual_device(InputDeviceType.KEYBOARD_DEVICE); "
                               "return globalThis.cleptSetup instanceof VirtualInputDevice "
                               "&& globalThis.cleptSetup.device_type === InputDeviceType.KEYBOARD_DEVICE; })()"))
    picture("screen.png")
    log("screen")

    seen = shell("['DISPLAY', 'WAYLAND_DISPLAY', 'XAUTHORITY'].map(name => [name, imports.gi.GLib.getenv(name)])")
    desktop.update({name: value for name, value in seen if value})
    gtk = start("gtk", ["gjs", "-c", GTK], {**desktop, "GSETTINGS_BACKEND": "memory", "GDK_BACKEND": "wayland"})
    wait("gtk_drawn", lambda: '{"drawn":true}' in (OUT / "gtk.log").read_text(encoding="utf8", errors="replace").splitlines(), 30)
    windows = wait("gtk_window", lambda: shell(
        f"global.get_window_actors().map(a => a.meta_window).filter(w => w.get_pid() === {gtk.pid})"
        ".map(w => ({client: w.get_client_type(), title: w.get_title()}))"), 10)
    time.sleep(5)
    log("gtk_held", windows=windows, alive=gtk.poll() is None)
    picture("window.png")
    log("window")
    log("final", gnome_alive=gnome.poll() is None, gtk_alive=gtk.poll() is None)


status = 1
try:
    main()
    status = 0
except Stop as why:
    log("stopped", why=str(why))
except Exception as why:  # Recorded with its text. The gate stays closed.
    log("stopped", why=f"{type(why).__name__}: {why}", output=str(getattr(why, "stderr", ""))[-2000:])
finally:
    for process in reversed(running.values()):
        process.terminate()
    for process in reversed(running.values()):
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    log("ended", exits={name: process.returncode for name, process in running.items()})
sys.exit(status)
