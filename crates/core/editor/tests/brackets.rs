//! Bracket pair colourization: which bracket gets which colour class, from VS Code's
//! `BracketPairsTree` (`parseList` / `parseChild` / `getBracketsInRange`), over windows.
use nv_editor::brackets::{EXACT_LOOKAHEAD, MAX_LOOKAHEAD, MAX_LOOKBACK};
use nv_editor::testing::{bracket_work, editor, editor_with};
use nv_editor::{BracketClass, BracketMark, Editor, EditorOptions};
use nv_text::TextEdit;
use std::ops::Range;

fn show(text: &str, marks: &[BracketMark]) -> String {
    marks
        .iter()
        .map(|m| match m.class {
            BracketClass::Level(n) => format!("{}{n}", &text[m.range.clone()]),
            BracketClass::Unexpected => format!("{}!", &text[m.range.clone()]),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn colours_in(ed: &mut Editor, range: Range<usize>, independent: bool) -> String {
    let text = ed.text();
    let marks = ed.bracket_marks(range, independent);
    show(&text, &marks)
}

fn colours(ed: &mut Editor) -> String {
    let len = ed.text().len();
    colours_in(ed, 0..len, false)
}

fn lang(language: &str, text: &str) -> Editor {
    editor_with(
        &format!("{text}|"),
        Some(language),
        EditorOptions::default(),
    )
}

/// An editor over `text` as it is, for sizes the test DSL would crawl through.
fn raw(language: &str, text: &str) -> Editor {
    let lang = nv_syntax::LanguageRegistry::builtin().by_id(language);
    Editor::new(nv_text::Buffer::new(text), lang, EditorOptions::default())
}

#[test]
fn nested_pairs_take_a_class_per_depth() {
    assert_eq!(colours(&mut lang("rust", "((()))")), "(0 (1 (2 )2 )1 )0");
    assert_eq!(colours(&mut lang("rust", "{[()]}")), "{0 [1 (2 )2 ]1 }0");
    // Siblings start over.
    assert_eq!(colours(&mut lang("rust", "(a)(b)")), "(0 )0 (0 )0");
}

#[test]
fn the_class_wraps_at_thirty() {
    let text = format!("{}{}", "(".repeat(32), ")".repeat(32));
    let ed = &mut lang("rust", &text);
    let shown = colours(ed);
    let words: Vec<&str> = shown.split(' ').collect();
    assert_eq!(words[0], "(0");
    assert_eq!(words[29], "(29");
    assert_eq!(words[30], "(0");
    assert_eq!(words[31], "(1");
    assert_eq!(words[32], ")1");
}

#[test]
fn an_independent_pool_counts_each_bracket_type_alone() {
    let mut ed = lang("rust", "([(a)])");
    let len = ed.text().len();
    assert_eq!(colours_in(&mut ed, 0..len, false), "(0 [1 (2 )2 ]1 )0");
    assert_eq!(colours_in(&mut ed, 0..len, true), "(0 [0 (1 )1 ]0 )0");
}

#[test]
fn an_unclosed_opener_and_an_unexpected_closer_are_red() {
    assert_eq!(colours(&mut lang("rust", "(a")), "(!");
    assert_eq!(colours(&mut lang("rust", "a)")), ")!");
    assert_eq!(colours(&mut lang("rust", "(()")), "(! (1 )1");
}

#[test]
fn a_closer_of_the_wrong_type_closes_what_it_can() {
    // `]` is no closer for `(`: unexpected; `(` stays unclosed.
    assert_eq!(colours(&mut lang("rust", "(]")), "(! ]!");
    // `]` closes the `[` further out; the `(` inside it is left unclosed.
    assert_eq!(colours(&mut lang("rust", "[(]")), "[0 (! ]0");
    assert_eq!(colours(&mut lang("rust", "[(])")), "[0 (! ]0 )!");
    assert_eq!(colours(&mut lang("rust", "([)]")), "(0 [! )0 ]!");
}

#[test]
fn brackets_in_strings_comments_and_chars_are_ignored() {
    let mut ed = lang("rust", "f(\"(\", /* ) */ ']'); // (\n");
    assert_eq!(colours(&mut ed), "(0 )0");
    let mut ed = lang("python", "f(\"(\", [1]) # )\n");
    assert_eq!(colours(&mut ed), "(0 [1 ]1 )0");
    let mut ed = lang("json", "{\"a(\": [1]}");
    assert_eq!(colours(&mut ed), "{0 [1 ]1 }0");
}

#[test]
fn plain_text_has_no_colourized_pairs_but_flags_stray_brackets() {
    // VS Code registers plain text with `colorizedBracketPairs: []`.
    assert_eq!(colours(&mut editor("(a [b] c)|")), "");
    assert_eq!(colours(&mut editor("(a [b c|")), "(! [!");
    assert_eq!(colours(&mut editor("a) b|")), ")!");
    assert_eq!(
        colours(&mut lang("markdown", "see (this) and (that|")),
        "(!"
    );
}

#[test]
fn a_template_substitution_is_code_whose_pair_does_not_count_in_typescript() {
    // TypeScript's colorized pairs do not list `${`: its pair gets no colour and no depth.
    let mut ed = lang("typescript", "`${f(x)}`");
    assert_eq!(colours(&mut ed), "(0 )0");
    // JavaScript's default colorized pairs are all its brackets.
    let mut ed = lang("javascript", "`${f(x)}`");
    assert_eq!(colours(&mut ed), "${0 (1 )1 }0");
}

#[test]
fn typescript_angle_brackets_pair_only_in_type_arguments() {
    let mut ed = lang(
        "typescript",
        "type X = Array<Map<K, V>>; const y = a < b; const z = a > b; f(<T>y);",
    );
    assert_eq!(colours(&mut ed), "<0 <1 >1 >0 (0 )0");
}

#[test]
fn pairs_nest_at_most_150_deep() {
    // VS Code's parser reads an opener at `level > 300` (two levels per pair) as text.
    let text = format!("{}{}", "(".repeat(151), ")".repeat(151));
    let mut ed = lang("rust", &text);
    let marks = ed.bracket_marks(0..text.len(), false);
    assert_eq!(marks.len(), 150 * 2 + 1);
    // The 151st opener is text, so its closer has nothing to close.
    assert_eq!(marks.last().unwrap().class, BracketClass::Unexpected);
    assert_eq!(marks.last().unwrap().range, 301..302);
    assert_eq!(marks[149].class, BracketClass::Level(149 % 30));
}

#[test]
fn only_marks_in_the_asked_range_come_back_but_the_state_before_it_counts() {
    let mut ed = lang("rust", "fn f() {\n    let x = [1,\n        (2)];\n}\n");
    let text = ed.text();
    let third = text.find("        (2)").unwrap();
    let marks = ed.bracket_marks(third..third + 12, false);
    assert_eq!(show(&text, &marks), "(2 )2 ]1");
    assert!(marks.iter().all(|m| m.range.start >= third));
}

#[test]
fn an_opener_closed_below_the_window_is_not_red() {
    let mut ed = lang("rust", "fn f() {\n    a;\n    b;\n}\n");
    let text = ed.text();
    let marks = ed.bracket_marks(0..text.find("    a").unwrap(), false);
    assert_eq!(show(&text, &marks), "(0 )0 {0");
    // Unclosed to the end of the text: red.
    let mut ed = lang("rust", "fn f() {\n    a;\n    b;\n");
    let text = ed.text();
    let marks = ed.bracket_marks(0..text.find("    a").unwrap(), false);
    assert_eq!(show(&text, &marks), "(0 )0 {!");
}

#[test]
fn a_line_over_ten_thousand_chars_is_not_scanned() {
    let long = format!("{}(", "x".repeat(10_001));
    let text = format!("(\n{long}\n)\n");
    let mut ed = lang("rust", &text);
    // Neither its bracket nor its effect on nesting: the first and last pair up.
    assert_eq!(colours(&mut ed), "(0 )0");
    let ok = format!("(\n{}(\n)\n)\n", "x".repeat(9_999));
    let mut ed = lang("rust", &ok);
    assert_eq!(colours(&mut ed), "(0 (1 )1 )0");
}

#[test]
fn edits_move_the_colours_with_the_text() {
    let mut ed = lang("rust", "{\n    (a)\n}\n");
    assert_eq!(colours(&mut ed), "{0 (1 )1 }0");
    ed.apply_edits(&[TextEdit {
        range: 0..0,
        new_text: "(\n".into(),
    }])
    .unwrap();
    assert_eq!(colours(&mut ed), "(! {1 (2 )2 }1");
    ed.apply_edits(&[TextEdit {
        range: ed.text().len()..ed.text().len(),
        new_text: ")\n".into(),
    }])
    .unwrap();
    assert_eq!(colours(&mut ed), "(0 {1 (2 )2 }1 )0");
}

// A file of 300 000 lines (4.5M chars, under VS Code's 5e6 limit): the work for one window and for a window after an edit far
// above it is bounded, whatever the file's size.
#[test]
fn a_window_in_a_huge_file_scans_a_bounded_amount() {
    let line = "fn f() { (x) }\n";
    let text = line.repeat(300_000);
    let mut ed = raw("rust", &text);
    let total = ed.text().len();
    let rows_bytes = 50 * line.len();
    // The window at the end of the file, state never computed before.
    let window = total - rows_bytes..total;
    let before = bracket_work(&ed);
    let t = std::time::Instant::now();
    let shown = colours_in(&mut ed, window, false);
    let elapsed = t.elapsed();
    assert!(shown.starts_with("(0 )0 {0 (1 )1 }0"), "{shown}");
    let scanned = bracket_work(&ed) - before;
    assert!(
        scanned <= MAX_LOOKBACK + 2 * MAX_LOOKAHEAD + rows_bytes,
        "scanned {scanned} bytes for one window"
    );
    assert!(elapsed.as_millis() < 500, "{elapsed:?}");
    // An edit at the very top, then the window again: bounded too.
    ed.apply_edits(&[TextEdit {
        range: 0..0,
        new_text: "(".into(),
    }])
    .unwrap();
    let before = bracket_work(&ed);
    let window = total - rows_bytes..total + 1;
    colours_in(&mut ed, window, false);
    let scanned = bracket_work(&ed) - before;
    assert!(
        scanned <= MAX_LOOKBACK + 2 * MAX_LOOKAHEAD + rows_bytes,
        "scanned {scanned} bytes after an edit"
    );
}

// Spec: "prepaint+paint < 4 ms for 100 visible rows". The colours of a window the view has
// already laid checkpoints for (scrolling, typing) cost far less than the frame budget.
#[test]
fn the_marks_of_a_hundred_rows_fit_the_frame_budget() {
    let line = "impl<'a, T> Foo<'a, T> { fn bar(&mut self, x: &[u8]) -> Vec<T> { (x[0], {1}) } }\n";
    let text = line.repeat(50_000);
    let mut ed = raw("rust", &text);
    let at = 20_000 * line.len();
    let window = at..at + 100 * line.len();
    // The first look lays the checkpoints; the frames after it are the budget.
    colours_in(&mut ed, window.clone(), false);
    let frames = 20;
    let t = std::time::Instant::now();
    let mut marks = 0;
    for _ in 0..frames {
        marks += ed.bracket_marks(window.clone(), false).len();
    }
    let frame = t.elapsed() / frames;
    assert!(marks > 0);
    // Wall time only in an optimized build: a loaded debug run is no measure of a frame.
    #[cfg(not(debug_assertions))]
    assert!(
        frame < std::time::Duration::from_millis(2),
        "{frame:?} a frame"
    );
    let _ = frame;
}

// A window far from the top is read once from MAX_LOOKBACK before it; the frames after that
// (and a scroll on from it) start from the checkpoints that read laid.
#[test]
fn a_far_window_is_read_once_and_the_frames_after_it_start_at_its_checkpoints() {
    let line = "fn f() { (x) }\n";
    let text = line.repeat(200_000);
    let mut ed = raw("rust", &text);
    let rows_bytes = 50 * line.len();
    let at = 150_000 * line.len();
    let before = bracket_work(&ed);
    colours_in(&mut ed, at..at + rows_bytes, false);
    let first = bracket_work(&ed) - before;
    assert!(
        first >= MAX_LOOKBACK / 2,
        "the first read looks back: {first}"
    );
    for step in 0..5 {
        let at = at + step * 20 * line.len();
        let before = bracket_work(&ed);
        colours_in(&mut ed, at..at + rows_bytes, false);
        let scanned = bracket_work(&ed) - before;
        assert!(
            scanned <= (128 + 50 + 20) * line.len() + rows_bytes,
            "frame {step} scanned {scanned} bytes"
        );
    }
}

#[test]
fn typing_in_view_scans_from_the_nearest_checkpoint() {
    let line = "fn f() { (x) }\n";
    let text = line.repeat(5_000);
    let mut ed = raw("rust", &text);
    let rows_bytes = 50 * line.len();
    let end = text.len();
    // Looking at the end lays checkpoints on the way (the file is within the lookback).
    colours_in(&mut ed, end - rows_bytes..end, false);
    let at = 3_000 * line.len();
    ed.apply_edits(&[TextEdit {
        range: at..at,
        new_text: "()".into(),
    }])
    .unwrap();
    let before = bracket_work(&ed);
    let shown = colours_in(&mut ed, at..at + rows_bytes, false);
    let scanned = bracket_work(&ed) - before;
    assert!(shown.starts_with("(0 )0 (0 )0 {0"), "{shown}");
    // From the checkpoint above the edit to the end of the window, not from the top.
    assert!(
        scanned <= (128 + 50 + 1) * line.len() + 2 * rows_bytes,
        "scanned {scanned} bytes"
    );
}

// VS Code builds no bracket tree for a text over 5e6 characters (`get canBuildAST(){return
// this.textModel.getValueLength()<=5e6}`), so it colours nothing there.
#[test]
fn a_text_over_five_million_chars_has_no_bracket_colours() {
    let head = "()\n";
    let at_limit = format!("{head}{}a", "a\n".repeat(2_499_998));
    assert_eq!(at_limit.len(), 5_000_000);
    let mut ed = raw("rust", &at_limit);
    assert_eq!(colours_in(&mut ed, 0..3, false), "(0 )0");
    let over = format!("{head}{}aa", "a\n".repeat(2_499_998));
    let mut ed = raw("rust", &over);
    assert_eq!(colours_in(&mut ed, 0..3, false), "");
}

#[test]
fn the_limit_counts_utf16_units_not_bytes() {
    // 2.6M two-byte chars: 5.2M bytes, 2.6M units.
    let text = format!("()\n{}", "\u{e9}".repeat(2_600_000));
    let mut ed = raw("rust", &text);
    assert_eq!(colours_in(&mut ed, 0..3, false), "(0 )0");
    // An astral char is two units: 2.5M of them are 5M units, 10M bytes.
    let text = format!("()\n{}", "\u{1f600}".repeat(2_500_000));
    let mut ed = raw("rust", &text);
    assert_eq!(colours_in(&mut ed, 0..3, false), "");
}

#[test]
fn a_file_over_the_syntax_off_size_has_no_bracket_colours() {
    let text = format!("(a)\n{}", "x".repeat(101 * 1024 * 1024));
    let mut ed = raw("rust", &text);
    assert_eq!(colours_in(&mut ed, 0..4, false), "");
}

/// The tree VS Code builds, transcribed from the bundle (`parseList`, `parseChild`,
/// `getBracketsInRange`), as the oracle for random texts.
mod oracle {
    use std::collections::HashMap;

    #[derive(Debug)]
    enum Node {
        Text,
        Unexpected(usize),
        Pair {
            open: usize,
            children: Vec<Node>,
            close: Option<usize>,
        },
    }

    struct Tok {
        at: usize,
        ch: char,
    }

    pub fn marks(text: &str, colorized: bool, independent: bool) -> Vec<(usize, Option<usize>)> {
        let toks: Vec<Tok> = text
            .char_indices()
            .filter(|(_, c)| "()[]{}".contains(*c))
            .map(|(at, ch)| Tok { at, ch })
            .collect();
        let mut pos = 0;
        let list = parse_list(&toks, &mut pos, &[], 0);
        let mut out = Vec::new();
        let mut counts = HashMap::new();
        for n in &list {
            collect(
                n,
                &toks,
                0,
                &mut counts,
                false,
                colorized,
                independent,
                &mut out,
            );
        }
        out
    }

    fn closes(close: char, open: char) -> bool {
        matches!((open, close), ('(', ')') | ('[', ']') | ('{', '}'))
    }

    fn is_close(c: char) -> bool {
        ")]}".contains(c)
    }

    fn parse_list(toks: &[Tok], pos: &mut usize, expected: &[char], level: usize) -> Vec<Node> {
        let mut nodes = Vec::new();
        while let Some(t) = toks.get(*pos) {
            if is_close(t.ch) && expected.iter().any(|&o| closes(t.ch, o)) {
                break;
            }
            nodes.push(parse_child(toks, pos, expected, level + 1));
        }
        nodes
    }

    fn parse_child(toks: &[Tok], pos: &mut usize, expected: &[char], level: usize) -> Node {
        let ix = *pos;
        *pos += 1;
        let t = &toks[ix];
        if is_close(t.ch) {
            return Node::Unexpected(ix);
        }
        if level > 300 {
            return Node::Text;
        }
        let mut inner = expected.to_vec();
        inner.push(t.ch);
        let children = parse_list(toks, pos, &inner, level + 1);
        let close = match toks.get(*pos) {
            Some(r) if is_close(r.ch) && closes(r.ch, t.ch) => {
                *pos += 1;
                Some(*pos - 1)
            }
            _ => None,
        };
        Node::Pair {
            open: ix,
            children,
            close,
        }
    }

    /// `DHi` with `onlyColorizedBrackets`: (offset, class) where `None` is red.
    #[allow(clippy::too_many_arguments)]
    fn collect(
        node: &Node,
        toks: &[Tok],
        r: usize,
        counts: &mut HashMap<char, usize>,
        _unclosed: bool,
        colorized: bool,
        independent: bool,
        out: &mut Vec<(usize, Option<usize>)>,
    ) {
        match node {
            Node::Text => {}
            Node::Unexpected(i) => out.push((toks[*i].at, None)),
            Node::Pair {
                open,
                children,
                close,
            } => {
                let p = close.is_none() || colorized;
                let ch = toks[*open].ch;
                let m = *counts.get(&ch).unwrap_or(&0);
                if p {
                    counts.insert(ch, m + 1);
                }
                let level = if independent { m } else { r };
                if p || close.is_none() {
                    out.push((toks[*open].at, close.map(|_| level)));
                }
                for c in children {
                    collect(
                        c,
                        toks,
                        if p { r + 1 } else { r },
                        counts,
                        close.is_none(),
                        colorized,
                        independent,
                        out,
                    );
                }
                if let Some(c) = close
                    && p
                {
                    out.push((toks[*c].at, Some(level)));
                }
                counts.insert(ch, m);
            }
        }
    }
}

/// A deterministic stream of numbers.
fn lcg(seed: &mut u64) -> usize {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as usize
}

fn random_text(seed: &mut u64, len: usize) -> String {
    const ALPHABET: &[u8] = b"(((()))[[]]{{}}ab  \n\n";
    (0..len)
        .map(|_| ALPHABET[lcg(seed) % ALPHABET.len()] as char)
        .collect()
}

fn model(ed: &mut Editor, range: Range<usize>, independent: bool) -> Vec<(usize, Option<usize>)> {
    ed.bracket_marks(range, independent)
        .iter()
        .map(|m| {
            (
                m.range.start,
                match m.class {
                    BracketClass::Level(n) => Some(n as usize),
                    BracketClass::Unexpected => None,
                },
            )
        })
        .collect()
}

fn oracle_marks(text: &str, colorized: bool, independent: bool) -> Vec<(usize, Option<usize>)> {
    oracle::marks(text, colorized, independent)
        .into_iter()
        .map(|(at, c)| (at, c.map(|n| n % 30)))
        .collect()
}

#[test]
fn random_texts_colour_like_the_vs_code_tree() {
    let mut seed = 1;
    for round in 0..100 {
        let text = random_text(&mut seed, 5 + round % 80);
        for (language, colorized) in [("rust", true), ("python", true), ("markdown", false)] {
            for independent in [false, true] {
                let mut ed = lang(language, &text);
                let len = text.len();
                let mut got = model(&mut ed, 0..len, independent);
                got.sort();
                let mut want = oracle_marks(&text, colorized, independent);
                want.sort();
                assert_eq!(got, want, "{language} independent={independent} {text:?}");
            }
        }
    }
}

#[test]
fn windows_of_random_texts_agree_with_the_whole_text() {
    let mut seed = 5;
    for round in 0..200 {
        let text = random_text(&mut seed, 20 + round % 200);
        let mut ed = lang("rust", &text);
        let want = oracle_marks(&text, true, false);
        let lines: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        for _ in 0..4 {
            let a = lines[lcg(&mut seed) % lines.len()];
            let b = lines[lcg(&mut seed) % lines.len()];
            let (a, b) = (a.min(b), a.max(b));
            let mut got = model(&mut ed, a..b, false);
            got.sort();
            let expected: Vec<_> = want
                .iter()
                .copied()
                .filter(|(at, _)| (a..b).contains(at))
                .collect();
            assert_eq!(got, expected, "window {a}..{b} of {text:?}");
        }
    }
}

#[test]
fn colours_stay_right_through_random_edits() {
    let mut seed = 9;
    for _ in 0..40 {
        let text = random_text(&mut seed, 400);
        let mut ed = lang("rust", &text);
        for _ in 0..12 {
            let len = ed.text().len();
            let at = lcg(&mut seed) % (len + 1);
            let cut = (lcg(&mut seed) % 6).min(len - at);
            let n = lcg(&mut seed) % 5;
            let ins = random_text(&mut seed, n);
            let (at, end) = (
                ed.rope().clip(at, nv_text::Bias::Left),
                ed.rope().clip(at + cut, nv_text::Bias::Left),
            );
            ed.apply_edits(&[TextEdit {
                range: at..end,
                new_text: ins,
            }])
            .unwrap();
            // Look at a window, so checkpoints are laid down and then invalidated.
            let len = ed.text().len();
            let from = lcg(&mut seed) % (len + 1);
            model(&mut ed, from..len, false);
            let mut got = model(&mut ed, 0..len, false);
            got.sort();
            let mut want = oracle_marks(&ed.text(), true, false);
            want.sort();
            assert_eq!(got, want, "{:?}", ed.text());
        }
    }
}

// A pair opened further back than the lookback still encloses the window: the stack there
// comes from the syntax tree, and the colours are the whole text's.
fn window_matches_the_whole_text(
    ed: &mut Editor,
    text: &str,
    colorized: bool,
    window: Range<usize>,
) -> Vec<(usize, Option<usize>)> {
    // A text this big is parsed in the background.
    if let Some(mut s) = ed.syntax() {
        assert!(s.wait_idle(std::time::Duration::from_secs(60)));
    }
    ed.poll_syntax();
    let mut got = model(ed, window.clone(), false);
    got.sort();
    let mut want: Vec<_> = oracle_marks(text, colorized, false)
        .into_iter()
        .filter(|(at, _)| window.contains(at))
        .collect();
    want.sort();
    assert_eq!(got, want, "window {window:?}");
    got
}

fn json_file() -> String {
    let mut text = String::from("{\n  \"items\": [\n");
    for i in 0..12_000 {
        text.push_str(&format!("    {{\"id\": {i}, \"v\": [1, 2]}},\n"));
    }
    text.push_str("    {\"id\": -1, \"v\": []}\n  ],\n  \"last\": {\"a\": [3]}\n}\n");
    text
}

#[test]
fn a_json_root_and_array_open_since_the_top_have_exact_colours_at_the_end() {
    let text = json_file();
    assert!(text.len() > 300 * 1024, "{}", text.len());
    let mut ed = raw("json", &text);
    let start = text.rfind("    {\"id\": -1").unwrap();
    let got = window_matches_the_whole_text(&mut ed, &text, true, start..text.len());
    // Nothing is red, and the closers are the root's (0) and the items array's (1).
    assert!(got.iter().all(|(_, c)| c.is_some()), "{got:?}");
    let last = text.len() - 2;
    assert!(got.contains(&(last, Some(0))), "{got:?}");
    let items_close = text.rfind("  ],").unwrap() + 2;
    assert!(got.contains(&(items_close, Some(1))), "{got:?}");
    // Windows scrolled on from there stay right, in the middle too.
    let mid = text.find("{\"id\": 6000,").unwrap();
    window_matches_the_whole_text(&mut ed, &text, true, mid..mid + 2_000);
    window_matches_the_whole_text(&mut ed, &text, true, mid + 2_000..mid + 4_000);
}

#[test]
fn a_rust_module_open_since_the_top_has_exact_colours_deep_in_the_file() {
    let mut text = String::from("mod m {\n    impl T {\n");
    for _ in 0..8_000 {
        text.push_str("        fn f() { (x[1]) }\n");
    }
    text.push_str("    }\n}\n");
    assert!(text.len() > 200 * 1024);
    let mut ed = raw("rust", &text);
    let start = text.len() - 3_000;
    let start = start + text[start..].find('\n').unwrap() + 1;
    let got = window_matches_the_whole_text(&mut ed, &text, true, start..text.len());
    assert!(got.iter().all(|(_, c)| c.is_some()), "{got:?}");
    assert!(got.contains(&(text.len() - 2, Some(0))), "{got:?}");
}

#[test]
fn a_typescript_template_substitution_open_since_far_back_is_still_hidden() {
    let mut text = String::from("const s = `a${\n");
    text.push_str(&"f(x);\n".repeat(30_000));
    text.push_str("g(y)}`;\nh(z);\n");
    let mut ed = raw("typescript", &text);
    let end = text.len();
    let shown = colours_in(&mut ed, end - 20..end, false);
    // The `${…}` pair is not coloured and adds no depth: `g(y)` is at depth 0.
    assert_eq!(shown, "(0 )0 (0 )0 (0 )0", "{shown}");
}

#[test]
fn without_a_tree_a_closer_whose_opener_is_far_back_is_not_red() {
    // Markdown has no bracket nodes: the stack at the window is unknown. A closer that may
    // close something opened before it is left alone rather than called unexpected.
    let mut text = String::from("(\n");
    text.push_str(&"some text here\n".repeat(20_000));
    text.push_str(")\nend\n");
    let mut ed = raw("markdown", &text);
    let end = text.len();
    let got = window_matches_the_whole_text(&mut ed, &text, false, end - 30..end);
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn a_window_that_starts_with_the_pairs_of_the_tree_lays_checkpoints_for_scrolling_on() {
    let text = json_file();
    let mut ed = raw("json", &text);
    let at = text.find("{\"id\": 9000,").unwrap();
    colours_in(&mut ed, at..at + 2_000, false);
    let before = bracket_work(&ed);
    colours_in(&mut ed, at + 1_000..at + 3_000, false);
    let scanned = bracket_work(&ed) - before;
    assert!(scanned < 16 * 1024, "scanned {scanned} bytes");
}

// The oracle again, past the first checkpoint (every 128 lines): windows restore from stacks
// that are not empty.
#[test]
fn windows_past_the_first_checkpoint_agree_with_the_oracle() {
    let mut seed = 21;
    for round in 0..12 {
        let text = random_text(&mut seed, 4_000);
        assert!(text.matches('\n').count() > 300);
        for (language, colorized) in [("rust", true), ("markdown", false)] {
            let mut ed = raw(language, &text);
            let want = oracle_marks(&text, colorized, round % 2 == 1);
            let lines: Vec<usize> = std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .collect();
            // Down the file in 90-line steps, then jumping about.
            let mut windows: Vec<Range<usize>> = (0..lines.len() - 90)
                .step_by(90)
                .map(|i| lines[i]..lines[i + 90])
                .collect();
            for _ in 0..6 {
                let a = lcg(&mut seed) % (lines.len() - 40);
                windows.push(lines[a]..lines[a + 1 + lcg(&mut seed) % 39]);
            }
            for w in windows {
                let mut got = model(&mut ed, w.clone(), round % 2 == 1);
                got.sort();
                let mut expected: Vec<_> = want
                    .iter()
                    .copied()
                    .filter(|(at, _)| w.contains(at))
                    .collect();
                expected.sort();
                assert_eq!(got, expected, "{language} window {w:?} of {text:?}");
            }
        }
    }
}

#[test]
fn random_edits_far_down_a_long_text_keep_the_checkpoints_right() {
    let mut seed = 33;
    let text = random_text(&mut seed, 4_000);
    let mut ed = raw("rust", &text);
    for _ in 0..30 {
        let len = ed.text().len();
        // Look at the end (laying checkpoints), edit near the middle, look again.
        model(&mut ed, len / 2..len, false);
        let at = ed
            .rope()
            .clip(len / 3 + lcg(&mut seed) % (len / 3), nv_text::Bias::Left);
        let n = lcg(&mut seed) % 4;
        let ins = random_text(&mut seed, n);
        ed.apply_edits(&[TextEdit {
            range: at..at,
            new_text: ins,
        }])
        .unwrap();
        let len = ed.text().len();
        let from = lcg(&mut seed) % len;
        let mut got = model(&mut ed, from..len, false);
        got.sort();
        let mut want: Vec<_> = oracle_marks(&ed.text(), true, false)
            .into_iter()
            .filter(|(at, _)| (from..len).contains(at))
            .collect();
        want.sort();
        assert_eq!(got, want, "from {from} of {:?}", ed.text());
    }
}

// Scrolling is not the steady state: each frame asks for rows that moved, with an opener
// (the root of a JSON file, a stray `(` in prose) still open past them.
#[test]
fn frames_with_a_json_root_in_view_do_not_scan_ahead_for_its_closer() {
    let text = json_file();
    let mut ed = raw("json", &text);
    let lines: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').take(400).map(|(i, _)| i + 1))
        .collect();
    colours_in(&mut ed, lines[0]..lines[20], false);
    let before = bracket_work(&ed);
    let t = std::time::Instant::now();
    // The root is in every window: typing at the top, a scrollbar at the top, a resize.
    for rows in 20..320 {
        let shown = colours_in(&mut ed, lines[0]..lines[rows], false);
        assert!(!shown.contains('!'), "{shown}");
    }
    let each = t.elapsed() / 300;
    let per_frame = (bracket_work(&ed) - before) / 300;
    // The rows of the window, not the 128 KiB after them.
    assert!(
        per_frame < EXACT_LOOKAHEAD + 16 * 1024,
        "{per_frame} bytes a frame"
    );
    #[cfg(not(debug_assertions))]
    assert!(
        each < std::time::Duration::from_millis(2),
        "{each:?} a frame"
    );
    let _ = each;
}

#[test]
fn scrolling_prose_with_a_stray_open_paren_stays_inside_the_lookahead_bound() {
    let text = format!("(\n{}", "some prose goes here, and here\n".repeat(30_000));
    let mut ed = raw("markdown", &text);
    let lines: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').take(400).map(|(i, _)| i + 1))
        .collect();
    colours_in(&mut ed, lines[0]..lines[40], false);
    let before = bracket_work(&ed);
    let t = std::time::Instant::now();
    for top in 1..100 {
        colours_in(&mut ed, lines[top]..lines[top + 40], false);
    }
    let each = t.elapsed() / 99;
    let per_frame = (bracket_work(&ed) - before) / 99;
    assert!(
        per_frame <= MAX_LOOKAHEAD + 64 * 1024,
        "{per_frame} bytes a frame"
    );
    #[cfg(not(debug_assertions))]
    assert!(
        each < std::time::Duration::from_millis(4),
        "{each:?} a frame"
    );
    let _ = each;
}

// `<span>${price}</span>`: the grammar gives `${` one token only in a template literal.
#[test]
fn dollar_brace_in_jsx_text_is_a_dollar_and_a_brace() {
    let mut ed = lang("typescriptreact", "const a = <span>${price}</span>;\n");
    assert_eq!(colours(&mut ed), "{0 }0");
    let mut ed = lang("typescriptreact", "const a = `${price}`;\n");
    assert_eq!(colours(&mut ed), "");
    let mut ed = lang("typescriptreact", "const a = <b>${p}</b>, `${(q)}`;\n");
    assert_eq!(colours(&mut ed), "{0 }0 (0 )0");
}

#[test]
fn unclosed_opener_stays_unexpected_when_string_after_lookahead_to_has_closer() {
    // Window has `(` on line 0 and no real closer. Lookahead's first chunk ends mid-line at
    // `w1 + EXACT_LOOKAHEAD`; the line continues past it with a string containing `)`.
    let head = "(\n";
    let w1 = head.len();
    let to = w1 + EXACT_LOOKAHEAD;
    let line_start = to - 80;
    let mut text = String::from(head);
    while text.len() + 100 < line_start {
        text.push_str("abcde\n");
    }
    for _ in 0..line_start - text.len() - 1 {
        text.push(' ');
    }
    text.push('\n');
    assert_eq!(text.len(), line_start);
    let mut line = " ".repeat(108) + "\")\"";
    line.push_str(&" ".repeat(200 - line.len()));
    text.push_str(&line);
    text.push('\n');

    let mut ed = raw("rust", &text);
    let marks = ed.bracket_marks(0..1, false);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].class, BracketClass::Unexpected);
}
