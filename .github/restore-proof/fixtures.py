"""The clips of the proof, the same bytes on every machine. inputs.json has their sizes and hashes.

usage: fixtures.py <new folder>   writes them and ends with 1 when one is not the pinned one
"""
import functools
import hashlib
import json
import struct
import sys
import zlib
from pathlib import Path

WIDTH, HEIGHT = 5120, 2880
PART = 256 * 1024


def picture(name):
    """A valid PNG of noise, stored as it is, so nothing on the way can make it small: N is about 44.2 MB."""
    line = WIDTH * 3
    noise = hashlib.shake_128(f"restore {name}".encode()).digest(line * HEIGHT)
    # Every line begins with its filter, which is none.
    rows = b"".join(b"\0" + noise[at:at + line] for at in range(0, len(noise), line))
    # Written out here, as the blocks that zlib makes depend on its version.
    blocks = [b"\x78\x01"]
    for at in range(0, len(rows), 65535):
        block = rows[at:at + 65535]
        blocks += [struct.pack("<BHH", at + 65535 >= len(rows), len(block), 65535 - len(block)), block]
    blocks.append(struct.pack(">I", zlib.adler32(rows)))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", b"".join(blocks)) + chunk(b"IEND", b"")


def text(name, length):
    return (f"{name} " * length)[:length].encode()


@functools.cache
def make(file):
    name, _, kind = file.partition(".")
    if kind == "png":
        return picture(name)
    if kind == "html":
        return b"<b>" + make("rich.txt") + b"</b>"
    # At the size from which X11 gets parts, one byte more, and a short one.
    return text(name, {"part": PART, "more": PART + 1, "rich": 4096}[name])


FILES = ("a.png", "b.png", "c.png", "part.txt", "more.txt", "rich.txt", "rich.html")


def facts(file):
    return {"bytes": len(make(file)), "sha": hashlib.sha256(make(file)).hexdigest()}


if __name__ == "__main__":
    PINS = json.loads((Path(__file__).resolve().parent / "inputs.json").read_text())["fixtures"]
    FOLDER = Path(sys.argv[1])
    FOLDER.mkdir()
    for FILE in FILES:
        if facts(FILE) != PINS[FILE]:
            sys.exit(f"{FILE} is {facts(FILE)} and has to be {PINS[FILE]}")
        (FOLDER / FILE).write_bytes(make(FILE))
        print(FILE, PINS[FILE])
