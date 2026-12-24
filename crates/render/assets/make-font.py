"""Makes geist.ttf, the font of the window's toolbar and overlay, from the
web UI's Geist (npm @fontsource-variable/geist): weight 500, Latin, digits
all as wide as each other (numbers change once a second), no layout tables.

    pip install fonttools brotli
    python make-font.py web/ui/node_modules/@fontsource-variable/geist/files/geist-latin-wght-normal.woff2 geist.ttf
"""

import sys

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

DIGITS = "zero one two three four five six seven eight nine".split()

source, target = sys.argv[1:]
font = instancer.instantiateVariableFont(TTFont(source), {"wght": 500})
font.flavor = None
for table in font["cmap"].tables:
    for value, name in enumerate(DIGITS):
        if ord("0") + value in table.cmap:
            table.cmap[ord("0") + value] = f"{name}.tf"

options = subset.Options()
options.layout_features = []
options.hinting = False
options.notdef_outline = True
options.name_IDs = [0, 1, 2, 13, 14]
wanted = [*range(0x20, 0x7F), *range(0xA0, 0x100), 0x2013, 0x201C, 0x201E, 0x2026]
subsetter = subset.Subsetter(options)
subsetter.populate(unicodes=wanted)
subsetter.subset(font)
font.save(target)
