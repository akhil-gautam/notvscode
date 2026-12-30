#!/usr/bin/env python3
"""Generate the settings schema (crates/core/settings/data/schema.json) and the settings layout
(crates/core/settings/data/settings_layout.json) from the VS Code bundle.

The schema lists every setting VS Code 1.140.0 registers on macOS desktop:

  * the property objects of `ConfigurationRegistry.registerConfiguration` calls (found like
    `gen_restricted_settings.py` finds them: a member whose key is a setting id and whose value
    is a schema object, wherever it sits in the bundle; the platform's `included:` flag decides
    whether it is registered here);
  * the editor options (`editor.<name>`): the schema argument of the option classes (`Aa`
    boolean, `mh` string enum, `Cu` integer, `ZR` number, `l_` string, `Lye` string enum, and the
    classes that call `super(id, "name", default, {schema})`), which the bundle copies to
    `editor.<name>` (`wWe.properties[...]`) with the type and the default the class fills in;
  * the settings of the built-in extensions (`extensions/*/package.json`
    `contributes.configuration`, with `%key%` resolved through `package.nls.json`): the Git
    extension's `git.*` among them.

Every property becomes one row; a row is
`[key, type, default, enum, enumDescriptions, description, markdown, scope, tags, restricted,
minimum, maximum, order, category]` (see `FIELDS`), plus a trailing `1` when the default could
not be evaluated (`"default": null, "unresolved": true` in the long form). `description` is the
nls message of the `d(N, null, args...)` call (`{n}` filled with the literal arguments), and
`markdown` says it came from `markdownDescription`. Defaults that are platform expressions are
evaluated for macOS desktop by a small evaluator (`Evaluator`): `isMacintosh`, `isNative`,
`isDesktop`-style constants are true, web and the other platforms are false.

`scope` and `restricted` agree with `scope_flags.tsv` (`gen_restricted_settings.py`): where the
two readers disagree, the table's value is the one written.

`--layout` writes `settings_layout.json`: the tree the Settings editor's table of contents
shows (`{id, label, settings: [globs], children: []}`), read from the bundle's `settingsLayout`
class.

Usage: scripts/gen_settings_schema.py [--check] [--layout] [-v] [bundle] [out]
  -v       list every key, default or message the reader could not resolve
  --check  regenerate in memory and fail when the checked-in file differs or a MUST_HAVE key is
           unresolved (needs the VS Code app, like gen_palette_fixture.py)
"""
import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_palette_fixture as PF  # noqa: E402
import gen_restricted_settings as RS  # noqa: E402

APP = PF.APP
BUNDLE = PF.BUNDLE
ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/core/settings/data/schema.json"
LAYOUT_OUT = ROOT / "crates/core/settings/data/settings_layout.json"
EXTENSIONS = APP.replace("/out", "/extensions")

FIELDS = [
    "key", "type", "default", "enum", "enumDescriptions", "description", "markdown", "scope",
    "tags", "restricted", "minimum", "maximum", "order", "category",
]

# (key, expected default) the generator must resolve (`--check`).
MUST_HAVE = [
    ("window.restoreWindows", "all"),
    # "never" on desktop: the bundle's `default:Gt&&!iye()?"keyboardOnly":"never"` has `Gt` =
    # `isWeb` (WB offset 6085922); the plan's "keyboardOnly" is the web value.
    ("window.confirmBeforeClose", "never"),
    ("window.openWithoutArgumentsInNewWindow", "off"),
    ("files.hotExit", "onExit"),
    ("workbench.startupEditor", "welcomePage"),
    ("security.workspace.trust.startupPrompt", "never"),
    ("files.autoSave", "off"),
    ("workbench.editorLargeFileConfirmation", 1024),
]

# Defaults computed by bundle helper functions the AST evaluator does not run:
# `default: FBe(this.environmentService.remoteAuthority)/dc.MB` (WB ~6630158). On local
# macOS desktop `remoteAuthority` is undefined, so `FBe` is `1024*dc.MB` (WB ~1066544).
KNOWN_RUNTIME_DEFAULTS = {"workbench.editorLargeFileConfirmation": 1024}

IMPLICIT_DEFAULTS = {"boolean": False, "integer": 0, "number": 0, "string": "", "array": [],
                     "object": {}, "null": None}
SETTINGY = re.compile(r"^[a-z][\w-]*(\.[\w-]+)+$")
DESCRIPTIONS = {"description", "markdownDescription", "deprecationMessage",
                "markdownDeprecationMessage"}
EXTENSION_SCOPES = {"application": 1, "machine": 2, "window": 4, "resource": 5,
                    "language-overridable": 6, "machine-overridable": 7}
