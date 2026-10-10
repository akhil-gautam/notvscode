#!/usr/bin/env python3
"""Generate crates/ui/shell/src/palette_commands.tsv from the installed VS Code bundle.

It reads the app installed at APP (whatever version that is: 1.141.0 when the checked-in file was
last generated), so the output follows the installed version.

The Command Palette ("Show All Commands") of VS Code lists two sources
(`AbstractCommandsQuickAccessProvider`, `Q$` in the minified bundle):

  * `getCodeEditorCommandPicks`: the focused text editor's supported EditorActions
    (classes `extends EditorAction`, `super({id, label, alias, precondition, ...})`), shown by
    their bare label, no category.
  * `getGlobalCommandPicks`: every enabled entry of `MenuId.CommandPalette`, shown as
    "Category: Title" (`d(20743, null, category, title)`). Entries get there through
      - Action2 with `f1: true` (the menu `when` is the action's `precondition`), also when a
        base class adds it to the config of its subclasses (Go to Definition, Peek Definition,
        Go to References, ...: `SymbolNavigationAction._patchConfig`),
      - Action2 `menu: {id: MenuId.CommandPalette, when}` (or an array containing it),
      - `MenuRegistry.appendMenuItem(MenuId.CommandPalette, {command, when})`,
      - a `MultiCommand`/`new QB({id, precondition, menuOpts: [{menuId: MenuId.CommandPalette,
        title, when}, ...]})` (Undo, Redo, Select All, Cut, Copy, Paste, the accessibility help).
    A `when` / `precondition` that is statically `false` hides the entry for good.

Commands that are only keybindings or only registered with `CommandsRegistry` (Cursor Left, Type,
the find widget toggles, ...) are in neither source, so VS Code never lists them.

Usage: scripts/gen_palette_fixture.py [--check] [-v] [bundle] [out]
  -v       list every registration the reader could not resolve (chat, browser, remote, ...)
  --check  regenerate in memory and fail when the checked-in file differs (needs the VS Code app)
Columns of the TSV: id, category, title, source (menu|editor), state (always|conditional|hidden).
A `when` / `precondition` is not evaluated: "conditional" entries are listed as if it held.
Registrations the reader cannot resolve (chat, integrated browser, remote, settings sync:
parameterised by values that only exist at run time) are skipped; `-v` lists them. A `category`
that is a short local bound to a localized string in the same function (`const t = O(n, "..")`,
the notification commands) is resolved.
Entries registered by built-in extensions (package.json `contributes.commands`) are not in the
workbench bundle and not covered.
"""
import json
import re
import sys
from pathlib import Path

APP = "/Applications/Visual Studio Code.app/Contents/Resources/app/out"
BUNDLE = APP + "/vs/workbench/workbench.desktop.main.js"
OUT = Path(__file__).resolve().parent.parent / "crates/ui/shell/src/palette_commands.tsv"

IDENT = re.compile(r"[A-Za-z_$][\w$]*")
NUM = re.compile(r"-?\d+(?:\.\d+)?(?:e[+-]?\d+)?")


class Unresolved(Exception):
    pass


