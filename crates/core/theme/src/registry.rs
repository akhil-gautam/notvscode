//! VS Code's workbench color registry: the default for every color id per theme type, as
//! literal colors, references to other ids, and transforms. A theme only overrides some ids;
//! everything else resolves through these defaults (VS Code `colorRegistry.ts`,
//! `resolveColorValue`). Arithmetic mirrors VS Code's `Color` class (`base/common/color.ts`):
//! integer RGB, alpha rounded to 3 decimals, `Math.round` rounding half up.
use crate::Rgba;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

/// Which column of the registry applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegistryType {
    Dark,
    Light,
    HcDark,
    HcLight,
}

impl RegistryType {
    /// Index into [`Entry::defaults`], in the registry JSON's column order.
    fn index(self) -> usize {
        match self {
            RegistryType::Dark => 0,
            RegistryType::Light => 1,
            RegistryType::HcDark => 2,
            RegistryType::HcLight => 3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Def {
    None,
    Color(Col),
    Ref(String),
    Op(OpKind, Vec<Arg>),
}

#[derive(Clone, Debug, PartialEq)]
enum Arg {
    Def(Def),
    Num(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpKind {
    Transparent,
    Lighten,
    Darken,
    Opaque,
    OneOf,
    IfDefinedThenElse,
    LessProminent,
    Mix,
    SetAlpha,
}

/// One registry entry: its default per [`RegistryType`].
#[derive(Clone, Debug)]
struct Entry {
    defaults: [Def; 4],
}

#[derive(Debug, Default)]
pub struct ColorRegistry {
    entries: HashMap<String, Entry>,
    /// Registration order, so iteration is stable.
    order: Vec<String>,
}

const EMBEDDED: &str = include_str!("../../../../assets/themes/color-registry.json");

impl ColorRegistry {
    /// VS Code's registry (1.139.1 base plus the 1.151.1 entries in `assets/themes/NOTICE.md`),
    /// parsed once.
    pub fn builtin() -> &'static ColorRegistry {
        static REGISTRY: OnceLock<ColorRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            ColorRegistry::from_json(EMBEDDED).expect("embedded color registry is valid")
        })
    }

    /// `[{ "id": "...", "defaults": { "dark": D, "light": D, "hcDark": D, "hcLight": D } }]`
    /// where `D` is `null`, `"#rrggbb[aa]"`, `{ "ref": id }` or `{ "op": name, "args": [..] }`.
    /// Malformed defaults become `null` (logged), never an error.
    pub fn from_json(json: &str) -> Result<ColorRegistry, String> {
        let raw: Vec<Value> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut reg = ColorRegistry::default();
        for item in raw {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let d = item.get("defaults");
            let def = |col: &str| parse_def(d.and_then(|d| d.get(col)).unwrap_or(&Value::Null));
            let entry = Entry {
                defaults: [def("dark"), def("light"), def("hcDark"), def("hcLight")],
            };
            if reg.entries.insert(id.to_string(), entry).is_none() {
                reg.order.push(id.to_string());
            }
        }
        Ok(reg)
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries.contains_key(id)
    }

    /// Registered ids in registration order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(String::as_str)
    }

    /// Resolves every registered id that the theme does not set itself, against `theme`
    /// (the theme's own colors) for `ty`. Ids whose default is `null` (or resolves to nothing)
    /// are left out.
    pub fn resolve_all(
        &self,
        theme: &HashMap<String, Rgba>,
        ty: RegistryType,
    ) -> HashMap<String, Rgba> {
        let mut ev = Evaluator {
            reg: self,
            theme,
            column: ty.index(),
            memo: HashMap::new(),
            active: HashSet::new(),
        };
        let mut out = HashMap::new();
        for id in &self.order {
            if theme.contains_key(id) {
                continue;
            }
            if let Some(c) = ev.color(id) {
                out.insert(id.clone(), c.to_rgba());
            }
        }
        out
    }
}

fn parse_def(v: &Value) -> Def {
    match v {
        Value::Null => Def::None,
        Value::String(s) => match Rgba::parse(s) {
            Some(c) => Def::Color(Col::from_rgba(c)),
            None => {
                tracing::warn!(value = %s, "color registry: bad color literal");
                Def::None
            }
        },
        Value::Object(o) => {
            if let Some(id) = o.get("ref").and_then(Value::as_str) {
                return Def::Ref(id.to_string());
            }
            let op = match o.get("op").and_then(Value::as_str) {
                Some("transparent") => OpKind::Transparent,
                Some("lighten") => OpKind::Lighten,
                Some("darken") => OpKind::Darken,
                Some("opaque") => OpKind::Opaque,
                Some("oneOf") => OpKind::OneOf,
                Some("ifDefinedThenElse") => OpKind::IfDefinedThenElse,
                Some("lessProminent") => OpKind::LessProminent,
                Some("mix") => OpKind::Mix,
                Some("setAlpha") => OpKind::SetAlpha,
                other => {
                    tracing::warn!(op = ?other, "color registry: unknown op");
                    return Def::None;
                }
            };
            let args = o
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| match x.as_f64() {
                            Some(n) => Arg::Num(n),
                            None => Arg::Def(parse_def(x)),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Def::Op(op, args)
        }
        _ => Def::None,
    }
}

/// VS Code `RGBA`: integer channels, alpha rounded to 3 decimals.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Col {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

/// JS `Math.round`: half toward +infinity.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn round_to(x: f64, decimals: i32) -> f64 {
    let m = 10f64.powi(decimals);
    js_round(x * m) / m
}

impl Col {
    fn new(r: f64, g: f64, b: f64, a: f64) -> Col {
        // `| 0` truncates the clamped channel.
        Col {
            r: r.clamp(0.0, 255.0).trunc(),
            g: g.clamp(0.0, 255.0).trunc(),
            b: b.clamp(0.0, 255.0).trunc(),
            a: round_to(a.clamp(0.0, 1.0), 3),
        }
    }

