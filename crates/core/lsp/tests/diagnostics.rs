use nv_lsp::lsp::{self, DiagnosticSeverity, DiagnosticTag, NumberOrString, Position};
use nv_lsp::{Counts, DiagnosticStore, MarkerNav, Severity, pack_number};
use std::path::{Path, PathBuf};

fn diag(
    line: u32,
    col: u32,
    end: u32,
    severity: Option<DiagnosticSeverity>,
    msg: &str,
) -> lsp::Diagnostic {
    lsp::Diagnostic {
        range: lsp::Range::new(Position::new(line, col), Position::new(line, end)),
        severity,
        message: msg.to_string(),
        ..Default::default()
    }
}

const E: Option<DiagnosticSeverity> = Some(DiagnosticSeverity::ERROR);
const W: Option<DiagnosticSeverity> = Some(DiagnosticSeverity::WARNING);
const I: Option<DiagnosticSeverity> = Some(DiagnosticSeverity::INFORMATION);
const H: Option<DiagnosticSeverity> = Some(DiagnosticSeverity::HINT);

fn p(name: &str) -> PathBuf {
    PathBuf::from("/ws").join(name)
}

#[test]
fn lsp_diagnostics_become_markers_like_vscode_languageclient_makes_them() {
    let mut d = diag(3, 1, 2, None, "no severity");
    d.code = Some(NumberOrString::Number(42));
    d.source = Some("rustc".into());
    d.tags = Some(vec![DiagnosticTag::UNNECESSARY, DiagnosticTag::DEPRECATED]);
    d.range.end.line = 1; // before the start line
    let m = nv_lsp::Marker::from_lsp(&p("a.rs"), "1", &d).unwrap();
    assert_eq!(m.severity, Severity::Error, "no severity is an error");
    assert_eq!(m.code.as_deref(), Some("42"));
    assert_eq!(m.source.as_deref(), Some("rustc"));
    assert!(m.unnecessary && m.deprecated);
    assert_eq!(
        m.range.end,
        Position::new(3, 2),
        "the end moves to the start line"
    );
    assert!(nv_lsp::Marker::from_lsp(&p("a.rs"), "1", &diag(0, 0, 1, E, "")).is_none());
}

#[test]
fn owners_replace_their_own_markers_and_counts_skip_hints() {
    let mut store = DiagnosticStore::default();
    store.set(
        &p("a.rs"),
        "1",
        &[diag(0, 0, 1, E, "e"), diag(1, 0, 1, W, "w")],
    );
    store.set(
        &p("a.rs"),
        "2",
        &[diag(2, 0, 1, I, "i"), diag(3, 0, 1, H, "h")],
    );
    store.set(&p("b.rs"), "1", &[diag(0, 0, 1, E, "e2")]);
    assert_eq!(
        store.counts(),
        Counts {
            errors: 2,
            warnings: 1,
            infos: 1
        }
    );
    store.set(&p("a.rs"), "1", &[diag(5, 0, 1, W, "w2")]);
    let messages: Vec<&str> = store
        .markers(&p("a.rs"))
        .iter()
        .map(|m| m.message.as_str())
        .collect();
    assert_eq!(messages, ["w2", "i", "h"], "most severe first");
    let v = store.version();
    assert_eq!(store.remove_owner("1"), vec![p("a.rs"), p("b.rs")]);
    assert!(store.version() > v);
    assert_eq!(store.files().collect::<Vec<_>>(), vec![p("a.rs").as_path()]);
    store.set(&p("a.rs"), "2", &[]);
    assert_eq!(store.files().count(), 0);
    assert_eq!(store.counts().total(), 0);
}

#[test]
fn the_status_bar_packs_big_counts() {
    assert_eq!(pack_number(0), "0");
    assert_eq!(pack_number(999), "999");
    assert_eq!(pack_number(1000), "1K");
    assert_eq!(pack_number(9999), "9K");
    assert_eq!(pack_number(10000), "10K+");
}

fn no_words(_: Position) -> Option<(u32, u32)> {
    None
}

fn walk(nav: &mut MarkerNav, forward: bool, path: &Path, at: Position) -> String {
    assert!(nav.step(forward, path, at, no_words) || nav.selected().is_some());
    let s = nav.selected().unwrap();
    format!("{} {}/{}", s.marker.message, s.index, s.total)
}

