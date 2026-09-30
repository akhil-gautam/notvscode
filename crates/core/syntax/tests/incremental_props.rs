mod common;

use common::shape;
use nv_syntax::{LanguageRegistry, SyntaxState};
use nv_text::{Bias, Buffer, SelRange, Selections, UndoGroup};
use proptest::prelude::*;

const SEED: &str = "fn main() {\r\n    let s = \"é😀\";\n    if s.len() > 2 { return; }\r}\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn random_edits_keep_the_tree_equal_to_a_fresh_parse(
        steps in proptest::collection::vec(
            (
                proptest::collection::vec((0usize..200, 0usize..6, "[a-z{}\"\\r\\n é;]{0,4}"), 1..4),
                any::<bool>(),
            ),
            1..8,
        )
    ) {
        let reg = LanguageRegistry::builtin();
        let lang = reg.by_id("rust").unwrap();
        let mut b = Buffer::new(SEED);
        let mut s = SyntaxState::new(lang.clone(), b.rope());
        for (mut group, undo) in steps {
            // Several disjoint ranges in one `Buffer::edit`, so one change set has many ops.
            group.sort_by_key(|g| g.0);
            let len = b.rope().len_bytes();
            let mut edits = Vec::new();
            let mut prev_end = 0;
            for (at, del, text) in &group {
                let start = b.rope().clip((*at).clamp(prev_end, len), Bias::Right);
                let end = b.rope().clip((start + del).min(len), Bias::Right);
                if start < prev_end {
                    continue;
                }
                edits.push((start..end, text.as_str()));
                prev_end = end;
            }
            let sel = Selections::single(SelRange::cursor(0));
            let _ = b.edit(&edits, &sel, UndoGroup::Break);
            if undo {
                b.undo();
            }
            for c in b.take_changes() {
                s.edit(&c.changes, &c.text_after);
            }
        }
        let got = shape(s.tree().unwrap());
        let mut fresh = SyntaxState::new(lang, b.rope());
        prop_assert_eq!(got, shape(fresh.tree().unwrap()), "text {:?}", b.text());
    }
}
