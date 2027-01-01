"""Draw the placeholder application icon: a Fluent-blue rounded square with
"LT" in white. Replace the PNGs with the real artwork when there is some;
cargo-packager makes the .ico and .icns from them.

    python packaging/icons/make_icons.py <path to a TTF for the letters>

Any bold sans TTF works, e.g. Hack-Regular.ttf from the epaint_default_fonts
crate cargo has fetched.
"""

import os
import sys

from PIL import Image, ImageDraw, ImageFont

BLUE = (15, 108, 189, 255)


def draw(size, font_path):
    scale = 4
    big = size * scale
    im = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    pad = big // 16
    d.rounded_rectangle([pad, pad, big - pad, big - pad], radius=big // 5, fill=BLUE)
    font = ImageFont.truetype(font_path, int(big * 0.46))
    box = d.textbbox((0, 0), "LT", font=font)
    w, h = box[2] - box[0], box[3] - box[1]
    d.text(((big - w) / 2 - box[0], (big - h) / 2 - box[1]), "LT", font=font, fill=(255, 255, 255, 255))
    return im.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    here = os.path.dirname(os.path.abspath(__file__))
    for size in (32, 64, 128, 256, 512):
        path = os.path.join(here, "icon-%d.png" % size)
        draw(size, sys.argv[1]).save(path)
        print("wrote", path)