class Parser:
    """A small JavaScript expression reader. It understands the literal shapes the bundle uses to
    register commands (objects, arrays, strings, calls, member chains) and skips everything else
    as a `raw` node."""

    def __init__(self, s):
        self.s = s

    def ws(self, i):
        s = self.s
        n = len(s)
        while i < n:
            c = s[i]
            if c in " \t\r\n":
                i += 1
            elif s.startswith("/*", i):
                i = s.index("*/", i) + 2
            else:
                break
        return i

    def string(self, i):
        s = self.s
        q = s[i]
        j = i + 1
        out = []
        while True:
            c = s[j]
            if c == "\\":
                nxt = s[j + 1]
                if nxt == "u":
                    out.append(chr(int(s[j + 2 : j + 6], 16)))
                    j += 6
                    continue
                out.append({"n": "\n", "t": "\t"}.get(nxt, nxt))
                j += 2
                continue
            if c == q:
                return "".join(out), j + 1
            out.append(c)
            j += 1

    def skip_balanced(self, i, stops=",)]};"):
        """Skip an unparsed expression up to the next top-level stop character."""
        s = self.s
        depth = 0
        start = i
        n = len(s)
        while i < n:
            c = s[i]
            if c in "\"'":
                _, i = self.string(i)
                continue
            if c == "`":
                i = self.skip_template(i)
                continue
            if c in "([{":
                depth += 1
            elif c in ")]}":
                if depth == 0:
                    break
                depth -= 1
            elif c in stops and depth == 0:
                break
            i += 1
        return ("raw", s[start:i]), i

    def skip_template(self, i):
        s = self.s
        j = i + 1
        while True:
            c = s[j]
            if c == "\\":
                j += 2
            elif c == "`":
                return j + 1
            elif s.startswith("${", j):
                depth = 1
                j += 2
                while depth:
                    c = s[j]
                    if c in "\"'":
                        _, j = self.string(j)
                        continue
                    if c == "`":
                        j = self.skip_template(j)
                        continue
                    if c == "{":
                        depth += 1
                    elif c == "}":
                        depth -= 1
                    j += 1
            else:
                j += 1

    def expr(self, i):
        i = self.ws(i)
        s = self.s
        node, i = self.primary(i)
        j = self.ws(i)
        if j < len(s) and s[j] == "?" and not s.startswith("??", j) and not s.startswith("?.", j):
            a, k = self.expr(j + 1)
            k = self.ws(k)
            if s[k] == ":":
                b, k = self.expr(k + 1)
                return ("cond", node, a, b), k
        # Anything but a clean delimiter after a primary is a compound expression.
        if j < len(s) and s[j] not in ",)]};:":
            raw, j = self.skip_balanced(i)
            return ("raw", (node, raw[1])), j
        return node, i

    def primary(self, i):
        s = self.s
        c = s[i]
        if c in "\"'":
            v, i = self.string(i)
            return ("str", v), i
        if c == "`":
            j = self.skip_template(i)
            return ("raw", s[i:j]), j
        if c == "{":
            return self.obj(i)
        if c == "[":
            return self.arr(i)
        if c == "!":
            node, j = self.primary(i + 1)
            if node == ("num", 0):
                return ("bool", True), j
            if node == ("num", 1):
                return ("bool", False), j
            return ("not", node), j
        if c == "(":
            return self.skip_balanced(i)
        m = NUM.match(s, i)
        if m and c in "-0123456789":
            return ("num", float(m.group())), m.end()
        m = IDENT.match(s, i)
        if not m:
            return self.skip_balanced(i)
        word = m.group()
        j = m.end()
        if word in ("function", "async", "new", "typeof", "await", "class"):
            return self.skip_balanced(i)
        if word == "void":
            node, j = self.primary(self.ws(j))
            return ("undef",), j
        if s.startswith("=>", self.ws(j)):
            return self.skip_balanced(i)
        node = ("id", word)
        while True:
            k = self.ws(j)
            if k < len(s) and s[k] == "." and not s.startswith("...", k):
                m2 = IDENT.match(s, self.ws(k + 1))
                if not m2:
                    break
                node = ("mem", node, m2.group())
                j = m2.end()
            elif k < len(s) and s[k] == "?" and s.startswith("?.", k):
                m2 = IDENT.match(s, k + 2)
                if not m2:
                    break
                node = ("mem", node, m2.group())
                j = m2.end()
            elif k < len(s) and s[k] == "(":
                args, j = self.args(k)
                node = ("call", node, args)
            elif k < len(s) and s[k] == "[":
                _, j = self.skip_balanced(k)
                j = self.close_bracket(k)
                node = ("raw", "index")
            else:
                break
        return node, j

    def close_bracket(self, i):
        depth = 0
        s = self.s
        while True:
            c = s[i]
            if c in "\"'":
                _, i = self.string(i)
                continue
            if c == "`":
                i = self.skip_template(i)
                continue
            if c in "([{":
                depth += 1
            elif c in ")]}":
                depth -= 1
                if depth == 0:
                    return i + 1
            i += 1

    def args(self, i):
        s = self.s
        i = self.ws(i + 1)
        out = []
        while s[i] != ")":
            if s.startswith("...", i):
                i += 3
            node, i = self.expr(i)
            out.append(node)
            i = self.ws(i)
            if s[i] == ",":
                i = self.ws(i + 1)
        return out, i + 1

    def arr(self, i):
        s = self.s
        i = self.ws(i + 1)
        out = []
        while s[i] != "]":
            if s.startswith("...", i):
                i += 3
            node, i = self.expr(i)
            out.append(node)
            i = self.ws(i)
            if s[i] == ",":
                i = self.ws(i + 1)
        return ("arr", out), i + 1

    def obj(self, i):
        s = self.s
        i = self.ws(i + 1)
        d = {}
        spreads = []
        while s[i] != "}":
            if s.startswith("...", i):
                node, i = self.expr(i + 3)
                spreads.append(node)
            else:
                c = s[i]
                if c in "\"'":
                    key, i = self.string(i)
                elif c == "[":
                    raw, i = self.skip_balanced(i)
                    key = None
                else:
                    m = IDENT.match(s, i) or NUM.match(s, i)
                    if not m:
                        raise Unresolved(f"bad object key at {i}: {s[i:i+40]!r}")
                    key = m.group()
                    i = m.end()
                j = self.ws(i)
                if s[j] == ":":
                    node, i = self.expr(j + 1)
                elif s[j] in ",}":
                    node = ("id", key)
                    i = j
                else:
                    # method, getter or setter: skip its parameter list and body
                    k = j
                    if s[k] != "(":
                        m2 = IDENT.match(s, k)
                        k = self.ws(m2.end()) if m2 else k
                    k = self.close_bracket(k)
                    k = self.ws(k)
                    i = self.close_bracket(k)
                    node = ("raw", "method")
                if key is not None:
                    d[key] = node
            i = self.ws(i)
            if s[i] == ",":
                i = self.ws(i + 1)
        if spreads:
            d["..."] = spreads
        return ("obj", d), i + 1


