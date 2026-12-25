"""Finder layout for the release disk image. dmgbuild supplies defines from bundle-macos.sh."""
from pathlib import Path

format = "ULMO"
compression_level = 9
files = [defines["app"]]
symlinks = {"Applications": "/Applications"}
background = str(Path(defines["art"]) / "background.png")
window_rect = ((200, 120), (640, 400))
icon_locations = {"Clept.app": (160, 190), "Applications": (480, 190)}
icon_size = 128
text_size = 13
