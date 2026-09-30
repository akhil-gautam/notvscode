use nv_lsp::code_action::{
    Filter, Group, LightbulbSpot, MenuItem, has_auto_fix, kind_contains, lightbulb_spot,
    menu_items, normalize, sort_actions, whitespace_enclosed,
};
use nv_lsp::lsp::{CodeAction, CodeActionKind, CodeActionOrCommand, Command, Diagnostic};

fn action(title: &str, kind: Option<&str>) -> CodeAction {
    CodeAction {
        title: title.into(),
        kind: kind.map(|k| CodeActionKind::from(k.to_string())),
        ..Default::default()
    }
}

#[test]
fn kinds_contain_their_children_and_the_empty_kind_contains_all() {
    assert!(kind_contains("refactor", "refactor"));
    assert!(kind_contains("refactor", "refactor.extract.function"));
    assert!(!kind_contains("refactor", "refactorx"));
    assert!(!kind_contains("refactor.extract", "refactor"));
    assert!(kind_contains("", "quickfix"));
    assert!(!kind_contains("source", ""));
}

#[test]
fn the_filter_drops_source_actions_unless_asked_and_kinds_outside_include() {
    let quick = action("q", Some("quickfix"));
    let source = action("s", Some("source.organizeImports"));
    let bare = action("b", None);
    let all = Filter::default();
    assert!(all.allows(&quick) && all.allows(&bare) && !all.allows(&source));
    let sources = Filter {
        include: Some("source".into()),
        include_source_actions: true,
        ..Default::default()
    };
    assert!(sources.allows(&source) && !sources.allows(&quick) && !sources.allows(&bare));
    let refactors = Filter {
        include: Some("refactor".into()),
        ..Default::default()
    };
    assert!(refactors.allows(&action("r", Some("refactor.rewrite"))));
    assert!(!refactors.allows(&quick));
    // A server that only offers source actions is not asked for refactorings.
    assert!(!refactors.may_include("source") && refactors.may_include("refactor.extract"));
    assert!(!all.may_include("source.fixAll") && all.may_include("quickfix"));
    let preferred = Filter {
        only_preferred: true,
        ..Default::default()
    };
    assert!(!preferred.allows(&quick));
}

#[test]
fn a_bare_command_becomes_an_action_without_a_kind() {
    let c = Command {
        title: "Do".into(),
        command: "x.do".into(),
        arguments: None,
    };
    let a = normalize(CodeActionOrCommand::Command(c.clone()));
    assert_eq!(a.title, "Do");
    assert_eq!(a.kind, None);
    assert_eq!(a.command, Some(c));
}

#[test]
fn actions_fixing_problems_come_first_then_preferred_ones() {
    let mut fix = action("fix", Some("quickfix"));
    fix.diagnostics = Some(vec![Diagnostic::default()]);
    let mut preferred_fix = fix.clone();
    preferred_fix.title = "preferred fix".into();
    preferred_fix.is_preferred = Some(true);
    let mut preferred = action("preferred", Some("refactor"));
    preferred.is_preferred = Some(true);
    let plain = action("plain", None);
    let mut actions = vec![plain, preferred, fix, preferred_fix];
    sort_actions(&mut actions);
    let titles: Vec<_> = actions.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, ["preferred fix", "fix", "preferred", "plain"]);
    assert!(has_auto_fix(&actions));
    assert!(!has_auto_fix(&actions[1..]));
}

#[test]
fn the_menu_groups_actions_under_headers_in_vs_codes_order() {
    let actions = vec![
        action("Organize", Some("source.organizeImports")),
        action("Other", Some("refactor")),
        action("Fix", Some("quickfix")),
        action("Extract", Some("refactor.extract.constant")),
        action("Bare", None),
    ];
    let items = menu_items(&actions, true);
    let described: Vec<String> = items
        .iter()
        .map(|i| match i {
            MenuItem::Header(g) => format!("# {}", g.title),
            MenuItem::Action { index, .. } => actions[*index].title.clone(),
        })
        .collect();
    assert_eq!(
        described,
        [
            "# Quick Fix",
            "Fix",
            "# Extract",
            "Extract",
            "# Source Action",
            "Organize",
            "# More Actions...",
            "Other",
            "Bare"
        ]
    );
    let MenuItem::Action { group, .. } = &items[3] else {
        panic!("an action row")
    };
    assert_eq!(group.icon, Some("wrench"));
    // Without headers, the actions stay in their order, each with the light bulb.
    let flat = menu_items(&actions, false);
    assert_eq!(flat.len(), 5);
    assert!(flat.iter().enumerate().all(|(i, m)| matches!(
        m,
        MenuItem::Action { index, group: Group { icon: None, .. } } if *index == i
    )));
}

#[test]
fn an_empty_cursor_in_whitespace_is_whitespace_enclosed() {
    assert!(whitespace_enclosed("", 0));
    assert!(whitespace_enclosed("  x", 0));
    assert!(!whitespace_enclosed("x y", 0));
    assert!(whitespace_enclosed("x ", 2));
    assert!(!whitespace_enclosed("x", 1));
    assert!(whitespace_enclosed("a  b", 2));
    assert!(!whitespace_enclosed("a b", 1));
    assert!(!whitespace_enclosed("ab", 1));
}

#[test]
fn the_light_bulb_sits_in_the_indentation_or_on_a_neighbouring_empty_line() {
    let spot = |lines: &[&str], line: usize, column: usize| {
        lightbulb_spot(lines.len(), |i| lines[i].to_string(), line, column, 4, 7.0)
    };
    // Enough indentation (more than 22px): at the line's start.
    assert_eq!(
        spot(&["fn f() {", "        x", "}"], 1, 8),
        LightbulbSpot::Line { line: 1, column: 0 }
    );
    // An empty line above takes it.
    assert_eq!(
        spot(&["aaa", "", "xxx", "bbb"], 2, 0),
        LightbulbSpot::Line { line: 1, column: 0 }
    );
    // An empty line below.
    assert_eq!(
        spot(&["aaa", "xxx", "", "bbb"], 1, 0),
        LightbulbSpot::Line { line: 2, column: 0 }
    );
    // Crowded on both sides: the gutter.
    assert_eq!(spot(&["aaa", "xxx", "bbb"], 1, 0), LightbulbSpot::Gutter);
    // The first line, with nothing free below: the gutter; with a free line below, there.
    assert_eq!(spot(&["xxx", "bbb"], 0, 0), LightbulbSpot::Gutter);
    assert_eq!(
        spot(&["xxx", ""], 0, 0),
        LightbulbSpot::Line { line: 1, column: 0 }
    );
    // A neighbour of one character counts as free; the bulb goes after the character.
    assert_eq!(
        spot(&["aaa", "xxx", "}", "bbb"], 1, 0),
        LightbulbSpot::Line { line: 2, column: 1 }
    );
}
