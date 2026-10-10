#!/usr/bin/env python3
"""Generate crates/core/fs/data/encodings.tsv from the VS Code bundle.

The table is `SUPPORTED_ENCODINGS` of workbench.desktop.main.js (1.141.0: the object literal
`vE={utf8:{labelLong:"UTF-8",labelShort:"UTF-8",order:1,alias:"utf8bom",guessableName:"UTF-8"},...}`).
It is located by its first entry, `utf8:{labelLong:`, and read with brace matching; every entry is
`id:{key:value,...}` where a value is a string literal, a number or `!0` (true).

Columns (tab separated, one header line): id, labelLong, labelShort, order, alias, guessableName,
encodeOnly. An absent member is the empty string; encodeOnly is 0 or 1. Rows are sorted by `order`.
The first line is `# rows: N`.

Usage: scripts/gen_encodings.py [--check] [bundle] [out]
  --check  regenerate in memory and fail when the checked-in file differs, or when the table does
           not have the 49 entries with orders 1..49 (needs the VS Code app, like gen_palette_fixture.py)
"""
import argparse
import re
import sys
from pathlib import Path

APP = "/Applications/Visual Studio Code.app/Contents/Resources/app/out"
BUNDLE = APP + "/vs/workbench/workbench.desktop.main.js"
OUT = Path(__file__).resolve().parent.parent / "crates/core/fs/data/encodings.tsv"
COLUMNS = ["id", "labelLong", "labelShort", "order", "alias", "guessableName", "encodeOnly"]


def table_text(s):
    start = s.find("{utf8:{labelLong:")
    if start < 0:
        sys.exit("SUPPORTED_ENCODINGS not found in the bundle")
    depth = 0
    i = start
    while True:
        c = s[i]
        if c == '"':
            i += 1
            while s[i] != '"':
                i += 2 if s[i] == "\\" else 1
        elif c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                return s[start : i + 1]
        i += 1


def parse(text):
    rows = []
    for m in re.finditer(r"([A-Za-z0-9_]+):\{([^{}]*)\}", text[1:-1]):
        entry = {"id": m.group(1)}
        for k, v in re.findall(r'([A-Za-z]+):("(?:[^"\\]|\\.)*"|[0-9]+|!0)', m.group(2)):
            entry[k] = v
        rows.append(entry)
    return rows


def render(rows):
    rows = sorted(rows, key=lambda r: int(r["order"]))
    out = [f"# rows: {len(rows)}", "\t".join(COLUMNS)]
    for r in rows:
        def get(k):
            v = r.get(k, "")
            return v[1:-1] if v.startswith('"') else v

        out.append(
            "\t".join(
                [r["id"], get("labelLong"), get("labelShort"), get("order"), get("alias"),
                 get("guessableName"), "1" if r.get("encodeOnly") == "!0" else "0"]
            )
        )
    return "\n".join(out) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("bundle", nargs="?", default=BUNDLE)
    ap.add_argument("out", nargs="?", default=str(OUT))
    a = ap.parse_args()
    rows = parse(table_text(Path(a.bundle).read_text(encoding="utf-8")))
    orders = sorted(int(r["order"]) for r in rows)
    if len(rows) != 49 or orders != list(range(1, 50)):
        sys.exit(f"expected 49 entries with orders 1..49, found {len(rows)}")
    text = render(rows)
    out = Path(a.out)
    if a.check:
        if not out.exists() or out.read_text(encoding="utf-8") != text:
            sys.exit(f"{out} is out of date: run scripts/gen_encodings.py")
        print(f"ok: {out} matches the bundle ({len(rows)} rows)")
    else:
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(text, encoding="utf-8")
        print(f"wrote {out} ({len(rows)} rows)")


if __name__ == "__main__":
    main()
