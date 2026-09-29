use nv_syntax::{LanguageRegistry, SyntaxState};
use nv_text::{Buffer, SelRange, Selections, UndoGroup};
use proptest::prelude::*;

const SEED: &str = "fn main() {\r\n    let s = \"é😀\";\n    if s.len() > 2 { return; }\r}\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn random_edits_keep_the_tree_equal_to_a_fresh_parse(
        edits in proptest::collection::vec((0usize..200, 0usize..6, "[a-z{}\"\\r\\n é;]{0,4}"), 1..8)
    ) {
        let reg = LanguageRegistry::builtin();
        let lang = reg.by_id("rust").unwrap();
        let mut b = Buffer::new(SEED);
        let mut s = SyntaxState::new(lang.clone(), b.rope());
        for (at, del, text) in edits {
            let len = b.rope().len_bytes();
            let start = b.rope().clip(at.min(len), nv_text::Bias::Left);
            let end = b.rope().clip((start + del).min(len), nv_text::Bias::Right);
            let sel = Selections::single(SelRange::cursor(start));
            let _ = b.edit(&[(start..end, text.as_str())], &sel, UndoGroup::Break);
            for c in b.take_changes() {
                s.edit(&c.changes, &c.text_after);
            }
        }
        let got = s.tree().unwrap().root_node().to_sexp();
        let mut fresh = SyntaxState::new(lang, b.rope());
        prop_assert_eq!(got, fresh.tree().unwrap().root_node().to_sexp());
    }
}
