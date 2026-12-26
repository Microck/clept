"""Inspect native desktop packages on disposable GitHub runners."""

import ctypes
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
EVIDENCE = Path("evidence")


def runner(target):
    host = {"Linux": "linux", "Darwin": "macos"}[platform.system()]
    if (os.getenv("GITHUB_ACTIONS"), os.getenv("RUNNER_ENVIRONMENT")) != ("true", "github-hosted"):
        raise SystemExit("Only run on a disposable GitHub-hosted machine")
    if target != f"{host}-{platform.machine()}" or os.getuid() == 0:
        raise SystemExit(f"Wrong machine or account for {target}")
    return Path(os.environ["RUNNER_TEMP"]) / "applications"


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def inventory(root):
    return [{"path": str(path.relative_to(root)), "bytes": path.stat().st_size, "sha256": digest(path)}
            for path in sorted(root.rglob("*")) if not path.is_symlink() and path.is_file()]


def extract(package, folder):
    run = subprocess.check_call
    if package.suffix == ".dmg":
        mount = folder.parent / "image"
        run(["hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, package])
        try:
            app, = mount.glob("*.app")
            run(["ditto", app, folder / app.name])
        finally:
            run(["hdiutil", "detach", mount])
    elif package.suffix == ".deb":
        run(["dpkg-deb", "--extract", package, folder])
    elif package.suffix == ".AppImage":
        # The launcher itself contains the SquashFS signature. Let the pinned
        # AppImage locate its filesystem without mounting it or starting CopyQ.
        package.chmod(0o700)
        run([package, "--appimage-extract"], cwd=folder.parent, stdout=subprocess.DEVNULL)
        (folder.parent / "squashfs-root").rename(folder)
    else:
        with tarfile.open(package) as archive:
            archive.extractall(folder, filter="data")


def install(name, pin, applications):
    folder = applications / name
    if name == "clept":
        package, = Path("package").glob("clept-*")
    else:
        url = pin["url"]
        package = applications / url.rsplit("/", 1)[1]
        with urllib.request.urlopen(url, timeout=90) as response, package.open("xb") as out:
            shutil.copyfileobj(response, out)
    sha = digest(package)
    if name != "clept" and sha != pin["sha256"]:
        raise ValueError(f"{name}: downloaded bytes differ from the pin")
    extract(package, folder)
    files = inventory(folder)
    if not files:
        raise ValueError(f"{name}: no installed files")
    return {"tool": name, **pin, "package": {"file": package.name, "bytes": package.stat().st_size, "sha256": sha},
            "installed": files}


def permissions():
    if sys.platform != "darwin":
        return {}
    # Preflight only. Never request a permission or change the runner's privacy settings.
    graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    checks = {"capture": graphics.CGPreflightScreenCaptureAccess, "post": graphics.CGPreflightPostEventAccess,
              "accessibility": services.AXIsProcessTrusted}
    for check in checks.values():
        check.restype = ctypes.c_bool
    return {name: check() for name, check in checks.items()}


def inspect(target):
    applications = runner(target)
    applications.mkdir()
    EVIDENCE.mkdir()
    build = json.loads(Path("build.json").read_text())
    access = permissions()
    print("Display permissions", access, flush=True)
    (EVIDENCE / "build.json").write_text(json.dumps({**build, "target": target, "permissions": access}, indent=2))
    report = [f"### Native packages for {target} at {build['head_sha']}", "",
              "| Tool | Download bytes | Extracted bytes |", "|---|---:|---:|"]
    failures = []
    pins = json.loads((HERE / "tools.json").read_text())[target]
    for name, pin in {"clept": {"commit": build["head_sha"]}, **pins}.items():
        try:
            entry = install(name, pin, applications)
            (EVIDENCE / f"{name}.json").write_text(json.dumps(entry, indent=2))
            installed = sum(file["bytes"] for file in entry["installed"])
            report.append(f"| {name} | {entry['package']['bytes']:,} | {installed:,} |")
            print(report[-1], flush=True)
        except (ValueError, OSError, tarfile.TarError, subprocess.CalledProcessError) as error:
            print(f"::error title={name}::{error}", flush=True)
            failures.append(name)
    report.extend(["", "Package sizes only. No timing or memory result was inferred."])
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as out:
        print("\n".join(report), file=out)
    if failures:
        raise SystemExit(f"Missing package evidence for {failures}")


if __name__ == "__main__":
    inspect(sys.argv[1])
