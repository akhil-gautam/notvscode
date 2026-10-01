//! Headless test DSL. `|` is a cursor; `«…»` is a selection whose head is the `|` right after
//! `«` (reversed) or right before `»` (forward); `«abc»` without a `|` is forward. The last
//! range in text order is primary unless one head is written `‖` instead of `|`. `\|`, `\‖`,
//! `\«`, `\»` and `\\` are literal characters. Malformed markup panics. Rendering is
//! canonical: selections always carry their head mark, and a primary that is not the last
//! range is marked `‖`.
use crate::{Editor, EditorOptions};
use nv_command::Args;
use nv_syntax::LanguageRegistry;
use nv_text::{Buffer, SelRange, Selections};

const MARKS: [char; 5] = ['|', '‖', '«', '»', '\\'];

pub fn parse(marked: &str) -> (String, Selections) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut primary: Option<usize> = None;
    // (start, head mark position) of the open selection
    let mut open: Option<(usize, Option<usize>)> = None;
    let mut chars = marked.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(e) if MARKS.contains(&e) => text.push(e),
                other => panic!("bad escape \\{other:?} in {marked:?}"),
            },
            '«' => {
                assert!(open.is_none(), "nested « in {marked:?}");
                open = Some((text.len(), None));
            }
            '»' => {
                let (start, head) = open
                    .take()
                    .unwrap_or_else(|| panic!("» without « in {marked:?}"));
                let end = text.len();
                ranges.push(match head {
                    Some(h) if h == start && start != end => SelRange::new(end, start),
                    Some(h) if h != end => panic!("head inside a selection in {marked:?}"),
                    _ => SelRange::new(start, end),
                });
            }
            '|' | '‖' => {
                if c == '‖' {
                    assert!(primary.is_none(), "two primary marks in {marked:?}");
                    primary = Some(ranges.len());
                }
                match &mut open {
                    Some((_, Some(_))) => panic!("two heads in one selection in {marked:?}"),
                    Some((_, head)) => *head = Some(text.len()),
                    None => ranges.push(SelRange::cursor(text.len())),
                }
            }
            c => text.push(c),
        }
    }
    assert!(open.is_none(), "unclosed « in {marked:?}");
    assert!(!ranges.is_empty(), "no cursor in {marked:?}");
    let primary = primary.unwrap_or(ranges.len() - 1);
    (text, Selections::from_ranges(ranges, primary))
}

pub fn render(text: &str, selections: &Selections) -> String {
    let last = selections.len() - 1;
    let mut marks: Vec<(usize, u8, &str)> = Vec::new();
    for (i, r) in selections.ranges().iter().enumerate() {
        let head = if i == selections.primary_index() && i != last {
            "‖"
        } else {
            "|"
        };
        if r.is_empty() {
            marks.push((r.head, 1, head));
        } else if r.is_reversed() {
            marks.push((r.start(), 0, "«"));
            marks.push((r.start(), 0, head));
            marks.push((r.end(), 2, "»"));
        } else {
            marks.push((r.start(), 0, "«"));
            marks.push((r.end(), 2, head));
            marks.push((r.end(), 2, "»"));
        }
    }
    // At equal offsets a closing mark comes before a cursor before an opening one; the sort is
    // stable, so a selection's own marks keep their order.
    marks.sort_by_key(|(at, order, _)| (*at, 2 - *order));
    let mut out = String::new();
    let mut last_at = 0;
    for (at, _, mark) in marks {
        push_escaped(&mut out, &text[last_at..at]);
        out.push_str(mark);
        last_at = at;
    }
    push_escaped(&mut out, &text[last_at..]);
    out
}

fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        if MARKS.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// A plain-text editor with default options.
pub fn editor(marked: &str) -> Editor {
    editor_with(marked, None, EditorOptions::default())
}

/// An editor for a built-in language id ("rust", "python", …) or plain text.
pub fn editor_with(marked: &str, language: Option<&str>, options: EditorOptions) -> Editor {
    let (text, selections) = parse(marked);
    let lang = language.map(|id| {
        LanguageRegistry::builtin()
            .by_id(id)
            .unwrap_or_else(|| panic!("unknown language {id}"))
    });
    let mut ed = Editor::new(Buffer::new(&text), lang, options);
    ed.selections = selections;
    ed
}

pub fn marked(ed: &Editor) -> String {
    render(&ed.text(), ed.selections())
}

/// Run one command by id with no args, then render.
pub fn run(marked_before: &str, command: &str) -> String {
    let mut ed = editor(marked_before);
    exec(&mut ed, command)
}

/// Run a registered command with no args on `ed`, then render.
pub fn exec(ed: &mut Editor, command: &str) -> String {
    assert!(
        ed.run(command, &Args::none()).unwrap(),
        "{command} not registered"
    );
    marked(ed)
}

/// Run `type` with `{"text": text}` on `ed`, then render.
pub fn type_into(ed: &mut Editor, text: &str) -> String {
    let args = Args(serde_json::json!({ "text": text }));
    assert!(ed.run("type", &args).unwrap());
    marked(ed)
}

/// How many times the editor scanned its text for unmatched closing brackets.
pub fn bracket_scans(ed: &Editor) -> usize {
    ed.bracket_scans
}

/// Bytes the bracket pair scanner has read in all.
pub fn bracket_work(ed: &Editor) -> usize {
    ed.brackets.scanned
}
