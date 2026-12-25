"""Subsets Inter Regular, Medium and SemiBold for window/src/main.rs.

Needs fonttools (`pip install fonttools`) and the three upstream Inter TTF files (for example from
Rune's crates/rune/assets/Inter-*.ttf.deflate, inflated with zlib, or rsms.me/inter).

    python3 assets/fonts/make-fonts.py <folder-with-upstream-Inter-ttfs>

Inter Regular keeps all Unicode codepoints while dropping unused stylistic sets and TrueType hints
(Rune builds without tt-hinting). Medium and SemiBold are used only for Clept's own headings,
buttons and key caps, so they keep Basic Latin, Latin-1, UI punctuation and macOS/Linux keycap
symbols while preserving full name records (`--name-IDs=*`) for Rune's family lookup.
"""
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent

# Basic Latin, Latin-1 Supplement, UI punctuation and keycap/arrow glyphs used in Medium/SemiBold.
UI_UNICODES = ",".join([
    "U+0020-007E",
    "U+00A0-00FF",
    "U+2013-2014",
    "U+2018-201D",
    "U+2026",
    "U+2190-2193",
    "U+21A9",
    "U+21E5",
    "U+21E7",
    "U+2212",
    "U+2303",
    "U+2318",
    "U+2325-2326",
    "U+232B",
    "U+238B",
])

COMMON = [
    "--layout-features=kern,liga,tnum,calt",
    "--no-hinting",
    "--desubroutinize",
    "--name-IDs=*",
    "--name-legacy",
    "--name-languages=*",
]


def subset(src: Path, dst: Path, unicodes: str) -> None:
    subprocess.run(
        ["pyftsubset", str(src), f"--output-file={dst}", f"--unicodes={unicodes}", *COMMON],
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
