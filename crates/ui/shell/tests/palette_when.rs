//! The Command Palette lists a command only while its `when` clause holds (VS Code's
//! `MenuId.CommandPalette` condition, or the action's `precondition`). The clauses are
//! generated into `src/palette_commands.tsv`.
mod support;

use gpui::TestAppContext;
use nv_keymap::WhenExpr;
use nv_shell::{CONTEXT_KEYS, Commands, context_menus::MENU_CONTEXT_KEYS, palette_commands};
use std::collections::BTreeSet;

fn registered(cx: &mut TestAppContext) -> Vec<&'static str> {
    cx.update(nv_shell::init);
    cx.update(|cx| {
        cx.global::<Commands>()
            .0
            .iter()
            .map(|e| e.meta.id.0)
            .collect()
    })
}

/// A command whose clause can only hold through a key the app never sets would vanish for
/// good: try every assignment of the keys the app does set, with the others unset.
#[gpui::test]
fn no_registered_command_hides_behind_a_key_the_app_never_sets(cx: &mut TestAppContext) {
    let known: BTreeSet<&str> = CONTEXT_KEYS
        .iter()
        .chain(MENU_CONTEXT_KEYS.iter())
        .copied()
        .collect();
    let mut hidden = Vec::new();
    for id in registered(cx) {
        let Some(when) = palette_commands::when_of(id) else {
            continue;
        };
        if palette_commands::NOT_VS_CODES_COMMAND.contains(&id) {
            continue;
        }
        let expr = WhenExpr::parse(when).unwrap_or_else(|e| panic!("{id}: {when}: {e:?}"));
        let keys = expr.keys();
        // `config.*` keys come from the settings, with their own values.
        // Comparisons need the values the app really sets: tests/palette_audit.rs lists the
        // commands in the live context.
        if keys.iter().any(|k| k.starts_with("config."))
            || when.contains("==")
            || when.contains("=~")
        {
            continue;
        }
        let set: Vec<&str> = keys.iter().copied().filter(|k| known.contains(k)).collect();
        assert!(set.len() <= 12, "{id}: {when}");
        let holds = (0..1u32 << set.len()).any(|bits| {
            let mut ctx = nv_keymap::ContextKeys::default();
            for (i, k) in set.iter().enumerate() {
                ctx.set_bool(*k, bits >> i & 1 == 1);
            }
            expr.eval(&ctx)
        });
        if !holds {
            hidden.push(format!("{id}: {when}"));
        }
    }
    assert!(hidden.is_empty(), "{hidden:#?}");
}

use nv_keymap::ContextKeys;
use nv_palette::QuickPickEvent;
use support::Harness;

fn user_settings(cx: &mut TestAppContext, h: &Harness, text: &str) {
    let path = h.dir.join("user").join("settings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    cx.update(|cx| nv_shell::load_user_settings(cx, path));
    cx.run_until_parked();
}

fn rows(cx: &mut TestAppContext, h: &Harness) -> Vec<(String, Option<String>, bool)> {
    h.window
        .update(cx, |wb, _, cx| {
            let p = wb
                .quick
                .as_ref()
                .expect("the palette is open")
                .picker
                .read(cx);
            p.items()
                .iter()
                .map(|i| (i.label.clone(), i.separator.clone(), i.button.is_some()))
                .collect()
        })
        .unwrap()
}

fn run_from_palette(cx: &mut TestAppContext, h: &Harness, query: &str) {
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, query);
    cx.simulate_keystrokes(h.any, "enter");
}

#[test]
fn a_clause_holds_by_the_keys_it_reads() {
    let mut ctx = ContextKeys::new();
    assert!(!palette_commands::when_holds(
        "editor.action.revealDefinition",
        &ctx
    ));
    ctx.set_bool("editorHasDefinitionProvider", true);
    assert!(palette_commands::when_holds(
        "editor.action.revealDefinition",
        &ctx
    ));
    // `!inReferenceSearchEditor && !isInEmbeddedEditor` too.
    assert!(palette_commands::when_holds(
        "editor.action.peekDefinition",
        &ctx
    ));
    ctx.set_bool("isInEmbeddedEditor", true);
    assert!(!palette_commands::when_holds(
        "editor.action.peekDefinition",
        &ctx
    ));
    // A command without a clause is always listed.
    assert!(palette_commands::when_holds(
        "workbench.action.showCommands",
        &ContextKeys::new()
    ));
    assert!(palette_commands::when_holds(
        "not.a.command",
        &ContextKeys::new()
    ));
}

