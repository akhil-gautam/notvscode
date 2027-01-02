//! What extensions draw on the text: the backgrounds, borders and text styles of ranges, and
//! texts before and after them. An extension makes a type once and then says, for an editor,
//! which ranges have it; the editor keeps them in place while the text is edited.
use crate::{
    documents::DocId,
    extensions::Extensions,
    globals::{ThemeExt, ThemeGlobal},
    theme_ext::hsla_of,
    workbench::Workbench,
};
use gpui::{App, Context, Hsla, Rgba};
use nv_editor::{InjectOwner, Painted};
use nv_editor_view::{InjectSide, InjectStyle, InlineDecoration, Paint, SemanticPaint};
use nv_exthost::{Arg, Reply, Responder, dto};
use nv_theme::Theme;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, rc::Rc, sync::Arc};

const OWNER: InjectOwner = InjectOwner::EXTENSIONS;
type Options = Map<String, Value>;

/// The types of decorations, and how they look.
#[derive(Default)]
pub(crate) struct Decorations {
    types: HashMap<String, Value>,
    /// By the number the editor knows them by. A type that is gone leaves its places free.
    looks: Vec<Option<Look>>,
    /// The theme the editors' paints are of.
    theme: Option<Arc<Theme>>,
}

/// One look: of a type's ranges, or of its texts as some ranges have them.
#[derive(Clone, PartialEq)]
struct Look {
    of: String,
    light: Options,
    dark: Options,
}

/// `over` laid over `under`, where it is set.
fn lay(under: &mut Options, over: &Value) {
    for (key, value) in over.as_object().into_iter().flatten() {
        let nested = ["before", "after", "light", "dark"].contains(&&**key);
        if !nested && !value.is_null() {
            under.insert(key.clone(), value.clone());
        }
    }
}

impl Decorations {
    /// How the ranges of type `of` look.
    fn range_look(&self, of: &str) -> Option<Look> {
        let all = self.types.get(of)?;
        let themed = |theme: &str| {
            let mut options = Map::new();
            lay(&mut options, all);
            lay(&mut options, &all[theme]);
            options
        };
        let (light, dark) = (themed("light"), themed("dark"));
        let of = of.to_string();
        Some(Look { of, light, dark })
    }

    /// The text `side` ("before" or "after") of a range that has `own` options, and its look.
    fn text_look(&self, of: &str, side: &str, own: &Value, light: bool) -> Option<(String, Look)> {
        let all = self.types.get(of)?;
        let themed = |theme: &str| {
            let mut options = Map::new();
            for layer in [all, &all[theme], own, &own[theme]] {
                lay(&mut options, &layer[side]);
            }
            options
        };
        let (mut of_light, mut of_dark) = (themed("light"), themed("dark"));
        let text = |o: &mut Options| {
            let text = o.remove("contentText")?;
            // A text in a line has no lines.
            let text = text.as_str()?.replace(['\n', '\r'], " ");
            let gap = o.get("margin").and_then(Value::as_str).map_or(0, gap);
            Some(format!("{}{text}", " ".repeat(gap)))
        };
        let (in_light, in_dark) = (text(&mut of_light), text(&mut of_dark));
        let text = if light { in_light } else { in_dark };
        let look = Look {
            of: of.to_string(),
            light: of_light,
            dark: of_dark,
        };
        Some((text.filter(|t| !t.is_empty())?, look))
    }

    fn number(&mut self, look: Look) -> u32 {
        let there = self.looks.iter().position(|l| l.as_ref() == Some(&look));
        let at = there.or_else(|| self.looks.iter().position(Option::is_none));
        let at = at.unwrap_or_else(|| {
            self.looks.push(None);
            self.looks.len() - 1
        });
        self.looks[at] = Some(look);
        at as u32
    }

    fn is_of(&self, number: u32, of: &str) -> bool {
        let look = self.looks.get(number as usize).and_then(Option::as_ref);
        look.is_some_and(|l| l.of == of)
    }

