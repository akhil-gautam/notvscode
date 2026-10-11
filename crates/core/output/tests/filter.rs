use nv_output::{LogLevel, parse};

#[test]
fn any_filter_text_matches_without_panicking() {
    let big = ",".repeat(10_000);
    let corpus = [
        "",
        "!",
        ",,,",
        "!,",
        "a",
        "!a",
        "a,!b",
        "  ",
        " ! ",
        "!!",
        "é",
        "日本語,!本",
        "\0",
        "!\0",
        "A,B,C",
        "a!b",
        ",a,",
        "!,!,!",
        "x,x,x",
        "ß",
        "İ",
        "\u{1F600}",
        "\n",
        "a\tb",
        "!a,!b,!c",
        "!!a",
        "%",
        "\\",
        "[",
        "(",
        "*",
        "?",
        "a,b,c,d,e,f,g,h",
        "!a,b",
        "Å",
        "ǅ",
        "\u{200B}",
        "\u{feff}",
        &big,
        "!x,!y,!z,w",
    ];
    let lines = ["", "a b c", "ß", "İstanbul", "日本語", "\0", "x\ny"];
    for input in corpus {
        let filter = parse(input);
        for line in lines {
            for level in [None, Some(LogLevel::Info)] {
                let _ = filter.matches(line, level);
            }
        }
    }
}

#[test]
fn a_term_includes_and_a_bang_term_excludes() {
    let f = parse("fetch,!progress");
    assert!(f.matches("> git fetch", None));
    assert!(!f.matches("fetch progress", None));
    assert!(!f.matches("> git push", None));
    let all = parse("");
    assert!(all.matches("anything", None) && all.matches("", None));
    let ci = parse("FETCH");
    assert!(ci.matches("git fetch", None));
    let only_exclude = parse("!noise");
    assert!(only_exclude.matches("signal", None));
    assert!(!only_exclude.matches("some NOISE here", None));
    // A lone `!` or empty terms exclude nothing.
    assert!(parse("!").matches("x", None));
    assert!(parse(",,").matches("x", None));
    // Either include matches.
    let two = parse("a, b");
    assert!(two.matches("xb", None) && two.matches("ax", None) && !two.matches("c", None));
}

#[test]
fn the_level_toggles_hide_levels_but_not_plain_lines() {
    let mut f = parse("");
    for level in LogLevel::ALL {
        assert!(f.levels.shows(level));
    }
    f.levels.toggle(LogLevel::Trace);
    f.levels.toggle(LogLevel::Debug);
    assert!(!f.matches("t", Some(LogLevel::Trace)));
    assert!(!f.matches("d", Some(LogLevel::Debug)));
    assert!(f.matches("i", Some(LogLevel::Info)));
    assert!(f.matches("plain", None));
    f.levels.toggle(LogLevel::Trace);
    assert!(f.matches("t", Some(LogLevel::Trace)));
    // The text filter still applies to a shown level.
    let mut g = parse("keep");
    g.levels.set(LogLevel::Error, false);
    assert!(!g.matches("keep", Some(LogLevel::Error)));
    assert!(g.matches("keep", Some(LogLevel::Warning)));
    assert!(!g.matches("drop", Some(LogLevel::Warning)));
}

#[test]
fn level_labels_and_tags() {
    let labels: Vec<_> = LogLevel::ALL.iter().map(|l| l.label()).collect();
    assert_eq!(labels, ["Trace", "Debug", "Info", "Warning", "Error"]);
    assert!(LogLevel::Trace < LogLevel::Error);
    assert_eq!(LogLevel::Warning as u8, 4);
}

#[test]
fn a_comma_inside_quotes_does_not_split() {
    // VS Code: `splitByCommaRespectingQuotes`: the quotes stay part of the term.
    let f = parse("\"a,b\"");
    assert!(f.matches("say \"a,b\" now", None));
    assert!(!f.matches("a", None) && !f.matches("b\"", None));
    let g = parse("\"x,y\",z,!\"p,q\"");
    assert!(g.matches("z", None));
    assert!(g.matches("\"x,y\"", None));
    assert!(!g.matches("z \"p,q\"", None));
    assert!(!g.matches("y", None));
    // An unterminated quote runs to the end.
    assert!(parse("\"a,b").matches("\"a,b", None));
    assert!(!parse("\"a,b").matches("b", None));
}
