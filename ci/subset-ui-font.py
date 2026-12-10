"""Regenerate the bundled static UI font from the pinned Noto Sans SC source."""
from hashlib import sha256
from pathlib import Path
import sys

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

SOURCE_SHA256 = "a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da"
ROOT = Path(__file__).resolve().parents[1]
source = Path(sys.argv[1])
assert sha256(source.read_bytes()).hexdigest() == SOURCE_SHA256, "Unexpected Noto Sans SC source"
font = instantiateVariableFont(TTFont(source, recalcTimestamp=False), {"wght": 400}, inplace=True)
replacements = {
    1: "Toolbox UI SC",
    2: "Regular",
    3: "Toolbox UI SC Regular",
    4: "Toolbox UI SC Regular",
    6: "ToolboxUISc-Regular",
    16: "Toolbox UI SC",
    17: "Regular",
    21: "Toolbox UI SC",
    22: "Regular",
}
for record in font["name"].names:
    if record.nameID in replacements:
        record.string = replacements[record.nameID].encode(record.getEncoding())

characters = set(range(32, 127))
for folder in ("src", "ui"):
    for path in sorted((ROOT / folder).rglob("*")):
        if path.suffix in (".rs", ".slint"):
            characters.update(ord(c) for c in path.read_text(encoding="utf-8") if ord(c) > 127 and c.isprintable())

options = subset.Options()
options.name_IDs = ["*"]
options.name_legacy = True
options.name_languages = ["*"]
options.hinting = False
opts = subset.Subsetter(options=options)
opts.populate(unicodes=characters)
opts.subset(font)
font.save(ROOT / "ui/fonts/ToolboxUISc-Regular.ttf", reorderTables=True)