    fn paints(&self, cx: &App) -> Rc<[Paint]> {
        let light = cx.theme().kind.is_light();
        let paint = |l: &Option<Look>| {
            let options = l.as_ref().map(|l| if light { &l.light } else { &l.dark });
            options.map_or_else(Paint::default, |o| paint_of(o, cx))
        };
        self.looks.iter().map(paint).collect()
    }
}

/// The blanks that stand for the left side of a CSS margin.
fn gap(margin: &str) -> usize {
    let sides: Vec<&str> = margin.split_whitespace().collect();
    let left = match sides.len() {
        1 => sides[0],
        2 | 3 => sides[1],
        4 => sides[3],
        _ => return 0,
    };
    // A character is a little over half as wide as it is high.
    let number = |unit: &str| left.strip_suffix(unit)?.parse::<f32>().ok();
    let wide = None
        .or_else(|| number("rem").map(|n| n * 1.7))
        .or_else(|| number("em").map(|n| n * 1.7))
        .or_else(|| number("ch"))
        .or_else(|| number("px").map(|n| n / 8.0));
    wide.unwrap_or(0.0).round().clamp(0.0, 200.0) as usize
}

fn pixels(text: &str) -> Option<f32> {
    let n = text.strip_suffix("px").unwrap_or(text).parse::<f32>();
    n.ok().filter(|n| n.is_finite() && *n >= 0.0)
}

