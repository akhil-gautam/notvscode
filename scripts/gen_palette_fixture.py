#!/usr/bin/env python3
"""Generate crates/ui/shell/src/palette_commands.tsv from the installed VS Code bundle.

It reads the app installed at APP (whatever version that is: 1.143.0 when the checked-in file was
last generated), so the output follows the installed version. The minified names it needs
(`localize`, `localize2`, `MenuId`, `registerAction2`) are read from their definitions
(`Bundle.find_symbols`); the HAND_READ / HAND_WHEN offsets are re-read by hand on each version.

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

Usage: scripts/gen_palette_fixture.py [--check] [--check-coverage=IDS] [-v] [bundle] [out]
  -v       list every registration the reader could not resolve (chat, browser, remote, ...)
  --check  regenerate in memory and fail when the checked-in file differs (needs the VS Code app)
  --check-coverage=IDS  fail when a command id listed in the file IDS (the ids the app registers,
           one per line) is an `f1` command of the bundle that the table does not have
Columns of the TSV: id, category, title, source (menu|editor), state (always|conditional|hidden),
when. `when` is the clause under which VS Code lists a "conditional" entry: the palette `when` and
the command `precondition` joined with `&&`, in VS Code's serialised form (`a == 'x' && !b`), read
from the `ContextKeyExpr` calls of the bundle; empty for the entries whose clause the reader cannot
follow (it lists them with `-v`: chat, MCP, debug, agents windows, profiles).
Registrations the reader cannot resolve (chat, integrated browser, remote, settings sync:
parameterised by values that only exist at run time) are skipped; `-v` lists them. A `category`
or title that is a short local bound to a localized string in the same function
(`const t = O(n, "..")`, the notification commands), a command registered in a `list.forEach(...)`
loop over helper calls (the panel position and alignment commands) and a command a base action
class registers for its subclasses' `super(...)` arguments (the editor tab modes) are resolved.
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
        self.static_cache = {}
        self.enum_ends = {}
        self.def_cache = {}
        self.warnings = []
        self.unresolved_whens = 0
        # False: a `when` that cannot be read raises, so `with_bindings` tries the call sites of
        # the function that holds it. True: it is a warning and the row has no clause.
        self.lenient = False
        self.find_symbols()

    # ---- symbols ------------------------------------------------------------------------
    def find_symbols(self):
        """Minified names that change with every VS Code build, read from their definitions:
        `localize` (`function d(s,o,...e){return F(typeof s=="number"?G(s,o):o,e)}`), `localize2`
        (the same body returning `{value, original}`), `MenuId` (the class whose static is
        `CommandPalette=new s("CommandPalette")`) and `registerAction2` (`function V(s){let
        o=[],e=new s,{f1:t,menu:i,...}=e.desc;...`). 1.141.0 named them d, O, N and B; 1.143.0
        names them d, H, O and V."""
        s = self.s
        loc = re.search(
            r'function ([\w$]+)\((\w),(\w),\.\.\.(\w)\)\{return ([\w$]+)\(typeof \2=="number"\?([\w$]+)\(\2,\3\):\3,\4\)\}', s
        )
        if not loc:
            raise Unresolved("localize not found")
        loc2 = re.search(
            r"function ([\w$]+)\((\w),(\w),\.\.\.(\w)\)\{let (\w);typeof \2==\"number\"\?\5=%s\(\2,\3\):\5=\3;"
            r"let (\w)=%s\(\5,\4\);return\{value:\6,original:\3" % (re.escape(loc.group(6)), re.escape(loc.group(5))),
            s,
        )
        menu = re.search(r'(?:var |,)([\w$]+)=class (\w)\{static\{this\._instances=new Map\}static\{this\.CommandPalette=new \2\("CommandPalette"\)\}', s)
        reg = re.search(r"function ([\w$]+)\((\w)\)\{let \w=\[\],(\w)=new \2,\{f1:\w,menu:\w,keybinding:\w,\.\.\.\w\}=\3\.desc;", s)
        if not (loc2 and menu and reg):
            raise Unresolved("localize2 / MenuId / registerAction2 not found")
        self.localize, self.localize2 = loc.group(1), loc2.group(1)
        self.menu_id, self.register_action = menu.group(1), reg.group(1)
        self.loc_callees = (("id", self.localize2), ("id", self.localize))
        self.palette_menu = ("mem", ("id", self.menu_id), "CommandPalette")

    # ---- symbols (lookup) ------------------------------------------------------------------------
    LOCAL_REACH = 4000

    def local_string(self, name, pos):
        """The value of a short local `name` when its nearest definition before `pos`, within
        LOCAL_REACH characters, is a localized string call (`localize2(n, "text")` /
        `localize(n, "text")`)."""
        try:
            node, at = self.definition(name, pos)
        except Unresolved:
            return None
        if not (0 <= pos - at <= self.LOCAL_REACH):
            return None
        if node[0] != "call" or node[1] not in self.loc_callees:
            return None
        try:
            value = self.value(node, at, 1)
        except Unresolved:
            return None
        text = value["value"] if isinstance(value, dict) else value
        return value if isinstance(text, str) else None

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
                # A decorated class is assigned twice: `var X=class{...}` and, after the body,
                # `X=__decorate([...],X)`. The statics are in the first (1.143.0's multi-diff
                # editor `Ih.ID` and browser editor `el.EDITOR_ID`; the nearest static before the
                # use belongs to another class).
                for _ in range(3):
                    if not (node[0] == "call" and node[2] and node[2][-1] == ("id", base) and at > 0):
                        break
                    node, at = self.definition(base, at - 1)
            except Unresolved:
                node = None
            if node and node[0] == "raw":
                text = node[1] if isinstance(node[1], str) else node[1][1]
                m = re.search(r"static\{this\." + re.escape(member) + r"=", text)
                if m:
                    return Parser(text).expr(m.end())[0]
        starts = self.static_cache.get(member)
        if starts is None:
            pat = re.compile(r"static\{this\." + re.escape(member) + r"=")
            starts = [m.start() for m in pat.finditer(self.s)]
            self.static_cache[member] = starts
        best = None
        for st in starts:
            if st <= pos:
                best = st
            else:
                break
        if best is None:
            raise Unresolved(f"no static {member}")
        node, _ = self.p.expr(best + len("static{this." + member + "="))
        return node

    def enum_member(self, name, member):
        """`X.member` of an enum filled by `(r=>(r.member=...,...))(X||={})`."""
        end = self.enum_ends.get(name)
        if end is None:
            end = self.enum_ends[name] = self.s.find("(" + name + "||={})")
        if end < 0:
            raise Unresolved(f"no enum {name}")
        start = max(0, end - 20000)
        needle = "." + member + "="
        i = self.s.rfind(needle, start, end)
        if i < 0:
            raise Unresolved(f"no enum member {name}.{member}")
        node, _ = self.p.expr(i + len(needle))
        return node

    _fn_cache = None

    def inline_function(self, name):
        """`function NAME(a,b){return EXPR}` or `NAME=(a,b)=>EXPR`: (params, body node, at)."""
        if self._fn_cache is None:
            self._fn_cache = {}
        if name in self._fn_cache:
            return self._fn_cache[name]
        found = None
        for pat in (r"function " + re.escape(name) + r"\(([^()]*)\)\{return\s*",
                    r"(?<![\w$.])" + re.escape(name) + r"=\(([^()]*)\)=>(?!\{)",
                    r"(?<![\w$.])" + re.escape(name) + r"=([\w$]+)=>(?!\{)"):
            m = re.search(pat, self.s)
            if m:
                try:
                    body, _ = self.p.expr(m.end())
                except (Unresolved, IndexError, ValueError):
                    continue
                params = [x.strip() for x in m.group(1).split(",") if x.strip()]
                found = (params, body, m.end())
                break
        self._fn_cache[name] = found
        return found

    def bind_call(self, name, args, pos):
        """The env of calling the inline function `name` with `args` (evaluated in the caller's
        scope where they are plain values), and its body."""
        fn = self.inline_function(name)
        if not fn:
            raise Unresolved(f"call {name}")
        params, body, at = fn
        env = {}
        for prm, a in zip(params, args):
            try:
                v = self.value(a, pos)
                if isinstance(v, (str, float, bool)):
                    a = ("str", v) if isinstance(v, str) else ("num", v) if isinstance(v, float) else ("bool", v)
            except Unresolved:
                pass
            env[prm] = (a, at)
        return env, body, at

    def template(self, text, pos):
        """A template literal: `${...}` parts that are names or members evaluated."""
        out = []
        i = 1
        while i < len(text) - 1:
            if text.startswith("${", i):
                j = self.p.close_bracket(i + 1) if False else None
                depth, k = 1, i + 2
                while depth:
                    c = text[k]
                    depth += (c == "{") - (c == "}")
                    k += 1
                inner = text[i + 2 : k - 1]
                node, _ = Parser(inner).expr(0)
                v = self.value(node, pos)
                if isinstance(v, dict):
                    v = v.get("original") or v.get("value")
                if not isinstance(v, str):
                    raise Unresolved(f"template part {inner!r}")
                out.append(v)
                i = k
            else:
                out.append(text[i])
                i += 1
        return "".join(out)

    def subst(self, node, env):
        """`node` with the names in `env` replaced by their expression nodes."""
        k = node[0]
        if k == "id":
            return env.get(node[1], node)
        if k == "obj":
            return ("obj", {key: ([self.subst(x, env) for x in v] if key == "..." else self.subst(v, env))
                            for key, v in node[1].items()})
        if k == "arr":
            return ("arr", [self.subst(x, env) for x in node[1]])
        if k == "call":
            return ("call", self.subst(node[1], env), [self.subst(a, env) for a in node[2]])
        if k == "mem":
            return ("mem", self.subst(node[1], env), node[2])
        if k == "cond":
            return ("cond", self.subst(node[1], env), self.subst(node[2], env), self.subst(node[3], env))
        if k == "not":
            return ("not", self.subst(node[1], env))
        return node

    def expand(self, node, depth=0):
        """A list element written as a call of small helper functions
        (`Dni(id, title, ...)` -> `pnn(...)` -> `{id, title, ...}`) as the object literal it makes."""
        if depth > 6:
            raise Unresolved("helper chain too deep")
        if node[0] == "obj":
            return node
        if node[0] == "call" and node[1][0] == "id":
            fn = self.inline_function(node[1][1])
            if not fn:
                raise Unresolved(f"helper {node[1][1]}")
            params, body, _ = fn
            return self.expand(self.subst(body, dict(zip(params, node[2]))), depth + 1)
        raise Unresolved(f"list element {node[0]}")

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
            if callee in self.loc_callees:
                idx = self.value(args[0], pos, depth + 1)
                default = args[1] if len(args) > 1 else None
                fallback = default[1] if default and default[0] == "str" else None
                text = self.message(idx, fallback)
                rest = [self.text(a, pos, depth + 1) for a in args[2:]]
                for n, r in enumerate(rest):
                    text = text.replace("{%d}" % n, r)
                if callee == ("id", self.localize2):
                    return {"value": text, "original": text}
                return text
            if callee == ("mem", ("id", "Object"), "freeze"):
                return self.value(args[0], pos, depth + 1)
            if callee[0] == "mem" and callee[2] == "registerViewContainer":
                return self.value(args[0], pos, depth + 1)
            if callee[0] == "id" and len(callee[1]) > 1:
                env, body, at = self.bind_call(callee[1], args, pos)
                saved, self.env = self.env, env
                try:
                    return self.value(body, at, depth + 1)
                finally:
                    self.env = saved
            raise Unresolved(f"call {callee}")
        if kind == "raw" and isinstance(node[1], str) and node[1].startswith("`") and node[1].endswith("`"):
            return self.template(node[1], pos)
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

    # ---- context key expressions ----------------------------------------------------------
    _ck = None

    def ck_names(self):
        """Minified names of the `ContextKeyExpr` class (`static false()`, `static and(...)`) and
        of `RawContextKey` (`static all()` over `_info`)."""
        if self._ck is None:
            s = self.s
            m = re.search(r"([\w$]+)=class\{static false\(\)\{return [\w$]+\.INSTANCE\}", s)
            m2 = re.search(r"([\w$]+)=class [\w$]+ extends [\w$]+\{static\{this\._info=\[\]\}static all\(\)", s)
            if not m or not m2:
                raise Unresolved("ContextKeyExpr / RawContextKey classes not found")
            self._ck = (m.group(1), m2.group(1))
        return self._ck

    def member_node(self, base, member, pos):
        """The expression a member `base.member` is assigned, and the position to read it from: a
        property of an object literal bound to the name, a class static, an enum member
        (`(r=>{r.m=...})(X||={})`), or, for the alias an enum's own body uses for itself, the
        nearest `.member=` before `pos`."""
        if base[0] == "id":
            name = base[1]
            try:
                node, at = self.definition(name, pos)
                if node[0] == "call" and node[1] == ("mem", ("id", "Object"), "freeze"):
                    node = node[2][0]
                if node[0] == "obj" and member in node[1]:
                    return node[1][member], at
                # `Cc=(()=>{let s=...;return{member:s,...}})()`: an object a function returns.
                if node[0] == "raw" and isinstance(node[1], str) and node[1].startswith("(()=>{"):
                    k = node[1].find("return{")
                    if k >= 0:
                        obj, _ = Parser(node[1]).obj(k + 6)
                        if member in obj[1]:
                            return obj[1][member], at + len(name) + 1 + k
            except (Unresolved, IndexError, ValueError):
                pass
            try:
                return self.static_member(member, pos, name), pos
            except Unresolved:
                pass
            try:
                return self.enum_member_at(name, member)
            except Unresolved:
                pass
        return self.near_assignment(member, pos)

    def enum_member_at(self, name, member):
        end = self.s.find("(" + name + "||={})")
        if end < 0:
            raise Unresolved(f"no enum {name}")
        return self.near_assignment(member, end, 20000)

    def near_assignment(self, member, pos, reach=30000):
        needle = "." + member + "="
        i = self.s.rfind(needle, max(0, pos - reach), pos)
        while i >= 0 and (i == 0 or not (self.s[i - 1].isalnum() or self.s[i - 1] in "_$")):
            i = self.s.rfind(needle, max(0, pos - reach), i)
        if i < 0:
            raise Unresolved(f"no assignment of .{member}")
        at = i + len(needle)
        node, _ = self.p.expr(at)
        return node, at

    def raw_key(self, node, pos, depth=0):
        """The key string of a `new RawContextKey("key", ...)`, followed through names and
        static members."""
        if depth > 8:
            raise Unresolved("too deep")
        kind = node[0]
        if kind == "raw":
            text = node[1] if isinstance(node[1], str) else node[1][1]
            raw = node[1] if isinstance(node[1], str) else None
            if raw and raw.startswith("new " + self.ck_names()[1] + "("):
                args, _ = Parser(raw).args(len("new " + self.ck_names()[1]))
                return self.text(args[0], pos)
            if raw is None and isinstance(node[1], tuple):
                inner, rest = node[1]
                return self.raw_key(inner, pos, depth + 1)
            raise Unresolved(f"raw key {text[:60]!r}")
        if kind == "mem":
            n2, at = self.member_node(node[1], node[2], pos)
            return self.raw_key(n2, at, depth + 1)
        if kind == "id":
            if node[1] in self.env:
                n2, at = self.env[node[1]]
                saved, self.env = self.env, {}
                try:
                    return self.raw_key(n2, at, depth + 1)
                finally:
                    self.env = saved
            n2, at = self.definition(node[1], pos)
            return self.raw_key(n2, at, depth + 1)
        if kind == "str":
            return node[1]
        raise Unresolved(f"key {kind}")

    def key_arg(self, node, pos):
        """A key argument: a string, or `RawContextKey.key`."""
        if node[0] == "mem" and node[2] == "key":
            return self.raw_key(node[1], pos)
        try:
            v = self.value(node, pos)
            if isinstance(v, str):
                return v
        except Unresolved:
            pass
        return self.raw_key(node, pos)

    def literal(self, node, pos):
        """A value argument of `equals` and the like: string, number or boolean."""
        v = self.value(node, pos)
        if isinstance(v, dict):
            v = v.get("original") or v.get("value")
        return v

    def ckx(self, node, pos, depth=0):
        """A context key expression node as a tuple tree:
        ('true',) ('false',) ('has', k) ('not', k) ('eq', k, v) ('ne', k, v) ('re', k, text)
        ('in', k, k2) ('nin', k, k2) ('cmp', op, k, n) ('and', [..]) ('or', [..]) ('text', str)."""
        if depth > 20:
            raise Unresolved("too deep")
        ck, raw = self.ck_names()
        kind = node[0]
        if kind == "undef":
            return None
        if kind == "cond":
            return self.ckx(node[2] if self.truthy(node[1], pos) else node[3], pos, depth + 1)
        if kind == "str":
            return ("text", node[1])
        if kind == "call":
            callee, args = node[1], node[2]
            if callee[0] == "mem":
                owner, method = callee[1], callee[2]
                if owner == ("id", ck):
                    return self.ckx_static(method, args, pos, depth)
                # RawContextKey / expression instance methods
                if method in ("toNegated", "negate") and not args:
                    return self.negate(self.ckx(owner, pos, depth + 1))
                if method == "isEqualTo":
                    return ("eq", self.raw_key(owner, pos), self.literal(args[0], pos))
                if method == "notEqualsTo":
                    return ("ne", self.raw_key(owner, pos), self.literal(args[0], pos))
                if method in ("greater", "greaterEquals", "smaller", "smallerEquals"):
                    op = {"greater": ">", "greaterEquals": ">=", "smaller": "<", "smallerEquals": "<="}[method]
                    return ("cmp", op, self.raw_key(owner, pos), self.literal(args[0], pos))
            raise Unresolved(f"context call {callee}")
        if kind == "mem":
            n2, at = self.member_node(node[1], node[2], pos)
            return self.ckx(n2, at, depth + 1)
        if kind == "id":
            if node[1] in self.env:
                n2, at = self.env[node[1]]
                saved, self.env = self.env, {}
                try:
                    return self.ckx(n2, at, depth + 1)
                finally:
                    self.env = saved
            n2, at = self.definition(node[1], pos)
            return self.ckx(n2, at, depth + 1)
        if kind == "raw":
            text = node[1] if isinstance(node[1], str) else node[1][1] if isinstance(node[1], tuple) else ""
            if isinstance(node[1], str) and node[1].startswith("new " + raw + "("):
                return ("has", self.raw_key(node, pos))
            if isinstance(node[1], str) and node[1].startswith(ck + "."):
                return self.ckx(Parser(node[1]).expr(0)[0], pos, depth + 1)
        raise Unresolved(f"context expression {kind}")

    def ckx_static(self, method, args, pos, depth):
        k = lambda n: self.key_arg(n, pos)
        if method == "true":
            return ("true",)
        if method == "false":
            return ("false",)
        if method == "has":
            return ("has", k(args[0]))
        if method == "not":
            return ("not", k(args[0]))
        if method in ("equals", "notEquals"):
            v = self.literal(args[1], pos)
            if isinstance(v, bool):
                return ("has" if v == (method == "equals") else "not", k(args[0]))
            return ("eq" if method == "equals" else "ne", k(args[0]), v)
        if method == "regex":
            rx = args[1]
            text = rx[1] if rx[0] == "raw" and isinstance(rx[1], str) else None
            if text is None or not text.startswith("/"):
                raise Unresolved("regex argument")
            return ("re", k(args[0]), text)
        if method in ("in", "notIn"):
            return ("in" if method == "in" else "nin", k(args[0]), k(args[1]))
        if method in ("greater", "greaterEquals", "smaller", "smallerEquals"):
            op = {"greater": ">", "greaterEquals": ">=", "smaller": "<", "smallerEquals": "<="}[method]
            return ("cmp", op, k(args[0]), self.literal(args[1], pos))
        if method in ("and", "or"):
            parts = []
            for a in args:
                x = self.ckx(a, pos, depth + 1)
                if x is not None:
                    parts.append(x)
            return (method, parts)
        if method == "deserialize":
            text = self.literal(args[0], pos)
            return ("text", text) if isinstance(text, str) else None
        raise Unresolved(f"ContextKeyExpr.{method}")

    def negate(self, x):
        tag = x[0]
        if tag == "has":
            return ("not", x[1])
        if tag == "not":
            return ("has", x[1])
        if tag == "eq":
            return ("ne",) + x[1:]
        if tag == "ne":
            return ("eq",) + x[1:]
        if tag == "in":
            return ("nin",) + x[1:]
        if tag == "nin":
            return ("in",) + x[1:]
        if tag == "true":
            return ("false",)
        if tag == "false":
            return ("true",)
        raise Unresolved(f"negate {tag}")

    @staticmethod
    def quote(v):
        if isinstance(v, bool):
            return "true" if v else "false"
        if isinstance(v, float) and v == int(v):
            return str(int(v))
        return "'" + str(v) + "'"

    def ck_serialize(self, x):
        """The expression the way VS Code's `serialize()` writes it."""
        tag = x[0]
        if tag in ("true", "false"):
            return tag
        if tag == "has":
            return x[1]
        if tag == "not":
            return "!" + x[1]
        if tag == "eq":
            return f"{x[1]} == {self.quote(x[2])}"
        if tag == "ne":
            return f"{x[1]} != {self.quote(x[2])}"
        if tag == "re":
            return f"{x[1]} =~ {x[2]}"
        if tag == "in":
            return f"{x[1]} in '{x[2]}'"
        if tag == "nin":
            return f"{x[1]} not in '{x[2]}'"
        if tag == "cmp":
            return f"{x[2]} {x[1]} {self.quote(x[3]) if not isinstance(x[3], float) else self.quote(x[3])}"
        if tag == "text":
            return x[1]
        if tag == "and":
            return " && ".join(f"({self.ck_serialize(p)})" if p[0] == "or" else self.ck_serialize(p) for p in x[1])
        if tag == "or":
            return " || ".join(self.ck_serialize(p) for p in x[1])
        raise Unresolved(f"serialize {tag}")

    def when_clause(self, nodes, pos, cid=""):
        """The serialised conjunction of the `when` / `precondition` nodes, or "" when they
        cannot be read (the row is then listed unconditionally; the reason is a warning), or None
        when there is no condition at all."""
        parts, seen = [], set()
        unreadable = False
        for n in nodes:
            try:
                x = self.ckx(n, pos)
                if x is None or x == ("true",):
                    continue
                text = self.ck_serialize(x)
            except (Unresolved, IndexError, ValueError, KeyError) as e:
                if not self.lenient:
                    raise Unresolved(str(e))
                self.warnings.append(f"when of {cid} at {pos}: {e} :: {str(n)[:230]}")
                self.unresolved_whens += 1
                unreadable = True
                continue
            if text not in seen:
                seen.add(text)
                parts.append(x)
        if not parts:
            return "" if unreadable else None
        return self.ck_serialize(parts[0] if len(parts) == 1 else ("and", parts))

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
        # `ARRAY.forEach((s,o)=>{let{id:e,title:t}=s; ...register(e, t)...})`: one binding per element.
        for m in re.finditer(r"([\w$]+)\.forEach\(\(?([\w$]+)(?:,[\w$]+)?\)?=>\{", s[lo:pos]):
            st = lo + m.start()
            body = lo + m.end() - 1
            try:
                if self.p.close_bracket(body) <= pos:
                    continue
            except (IndexError, ValueError):
                continue
            param = ("id", m.group(2))
            d = re.match(r"let(\{[^}]*\})=" + re.escape(m.group(2)) + ";", s[body + 1 : body + 400])
            if d:
                try:
                    param, _ = Parser(d.group(1)).obj(0)
                except (Unresolved, IndexError, ValueError):
                    pass
            found.append((m.group(1), [param], "loop", st))
        found.sort(key=lambda f: f[3])
        return list(reversed(found))

    def call_sites(self, name, kind, ctor_pos):
        """Argument node lists of every call of `name` (or `super(...)` of its subclasses)."""
        key = (name, kind)
        if key in self.sites_cache:
            return self.sites_cache[key]
        s = self.s
        sites = []
        if kind == "loop":
            node, at = self.definition(name, ctor_pos)
            if node[0] != "arr":
                raise Unresolved(f"{name} is not a list")
            for el in node[1]:
                try:
                    sites.append(([self.expand(el)], at))
                except Unresolved as e:
                    self.warnings.append(f"loop element of {name}: {e}")
        elif kind == "fn":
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
                # A parameter the call leaves out is `undefined` (`KF({id,...})` has no `when`).
                if prm[0] == "id":
                    env[prm[1]] = (("undef",), at)
                continue
            if prm[0] == "id":
                env[prm[1]] = (args[i], at)
            elif prm[0] == "obj" and args[i][0] == "obj":
                for key, local in prm[1].items():
                    if key in args[i][1] and local[0] == "id":
                        env[local[1]] = (args[i][1][key], at)
        return env

    MAX_ATTEMPTS = 200_000
    MAX_SITES = 5_000
    MAX_WARNINGS = 20_000
    attempts = 0

    def warn(self, text):
        if len(self.warnings) < self.MAX_WARNINGS:
            self.warnings.append(text)

    def attempt(self, fn):
        """Run `fn()` reading every `when` strictly (an unreadable one raises, which lets the
        caller try another binding); when that fails run it once more leniently, so a clause
        that cannot be read is a warning and the command still gets its row."""
        self.attempts += 1
        if self.attempts > self.MAX_ATTEMPTS:
            raise SystemExit("gen_palette_fixture: more than %d binding attempts; the reader is looping" % self.MAX_ATTEMPTS)
        try:
            fn()
            return
        except Unresolved:
            pass
        self.lenient = True
        try:
            fn()
        finally:
            self.lenient = False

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
            for args, at in sites[: self.MAX_SITES]:
                self.env = self.bind(params, args, at)
                try:
                    self.attempt(fn)
                    done += 1
                except Unresolved as e:
                    self.warn(f"call site of {name} at {at} ({s_[at:at+70]!r}): {e}")
                finally:
                    self.env = {}
            if done:
                return True
        # Nothing binds it: keep the command, with the clause it could not read left out.
        self.attempt(fn)
        return True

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
        return node[0] == "obj" and node[1].get("id") == self.palette_menu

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

        def add(cid, category, title, source, whens, hidden, pos):
            """`whens`: the palette `when` and the command `precondition` nodes (those given);
            both must hold, so the row's clause is their conjunction."""
            row = items.get(cid)
            whens = [w for w in whens if w is not None and w != ("undef",)]
            clause = self.when_clause(whens, pos, cid) if whens else None
            # No clause: every condition was absent (an `undefined` argument) or trivially true.
            state = "hidden" if hidden else ("conditional" if clause is not None else "always")
            clause = clause or ""
            if row is None:
                items[cid] = {
                    "id": cid, "category": category, "title": title, "source": source, "state": state,
                    "when": clause,
                }
                return
            order = {"always": 0, "conditional": 1, "hidden": 2}
            if order[state] < order[row["state"]]:
                row["state"] = state
                row["when"] = clause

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

        # 1c. The terminal contribution's registration helper: `function Os(s){s.f1=s.f1??!0,
        # s.category=s.category??Cat,s.precondition=s.precondition??Ctx.processSupported;...
        # B(class extends Action2{...})}` and the helpers that wrap it (`Dd`, `gf`, `UDi`:
        # `function Dd(s){...return Os({...s,run:...})}`). A call `Helper({id, title, ...})`
        # lists the command (f1 unless `f1:!1`) under that category, with that precondition
        # unless it gives its own.
        for hm in re.finditer(
            r"function ([\w$]+)\(s\)\{s\.f1=s\.f1\?\?!0,s\.category=s\.category\?\?([\w$]+),"
            r"s\.precondition=s\.precondition\?\?([\w$]+)\.([\w$]+);",
            s,
        ):
            helpers = {hm.group(1)}
            for wm in re.finditer(r"function ([\w$]+)\(s\)\{[^{}]*?return (?:%s)\(\{\.\.\.s," % "|".join(map(re.escape, helpers)), s):
                helpers.add(wm.group(1))
            default_cat = ("id", hm.group(2))
            default_pre = ("mem", ("id", hm.group(3)), hm.group(4))
            call = re.compile(r"(?<![\w$.])(?:%s)\(\{" % "|".join(map(re.escape, sorted(helpers))))
            for m in call.finditer(s):
                at = m.end() - 1
                try:
                    node, _ = self.p.obj(at)
                    d = dict(node[1])
                    if "id" not in d or "title" not in d:
                        continue
                    d.setdefault("category", default_cat)
                    d.setdefault("precondition", default_pre)
                    if d.get("f1") != ("bool", False):
                        d["f1"] = ("bool", True)
                    self.with_bindings(at, lambda: self.emit_action(d, at, items, add, f1=True))
                except (Unresolved, KeyError, IndexError, ValueError) as e:
                    self.warnings.append(f"terminal helper {s[at:at+80]!r}: {e}")

        # 2. Action2 with menu: {id: MenuId.CommandPalette}
        for m in re.finditer(r"id:%s\.CommandPalette" % re.escape(self.menu_id), s):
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
        for m in re.finditer(r"\.appendMenuItem\(%s\.CommandPalette," % re.escape(self.menu_id), s):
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
        for m in re.finditer(r"menuId:%s\.CommandPalette" % re.escape(self.menu_id), s):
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
                # `precondition: T.has(`viewContainer.${id}.enabled`)` for a container (`kno`),
                # `T.has(`${id}.active`)` for a view.
                owner_id = self.strict(od["id"], at, "owner id")
                is_container = "ctorDescriptor" in od and "name" not in od
                key = f"viewContainer.{owner_id}.enabled" if is_container else f"{owner_id}.active"
                has = ("call", ("mem", ("id", self.ck_names()[0]), "has"), [("str", key)])
                add(cid, "View", f"{verb} {base}", "menu", [has], False, at)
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
        add(cid, cat, title, "menu", [when, pre], hidden, at)

    def emit_menu_opts(self, d, at, add):
        """`{id, precondition, menuOpts: [{menuId, title, when}, ...]}`: each palette entry."""
        cid = self.strict(d["id"], at, "id")
        pre = d.get("precondition")
        opts = d["menuOpts"]
        for opt in opts[1] if opts[0] == "arr" else [opts]:
            if opt[0] != "obj" or opt[1].get("menuId") != self.palette_menu:
                continue
            o = opt[1]
            title = self.strict(o["title"], at, "title")
            when = o.get("when")
            hidden = self.static_false(when, at) or self.static_false(pre, at)
            add(cid, "", title, "menu", [when, pre], hidden, at)

    def emit_editor(self, d, at, add):
        cid = self.strict(d["id"], at, "id")
        label = self.strict(d["label"], at, "label")
        pre = d.get("precondition")
        add(cid, "", label, "editor", [pre], self.static_false(pre, at), at)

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
            add(cid, cat, title, "menu", [when, pre], hidden, at)