#[gpui::test]
fn the_palette_hides_a_command_until_its_when_holds(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    cx.simulate_input(h.any, "Collapse All");
    let labels: Vec<String> = rows(cx, &h).into_iter().map(|r| r.0).collect();
    assert!(
        !labels.iter().any(|l| l == "Search: Collapse All"),
        "{labels:?}"
    );
    assert!(!h.context_true(cx, "viewHasSomeCollapsibleResult"));
}

#[gpui::test]
fn a_command_runs_from_the_palette_and_is_recent_with_a_remove_button(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run_from_palette(cx, &h, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let first = rows(cx, &h).remove(0);
    assert_eq!(first.0, "View: Toggle Panel Visibility");
    assert_eq!(first.1.as_deref(), Some("recently used"));
    assert!(first.2, "a recently used command has a remove button");
    assert!(
        !rows(cx, &h)[1..].iter().any(|r| r.2),
        "only recent rows have one"
    );
}

#[gpui::test]
fn the_remove_button_drops_the_command_and_keeps_the_palette_open(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run_from_palette(cx, &h, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    h.window
        .update(cx, |wb, window, cx| {
            let picker = wb.quick.as_ref().unwrap().picker.clone();
            picker.update(cx, |_, cx| cx.emit(QuickPickEvent::ItemButton(0)));
            let _ = window;
        })
        .unwrap();
    cx.run_until_parked();
    let after = rows(cx, &h);
    assert!(
        after
            .iter()
            .all(|r| r.1.as_deref() != Some("recently used")),
        "{:?}",
        &after[..3]
    );
    assert!(h.window.update(cx, |wb, _, _| wb.quick.is_some()).unwrap());
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .map(|s| s.recent_commands.clone())
            .unwrap_or_default()
    });
    assert!(stored.is_empty(), "{stored:?}");
    // Gone for the next opening too.
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(
        rows(cx, &h)
            .iter()
            .all(|r| r.1.as_deref() != Some("recently used"))
    );
}

