"""Draws the notifier's icon: a bell sending out waves, on a graphite tile."""
import sys
from PIL import Image, ImageDraw

out = sys.argv[1]
S = 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle([40, 40, S - 40, S - 40], radius=200, fill=(30, 33, 38, 255))
amber = (242, 176, 53, 255)
cx = 512
# bell: dome, skirt, crown and clapper
d.pieslice([cx - 190, 250, cx + 190, 630], 180, 360, fill=amber)
d.rectangle([cx - 190, 440, cx + 190, 640], fill=amber)
d.polygon([(cx - 190, 640), (cx + 190, 640), (cx + 250, 710), (cx - 250, 710)], fill=amber)
d.ellipse([cx - 45, 200, cx + 45, 290], fill=amber)
d.ellipse([cx - 55, 710, cx + 55, 810], fill=amber)
# waves either side
light = (221, 224, 227, 255)
cy = 500
for r in (330, 420):
    d.arc([cx - r, cy - r, cx + r, cy + r], -32, 32, fill=light, width=36)
    d.arc([cx - r, cy - r, cx + r, cy + r], 148, 212, fill=light, width=36)
img.save(f"{out}/icon.png")
for size, name in ((32, "32x32.png"), (128, "128x128.png"), (256, "128x128@2x.png")):
    img.resize((size, size), Image.LANCZOS).save(f"{out}/{name}")
img.save(f"{out}/icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
