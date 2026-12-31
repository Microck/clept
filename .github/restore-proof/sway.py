"""One row on Sway: slow readers of three pictures, one start of one build. sway.sh starts the desktop.

usage: sway.py <file for the events> <folder with clept and clept-window> <folder that fixtures.py made>
It only presses, reads and writes down what happened, one JSON object a line. judge.py decides.
"""
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

PICTURE = "image/png"
SETTINGS = """hotkey Super+V
paste off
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


class Log:
    def __init__(self, file):
        self.start, self.file, self.lock = time.monotonic(), open(file, "x"), threading.Lock()

    def now(self):
        return (time.monotonic() - self.start) * 1000

    def say(self, what, when=None, **more):
        line = json.dumps({"t": round(self.now() if when is None else when, 3), "what": what, **more})
        with self.lock:
            self.file.write(line + "\n")
            self.file.flush()


def until(what, ready, limit=15.0):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        found = ready()
        if found:
            return found
        time.sleep(0.02)
    raise TimeoutError(f"waited too long for {what}")


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def pipes(pid, mode):
    """The pipes that a process has open for reading (0) or writing (1), once for each descriptor."""
    found = []
    try:
        for entry in os.listdir(f"/proc/{pid}/fd"):
            try:
                match = re.fullmatch(r"pipe:\[(\d+)\]", os.readlink(f"/proc/{pid}/fd/{entry}"))
                flags = re.search(r"^flags:\s+([0-7]+)$", Path(f"/proc/{pid}/fdinfo/{entry}").read_text(), re.M)
            except OSError:
                continue
            if match and flags and int(flags[1], 8) & 3 == mode:
                found.append(int(match[1]))
    except OSError:
        pass
    return found


def group(leader):
    """All processes of a process group."""
    found = []
    for entry in filter(str.isdigit, os.listdir("/proc")):
        try:
            # The name can have spaces and brackets.
            fields = Path(f"/proc/{entry}/stat").read_text().rsplit(")", 1)[1].split()
        except (OSError, IndexError):
            continue
        if int(fields[2]) == leader:
            found.append(int(entry))
    return found


class Clept:
    """The tray, with the events of its data control when it is measured."""

    def __init__(self, log, program, folder, measured):
        self.log, self.program, self.levels, self.writes = log, program, [], 0
        env = {**os.environ, "CLEPT_DIR": str(folder)}
        env.pop("DISPLAY", None)
        self.env = env
        if measured:
            self.raw = open(Path(log.file.name).with_suffix(".wayland"), "xb")
            self.child = subprocess.Popen([program], env={**env, "WAYLAND_DEBUG": "client"}, stderr=subprocess.PIPE)
            self.listener = threading.Thread(target=self.hear, daemon=True)
            self.listener.start()
            threading.Thread(target=self.sample, daemon=True).start()
        else:
            self.child = subprocess.Popen([program], env=env)
        self.window = until("the window's process", self.window_process)
        time.sleep(2)

    def window_process(self):
        out = subprocess.run(["pgrep", "-x", "-P", str(self.child.pid), "clept-window"], capture_output=True, text=True, check=False)
        return int(out.stdout.split()[0]) if out.stdout.split() else None

    def hear(self):
        for line in self.child.stderr:
            at = self.log.now()
            self.raw.write(line)
            self.raw.flush()
            text = line.decode(errors="replace").rstrip("\n")
            if "data_control_source_v1" in text:
                self.log.say("wayland", when=at, line=text)
                self.writes += ".set_selection(" in text

    def sample(self):
        due = time.monotonic()
        while True:
            at = self.log.now()
            try:
                text = Path(f"/proc/{self.child.pid}/smaps_rollup").read_text()
            except OSError:
                return
            found = {name: int(kb) for name, kb in re.findall(r"^(Anonymous|Swap):\s+(\d+) kB$", text, re.M)}
            # Empty once the process ends.
            if len(found) != 2:
                return
            self.log.say("level", when=at, kb=found["Anonymous"], swap=found["Swap"])
            self.levels.append((at, found["Anonymous"]))
            due = max(due + 0.025, time.monotonic())
            # The clock went on since the line above, and a sleep of less than nothing would end this thread.
            time.sleep(max(due - time.monotonic(), 0))

    def still(self):
        """The middle level of 500 ms in which it did not move by more than 1 MB."""
        time.sleep(0.5)

        def quiet():
            start = self.log.now() - 500
            last = sorted(kb for at, kb in self.levels[-40:] if at >= start)
            return (last[len(last) // 2],) if len(last) >= 6 and last[-1] - last[0] <= 1000 else None

        return until("Clept to be quiet", quiet)[0]

    def open(self):
        """A second start asks the first for the list."""
        subprocess.run([self.program], env=self.env, check=True, timeout=15)
        time.sleep(1)

    def quit(self, measured=False):
        subprocess.run([self.program, "quit"], env=self.env, check=True, timeout=15)
        self.child.wait(15)
        until("the window's process to end", lambda: not Path(f"/proc/{self.window}").exists())
        if measured:
            # Its last lines belong to the events too.
            self.listener.join(15)


def press(key):
    subprocess.run(["wtype", "-k", key], check=True, timeout=15)
    time.sleep(0.2)


class Reader:
    """wl-paste, whose output is taken here."""

    def __init__(self, log, clept, name):
        self.log, self.clept, self.name = log, clept, name
        self.child = subprocess.Popen(["wl-paste", "-n", "-t", PICTURE], stdout=subprocess.PIPE, start_new_session=True)
        self.first, self.inode = b"", 0

    def begin(self):
        """Takes 1,000 bytes, and no more until it is told to."""
        while len(self.first) < 1000:
            got = os.read(self.child.stdout.fileno(), 1000 - len(self.first))
            if not got:
                raise EOFError(f"{self.name} ended after {len(self.first)} bytes")
            self.first += got
        time.sleep(0.5)

    def look(self, step, at):
        """Whether the same pipe is open in Clept for writing and in this reader for reading. Only looks."""
        writes = pipes(self.clept.child.pid, 1)
        holders = {pid: pipes(pid, 0) for pid in group(self.child.pid)}
        shared = sorted(set(writes) & {inode for reads in holders.values() for inode in reads})
        self.inode = shared[0] if len(shared) == 1 else 0
        taken = 0
        for pid, reads in holders.items():
            if self.inode in reads:
                # All that this process has read, so not less than what it took from the pipe.
                taken = max(taken, int(re.search(r"^rchar: (\d+)$", Path(f"/proc/{pid}/io").read_text(), re.M)[1]))
        self.log.say("pipe", reader=self.name, step=step, at=at, inode=self.inode, clept_writes=writes.count(self.inode),
                     reader_reads=sum(reads.count(self.inode) for reads in holders.values()), taken=taken)

    def gone(self):
        end = time.monotonic() + 5
        while time.monotonic() < end and self.inode in pipes(self.clept.child.pid, 1):
            time.sleep(0.02)
        self.log.say("pipe-gone", reader=self.name, clept_writes=pipes(self.clept.child.pid, 1).count(self.inode))

    def finish(self):
        """Takes the rest."""
        digest, count = hashlib.sha256(self.first), len(self.first)
        while part := os.read(self.child.stdout.fileno(), 1 << 20):
            digest.update(part)
            count += len(part)
        self.log.say("file", reader=self.name, bytes=count, sha=digest.hexdigest(), exit=self.child.wait(15))

    def kill(self):
        os.killpg(self.child.pid, signal.SIGKILL)
        self.child.wait(15)
        self.child.stdout.close()


def row(log, packaged, payloads, folder):
    # The window must not write its own events between those of the tray, so it gets no WAYLAND_DEBUG.
    program, real = folder / "bin" / "clept", folder / "bin" / "packaged"
    real.mkdir(parents=True)
    shutil.copy2(packaged / "clept", program)
    shutil.copy2(packaged / "clept-window", real / "clept-window")
    wrapper = folder / "bin" / "clept-window"
    wrapper.write_text(f'#!/bin/sh\nunset WAYLAND_DEBUG\nexec "{real}/clept-window" "$@"\n')
    wrapper.chmod(0o755)
    data = folder / "data"
    data.mkdir()
    (data / "settings.txt").write_text(SETTINGS)

    # Clept keeps three copies, and starts again so that nothing of receiving them is left in it.
    pictures = {}
    clept = Clept(log, program, data, measured=False)
    try:
        for at, name in enumerate("abc", 1):
            file = payloads / f"{name}.png"
            pictures[name] = file.read_bytes()
            log.say("seed", clip=name, type=PICTURE, bytes=len(pictures[name]), sha=sha256(pictures[name]))
            with file.open("rb") as source:
                subprocess.run(["wl-copy", "-t", PICTURE], stdin=source, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=30)
            until(f"copy {name} in the history", lambda want=at: len(list((data / "history" / "clips").glob("*.clip"))) == want, 30)
            time.sleep(1)
        subprocess.run(["wl-copy", "--clear"], check=True, timeout=15)
        time.sleep(1)
        clept.quit()
        clept = Clept(log, program, data, measured=True)
        measure(log, clept, pictures)
    finally:
        if clept.child.poll() is None:
            clept.child.kill()
            clept.child.wait()


def measure(log, clept, pictures):
    pid = clept.child.pid
    for name, process in (("clept", pid), ("clept-window", clept.window)):
        log.say("exe", program=name, pid=process, sha=sha256(Path(f"/proc/{process}/exe").read_bytes()))
    names = [pair.split(b"=")[0].decode() for pair in Path(f"/proc/{pid}/environ").read_bytes().split(b"\0")]
    log.say("allocator", set=[name for name in names if name.startswith("MALLOC_") or name == "GLIBC_TUNABLES"])

    # The first opening makes things that stay.
    clept.open()
    press("Escape")
    time.sleep(1)

    def pick(name):
        """The oldest of the three, which is the next one each time, as a picked clip moves to the top."""
        clept.open()
        press("Down")
        press("Down")
        before, writes = clept.still(), clept.writes
        log.say("before", clips=[name], kb=before)
        press("Return")
        until(f"the write of {name}", lambda: clept.writes > writes)
        time.sleep(1)
        out = subprocess.run(["wl-paste", "-l"], capture_output=True, text=True, check=True, timeout=15).stdout
        log.say("listed", clip=name, types=out.split("\n")[:-1])

    def step(name, *waiting):
        clept.still()
        for reader in waiting:
            reader.look(name, "start")
        start = log.now()
        time.sleep(0.5)
        end = log.now()
        for reader in waiting:
            reader.look(name, "end")
        log.say("step", name=name, **{"from": start, "to": end})

    pick("a")
    first = Reader(log, clept, "first")
    first.begin()
    step("a", first)
    pick("b")
    second = Reader(log, clept, "second")
    second.begin()
    step("b", first, second)
    pick("c")
    step("c", first, second)
    third = Reader(log, clept, "third")
    third.finish()
    step("c-read", first, second)
    subprocess.run(["wl-copy"], input=b"from another program", stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=15)
    time.sleep(1)
    step("copied", first, second)
    second.kill()
    second.gone()
    step("closed", first)
    log.say("start-of", reader="second", clip="b", bytes=len(second.first), sha=sha256(second.first), want=sha256(pictures["b"][:1000]))
    first.finish()
    first.gone()
    step("finished")
    clept.quit(measured=True)


def main():
    if os.environ.get("GITHUB_ACTIONS") != "true":
        sys.exit("Only for GitHub's own machines: it takes over the clipboard and presses keys")
    log = Log(sys.argv[1])
    log.say("start", row="sway")
    row(log, Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve(), Path(tempfile.mkdtemp(prefix="restore-sway-")))
    log.say("end")


if __name__ == "__main__":
    main()