/// `border-width`: top, right, bottom, left.
fn widths(text: &str) -> Option<[f32; 4]> {
    let all: Option<Vec<f32>> = text.split_whitespace().map(pixels).collect();
    Some(match all?[..] {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

/// A colour as CSS has it.
fn css_color(text: &str) -> Option<Hsla> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(color) = nv_theme::Rgba::parse(&text) {
        return Some(hsla_of(color));
    }
    let inside = |name: &str| {
        let rest = text.strip_prefix(name)?;
        let rest = rest.strip_prefix('a').unwrap_or(rest);
        rest.strip_prefix('(')?.strip_suffix(')')
    };
    let part = |p: &str, whole: f32| -> Option<f32> {
        let n: f32 = match p.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().ok()? / 100.0,
            None => p.strip_suffix("deg").unwrap_or(p).parse::<f32>().ok()? / whole,
        };
        n.is_finite().then(|| n.clamp(0.0, 1.0))
    };
    let parts = |list: &str, wholes: [f32; 4]| -> Option<[f32; 4]> {
        let all = list.split([',', '/', ' ']).filter(|p| !p.is_empty());
        let all: Option<Vec<f32>> = all.zip(wholes).map(|(p, w)| part(p, w)).collect();
        let all = all?;
        let alpha = all.get(3).copied().unwrap_or(1.0);
        Some([*all.first()?, *all.get(1)?, *all.get(2)?, alpha])
    };
    if let Some(list) = inside("rgb") {
        let [r, g, b, a] = parts(list, [255.0, 255.0, 255.0, 1.0])?;
        return Some(Rgba { r, g, b, a }.into());
    }
    if let Some(list) = inside("hsl") {
        let [h, s, l, a] = parts(list, [360.0, 100.0, 100.0, 1.0])?;
        return Some(Hsla { h, s, l, a });
    }
    let named = match &*text {
        "transparent" => return Some(gpui::transparent_black()),
        "black" => 0x000000,
        "white" => 0xffffff,
        "gray" | "grey" => 0x808080,
        "darkgray" | "darkgrey" => 0xa9a9a9,
        "lightgray" | "lightgrey" => 0xd3d3d3,
        "dimgray" | "dimgrey" => 0x696969,
        "silver" => 0xc0c0c0,
        "red" => 0xff0000,
        "darkred" => 0x8b0000,
        "crimson" => 0xdc143c,
        "tomato" => 0xff6347,
        "salmon" => 0xfa8072,
        "coral" => 0xff7f50,
        "orange" => 0xffa500,
        "darkorange" => 0xff8c00,
        "gold" => 0xffd700,
        "yellow" => 0xffff00,
        "green" => 0x008000,
        "darkgreen" => 0x006400,
        "lightgreen" => 0x90ee90,
        "lime" => 0x00ff00,
        "limegreen" => 0x32cd32,
        "olive" => 0x808000,
        "teal" => 0x008080,
        "cyan" | "aqua" => 0x00ffff,
        "blue" => 0x0000ff,
        "navy" => 0x000080,
        "darkblue" => 0x00008b,
        "lightblue" => 0xadd8e6,
        "skyblue" => 0x87ceeb,
        "royalblue" => 0x4169e1,
        "dodgerblue" => 0x1e90ff,
        "purple" => 0x800080,
        "violet" => 0xee82ee,
        "magenta" | "fuchsia" => 0xff00ff,
        "pink" => 0xffc0cb,
        "hotpink" => 0xff69b4,
        "maroon" => 0x800000,
        "brown" => 0xa52a2a,
        _ => return None,
    };
    Some(gpui::rgb(named).into())
}

/// A colour of the theme by its id: the theme's own, or the one the extension that brings it
/// gives for such themes.
pub(crate) fn theme_color(id: &str, cx: &App) -> Option<Hsla> {
    let theme = cx.theme();
    let points = cx.try_global::<Extensions>().map(|e| &e.points);
    let mut id = id;
    // A default may name another colour.
    for _ in 0..4 {
        if let Some(color) = theme.color(id) {
            return Some(hsla_of(color));
        }
        let text = points?.color(id, theme.kind)?;
        match css_color(text) {
            Some(color) => return Some(color),
            None => id = text,
        }
    }
    None
}

fn color_of(value: &Value, cx: &App) -> Option<Hsla> {
    match value["id"].as_str() {
        Some(id) => theme_color(id, cx),
        None => css_color(value.as_str()?),
    }
}

/// `IThemeDecorationRenderOptions` and `IContentDecorationRenderOptions`, as far as they are
/// drawn.
fn paint_of(options: &Options, cx: &App) -> Paint {
    let get = |key: &str| options.get(key).unwrap_or(&Value::Null);
    // Some put more CSS behind a value: what is after the first one is not for us.
    let word = |key: &str| {
        let text = get(key).as_str().unwrap_or_default();
        text.split(';').next().unwrap_or_default().trim()
    };
    let color = |key: &str| color_of(get(key), cx);
    let text_color = color("color");
    let mut border = (None, None, word("borderStyle"));
    let whole = word("border");
    // A colour may have blanks of its own.
    let mut depth = 0;
    let parts = whole.split(|c: char| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        c.is_whitespace() && depth == 0
    });
    for part in parts.filter(|p| !p.is_empty()) {
        match part {
            "solid" | "dashed" | "dotted" | "double" | "none" | "hidden" => border.2 = part,
            _ => match widths(part) {
                Some(w) => border.0 = Some(w),
                None => border.1 = css_color(part).or(border.1),
            },
        }
    }
    let width = widths(word("borderWidth")).or(border.0);
    let edge = color("borderColor").or(border.1).or(text_color);
    let drawn = !matches!(border.2, "" | "none" | "hidden");
    let edge = edge.unwrap_or(hsla_of(cx.theme().drawn_color("editor.foreground")));
    let line = word("textDecoration");
    let yes = |on: bool| on.then_some(true);
    Paint {
        text: SemanticPaint {
            color: text_color,
            bold: match word("fontWeight") {
                "" => None,
                "bold" | "bolder" => Some(true),
                n => Some(n.parse::<f32>().is_ok_and(|n| n >= 600.0)),
            },
            italic: match word("fontStyle") {
                "" => None,
                style => Some(style.starts_with("italic") || style.starts_with("oblique")),
            },
            underline: yes(line.contains("underline")),
            strikethrough: yes(line.contains("line-through")),
        },
        opacity: word("opacity").parse::<f32>().ok(),
        background: color("backgroundColor").or_else(|| color("background")),
        border: drawn.then(|| (edge, width.unwrap_or([3.0; 4]))),
        radius: pixels(word("borderRadius")).unwrap_or(0.0),
        whole_line: get("isWholeLine") == true,
    }
}

