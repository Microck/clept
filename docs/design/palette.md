# Palette

Locked on 2026-12-23. The greys are Enquadre's; the turquoise replaces its burgundy.

| Use | Dark | Light |
|---|---|---|
| Selected row, buttons, icon tile | `#02787d` | `#02787d` |
| Text on the turquoise | `#ffffff` | `#ffffff` |
| Text cursor, outlines, links | `#5dcbd1` | `#02787d` |
| Window | `#171719` | `#ffffff` |
| Text | `#fafafa` | `#18181b` |
| Quiet text | `#9696a0` | `#5c5c66` |
| Lines | `#2a2a2e` | `#e4e1e5` |
| Tray icon | `#1f9297` | `#1f9297` |

White on `#02787d` has a contrast of 5.3 to 1. On the dark window `#02787d` has only 3.4 to 1, too
little for text, so text and thin lines there use `#5dcbd1` (9.3 to 1).

The tray icon sits on a taskbar that may be dark or light, so it uses a shade between the two
turquoises that has over 3 to 1 on both.

# Logo

Locked on 2026-12-23: a pile of copies, the front one in a bandit's mask. `assets/mark.svg` is the
logo, `assets/mark-small.svg` the version for 36 px and below, and `assets/make-icons.py` draws the rest.