class Bundle:
    def __init__(self, path):
        self.s = Path(path).read_text()
        self.p = Parser(self.s)
        self.msgs = json.loads(Path(APP + "/nls.messages.json").read_text())
        self.cache = {}
        self.env = {}
        self.sites_cache = {}
        self.def_cache = {}
        self.warnings = []

    # ---- symbols ------------------------------------------------------------------------
    LOCAL_REACH = 4000
    # Only these local strings are read for now. The same shape also hides other palette entries
    # (Show Multiple Editor Tabs, Open Keyboard Shortcuts (JSON), Remote, ...): they belong to
    # whoever owns those commands and are left out here on purpose.
    LOCAL_STRINGS = {"Notifications", "Preferences"}

    def local_string(self, name, pos):
        """The value of a short local `name` when its nearest definition before `pos`, within
        LOCAL_REACH characters, is a localized string call (`O(n, "text")` / `d(n, "text")`)."""
        try:
            node, at = self.definition(name, pos)
        except Unresolved:
            return None
        if not (0 <= pos - at <= self.LOCAL_REACH):
            return None
        if node[0] != "call" or node[1] not in (("id", "O"), ("id", "d")):
            return None
        try:
            value = self.value(node, at, 1)
        except Unresolved:
            return None
        text = value["value"] if isinstance(value, dict) else value
        return value if text in self.LOCAL_STRINGS else None

    def definition(self, name, pos):
        """The expression assigned to `name`, nearest definition before `pos` (module-level
        names are unique in the bundle; short local names are resolved by proximity)."""
        starts = self.def_cache.get(name)
        if starts is None:
            starts = []
            s = self.s
            needle = name + "="
            i = s.find(needle)
            while i >= 0:
                before = s[i - 1] if i else ""
                after = s[i + len(needle) : i + len(needle) + 1]
                if not (before.isalnum() or before in "_$.") and after not in "=>":
                    starts.append(i)
                i = s.find(needle, i + 1)
            self.def_cache[name] = starts
        best = None
        for st in starts:
            if st <= pos:
                best = st
            elif best is None:
                best = st
                break
            else:
                break
        if best is None:
            raise Unresolved(f"no definition of {name}")
        node, _ = self.p.expr(best + len(name) + 1)
        return node, best

    def static_member(self, member, pos, base=None):
        """`X.ID` where `static{this.ID="..."}`: inside the class named `base` when it has a
        definition, else the nearest one before the use (`s.ID` inside the class itself)."""
        if base and len(base) > 1:
            try:
                node, at = self.definition(base, pos)
            except Unresolved:
                node = None
            if node and node[0] == "raw":
                text = node[1] if isinstance(node[1], str) else node[1][1]
                m = re.search(r"static\{this\." + re.escape(member) + r"=", text)
                if m:
                    return Parser(text).expr(m.end())[0]
        pat = re.compile(r"static\{this\." + re.escape(member) + r"=")
        best = None
        for m in pat.finditer(self.s):
            if m.start() <= pos:
                best = m
            else:
                break
        if best is None:
            raise Unresolved(f"no static {member}")
        node, _ = self.p.expr(best.end())
        return node

    def enum_member(self, name, member):
        """`X.member` of an enum filled by `(r=>(r.member=...,...))(X||={})`."""
        end = self.s.find("(" + name + "||={})")
        if end < 0:
            raise Unresolved(f"no enum {name}")
        start = max(0, end - 20000)
        needle = "." + member + "="
        i = self.s.rfind(needle, start, end)
        if i < 0:
            raise Unresolved(f"no enum member {name}.{member}")
        node, _ = self.p.expr(i + len(needle))
        return node

    # ---- evaluation ---------------------------------------------------------------------
    def message(self, idx, fallback=None):
        if isinstance(idx, float) and 0 <= int(idx) < len(self.msgs):
            return self.msgs[int(idx)]
        if fallback is not None:
            return fallback
        raise Unresolved(f"bad message index {idx}")

    def value(self, node, pos, depth=0):
        """Evaluate to str | dict | list | bool | None. Raises Unresolved."""
        if depth > 12:
            raise Unresolved("too deep")
        kind = node[0]
        if kind == "str":
            return node[1]
        if kind == "num":
            return node[1]
        if kind == "bool":
            return node[1]
        if kind == "undef":
            return None
        if kind == "obj":
            out = {}
            for sp in node[1].get("...", []):
                v = self.value(sp, pos, depth + 1)
                if isinstance(v, dict):
                    out.update(v)
            for k, v in node[1].items():
                if k == "...":
                    continue
                try:
                    out[k] = self.value(v, pos, depth + 1)
                except Unresolved:
                    out[k] = ("unresolved", v)
            return out
        if kind == "arr":
            return [self.value(v, pos, depth + 1) for v in node[1]]
        if kind == "cond":
            return self.value(node[2] if self.truthy(node[1], pos) else node[3], pos, depth + 1)
        if kind == "call":
            callee, args = node[1], node[2]
            if callee == ("id", "O") or callee == ("id", "d"):
                idx = self.value(args[0], pos, depth + 1)
                default = args[1] if len(args) > 1 else None
                fallback = default[1] if default and default[0] == "str" else None
                text = self.message(idx, fallback)
                rest = [self.text(a, pos, depth + 1) for a in args[2:]]
                for n, r in enumerate(rest):
                    text = text.replace("{%d}" % n, r)
                if callee == ("id", "O"):
                    return {"value": text, "original": text}
                return text
            if callee == ("mem", ("id", "Object"), "freeze"):
                return self.value(args[0], pos, depth + 1)
            if callee[0] == "mem" and callee[2] == "registerViewContainer":
                return self.value(args[0], pos, depth + 1)
            raise Unresolved(f"call {callee}")
        if kind == "id":
            name = node[1]
            if name in self.env:
                node2, at = self.env[name]
                saved, self.env = self.env, {}
                try:
                    return self.value(node2, at, depth + 1)
                finally:
                    self.env = saved
            if len(name) == 1:
                # A short name is a local of the enclosing function. The one shape that is safe
                # to read is a nearby `const t = O(n, "text")` (the "Notifications" category of
                # the seven notification palette entries): a localized string, which does not
                # depend on any run-time value.
                local = self.local_string(name, pos)
                if local is None:
                    raise Unresolved(f"local {name}")
                return local
            if name in self.cache:
                return self.cache[name]
            node2, at = self.definition(name, pos)
            v = self.value(node2, at, depth + 1)
            self.cache[name] = v
            return v
        if kind == "mem":
            try:
                base = self.value(node[1], pos, depth + 1)
            except Unresolved:
                if node[1][0] != "id":
                    raise
                # a class-static (`s.ID`, `Mm.TITLE`) or an enum member (`Fc.Open`)
                try:
                    return self.value(self.static_member(node[2], pos, node[1][1]), pos, depth + 1)
                except Unresolved:
                    return self.value(self.enum_member(node[1][1], node[2]), pos, depth + 1)
            if isinstance(base, dict) and node[2] not in base and node[1][0] == "id":
                try:
                    return self.value(self.enum_member(node[1][1], node[2]), pos, depth + 1)
                except Unresolved:
                    pass
            if isinstance(base, dict) and node[2] in base:
                v = base[node[2]]
                if isinstance(v, tuple):
                    raise Unresolved(f"member {node[2]}")
                return v
            if isinstance(base, dict) and node[2] == "value" and "value" not in base:
                raise Unresolved("value")
            raise Unresolved(f"member {node[2]} of {base!r}")
        raise Unresolved(f"{kind}")

    def platform(self):
        """Names meaning isMacintosh / other platforms (`pt=Uat`, `Uat=ua.indexOf("Macintosh")`)."""
        if getattr(self, "_plat", None) is None:
            s = self.s
            roots = {}
            for key in ("Macintosh", "Windows", "Linux"):
                m = re.search(r'([\w$]+)=[\w$]+\.indexOf\("' + key + r'"\)>=0', s)
                roots[key] = m.group(1)
            sets = {}
            for key, root in roots.items():
                names = {root}
                for m in re.finditer(r"[\s,;]([\w$]+)=" + re.escape(root) + r"[,;]", s):
                    names.add(m.group(1))
                sets[key] = names
            self._plat = sets
        return self._plat

    def truthy(self, node, pos):
        if node[0] == "not":
            return not self.truthy(node[1], pos)
        if node[0] == "id":
            sets = self.platform()
            if node[1] in sets["Macintosh"]:
                return True
            if node[1] in sets["Windows"] or node[1] in sets["Linux"]:
                return False
        raise Unresolved(f"condition {node}")

    def text(self, node, pos, depth=0):
        v = self.value(node, pos, depth)
        if isinstance(v, dict):
            v = v.get("original") or v.get("value")
        if not isinstance(v, str):
            raise Unresolved(f"not text: {v!r}")
        return v

    def command_text(self, v):
        """A title/category value to (value) string."""
        if isinstance(v, dict):
            v = v.get("value") or v.get("original")
        return v if isinstance(v, str) else None

    # ---- parameter binding ----------------------------------------------------------------
    def split_params(self, text):
        """['s', '{id:s,title:o}'] -> param nodes: ('id', name) or ('obj', {key: ('id', local)})."""
        parts, depth, cur = [], 0, ""
        for ch in text:
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                depth -= 1
            if ch == "," and depth == 0:
                parts.append(cur)
                cur = ""
            else:
                cur += ch
        if cur.strip():
            parts.append(cur)
        out = []
        for part in parts:
            part = part.strip().split("=")[0] if not part.strip().startswith("{") else part.strip()
            if part.startswith("{"):
                try:
                    node, _ = Parser(part).obj(0)
                except (Unresolved, IndexError, ValueError):
                    node = ("obj", {})
                out.append(node)
            else:
                out.append(("id", part.lstrip(".")))
        return out

    def binders(self, pos):
        """Callable shapes that enclose `pos`: yield (name, params, kind) nearest first.
        kind 'fn' = function/arrow called as NAME(...); 'ctor' = class constructor."""
        s = self.s
        lo = max(0, pos - 5000)
        found = []
        for m in re.finditer(r"function ([\w$]+)\(|([\w$]+)=\(([^()]*)\)=>\{|constructor\(", s[lo:pos]):
            st = lo + m.start()
            if m.group(0).startswith("function"):
                par = lo + m.end() - 1
            elif m.group(0).startswith("constructor"):
                par = lo + m.end() - 1
            else:
                par = s.index("(", st)
            try:
                pend = self.p.close_bracket(par)
                body = self.p.ws(pend)
                if s[body : body + 2] == "=>":
                    body = self.p.ws(body + 2)
                if s[body] != "{" or self.p.close_bracket(body) <= pos:
                    continue
            except (IndexError, ValueError):
                continue
            params = self.split_params(s[par + 1 : pend - 1])
            if m.group(0).startswith("constructor"):
                cls = None
                for c in self.CLASS.finditer(s, max(0, st - 12000), st):
                    cls = c
                found.append((cls.group(1) or cls.group(2) if cls else None, params, "ctor", st))
            else:
                found.append((m.group(1) or m.group(2), params, "fn", st))
        return list(reversed(found))

    def call_sites(self, name, kind, ctor_pos):
        """Argument node lists of every call of `name` (or `super(...)` of its subclasses)."""
        key = (name, kind)
        if key in self.sites_cache:
            return self.sites_cache[key]
        s = self.s
        sites = []
        if kind == "fn":
            for m in re.finditer(r"(?<![\w$.])" + re.escape(name) + r"\(", s):
                if s[max(0, m.start() - 9) : m.start()].endswith("function "):
                    continue
                try:
                    args, _ = self.p.args(m.end() - 1)
                except (Unresolved, IndexError, ValueError):
                    continue
                sites.append((args, m.start()))
        else:
            for m in re.finditer(r"new " + re.escape(name) + r"\(", s):
                try:
                    args, _ = self.p.args(m.end() - 1)
                except (Unresolved, IndexError, ValueError):
                    continue
                sites.append((args, m.start()))
            for m in re.finditer(r"extends " + re.escape(name) + r"\{", s):
                k = s.find("super(", m.end(), m.end() + 4000)
                if k < 0:
                    continue
                try:
                    args, _ = self.p.args(k + 5)
                except (Unresolved, IndexError, ValueError):
                    continue
                sites.append((args, k))
        self.sites_cache[key] = sites[:300]
        return self.sites_cache[key]

    def bind(self, params, args, at):
        env = {}
        for i, prm in enumerate(params):
            if i >= len(args):
                break
            if prm[0] == "id":
                env[prm[1]] = (args[i], at)
            elif prm[0] == "obj" and args[i][0] == "obj":
                for key, local in prm[1].items():
                    if key in args[i][1] and local[0] == "id":
                        env[local[1]] = (args[i][1][key], at)
        return env

    def with_bindings(self, pos, fn):
        """Run `fn()`; if it cannot resolve a parameter, run it once per call site of the
        function or constructor that encloses `pos`."""
        try:
            fn()
            return True
        except Unresolved as e:
            first = e
        s_ = self.s
        for name, params, kind, st in self.binders(pos):
            if not name or len(name) < 2:
                continue
            sites = self.call_sites(name, kind, st)
            done = 0
            for args, at in sites:
                self.env = self.bind(params, args, at)
                try:
                    fn()
                    done += 1
                except Unresolved as e:
                    self.warnings.append(f"call site of {name} at {at} ({s_[at:at+70]!r}): {e}")
                finally:
                    self.env = {}
            if done:
                return True
        raise first

    # ---- object discovery ---------------------------------------------------------------
    def enclosing(self, pos, want):
        """Nearest object literal that contains `pos` and passes `want(dict)`."""
        s = self.s
        lo = max(0, pos - 6000)
        k = pos
        while True:
            k = s.rfind("{", lo, k)
            if k < 0:
                return None
            if k == 0 or s[k - 1] not in "(,[=:{?|&>":
                continue
            try:
                node, end = self.p.obj(k)
            except (Unresolved, IndexError, ValueError):
                continue
            if end > pos and want(node[1]):
                return node, k

    def is_palette_menu(self, node):
        """`{id: MenuId.CommandPalette, ...}`"""
        return node[0] == "obj" and node[1].get("id") == ("mem", ("id", "N"), "CommandPalette")

    def static_false(self, node, pos):
        if node is None:
            return False
        if node == ("bool", False):
            return True
        if node[0] == "call" and node[1][0] == "mem" and node[1][2] == "false" and not node[2]:
            return True
        return False

    def gather(self):
        s = self.s
        items = {}

        def add(cid, category, title, source, cond, hidden, pos):
            row = items.get(cid)
            state = "hidden" if hidden else ("conditional" if cond else "always")
            if row is None:
                items[cid] = {
                    "id": cid, "category": category, "title": title, "source": source, "state": state,
                }
                return
            order = {"always": 0, "conditional": 1, "hidden": 2}
            if order[state] < order[row["state"]]:
                row["state"] = state

        def command_row(cmd, when_node, pos, source="menu", extra_pre=None):
            """cmd: evaluated dict with id/title/category; when_node: palette `when` node."""
            cid = self.text_of(cmd.get("id"))
            if not cid:
                raise Unresolved("no id")
            title = self.command_text(cmd.get("title")) or cid
            cat = self.command_text(cmd.get("category")) or ""
            return cid, cat, title

        # 1. Action2 with f1: true
        for m in re.finditer(r"\bf1:!0", s):
            found = self.enclosing(m.start(), lambda d: "id" in d and "title" in d and "f1" in d)
            if not found:
                self.warnings.append(f"f1 at {m.start()}: no enclosing object")
                continue
            node, at = found
            d = node[1]
            try:
                self.with_bindings(at, lambda: self.emit_action(d, at, items, add, f1=True))
            except Unresolved as e:
                self.warnings.append(f"f1 {s[at:at+80]!r}: {e}")

        # 1b. A base class that turns `f1` on for the config its subclasses pass up (the symbol
        # navigation actions: Go to Definition and the like, `static _patchConfig(o)
        # {let e={...o,f1:!0}`): every leaf class's own `super(..., {id, title, ...})`.
        for m in re.finditer(r"\{\.\.\.[\w$]+,f1:!0\}", s):
            base = None
            for c in self.CLASS.finditer(s, max(0, m.start() - 6000), m.start()):
                base = c
            if not base:
                self.warnings.append(f"f1 patch at {m.start()}: no enclosing class")
                continue
            names = {base.group(1) or base.group(2)}
            classes = list(self.CLASS.finditer(s))
            changed = True
            while changed:
                changed = False
                for c in classes:
                    name = c.group(1) or c.group(2)
                    if name and c.group(3) in names and name not in names:
                        names.add(name)
                        changed = True
            for c in classes:
                if c.group(3) not in names:
                    continue
                k = s.find("super(", c.end(), c.end() + 4000)
                if k < 0:
                    continue
                try:
                    args, _ = self.p.args(k + 5)
                except (Unresolved, IndexError, ValueError):
                    continue
                for arg in args:
                    if arg[0] != "obj" or "id" not in arg[1] or "title" not in arg[1]:
                        continue
                    d = dict(arg[1], f1=("bool", True))
                    try:
                        self.with_bindings(k, lambda: self.emit_action(d, k, items, add, f1=True))
                    except Unresolved as e:
                        self.warnings.append(f"f1 patch {s[k:k+80]!r}: {e}")

        # 2. Action2 with menu: {id: MenuId.CommandPalette}
        for m in re.finditer(r"id:N\.CommandPalette", s):
            found = self.enclosing(m.start(), lambda d: "id" in d and "title" in d and "menu" in d)
            if not found:
                # appendMenuItem(N.CommandPalette, ...) shaped entries are handled below
                continue
            node, at = found
            try:
                self.with_bindings(at, lambda: self.emit_action(node[1], at, items, add, f1=False))
            except Unresolved as e:
                self.warnings.append(f"menu {s[at:at+80]!r}: {e}")

        # 3. MenuRegistry.appendMenuItem(MenuId.CommandPalette, {command: {...}, when})
        for m in re.finditer(r"\.appendMenuItem\(N\.CommandPalette,", s):
            at = m.end()
            try:
                node, _ = self.p.expr(at)
                if node[0] != "obj":
                    raise Unresolved("not an object")
                d = node[1]
                self.with_bindings(at, lambda: self.emit_command(d, at, add))
            except (Unresolved, KeyError) as e:
                self.warnings.append(f"appendMenuItem {s[at:at+100]!r}: {e}")

        # 3a. `new QB({id, precondition, menuOpts: [{menuId: N.CommandPalette, title, when}]})`
        # (undo, redo, select all, the clipboard commands, accessibility help).
        for m in re.finditer(r"menuId:N\.CommandPalette", s):
            found = self.enclosing(m.start(), lambda d: "id" in d and "menuOpts" in d)
            if not found:
                self.warnings.append(f"menuOpts at {m.start()}: no enclosing object")
                continue
            node, at = found
            try:
                self.with_bindings(at, lambda: self.emit_menu_opts(node[1], at, add))
            except (Unresolved, KeyError) as e:
                self.warnings.append(f"menuOpts {s[at:at+80]!r}: {e}")

        # 3b. Open-view actions of view containers and views (`openCommandActionDescriptor`):
        # "View: Show X" for the side bar, "View: Toggle X" for the panel and auxiliary bar.
        for m in re.finditer(r"openCommandActionDescriptor:\{", s):
            at = m.end() - 1
            try:
                desc, _ = self.p.obj(at)
                found = self.enclosing(at, lambda d: "openCommandActionDescriptor" in d)
                if not found:
                    raise Unresolved("no owner")
                owner, ostart = found
                od = owner[1]
                title_node = desc[1].get("title") or od.get("title") or od.get("name")
                if title_node is None:
                    raise Unresolved("no title")
                cid = self.strict(desc[1]["id"], at, "id")
                base = self.strict(title_node, at, "title")
                where = self.container_location(ostart, od)
                verb = "Show" if where == 0 else "Toggle"
                add(cid, "View", f"{verb} {base}", "menu", True, False, at)
            except (Unresolved, KeyError, IndexError, ValueError) as e:
                self.warnings.append(f"openView {s[at:at+100]!r}: {e}")

        # 4. editor actions: `super(..., {id, label, ...})` of EditorAction subclasses
        for m in re.finditer(r"super\(|new ([\w$]+)\(", s):
            at = m.end() - 1
            if m.group(1):
                if m.group(1) not in self.editor_bases():
                    continue
            elif not self.is_editor_action(m.start()):
                continue
            try:
                args, _ = self.p.args(at)
            except (Unresolved, IndexError, ValueError):
                continue
            for arg in args:
                if arg[0] != "obj" or "label" not in arg[1] or "id" not in arg[1]:
                    continue
                d = arg[1]
                if "title" in d or "f1" in d:
                    continue
                try:
                    self.with_bindings(at, lambda: self.emit_editor(d, at, add))
                except Unresolved as e:
                    self.warnings.append(f"editor {s[at:at+80]!r}: {e}")
        return items

    CLASS = re.compile(r"(?:([\w$]+)=)?class(?: ([\w$]+))? extends ([\w$]+)\{")

    def is_editor_action(self, pos):
        """The nearest `class ... extends X{` before `pos` extends the EditorAction base
        (directly or through a helper subclass)."""
        m = None
        for m2 in self.CLASS.finditer(self.s, max(0, pos - 6000), pos):
            m = m2
        return bool(m) and m.group(3) in self.editor_bases()

    _bases = None

    def editor_bases(self):
        """Names of EditorAction (`static convertOptions`) and the classes derived from it."""
        if self._bases is None:
            s = self.s
            m = re.search(r"([\w$]+)=class [\w$]+ extends [\w$]+\{static convertOptions\(", s)
            if not m:
                raise Unresolved("EditorAction base class not found")
            bases = {m.group(1)}
            classes = [(m.group(1) or m.group(2), m.group(3)) for m in self.CLASS.finditer(s)]
            changed = True
            while changed:
                changed = False
                for name, base in classes:
                    if name and base in bases and name not in bases:
                        bases.add(name)
                        changed = True
            self._bases = bases
        return self._bases

    def raw_node(self, node, key):
        if node[0] == "obj":
            return node[1].get(key)
        return None

    def text_of(self, v):
        return v if isinstance(v, str) else None

    def container_location(self, ostart, od):
        """0 side bar, 1 panel, 2 auxiliary bar: the container's `registerViewContainer(x, N)`,
        for a view the container it is registered into."""
        s = self.s
        if "ctorDescriptor" in od and "name" not in od:
            k = s.rfind("registerViewContainer(", max(0, ostart - 200), ostart + 1)
            if k < 0:
                raise Unresolved("no registerViewContainer")
            args, _ = self.p.args(k + len("registerViewContainer"))
            return self.value(args[1], k)
        # a view: `registerViews([...,{view}...], CONTAINER)`
        _, oend = self.p.obj(ostart)
        m = re.compile(r"\],\s*([\w$]+)[,)]").search(s, oend, oend + 8000)
        if not m:
            raise Unresolved("no container")
        node, at = self.definition(m.group(1), ostart)
        while node[0] == "call" and node[1][0] == "mem" and len(node[2]) < 2:
            raise Unresolved("container without location")
        if node[0] == "call" and len(node[2]) >= 2:
            return self.value(node[2][1], at)
        raise Unresolved("container location")

    def strict(self, node, at, what):
        v = self.value(node, at)
        out = self.command_text(v) if isinstance(v, (dict, str)) else None
        if not out:
            raise Unresolved(what)
        return out

    def emit_command(self, d, at, add):
        """`{command: {id, title, category, precondition}, when}` of appendMenuItem."""
        cmd = d["command"]
        if cmd[0] == "obj":
            c = cmd[1]
            cid = self.strict(c["id"], at, "id")
            title = self.strict(c["title"], at, "title")
            cat = self.strict(c["category"], at, "category") if "category" in c else ""
            pre = c.get("precondition")
        else:
            v = self.value(cmd, at)
            cid, title = self.text_of(v.get("id")), self.command_text(v.get("title"))
            if not cid or not title:
                raise Unresolved("command ref")
            cat, pre = self.command_text(v.get("category")) or "", None
        when = d.get("when")
        hidden = self.static_false(when, at) or self.static_false(pre, at)
        add(cid, cat, title, "menu", when is not None or pre is not None, hidden, at)

    def emit_menu_opts(self, d, at, add):
        """`{id, precondition, menuOpts: [{menuId, title, when}, ...]}`: each palette entry."""
        cid = self.strict(d["id"], at, "id")
        pre = d.get("precondition")
        opts = d["menuOpts"]
        for opt in opts[1] if opts[0] == "arr" else [opts]:
            if opt[0] != "obj" or opt[1].get("menuId") != ("mem", ("id", "N"), "CommandPalette"):
                continue
            o = opt[1]
            title = self.strict(o["title"], at, "title")
            when = o.get("when")
            hidden = self.static_false(when, at) or self.static_false(pre, at)
            cond = (when is not None) or (pre is not None and pre != ("undef",))
            add(cid, "", title, "menu", cond, hidden, at)

    def emit_editor(self, d, at, add):
        cid = self.strict(d["id"], at, "id")
        label = self.strict(d["label"], at, "label")
        pre = d.get("precondition")
        add(cid, "", label, "editor", pre is not None and pre != ("undef",), self.static_false(pre, at), at)

    def emit_action(self, d, at, items, add, f1):
        cid = self.strict(d["id"], at, "id")
        title = self.strict(d["title"], at, "title")
        cat = self.strict(d["category"], at, "category") if "category" in d else ""
        pre = d.get("precondition")
        # A palette menu entry's `when` replaces the precondition for non-f1 actions.
        entries = []
        if f1 and d.get("f1") == ("bool", True):
            entries.append(pre)
        menu = d.get("menu")
        menus = []
        if menu is not None:
            menus = menu[1] if menu[0] == "arr" else [menu]
        for mn in menus:
            if self.is_palette_menu(mn):
                entries.append(mn[1].get("when"))
        if not entries and f1:
            return
        for when in entries:
            hidden = self.static_false(when, at) or self.static_false(pre, at)
            add(cid, cat, title, "menu", when is not None or pre is not None, hidden, at)