impl Workbench {
    /// Takes a call about decorations; gives back `to` when it is none.
    pub(crate) fn exthost_decoration(
        &mut self,
        actor: &str,
        method: &str,
        args: &[Arg],
        to: Responder,
        cx: &mut Context<Self>,
    ) -> Option<Responder> {
        let arg = |n: usize| args.get(n).map_or(&Value::Null, Arg::json);
        let text = |n: usize| arg(n).as_str().unwrap_or_default();
        if actor != "MainThreadTextEditors" {
            return Some(to);
        }
        match method {
            "$registerTextEditorDecorationType" => {
                if let Some(on) = self.exthost.on_mut() {
                    let types = &mut on.decorations.types;
                    types.insert(text(1).to_string(), arg(2).clone());
                }
            }
            "$removeTextEditorDecorationType" => self.exthost_drop_decorations(text(0), cx),
            "$trySetDecorations" => {
                let all = arg(2).as_array().into_iter().flatten();
                let all = all.filter_map(|d| Some((dto::range_of(&d["range"])?, d)));
                self.exthost_decorate(arg(0), text(1), all.collect(), cx);
                to.reply(Reply::Empty);
            }
            "$trySetDecorationsFast" => {
                let numbers = arg(2).as_array().map_or(&[][..], Vec::as_slice);
                let range = |n: &[Value; 4]| {
                    dto::range_of(&json!({
                        "startLineNumber": n[0], "startColumn": n[1],
                        "endLineNumber": n[2], "endColumn": n[3],
                    }))
                };
                let all = numbers.as_chunks::<4>().0.iter().filter_map(range);
                let all = all.map(|r| (r, &Value::Null)).collect();
                self.exthost_decorate(arg(0), text(1), all, cx);
                to.reply(Reply::Empty);
            }
            _ => return Some(to),
        }
        None
    }

    /// The ranges of type `of` in an editor are `all`, and no others.
    fn exthost_decorate(
        &mut self,
        editor: &Value,
        of: &str,
        all: Vec<(nv_lsp::lsp::Range, &Value)>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.exthost_doc_of_editor(editor) else {
            return;
        };
        let Some(view) = self.doc(id).map(|d| d.primary_view().clone()) else {
            return;
        };
        let light = cx.theme().kind.is_light();
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let decorations = &mut on.decorations;
        let Some(look) = decorations.range_look(of) else {
            return;
        };
        let now = view.read(cx).editor();
        let rope = now.rope();
        // The others stay, where the edits have moved them.
        let mut painted: Vec<Painted> = now.painted().to_vec();
        painted.retain(|p| !decorations.is_of(p.paint, of));
        let others = now.injections().filter(|(owner, _)| *owner == OWNER);
        let others = others.filter(|(_, i)| match i.style {
            InjectStyle::Painted(n) => !decorations.is_of(n, of),
            _ => false,
        });
        let mut texts: Vec<InlineDecoration> = others
            .map(|(_, i)| InlineDecoration {
                offset: i.offset,
                side: i.side,
                text: i.text.clone().into(),
                style: i.style,
                tooltip: None,
                on_click: None,
            })
            .collect();
        let number = match all.is_empty() {
            true => 0,
            false => decorations.number(look),
        };
        for (range, given) in all {
            let range = nv_lsp::to_byte_range(&rope, &range);
            let own = &given["renderOptions"];
            for (side, name) in [(InjectSide::Before, "before"), (InjectSide::After, "after")] {
                let Some((text, look)) = decorations.text_look(of, name, own, light) else {
                    continue;
                };
                texts.push(InlineDecoration {
                    offset: match side {
                        InjectSide::Before => range.start,
                        InjectSide::After => range.end,
                    },
                    side,
                    text: text.into(),
                    style: InjectStyle::Painted(decorations.number(look)),
                    tooltip: None,
                    on_click: None,
                });
            }
            let note = match &given["hoverMessage"] {
                Value::Null => None,
                Value::Array(all) if all.is_empty() => None,
                note => Some(note.to_string().into()),
            };
            painted.push(Painted {
                range,
                paint: number,
                note,
            });
        }
        let paints = decorations.paints(cx);
        decorations.theme = Some(cx.global::<ThemeGlobal>().0.clone());
        self.exthost_show_decorations(id, paints, painted, &texts, cx);
    }

