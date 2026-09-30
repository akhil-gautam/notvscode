#!/usr/bin/env python3
"""Derive assets/fonts/codicon.ttf from the upstream Codicons font.

gpui_macos refuses to load a font without an 'm' glyph ("font 'codicon' has no 'm' character
and was not loaded", gpui_macos text_system.rs `load_family`), and Codicons maps no letters.
This adds one empty glyph named "m" (no outline, the icons' 300-unit advance) and maps U+006D
to it in every Unicode cmap subtable. Nothing else changes: the icons' glyphs and metrics
stay byte-for-byte the upstream's.

Usage: python3 tools/patch-codicon.py [upstream.ttf] [out.ttf]
Defaults: assets/fonts/codicon.upstream.ttf -> assets/fonts/codicon.ttf. Needs fontTools
(tested with 4.62). The output is byte-for-byte reproducible.

It prints the SHA-256 of the font it read and of the one it wrote, in `shasum -a 256` format;
assets/fonts/codicon.sha256 holds those lines, and crates/ui/icons/tests/icons.rs checks the
committed fonts against them.
"""
import hashlib
import sys
from pathlib import Path

from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
GLYPH = "m"
CODEPOINT = 0x6D


def patch(src: Path, dst: Path) -> None:
    # recalcTimestamp=False keeps head.modified, so the output is reproducible.
    # recalcBBoxes=False keeps the glyph headers' bounding boxes: Codicons' say x 0 with a
    # left side bearing of 0, and a rasterizer places the outline at bearing - xMin, so
    # tight boxes would shift every icon left by its real xMin.
    font = TTFont(src, recalcTimestamp=False, recalcBBoxes=False)
    if GLYPH in font.getGlyphOrder():
        raise SystemExit(f"{src} already has a glyph named {GLYPH!r}")
    # Every icon advances one em (300 units); 'm' does too.
    advance = font["head"].unitsPerEm

    font.setGlyphOrder(font.getGlyphOrder() + [GLYPH])
    font["glyf"][GLYPH] = TTGlyphPen(None).glyph()
    font["hmtx"][GLYPH] = (advance, 0)
    font["maxp"].numGlyphs = len(font.getGlyphOrder())
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap[CODEPOINT] = GLYPH
    font["OS/2"].updateFirstAndLastCharIndex(font)

    font.save(dst)


if __name__ == "__main__":
    args = sys.argv[1:]
    src = Path(args[0]) if args else ROOT / "assets/fonts/codicon.upstream.ttf"
    dst = Path(args[1]) if len(args) > 1 else ROOT / "assets/fonts/codicon.ttf"
    patch(src, dst)
    for path in (src, dst):
        print(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}")
