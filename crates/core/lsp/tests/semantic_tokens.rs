use nv_lsp::lsp::SemanticTokensEdit;
use nv_lsp::semantic_tokens::{Token, apply_edits, byte_ranges, decode, flatten, unflatten};
use nv_text::Rope;

#[test]
fn relative_tokens_decode_to_absolute_positions() {
    // `fn` at 0:0, `add` at 0:3, then `x` at 2:4; a trailing partial token is ignored.
    let data = unflatten(&[0, 0, 2, 0, 0, 0, 3, 3, 1, 1, 2, 4, 1, 2, 0, 9, 9]);
    assert_eq!(data.len(), 3);
    assert_eq!(
        decode(&data),
        [
            Token {
                line: 0,
                start: 0,
                length: 2,
                token_type: 0,
                modifiers: 0
            },
            Token {
                line: 0,
                start: 3,
                length: 3,
                token_type: 1,
                modifiers: 1
            },
            Token {
                line: 2,
                start: 4,
                length: 1,
                token_type: 2,
                modifiers: 0
            },
        ]
    );
}

#[test]
fn delta_edits_splice_the_previous_data() {
    let old = unflatten(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    // Offsets count integers, not tokens.
    let edits = [
        SemanticTokensEdit {
            start: 7,
            delete_count: 3,
            data: None,
        },
        SemanticTokensEdit {
            start: 5,
            delete_count: 2,
            data: Some(unflatten(&[0, 1, 2, 3, 4])),
        },
    ];
    let new = apply_edits(&old, &edits).unwrap();
    assert_eq!(flatten(&new), [1, 2, 3, 4, 5, 0, 1, 2, 3, 4]);
    // An edit past the end, or deleting more than there is, is refused.
    let bad = [SemanticTokensEdit {
        start: 11,
        delete_count: 0,
        data: None,
    }];
    assert_eq!(apply_edits(&old, &bad), None);
    let bad = [SemanticTokensEdit {
        start: 8,
        delete_count: 5,
        data: None,
    }];
    assert_eq!(apply_edits(&old, &bad), None);
}

#[test]
fn tokens_become_byte_ranges_clipped_to_their_line() {
    // UTF-16 columns: `é` is one unit, two bytes; `😀` two units, four bytes.
    let rope = Rope::from_str("é ab\n😀 cd\n");
    let tokens = [
        Token {
            line: 0,
            start: 2,
            length: 2,
            token_type: 1,
            modifiers: 0,
        },
        Token {
            line: 1,
            start: 3,
            length: 9,
            token_type: 2,
            modifiers: 4,
        },
        // Empty, or past the text: dropped.
        Token {
            line: 1,
            start: 0,
            length: 0,
            token_type: 0,
            modifiers: 0,
        },
        Token {
            line: 9,
            start: 0,
            length: 1,
            token_type: 0,
            modifiers: 0,
        },
    ];
    assert_eq!(byte_ranges(&rope, &tokens), [(3..5, 1, 0), (11..13, 2, 4)]);
}
