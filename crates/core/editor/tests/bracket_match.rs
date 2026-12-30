//! Go to Bracket, Select to Bracket and Remove Brackets (VS Code 1.143.0 bracket matching
//! controller `k8`: `jumpToBracket` WB 2308543, `selectToBracket` 2309214, `removeBrackets`
//! 2309915; `findNextBracket` 1480337).
use nv_command::Args;
use nv_editor::brackets::{BRACKET_CALL_BUDGET, PAIR_CALL_BUDGET};
use nv_editor::testing::{bracket_work, editor, editor_with, exec, marked, run};
use nv_editor::{BracketPair, Editor, EditorOptions};
use std::time::{Duration, Instant};

const JUMP: &str = "editor.action.jumpToBracket";
const SELECT: &str = "editor.action.selectToBracket";
const REMOVE: &str = "editor.action.removeBrackets";

fn pair(open: std::ops::Range<usize>, close: std::ops::Range<usize>) -> Option<BracketPair> {
    Some(BracketPair { open, close })
}

fn rust(marked: &str) -> Editor {
    editor_with(marked, Some("rust"), EditorOptions::default())
}

fn run_rust(marked_before: &str, id: &str) -> String {
    let mut ed = rust(marked_before);
    exec(&mut ed, id)
}

fn select_inside(marked_before: &str) -> String {
    let mut ed = editor(marked_before);
    let args = Args(serde_json::json!({ "selectBrackets": false }));
    assert!(ed.run(SELECT, &args).unwrap());
    marked(&ed)
}

#[test]
fn match_bracket_prefers_the_bracket_that_starts_last() {
    assert_eq!(editor("|(a)(b)").match_bracket(3), pair(3..4, 5..6));
    assert_eq!(editor("|((a))").match_bracket(4), pair(0..1, 4..5));
    assert_eq!(editor("|((a))").match_bracket(3), pair(1..2, 3..4));
    assert_eq!(editor("|(a)(b)").match_bracket(2), pair(0..1, 2..3));
    assert_eq!(editor("|ab").match_bracket(1), None);
    assert_eq!(editor("|(a").match_bracket(0), None);
    // A closer ending at the offset still matches when nothing else touches.
    assert_eq!(editor("|f(a)").match_bracket(4), pair(1..2, 3..4));
}

#[test]
fn enclosing_and_next_brackets() {
    assert_eq!(editor("|((ab))").enclosing_brackets(3), pair(1..2, 4..5));
    assert_eq!(editor("|ab").enclosing_brackets(1), None);
    assert_eq!(editor("|a (b)").next_bracket(1), Some(2..3));
    // A bracket ending at the offset is behind it.
    assert_eq!(editor("|(a) b").next_bracket(3), None);
    // `getFirstBracketAfter` skips a closer that closes nothing.
    assert_eq!(editor("|a ) (b)").next_bracket(1), Some(4..5));
    // Brackets in strings and comments are not brackets.
    assert_eq!(rust("|x \"(\" // (\n[").next_bracket(0), Some(11..12));
}

#[test]
fn jump_to_bracket() {
    assert_eq!(run("f(|a)", JUMP), "f(a|)");
    assert_eq!(run("f(a)|", JUMP), "f|(a)");
    assert_eq!(run("f|(a)", JUMP), "f(a|)");
    assert_eq!(run("f(a|)", JUMP), "f|(a)");
    assert_eq!(run("(|)", JUMP), "|()");
    assert_eq!(run("(a)|(b)", JUMP), "(a)(b|)");
    assert_eq!(run("((a)|)", JUMP), "|((a))");
    // Enclosing: to the closer's start.
    assert_eq!(run("((ab|c))", JUMP), "((abc|))");
    assert_eq!(run("[a, (b|)]", JUMP), "[a, |(b)]");
    // The next bracket.
    assert_eq!(run("a| (b)", JUMP), "a |(b)");
    assert_eq!(run("ab|c", JUMP), "ab|c");
    assert_eq!(run("(a|", JUMP), "(a|");
    assert_eq!(run("(a|) (b|)", JUMP), "|(a) |(b)");
    // The selection start is used, and the selection becomes a cursor.
    assert_eq!(run("«(a)|»", JUMP), "(a|)");
    assert_eq!(
        run_rust("fn f() { let s = \"(|\"; }", JUMP),
        "fn f() { let s = \"(\"; |}"
    );
}

#[test]
fn select_to_bracket() {
    assert_eq!(run("f(|ab)", SELECT), "f«(ab)|»");
    assert_eq!(select_inside("f(|ab)"), "f(«ab|»)");
    assert_eq!(run("f(ab)|", SELECT), "f«|(ab)»");
    assert_eq!(select_inside("f(ab)|"), "f(«|ab»)");
    assert_eq!(run("((a|b))", SELECT), "(«(ab)|»)");
    assert_eq!(run("x| (ab)", SELECT), "x «(ab)|»");
    assert_eq!(run("ab|c", SELECT), "ab|c");
    // A cursor with no pair is dropped; the first that has one becomes the primary.
    assert_eq!(run("(a|) b|", SELECT), "«|(a)» b");
    assert_eq!(run("(a|) (b‖) c|", SELECT), "«|(a)» «|(b)» c");
}

