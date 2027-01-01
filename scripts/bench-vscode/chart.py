#!/usr/bin/env python3
"""Draws the memory chart of the README from the results: chart.py <results.json> <out dir>"""
import json
import pathlib
import sys

ROWS = (
    ("one-file", "One file of 12,000 lines"),
    ("fifty-tabs", "Fifty files open"),
    ("scroll-code", "Scrolling through 12,000 lines"),
    ("scroll-million", "Scrolling through 1,000,000 lines"),
    ("one-gb", "A file of 1 GB"),
)
MODES = {
    "light": dict(surface="#ffffff", ink="#191919", quiet="#666666", grid="#e4e4e4", bars=("#257de0", "#f47230")),
    "dark": dict(surface="#191919", ink="#efefef", quiet="#9c9c9c", grid="#333333", bars=("#338ced", "#e76624")),
}
WIDTH, LEFT, RIGHT, TOP, BAND, BAR = 860, 250, 70, 92, 62, 18


def draw(medians, vscode, c):
    values = [[medians[k][app]["settled_mb"] for app in ("notvscode", "vscode")] for k, _ in ROWS]
    top = (int(max(map(max, values))) // 500 + 1) * 500
    span, bottom = WIDTH - LEFT - RIGHT, TOP + BAND * len(ROWS)
    x = lambda v: LEFT + span * v / top
    text = lambda px, py, s, fill="ink", size=13, more="": (
        f'<text x="{px:.1f}" y="{py:.1f}" font-size="{size}" fill="{c[fill]}" {more}>{s}</text>'
    )
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {bottom + 40}" width="{WIDTH}" height="{bottom + 40}" role="img" '
        'font-family="-apple-system, BlinkMacSystemFont, Segoe UI, Helvetica, Arial, sans-serif">',
        "<title>Memory used by notvscode and VS Code</title>",
        f'<rect width="{WIDTH}" height="{bottom + 40}" rx="8" fill="{c["surface"]}"/>',
        text(24, 34, "Memory in use, in MB (less is better)", size=16, more='font-weight="600"'),
    ]
    for i, name in enumerate(("notvscode", f"VS Code {vscode}")):
        out.append(f'<rect x="{24 + i * 110}" y="50" width="12" height="12" rx="3" fill="{c["bars"][i]}"/>')
        out.append(text(42 + i * 110, 61, name, "quiet"))
    for tick in range(0, top + 1, 500):
        out.append(f'<path d="M{x(tick):.1f} {TOP}V{bottom}" stroke="{c["grid"]}"/>')
        out.append(text(x(tick), bottom + 20, f"{tick:,}", "quiet", 12, 'text-anchor="middle"'))
    for row, ((_, label), pair) in enumerate(zip(ROWS, values)):
        y = TOP + BAND * row + (BAND - 2 * BAR - 2) / 2
        out.append(text(LEFT - 14, y + BAR + 5, label, more='text-anchor="end"'))
        for i, v in enumerate(pair):
            by, end = y + i * (BAR + 2), x(v)
            out.append(
                f'<path d="M{LEFT} {by}H{end - 4:.1f}q4 0 4 4v{BAR - 8}q0 4 -4 4H{LEFT}z" fill="{c["bars"][i]}"/>'
            )
            out.append(text(end + 7, by + BAR - 4.5, f"{v:,.0f}"))
    return "\n".join([*out, "</svg>", ""])


results = json.loads(pathlib.Path(sys.argv[1]).read_text())
for mode, colors in MODES.items():
    pathlib.Path(sys.argv[2], f"memory-{mode}.svg").write_text(draw(results["medians"], results["vscode"], colors))
