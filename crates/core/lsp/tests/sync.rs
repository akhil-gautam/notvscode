use nv_lsp::content_changes;
use nv_lsp::lsp::{Position, TextDocumentContentChangeEvent};
use nv_text::{ChangeSet, Rope};
use proptest::prelude::*;

/// A server's view: apply content changes in order, with UTF-16 columns and LSP lines, on a
/// plain `String` (an implementation independent of the rope).
fn apply(text: &str, changes: &[TextDocumentContentChangeEvent]) -> String {
    let mut text = text.to_string();
    for c in changes {
        let r = c.range.expect("incremental");
        let (a, b) = (offset(&text, r.start), offset(&text, r.end));
        text.replace_range(a..b, &c.text);
    }
    text
}

fn offset(text: &str, p: Position) -> usize {
    let mut line = 0;
    let mut i = 0;
    let bytes = text.as_bytes();
    while line < p.line {
        match bytes.get(i) {
            None => return text.len(),
            Some(b'\n') => line += 1,
            Some(b'\r') if bytes.get(i + 1) != Some(&b'\n') => line += 1,
            _ => {}
        }
        i += 1;
    }
    let mut units = 0;
    for (j, ch) in text[i..].char_indices() {
        if units >= p.character || ch == '\n' || ch == '\r' {
            return i + j;
        }
        units += ch.len_utf16() as u32;
    }
    text.len()
}

#[test]
fn a_replacement_is_one_change() {
    let old = Rope::from_str("let x = 1;\nlet y = 2;\n");
    let cs = ChangeSet::from_edits(old.len_bytes(), &[(4..5, "value"), (15..16, "other")]);
    let changes = content_changes(&old, &cs);
    assert_eq!(changes.len(), 2);
    // Backwards: the later edit first, so both ranges are in the old text's coordinates.
    assert_eq!(changes[0].range.unwrap().start, Position::new(1, 4));
    assert_eq!(changes[0].text, "other");
    assert_eq!(changes[1].range.unwrap().start, Position::new(0, 4));
    assert_eq!(
        apply(&old.to_string(), &changes),
        "let value = 1;\nlet other = 2;\n"
    );
}

#[test]
fn edits_around_line_breaks_and_wide_chars() {
    let old = Rope::from_str("😀a\r\nb\rc");
    let cs = ChangeSet::from_edits(old.len_bytes(), &[(4..5, "é\n"), (7..8, ""), (9..9, "!")]);
    let mut new = old.clone();
    cs.apply(&mut new).unwrap();
    assert_eq!(
        apply(&old.to_string(), &content_changes(&old, &cs)),
        new.to_string()
    );
}

fn text_strategy() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just("a"),
            Just("bc"),
            Just("\n"),
            Just("\r\n"),
            Just("\r"),
            Just("é"),
            Just("😀"),
            Just(" ")
        ],
        0..30,
    )
    .prop_map(|v| v.concat())
}

proptest! {
    #[test]
    fn the_server_ends_with_the_same_text(
        text in text_strategy(),
        edits in proptest::collection::vec((0usize..64, 0usize..8, text_strategy()), 0..6),
    ) {
        let old = Rope::from_str(&text);
        // Snap random offsets to sorted, disjoint, valid edit ranges.
        let len = old.len_bytes();
        let mut ranges: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        let mut floor = 0;
        for (start, del, ins) in edits {
            let s = old.clip(start.min(len).max(floor), nv_text::Bias::Right);
            let e = old.clip((s + del).min(len), nv_text::Bias::Right);
            if s < floor || e < s {
                continue;
            }
            ranges.push((s..e, ins));
            floor = e;
        }
        let refs: Vec<(std::ops::Range<usize>, &str)> =
            ranges.iter().map(|(r, t)| (r.clone(), t.as_str())).collect();
        let cs = ChangeSet::from_edits(len, &refs);
        let mut new = old.clone();
        prop_assume!(cs.apply(&mut new).is_ok());
        prop_assert_eq!(apply(&text, &content_changes(&old, &cs)), new.to_string());
    }
}