# `new CLS(id, name, default, ...)`: where the schema, the allowed values and the range sit.
OPTION_CLASSES = {
    "Aa": {"type": "boolean", "schema": 3},
    "mh": {"type": "string", "schema": 4, "enum": 3},
    "Cu": {"type": "integer", "schema": 5, "min": 3, "max": 4},
    "ZR": {"type": "number", "schema": 4, "min": 5, "max": 6},
    "l_": {"type": "string", "schema": 3},
    "Lye": {"type": "string", "schema": 6, "enum": 4, "default": 3},
}


class Unresolvable(Exception):
    pass


class Evaluator:
    """JavaScript conditions and values of a platform default, for macOS desktop."""

    TOKEN = re.compile(
        r"\s*(?:(?P<num>-?\d+(?:\.\d+)?)|(?P<str>\"(?:[^\"\\]|\\.)*\"|'(?:[^'\\]|\\.)*')"
        r"|(?P<id>[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)|(?P<op>&&|\|\||===|!==|==|!=|[!?:(),]))"
    )

    def __init__(self, bundle):
        self.bundle = bundle
        self.toks = []
        self.i = 0

    def run(self, text):
        self.toks = []
        pos = 0
        text = text.strip()
        while pos < len(text):
            m = self.TOKEN.match(text, pos)
            if not m or m.end() == pos:
                raise Unresolvable("token at %r" % text[pos:pos + 20])
            for kind in ("num", "str", "id", "op"):
                if m.group(kind) is not None:
                    self.toks.append((kind, m.group(kind)))
            pos = m.end()
        self.i = 0
        value = self.cond()
        if self.i != len(self.toks):
            raise Unresolvable("trailing tokens in %r" % text)
        return value

    def peek(self):
        return self.toks[self.i] if self.i < len(self.toks) else (None, None)

    def take(self):
        tok = self.toks[self.i]
        self.i += 1
        return tok

    def cond(self):
        test = self.orr()
        if self.peek() == ("op", "?"):
            self.take()
            a = self.cond()
            if self.take() != ("op", ":"):
                raise Unresolvable("expected :")
            b = self.cond()
            return a if test else b
        return test

    dry = 0

    def orr(self):
        v = self.andd()
        while self.peek() == ("op", "||"):
            self.take()
            self.dry += bool(v)
            r = self.andd()
            self.dry -= bool(v)
            v = v or r
        return v

    def andd(self):
        v = self.eq()
        while self.peek() == ("op", "&&"):
            self.take()
            self.dry += not v
            r = self.eq()
            self.dry -= not v
            v = v and r
        return v

    def eq(self):
        v = self.unary()
        while self.peek()[0] == "op" and self.peek()[1] in ("===", "==", "!==", "!="):
            op = self.take()[1]
            r = self.unary()
            v = (v == r) if op in ("===", "==") else (v != r)
        return v

    def unary(self):
        if self.peek() == ("op", "!"):
            self.take()
            return not self.unary()
        return self.primary()

    def primary(self):
        kind, text = self.take()
        if kind == "num":
            return float(text)
        if kind == "str":
            return string_of(text)
        if kind == "op" and text == "(":
            v = self.cond()
            if self.take() != ("op", ")"):
                raise Unresolvable("expected )")
            return v
        if kind == "id":
            call = self.peek() == ("op", "(")
            if call:
                self.take()
                if self.take() != ("op", ")"):
                    raise Unresolvable("call with arguments: %s" % text)
            if self.dry:  # the other operand decided: not evaluated, as in JavaScript
                return None
            return self.bundle.constant(text, call=call)
        raise Unresolvable("unexpected %r" % (text,))


def string_of(text):
    """The value of a JS string literal's source."""
    return PF.Parser(text).string(0)[0]