fn store() -> DiagnosticStore {
    let mut store = DiagnosticStore::default();
    store.set(
        &p("a.rs"),
        "1",
        &[
            diag(1, 0, 3, W, "a-warn-1"),
            diag(5, 0, 3, E, "a-err-5"),
            diag(9, 0, 3, I, "a-info-9"),
            diag(2, 0, 3, H, "a-hint-2"),
        ],
    );
    store.set(&p("b.rs"), "1", &[diag(0, 0, 3, E, "b-err-0")]);
    store
}

#[test]
fn f8_walks_errors_first_then_warnings_then_infos_across_files() {
    let store = store();
    let mut nav = MarkerNav::new(&store, None);
    // The cursor at the top of a.rs: the first marker at or after it in list order.
    let top = Position::new(0, 0);
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-err-5 1/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-warn-1 2/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-info-9 3/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "b-err-0 4/4");
    assert_eq!(
        walk(&mut nav, true, &p("a.rs"), top),
        "a-err-5 1/4",
        "wraps"
    );
    assert_eq!(walk(&mut nav, false, &p("a.rs"), top), "b-err-0 4/4");
}

#[test]
fn the_position_sort_order_walks_a_file_top_to_bottom() {
    let store = store();
    let mut nav = MarkerNav::with_order(&store, None, nv_lsp::SortOrder::Position);
    let top = Position::new(0, 0);
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-warn-1 1/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-err-5 2/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "a-info-9 3/4");
    assert_eq!(walk(&mut nav, true, &p("a.rs"), top), "b-err-0 4/4");
    assert_eq!(
        nv_lsp::SortOrder::from_setting("position"),
        nv_lsp::SortOrder::Position
    );
    for other in ["severity", "", "Position", "x"] {
        assert_eq!(
            nv_lsp::SortOrder::from_setting(other),
            nv_lsp::SortOrder::Severity
        );
    }
}

#[test]
fn the_walk_starts_at_the_cursor() {
    let store = store();
    let mut nav = MarkerNav::new(&store, None);
    // Inside the error: that is the one shown.
    assert_eq!(
        walk(&mut nav, true, &p("a.rs"), Position::new(5, 2)),
        "a-err-5 1/4"
    );
    nav.reset();
    // Backwards from inside it: the same one.
    assert_eq!(
        walk(&mut nav, false, &p("a.rs"), Position::new(5, 2)),
        "a-err-5 1/4"
    );
    nav.reset();
    // Backwards from line 1: the first marker in list order at or after the cursor is the
    // error on line 5, so one before it in the list (VS Code's `_initIdx` compares positions
    // in list order, which is by severity first) wraps to the last marker.
    assert_eq!(
        walk(&mut nav, false, &p("a.rs"), Position::new(1, 0)),
        "b-err-0 4/4"
    );
    nav.reset();
    // From a file without markers: the next file in URI order.
    assert_eq!(
        walk(&mut nav, true, &p("aa.rs"), Position::new(0, 0)),
        "b-err-0 4/4"
    );
    nav.reset();
    assert_eq!(
        walk(&mut nav, false, &p("aa.rs"), Position::new(0, 0)),
        "a-info-9 3/4"
    );
}

#[test]
fn next_in_one_file_ignores_other_files_and_an_empty_list_goes_nowhere() {
    let store = store();
    let mut nav = MarkerNav::new(&store, Some(&p("b.rs")));
    assert_eq!(
        walk(&mut nav, true, &p("b.rs"), Position::new(0, 0)),
        "b-err-0 1/1"
    );
    let empty = DiagnosticStore::default();
    let mut nav = MarkerNav::new(&empty, None);
    assert!(!nav.step(true, &p("a.rs"), Position::new(0, 0), no_words));
    assert!(nav.selected().is_none());
}

