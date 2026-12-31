"""Drive the installed applications on a fresh GitHub-hosted desktop."""

import ctypes
import hashlib
import json
import os
import platform
import secrets
import signal
import subprocess
import sys
import tempfile
import time
import traceback
from pathlib import Path

from packages import EVIDENCE, HERE, runner

sys.path.insert(0, str(HERE.parent))
import gate
from report import compare, measured, previous

MAC = sys.platform == "darwin"
TIMER = "clept-bench"
PLAN = gate.PLAN
PROGRAMS = {
    "clept": ("*/bin/clept", "clept"),
    "copyq": ("AppRun", "CopyQ"),
    "clipboardx": ("clipboardx", "ClipboardX"),
    "ecopaste": ("opt/ecopaste/EcoPaste", "EcoPaste"),
    "ropy": ("*/ropy", "ropy"),
}


def settings(name, home, count):
    """Use the Windows roster's documented limits and search steps on the native packages."""
    tool = gate.load(gate.TOOLS)["tools"][name]
    items = max(count, tool["items"])
    keys, focus, pick = tool["keys"], tool["focus"], tool["pick"]
    dismiss = "escape"
    if name == "clept":
        keys = "ctrl+alt+v" if MAC else "super+v"
    elif MAC and name == "clipboardx":
        keys = "cmd+shift+v"
    elif MAC and name == "copyq":
        keys = "cmd+shift+e"
        tool["changed"][0] = "Show/hide main window uses Cmd+Shift+E."
    elif not MAC and name == "clipboardx":
        tool["changed"].append("Open in the centre and hide on blur instead of docking a strip on the right.")
        focus = "click@740x343,ctrl+a,backspace"
        dismiss = keys
    if MAC:
        focus = focus.replace("ctrl+", "cmd+")

    config = home / ("Library/Application Support" if MAC else ".config")
    data = home / ("Library/Application Support" if MAC else ".local/share")
    paths = {"clept": home / "clept", "copyq": config / "copyq", "ropy": config / "ropy",
             "clipboardx": data / ("ClipboardX" if MAC else "clipboardx")}
    for path, template in tool.get("files", {}).items():
        value = template.replace("{items}", str(items)).replace("Win+V", "Ctrl+Option+V" if MAC else "Super+V")
        if MAC and name == "copyq":
            value = value.replace("ctrl+shift+f10", "ctrl+shift+e")
        elif not MAC and name == "clipboardx":
            value = 'blur_behavior = "auto_hide"\npopup_position = "screen_center"\n' + value
        dest = paths[name] / path.split("\\")[-1]
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(value)
    env = {key: os.environ[key] for key in ("PATH", "USER", "LOGNAME", "TMPDIR", "LANG", "DISPLAY", "XAUTHORITY",
                                            "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "XDG_SESSION_TYPE") if key in os.environ}
    env.update(HOME=str(home), CLEPT_DIR=str(paths["clept"]), COPYQ_SETTINGS_PATH=str(config))
    if MAC and name == "copyq":
        env.update(COPYQ_CLIPBOARD_MONITOR_INTERVAL_MS="100", COPYQ_CLIPBOARD_MONITOR_TOLERANCE_MS="0")
        tool["changed"].append("Poll the pasteboard every 100 ms with zero tolerance to keep up with 300 ms copies.")
    elif MAC and name == "ecopaste":
        pick = "ctrl+shift+c"
        tool["changed"] = ["Ctrl+Shift+C copies the selected item while Cmd+C belongs to the search field."]
        env["ECOPASTE_HOME"] = str(home)
        settings_file = home / "prod/config/settings.json"
        settings_file.parent.mkdir(parents=True)
        binding = {"enabled": True, "keys": "Control+Shift+C"}
        settings_file.write_text(json.dumps({"shortcuts": {"window": {"copy": binding}}}))
    if not MAC:
        env.update(XDG_CONFIG_HOME=str(config), XDG_DATA_HOME=str(data), XDG_CACHE_HOME=str(home / ".cache"))
    return tool, items, [keys, focus, pick, dismiss, count], env


def keychain(home, env):
    path = home / "Library/Keychains/login.keychain-db"
    path.parent.mkdir(parents=True, exist_ok=True)
    password = secrets.token_hex()
    for args in (["create-keychain", "-p", password], ["set-keychain-settings", "-lut", "21600"],
                 ["unlock-keychain", "-p", password], ["list-keychains", "-d", "user", "-s"],
                 ["default-keychain", "-d", "user", "-s"]):
        if subprocess.call(["security", *args, path], env=env):
            raise RuntimeError(f"Failed to prepare disposable keychain at {args[0]}")
    return path


def processes(folder):
    """Follow children too, including a helper whose binary is a system library."""
    parents = {}
    paths = {}
    lib = ctypes.CDLL("/usr/lib/libproc.dylib") if MAC else None
    for line in subprocess.check_output(["ps", "-ax", "-o", "pid=,ppid="], text=True).splitlines():
        pid, parent = map(int, line.split())
        if MAC:
            path = ctypes.create_string_buffer(4096)
            if lib.proc_pidpath(pid, path, len(path)) <= 0:
                continue
            path = Path(os.fsdecode(path.value))
        else:
            try:
                path = Path(f"/proc/{pid}/exe").readlink()
            except OSError:
                continue
        parents[pid] = parent
        paths[pid] = path
    owned = {pid for pid, path in paths.items() if path.is_relative_to(folder)}
    while more := {pid for pid, parent in parents.items() if parent in owned} - owned:
        owned.update(more)
    return {pid: paths[pid].name for pid in owned}


def memory(pid):
    if MAC:
        # Apple's rusage_info_v0 starts with a 16-byte UUID and ten u64 fields.
        usage = (ctypes.c_uint64 * 12)()
        if ctypes.CDLL("/usr/lib/libproc.dylib").proc_pid_rusage(pid, 0, ctypes.byref(usage)):
            raise OSError(f"Cannot read physical footprint for {pid}")
        return usage[9]
    lines = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
    return sum(int(line.split()[1]) * 1024 for line in lines if line.startswith(("Private_Clean:", "Private_Dirty:")))


def samples(folder, out, name):
    with (out / f"{name}.jsonl").open("w") as stream:
        for i in range(PLAN[name]):
            live = processes(folder)
            gate.require(live, f"{folder.name} exited during {name}")
            sizes = {pid: memory(pid) for pid in live}
            gate.require(all(sizes.values()), f"Missing memory sample for {live}")
            print(json.dumps({"run": i, "processes": len(live), "bytes": sizes, "mib": sum(sizes.values()) / 2**20}),
                  file=stream, flush=True)
            time.sleep(5)


def timer(folder, out, programs, command, *args):
    print(folder.name, command, *args, flush=True)
    exe = Path(os.environ["RUNNER_TEMP"]) / TIMER
    with subprocess.Popen([exe, command, *map(str, args)], cwd=out, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        rows = []
        owners = {}
        with (out / f"{command}.jsonl").open("w") as stream:
            for line in child.stdout:
                row = json.loads(line)
                if "owner" in row:
                    # Check the process while its window still exists. Some helpers
                    # exit on dismissal, before the final trial row reaches the pipe.
                    owners = {child.pid: TIMER} if command == "floor" else processes(folder)
                    if command != "floor":
                        programs.update(owners.values())
                    child.stdin.write(f"{row['owner']}\n")
                    child.stdin.flush()
                    continue
                if "pid" in row:
                    row["top"] = owners.get(row["pid"], "unknown")
                    owners = {}
                print(json.dumps(row), file=stream, flush=True)
                print(row, flush=True)
                rows.append(row)
        if child.wait():
            raise RuntimeError(f"Timer failed during {command}")
    return rows


def machine(target):
    def output(*args):
        return subprocess.check_output(args, text=True).strip()

    if MAC:
        cpu = output("sysctl", "-n", "machdep.cpu.brand_string")
        ram = int(output("sysctl", "-n", "hw.memsize"))
        system = platform.mac_ver()[0]
        graphics = [item["sppci_model"] for item in json.loads(output("system_profiler", "SPDisplaysDataType", "-json"))["SPDisplaysDataType"]]
    else:
        cpu = next(line.split(":", 1)[1].strip() for line in output("lscpu").splitlines() if line.startswith("Model name:"))
        ram = os.sysconf("SC_PHYS_PAGES") * os.sysconf("SC_PAGE_SIZE")
        system = platform.freedesktop_os_release()["PRETTY_NAME"]
        graphics = [output("glxinfo", "-B").split("OpenGL renderer string: ")[1].splitlines()[0]]
    sources = hashlib.sha256()
    for path in [HERE / "timer.rs", HERE / ("macos.m" if MAC else "x11.c"), HERE / "measure.py",
                 HERE / "packages.py", HERE.parent / "timer/src/judge.rs", gate.TOOLS]:
        sources.update(path.name.encode() + b"\0" + path.read_bytes())
    display = json.loads(output(Path(os.environ["RUNNER_TEMP"]) / TIMER, "display"))
    return {"target": target, "system": system, "cpu": cpu, "logical": os.cpu_count(),
            "memory_gib": round(ram / 2**30), "graphics": graphics, "display": display, "sources": sources.hexdigest()}


def exercise(applications, name, count, environment, check):
    folder = (applications / name).resolve()
    out = EVIDENCE / name
    out.mkdir()
    (out / "environment.json").write_text(json.dumps(environment, indent=2))
    home = Path(tempfile.mkdtemp(dir=os.environ["RUNNER_TEMP"]))
    tool, items, steps, env = settings(name, home, count)
    linux, mac = PROGRAMS[name]
    exe, = folder.glob(f"*.app/Contents/MacOS/{mac}" if MAC else linux)
    arguments = tool.get("arguments", "").split()
    if MAC:
        # Launch Services gives a menu bar app its normal scheduling. A direct
        # child of the Actions shell can sleep through the next clipboard write.
        command = ["/usr/bin/open", "-n", "-W", "--stdout", (out / "stdout.log").resolve(),
                   "--stderr", (out / "stderr.log").resolve()]
        for key, value in env.items():
            command.extend(["--env", f"{key}={value}"])
        command.append(exe.parents[2])
        if arguments:
            command.extend(["--args", *arguments])
    else:
        command = [exe, *arguments]
    log = (out / "app.log").open("ab")
    children = []
    programs = set()

    def start():
        process = subprocess.Popen(command, cwd=folder, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        children.append(process)
        time.sleep(10 if check else 20)
        gate.require(processes(folder), f"{name} exited with {process.poll()}")
        if check and name == "copyq":
            for args in (["info", "config"], ["config", "maxitems"], ["size"]):
                subprocess.run([exe, *args], cwd=folder, env=env, check=True, timeout=30, stdout=log, stderr=subprocess.STDOUT)

    def stop():
        if "quit" in tool and processes(folder):
            subprocess.run([exe, tool["quit"]], cwd=folder, env=env, check=True, timeout=60, stdout=log, stderr=subprocess.STDOUT)
            end = time.monotonic() + 60
            while processes(folder) and time.monotonic() < end:
                time.sleep(0.2)
            gate.require(not processes(folder), f"{name} did not save and quit")
        for pid in processes(folder):
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        for child in children:
            child.wait(timeout=10)
        time.sleep(1)
        gate.require(not processes(folder), f"{name} is still running")

    def run(command, *args):
        return timer(folder, out, programs, command, *args)

    if not check or name == "clept":
        tests = run("selftest")
        floor = run("floor", "ctrl+shift+k", "-", "-", "escape", count, PLAN["opens"])
        gate.require(len(tests) == gate.SELFTESTS and all(row["passed"] for row in tests), "Timer failed its self-test")
        gate.times({"trials": {"floor": floor}}, "floor", PLAN["opens"], {TIMER})
    if MAC:
        login = keychain(home, env)
        subprocess.run(["pbcopy"], input=b"", check=True)
    try:
        start()
        run("fill", count, PLAN["gap_ms"])
        time.sleep(10)
        stop()
        start()
        if not check:
            time.sleep(PLAN["idle_seconds"])
            samples(folder, out, "idle")
        opened = run("open", *steps, 2 if check else PLAN["opens"])
        searched = run("search", *steps, 2 if check else PLAN["searches"])
        if not check:
            time.sleep(20)
            samples(folder, out, "used")
        recall = run("recall", *steps, 2 if check else gate.RECALLS)
    finally:
        try:
            stop()
        finally:
            log.close()
            if MAC:
                subprocess.run(["security", "delete-keychain", login], env=env, check=True)

    if check:
        check_run = {"trials": {"open": opened, "search": searched}}
        for trial in check_run["trials"]:
            gate.times(check_run, trial, 2, {program.lower() for program in programs})
        gate.require(len(recall) == 2 and all(row["found"] for row in recall), f"{name} did not retain both test clips")
        return
    info = gate.load(EVIDENCE / f"{name}.json")
    info.update(schema=1, count=count, plan=PLAN, items=items, keys=steps[0], focus=steps[1], pick=steps[2],
                dismiss=steps[3], processes=sorted(programs), changed=tool["changed"])
    if name == "clept":
        history = Path(env["CLEPT_DIR"]) / "history"
        info["saved"] = sum(1 for _ in history.glob("*/*.clip"))
        print(f"Clept retained {info['saved']} of {count} copies after restart")
    (out / "run.json").write_text(json.dumps(info, indent=2))
    print(measured(gate.read_run(out), name, environment, count), flush=True)


def main(target, mode, requested, rivals):
    applications = runner(target)
    count = int(requested)
    gate.require(count in (500, 9000), "Unknown history length")
    gate.require(mode in ("check", "measure"), "Unknown mode")
    build = gate.load(EVIDENCE / "build.json")
    gate.require(all(build["permissions"].values()), "Screen or keyboard access unavailable")
    environment = machine(target)
    print(environment, flush=True)
    pins = gate.load(HERE / "tools.json")[target]
    check = mode == "check"
    covered = not check and previous(environment, count, pins)
    field = [*pins, "clept"] if rivals == "true" and not covered else ["clept"]
    if MAC:
        # Ropy's System Events prompt can outlive the app and obscure the next recording.
        field.sort(key=lambda name: name == "ropy")
    failed = []
    for name in field:
        try:
            exercise(applications, name, 20 if check else count, environment, check)
        except Exception:
            failed.append(name)
            traceback.print_exc()
            if processes((applications / name).resolve()):
                raise RuntimeError(f"Cannot isolate the next tool after {name}")
    if failed:
        raise SystemExit(f"NOT COMPARED. Incomplete evidence for {failed}")
    if check:
        print("Desktop controls checked. This setup check supplies no benchmark results.")
    else:
        raise SystemExit(compare(EVIDENCE, count, pins))


if __name__ == "__main__":
    main(*sys.argv[1:])
