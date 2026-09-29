//! Headless test DSL. `|` is a cursor; `«…»` is a selection whose head is the `|` inside it
//! (`«abc|»` forward, `«|abc»` reversed; `«abc»` = forward). Rendering is canonical: selections
//! always carry their `|`. The last range in text order is primary.
use crate::{Editor, EditorOptions};
use nv_command::Args;
use nv_syntax::LanguageRegistry;
use nv_text::{Buffer, SelRange, Selections};

pub fn parse(marked: &str) -> (String, Selections) {
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut open: Option<(usize, Option<usize>)> = None;
    for c in marked.chars() {
        match c {
            '«' => open = Some((text.len(), None)),
            '»' => {
                let (start, head) = open.take().expect("» without «");
                let end = text.len();
                ranges.push(if head == Some(start) && start != end {
                    SelRange::new(end, start)
                } else {
                    SelRange::new(start, end)
                });
            }
            '|' => match &mut open {
                Some((_, head)) => *head = Some(text.len()),
                None => ranges.push(SelRange::cursor(text.len())),
            },
            c => text.push(c),
        }
    }
    assert!(open.is_none(), "unclosed « in {marked:?}");
    assert!(!ranges.is_empty(), "no cursor in {marked:?}");
    let primary = ranges.len() - 1;
    (text, Selections::from_ranges(ranges, primary))
}

pub fn render(text: &str, selections: &Selections) -> String {
    let mut marks: Vec<(usize, u8, &str)> = Vec::new();
    for r in selections.ranges() {
        if r.is_empty() {
            marks.push((r.head, 1, "|"));
        } else if r.is_reversed() {
            marks.push((r.start(), 0, "«|"));
            marks.push((r.end(), 2, "»"));
        } else {
            marks.push((r.start(), 0, "«"));
            marks.push((r.end(), 2, "|»"));
        }
    }
    // At equal offsets a closing mark comes before an opening one.
    marks.sort_by_key(|(at, order, _)| (*at, 2 - *order));
    let mut out = String::new();
    let mut last = 0;
    for (at, _, mark) in marks {
        out.push_str(&text[last..at]);
        out.push_str(mark);
        last = at;
    }
    out.push_str(&text[last..]);
    out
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
