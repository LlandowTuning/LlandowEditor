"""Build packaging/fonts/lt-icons.ttf, the icon font used where Segoe MDL2 Assets
is missing (macOS, Linux, a stripped Windows).

The ribbon, the title bar and the map list draw icons as Segoe MDL2 Assets
code points (private use area, U+E700..U+F8FF). Segoe MDL2 Assets ships with
Windows and may not be redistributed, so other systems get this font instead:
glyphs from emoji-icon-font (MIT licence, John Slegers, the same file egui
bundles) placed at the MDL2 code points the app uses. The shapes are not the
same as Windows', but every icon shows something that means the same thing.

    pip install fonttools
    python packaging/fonts/build_icons.py <path to emoji-icon-font.ttf>

emoji-icon-font.ttf is in the epaint_default_fonts crate that cargo has
already fetched: ~/.cargo/registry/src/*/epaint_default_fonts-0.38.0/fonts/.
When an icon is added to chrome.rs or maps_ui.rs, add its code point here and
run this again.
"""

import os
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

# MDL2 code point -> emoji-icon-font code point, with what the app uses it for.
ICONS = {
    0xE9D9: (0x1F527, "app mark (wrench)"),
    0xE8E5: (0x1F5C1, "open"),
    0xE7A7: (0x21BA, "undo"),
    0xE7A6: (0x21BB, "redo"),
    0xE721: (0x1F50D, "find"),
    0xE8AD: (0x2316, "go to address"),
    0xE713: (0x2699, "settings"),
    0xE710: (0x271A, "add"),
    0xE70D: (0x23F7, "down"),
    0xE70E: (0x23F6, "up"),
    0xE9D2: (0x1F4C8, "chart / curve"),
    0xE80A: (0x229E, "table"),
    0xF0E2: (0x2593, "grid"),
    0xEA37: (0x2630, "list"),
    0xE8F1: (0x2B0C, "differences"),
    0xE8EF: (0x1F5A9, "calculator / value"),
    0xE70F: (0x270F, "edit"),
    0xE72B: (0x2B05, "back"),
    0xE72A: (0x27A1, "next"),
    0xE8B7: (0x1F5C0, "folder"),
    0xE8A5: (0x1F5B9, "document"),
    0xE946: (0x1F4A1, "information"),
    0xE7E8: (0x23CF, "exit"),
    0xE765: (0x2328, "keyboard"),
    0xE71C: (0x23F7, "filter"),
    0xE895: (0x1F503, "sync"),
    0xE74E: (0x1F4BE, "save"),
    0xE921: (0x2796, "minimise"),
    0xE922: (0x2610, "maximise"),
    0xE923: (0x25A3, "restore"),
    0xE8BB: (0x2716, "close"),
    0xE8A3: (0x1F50E, "zoom in"),
    0xE71F: (0x2796, "zoom out"),
    0xE81C: (0x1F553, "history"),
    0xE838: (0x1F5C1, "open folder"),
    0xE7B8: (0x1F4BC, "pack"),
    0xE8F4: (0x1F5C0, "new folder"),
    0xE970: (0x23F5, "chevron right"),
    0xE96E: (0x23F7, "chevron down"),
    0xE73E: (0x2714, "check"),
    0xE804: (0x1F697, "vehicle"),
    0xE945: (0x26A1, "engine"),
    0xE950: (0x1F4BB, "ECU"),
    0xE77B: (0x1F464, "client"),
    0xE896: (0x1F4E5, "import"),
    0xE723: (0x1F4CE, "linked file"),
    0xE70B: (0x1F5CB, "notes"),
    0xE7BA: (0x26A0, "warning"),
    0xE74D: (0x1F5D1, "delete"),
    0xE78B: (0x1F5D7, "new window"),
    0xE72C: (0x27F2, "refresh"),
    0xE787: (0x1F4C5, "date"),
    0xE738: (0x2796, "less"),
}

NAME = "LT Icons"


def main(source):
    here = os.path.dirname(os.path.abspath(__file__))
    font = TTFont(source)
    cmap = font.getBestCmap()
    missing = sorted({src for src, _ in ICONS.values() if src not in cmap})
    if missing:
        sys.exit("not in the source font: " + ", ".join("U+%04X" % m for m in missing))

    options = subset.Options()
    options.hinting = False
    options.desubroutinize = True
    options.name_IDs = ["*"]
    options.notdef_outline = True
    sub = subset.Subsetter(options)
    sub.populate(unicodes=sorted({src for src, _ in ICONS.values()}))
    sub.subset(font)

    # Point the MDL2 code points at the kept glyphs, and drop the originals.
    glyphs = font.getBestCmap()
    mapping = {mdl2: glyphs[src] for mdl2, (src, _) in ICONS.items()}
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap = dict(mapping) if table.format != 4 or max(mapping) <= 0xFFFF else {}
    font["cmap"].tables = [t for t in font["cmap"].tables if t.isUnicode() and t.cmap]

    # A modified font gets its own name.
    for rec in font["name"].names:
        if rec.nameID in (1, 4, 16, 21):
            rec.string = NAME
        elif rec.nameID == 6:
            rec.string = NAME.replace(" ", "")
        elif rec.nameID == 3:
            rec.string = NAME + " (built from emoji-icon-font)"
    os2 = font["OS/2"]
    os2.usFirstCharIndex = min(mapping)
    os2.usLastCharIndex = max(mapping)

    out = os.path.join(here, "lt-icons.ttf")
    font.save(out)
    print("wrote %s: %d icons, %d bytes" % (out, len(mapping), os.path.getsize(out)))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
