use nv_lsp::format::{edits_intersect, minimal_edits, selection_ranges};
use nv_lsp::lsp::{self, Position, Range};
use nv_text::{Rope, TextEdit};

fn r(a: (u32, u32), b: (u32, u32)) -> Range {
    Range::new(Position::new(a.0, a.1), Position::new(b.0, b.1))
}

#[test]
fn an_empty_selection_is_its_line_and_touching_ranges_join() {
    let rope = Rope::from_str("one\ntwo  \nthree\nfour\n");
    let cursor = 5..5;
    assert_eq!(selection_ranges(&rope, &[cursor]), vec![r((1, 0), (1, 5))]);
    // Line 1 (empty cursor) touches the selection ending there; line 3 stays apart.
    assert_eq!(
        selection_ranges(&rope, &[16..18, 0..4, 5..5]),
        vec![r((0, 0), (1, 5)), r((3, 0), (3, 2))]
    );
}

#[test]
fn a_whole_text_replacement_shrinks_to_what_changes() {
    let rope = Rope::from_str("fn a() {  \n    x;\n}\n");
    let edits = vec![TextEdit {
        range: 0..rope.len_bytes(),
        new_text: "fn a() {\n    x;\n}\n".into(),
    }];
    assert_eq!(
        minimal_edits(&rope, edits),
        vec![TextEdit {
            range: 8..10,
            new_text: String::new(),
        }]
    );
    let same = vec![TextEdit {
        range: 0..2,
        new_text: "fn".into(),
    }];
    assert!(minimal_edits(&rope, same).is_empty(), "no change, no edit");
    // Multi-byte text keeps char boundaries.
    let rope = Rope::from_str("é1é");
    let edits = vec![TextEdit {
        range: 0..rope.len_bytes(),
        new_text: "é2é".into(),
    }];
    assert_eq!(
        minimal_edits(&rope, edits),
        vec![TextEdit {
            range: 2..3,
            new_text: "2".into(),
        }]
    );
}

#[test]
fn edits_for_different_ranges_that_touch_intersect() {
    let rope = Rope::from_str("aaaa\nbbbb\ncccc\n");
    let edit = |a: (u32, u32), b: (u32, u32)| lsp::TextEdit {
        range: r(a, b),
        new_text: String::new(),
    };
    let apart = vec![vec![edit((0, 1), (0, 2))], vec![edit((2, 0), (2, 1))]];
    assert!(!edits_intersect(&rope, &apart));
    let touching = vec![vec![edit((0, 1), (0, 2))], vec![edit((0, 2), (0, 3))]];
    assert!(edits_intersect(&rope, &touching));
    // Within one range's edits, touching is fine.
    let one = vec![vec![edit((0, 1), (0, 2)), edit((0, 2), (0, 3))]];
    assert!(!edits_intersect(&rope, &one));
}

#[test]
fn changes_in_several_places_become_separate_edits() {
    let rope = Rope::from_str("a  \nbb\ncc  \n");
    let edits = vec![TextEdit {
        range: 0..rope.len_bytes(),
        new_text: "a\nbb\ncc\n".into(),
    }];
    assert_eq!(
        minimal_edits(&rope, edits),
        vec![
            TextEdit {
                range: 1..3,
                new_text: String::new(),
            },
            TextEdit {
                range: 9..11,
                new_text: String::new(),
            },
        ]
    );
    // Lines added and removed.
    let rope = Rope::from_str("x\ny\nz\n");
    let edits = vec![TextEdit {
        range: 0..rope.len_bytes(),
        new_text: "x\nnew\nz\nend\n".into(),
    }];
    let mut text = rope.to_string();
    let mut out = minimal_edits(&rope, edits);
    out.sort_by_key(|e| std::cmp::Reverse(e.range.start));
    for e in &out {
        text.replace_range(e.range.clone(), &e.new_text);
    }
    assert_eq!(text, "x\nnew\nz\nend\n");
    assert!(
        out.iter().all(|e| e.range.start >= 2),
        "`x` is kept: {out:?}"
    );
}

#[test]
fn minimal_edits_always_produce_the_new_text() {
    // Pseudo-random line lists over a small alphabet, so lines repeat.
    let mut seed = 7u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for _ in 0..200 {
        let mut text = || -> String {
            let n = next() % 12;
            (0..n)
                .map(|_| ["a\n", "b\n", "a \n", "ä\n", "\n", "cc"][next() % 6])
                .collect()
        };
        let (old, new) = (text(), text());
        let rope = Rope::from_str(&old);
        let edits = vec![TextEdit {
            range: 0..old.len(),
            new_text: new.clone(),
        }];
        let mut out = minimal_edits(&rope, edits);
        out.sort_by_key(|e| std::cmp::Reverse(e.range.start));
        let mut got = old.clone();
        for e in &out {
            got.replace_range(e.range.clone(), &e.new_text);
        }
        assert_eq!(got, new, "from {old:?}: {out:?}");
    }
}
