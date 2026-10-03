#!/usr/bin/env python3
"""Generate crates/core/settings/data/scope_flags.tsv from the VS Code bundle.

Workspace Trust needs two facts about every setting VS Code registers
(`ConfigurationRegistry.registerConfiguration({properties: {...}})`):

  * `restricted: true`: in Restricted Mode the workspace and folder layers drop the key
    (`ConfigurationModelParser` with `skipRestricted`);
  * `scope`: `ConfigurationScope` (1 APPLICATION, 2 MACHINE, 3 APPLICATION_MACHINE, 4 WINDOW
    (the default), 5 RESOURCE, 6 LANGUAGE_OVERRIDABLE, 7 MACHINE_OVERRIDABLE). A workspace or
    folder layer never sets a key of scope 1, 2 or 3.

How: every `properties:{` object whose top-level keys look like setting ids is walked with brace
depth matching (strings, template literals, comments and regular expression literals are
skipped), and the `restricted:!0` / `scope:N` members at depth 1 of each property object are read.
A key is a string literal, `[IDENT]` (resolved through the first `IDENT="literal"` assignment in
the bundle, as `Xft="security.workspace.trust.enabled"`), or a template literal with one `${...}`
placeholder at its end (expanded over `osx`, `linux`, `windows`). Anything else is reported by
`-v` and ignored.

Columns of the TSV: key, scope, restricted (0/1). Only rows with `restricted == 1` or scope in
1..=3 are kept. The first line is `# rows: N`.

Usage: scripts/gen_restricted_settings.py [--check] [-v] [bundle] [out]
  -v       list every key or value the reader could not resolve
  --check  regenerate in memory and fail when the checked-in file differs, when a MUST_HAVE
           row is missing, or when a flagged property's key cannot be resolved (needs the VS Code app, like gen_palette_fixture.py)
"""
import argparse
import re
import sys
from pathlib import Path

APP = "/Applications/Visual Studio Code.app/Contents/Resources/app/out"
BUNDLE = APP + "/vs/workbench/workbench.desktop.main.js"
OUT = Path(__file__).resolve().parent.parent / "crates/core/settings/data/scope_flags.tsv"

OSES = ("osx", "linux", "windows")

# (key, scope, restricted) rows `--check` insists on.
MUST_HAVE = [
    ("security.workspace.trust.enabled", 1, 0),
    ("security.workspace.trust.startupPrompt", 1, 0),
    ("security.workspace.trust.banner", 1, 0),
    ("security.workspace.trust.untrustedFiles", 1, 0),
    ("security.workspace.trust.emptyWindow", 1, 0),
    ("terminal.integrated.allowInUntrustedWorkspace", None, 1),
    ("terminal.integrated.cwd", 5, 1),
    ("terminal.integrated.profiles.osx", None, 1),
    ("window.restoreWindows", 1, 0),
    ("files.hotExit", 1, 0),
]

IDENT = re.compile(r"[A-Za-z_$][\w$]*")
# A setting id as a member key: "a.b": , [`a.${x}`]: , [IDENT]: or [IDENT.member]: .
KEY_RE = re.compile(
    r'"([A-Za-z][\w-]*(?:\.[\w-]+)+)"\s*:'
    r'|\[(`)([^`]*)`\]\s*:'
    r'|\[([A-Za-z_$][\w$]*)(?:\.([A-Za-z_$][\w$]*))?\]\s*:'
)
# Options the reader cannot attribute: `ho(new _a(108,"renderControlCharacters",!0,{...,restricted:!0`
# registers `editor.renderControlCharacters` through an editor-option class, not a property object.
EXTRA = {"editor.renderControlCharacters": (4, 1)}
# What may precede a `/` that starts a regular expression literal.
REGEX_PRECEDERS = set("(,=:[!&|?{};+-*%<>~^")