    fn from_rgba(c: Rgba) -> Col {
        let ch = |v: f32| (v as f64 * 255.0).round();
        Col::new(ch(c.r), ch(c.g), ch(c.b), c.a as f64)
    }

    fn to_rgba(self) -> Rgba {
        Rgba {
            r: (self.r / 255.0) as f32,
            g: (self.g / 255.0) as f32,
            b: (self.b / 255.0) as f32,
            a: self.a as f32,
        }
    }

    /// `(h, s, l, a)` with `h` in whole degrees, as `HSLA.fromRGBA`.
    fn hsla(self) -> (f64, f64, f64, f64) {
        let (r, g, b) = (self.r / 255.0, self.g / 255.0, self.b / 255.0);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let l = (mn + mx) / 2.0;
        let ch = mx - mn;
        let (mut h, mut s) = (0.0, 0.0);
        if ch > 0.0 {
            s = if l <= 0.5 {
                ch / (2.0 * l)
            } else {
                ch / (2.0 - 2.0 * l)
            }
            .min(1.0);
            h = if mx == r {
                (g - b) / ch + if g < b { 6.0 } else { 0.0 }
            } else if mx == g {
                (b - r) / ch + 2.0
            } else {
                (r - g) / ch + 4.0
            };
            h = js_round(h * 60.0);
        }
        (h, s, l, self.a)
    }

    /// `HSLA.toRGBA`.
    fn from_hsla(h: f64, s: f64, l: f64, a: f64) -> Col {
        let h = h.clamp(0.0, 360.0).trunc() / 360.0;
        let s = round_to(s.clamp(0.0, 1.0), 3);
        let l = round_to(l.clamp(0.0, 1.0), 3);
        let a = round_to(a.clamp(0.0, 1.0), 3);
        let hue = |p: f64, q: f64, mut t: f64| {
            if t < 0.0 {
                t += 1.0;
            }
            if t > 1.0 {
                t -= 1.0;
            }
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        let (r, g, b) = if s == 0.0 {
            (l, l, l)
        } else {
            let q = if l < 0.5 {
                l * (1.0 + s)
            } else {
                l + s - l * s
            };
            let p = 2.0 * l - q;
            (
                hue(p, q, h + 1.0 / 3.0),
                hue(p, q, h),
                hue(p, q, h - 1.0 / 3.0),
            )
        };
        Col::new(
            js_round(r * 255.0),
            js_round(g * 255.0),
            js_round(b * 255.0),
            a,
        )
    }

    fn lighten(self, f: f64) -> Col {
        let (h, s, l, a) = self.hsla();
        Col::from_hsla(h, s, l + l * f, a)
    }

    fn darken(self, f: f64) -> Col {
        let (h, s, l, a) = self.hsla();
        Col::from_hsla(h, s, l - l * f, a)
    }

    fn transparent(self, f: f64) -> Col {
        Col::new(self.r, self.g, self.b, self.a * f)
    }

    /// VS Code 1.151.1 `color.ts` op 8: `new RGBA(r, g, b, opacity)` — sets alpha outright.
    fn with_alpha(self, opacity: f64) -> Col {
        Col::new(self.r, self.g, self.b, opacity)
    }

    fn is_opaque(self) -> bool {
        self.a == 1.0
    }

    /// Relative luminance, rounded to 4 decimals.
    fn luminance(self) -> f64 {
        let c = |v: f64| {
            let v = v / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        round_to(
            0.2126 * c(self.r) + 0.7152 * c(self.g) + 0.0722 * c(self.b),
            4,
        )
    }

    fn make_opaque(self, bg: Col) -> Col {
        if self.is_opaque() || bg.a != 1.0 {
            return self;
        }
        let a = self.a;
        Col::new(
            bg.r - a * (bg.r - self.r),
            bg.g - a * (bg.g - self.g),
            bg.b - a * (bg.b - self.b),
            1.0,
        )
    }

    fn mix(self, o: Col, f: f64) -> Col {
        let n = f.clamp(0.0, 1.0);
        Col::new(
            self.r + (o.r - self.r) * n,
            self.g + (o.g - self.g) * n,
            self.b + (o.b - self.b) * n,
            self.a + (o.a - self.a) * n,
        )
    }
}

/// `Color.getLighterColor`.
fn lighter_color(of: Col, rel: Col, factor: f64) -> Col {
    let (l1, l2) = (of.luminance(), rel.luminance());
    if l1 > l2 {
        return of;
    }
    let factor = if factor == 0.0 { 0.5 } else { factor };
    of.lighten(factor * (l2 - l1) / l2)
}

/// `Color.getDarkerColor`.
fn darker_color(of: Col, rel: Col, factor: f64) -> Col {
    let (l1, l2) = (of.luminance(), rel.luminance());
    if l1 < l2 {
        return of;
    }
    let factor = if factor == 0.0 { 0.5 } else { factor };
    of.darken(factor * (l1 - l2) / l1)
}

struct Evaluator<'a> {
    reg: &'a ColorRegistry,
    theme: &'a HashMap<String, Rgba>,
    column: usize,
    memo: HashMap<String, Option<Col>>,
    /// Ids being resolved right now; a reference back to one of them is a cycle → `None`.
    active: HashSet<String>,
}

impl Evaluator<'_> {
    fn color(&mut self, id: &str) -> Option<Col> {
        if let Some(c) = self.theme.get(id) {
            return Some(Col::from_rgba(*c));
        }
        if let Some(c) = self.memo.get(id) {
            return *c;
        }
        let def = self.reg.entries.get(id)?.defaults[self.column].clone();
        if !self.active.insert(id.to_string()) {
            tracing::warn!(id, "color registry: reference cycle");
            return None;
        }
        let c = self.resolve(&def);
        self.active.remove(id);
        self.memo.insert(id.to_string(), c);
        c
    }