#[test]
fn remove_brackets() {
    assert_eq!(run("f(a|b)", REMOVE), "fa|b");
    assert_eq!(run("f(a|)", REMOVE), "fa|");
    assert_eq!(run("f|(a)", REMOVE), "f|a");
    // The head is used.
    assert_eq!(run("«f(|»a)", REMOVE), "«f|»a");
    assert_eq!(run("(a|)(b|)", REMOVE), "a|b|");
    assert_eq!(run("(a|b|)", REMOVE), "a|b|");
    let mut ed = editor("(a|)(b|)");
    exec(&mut ed, REMOVE);
    assert_eq!(exec(&mut ed, "undo"), "(a|)(b|)");
    // Nothing around: no edit, no undo step.
    let mut ed = editor("x\nab|");
    let version = ed.version();
    exec(&mut ed, REMOVE);
    assert_eq!(marked(&ed), "x\nab|");
    assert_eq!(ed.version(), version);
}

fn long_text() -> String {
    let line = "a".repeat(9_000);
    let mut text = String::from("(");
    for _ in 0..200 {
        text.push_str(&line);
        text.push('\n');
    }
    text.push(')');
    text
}

fn raw(text: &str) -> Editor {
    let lang = nv_syntax::LanguageRegistry::builtin().by_id("rust");
    Editor::new(nv_text::Buffer::new(text), lang, EditorOptions::default())
}

/// Pre-audit T12-09 / R3: the lookups of one command stop once it has read the command budget,
/// so its work is at most that plus three bounded lookups, whatever the cursor count.
#[test]
fn bracket_commands_stay_inside_the_scan_budget() {
    // One line of slack per lookup: a lookup checks its budget between lines.
    let budget = BRACKET_CALL_BUDGET + 3 * (PAIR_CALL_BUDGET + 30_000);
    let text = long_text();
    for cursors in [1usize, 50] {
        for id in [JUMP, SELECT, REMOVE] {
            let mut ed = raw(&text);
            let ranges: Vec<_> = (0..cursors)
                .map(|i| nv_text::SelRange::cursor(400_000 + i * 20_000 + 1))
                .collect();
            ed.set_selections(nv_text::Selections::from_ranges(ranges, 0));
            let before_sel = ed.selections().clone();
            let before = bracket_work(&ed);
            let started = Instant::now();
            assert!(ed.run(id, &Args::none()).unwrap());
            let elapsed = started.elapsed();
            let work = bracket_work(&ed) - before;
            assert!(work <= budget, "{id} with {cursors} cursors read {work}");
            assert!(elapsed < Duration::from_millis(500), "{id}: {elapsed:?}");
            assert_eq!(ed.text(), text, "{id} edited");
            assert_eq!(ed.selections(), &before_sel, "{id} moved");
        }
    }
    // A too-long line is never read.
    let one_line = format!("({})", "a".repeat(1 << 20));
    for id in [JUMP, SELECT, REMOVE] {
        let mut ed = raw(&one_line);
        ed.set_selections(nv_text::Selections::single(nv_text::SelRange::cursor(
            500_000,
        )));
        let before = bracket_work(&ed);
        assert!(ed.run(id, &Args::none()).unwrap());
        assert_eq!(bracket_work(&ed), before, "{id} read a too-long line");
        assert_eq!(ed.text(), one_line);
    }
}

#[test]
fn match_bracket_past_pair_step_boundary_skips_strings_starting_after_it() {
    // `find_close` chunks by 16 KiB on byte offsets, not lines, and `PairReader` scans the
    // whole overhanging line. Regions used to be read only up to the chunk's `to`, so a
    // string starting after `to` had its brackets read as code.
    const PAIR_STEP: usize = 16 * 1024;
    let after = 1usize;
    let to = after + PAIR_STEP;
    let line_start = to - 80;
    let mut text = String::from("(");
    while text.len() + 100 < line_start {
        text.push_str("abcde\n");
    }
    for _ in 0..line_start - text.len() - 1 {
        text.push('a');
    }
    text.push('\n');
    assert_eq!(text.len(), line_start);
    let mut line = " ".repeat(108) + "\")\"";
    line.push_str(&" ".repeat(200 - line.len()));
    assert_eq!(line.len(), 200);
    text.push_str(&line);
    text.push('\n');
    let real_close = text.len();
    text.push_str(")\n");

    let mut ed = rust(&format!("{text}|"));
    assert_eq!(ed.match_bracket(0), pair(0..1, real_close..real_close + 1));
}
