"""Holds Shift while Clept wants to paste, and writes down what the X server says. Judges nothing.

    observer.py --check                 tries the X functions it needs, before Clept is started
    observer.py PACKAGE FOLDER LOG      PACKAGE is the archive and FOLDER where it was unpacked

contract.md says what is watched and why. It presses keys and takes the clipboard, so it runs only on a
GitHub-hosted machine and only in the first attempt.

One connection does everything, so the server puts all of it in one order. python-xlib keeps the order of
events, but not of replies between them. Marks do that: a change of a property on a window of ours, which
comes back as an event.
"""
import hashlib, json, os, secrets, select, subprocess, sys, tempfile, time

from Xlib import X, Xatom, Xutil, display, error
from Xlib.protocol import event, rq

ROUNDS = ["held"] * 2 + ["back"] * 2 + ["long"] * 2 + ["away"] * 5
ENTER, SHIFT, V, SUPER = 36, 50, 55, 133
LIST = "io.github.microck.clept.list"
# Clept's own defaults, as its settings.rs writes them. Without the file it opens as on a first run.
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


class Void(Exception):
    """The round did not go as planned. It is noted, and the next one still comes."""


class ClientIds(rq.ReplyRequest):
    """QueryClientIds of X-Resource 1.2, for one window and its process. python-xlib does not have it."""
    _request = rq.Struct(rq.Card8("opcode"), rq.Opcode(4), rq.RequestLength(), rq.Card32("specs"),
                         rq.Card32("client"), rq.Card32("mask"))
    _reply = rq.Struct(rq.ReplyCode(), rq.Pad(1), rq.Card16("sequence_number"), rq.ReplyLength(), rq.Card32("ids"),
                       rq.Pad(20), rq.Card32("client"), rq.Card32("mask"), rq.Card32("size"), rq.Card32("pid"))


def sha256(path):
    with open(path, "rb") as file:
        return hashlib.sha256(file.read()).hexdigest()