# Registrations whose `id` is a local of the registering function (`i="workbench.action..."`), which
# the reader does not follow. Each was read by hand from the bundle: the offsets are of 1.141.0's
# workbench.desktop.main.js.
HAND_READ = [
    # `registerKeybindingsActions`, offset 8378679: `id:i, title:O(21380,"Open Keyboard Shortcuts"),
    # category:t` (t = "Preferences"), `menu:[{id:N.CommandPalette}, ...]`, no `when`.
    {"id": "workbench.action.openGlobalKeybindings", "category": "Preferences",
     "title": "Open Keyboard Shortcuts", "source": "menu", "state": "always"},
]


def main():
    argv = [a for a in sys.argv[1:] if a not in ("--check", "-v")]
    check = "--check" in sys.argv
    verbose = "-v" in sys.argv
    bundle = argv[0] if len(argv) > 0 else BUNDLE
    out = Path(argv[1]) if len(argv) > 1 else OUT
    b = Bundle(bundle)
    items = b.gather()
    for row in HAND_READ:
        items.setdefault(row["id"], dict(row))
    if verbose:
        for w in b.warnings:
            print("warning:", w, file=sys.stderr)
    rows = sorted(items.values(), key=lambda r: (r["id"]))
    lines = ["# Generated by scripts/gen_palette_fixture.py from VS Code 1.140.0. Do not edit.",
             "# id\tcategory\ttitle\tsource\tstate"]
    for r in rows:
        lines.append("\t".join([r["id"], r["category"], r["title"], r["source"], r["state"]]))
    text = "\n".join(lines) + "\n"
    if check:
        if out.read_text() != text:
            sys.exit(f"{out} is out of date; run scripts/gen_palette_fixture.py")
        print(f"{out} is up to date ({len(rows)} commands)")
        return
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text)
    by_state = {}
    for r in rows:
        by_state[(r["source"], r["state"])] = by_state.get((r["source"], r["state"]), 0) + 1
    print(f"{len(rows)} commands, {len(b.warnings)} warnings: {by_state}")


if __name__ == "__main__":
    main()