    fn exthost_show_decorations(
        &self,
        id: DocId,
        paints: Rc<[Paint]>,
        painted: Vec<Painted>,
        texts: &[InlineDecoration],
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc(id) else {
            return;
        };
        let view = doc.primary_view().clone();
        view.update(cx, |v, cx| v.set_painted(painted, cx));
        doc.for_each_view(cx, |v, cx| {
            v.set_paints(paints.clone(), cx);
            v.set_inline_decorations(OWNER, texts.to_vec(), cx);
            // The ranges are all the views'.
            cx.notify();
        });
    }

    /// Type `of` is gone, and its ranges with it.
    fn exthost_drop_decorations(&mut self, of: &str, cx: &mut Context<Self>) {
        let Some(on) = self.exthost.on() else {
            return;
        };
        let editors: Vec<Value> = on.shown.iter().map(|e| json!(*e.id)).collect();
        for editor in editors {
            self.exthost_decorate(&editor, of, Vec::new(), cx);
        }
        if let Some(on) = self.exthost.on_mut() {
            let all = &mut on.decorations;
            all.types.remove(of);
            for look in &mut all.looks {
                if look.as_ref().is_some_and(|l| l.of == of) {
                    *look = None;
                }
            }
        }
    }

    /// The host is gone: so is all its extensions drew.
    pub(crate) fn exthost_undecorate(&mut self, was: Decorations, cx: &mut Context<Self>) {
        if was.looks.is_empty() {
            return;
        }
        let all: Vec<DocId> = self.documents.iter().map(|d| d.id).collect();
        for id in all {
            self.exthost_show_decorations(id, Rc::from([]), Vec::new(), &[], cx);
        }
    }

    /// Before a frame: the colours follow the theme.
    pub(crate) fn sync_decorations(&mut self, cx: &mut Context<Self>) {
        let now = cx.global::<ThemeGlobal>().0.clone();
        let Some(on) = self.exthost.on_mut() else {
            return;
        };
        let was = on.decorations.theme.as_mut();
        let Some(was) = was.filter(|was| !Arc::ptr_eq(was, &now)) else {
            return;
        };
        *was = now;
        let paints = on.decorations.paints(cx);
        for doc in &self.documents {
            doc.for_each_view(cx, |v, cx| {
                if !v.paints().is_empty() {
                    v.set_paints(paints.clone(), cx);
                }
            });
        }
    }

    /// What extensions say of the ranges around byte `at`: the contents of a hover.
    pub(crate) fn exthost_notes(&self, id: DocId, at: usize, cx: &App) -> Vec<Value> {
        let Some(doc) = self.doc(id) else {
            return Vec::new();
        };
        let painted = doc.primary_view().read(cx).editor().painted();
        let here = painted
            .iter()
            .filter(|p| p.range.start <= at && at <= p.range.end);
        let notes = here.filter_map(|p| serde_json::from_str(p.note.as_deref()?).ok());
        notes
            .flat_map(|note: Value| match note {
                Value::Array(all) => all,
                one => vec![one],
            })
            .map(|note| match note {
                Value::String(text) => json!({"value": text}),
                other => other,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_as_css_has_them() {
        let red: Hsla = gpui::rgb(0xff0000).into();
        for text in [
            "red",
            "#f00",
            "RGB(255, 0, 0)",
            "rgb(100% 0% 0%)",
            "hsl(0, 100%, 50%)",
        ] {
            assert_eq!(css_color(text), Some(red), "{text}");
        }
        assert_eq!(css_color("rgba(255,0,0,.5)").unwrap().a, 0.5);
        assert_eq!(css_color("rgb(1, 2)"), None);
        assert_eq!(css_color("editor/foreground"), None);
    }

    #[test]
    fn sides_are_read_as_css_has_them() {
        assert_eq!(widths("1px"), Some([1.0; 4]));
        assert_eq!(widths("0 0 2px 0"), Some([0.0, 0.0, 2.0, 0.0]));
        assert_eq!(widths("thin"), None);
        assert_eq!((gap("0 0 0 2em"), gap("0 16px"), gap("auto")), (3, 2, 0));
    }
}