class Gen:
    def __init__(self, path, verbose):
        self.pf = PF.Bundle(path)
        self.rs = RS.Bundle(self.pf.s, verbose)
        self.s = self.pf.s
        self.p = self.pf.p
        self.p.string_of = string_of
        self.verbose = verbose
        self.notes = []
        self.consts = {}

    def note(self, msg):
        self.notes.append(msg)

    # ---- platform constants ---------------------------------------------------------------
    # The bundle's `platform.ts` flags, in declaration order (`var Llt=!1,Nlt=!1,...`), and
    # their value for macOS desktop (the Electron renderer: `isNative`, `isElectron`).
    ROLES = [("isWindows", False), ("isMacintosh", True), ("isLinux", False),
             ("isLinuxSnap", False), ("isChromeOS", False), ("isNative", True), ("isWeb", False),
             ("isElectron", True), ("isIOS", False), ("isCI", False), ("isMobile", False)]

    def platform_names(self):
        """name -> bool for the platform flags and every alias of them (`mt=Nlt`)."""
        if getattr(self, "_names", None) is not None:
            return self._names
        m = re.search(r"var [\w$]+=\"en\",((?:[\w$]+=!1,){10}[\w$]+=!1),", self.s)
        bases = [x.split("=")[0] for x in m.group(1).split(",")]
        names = {b: v for b, (_, v) in zip(bases, self.ROLES)}
        alias = re.search(r"var ((?:[\w$]+=(?:" + "|".join(map(re.escape, bases)) + r"),?)+)", self.s)
        for part in alias.group(1).rstrip(",").split(","):
            a, b = part.split("=")
            names[a] = names[b]
        self._names = names
        return names

    def constant(self, name, call=False):
        """Value of a bundle constant in a platform condition (macOS desktop)."""
        key = (name, call)
        if key in self.consts:
            return self.consts[key]
        names = self.platform_names()
        if not call and name.endswith(".quality"):
            product = json.loads(Path(APP.replace("/out", "/product.json")).read_text())
            self.consts[key] = value = product["quality"]
            return value
        if not call and name in names:
            value = names[name]
        else:
            value = self.derived_constant(name, call)
        self.consts[key] = value
        return value

    def derived_constant(self, name, call):
        """A function returning an expression of constants (`function iye(){return TUt}`), or a
        name defined as one (`TUt=!1`)."""
        if call:
            m = re.search(r"function\s+" + re.escape(name) + r"\(\)\{return ([^;}]{1,120})", self.s)
            if not m:
                m = re.search(r"(?<![\w$.])" + re.escape(name) + r"=\(\)=>([^,;]{1,120})", self.s)
            if not m:
                raise Unresolvable("call %s()" % name)
            return Evaluator(self).run(m.group(1))
        m = re.search(r"(?<![\w$.])" + re.escape(name) + r"=([^,;]{1,120}?)(?=[,;])", self.s)
        if not m:
            raise Unresolvable("name %s" % name)
        return Evaluator(self).run(m.group(1))

    # ---- values -------------------------------------------------------------------------
    def render(self, node):
        """Source text of a primary node (the parser's `raw` keeps only what follows it)."""
        kind = node[0]
        if kind == "id":
            return node[1]
        if kind == "mem":
            return self.render(node[1]) + "." + node[2]
        if kind == "str":
            return json.dumps(node[1])
        if kind == "num":
            return repr(node[1])
        if kind == "bool":
            return "!0" if node[1] else "!1"
        if kind == "not":
            return "!" + self.render(node[1])
        if kind == "call" and not node[2]:
            return self.render(node[1]) + "()"
        raise Unresolvable("cannot render %s" % (kind,))

    def raw_text(self, node):
        """The whole source of an expression the parser left `raw`."""
        if isinstance(node[1], tuple):
            return self.render(node[1][0]) + node[1][1]
        return node[1]

    def value(self, node, pos):
        """Evaluate a parsed node; platform conditions are evaluated for macOS desktop."""
        kind = node[0]
        if kind == "obj":
            out = {}
            for spread in node[1].get("...", []):
                v = self.value(spread, pos)
                if isinstance(v, dict):
                    out.update(v)
            for k, member in node[1].items():
                if k == "...":
                    continue
                try:
                    out[k] = self.value(member, pos)
                except (Unresolvable, PF.Unresolved):
                    out[k] = ("unresolved",)
            return out
        if kind == "arr":
            return [self.value(n, pos) for n in node[1]]
        if kind == "cond":
            try:
                test = self.pf.truthy(node[1], pos)
            except PF.Unresolved:
                test = self.condition(node[1], pos)
            return self.value(node[2] if test else node[3], pos)
        if node == ("id", "null") or node[0] == "undef":
            return None
        try:
            return self.pf.value(node, pos)
        except PF.Unresolved:
            pass
        if node[0] == "raw":
            text = self.raw_text(node)
            if text.startswith("`") and text.endswith("`") and "${" not in text:
                return self.template(text)
            return Evaluator(self).run(text)
        if node[0] == "arr":
            return [self.value(n, pos) for n in node[1]]
        if node[0] == "call" and node[1] == ("mem", ("id", "Object"), "keys") and len(node[2]) == 1:
            base = self.pf.value(node[2][0], pos)
            if isinstance(base, dict):
                return list(base)
        if node[0] in ("not", "id"):
            return self.condition(node, pos) if node[0] == "not" else self.constant(node[1])
        if node[0] == "cond":
            try:
                test = self.pf.truthy(node[1], pos)
            except PF.Unresolved:
                test = self.condition(node[1], pos)
            return self.value(node[2] if test else node[3], pos)
        raise Unresolvable("%s" % (node[0],))

    @staticmethod
    def template(text):
        """A template literal without placeholders."""
        body = text[1:-1]
        return re.sub(r"\\(.)", lambda m: {"n": "\n", "r": "\r", "t": "\t"}.get(m.group(1), m.group(1)), body)

    def condition(self, node, pos):
        if node[0] == "not":
            return not self.condition(node[1], pos)
        if node[0] == "id":
            return bool(self.constant(node[1]))
        if node[0] == "raw":
            return bool(Evaluator(self).run(self.raw_text(node)))
        raise Unresolvable("condition %s" % (node,))

    @staticmethod
    def plain(v):
        """Parser numbers are floats; integral ones are ints in the output."""
        if isinstance(v, float) and v == int(v) and abs(v) < 1e15:
            return int(v)
        if isinstance(v, list):
            return [Gen.plain(x) for x in v]
        if isinstance(v, dict):
            return {k: Gen.plain(x) for k, x in v.items()}
        return v

    def resolved(self, v, where):
        """A value tree with its unresolved members dropped (and noted)."""
        if isinstance(v, tuple):
            self.note("unresolved member in %s" % where)
            return None
        if isinstance(v, dict):
            return {k: self.resolved(x, where) for k, x in v.items()}
        if isinstance(v, list):
            return [self.resolved(x, where) for x in v]
        return v

    def link_functions(self):
        """Names of the functions that spell a setting reference in markdown (`#key#`)."""
        if getattr(self, "_links", None) is None:
            self._links = set(re.findall(
                r"function ([\w$]+)\(s\)\{return`\\`#\$\{s\}#\\``\}", self.s))
        return self._links

    def text_of(self, node, pos, where):
        """An nls message (`d(N, null, args...)`), a string, or None."""
        if node is None:
            return None
        if (node[0] == "call" and node[1][0] == "id" and node[1][1] in self.link_functions()
                and len(node[2]) == 1 and node[2][0][0] == "str"):
            return "`#%s#`" % node[2][0][1]
        try:
            v = self.pf.value(node, pos)
        except PF.Unresolved:
            v = None
        if isinstance(v, dict):
            v = v.get("original") or v.get("value")
        if isinstance(v, str):
            return v
        if node[0] == "call" and node[1] == ("id", "d"):
            idx = node[2][0]
            if idx[0] == "num" and 0 <= int(idx[1]) < len(self.pf.msgs):
                text = self.pf.msgs[int(idx[1])]
                for n, arg in enumerate(node[2][2:]):
                    try:
                        text = text.replace("{%d}" % n, self.text_of(arg, pos, where) or "{%d}" % n)
                    except Exception:
                        pass
                return text
        if node[0] == "cond":
            try:
                return self.text_of(node[2] if self.condition(node[1], pos) else node[3], pos, where)
            except Unresolvable:
                pass
        self.note("message of %s" % where)
        return None

    # ---- one property object ------------------------------------------------------------
    def row(self, key, od, pos, category):
        """The row of the property object `od` (a parsed `obj` dict) at `pos`, or None when the
        property is not registered on this platform."""
        if "included" in od:
            try:
                if not self.value(od["included"], pos):
                    return None
            except (Unresolvable, PF.Unresolved):
                self.note("included of %s" % key)
        out = {"key": key}
        members = dict(od)
        for spread in members.pop("...", []):
            try:
                base = self.pf.value(spread, pos)
                if isinstance(base, dict):
                    for k, v in base.items():
                        members.setdefault(k, ("lit", v))
            except PF.Unresolved:
                pass

        def get(name):
            node = members.get(name)
            if node is None:
                return None
            if node[0] == "lit":
                return node[1]
            try:
                return self.value(node, pos)
            except (Unresolvable, PF.Unresolved):
                self.note("%s of %s" % (name, key))
                return ("unresolved",)

        ty = get("type")
        if isinstance(ty, list):
            out["type"] = "mixed"
        elif isinstance(ty, str):
            out["type"] = ty
        elif "enum" in members and not any(k in members for k in ("anyOf", "oneOf")):
            out["type"] = "string"
        else:
            out["type"] = "mixed"
        unresolved = False
        if key in KNOWN_RUNTIME_DEFAULTS:
            out["default"] = KNOWN_RUNTIME_DEFAULTS[key]
            unresolved = False
        elif "default" in members:
            d = get("default")
            if isinstance(d, tuple):
                unresolved = True
                d = None
            out["default"] = self.plain(self.resolved(d, key + " default"))
        else:
            # `ConfigurationRegistry.getDefaultValue(type)`: what a property without a default holds.
            first = ty[0] if isinstance(ty, list) and ty else ty
            out["default"] = IMPLICIT_DEFAULTS.get(first) if isinstance(first, str) else None
        enum = get("enum")
        out["enum"] = [self.plain(x) for x in enum] if isinstance(enum, list) else []
        descs = []
        for name in ("enumDescriptions", "markdownEnumDescriptions"):
            node = members.get(name)
            if node is not None and node[0] == "arr":
                descs = [self.text_of(n, pos, "%s %s" % (name, key)) or "" for n in node[1]]
                break
        out["enumDescriptions"] = descs
        text = mark = None
        if "markdownDescription" in members:
            text = self.text_of(members["markdownDescription"], pos, "markdownDescription " + key)
            mark = text is not None
        if text is None and "description" in members:
            text = self.text_of(members["description"], pos, "description " + key)
            mark = False
        out["description"] = text or ""
        out["markdown"] = bool(mark)
        scope = get("scope")
        group_scope = category[2] if len(category) > 2 else None
        # A property without a scope takes its group's (`registerConfiguration({scope, ...})`).
        out["scope_explicit"] = isinstance(scope, float)
        out["scope"] = int(scope) if isinstance(scope, float) else (group_scope or 4)
        tags = get("tags")
        out["tags"] = [t for t in tags if isinstance(t, str)] if isinstance(tags, list) else []
        out["restricted"] = get("restricted") is True
        for name in ("minimum", "maximum"):
            v = get(name)
            out[name] = self.plain(v) if isinstance(v, float) else None
        order = get("order")
        out["order"] = int(order) if isinstance(order, float) else None
        out["category"] = category
        out["unresolved"] = unresolved
        return out

    # ---- discovery ----------------------------------------------------------------------
    PROPERTIES = re.compile(r"properties:(\{|[A-Za-z_$][\w$]*[,}])")

    def group_index(self):
        """[(start, end, (title, order))]: the extent of every `properties:` object that sits in
        a configuration group (`{id, order, title, properties}`), found from the group's side:
        the group object is the one that opens just before `properties:`."""
        if getattr(self, "_groups", None) is not None:
            return self._groups
        s = self.s
        out = []
        for m in self.PROPERTIES.finditer(s):
            at = m.start()
            group = self.group_before(at)
            if group is None:
                continue
            if m.group(1) == "{":
                start = m.end() - 1
            else:
                start = self.rs.object_of_name(m.group(1)[:-1])
                if start is None:
                    continue
            try:
                end = self.rs.sc.skip_balanced(start)
            except (ValueError, IndexError):
                continue
            out.append((start, end, group))
        out.sort(key=lambda t: (t[0], -t[1]))
        self._groups = out
        return out

    def group_before(self, at):
        """The group object that holds the `properties:` at `at` (walk back to its `{`)."""
        s = self.s
        depth = 0
        i = at
        lo = max(0, at - 1500)
        while i > lo:
            i -= 1
            c = s[i]
            if c in ")]}":
                depth += 1
            elif c in "([{":
                if depth == 0:
                    return self.group_at(i) if c == "{" else None
                depth -= 1
        return None

    def category_of(self, at):
        """(title, order) of the smallest group `properties` object around `at`."""
        best = None
        for start, end, group in self.group_index():
            if start > at:
                break
            if end > at and (best is None or end - start < best[1] - best[0]):
                best = (start, end, group)
        return best[2] if best else None

    def group_at(self, brace):
        """(title, order) of the configuration group object at `brace`, or None."""
        try:
            entries = self.rs.sc.entries(brace)
        except (ValueError, IndexError):
            return None
        title = order = scope = None
        has_properties = False
        for key, vs, ve in entries:
            try:
                if key == "properties":
                    has_properties = True
                elif key == "title":
                    node, _ = self.p.expr(vs)
                    title = self.text_of(node, brace, "group title")
                elif key == "order":
                    node, _ = self.p.expr(vs)
                    v = self.value(node, brace)
                    order = int(v) if isinstance(v, float) and v == int(v) else v
                elif key == "scope":
                    node, _ = self.p.expr(vs)
                    v = self.value(node, brace)
                    scope = int(v) if isinstance(v, float) else None
                elif key == "...":
                    node, _ = self.p.expr(vs)
                    base = self.pf.value(node, brace)
                    if isinstance(base, dict):
                        if isinstance(base.get("title"), str) and title is None:
                            title = base["title"]
                        if isinstance(base.get("order"), float) and order is None:
                            order = int(base["order"])
                        if isinstance(base.get("scope"), float) and scope is None:
                            scope = int(base["scope"])
            except (Unresolvable, PF.Unresolved, PF.Unresolved.__mro__[0], ValueError, IndexError):
                continue
        if not has_properties or not isinstance(title, str):
            return None
        return title, order if isinstance(order, (int, float)) else None, scope

    def discover(self):
        """Every (key, object start) of a setting registered by a property object."""
        s = self.s
        found = {}
        for m in RS.KEY_RE.finditer(s):
            if self.rs.sc.prev_significant(m.start()) not in "{,":
                continue
            brace = self.rs.object_of(m.end())
            if brace is None:
                continue
            try:
                names = {k for k, _, _ in self.rs.sc.entries(brace)}
            except (ValueError, IndexError):
                continue
            if not names & {"type", "default", "enum", "anyOf", "oneOf", "$ref", *DESCRIPTIONS}:
                continue
            for key in self.rs.keys_at(m):
                if not SETTINGY.match(key):
                    continue
                if not names & DESCRIPTIONS and not self.in_properties(m.start()):
                    continue
                found.setdefault(key, (brace, m.start()))
        return found

    def in_properties(self, pos):
        """Whether the member at `pos` is directly inside a `properties:{` object."""
        s = self.s
        depth = 0
        i = pos
        lo = max(0, pos - 20000)
        while i > lo:
            i -= 1
            c = s[i]
            if c in ")]}":
                depth += 1
            elif c in "([{":
                if depth == 0:
                    return c == "{" and s[max(0, i - 11) : i] == "properties:"
                depth -= 1
        return False

    def editor_options(self):
        """(key, schema dict node, pos, class info) of the editor options with a schema."""
        s = self.s
        out = []
        for m in re.finditer(r"new (" + "|".join(OPTION_CLASSES) + r")\((\d+),\"(\w+)\"", s):
            cls = OPTION_CLASSES[m.group(1)]
            try:
                args, _ = self.p.args(s.index("(", m.start()))
            except Exception:
                continue
            at = cls["schema"]
            if len(args) <= at or args[at][0] != "obj":
                continue
            out.append((m.group(3), args, cls, m.start()))
        for m in re.finditer(r"super\((\d+),\"(\w+)\",", s):
            try:
                args, _ = self.p.args(m.start() + 5)
            except Exception:
                continue
            base = re.search(r"extends ([\w$]+)\{constructor\(\)\{(?:let [^;]*;)?$",
                             s[max(0, m.start() - 4000) : m.start()])
            cls = OPTION_CLASSES.get(base.group(1)) if base else None
            if cls is not None and len(args) > cls["schema"] and args[cls["schema"]][0] == "obj":
                # `class extends ZR{constructor(){super(id,"name",default,fn,{schema},min,max)}}`
                out.append((m.group(2), args, cls, m.start()))
            elif len(args) >= 4 and args[3][0] == "obj":
                out.append((m.group(2), args, {"super": True, "schema": 3}, m.start()))
        return out

    def editor_rows(self, group):
        rows = []
        for name, args, cls, pos in self.editor_options():
            node = args[cls["schema"]]
            od = dict(node[1])
            self.pf.env = self.local_env(pos)
            key = "editor." + name
            fill = {}
            if "super" not in cls:
                fill["type"] = ("str", cls["type"])
                dflt = args[cls.get("default", 2)]
                fill["default"] = dflt
                if "enum" in cls:
                    fill["enum"] = args[cls["enum"]]
                if "min" in cls and len(args) > cls["min"] and args[cls["min"]][0] == "num":
                    fill["minimum"] = args[cls["min"]]
                if "max" in cls and len(args) > cls["max"] and args[cls["max"]][0] == "num":
                    fill["maximum"] = args[cls["max"]]
                od.update(fill)
            if not ("type" in od or "anyOf" in od):
                continue  # a composite option: its `editor.x.y` members are found elsewhere
            row = self.row(key, od, pos, group)
            if row is not None:
                row["scope"] = 6
                rows.append(row)
        return rows

    def extension_rows(self):
        rows = []
        base = Path(EXTENSIONS)
        if not base.is_dir():
            return rows
        for pkg in sorted(base.glob("*/package.json")):
            try:
                data = json.loads(pkg.read_text())
            except Exception:
                continue
            conf = (data.get("contributes") or {}).get("configuration")
            if not conf:
                continue
            nls = {}
            nls_file = pkg.parent / "package.nls.json"
            if nls_file.exists():
                try:
                    nls = json.loads(nls_file.read_text())
                except Exception:
                    nls = {}

            def tr(v):
                if isinstance(v, str) and v.startswith("%") and v.endswith("%"):
                    e = nls.get(v[1:-1])
                    if isinstance(e, dict):
                        e = e.get("message")
                    return e if isinstance(e, str) else v
                return v

            for section in conf if isinstance(conf, list) else [conf]:
                title = tr(section.get("title")) or ""
                order = section.get("order")
                for key, prop in (section.get("properties") or {}).items():
                    if not isinstance(prop, dict) or not SETTINGY.match(key):
                        continue
                    ty = prop.get("type")
                    desc, md = prop.get("markdownDescription"), True
                    if desc is None:
                        desc, md = prop.get("description"), False
                    scope = prop.get("scope")
                    rows.append({
                        "key": key,
                        "type": ty if isinstance(ty, str) else "mixed",
                        "default": prop.get("default"),
                        "enum": [x for x in prop.get("enum", []) if isinstance(x, (str, int, float, bool))],
                        "enumDescriptions": [tr(x) for x in prop.get("enumDescriptions", prop.get("markdownEnumDescriptions", []))],
                        "description": tr(desc) or "",
                        "markdown": md and desc is not None,
                        "scope": EXTENSION_SCOPES.get(scope, 4),
                        "tags": [t for t in prop.get("tags", []) if isinstance(t, str)],
                        "restricted": prop.get("restricted") is True,
                        "minimum": prop.get("minimum"),
                        "maximum": prop.get("maximum"),
                        "order": prop.get("order"),
                        "category": (title, order if isinstance(order, int) else None, None),
                        "scope_explicit": True,
                        "unresolved": False,
                    })
        return rows

    IDENT = re.compile(r"[A-Za-z_$][\w$]*")

    def local_env(self, at):
        """`constructor(){let o={...},e=[...];super(id,"name",o,{...})}`: the locals an option's
        schema refers to (`default:o.enabled`)."""
        s = self.s
        start = s.rfind("constructor(){let ", max(0, at - 12000), at)
        if start < 0:
            return {}
        i = start + len("constructor(){let ")
        env = {}
        try:
            while True:
                m = self.IDENT.match(s, i)
                if not m or s[m.end()] != "=":
                    return {}
                node, j = self.p.expr(m.end() + 1)
                env[m.group(0)] = (node, m.end() + 1)
                i = self.p.ws(j)
                if s[i] == ",":
                    i = self.p.ws(i + 1)
                    continue
                break
        except Exception:
            return {}
        if s[i] == ";" and s.startswith("super(", i + 1):
            return env
        return {}

    @staticmethod
    def fill_categories(rows):
        """A setting whose group could not be found (its property object is reached through a
        variable) takes the group most of its neighbours with the same prefix are in."""
        from collections import Counter
        votes = {}
        for row in rows.values():
            if row["category"][0]:
                parts = row["key"].split(".")
                for n in (2, 1):
                    votes.setdefault(".".join(parts[:n]), Counter())[row["category"]] += 1
        for row in rows.values():
            if row["category"][0]:
                continue
            parts = row["key"].split(".")
            for n in (2, 1):
                counter = votes.get(".".join(parts[:n]))
                if counter:
                    row["category"] = counter.most_common(1)[0][0]
                    if (not row.get("scope_explicit") and row["key"].startswith("editor.")
                            and row["category"][2]):
                        row["scope"] = row["category"][2]
                    break

    def schema(self):
        found = self.discover()
        rows = {}
        for key, (brace, at) in sorted(found.items()):
            try:
                node, _ = self.p.obj(brace)
            except Exception as e:
                self.note("unreadable property object of %s" % key)
                continue
            self.pf.env = self.local_env(at)
            group = self.category_of(at) or ("", None)
            row = self.row(key, node[1], brace, group)
            if row is not None:
                rows[key] = row
        self.pf.env = {}
        editor_group = (rows["editor.tabSize"]["category"] if "editor.tabSize" in rows
                        else ("Editor", 5, 6))
        for row in self.editor_rows(editor_group):
            rows.setdefault(row["key"], row)
        for row in self.extension_rows():
            rows.setdefault(row["key"], row)
        self.fill_categories(rows)
        flags = self.rs.rows()
        for key, row in rows.items():
            f = flags.get(key)
            if f:
                # The table is exact for application and machine scopes and for `restricted`.
                if f[0] in (1, 2, 3):
                    row["scope"] = f[0]
                row["restricted"] = bool(f[1]) or row["restricted"]
        return rows