#[test]
fn an_empty_marker_covers_the_word_at_its_position() {
    let mut store = DiagnosticStore::default();
    store.set(&p("a.rs"), "1", &[diag(0, 4, 4, E, "empty")]);
    let mut nav = MarkerNav::new(&store, None);
    // The cursor at column 6 is inside the word 4..8 around the empty marker.
    let word = |_: Position| Some((4, 8));
    assert!(nav.step(true, &p("a.rs"), Position::new(0, 6), word));
    assert_eq!(nav.selected().unwrap().marker.message, "empty");
}

#[test]
fn refresh_restarts_the_walk_only_when_markers_changed() {
    let mut store = store();
    let mut nav = MarkerNav::new(&store, None);
    walk(&mut nav, true, &p("a.rs"), Position::new(0, 0));
    assert!(!nav.refresh(&store));
    assert!(nav.selected().is_some());
    store.set(&p("b.rs"), "1", &[]);
    assert!(nav.refresh(&store));
    assert!(nav.selected().is_none());
    assert_eq!(
        walk(&mut nav, true, &p("a.rs"), Position::new(0, 0)),
        "a-err-5 1/3"
    );
}

#[test]
fn the_problems_view_lists_files_by_their_worst_problem_then_path() {
    let mut store = DiagnosticStore::default();
    store.set(&p("b.rs"), "1", &[diag(0, 0, 1, W, "b-warn")]);
    store.set(&p("A.rs"), "1", &[diag(0, 0, 1, I, "a-info")]);
    store.set(
        &p("c.rs"),
        "1",
        &[diag(3, 0, 1, W, "c-warn"), diag(9, 0, 1, E, "c-err")],
    );
    store.set(&p("a2.rs"), "1", &[diag(0, 0, 1, W, "a2-warn")]);
    store.set(&p("hints.rs"), "1", &[diag(0, 0, 1, H, "only a hint")]);
    let files: Vec<(String, Vec<&str>)> = store
        .problem_files()
        .into_iter()
        .map(|(path, markers)| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                markers.iter().map(|m| m.message.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        files,
        vec![
            ("c.rs".to_string(), vec!["c-err", "c-warn"]),
            ("a2.rs".to_string(), vec!["a2-warn"]),
            ("b.rs".to_string(), vec!["b-warn"]),
            ("A.rs".to_string(), vec!["a-info"]),
        ]
    );
}

#[test]
fn find_returns_the_marker_containing_a_position_from_the_file_on() {
    let mut store = DiagnosticStore::default();
    store.set(
        &p("a.rs"),
        "1",
        &[diag(0, 2, 5, W, "a-warn"), diag(1, 0, 3, E, "a-err")],
    );
    store.set(&p("b.rs"), "1", &[diag(4, 0, 9, E, "b-err")]);
    let nav = MarkerNav::new(&store, None);
    let found = nav.find(&p("a.rs"), Position::new(0, 5)).unwrap();
    // Errors sort first: a-err is 1 of 3, a-warn 2 of 3.
    assert_eq!(
        (found.marker.message.as_str(), found.index, found.total),
        ("a-warn", 2, 3)
    );
    assert!(nav.find(&p("a.rs"), Position::new(0, 6)).is_none());
    assert!(nav.find(&p("c.rs"), Position::new(0, 0)).is_none());
    // Positions only: a position in a.rs can match b.rs's marker after it (VS Code's quirk).
    assert_eq!(
        nav.find(&p("a.rs"), Position::new(4, 1))
            .unwrap()
            .marker
            .message,
        "b-err"
    );
}

#[test]
fn a_flood_of_diagnostics_is_capped_like_the_extension_host_does() {
    let mut store = DiagnosticStore::default();
    // 600 hints first, then 700 errors and 400 warnings: the errors and warnings win.
    let mut all: Vec<lsp::Diagnostic> = (0..600).map(|i| diag(i, 0, 1, H, "hint")).collect();
    all.extend((0..700).map(|i| diag(i, 0, 1, E, "error")));
    all.extend((0..400).map(|i| diag(i, 2, 3, W, "warning")));
    store.set(&p("big.rs"), "1", &all);
    let markers = store.markers(&p("big.rs"));
    assert_eq!(markers.len(), 1001, "1000 kept and a note");
    let count = |s: Severity| markers.iter().filter(|m| m.severity == s).count();
    assert_eq!(count(Severity::Error), 700);
    assert_eq!(count(Severity::Hint), 0);
    // The note is an info (`severity: 2` in the extension host's raw marker is
    // `MarkerSeverity.Info`) with the text VS Code uses, at the last kept diagnostic.
    let note = markers
        .iter()
        .find(|m| m.message.starts_with("Not showing"))
        .expect("a note");
    assert_eq!(note.message, "Not showing 700 further errors and warnings.");
    assert_eq!(note.severity, Severity::Info);
    assert_eq!(count(Severity::Warning), 300);
    // A file under the cap is untouched.
    store.set(&p("small.rs"), "1", &all[..10]);
    assert_eq!(store.markers(&p("small.rs")).len(), 10);
}

#[test]
fn republishing_the_same_diagnostics_is_not_a_change() {
    let mut store = DiagnosticStore::default();
    let d = [diag(0, 0, 1, E, "e")];
    store.set(&p("a.rs"), "1", &d);
    let v = store.version();
    store.set(&p("a.rs"), "1", &d);
    assert_eq!(store.version(), v);
    store.set(&p("a.rs"), "1", &[diag(0, 0, 2, E, "e")]);
    assert!(store.version() > v);
    // Clearing nothing is not a change either.
    let v = store.version();
    store.set(&p("zz.rs"), "1", &[]);
    assert_eq!(store.version(), v);
}

#[test]
fn a_marker_copies_as_vscodes_marker_json() {
    let mut d = diag(3, 1, 4, W, "unused \"x\"");
    d.code = Some(NumberOrString::String("W1".into()));
    d.source = Some("rustc".into());
    d.tags = Some(vec![DiagnosticTag::UNNECESSARY]);
    let m = nv_lsp::Marker::from_lsp(&p("a.rs"), "own", &d).unwrap();
    assert_eq!(
        m.to_json(),
        "{\n\t\"resource\": \"/ws/a.rs\",\n\t\"owner\": \"own\",\n\t\"code\": \"W1\",\n\
         \t\"severity\": 4,\n\t\"message\": \"unused \\\"x\\\"\",\n\t\"source\": \"rustc\",\n\
         \t\"startLineNumber\": 4,\n\t\"startColumn\": 2,\n\t\"endLineNumber\": 4,\n\
         \t\"endColumn\": 5,\n\t\"tags\": [\n\t\t1\n\t]\n}"
    );
    // With related information it is still JSON, the related item last.
    let mut with = m.clone();
    with.related.push(nv_lsp::Related {
        path: p("b.rs"),
        range: lsp::Range::new(Position::new(0, 0), Position::new(0, 1)),
        message: "see".into(),
    });
    let json: serde_json::Value = serde_json::from_str(&with.to_json()).unwrap();
    assert_eq!(json["relatedInformation"][0]["resource"], "/ws/b.rs");
    assert_eq!(json["relatedInformation"][0]["startLineNumber"], 1);
    // The related information comes before the tags, as in VS Code's marker.
    assert_eq!(
        with.to_json(),
        "{\n\t\"resource\": \"/ws/a.rs\",\n\t\"owner\": \"own\",\n\t\"code\": \"W1\",\n\
         \t\"severity\": 4,\n\t\"message\": \"unused \\\"x\\\"\",\n\t\"source\": \"rustc\",\n\
         \t\"startLineNumber\": 4,\n\t\"startColumn\": 2,\n\t\"endLineNumber\": 4,\n\
         \t\"endColumn\": 5,\n\t\"relatedInformation\": [\n\t\t{\n\
         \t\t\t\"resource\": \"/ws/b.rs\",\n\t\t\t\"message\": \"see\",\n\
         \t\t\t\"startLineNumber\": 1,\n\t\t\t\"startColumn\": 1,\n\
         \t\t\t\"endLineNumber\": 1,\n\t\t\t\"endColumn\": 2\n\t\t}\n\t],\n\
         \t\"tags\": [\n\t\t1\n\t]\n}"
    );
    // A plain error has no code, source or tags.
    let e = nv_lsp::Marker::from_lsp(&p("a.rs"), "o", &diag(0, 0, 1, E, "m")).unwrap();
    assert!(!e.to_json().contains("\"code\"") && !e.to_json().contains("tags"));
}