#[gpui::test]
fn the_history_setting_caps_the_recent_commands_and_zero_keeps_none(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    user_settings(cx, &h, r#"{"workbench.commandPalette.history": 2}"#);
    for q in [
        "toggle panel vis",
        "toggle primary side bar vis",
        "toggle zen",
    ] {
        run_from_palette(cx, &h, q);
    }
    let stored = cx.update(|cx| {
        nv_shell::folder::storage(cx)
            .unwrap()
            .recent_commands
            .clone()
    });
    assert_eq!(stored.len(), 2, "{stored:?}");
    user_settings(cx, &h, r#"{"workbench.commandPalette.history": 0}"#);
    run_from_palette(cx, &h, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert!(
        rows(cx, &h)
            .iter()
            .all(|r| r.1.as_deref() != Some("recently used")),
        "a history of 0 lists nothing as recent"
    );
}

#[gpui::test]
fn preserve_input_reopens_with_the_last_accepted_input(cx: &mut TestAppContext) {
    let h = support::setup(cx);
    run_from_palette(cx, &h, "toggle panel vis");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    let query = |cx: &mut TestAppContext| {
        h.window
            .update(cx, |wb, _, cx| {
                wb.quick.as_ref().unwrap().picker.read(cx).query(cx)
            })
            .unwrap()
    };
    assert_eq!(query(cx), ">", "off by default");
    cx.simulate_keystrokes(h.any, "escape");
    user_settings(
        cx,
        &h,
        r#"{"workbench.commandPalette.preserveInput": true}"#,
    );
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert_eq!(query(cx), ">toggle panel vis");
    // Escape accepts nothing: what was last accepted stays.
    cx.simulate_input(h.any, "x");
    cx.simulate_keystrokes(h.any, "escape");
    cx.simulate_keystrokes(h.any, "cmd-shift-p");
    assert_eq!(query(cx), ">toggle panel vis");
}

const TSV: &str = include_str!("../src/palette_commands.tsv");

fn tsv_rows() -> Vec<Vec<&'static str>> {
    TSV.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| l.split('\t').collect())
        .collect()
}

#[test]
fn every_conditional_row_has_a_parsable_when() {
    let mut unreadable = 0;
    for f in tsv_rows() {
        if f[4] != "conditional" {
            continue;
        }
        if f[5].is_empty() {
            unreadable += 1;
            continue;
        }
        WhenExpr::parse(f[5]).unwrap_or_else(|e| panic!("{}: {:?}: {e:?}", f[0], f[5]));
    }
    // The chat, MCP, debug, agents-window and profile entries the reader cannot follow.
    assert!(unreadable < 60, "{unreadable} unreadable clauses");
}

#[test]
fn always_rows_have_an_empty_when() {
    for f in tsv_rows() {
        assert_eq!(f.len(), 6, "{f:?}");
        if f[4] != "conditional" {
            assert_eq!(f[5], "", "{}", f[0]);
        }
    }
}

/// A command whose clause the generator could not read has no clause to evaluate: the app
/// registers none of them (it would list them unconditionally).
#[gpui::test]
fn no_registered_command_has_an_unreadable_when(cx: &mut TestAppContext) {
    let registered: BTreeSet<&str> = registered(cx).into_iter().collect();
    let listed: Vec<&str> = tsv_rows()
        .into_iter()
        .filter(|f| f[4] == "conditional" && f[5].is_empty() && registered.contains(f[0]))
        .map(|f| f[0])
        .collect();
    assert!(listed.is_empty(), "{listed:?}");
}

#[test]
fn the_bundles_palette_conditions_are_the_ones_the_app_evaluates() {
    // VS Code's own clauses, spelled out, for the commands this chunk's behaviour rests on.
    for (id, when) in [
        (
            "workbench.action.openWorkspaceSettings",
            "workbenchState != 'empty'",
        ),
        (
            "editor.action.revealDefinition",
            "editorHasDefinitionProvider",
        ),
        ("workbench.action.files.save", ""),
        ("workbench.action.files.saveWithoutFormatting", ""),
        ("workbench.action.compareWithSaved", ""),
    ] {
        let row = tsv_rows().into_iter().find(|f| f[0] == id);
        let Some(row) = row else { continue };
        assert_eq!(row[5], when, "{id}");
    }
}

/// The generator finds every command the app registers that VS Code's palette lists: run
/// against the registered ids (needs the VS Code app; the generator reads its bundle).
#[gpui::test]
fn the_generator_covers_every_registered_palette_command(cx: &mut TestAppContext) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let script = root.join("scripts/gen_palette_fixture.py");
    if !std::path::Path::new("/Applications/Visual Studio Code.app").exists() {
        return;
    }
    let h = support::setup(cx);
    let ids = registered(cx).join("\n");
    let file = h.dir.join("ids.txt");
    std::fs::write(&file, ids).unwrap();
    // The generator reads a 20 MB bundle: a watchdog kills it (only it) past 4 GB or 300 s.
    let log = h.dir.join("generator.log");
    let mut child = std::process::Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg(format!("--check-coverage={}", file.display()))
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .expect("python3 runs");
    let start = std::time::Instant::now();
    let (mut peak_kb, mut killed) = (0u64, false);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        let rss: u64 = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &child.id().to_string()])
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(0);
        peak_kb = peak_kb.max(rss);
        if rss > 4_000_000 || start.elapsed().as_secs() > 300 {
            child.kill().unwrap();
            killed = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    };
    assert!(!killed, "the generator was killed (peak {peak_kb} kB)");
    let out_text = std::fs::read_to_string(&log).unwrap();
    assert!(status.success(), "{out_text}");
    assert!(peak_kb < 1_000_000, "peak memory {peak_kb} kB");
}