# Registrations whose `id` is a local of the registering function (`i="workbench.action..."`), which
# the reader does not follow. Each was read by hand from the bundle: the offsets are of 1.143.0's
# workbench.desktop.main.js.
HAND_READ = [
    # `registerKeybindingsActions`, offset 8536566: `let t=H(22976,"Preferences"),
    # i="workbench.action.openGlobalKeybindings"; ... id:i, title:H(22965,"Open Keyboard
    # Shortcuts"), category:t, menu:[{id:O.CommandPalette}, ...]`, no `when`.
    {"id": "workbench.action.openGlobalKeybindings", "category": "Preferences",
     "title": "Open Keyboard Shortcuts", "source": "menu", "state": "always"},
    # `registerFocusViewAction(view, container.title)` (offset 7651325; called from
    # `onViewDescriptorsAdded`, offset 7644138) runs for every view added to a container:
    # `id: view.focusCommand ? view.focusCommand.id : view.id + ".focus", title: H(28683,
    # "Focus on {0} View", name), category: container title, menu: [{id: CommandPalette, when:
    # view.when}]`. The views are `registerViews([{id: Vx.Id ("outline"), name: H(22807,
    # "Outline"), focusCommand: {id: "outline.focus"}, ...}], JOe)` (offset 19141502, no `when`)
    # and `registerViews([new nKo], JOe)` (offset 19365181; `nKo`, offset 19364594, sets no
    # `when` in 1.143.0, where 1.141.0's `ELo` had `when: timelineHasProvider`), in the Explorer
    # container (`JOe`, offset 16664913, title H(20360, "Explorer")).
    {"id": "outline.focus", "category": "Explorer", "title": "Focus on Outline View",
     "source": "menu", "state": "always"},
    {"id": "timeline.focus", "category": "Explorer", "title": "Focus on Timeline View",
     "source": "menu", "state": "always"},
    # The other views the app implements (crates/ui/shell/src/focus_views.rs), none with a `when`
    # but the References view:
    # - Explorer: `createOpenEditorsViewDescriptor` (offset 16662950: `bE.NAME` = H(20692,"Open
    #   Editors"), `focusCommand: {id: "workbench.files.action.focusOpenEditorsView"}`) and
    #   `createExplorerViewDescriptor` (`Lx` = "workbench.explorer.fileView", H(20362,"Folders"),
    #   `focusCommand: {id: "workbench.explorer.fileView.focus"}`). With no folder open the
    #   Explorer registers `createEmptyViewDescriptor` (offset 16663333) instead, with the same
    #   focus command but `DO.NAME` = H(20658,"No Folder Opened") (offset 16661100): the palette
    #   then reads "Explorer: Focus on No Folder Opened View". The fixture keeps the Folders
    #   title; the app swaps the label (`focus_views::palette_label`);
    # - Search: `fks` (offset 16804284: `Sx` = "workbench.view.search", H(23886,"Search")) in
    #   `pYn` (offset 16803766, title H(23886,"Search"));
    # - Source Control: `dy` = "workbench.scm", H(23707,"Changes") (offset 16987469) in `OOi`
    #   (offset 16986367, title H(23714,"Source Control"));
    # - Problems `Xs.MARKERS_VIEW_ID` = "workbench.panel.markers.view" (offset 17332240) in `Dxs`
    #   (title `MARKERS_PANEL_TITLE_PROBLEMS` = H(21446,"Problems")), Output `Fu` =
    #   "workbench.panel.output" (offset 17493306, container H(22843,"Output")), Terminal `fu` =
    #   "terminal" (offset 17811399, container H(24800,"Terminal"));
    # - References: the built-in references-view extension's `views["references-view"]`:
    #   `{id: "references-view.tree", name: "Reference Search Results", when:
    #   "reference-list.isActive"}` in its `viewsContainers.activitybar` "References"
    #   (extensions/references-view/package.json); its focus command is the workbench's.
    {"id": "workbench.files.action.focusOpenEditorsView", "category": "Explorer",
     "title": "Focus on Open Editors View", "source": "menu", "state": "always"},
    {"id": "workbench.explorer.fileView.focus", "category": "Explorer",
     "title": "Focus on Folders View", "source": "menu", "state": "always"},
    {"id": "workbench.view.search.focus", "category": "Search", "title": "Focus on Search View",
     "source": "menu", "state": "always"},
    {"id": "workbench.scm.focus", "category": "Source Control", "title": "Focus on Changes View",
     "source": "menu", "state": "always"},
    {"id": "workbench.panel.markers.view.focus", "category": "Problems",
     "title": "Focus on Problems View", "source": "menu", "state": "always"},
    {"id": "workbench.panel.output.focus", "category": "Output", "title": "Focus on Output View",
     "source": "menu", "state": "always"},
    {"id": "terminal.focus", "category": "Terminal", "title": "Focus on Terminal View",
     "source": "menu", "state": "always"},
    {"id": "references-view.tree.focus", "category": "References",
     "title": "Focus on Reference Search Results View", "source": "menu", "state": "conditional",
     "when": "reference-list.isActive"},
]


