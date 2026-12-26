"""Draws icon.ico, and icon.png for the installer. Needs Pillow. Run it again only when the drawing changes."""

from pathlib import Path

from PIL import Image, ImageDraw

UNIT = 32  # The drawing is in 32nds of its width, like the icon by the clock in src/tray.rs.
SCALE = 64
PANES = [(6, 6, 9, 20), (17, 6, 9, 9), (17, 17, 4, 9), (22, 17, 4, 9)]

big = Image.new("RGBA", (UNIT * SCALE, UNIT * SCALE))
draw = ImageDraw.Draw(big)
draw.rounded_rectangle((SCALE, SCALE, 31 * SCALE - 1, 31 * SCALE - 1), 7 * SCALE, "#20302c")
for x, y, w, h in PANES:
    box = (x * SCALE, y * SCALE, (x + w) * SCALE - 1, (y + h) * SCALE - 1)
    draw.rounded_rectangle(box, 1.5 * SCALE, "#ffffff")

sizes = [16, 20, 24, 32, 40, 48, 64, 256]
images = [big.resize((n, n), Image.Resampling.LANCZOS) for n in sizes]
images[-1].save(
    Path(__file__).with_name("icon.ico"),
    sizes=[(n, n) for n in sizes],
    append_images=images[:-1],
)
images[-1].save(Path(__file__).with_name("icon.png"))
