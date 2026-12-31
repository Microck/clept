"""Subsets Inter Regular, Medium and SemiBold for window/src/main.rs.

Needs fonttools (`pip install fonttools`) and the three upstream Inter TTF files in
Rune's crates/rune/assets/ directory.

    python3 assets/fonts/make-fonts.py <folder-with-upstream-Inter-ttfs>

Regular draws clipboard text and app names. Keep its full Unicode coverage, localized forms
and mark positioning. Medium and SemiBold draw only Clept's labels, counts and key caps.
All three keep the name records Rune uses to find the family.
"""
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent

# Printable ASCII and the Mac modifiers ⇧ ⌃ ⌘ ⌥.
UI_UNICODES = "U+0020-007E,U+21E7,U+2303,U+2318,U+2325"

COMMON = [
    "--layout-features=kern,liga,tnum,calt,ccmp,locl,mark,mkmk",
    "--no-hinting",
    "--desubroutinize",
    "--name-IDs=*",
    "--name-legacy",
    "--name-languages=*",
]


def subset(src: Path, dst: Path, unicodes: str) -> None:
    subprocess.run(
        [sys.executable, "-m", "fontTools.subset", str(src), f"--output-file={dst}", f"--unicodes={unicodes}", *COMMON],
        check=True,
    )


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {sys.argv[0]} <folder-with-Inter-ttfs>")
    source = Path(sys.argv[1])
    subset(source / "Inter-Regular.ttf", HERE / "Inter-Regular.ttf", "*")
    subset(source / "Inter-Medium.ttf", HERE / "Inter-Medium.ttf", UI_UNICODES)
    subset(source / "Inter-SemiBold.ttf", HERE / "Inter-SemiBold.ttf", UI_UNICODES)


if __name__ == "__main__":
    main()