    fn arg(&mut self, args: &[Arg], i: usize) -> Option<Col> {
        match args.get(i)? {
            Arg::Def(d) => self.resolve(d),
            Arg::Num(_) => None,
        }
    }

    fn num(args: &[Arg], i: usize) -> f64 {
        match args.get(i) {
            Some(Arg::Num(n)) => *n,
            _ => 0.0,
        }
    }

    fn resolve(&mut self, def: &Def) -> Option<Col> {
        match def {
            Def::None => None,
            Def::Color(c) => Some(*c),
            Def::Ref(id) => self.color(id),
            Def::Op(op, a) => match op {
                OpKind::Transparent => Some(self.arg(a, 0)?.transparent(Self::num(a, 1))),
                OpKind::SetAlpha => Some(self.arg(a, 0)?.with_alpha(Self::num(a, 1))),
                OpKind::Lighten => Some(self.arg(a, 0)?.lighten(Self::num(a, 1))),
                OpKind::Darken => Some(self.arg(a, 0)?.darken(Self::num(a, 1))),
                OpKind::Opaque => match self.arg(a, 1) {
                    None => self.arg(a, 0),
                    Some(bg) => Some(self.arg(a, 0)?.make_opaque(bg)),
                },
                OpKind::OneOf => (0..a.len()).find_map(|i| self.arg(a, i)),
                OpKind::IfDefinedThenElse => {
                    let defined = match a.first() {
                        Some(Arg::Def(Def::Ref(id))) => self.theme.contains_key(id),
                        _ => false,
                    };
                    self.arg(a, if defined { 1 } else { 2 })
                }
                OpKind::LessProminent => {
                    let from = self.arg(a, 0)?;
                    let (factor, transparency) = (Self::num(a, 2), Self::num(a, 3));
                    match self.arg(a, 1) {
                        None => Some(from.transparent(factor * transparency)),
                        Some(bg) if from.luminance() < bg.luminance() => {
                            Some(lighter_color(from, bg, factor).transparent(transparency))
                        }
                        Some(bg) => Some(darker_color(from, bg, factor).transparent(transparency)),
                    }
                }
                OpKind::Mix => {
                    let clear = Col::new(0.0, 0.0, 0.0, 0.0);
                    let p = self.arg(a, 0).unwrap_or(clear);
                    let o = self.arg(a, 1).unwrap_or(clear);
                    let f = match a.get(2) {
                        Some(Arg::Num(n)) => *n,
                        _ => 0.5,
                    };
                    Some(p.mix(o, f))
                }
            },
        }
    }
}
