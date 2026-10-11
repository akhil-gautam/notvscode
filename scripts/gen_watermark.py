#!/usr/bin/env python3
"""Extract the empty-editor watermark's tables and CSS from VS Code's bundle.

    scripts/gen_watermark.py [--check]

Writes `crates/ui/shell/data/watermark.tsv` (the entries of `EditorGroupWatermark`: which list
(`window` = the empty-window list, `folder` = the list when a folder is open, `filler` = the
entries that fill a list up to MINIMUM_ENTRIES), the command id, the label from the bundle's
nls table, the platform: `all`, `mac` or `other`, and the native `when` clause, empty when it has
none) and
`crates/ui/shell/tests/fixtures/watermark-css.txt` (every rule of workbench.desktop.main.css
whose selector names `editor-group-watermark`, one per line, whitespace normalised). The bundle
is only read. `--check` fails when the checked-in files differ.
"""
import json
import re
import sys
from pathlib import Path

APP = "/Applications/Visual Studio Code.app/Contents/Resources/app"
JS = APP + "/out/vs/workbench/workbench.desktop.main.js"
CSS = APP + "/out/vs/workbench/workbench.desktop.main.css"
NLS = APP + "/out/nls.messages.json"
ROOT = Path(__file__).resolve().parent.parent
TSV = ROOT / "crates/ui/shell/data/watermark.tsv"
CSS_OUT = ROOT / "crates/ui/shell/tests/fixtures/watermark-css.txt"


def entries(js, nls):
    cls = js.index("MINIMUM_ENTRIES=3")
    # The entry objects and the lists are declared just before the class.
    head = js[max(0, cls - 4000) : cls]
    objs = {
        m.group(1): (m.group(3), nls[int(m.group(2))], native_when(m.group(0), head, m.end()))
        for m in re.finditer(r'([\w$]+)=\{text:d\((\d+),null\),id:"([^"]+)"', head)
    }
    lists = {}
    for m in re.finditer(r"(?<![\w$.])([\w$]+)=(Hi\()?\[", head):
        i = m.end() - 1
        depth = 0
        for j in range(i, len(head)):
            depth += (head[j] == "[") - (head[j] == "]")
            if depth == 0:
                lists[m.group(1)] = head[i + 1 : j]
                break
    # `render()` picks the lists: a window with a folder uses Msn (the second), without Rsn.
    render = js[js.index("render(){if(this.enabled=", cls) :][:700]
    pick = re.search(r"filterEntries\(this\.workbenchState!==1\?([\w$]+):([\w$]+)\)", render)
    with_folder, without_folder = pick.group(1), pick.group(2)
    filler = re.search(r"let n=this\.filterEntries\(([\w$]+)\)", render).group(1)

    def expand(expr):
        """Tokens of a list expression: (name, platform)."""
        out = []
        for part in split_top(expr):
            part = part.strip()
            if part.startswith("..."):
                rest = part[3:]
                m = re.fullmatch(r"([\w$]+)&&!([\w$]+)\?\[([^\]]*)\]:\[([^\]]*)\]", rest)
                if m:
                    out += [(n.strip(), "mac") for n in m.group(3).split(",")]
                    out += [(n.strip(), "other") for n in m.group(4).split(",")]
                elif rest in lists:
                    out += expand(lists[rest])
                else:
                    raise SystemExit(f"unreadable list element {part!r}")
            else:
                m = re.fullmatch(r"([\w$]+)&&!([\w$]+)\?([\w$]+):void 0", part)
                if m:
                    out.append((m.group(3), "mac"))
                else:
                    out.append((part, "all"))
        return out

    rows = []
    for list_name, var in (("window", without_folder), ("folder", with_folder), ("filler", filler)):
        for name, platform in expand(lists[var]):
            cid, label, when = objs[name]
            rows.append((list_name, cid, label, platform, when))
    return rows


def native_when(_match, head, end):
    """The `native` clause of the entry object that starts before `end`: `when:{native:X,web:X}`
    only (an entry whose clause is for `web` alone has none here)."""
    body = head[end : head.index("}", end) + 12]
    m = re.search(r"when:\{native:([\w$]+)", body)
    if not m:
        return ""
    name = m.group(1)
    d = re.search(r"(?<![\w$.])" + re.escape(name) + r"=T\.and\((.*?)\),[\w$]+=\{", head)
    if not d:
        raise SystemExit(f"unreadable when {name}")
    terms = re.findall(r'T\.equals\("([^"]+)",!([01])\)', d.group(1))
    return " && ".join(f"{k} == {'false' if v == '1' else 'true'}" for k, v in terms)


def split_top(s):
    parts, depth, cur = [], 0, ""
    for c in s:
        if c in "[(":
            depth += 1
        elif c in "])":
            depth -= 1
        if c == "," and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += c
    if cur.strip():
        parts.append(cur)
    return parts


def css_rules(css):
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    out = []
    for m in re.finditer(r"([^{}]*editor-group-watermark[^{}]*)\{([^{}]*)\}", css):
        selector = re.sub(r"\s+", " ", m.group(1)).strip()
        body = ";".join(p.strip() for p in m.group(2).split(";") if p.strip())
        out.append(f"{selector}{{{body}}}")
    return out


def main():
    nls = json.loads(Path(NLS).read_text())
    js = Path(JS).read_text(encoding="utf8")
    tsv = "# Generated by scripts/gen_watermark.py from VS Code's EditorGroupWatermark. Do not edit.\n"
    tsv += "# list\tid\tlabel\tplatform\twhen\n"
    tsv += "".join("\t".join(r) + "\n" for r in entries(js, nls))
    css = "\n".join(css_rules(Path(CSS).read_text(encoding="utf8"))) + "\n"
    if "--check" in sys.argv:
        if TSV.read_text() != tsv or CSS_OUT.read_text() != css:
            sys.exit("watermark data is out of date; run scripts/gen_watermark.py")
        print("watermark data is up to date")
        return
    TSV.parent.mkdir(parents=True, exist_ok=True)
    CSS_OUT.parent.mkdir(parents=True, exist_ok=True)
    TSV.write_text(tsv)
    CSS_OUT.write_text(css)
    print(f"{len(tsv.splitlines()) - 2} entries, {len(css.splitlines())} css rules")


if __name__ == "__main__":
    main()