# Clauses the reader cannot follow because they are built at run time; each was read by hand from
# 1.143.0's workbench.desktop.main.js. `Hbt(kind)` (offset 2488988) is
# `D.regex(supportedCodeAction.key, new RegExp("(\\s|^)" + escapeRegExpCharacters(kind.value) + "\\b"))`,
# `No.writable` is `No.readOnly.toNegated()` (offset 680861), and the kinds are `quickfix`,
# `source.fixAll` and `source.organizeImports` (CodeActionKind `Ks`, offset 2454102).
HAND_WHEN = {
    "editor.action.autoFix": r"!editorReadonly && supportedCodeAction =~ /(\s|^)quickfix\b/",
    "editor.action.fixAll": r"!editorReadonly && supportedCodeAction =~ /(\s|^)source\.fixAll\b/",
    "editor.action.organizeImports": r"!editorReadonly && supportedCodeAction =~ /(\s|^)source\.organizeImports\b/",
}


def bundle_f1_ids(b, wanted):
    """Of the command ids `wanted`, those the bundle registers with `f1: true` (the palette
    lists them), found without the expression reader: an `id:` that is the string or a name bound
    to it, with `f1:!0` before the next class registration. A cross-check of the reader."""
    s = b.s
    # One pass over the registrations: the id of each class registration with `f1:!0`, a string
    # literal or a name. A name means the nearest binding before it (minified names repeat from
    # one module to the next).
    ids = set()
    for m in re.finditer(r'(?<=super\(\{)id:("[^"\\]*"|[\w$]+)[,}]', s):
        window = s[m.end() : m.end() + 1500]
        cuts = [c for c in (window.find(b.register_action + "(class"), window.find("super({")) if c >= 0]
        if "f1:!0" not in (window[: min(cuts)] if cuts else window):
            continue
        token = m.group(1)
        if token.startswith('"'):
            ids.add(json.loads(token))
            continue
        at = s.rfind(token + '="', 0, m.start())
        while at > 0 and re.match(r"[\w$.]", s[at - 1]):
            at = s.rfind(token + '="', 0, at)
        if at > 0:
            end = s.find('"', at + len(token) + 2)
            ids.add(s[at + len(token) + 2 : end])
    return ids & set(wanted)


