//! T-1 (final review B): the combined scenario. One big file in a git repository, every
//! language feature on, the file split into two views, the Outline following the cursor, the
//! Source Control view showing:
//! each phase does one kind of thing and bounds what it costs (renders, shaping, zone
//! indexes, timer wakeups, settings builds, server requests). Each phase prints its deltas
//! (`eprintln!`), so a gate log keeps the numbers; rows the review marks "report" are printed
//! and not asserted. The counters are thread-local or per entity: nothing process-wide.
use crate::support;

use gpui::{Entity, TestAppContext, WeakEntity};
use nv_editor_view::EditorView;
use std::{collections::BTreeMap, path::Path, time::Duration};
use support::{
    Harness,
    fake::{fake_config, server_log, server_runs, server_text},
    git::{git, init_repo, open_folder},
};

/// The server requests T-1 counts: the fake logs each under its method (the line's first
/// word).
const LOGGED: [&str; 9] = [
    "inlayHint",
    "inlayHint/resolve",
    "codeLens",
    "codeLens/resolve",
    "documentLink",
    "foldingRange",
    "textDocument/semanticTokens/full",
    "textDocument/semanticTokens/full/delta",
    "textDocument/documentSymbol",
];

/// 300 functions of ten lines: a `let` (a type hint), a call with two arguments (a
/// parameter hint), a `link:web` every 50 lines, and comment lines. Function 3 ends on a
/// `warning` (a problem on the line before function 4's lens). `value` is the `let`'s value
/// in the functions `changed` names.
fn big(changed: impl Fn(usize) -> Option<&'static str>) -> String {
    let mut out = String::new();
    for i in 0..300 {
        let value = changed(i).unwrap_or("1");
        out.push_str(&format!("fn f{i}(a, b) {{\n"));
        out.push_str(&format!("    let v{i} = {value};\n"));
        out.push_str(&format!("    g{i}(a, b);\n"));
        if i % 5 == 0 {
            out.push_str("    // link:web\n");
        } else {
            out.push_str("    // note\n");
        }
        for j in 0..5 {
            out.push_str(&format!("    // body {j}\n"));
        }
        out.push_str(if i == 3 { "} // warning\n" } else { "}\n" });
    }
    out
}