class Observer:
    def __init__(self, log):
        self.log, self.n, self.round = log, 0, 0
        self.d = display.Display()
        self.d.set_error_handler(lambda failed, _request: self.row("xerror", what=type(failed).__name__))
        self.root = self.d.screen().root
        self.atoms, self.names = {}, {}
        # All fixed names first, as an event is written down with the names known by then.
        for name in ("CLIPBOARD", "TARGETS", "TIMESTAMP", "UTF8_STRING", "_NET_ACTIVE_WINDOW", "_NET_CLIENT_LIST"):
            self.atom(name)
        # What the events said last.
        self.focus, self.owner, self.text, self.served = None, None, b"", None
        self.answers, self.marks = set(), set()
        keys = X.KeyPressMask | X.KeyReleaseMask | X.FocusChangeMask
        self.a = self.window(50, 200, keys, "HeldFirst")
        self.b = self.window(300, 200, keys, "HeldSecond")
        # Never shown. It has the marks, the questions and this program's copies.
        self.m = self.window(0, 1, X.PropertyChangeMask, None)
        self.ids = {self.a.id: "A", self.b.id: "B", self.m.id: "M", self.root.id: "root"}
        self.root.change_attributes(event_mask=X.PropertyChangeMask)
        self.d.xfixes_query_version()
        self.d.xfixes_select_selection_input(self.m, self.atom("CLIPBOARD"), 1)
        self.resources = self.d.query_extension("X-Resource").major_opcode

    def show(self):
        for window in (self.a, self.b):
            window.map()
        self.until("both windows", lambda: {self.a.id, self.b.id} <= set(self.property(self.root, "_NET_CLIENT_LIST")), 10)
        # Openbox gives a new window the keyboard. That has to be over before the first round.
        self.listen(1)
        # When the list closes, the server gives keys to the window under the pointer until Openbox chooses one. The
        # pointer is in the middle of the screen, where neither of these is.
        for window in (self.a, self.b):
            at = window.query_pointer()
            if -50 < at.win_x < 250 and -50 < at.win_y < 250:
                raise Void("a pointer away from both windows")

    # ---- the log ------------------------------------------------------------------

    def row(self, kind, /, **what):
        self.log.write(json.dumps({"row": kind, "n": self.n, **what}, separators=(",", ":")) + "\n")
        self.log.flush()
        self.n += 1

    def name(self, window):
        number = getattr(window, "id", window)
        return self.ids.get(number, number)

    def hear(self, e):
        """Writes one event down, and answers a program that wants this one's copy."""
        kind = type(e).__name__
        if e.type in (X.KeyPress, X.KeyRelease):
            self.row("event", type=kind, window=self.name(e.window), code=e.detail, state=e.state, time=e.time, sent=bool(e.send_event))
        elif e.type in (X.FocusIn, X.FocusOut):
            self.row("event", type=kind, window=self.name(e.window), mode=e.mode, detail=e.detail)
            # Not those of a grab, and not those that only tell where the pointer is.
            if e.mode in (X.NotifyNormal, X.NotifyWhileGrabbed) and e.detail < X.NotifyPointer:
                self.focus = self.name(e.window) if e.type == X.FocusIn else None
        elif e.type == X.PropertyNotify:
            name = self.names.get(e.atom)
            if name is None and e.window.id == self.root.id:
                return  # Something else that the window manager says of itself.
            self.row("event", type="Property", window=self.name(e.window), name=name, state=e.state, time=e.time)
            self.marks.add(name)
        elif e.type == X.SelectionNotify:
            name = self.names.get(e.property)
            self.row("event", type="Selection", window=self.name(e.requestor), name=name, selection=self.names.get(e.selection),
                     target=self.names.get(e.target), time=e.time, sent=bool(e.send_event))
            self.answers.add(name)
        elif e.type == X.SelectionRequest:
            self.row("event", type="Request", owner=self.name(e.owner), selection=self.names.get(e.selection), target=self.names.get(e.target))
            self.serve(e)
        elif e.type == X.SelectionClear:
            # The server tells the owner before it that the clipboard is no longer its own (selection.c:183), and
            # XFixes tells the same within that request.
            self.row("event", type="Clear", window=self.name(e.window), selection=self.names.get(e.atom), time=e.time)
        elif kind == "SetSelectionOwnerNotify":
            self.owner = getattr(e.owner, "id", e.owner)
            self.row("event", type="Owner", window=self.name(e.window), selection=self.names.get(e.selection), owner=self.name(e.owner),
                     time=e.timestamp, since=e.selection_timestamp)
        elif e.type == X.MappingNotify:
            self.row("event", type="Mapping")
        else:
            self.row("event", type="Other", what=kind)

    def serve(self, asked):
        targets, text = self.atom("TARGETS"), self.atom("UTF8_STRING")
        put = asked.property or asked.target
        if asked.target == targets:
            asked.requestor.change_property(put, Xatom.ATOM, 32, [targets, text])
        elif asked.target == text:
            asked.requestor.change_property(put, text, 8, self.text)
            self.served = time.monotonic()
        else:
            put = X.NONE
        asked.requestor.send_event(event.SelectionNotify(
            time=asked.time, requestor=asked.requestor, selection=asked.selection, target=asked.target, property=put))
        self.d.flush()

    # ---- waiting ------------------------------------------------------------------

    def listen(self, seconds):
        self.until(None, lambda: False, seconds)

    def until(self, what, ready, seconds=2.0):
        """Hears all events meanwhile. False when it took too long, or Void when `what` names it."""
        end = time.monotonic() + seconds
        while True:
            while self.d.pending_events():
                self.hear(self.d.next_event())
            if ready():
                return True
            left = end - time.monotonic()
            if left <= 0:
                if what:
                    raise Void(what)
                return False
            # Also wakes without an event, as what is in front is asked and not only heard.
            select.select([self.d.fileno()], [], [], min(left, 0.005))

    # ---- asking and doing ----------------------------------------------------------

    def atom(self, name):
        if name not in self.atoms:
            self.atoms[name] = self.d.intern_atom(name)
            self.names[self.atoms[name]] = name
        return self.atoms[name]

    def window(self, left, size, mask, name):
        window = self.root.create_window(left, 50, size, size, 0, X.CopyFromParent, X.InputOutput, X.CopyFromParent, event_mask=mask)
        if name:
            window.set_wm_class(name.lower(), name)
            window.set_wm_name(name)
            window.set_wm_hints(flags=Xutil.InputHint, input=1)
            # Openbox then leaves it where it is.
            window.set_wm_normal_hints(flags=Xutil.USPosition)
        return window

    def property(self, window, name):
        found = window.get_full_property(self.atom(name), X.AnyPropertyType)
        return list(found.value) if found else []

    def active(self):
        return (self.property(self.root, "_NET_ACTIVE_WINDOW") or [0])[0]

    def list_open(self):
        try:
            found = self.d.create_resource_object("window", self.active()).get_wm_class()
        except error.XError:
            return False  # It has just closed.
        return bool(found) and found[1].lower() == LIST  # tests/linux.rs does not look at the case either.

    def mark(self, name):
        """Comes back once the server has handled all that was sent before it."""
        name = f"HELD_{self.round}_{name}"
        self.m.change_property(self.atom(name), Xatom.STRING, 8, b"")
        self.until(f"the mark {name}", lambda: name in self.marks)

    def key(self, code, down):
        self.d.xtest_fake_input(X.KeyPress if down else X.KeyRelease, code)
        self.d.sync()

    def tap(self, *codes):
        for code, down in [(code, True) for code in codes] + [(code, False) for code in reversed(codes)]:
            self.key(code, down)
            self.listen(0.015)

    def bring(self, window):
        """Asks the window manager, as a taskbar does, and waits until the window has the keyboard."""
        name = self.name(window)
        self.root.send_event(event.ClientMessage(window=window, client_type=self.atom("_NET_ACTIVE_WINDOW"), data=(32, [2, 0, 0, 0, 0])),
                             event_mask=X.SubstructureRedirectMask | X.SubstructureNotifyMask)
        self.until(f"{name} in front", lambda: self.focus == name and self.active() == window.id)

    def ask(self, name, target="TIMESTAMP"):
        """Between two marks, so no answer can come before the first, and the server has passed the question on at the
        second. An answer may well come before the second."""
        first, answer = self.atom(f"HELD_{self.round}_{name}_FROM"), self.atom(f"HELD_{self.round}_{name}")
        self.atom(f"HELD_{self.round}_{name}_SENT")  # Now, as asking for a name later would take time between the marks.
        self.m.change_property(first, Xatom.STRING, 8, b"")
        self.m.convert_selection(self.atom("CLIPBOARD"), self.atom(target), answer, X.CurrentTime)
        self.mark(f"{name}_SENT")

    def answered(self, name):
        return f"HELD_{self.round}_{name}" in self.answers

    def answer(self, name):
        self.row("answer", name=f"HELD_{self.round}_{name}", value=(self.property(self.m, f"HELD_{self.round}_{name}") or [0])[0])

    def pid_of(self, window):
        return ClientIds(display=self.d.display, opcode=self.resources, specs=1, client=window, mask=2).pid

    def snapshot(self, name):
        self.mark(f"{name}_FROM")
        focus, active = self.d.get_input_focus().focus, self.active()
        keys = [at * 8 + bit for at, byte in enumerate(self.d.query_keymap()) for bit in range(8) if byte >> bit & 1]
        owner = self.d.get_selection_owner(self.atom("CLIPBOARD"))
        owner = getattr(owner, "id", owner)
        self.row("snapshot", name=f"HELD_{self.round}_{name}", focus=self.name(focus), active=self.name(active), keys=keys,
                 owner=self.name(owner), pid=self.pid_of(owner) if owner else 0)
        self.mark(f"{name}_TO")

    # ---- a round -------------------------------------------------------------------

    def play(self, kind):
        self.mark("BEGIN")
        self.focus_first()
        self.text, self.served = f"held {self.round} {secrets.token_hex(8)}".encode(), None
        self.m.set_selection_owner(self.atom("CLIPBOARD"), X.CurrentTime)
        self.until("Clept to read the copy", lambda: self.served and time.monotonic() - self.served > 0.5, 5)
        self.snapshot("START")
        self.mark("HOTKEY")
        self.tap(SUPER, V)
        self.until("the list", self.list_open, 5)
        self.listen(0.2)
        self.mark("PICK")
        self.key(SHIFT, True)
        self.listen(0.015)
        self.tap(ENTER)
        self.until("A and Clept's copy", lambda: self.focus == "A" and self.owner not in (None, self.m.id) and self.active() == self.a.id)
        self.mark("READY")
        stalled = self.stall()
        self.snapshot("HOLD")
        if kind in ("back", "away"):
            self.bring(self.b)
            self.listen(0.1)
        if kind == "back":
            self.snapshot("VISIT")
            self.bring(self.a)
            self.listen(0.1)
        if kind == "long":
            self.listen(1.45)
        self.snapshot("BEFORE")
        self.mark("UP")
        self.key(SHIFT, False)
        self.until("the late answer", lambda: self.answered(stalled))
        self.answer(stalled)
        self.ask("LAST")
        self.until("the last answer", lambda: self.answered("LAST"))
        self.answer("LAST")
        self.listen(1.1)
        self.snapshot("END")
        self.ask("TEXT", "UTF8_STRING")
        self.until("the text", lambda: self.answered("TEXT"))
        got = self.m.get_full_property(self.atom(f"HELD_{self.round}_TEXT"), X.AnyPropertyType)
        self.row("text", put=self.text.decode(), got=bytes(got.value).decode("utf-8", "replace") if got else "")

    def focus_first(self):
        # B first, so that A gets the keyboard anew in each round.
        self.bring(self.b)
        self.listen(0.1)
        self.bring(self.a)
        self.listen(0.1)

    def stall(self):
        """Asks until Clept leaves a question open, and says which."""
        began = time.monotonic()
        for at in range(1, 100):
            name = f"ASK{at}"
            self.ask(name)
            if time.monotonic() - began > 0.4:
                break
            if not self.until(None, lambda: self.answered(name), 0.11):
                self.mark("STALLED")
                return name
            self.listen(0.01)
        raise Void("a stall")

    def run(self, kind):
        self.round += 1
        programs = self.programs()
        self.row("round", round=self.round, kind=kind, **programs)
        try:
            self.play(kind)
        except Void as why:
            self.row("void", why=str(why))
            # The next round has to begin without held keys.
            self.key(SHIFT, False)
            self.listen(2)
        self.mark("DONE")

    # ---- Clept --------------------------------------------------------------------

    def programs(self):
        """What runs, by process and hash. Clept may replace its window's process between two rounds."""
        windows = []
        for number in filter(str.isdigit, os.listdir("/proc")):
            try:
                with open(f"/proc/{number}/stat") as file:
                    name, rest = file.read().split("(", 1)[1].rsplit(")", 1)
                if name == "clept-window" and int(rest.split()[1]) == self.clept.pid:
                    windows.append([int(number), sha256(f"/proc/{number}/exe")])
            except (FileNotFoundError, ProcessLookupError, PermissionError):
                pass  # It ended while this looked.
        return {"clept": [self.clept.pid, sha256(f"/proc/{self.clept.pid}/exe")], "windows": sorted(windows)}

    def observe(self, package, folder):
        clept, window = (os.path.join(folder, name) for name in ("clept", "clept-window"))
        self.row("start", run=os.environ["GITHUB_RUN_ID"], attempt=os.environ["GITHUB_RUN_ATTEMPT"], commit=os.environ["GITHUB_SHA"],
                 pid=os.getpid(), observer=sha256(__file__), package=sha256(package), clept=sha256(clept), window=sha256(window))
        self.show()
        with tempfile.TemporaryDirectory() as home:
            with open(os.path.join(home, "settings.txt"), "w") as file:
                file.write(SETTINGS)
            env = {**os.environ, "CLEPT_DIR": home}
            env.pop("WAYLAND_DISPLAY", None)
            # Not into the log, where each row is one of ours.
            self.clept = subprocess.Popen([clept], env=env, stdin=subprocess.DEVNULL, stdout=sys.stderr, stderr=sys.stderr)
            try:
                self.until("Clept's window process", lambda: self.programs()["windows"], 15)
                self.listen(0.5)
                for kind in ROUNDS:
                    self.run(kind)
                # Late keys after the last round.
                self.listen(2.1)
                self.round += 1
                self.mark("TAIL")
                self.row("end", alive=self.clept.poll() is None, **self.programs())
                asked = subprocess.run([clept, "quit"], env=env, stdin=subprocess.DEVNULL, stdout=sys.stderr, stderr=sys.stderr, timeout=10).returncode
                self.row("quit", asked=asked, clept=self.clept.wait(10))
            finally:
                if self.clept.poll() is None:
                    self.clept.kill()

    def check(self):
        """All that python-xlib and the server have to do later, without Clept."""
        self.show()
        assert self.pid_of(self.m.id) == os.getpid(), "X-Resource names another process"
        self.mark("CHECK")
        self.focus_first()
        self.text = b"check"
        self.m.set_selection_owner(self.atom("CLIPBOARD"), X.CurrentTime)
        self.until("the owner", lambda: self.owner == self.m.id)
        self.ask("CHECK_TEXT", "UTF8_STRING")
        self.until("the text", lambda: self.answered("CHECK_TEXT"))
        self.key(SHIFT, True)
        assert self.d.query_keymap()[SHIFT // 8] == 1 << SHIFT % 8, "Shift is not down"
        self.bring(self.b)
        self.bring(self.a)
        self.key(SHIFT, False)
        assert not any(self.d.query_keymap()), "a key is still down"
        self.snapshot("CHECK")


def main(arguments):
    wanted = {"GITHUB_ACTIONS": "true", "RUNNER_ENVIRONMENT": "github-hosted", "GITHUB_RUN_ATTEMPT": "1"}
    if any(os.environ.get(name) != value for name, value in wanted.items()):
        sys.exit("This presses keys and takes the clipboard. It runs only on GitHub's own machines, and once.")
    if arguments == ["--check"]:
        Observer(sys.stderr).check()
        return
    package, folder, log = arguments
    with open(log, "x") as file:
        Observer(file).observe(package, folder)


if __name__ == "__main__":
    main(sys.argv[1:])
