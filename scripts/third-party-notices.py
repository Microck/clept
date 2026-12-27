#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.md: the licences of everything that ends up inside the programs, on every system.

    python3 scripts/third-party-notices.py

Run it after a change of dependencies. The file goes into every download.
"""
import json
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# One file for all systems, so each download names a few parts that only another one contains.
TARGETS = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-unknown-linux-gnu"]
OURS = {"clept", "clept-palette", "clept-window"}


def shipped(target):
    """Every package that is compiled in for that system. Build tools and macros only run on the builder's machine."""
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target], cwd=ROOT))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    found, todo = set(), [id for id, package in packages.items() if package["name"] in OURS]
    while todo:
        id = todo.pop()
        if id in found:
            continue
        found.add(id)
        for dependency in nodes[id]["deps"]:
            macro = any("proc-macro" in built["kind"] for built in packages[dependency["pkg"]]["targets"])
            if not macro and any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                todo.append(dependency["pkg"])
    return {id: packages[id] for id in found if packages[id]["name"] not in OURS}


def licence_files(package):
    """The package's own files, or those of the repository it is part of. With a choice, MIT."""
    if package["repository"] == "https://github.com/madsmtm/objc2":
        # Its packages come without a licence file. This is LICENSE-MIT.txt of that repository.
        return [ROOT / "palette/objc2-license.txt"], True
    folder = Path(package["manifest_path"]).parent
    for place in [folder, *folder.parents]:
        files = sorted(file for file in place.iterdir() if file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING")))
        if files:
            if " OR " in package["license"]:
                files = [file for file in files if "MIT" in file.name.upper()] or files[:1]
            return files, place == folder
        if (place / ".git").exists() or place.name == "src":
            break
    raise SystemExit(f"{package['name']} has no licence file")


texts = {}


def add(name, text):
    texts.setdefault(text.strip().replace("\r\n", "\n"), []).append(name)


parts = {id: package for target in TARGETS for id, package in shipped(target).items()}
rune = None
for package in sorted(parts.values(), key=lambda package: (package["name"], package["version"])):
    files, own = licence_files(package)
    if (package["source"] or "").startswith("git+https://github.com/anomalyco/rune") and not own:
        rune = files[0].parent
        continue
    for file in files:
        add(f"{package['name']} {package['version']}", file.read_text())

# One licence for all of Rune, whose authors wrote Blood too. Their two files are the same.
add("Rune (https://github.com/anomalyco/rune)", (rune / "LICENSE").read_text())
add("Blood's runtime (https://github.com/anomalyco/blood)", (rune / "LICENSE").read_text())
add("Unicode's tables, inside Blood's runtime", (ROOT / "core/unicode-license.txt").read_text())
add("Inter, the font", (ROOT / "assets/fonts/Inter-LICENSE.txt").read_text())
add("Hugeicons, the icons", (ROOT / "assets/icons/hugeicons-license.md").read_text())
add("NSIS installer stub (Windows Setup.exe)", (ROOT / "packaging/windows/nsis-license.txt").read_text())
add("7zDec from the LZMA SDK (Windows Setup.exe)", "LZMA SDK is written and placed in the public domain by Igor Pavlov.")
cursors = (rune / "THIRD_PARTY_NOTICES.md").read_text().split("## 3. Chromium Windows Cursor Bitmaps")[1]
add("Mouse pointers from Chromium, inside Rune", cursors.split("```text\n")[1].split("```")[0])

out = ["# Third-party notices", "", "Clept contains the work of others, under these licences."]
for text, names in sorted(texts.items(), key=lambda entry: entry[1][0].lower()):
    out += ["", "## " + ", ".join(names), "", "```text", text, "```"]
(ROOT / "THIRD-PARTY-NOTICES.md").write_text("\n".join(out) + "\n")
print(f"{len(texts)} licences for {sum(map(len, texts.values()))} parts")