class Scanner:
    def __init__(self, s):
        self.s = s

    def skip_string(self, i):
        """`i` is at an opening quote; returns the index after the closing one."""
        s = self.s
        q = s[i]
        j = i + 1
        while s[j] != q:
            j += 2 if s[j] == "\\" else 1
        return j + 1

    def skip_template(self, i):
        s = self.s
        j = i + 1
        while s[j] != "`":
            if s[j] == "\\":
                j += 2
            elif s.startswith("${", j):
                j = self.skip_balanced(j + 1)
            else:
                j += 1
        return j + 1

    def skip_regex(self, i):
        s = self.s
        j = i + 1
        in_class = False
        while True:
            c = s[j]
            if c == "\\":
                j += 2
                continue
            if c == "[":
                in_class = True
            elif c == "]":
                in_class = False
            elif c == "/" and not in_class:
                j += 1
                break
            j += 1
        while j < len(s) and (s[j].isalpha()):
            j += 1
        return j

    def prev_significant(self, i):
        s = self.s
        j = i - 1
        while j >= 0 and s[j] in " \t\r\n":
            j -= 1
        return s[j] if j >= 0 else ""

    def skip_balanced(self, i):
        """`i` is at an opening bracket; returns the index after its match."""
        s = self.s
        depth = 0
        n = len(s)
        j = i
        while j < n:
            c = s[j]
            if c in "\"'":
                j = self.skip_string(j)
                continue
            if c == "`":
                j = self.skip_template(j)
                continue
            if c == "/":
                nxt = s[j + 1] if j + 1 < n else ""
                if nxt == "*":
                    j = s.index("*/", j) + 2
                    continue
                if nxt == "/":
                    j = s.index("\n", j)
                    continue
                if self.prev_significant(j) in REGEX_PRECEDERS or self.prev_significant(j) == "":
                    j = self.skip_regex(j)
                    continue
            if c in "([{":
                depth += 1
            elif c in ")]}":
                depth -= 1
                if depth == 0:
                    return j + 1
            j += 1
        raise ValueError("unbalanced")

    def skip_value(self, i):
        """From the start of a value expression to the top-level `,` or closing bracket."""
        s = self.s
        n = len(s)
        j = i
        while j < n:
            c = s[j]
            if c in "\"'":
                j = self.skip_string(j)
            elif c == "`":
                j = self.skip_template(j)
            elif c in "([{":
                j = self.skip_balanced(j)
            elif c in ",)]}":
                return j
            elif c == "/" and self.prev_significant(j) in REGEX_PRECEDERS and s[j + 1] not in "/*":
                j = self.skip_regex(j)
            else:
                j += 1
        return j

    def entries(self, i):
        """The top-level members of the object literal starting at `i` (`{`): a list of
        (key_source, value_start, value_end); a spread has `key_source == "..."`."""
        s = self.s
        end = self.skip_balanced(i) - 1
        j = i + 1
        out = []
        while j < end:
            while j < end and s[j] in " \t\r\n,":
                j += 1
            if j >= end:
                break
            if s.startswith("...", j):
                k = self.skip_value(j + 3)
                out.append(("...", j + 3, k))
                j = k
                continue
            ks = j
            c = s[j]
            if c in "\"'":
                j = self.skip_string(j)
            elif c == "`":
                j = self.skip_template(j)
            elif c == "[":
                j = self.skip_balanced(j)
            else:
                m = IDENT.match(s, j)
                if not m:
                    m = re.compile(r"-?\d+").match(s, j)
                if not m:
                    raise ValueError("cannot read a key at %d: %r" % (j, s[j : j + 40]))
                j = m.end()
            key = s[ks:j]
            while s[j] in " \t\r\n":
                j += 1
            if s[j] != ":":
                # Shorthand member (`{a, b}`) or a method: no value to analyse.
                out.append((key, j, j))
                continue
            j += 1
            vs = j
            j = self.skip_value(j)
            out.append((key, vs, j))
        return out