def limit_memory(gigabytes=4):
    """A guard of its own: the reader aborts (MemoryError) instead of filling the machine."""
    try:
        import resource

        cap = gigabytes << 30
        resource.setrlimit(resource.RLIMIT_DATA, (cap, cap))
    except (ImportError, ValueError, OSError):
        pass


def main():
    limit_memory()
    argv = [a for a in sys.argv[1:] if a not in ("--check", "-v") and not a.startswith("--check-coverage")]
    coverage = next((a.split("=", 1)[1] for a in sys.argv[1:] if a.startswith("--check-coverage=")), None)
    check = "--check" in sys.argv
    verbose = "-v" in sys.argv
    bundle = argv[0] if len(argv) > 0 else BUNDLE
    out = Path(argv[1]) if len(argv) > 1 else OUT
    b = Bundle(bundle)
    items = b.gather()
    for row in HAND_READ:
        items.setdefault(row["id"], dict(row))
    for cid, clause in HAND_WHEN.items():
        if cid in items:
            items[cid]["when"] = clause
            items[cid]["state"] = "conditional"
    if coverage:
        # Every f1 command in the bundle whose id the app registers (the ids, one per line, in
        # the file) must be a row of the table.
        wanted = [l.strip() for l in Path(coverage).read_text().splitlines() if l.strip()]
        missing = sorted(bundle_f1_ids(b, wanted) - set(items))
        if missing:
            sys.exit("f1 commands of the bundle that the reader left out:\n  " + "\n  ".join(missing))
        print(f"{len(wanted)} registered ids checked; every f1 command is in the table")
        return
    if verbose:
        for w in b.warnings:
            print("warning:", w, file=sys.stderr)
    rows = sorted(items.values(), key=lambda r: (r["id"]))
    version = json.loads(Path(APP + "/../product.json").read_text()).get("version", "?")
    lines = [f"# Generated by scripts/gen_palette_fixture.py from VS Code {version}. Do not edit.",
             "# id\tcategory\ttitle\tsource\tstate\twhen"]
    for r in rows:
        lines.append("\t".join([r["id"], r["category"], r["title"], r["source"], r["state"], r.get("when", "")]))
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
    print(f"{len(rows)} commands, {len(b.warnings)} warnings, {b.unresolved_whens} unreadable when clauses: {by_state}")


if __name__ == "__main__":
    main()
