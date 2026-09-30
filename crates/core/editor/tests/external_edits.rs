use nv_editor::testing::{editor, exec, marked, type_into};
use nv_editor::{Editor, EditorOptions};
use nv_text::{Buffer, TextEdit};

fn edit(range: std::ops::Range<usize>, text: &str) -> TextEdit {
    TextEdit {
        range,
        new_text: text.into(),
    }
}

#[test]
fn external_edits_are_one_undo_step_between_typing() {
    let mut ed = editor("fn main() {|}\n");
    type_into(&mut ed, "a");
    // An agent rewrites two places at once, listed out of order.
    ed.apply_edits(&[edit(14..14, "// end\n"), edit(0..2, "pub fn")])
        .expect("edits");
    assert_eq!(marked(&ed), "pub fn main() {a|}\n// end\n");
    type_into(&mut ed, "b");
    assert_eq!(exec(&mut ed, "undo"), "pub fn main() {a|}\n// end\n");
    assert_eq!(exec(&mut ed, "undo"), "fn main() {a|}\n");
    assert_eq!(exec(&mut ed, "undo"), "fn main() {|}\n");
    assert_eq!(exec(&mut ed, "redo"), "fn main() {a|}\n");
    assert_eq!(exec(&mut ed, "redo"), "pub fn main() {a|}\n// end\n");
}

#[test]
fn bad_external_edits_change_nothing() {
    let mut ed = editor("ab|c");
    let version = ed.version();
    assert!(ed.apply_edits(&[edit(0..2, "x"), edit(1..3, "y")]).is_err());
    assert!(ed.apply_edits(&[edit(2..9, "x")]).is_err());
    assert_eq!((marked(&ed), ed.version()), ("ab|c".to_string(), version));
    ed.apply_edits(&[]).expect("no edits");
    assert_eq!(ed.version(), version);
}

#[test]
fn read_only_editors_ignore_external_edits() {
    let options = EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    };
    let mut ed = Editor::new(Buffer::new("abc"), None, options);
    ed.apply_edits(&[edit(0..1, "x")]).expect("ignored");
    assert_eq!(ed.text(), "abc");
}
