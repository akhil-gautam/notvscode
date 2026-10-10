#!/usr/bin/env python3
"""Generate crates/core/fs/data/sbcs/<id>.tsv, the eleven single-byte tables encoding_rs lacks.

`encoding_rs` implements the WHATWG encodings, which map the labels iso-8859-1, iso-8859-9 and
iso-8859-11 to windows-1252, windows-1254 and windows-874 (they differ in the C1 range and a few
letters) and which has no DOS or KOI8-RU/T tables. VS Code (iconv-lite) has all of them, so these
eleven are tables of facts, one file each: 256 lines `byte<TAB>codepoint`, the byte as two
upper-case hex digits and the code point as four to six upper-case hex digits, or `FFFD` when the
byte is undefined in the code page.

Where each table comes from:
  iso88591  Python stdlib codec iso8859_1
  iso88599  Python stdlib codec iso8859_9
  iso885911 Python stdlib codec iso8859_11
  cp437     Python stdlib codec cp437
  cp850     Python stdlib codec cp850
  cp852     Python stdlib codec cp852
  cp857     Python stdlib codec cp857
  cp865     Python stdlib codec cp865
  cp1125    Python stdlib codec cp1125
  koi8t     Python stdlib codec koi8_t
  koi8ru    `iconv -f KOI8-RU -t UTF-16BE`, run over each of the 256 bytes (Python has no KOI8-RU
            codec); a byte iconv refuses is undefined

Mappings are facts; no licence applies. The files are not read from the VS Code bundle: it ships
iconv-lite's own tables, which these agree with (the bundle test pins eleven spot values).

Usage: scripts/gen_sbcs_tables.py [--check] [outdir]
  --check  regenerate in memory and fail when a checked-in file differs
"""
import argparse
import subprocess
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/core/fs/data/sbcs"

PYTHON_CODECS = {
    "iso88591": "iso8859_1",
    "iso88599": "iso8859_9",
    "iso885911": "iso8859_11",
    "cp437": "cp437",
    "cp850": "cp850",
    "cp852": "cp852",
    "cp857": "cp857",
    "cp865": "cp865",
    "cp1125": "cp1125",
    "koi8t": "koi8_t",
}


def from_python(codec):
    rows = []
    for b in range(256):
        try:
            ch = bytes([b]).decode(codec)
            rows.append(ord(ch) if len(ch) == 1 else 0xFFFD)
        except UnicodeDecodeError:
            rows.append(0xFFFD)
    return rows


def from_iconv(name):
    rows = []
    for b in range(256):
        r = subprocess.run(["iconv", "-f", name, "-t", "UTF-16BE"], input=bytes([b]), capture_output=True)
        if r.returncode != 0 or len(r.stdout) != 2:
            rows.append(0xFFFD)
        else:
            rows.append(int.from_bytes(r.stdout, "big"))
    return rows


def render(rows):
    return "".join(f"{b:02X}\t{cp:04X}\n" for b, cp in enumerate(rows))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("outdir", nargs="?", default=str(OUT))
    a = ap.parse_args()
    out = Path(a.outdir)
    tables = {i: from_python(c) for i, c in PYTHON_CODECS.items()}
    tables["koi8ru"] = from_iconv("KOI8-RU")
    bad = 0
    for ident, rows in sorted(tables.items()):
        text = render(rows)
        path = out / f"{ident}.tsv"
        if a.check:
            if not path.exists() or path.read_text() != text:
                print(f"{path} is out of date", file=sys.stderr)
                bad += 1
        else:
            out.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
    if a.check:
        if bad:
            sys.exit("run scripts/gen_sbcs_tables.py")
        print(f"ok: {len(tables)} tables match")
    else:
        print(f"wrote {len(tables)} tables to {out}")


if __name__ == "__main__":
    main()
