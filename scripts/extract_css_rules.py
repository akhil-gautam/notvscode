#!/usr/bin/env python3
"""Write every rule of VS Code's workbench.desktop.main.css whose selector starts with PREFIX.

    scripts/extract_css_rules.py PREFIX OUT [--css PATH]

One rule per line in a stable normalised form: `selector{prop:value;prop:value}` with the
selector's and the declarations' whitespace collapsed, a rule inside an at-rule prefixed by
`@media ... :: `. Nested rules (CSS nesting) are kept inside their parent's braces. The view
metrics of notvscode's Settings editor (and later the Keybindings and Workspace Trust editors)
are asserted against this file, so the sizes are the bundle's, not remembered ones.

The bundle is only read, never executed. Rules whose selector list holds a selector starting
with PREFIX are kept (so `.settings-editor>a, .other{...}` is, and `.monaco-workbench
.settings-editor{...}` is not: it starts with `.monaco-workbench`).
"""
import argparse
import re
import sys

DEFAULT_CSS = (
    "/Applications/Visual Studio Code.app/Contents/Resources/app/out/vs/workbench/"
    "workbench.desktop.main.css"
)


def strip_comments(css):
    return re.sub(r"/\*.*?\*/", "", css, flags=re.S)


def blocks(css, start=0, end=None):
    """Yield (prelude, body) for each top-level `prelude{body}` of css[start:end]."""
    end = len(css) if end is None else end
    i = start
    prelude_from = start
    depth = 0
    quote = None
    body_from = 0
    prelude = ""
    while i < end:
        c = css[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == quote:
                quote = None
        elif c in "\"'":
            quote = c
        elif c == "{":
            if depth == 0:
                prelude = css[prelude_from:i]
                body_from = i + 1
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                yield prelude, css[body_from:i]
                prelude_from = i + 1
        elif c == ";" and depth == 0:
            prelude_from = i + 1
        i += 1


def norm(text):
    text = re.sub(r"\s+", " ", text.strip())
    text = re.sub(r"\s*([{};:,>+~])\s*", r"\1", text)
    return text.rstrip(";")


def selectors(prelude):
    """The selectors of a selector list (commas inside parentheses do not split)."""
    out, depth, cur = [], 0, ""
    for c in prelude:
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        if c == "," and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += c
    out.append(cur)
    return [s.strip() for s in out if s.strip()]


def collect(css, prefix, scope, out):
    for prelude, body in blocks(css):
        walk(prelude, body, prefix, scope, out)


def walk(prelude, body, prefix, scope, out):
    prelude = prelude.strip()
    if prelude.startswith("@"):
        if prelude.startswith(("@media", "@supports", "@layer", "@container")):
            inner = scope + [norm(prelude)]
            for p, b in blocks(body):
                walk(p, b, prefix, inner, out)
        return
    sels = selectors(prelude)
    if any(s.startswith(prefix) for s in sels):
        head = "".join(f"{s} :: " for s in scope)
        out.append(f"{head}{norm(','.join(sels))}{{{norm(body)}}}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("prefix")
    ap.add_argument("out")
    ap.add_argument("--css", default=DEFAULT_CSS)
    args = ap.parse_args()
    css = strip_comments(open(args.css, encoding="utf8").read())
    rules = []
    collect(css, args.prefix, [], rules)
    if not rules:
        print(f"no rule starts with {args.prefix!r}", file=sys.stderr)
        return 1
    with open(args.out, "w", encoding="utf8") as f:
        f.write("\n".join(rules) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