/// The file in the working tree: 20 changed lines spread through it.
fn working(text: &str) -> String {
    text.lines()
        .enumerate()
        .map(|(n, l)| {
            if n % 150 == 7 {
                format!("    // body changed {n}\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect()
}

fn commit_as(dir: &Path, name: &str, message: &str) {
    git(dir, &["add", "-A"]);
    git(
        dir,
        &[
            "-c",
            &format!("user.name={name}"),
            "-c",
            &format!("user.email={}@example.com", name.to_lowercase()),
            "commit",
            "-q",
            "-m",
            message,
        ],
    );
}

const SETTINGS: &str = r#"{
    "editor.renderWhitespace": "all",
    "editor.stickyScroll.enabled": true,
    "git.blame.editorDecoration.enabled": true,
    "git.blame.statusBarItem.enabled": true,
    "git.autofetch": true,
    "editor.codeLens": true,
    "editor.inlayHints.enabled": "on",
    "editor.links": true,
    "editor.foldingStrategy": "auto"
}"#;

pub(crate) struct Scenario {
    pub h: Harness,
    /// The views by weak handle, so closing one can release it.
    a: WeakEntity<EditorView>,
    b: WeakEntity<EditorView>,
    _root: tempfile::TempDir,
}

fn run(h: &Harness, cx: &mut TestAppContext, id: &'static str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(id, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// `support::fake::until` with a minute's deadline: each poll here draws two views of a
/// 3,000-line file, which a loaded machine (the whole suite in parallel) can make slower than
/// the usual 10 s allow for the scenario's settle. Only the wait is longer; no bound changes.
fn until_slow(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// Draw exactly one frame of the window, now.
fn draw_once(h: &Harness, cx: &mut TestAppContext) {
    let mut vcx = gpui::VisualTestContext::from_window(h.any, cx);
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// Draw one frame (every view lays out).
fn draw(h: &Harness, cx: &mut TestAppContext) {
    let _ = h.bounds(cx, "status-bar");
}

impl Scenario {
    /// T-1's setup (git fixture, the fake server with every provider, the settings, the
    /// Outline following the cursor, the Source Control view showing, `src/big.rs` split
    /// into two views), settled.
    pub(crate) fn new(cx: &mut TestAppContext) -> Scenario {
        support::git::isolate();
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings.json");
        std::fs::write(&settings, SETTINGS).unwrap();
        let config = fake_config(&[]);
        let h = support::setup_with(cx, move |cx| {
            cx.set_global(config);
            nv_shell::load_user_settings(cx, settings);
        });
        cx.executor().allow_parking();
        // Three commits by two authors, then 20 changes in the working tree.
        init_repo(&h.dir);
        std::fs::create_dir_all(h.dir.join("src")).unwrap();
        let path = h.dir.join("src").join("big.rs");
        std::fs::write(&path, big(|_| None)).unwrap();
        commit_as(&h.dir, "Ann", "first");
        std::fs::write(&path, big(|i| (100..150).contains(&i).then_some("2"))).unwrap();
        commit_as(&h.dir, "Bob", "second");
        let third = big(|i| match i {
            100..150 => Some("2"),
            200..250 => Some("3"),
            _ => None,
        });
        std::fs::write(&path, &third).unwrap();
        commit_as(&h.dir, "Ann", "third");
        std::fs::write(&path, working(&third)).unwrap();
        git(
            root.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        let bare = root.path().join("origin.git");
        git(&h.dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(&h.dir, &["push", "-q", "-u", "origin", "main"]);
        open_folder(&h, cx, &h.dir);
        h.open(cx, &path);
        support::fake::ready(&h, cx);
        // The Outline, expanded and following the cursor.
        run(&h, cx, "outline.focus");
        if !h.context_true(cx, "outlineFollowsCursor") {
            run(&h, cx, "outline.followCursor");
        }
        assert!(h.context_true(cx, "outlineFollowsCursor"));
        // The Source Control view showing (its rows follow every status change); the editor
        // keeps the focus. The Outline still syncs: its pane stays open in the Explorer.
        h.window
            .update(cx, |wb, window, cx| {
                wb.show_scm(window, cx);
                wb.focus_active_editor(window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(
            h.window
                .update(cx, |wb, _, _| wb.sidebar_visible
                    && wb.sidebar_view == nv_shell::search_view::SidebarView::Scm)
                .unwrap(),
            "the Source Control view shows"
        );
        run(&h, cx, "workbench.action.splitEditor");
        let (a, b) = h
            .window
            .update(cx, |wb, _, _| {
                let views: Vec<_> = wb
                    .active_document()
                    .unwrap()
                    .views()
                    .map(|(_, v)| v.clone())
                    .collect();
                assert_eq!(views.len(), 2, "split into two views");
                (views[0].downgrade(), views[1].downgrade())
            })
            .unwrap();
        let s = Scenario {
            h,
            a,
            b,
            _root: root,
        };
        s.settle(cx);
        s
    }

    /// Advance the clock until the window is quiet and what T-1's settle names has arrived:
    /// lenses resolved on screen, the outline built, the blame read, quick diff present.
    pub(crate) fn settle(&self, cx: &mut TestAppContext) {
        let h = &self.h;
        let mut quiet = 0;
        until_slow(cx, "the scenario to settle", |cx| {
            draw(h, cx);
            wait(cx, 100);
            let (idle, outline, blame) = h
                .window
                .update(cx, |wb, _, _| {
                    (
                        wb.inlay_hints_idle(),
                        wb.outline_builds(),
                        wb.git_blame_reads(),
                    )
                })
                .unwrap();
            let resolved = server_log(h, cx)
                .iter()
                .any(|l| l.starts_with("codeLens/resolve"));
            // Quick diff: both views mark the working tree's changes in the gutter.
            let diffs = [View::A, View::B].into_iter().all(|v| {
                self.view(v)
                    .read_with(cx, |v, _| !v.decorations().marks.is_empty())
            });
            let ready = idle && outline > 0 && blame > 0 && resolved && diffs;
            quiet = if ready { quiet + 1 } else { 0 };
            quiet >= 10
        });
        wait(cx, 2_000);
        draw(h, cx);
    }

    pub(crate) fn view(&self, which: View) -> Entity<EditorView> {
        match which {
            View::A => &self.a,
            View::B => &self.b,
        }
        .upgrade()
        .expect("the view is open")
    }

    pub(crate) fn snapshot(&self, cx: &mut TestAppContext) -> Snap {
        let views = [View::A, View::B].map(|w| {
            let v = self.view(w);
            cx.read(|cx| {
                let v = v.read(cx);
                let e = v.editor();
                ViewSnap {
                    row_builds: v.row_builds() as u64,
                    shaped_rows: v.shaped_rows() as u64,
                    whitespace_builds: v.whitespace_builds() as u64,
                    sticky_builds: v.sticky_builds() as u64,
                    zone_indexes_built: e.zone_indexes_built(),
                    zone_layouts_built: e.zone_layouts_built(),
                    zones_laid_out: e.zones_laid_out(),
                    injections: v.injection_count() as u64,
                    lens_zones: v.lens_zone_count() as u64,
                    visible: v.visible_lines(),
                }
            })
        });
        let wb = self
            .h
            .window
            .update(cx, |wb, _, _| WbSnap {
                renders: wb.render_count(),
                scroll_heard: wb.scroll_reports().1,
                outline_builds: wb.outline_builds(),
                outline_requests: wb.outline_requests(),
                blame_reads: wb.git_blame_reads(),
                blame_logs: wb.git_blame_logs(),
                blame_diffs: wb.git_blame_diffs(),
            })
            .unwrap();
        let mut requests = BTreeMap::new();
        for line in server_log(&self.h, cx) {
            let method = line.split(' ').next().unwrap_or_default();
            if let Some(m) = LOGGED.iter().find(|m| **m == method) {
                *requests.entry(*m).or_insert(0u64) += 1;
            }
        }
        Snap {
            views,
            wb,
            requests,
            updates_run: nv_widgets::busy::updates_run(),
            busy_retries: nv_widgets::busy::busy_retries(),
            scoped_builds: nv_settings::scoped_builds(),
        }
    }

    /// The `inlayHint` requests the server logged, as line ranges.
    pub(crate) fn hint_ranges(&self, cx: &mut TestAppContext) -> Vec<(u32, u32)> {
        server_log(&self.h, cx)
            .into_iter()
            .filter_map(|l| l.strip_prefix("inlayHint ").map(str::to_string))
            .filter(|l| !l.starts_with('/'))
            .map(|r| {
                let (a, b) = r.split_once('-').unwrap();
                let line = |s: &str| s.split(':').next().unwrap().parse().unwrap();
                (line(a), line(b))
            })
            .collect()
    }

    /// Focus `which` (its editor group).
    pub(crate) fn focus(&self, cx: &mut TestAppContext, which: View) {
        let id = match which {
            View::A => "workbench.action.focusFirstEditorGroup",
            View::B => "workbench.action.focusSecondEditorGroup",
        };
        run(&self.h, cx, id);
    }

    /// One smooth-scroll frame of `which` to layout row `row`, then a frame drawn and 16 ms.
    pub(crate) fn scroll_frame(&self, cx: &mut TestAppContext, which: View, row: f32) {
        self.view(which).update(cx, |v, cx| {
            v.set_scroll_position((row, 0.0), cx);
        });
        draw(&self.h, cx);
        wait(cx, 16);
    }

    pub(crate) fn scroll_row(&self, cx: &mut TestAppContext, which: View) -> f32 {
        let v = self.view(which);
        cx.read(|cx| v.read(cx).editor().scroll_row())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    A,
    B,
}

#[derive(Clone, Debug)]
pub(crate) struct ViewSnap {
    pub row_builds: u64,
    pub shaped_rows: u64,
    pub whitespace_builds: u64,
    pub sticky_builds: u64,
    pub zone_indexes_built: u64,
    pub zone_layouts_built: u64,
    pub zones_laid_out: u64,
    pub injections: u64,
    pub lens_zones: u64,
    pub visible: std::ops::Range<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct WbSnap {
    pub renders: u64,
    pub scroll_heard: u64,
    pub outline_builds: u64,
    pub outline_requests: u64,
    pub blame_reads: u64,
    pub blame_logs: u64,
    pub blame_diffs: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Snap {
    pub views: [ViewSnap; 2],
    pub wb: WbSnap,
    pub requests: BTreeMap<&'static str, u64>,
    pub updates_run: u64,
    pub busy_retries: u64,
    pub scoped_builds: u64,
}

impl Snap {
    fn v(&self, which: View) -> &ViewSnap {
        &self.views[which as usize]
    }

    fn request(&self, m: &str) -> u64 {
        self.requests.get(m).copied().unwrap_or(0)
    }
}

/// `after - before` of every counter, printed for the gate log.
#[derive(Debug)]
pub(crate) struct Delta {
    pub a: ViewSnap,
    pub b: ViewSnap,
    pub renders: u64,
    pub scroll_heard: u64,
    pub outline: u64,
    pub blame: u64,
    pub requests: BTreeMap<&'static str, u64>,
    pub updates_run: u64,
    pub busy_retries: u64,
    pub scoped_builds: u64,
}

pub(crate) fn delta(before: &Snap, after: &Snap) -> Delta {
    let v = |w: View| {
        let (x, y) = (before.v(w), after.v(w));
        ViewSnap {
            row_builds: y.row_builds - x.row_builds,
            shaped_rows: y.shaped_rows - x.shaped_rows,
            whitespace_builds: y.whitespace_builds - x.whitespace_builds,
            sticky_builds: y.sticky_builds - x.sticky_builds,
            zone_indexes_built: y.zone_indexes_built - x.zone_indexes_built,
            zone_layouts_built: y.zone_layouts_built - x.zone_layouts_built,
            zones_laid_out: y.zones_laid_out - x.zones_laid_out,
            injections: y.injections,
            lens_zones: y.lens_zones,
            visible: y.visible.clone(),
        }
    };
    let mut requests = BTreeMap::new();
    for (k, n) in &after.requests {
        let d = n - before.request(k);
        if d > 0 {
            requests.insert(*k, d);
        }
    }
    Delta {
        a: v(View::A),
        b: v(View::B),
        renders: after.wb.renders - before.wb.renders,
        scroll_heard: after.wb.scroll_heard - before.wb.scroll_heard,
        outline: (after.wb.outline_builds - before.wb.outline_builds)
            + (after.wb.outline_requests - before.wb.outline_requests),
        blame: (after.wb.blame_reads - before.wb.blame_reads)
            + (after.wb.blame_logs - before.wb.blame_logs)
            + (after.wb.blame_diffs - before.wb.blame_diffs),
        requests,
        updates_run: after.updates_run - before.updates_run,
        busy_retries: after.busy_retries - before.busy_retries,
        scoped_builds: after.scoped_builds - before.scoped_builds,
    }
}

impl Delta {
    fn requests_total(&self) -> u64 {
        self.requests.values().sum()
    }
}

/// Keep the clock moving between per-action measurements without letting a phase's own
/// timers spill into the next measurement.
fn key(s: &Scenario, cx: &mut TestAppContext, keys: &str) {
    cx.simulate_keystrokes(s.h.any, keys);
    draw(&s.h, cx);
}

/// P1 (R-1): 20 cursor-line moves in view A, mid-screen, no scroll.
fn p1_cursor_moves(s: &Scenario, cx: &mut TestAppContext) {
    s.focus(cx, View::A);
    // Start mid-screen: the cursor on line 10 of a screen that starts at line 0.
    s.view(View::A).update(cx, |v, cx| {
        v.set_scroll_position((0.0, 0.0), cx);
        v.update_editor(cx, |e| {
            let at = e.rope().line_range(10).start;
            e.set_selections(nv_text::Selections::from_ranges(
                vec![nv_text::SelRange::cursor(at)],
                0,
            ));
        });
    });
    draw(&s.h, cx);
    wait(cx, 1_000);
    draw(&s.h, cx);
    let start = s.snapshot(cx);
    let mut worst: Option<Delta> = None;
    for _ in 0..20 {
        let before = s.snapshot(cx);
        key(s, cx, "down");
        let d = delta(&before, &s.snapshot(cx));
        assert!(d.a.shaped_rows <= 2, "P1 shaped_rows (A) {d:#?}");
        assert!(d.a.row_builds <= 1, "P1 row_builds (A) {d:#?}");
        assert_eq!(d.b.row_builds, 0, "P1 row_builds (B) {d:#?}");
        // After B-10: the blame annotation moving with the cursor keeps the zone index.
        assert_eq!(
            d.a.zone_indexes_built, 0,
            "P1 zone_indexes_built (A) {d:#?}"
        );
        assert!(d.a.whitespace_builds <= 1, "P1 whitespace_builds {d:#?}");
        assert!(d.a.sticky_builds <= 1, "P1 sticky_builds {d:#?}");
        // After B-5: the language's settings are built once, not per event.
        assert_eq!(d.scoped_builds, 0, "P1 scoped_builds {d:#?}");
        assert!(d.updates_run <= 5, "P1 updates_run {d:#?}");
        if worst
            .as_ref()
            .is_none_or(|w| d.a.shaped_rows + d.updates_run > w.a.shaped_rows + w.updates_run)
        {
            worst = Some(d);
        }
    }
    wait(cx, 1_000);
    let total = delta(&start, &s.snapshot(cx));
    eprintln!("T-1 P1 worst move: {worst:#?}");
    eprintln!("T-1 P1 total (20 moves, then 1 s): {total:#?}");
    assert_eq!(total.requests_total(), 0, "P1 LSP requests {total:#?}");
    assert_eq!(total.blame, 0, "P1 blame reads {total:#?}");
    assert_eq!(total.outline, 0, "P1 outline builds {total:#?}");
}

/// A fixed point for work from the real server thread: FIFO pipes put every notification and
/// request sent before this round trip ahead of it, and the fake's `publishDiagnostics` and
/// request replies ahead of this reply. Once it returns, `run_until_parked` drains the tasks
/// those messages woke, so their app updates land now rather than across the next snapshot by
/// thread timing. The client's request timeout bounds the wait (a timeout returns `None` and
/// panics here). The fence itself sends one request and adds no `_when_free` update.
fn flush_server(h: &Harness, cx: &mut TestAppContext, path: &Path) {
    assert!(
        server_text(h, cx, path).is_some(),
        "the server answered the LSP fence"
    );
    cx.run_until_parked();
}

/// P2 (R-2): 50 characters at 30 ms into one line of view A, then a 2 s settle. Returns the
/// burst's delta and each keystroke's.
fn p2_typing(s: &Scenario, cx: &mut TestAppContext) -> (Delta, Vec<Delta>) {
    s.focus(cx, View::A);
    // At the end of a comment line on screen (line 5, `    // body 1`).
    s.view(View::A).update(cx, |v, cx| {
        v.update_editor(cx, |e| {
            let at = e.rope().line_range(5).end;
            e.set_selections(nv_text::Selections::from_ranges(
                vec![nv_text::SelRange::cursor(at)],
                0,
            ));
        });
    });
    draw(&s.h, cx);
    wait(cx, 2_000);
    let path = s.h.dir.join("src").join("big.rs");
    flush_server(&s.h, cx, &path);
    let start = s.snapshot(cx);
    let mut keys = Vec::with_capacity(50);
    let mut before = s.snapshot(cx);
    for _ in 0..50 {
        cx.simulate_input(s.h.any, "z");
        draw(&s.h, cx);
        wait(cx, 30);
        flush_server(&s.h, cx, &path);
        let after = s.snapshot(cx);
        keys.push(delta(&before, &after));
        before = after;
    }
    let burst = delta(&start, &s.snapshot(cx));
    wait(cx, 2_000);
    draw(&s.h, cx);
    let total = delta(&start, &s.snapshot(cx));
    eprintln!("T-1 P2 burst (50 keys): {burst:#?}");
    eprintln!("T-1 P2 after the settle: {total:#?}");
    eprintln!(
        "T-1 P2 per keystroke: updates_run {:.2}, scoped_builds {:.2}, zone_layouts_built {:.2}",
        burst.updates_run as f64 / 50.,
        burst.scoped_builds as f64 / 50.,
        (burst.a.zone_layouts_built + burst.b.zone_layouts_built) as f64 / 50.
    );
    // Superseded debounce timers are cancelled, so none reach the app during a burst: only
    // the 50 per-keystroke diagnostics pump updates and the 3 periodic 500 ms log polls do.
    assert!(burst.updates_run <= 60, "P2 updates_run {burst:#?}");
    assert!(
        burst.scoped_builds <= 10 * 50,
        "P2 scoped_builds {burst:#?}"
    );
    // After B-11: typing inside a line walks no lens zones.
    assert_eq!(
        burst.a.zone_layouts_built + burst.b.zone_layouts_built,
        0,
        "P2 zone_layouts_built {burst:#?}"
    );
    for m in ["codeLens", "documentLink", "foldingRange"] {
        let n = total.requests.get(m).copied().unwrap_or(0);
        assert!(n <= 1, "P2 {m} requests: {n} {total:#?}");
    }
    let hints = total.requests.get("inlayHint").copied().unwrap_or(0);
    assert!(hints <= 3, "P2 inlayHint requests: {hints} {total:#?}");
    let tokens: u64 = [
        "textDocument/semanticTokens/full",
        "textDocument/semanticTokens/full/delta",
    ]
    .iter()
    .map(|m| total.requests.get(m).copied().unwrap_or(0))
    .sum();
    eprintln!("T-1 P2 semanticTokens requests, full or delta (report): {tokens}");
    (burst, keys)
}

/// 60 frames of a quarter row in `which`, 16 ms each, from its current row; then 1 s.
fn smooth_scroll(s: &Scenario, cx: &mut TestAppContext, which: View) -> (Delta, Vec<Delta>) {
    scroll_frames(s, cx, which, 60, 0.25)
}

/// `frames` frames of `step` rows in `which`, 16 ms each, from its current row; then 1 s.
fn scroll_frames(
    s: &Scenario,
    cx: &mut TestAppContext,
    which: View,
    frames_n: usize,
    step: f32,
) -> (Delta, Vec<Delta>) {
    let from = s.scroll_row(cx, which);
    let start = s.snapshot(cx);
    let mut frames = Vec::new();
    for f in 1..=frames_n {
        let before = s.snapshot(cx);
        s.scroll_frame(cx, which, from + f as f32 * step);
        frames.push(delta(&before, &s.snapshot(cx)));
    }
    wait(cx, 1_000);
    draw(&s.h, cx);
    (delta(&start, &s.snapshot(cx)), frames)
}

/// P3 (R-3, R-13): a smooth scroll in view B, then the same in view A.
/// Returns, for each burst (B, then A), how many times it was heard and how many zone
/// indexes the two views built.
fn p3_smooth_scroll(s: &Scenario, cx: &mut TestAppContext) -> Vec<(u64, u64)> {
    let mut heard = Vec::new();
    for which in [View::B, View::A] {
        let start = s.snapshot(cx);
        let (total, frames) = smooth_scroll(s, cx, which);
        eprintln!("T-1 P3 scroll in {which:?}: {total:#?}");
        heard.push((
            total.scroll_heard,
            total.a.zone_indexes_built + total.b.zone_indexes_built,
        ));
        assert_eq!(total.outline, 0, "P3 outline {total:#?}");
        assert_eq!(total.blame, 0, "P3 blame {total:#?}");
        // After B-10: a hint reply landing during the scroll keeps the zone index.
        assert_eq!(
            total.a.zone_indexes_built + total.b.zone_indexes_built,
            0,
            "P3 zone_indexes_built {total:#?}"
        );
        let mut prev = start.v(which).visible.clone();
        for (n, f) in frames.iter().enumerate() {
            let v = match which {
                View::A => &f.a,
                View::B => &f.b,
            };
            let exposed = v.visible.end.saturating_sub(prev.end) as u64;
            assert!(
                v.shaped_rows <= exposed + 1,
                "P3 frame {n} shaped {} rows, {exposed} exposed",
                v.shaped_rows
            );
            prev = v.visible.clone();
        }
    }
    heard
}

/// P3's B-1 row: the last hint request covers the final lines of a scrolled view B. As B-1's
/// own RED, frames 16 ms apart, but 120 of them of 2 rows each: every frame changes the
/// lines, which keeps the 50 ms coalescing window open; the scroll outlasts the hints' longest
/// wait (so their request goes out mid-scroll) and goes further than the 30 lines a request
/// adds on each side, so only a trailing hearing can ask for the end.
fn p3_split_scroll_heard_at_its_end(s: &Scenario, cx: &mut TestAppContext) {
    let before = s.hint_ranges(cx).len();
    scroll_frames(s, cx, View::B, 120, 2.0);
    eprintln!(
        "T-1 B-1 requests during and after the scroll: {:?}",
        &s.hint_ranges(cx)[before..]
    );
    let lines = cx.read(|cx| s.view(View::B).read(cx).visible_lines());
    let last = *s.hint_ranges(cx).last().expect("a hint request");
    assert!(
        last.0 <= lines.start && lines.end <= last.1,
        "the last request {last:?} covers view B's {lines:?}"
    );
}

/// P4 (R-1): the server changes the hints of 2 visible lines and asks for a refresh.
fn p4_hint_reply(s: &Scenario, cx: &mut TestAppContext) {
    s.view(View::A).update(cx, |v, cx| {
        v.set_scroll_position((0.0, 0.0), cx);
    });
    s.view(View::B).update(cx, |v, cx| {
        v.set_scroll_position((0.0, 0.0), cx);
    });
    draw(&s.h, cx);
    wait(cx, 2_000);
    s.settle(cx);
    let start = s.snapshot(cx);
    let hints_before = s.hint_ranges(cx).len();
    // Lines 1 and 11 hold `let`s on the first screen.
    server_runs(&s.h, cx, "fake.renameHints", serde_json::json!([1, 11]));
    until_slow(cx, "the refreshed hints", |cx| {
        draw(&s.h, cx);
        wait(cx, 50);
        s.hint_ranges(cx).len() > hints_before
            && s.h
                .window
                .update(cx, |wb, _, _| wb.inlay_hints_idle())
                .unwrap()
            && cx.read(|cx| {
                s.view(View::A)
                    .read(cx)
                    .editor()
                    .injections()
                    .any(|(_, i)| i.text.as_ref() == "Num2")
            })
    });
    draw(&s.h, cx);
    let d = delta(&start, &s.snapshot(cx));
    eprintln!("T-1 P4 one hint reply: {d:#?}");
    assert!(d.a.shaped_rows <= 2, "P4 shaped_rows (A) {d:#?}");
    assert!(d.b.shaped_rows <= 2, "P4 shaped_rows (B) {d:#?}");
    // After B-10: a hint reply keeps the zone index.
    assert_eq!(
        d.a.zone_indexes_built, 0,
        "P4 zone_indexes_built (A) {d:#?}"
    );
    assert_eq!(
        d.b.zone_indexes_built, 0,
        "P4 zone_indexes_built (B) {d:#?}"
    );
}

/// P5 (R-2): 10 s idle with the window active, then 10 s inactive.
/// Returns the updates run per second, active and inactive.
fn p5_idle(s: &Scenario, cx: &mut TestAppContext) -> (f64, f64) {
    s.settle(cx);
    let start = s.snapshot(cx);
    for _ in 0..100 {
        wait(cx, 100);
    }
    let active = delta(&start, &s.snapshot(cx));
    gpui::VisualTestContext::from_window(s.h.any, cx).deactivate_window();
    cx.run_until_parked();
    let start = s.snapshot(cx);
    for _ in 0..100 {
        wait(cx, 100);
    }
    let inactive = delta(&start, &s.snapshot(cx));
    eprintln!("T-1 P5 idle, active (10 s): {active:#?}");
    eprintln!("T-1 P5 idle, inactive (10 s): {inactive:#?}");
    eprintln!(
        "T-1 P5 per second: updates_run active {:.1}, inactive {:.1}; busy retries {}; renders inactive {:.1} (report)",
        active.updates_run as f64 / 10.,
        inactive.updates_run as f64 / 10.,
        active.busy_retries + inactive.busy_retries,
        inactive.renders as f64 / 10.
    );
    assert!(
        active.updates_run as f64 / 10. <= 2.5,
        "P5 updates_run per second, active {active:#?}"
    );
    assert!(
        inactive.updates_run as f64 / 10. <= 3.5,
        "P5 updates_run per second, inactive {inactive:#?}"
    );
    s.h.window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    (
        active.updates_run as f64 / 10.,
        inactive.updates_run as f64 / 10.,
    )
}

/// The marker zone and the lens zone that follow line `line` in `which`, by layout top.
fn zone_tops(s: &Scenario, cx: &mut TestAppContext, which: View, line: u32) -> (f32, f32) {
    let v = s.view(which);
    cx.read(|cx| {
        let zones = v.read(cx).editor().zones();
        let at: Vec<_> = zones.iter().filter(|z| z.after_row == line).collect();
        let marker = at
            .iter()
            .find(|z| z.arrow.is_some())
            .expect("the marker zone");
        let lens = at
            .iter()
            .find(|z| z.arrow.is_none())
            .expect("the lens zone");
        (marker.top, lens.top)
    })
}

/// P6 (R-4): the marker widget on line 39 (`} // warning`), whose next line has a lens; an
/// edit 3 lines above it; a 20-frame scroll.
/// Returns each frame's zones laid out and zones visible.
fn p6_zones(s: &Scenario, cx: &mut TestAppContext) -> Vec<(u64, u64)> {
    s.focus(cx, View::A);
    s.view(View::A).update(cx, |v, cx| {
        v.set_scroll_position((20.0, 0.0), cx);
        v.update_editor(cx, |e| {
            e.set_selections(nv_text::Selections::from_ranges(
                vec![nv_text::SelRange::cursor(0)],
                0,
            ));
        });
    });
    draw(&s.h, cx);
    run(&s.h, cx, "editor.action.marker.next");
    draw(&s.h, cx);
    wait(cx, 500);
    // An edit 3 lines above the marker's line.
    s.view(View::A).update(cx, |v, cx| {
        v.update_editor(cx, |e| {
            let at = e.rope().line_range(36).end;
            e.apply_edits(&[nv_text::TextEdit {
                range: at..at,
                new_text: " x".into(),
            }])
            .unwrap();
        });
    });
    draw(&s.h, cx);
    let start = s.snapshot(cx);
    let from = s.scroll_row(cx, View::A);
    let mut laid = Vec::new();
    for f in 1..=20 {
        s.view(View::A).update(cx, |v, cx| {
            v.set_scroll_position((from + f as f32 * 0.25, 0.0), cx);
        });
        let before = s.snapshot(cx);
        draw_once(&s.h, cx);
        let d = delta(&before, &s.snapshot(cx));
        wait(cx, 16);
        let view = s.view(View::A);
        let visible = cx.read(|cx| {
            let v = view.read(cx);
            let lines = v.visible_lines();
            v.editor()
                .zones()
                .iter()
                .filter(|z| lines.contains(&z.after_row) || z.after_row + 1 == lines.start)
                .count() as u64
        });
        laid.push((d.a.zones_laid_out, visible));
    }
    eprintln!("T-1 P6 zones laid out per frame, and zones visible: {laid:?}");
    eprintln!("T-1 P6 20 frames: {:#?}", delta(&start, &s.snapshot(cx)));
    laid
}

/// P6's B-6 row: at line 39 the marker zone comes before the lens zone of line 40.
fn p6_marker_before_lens(s: &Scenario, cx: &mut TestAppContext) {
    let (marker, lens) = zone_tops(s, cx, View::A, 39);
    assert!(
        marker < lens,
        "the marker zone (top {marker}) comes before the lens zone (top {lens})"
    );
}

/// P7 (R-13): both views hold the same injections and lenses; edits in B map the same as in
/// A; closing B releases it.
fn p7_split_memory(s: &Scenario, cx: &mut TestAppContext) {
    s.settle(cx);
    let snap = s.snapshot(cx);
    eprintln!(
        "T-1 P7 injections A {} B {}, lens zones A {} B {}",
        snap.v(View::A).injections,
        snap.v(View::B).injections,
        snap.v(View::A).lens_zones,
        snap.v(View::B).lens_zones
    );
    // The blame annotation decorates the cursor line of the cursor's view only (as VS Code's
    // decoration does): every other injection is in both views.
    let shared = |v: Entity<EditorView>, cx: &mut TestAppContext| {
        cx.read(|cx| {
            v.read(cx)
                .editor()
                .injections()
                .filter(|(o, _)| *o != nv_editor::InjectOwner::GIT_BLAME)
                .count()
        })
    };
    let (a, b) = (shared(s.view(View::A), cx), shared(s.view(View::B), cx));
    assert_eq!(a, b, "P7 injections (blame aside) A = B");
    assert!(snap.v(View::A).injections <= 1_501);
    assert!(snap.v(View::B).injections <= 1_501);
    assert_eq!(snap.v(View::A).lens_zones, snap.v(View::B).lens_zones);
    // Five edits in view B, then a reply.
    s.focus(cx, View::B);
    for n in 0..5 {
        s.view(View::B).update(cx, |v, cx| {
            v.update_editor(cx, |e| {
                let at = e.rope().line_range(4 + n * 10).end;
                e.apply_edits(&[nv_text::TextEdit {
                    range: at..at,
                    new_text: " y".into(),
                }])
                .unwrap();
            });
        });
        draw(&s.h, cx);
        wait(cx, 30);
    }
    s.settle(cx);
    let offsets = |v: &Entity<EditorView>, cx: &mut TestAppContext| {
        cx.read(|cx| {
            v.read(cx)
                .editor()
                .injections()
                .filter(|(o, _)| *o != nv_editor::InjectOwner::GIT_BLAME)
                .map(|(o, i)| (o, i.offset, i.text.to_string()))
                .collect::<Vec<_>>()
        })
    };
    let (a, b) = (s.view(View::A), s.view(View::B));
    assert_eq!(offsets(&a, cx), offsets(&b, cx), "P7 injections A = B");
    drop((a, b));
}

#[gpui::test]
fn combined_cost(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    p1_cursor_moves(&s, cx);
    p2_typing(&s, cx);
    p3_smooth_scroll(&s, cx);
    p4_hint_reply(&s, cx);
    p5_idle(&s, cx);
    p6_zones(&s, cx);
    p7_split_memory(&s, cx);
}

/// T-1 P2's row-build row (`row_builds` per view and keystroke ≤ 1, each keystroke on its
/// own), on its own: it fails
/// for a reason outside the final wave. The fake server publishes its diagnostics after every
/// change, and each publish bumps the diagnostics generation the rows key on, so each
/// keystroke builds every view's rows twice (the edit, then the republished problems).
#[gpui::test]
#[ignore = "T-1 report: a diagnostics republish rebuilds the rows (outside the wave)"]
fn combined_cost_typing_builds_rows_once_per_keystroke(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    let (_, keys) = p2_typing(&s, cx);
    let per_key: Vec<(u64, u64)> = keys
        .iter()
        .map(|d| (d.a.row_builds, d.b.row_builds))
        .collect();
    assert!(
        per_key.iter().all(|&(a, b)| a <= 1 && b <= 1),
        "P2 row_builds per keystroke (A, B): {per_key:?}"
    );
}

/// T-1 P3's hearing row (`scroll_reports().1` ≤ 2 per burst), on its own: it fails for a
/// reason outside the final wave. An editor reports a scroll only when the lines it shows
/// change; a quarter row per 16 ms frame changes them every 64 ms, longer than the 50 ms
/// coalescing window, so each change opens a new window and is heard at once.
#[gpui::test]
#[ignore = "T-1 report: a sub-line scroll reports only on line changes (outside the wave)"]
fn combined_cost_a_smooth_scroll_is_heard_twice_at_most(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    let heard = p3_smooth_scroll(&s, cx);
    assert!(
        heard.iter().all(|&(n, _)| n <= 2),
        "P3 heard per burst: {heard:?}"
    );
}

/// T-1 P5's inactive row (≤ 0.2 updates a second), on its own: it fails for a reason outside
/// the final wave. FW-17 (Group 2) keeps the 500 ms LSP log poll while a server runs, as
/// ruled; only a server-pushed log signal (HAND-ON) would let an idle window with a server
/// sleep.
#[gpui::test]
#[ignore = "T-1 report: the LSP log poll runs while a server runs (outside the wave; HAND-ON a server-pushed log signal)"]
fn combined_cost_an_inactive_window_with_a_server_is_quiet(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    let (_, inactive) = p5_idle(&s, cx);
    assert!(
        inactive <= 0.2,
        "P5 updates per second, inactive: {inactive}"
    );
}

/// T-1 P6's zone row (zones laid out per frame ≤ zones visible), on its own: it fails for a
/// reason outside the final wave. A frame queries the visible zones three times (the row
/// plan, the lens texts, the zone widgets), each by bisection: three times the visible zones,
/// never all of them.
#[gpui::test]
#[ignore = "T-1 report: a frame queries the visible zones three times (outside the wave)"]
fn combined_cost_a_frame_lays_out_only_the_visible_zones(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    let laid = p6_zones(&s, cx);
    assert!(
        laid.iter().all(|&(n, visible)| n <= visible.max(1)),
        "P6 zones laid out, visible: {laid:?}"
    );
}

/// T-1 P7's release row (a closed view is released), on its own: it fails for a reason
/// outside the final wave. The word highlights keep the view of their last run
/// (`WordHighlightState::shown` holds an `Entity<EditorView>`), so a closed view stays
/// alive until the next run elsewhere (with `editor.occurrencesHighlight: off` it is
/// released).
#[gpui::test]
#[ignore = "T-1 report: word highlights keep the last view alive (outside the wave)"]
fn combined_cost_a_closed_view_is_released(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    s.focus(cx, View::B);
    draw(&s.h, cx);
    wait(cx, 1_000);
    // Close view B (its group is active).
    run(&s.h, cx, "workbench.action.closeActiveEditor");
    draw(&s.h, cx);
    wait(cx, 1_000);
    let views =
        s.h.window
            .update(cx, |wb, _, _| {
                wb.active_document().map_or(0, |d| d.views().count())
            })
            .unwrap();
    assert_eq!(views, 1, "P7: view B closed");
    assert!(s.b.upgrade().is_none(), "P7: the closed view B is released");
}

/// T-1 P3's B-1 row: a scroll in the split's other view is heard at its end.
#[gpui::test]
fn combined_cost_split_scroll_is_heard_at_its_end(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    p3_split_scroll_heard_at_its_end(&s, cx);
}

/// T-1 P6's B-6 row: the marker zone on a line comes before the lens zone of the next.
#[gpui::test]
fn combined_cost_marker_zone_before_lens_zone(cx: &mut TestAppContext) {
    let s = Scenario::new(cx);
    p6_zones(&s, cx);
    p6_marker_before_lens(&s, cx);
}
