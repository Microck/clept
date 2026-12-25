"""Draws every icon file from mark.svg and mark-small.svg. Run it after changing either.

Needs rsvg-convert and Pillow. Both marks sit in a 48 box on a grid of 3 units, so at 16 px a grid
step is one pixel. mark-small.svg has a stepped mask because curves blur there.
"""
import io
import pathlib
import re
import subprocess

from PIL import Image

HERE = pathlib.Path(__file__).parent
TURQUOISE = '#02787d'
# Between the two turquoises of the palette: over 3 to 1 on both a dark and a light taskbar.
TRAY = '#1f9297'


def shapes(name):
    return re.search(r'<svg[^>]*>(.*)</svg>', (HERE / name).read_text(), re.S)[1].strip()


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48">{body}</svg>\n'


def tile(mark, scale):
    edge = 24 - 24 * scale
    return svg(f'<rect width="48" height="48" rx="10.5" fill="{TURQUOISE}"/>'
               f'<g fill="#fff" transform="translate({edge:g} {edge:g}) scale({scale:g})">{mark}</g>')


def picture(source, size):
    png = subprocess.run(['rsvg-convert', '-w', str(size)], input=source.encode(), capture_output=True, check=True)
    return Image.open(io.BytesIO(png.stdout)).convert('RGBA')


def ico(name, pictures):
    # Pillow makes the sizes it is not given by shrinking the largest, so give it every one.
    largest = pictures[-1]
    largest.save(HERE / name, sizes=[p.size for p in pictures], append_images=pictures[:-1])


mark, small = shapes('mark.svg'), shapes('mark-small.svg')
icon = tile(mark, 0.7)
(HERE / 'icon.svg').write_text(icon)
picture(icon, 1024).save(HERE / 'icon-1024.png', optimize=True)

# macOS wants the tile smaller than the picture, with nothing around it.
dock = Image.new('RGBA', (1024, 1024))
dock.paste(picture(icon, 824), (100, 100))
dock.save(HERE / 'icon.icns')

# Scales that keep a grid step at one whole pixel: 14 of 16, 14 of 20 and 14 of 24.
tiny = {16: 1, 20: 0.8, 24: 2 / 3}
ico('icon.ico', [picture(tile(small, tiny[s]), s) for s in tiny]
    + [picture(tile(small, 0.75), 32)] + [picture(icon, s) for s in (40, 48, 64, 256)])

plain = {name: svg(f'<g fill="{TRAY}">{body}</g>') for name, body in (('mark', mark), ('small', small))}
ico('tray.ico', [picture(plain['small' if s <= 36 else 'mark'], s) for s in (16, 20, 24, 28, 32, 36, 40, 48, 64)])
