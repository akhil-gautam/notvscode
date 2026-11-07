#!/usr/bin/env python3
"""Draw a Codicons glyph as a monochrome SVG.

A font glyph cannot turn in gpui (text takes no transformation), but an SVG can
(`Svg::with_transformation`), so the icons the workbench spins (`$(sync~spin)`) are drawn
from their outline in the upstream font: the same path, in the font's 300-unit em, with the
y axis flipped (the font's ascent is 300 and its descent 0, so the em box is the view box).

Usage: python3 tools/codicon-svg.py NAME CODEPOINT [upstream.ttf] [out.svg]
Example: python3 tools/codicon-svg.py sync 0xEA77
Defaults: assets/fonts/codicon.upstream.ttf -> assets/fonts/codicon-NAME.svg. Needs fontTools
(tested with 4.62). The output is byte-for-byte reproducible.
"""
import sys
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent


def number(v: float) -> str:
    return ("%.2f" % v).rstrip("0").rstrip(".")


def draw(src: Path, codepoint: int) -> str:
    font = TTFont(src)
    em = font["head"].unitsPerEm
    ascent = font["hhea"].ascent
    glyphs = font.getGlyphSet()
    glyph = glyphs[font.getBestCmap()[codepoint]]
    pen = SVGPathPen(glyphs, ntos=number)
    glyph.draw(TransformPen(pen, (1, 0, 0, -1, 0, ascent)))
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {glyph.width} {em}">'
        f'<path d="{pen.getCommands()}"/></svg>\n'
    )


def main() -> None:
    name, codepoint = sys.argv[1], int(sys.argv[2], 16)
    src = Path(sys.argv[3]) if len(sys.argv) > 3 else ROOT / "assets/fonts/codicon.upstream.ttf"
    dst = Path(sys.argv[4]) if len(sys.argv) > 4 else ROOT / f"assets/fonts/codicon-{name}.svg"
    dst.write_text(draw(src, codepoint))
    print(dst)


if __name__ == "__main__":
    main()