def encode(rows):
    """The compact JSON file: categories interned (one per title, at its lowest order), one
    array per setting, sorted by (category order, category title, key)."""
    NONE = 10**6
    order_of = {}
    for r in rows.values():
        title, order = r["category"][:2]
        o = order if order is not None else NONE
        order_of[title] = min(order_of.get(title, NONE), o)
    ordered = sorted(order_of, key=lambda t: (order_of[t], t))
    index = {t: i for i, t in enumerate(ordered)}
    keyed = sorted(rows.values(), key=lambda r: (index[r["category"][0]], r["key"]))
    lines = []
    for r in keyed:
        row = [r[f] for f in FIELDS[:-1]] + [index[r["category"][0]]]
        row[6] = 1 if row[6] else 0
        row[9] = 1 if row[9] else 0
        if r["unresolved"]:
            row.append(1)
        lines.append(json.dumps(row, ensure_ascii=False, separators=(",", ":")))
    header = json.dumps(
        {"version": "1.140.0", "fields": FIELDS,
         "categories": [[t, order_of[t] if order_of[t] != NONE else None] for t in ordered]},
        ensure_ascii=False, separators=(",", ":"))
    return header[:-1] + ',"settings":[\n' + ",\n".join(lines) + "\n]}\n"


def layout(gen):
    """The Settings editor's table of contents (`{id:"root",label:"root",children:[...]}`) and
    its Commonly Used list, as `{"commonlyUsed": [keys], "groups": [{id, label, settings,
    children}]}`. A group whose `hide` holds on macOS desktop is left out."""
    s = gen.s
    at = s.index('{id:"root",label:"root",children:[')
    node, _ = gen.p.obj(at)

    def group(n):
        d = n[1]
        label = gen.text_of(d["label"], at, "layout label") if "label" in d else ""
        if "hide" in d:
            try:
                if gen.condition(d["hide"], at):
                    return None
            except Unresolvable:
                gen.note("hide of %s" % label)
        settings = []
        if "settings" in d:
            for item in d["settings"][1]:
                try:
                    settings.append(gen.value(item, at))
                except (Unresolvable, PF.Unresolved):
                    gen.note("layout glob in %s" % label)
        out = {"id": gen.value(d["id"], at), "label": label, "settings": settings}
        children = [c for c in (group(c) for c in d["children"][1]) if c] if "children" in d else []
        if children:
            out["children"] = children
        return out

    groups = [g for g in (group(c) for c in node[1]["children"][1]) if g]
    # `var rxr=["editor.fontSize",...]` just before the layout: the Commonly Used keys.
    m = re.search(r'var [\w$]+=\[("editor\.fontSize"[^\]]*)\];function', s[:at])
    common = json.loads("[" + m.group(1) + "]") if m else []
    return {"commonlyUsed": common, "groups": groups}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--layout", action="store_true")
    ap.add_argument("-v", action="store_true")
    ap.add_argument("bundle", nargs="?", default=BUNDLE)
    ap.add_argument("out", nargs="?", default=None)
    args = ap.parse_args()
    if not Path(args.bundle).exists():
        print("bundle not found: %s" % args.bundle, file=sys.stderr)
        return 2
    gen = Gen(args.bundle, args.v)
    if args.layout:
        text = json.dumps(layout(gen), ensure_ascii=False, separators=(",", ":")) + "\n"
        out = Path(args.out) if args.out else LAYOUT_OUT
        if args.v:
            for n in gen.notes:
                print("note:", n, file=sys.stderr)
        if args.check:
            if out.read_text() != text:
                print("%s is out of date; run scripts/gen_settings_schema.py --layout" % out,
                      file=sys.stderr)
                return 1
            return 0
        out.write_text(text)
        return 0
    rows = gen.schema()
    text = encode(rows)
    if args.v:
        for n in gen.notes:
            print("note:", n, file=sys.stderr)
        un = [k for k, r in rows.items() if r["unresolved"]]
        print("%d settings, %d with an unresolved default: %s" % (len(rows), len(un), un),
              file=sys.stderr)
    out = Path(args.out) if args.out else OUT
    if args.check:
        bad = [k for k, v in MUST_HAVE
               if k not in rows or rows[k]["unresolved"] or rows[k]["default"] != v]
        if bad:
            print("MUST_HAVE keys unresolved or wrong: %s" % ", ".join(bad), file=sys.stderr)
            return 1
        if out.read_text() != text:
            print("%s is out of date; run scripts/gen_settings_schema.py" % out, file=sys.stderr)
            return 1
        return 0
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