class Bundle:
    def __init__(self, text, verbose):
        self.s = text
        self.sc = Scanner(text)
        self.verbose = verbose
        self._idents = {}
        self._objects = {}
        self._members = {}
        self.unresolved = []

    def note(self, msg):
        self.unresolved.append(msg)

    def ident_value(self, name):
        if name not in self._idents:
            m = re.search(r'(?<![\w$.])' + re.escape(name) + r'="([^"\\]*)"', self.s)
            value = m.group(1) if m else None
            if value is None:
                # `IDENT=OTHER+".suffix"`: a constant built on another (`nMo=ZMi+".hostNameOverride"`).
                m = re.search(
                    r'(?<![\w$.])' + re.escape(name) + r'=([\w$]+)\+"([^"\\]*)"', self.s
                )
                base = self.ident_value(m.group(1)) if m else None
                value = base + m.group(2) if base is not None else None
            self._idents[name] = value
        return self._idents[name]

    def object_of(self, vs):
        """The `{` offset of the object literal a value stands for: the literal itself, or the
        first `IDENT={` (or `IDENT=cond?{`: the platform's variant) assignment of an identifier
        (`"files.hotExit":HQr`)."""
        s = self.s
        while s[vs] in " \t\r\n":
            vs += 1
        if s[vs] == "{":
            return vs
        m = IDENT.match(s, vs)
        if m and s[m.end() : m.end() + 1] in (",", "}"):
            return self.object_of_name(m.group(0))
        return None

    def flags_of(self, brace):
        """(scope, restricted) from the depth-1 members of the object at `brace`."""
        scope = 4
        restricted = 0
        for mk, mvs, mve in self.sc.entries(brace):
            mv = self.s[mvs:mve].strip()
            if mk == "restricted" and mv == "!0":
                restricted = 1
            elif mk == "scope":
                if mv.isdigit():
                    scope = int(mv)
                else:
                    self.note("scope is %s at %d" % (mv, mvs))
        return scope, restricted

    def keys_at(self, m):
        """The setting ids of a key match (see KEY_RE), [] when it is not a setting id."""
        text = m.group(0)
        if text[0] == '"':
            return [m.group(1)]
        if text[0] == "[" and text[1] == "`":
            body = m.group(3)
            t = re.fullmatch(r"([^$`]*\.)\$\{[^}]*\}", body)
            if t:
                return [t.group(1) + os_name for os_name in OSES]
            self.note("template key %s" % text)
            return []
        # [IDENT] or [IDENT.member]: constants of the bundle.
        ident, member = m.group(4), m.group(5)
        if member is None:
            value = self.ident_value(ident)
        else:
            value = self.member_value(ident, member)
        if value is None or "." not in value:
            # Only objects that carry `restricted:!0` or a scope of 1 to 3 get here: a key the
            # reader cannot resolve is a row missing from the table (`--check` fails on it).
            self.note("computed key %s" % text)
            return []
        return [value]

    def member_value(self, ident, member):
        obj = self.object_of_name(ident)
        if obj is not None:
            for mk, mvs, mve in self.sc.entries(obj):
                if mk == member:
                    v = self.s[mvs:mve].strip()
                    return v[1:-1] if v[:1] in "\"'" else None
        # A namespace the bundle fills in an IIFE (`var ia;(k=>{k.X_KEY="a.b",...})(ia||={})`):
        # the member's assignment, when every spelling of it in the bundle agrees.
        if member not in self._members:
            found = set(
                re.findall(
                    r'(?<![\w$])[\w$]+\.' + re.escape(member) + r'="([^"\\]*\.[^"\\]*)"', self.s
                )
            )
            self._members[member] = found.pop() if len(found) == 1 else None
        return self._members[member]

    def object_of_name(self, name):
        if name not in self._objects:
            a = re.search(r"(?<![\w$.])" + re.escape(name) + r"=(?:[\w$]+\?)?\{", self.s)
            self._objects[name] = a.end() - 1 if a else None
        return self._objects[name]

    def rows(self):
        rows = {}
        s = self.s
        for m in KEY_RE.finditer(s):
            if self.sc.prev_significant(m.start()) not in "{,":
                continue
            brace = self.object_of(m.end())
            if brace is None:
                continue
            # Cheap pre-filter: the member must be spelled somewhere in the object.
            try:
                end = self.sc.skip_balanced(brace)
            except (ValueError, IndexError):
                self.note("unreadable object at %d" % brace)
                continue
            body = s[brace:end]
            if "restricted:!0" not in body and not re.search(r"scope:[123]\b", body):
                continue
            keys = self.keys_at(m)
            if not keys:
                continue
            try:
                scope, restricted = self.flags_of(brace)
            except (ValueError, IndexError):
                self.note("unreadable property object of %s" % m.group(0))
                continue
            if restricted or scope in (1, 2, 3):
                for k in keys:
                    rows[k] = (scope, restricted)
        for key, row in EXTRA.items():
            rows.setdefault(key, row)
        return rows


def render(rows):
    lines = ["%s\t%d\t%d" % (k, rows[k][0], rows[k][1]) for k in sorted(rows)]
    return "# rows: %d\n# key\tscope\trestricted\n%s\n" % (len(lines), "\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("-v", action="store_true")
    ap.add_argument("bundle", nargs="?", default=BUNDLE)
    ap.add_argument("out", nargs="?", default=str(OUT))
    args = ap.parse_args()
    if not Path(args.bundle).exists():
        print("bundle not found: %s" % args.bundle, file=sys.stderr)
        return 2
    text = Path(args.bundle).read_text(encoding="utf-8")
    bundle = Bundle(text, args.v)
    rows = bundle.rows()
    out = render(rows)
    if args.v:
        for note in bundle.unresolved:
            print("unresolved:", note, file=sys.stderr)
        print("%d rows (%d restricted); bundle has %d `restricted:!0`" % (
            len(rows), sum(1 for r in rows.values() if r[1]), text.count("restricted:!0")),
            file=sys.stderr)
    if args.check:
        missing = []
        for key, scope, restricted in MUST_HAVE:
            row = rows.get(key)
            if row is None or (scope is not None and row[0] != scope) or row[1] != restricted:
                missing.append(key)
        if missing:
            print("MUST_HAVE rows missing or wrong: %s" % ", ".join(missing), file=sys.stderr)
            return 1
        computed = [n for n in bundle.unresolved if n.startswith("computed key")]
        if computed:
            print("properties with a restricted or application flag whose key is unresolved: %s"
                  % "; ".join(computed), file=sys.stderr)
            return 1
        if Path(args.out).read_text() != out:
            print("%s is out of date; run scripts/gen_restricted_settings.py" % args.out, file=sys.stderr)
            return 1
        return 0
    Path(args.out).write_text(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
