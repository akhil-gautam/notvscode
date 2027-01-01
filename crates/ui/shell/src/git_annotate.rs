//! Blame for a whole file, beside its text: who wrote each run of lines, when and why, with a
//! bar from warm (new) to cool (old). It scrolls with the editor, folds and wraps included,
//! and follows edits through the quick diff's changes, so git is not asked again for them.
//! Also the authors of each function, on a line above it.
use crate::{
    documents::DocId,
    git_blame::{Blame, Line},
    git_tab::draw::{avatar, full_date, now, one_line, tip},
    globals::ThemeExt,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    Context, Entity, Hsla, Render, ScrollWheelEvent, Subscription, WeakEntity, Window, canvas, div,
    prelude::*, px,
};
use nv_editor_view::EditorView;
use nv_scm::short_from_now;
use std::{collections::BTreeMap, sync::Arc};

const WIDTH: f32 = 300.;
const BAR: f32 = 3.;
/// The first action number of the authors' lines, far above those of a server's lenses.
pub(crate) const AUTHORS_ACTION: usize = 1 << 40;

/// Lines next to each other that one commit wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Run {
    first: u32,
    last: u32,
    line: Line,
}

fn runs(lines: &[(u32, Line)]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for &(row, line) in lines {
        match out.last_mut() {
            Some(r) if r.line == line => r.last = row,
            _ => out.push(Run {
                first: row,
                last: row,
                line,
            }),
        }
    }
    out
}

/// 0 for the file's oldest change, 1 for its newest.
fn heat(at: i64, oldest: i64, newest: i64) -> f32 {
    if newest <= oldest {
        return 1.;
    }
    ((at - oldest) as f64 / (newest - oldest) as f64).clamp(0., 1.) as f32
}

fn mix(cool: Hsla, warm: Hsla, at: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(cool), gpui::Rgba::from(warm));
    let m = |x: f32, y: f32| x + (y - x) * at;
    Hsla::from(gpui::Rgba {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
        a: 1.,
    })
}

pub struct BlameStrip {
    wb: WeakEntity<Workbench>,
    view: Entity<EditorView>,
    pub(crate) doc: DocId,
    /// What was drawn last: it stays while an edit's changes are worked out.
    shown: Option<(Arc<Blame>, Vec<Run>)>,
    /// The commit under the pointer: all its lines light up.
    hover: Option<usize>,
    _subscriptions: [Subscription; 3],
}

impl BlameStrip {
    fn new(
        wb: Entity<Workbench>,
        view: Entity<EditorView>,
        doc: DocId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = [
            cx.observe(&view, |_, _, cx| cx.notify()),
            // A commit moves HEAD, and the blame is of another commit then.
            cx.observe(&wb, |strip, wb, cx| {
                let doc = strip.doc;
                wb.update(cx, |wb, cx| wb.git_blame_want(doc, cx));
            }),
            cx.observe_global::<crate::git_photos::Photos>(|_, cx| cx.notify()),
        ];
        Self {
            wb: wb.downgrade(),
            view,
            doc,
            shown: None,
            hover: None,
            _subscriptions: subscriptions,
        }
    }

    /// Each run on screen: its first and last row, and its commit's subject.
    pub fn runs_for_test(&self) -> Vec<(u32, u32, String)> {
        let Some((blame, runs)) = &self.shown else {
            return Vec::new();
        };
        runs.iter()
            .map(|r| {
                let what = match r.line {
                    Line::Committed(i) => blame.hunks[i].summary.clone(),
                    _ => "not committed".into(),
                };
                (r.first, r.last, what)
            })
            .collect()
    }

    fn open(&self, hash: String, window: &mut Window, cx: &mut Context<Self>) {
        let wb = self.wb.clone();
        window.defer(cx, move |window, cx| {
            wb.update(cx, |wb, cx| wb.git_show_commit(hash, window, cx))
                .ok();
        });
    }
}

impl Render for BlameStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.view.read(cx);
        let editor = view.editor();
        let (scroll, _) = view.scroll_position();
        let (font, height) = view.effective_font(cx);
        let line = f32::from(height);
        let rows = view.visible_ranges();
        let version = editor.version();
        let tops: BTreeMap<u32, (f32, f32)> = rows
            .iter()
            .cloned()
            .flatten()
            .map(|r| {
                (
                    r,
                    (editor.line_top(r) - scroll, editor.line_bottom(r) - scroll),
                )
            })
            .collect();
        if let Some(wb) = self.wb.upgrade()
            && let Some((blame, lines)) =
                wb.read(cx)
                    .git_blame_rows(self.doc, version, rows.into_iter().flatten())
        {
            let another = !matches!(&self.shown, Some((b, _)) if Arc::ptr_eq(b, &blame));
            if another && !blame.hunks.is_empty() {
                let people = blame.hunks.iter().map(|h| nv_scm::photos::Want {
                    email: h.author_email.clone(),
                    commit: Some(h.hash.clone()),
                });
                let (people, wb) = (people.collect(), self.wb.clone());
                window.defer(cx, move |window, cx| {
                    wb.update(cx, |wb, cx| wb.git_photos_want(people, window, cx))
                        .ok();
                });
            }
            self.shown = Some((blame, runs(&lines)));
        }
        let t = cx.theme();
        let (fg, dim) = (
            color(t, "editor.foreground"),
            color(t, "descriptionForeground"),
        );
        let (cool, warm) = (color(t, "charts.blue"), color(t, "charts.orange"));
        let (border, hover) = (color(t, "panel.border"), color(t, "list.hoverBackground"));
        let now = now();
        let small = f32::from(font) * 0.88;
        let mut children = Vec::new();
        let none = self.shown.as_ref().is_some_and(|(b, _)| b.hunks.is_empty());
        if let Some((blame, runs)) = self.shown.as_ref().filter(|_| !none) {
            let times = || blame.hunks.iter().map(|h| h.author_time);
            let (oldest, newest) = (times().min().unwrap_or(0), times().max().unwrap_or(0));
            for run in runs {
                // Rows that scrolled away since the blame was read are not drawn.
                let Some((_, (top, _))) = tops.range(run.first..=run.last).next() else {
                    continue;
                };
                let Some((_, (_, bottom))) = tops.range(run.first..=run.last).next_back() else {
                    continue;
                };
                let (top, bottom) = (top * line, bottom * line);
                let id = ("git-run", run.first as usize);
                let first = run.first;
                let block = div()
                    .id(id)
                    .debug_selector(move || format!("git-run-{first}"))
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .right_0()
                    .h(px(bottom - top))
                    .border_t_1()
                    .border_color(border.opacity(0.6))
                    .text_size(px(small));
                let bar = |c: Hsla| {
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(px(BAR))
                        .bg(c)
                };
                // The words stay in sight while the run's first lines are scrolled away.
                let words = div()
                    .absolute()
                    .top(px((-top).max(0.).min((bottom - top - line).max(0.))))
                    .left_0()
                    .right(px(BAR + 6.))
                    .h(px(line))
                    .pl(px(10.))
                    .gap(px(7.))
                    .flex()
                    .items_center();
                let element = match run.line {
                    Line::Committed(ix) => {
                        let Some(h) = blame.hunks.get(ix) else {
                            continue;
                        };
                        let c = mix(cool, warm, heat(h.author_time, oldest, newest));
                        let hash = h.hash.clone();
                        let lit = self.hover == Some(ix);
                        let about = format!(
                            "{}\n\n{}, {}\n\n{} · Click to see the commit",
                            h.summary,
                            h.author_name,
                            full_date(h.author_time),
                            h.hash.get(..7).unwrap_or(&h.hash)
                        );
                        tip(
                            block
                                .cursor_pointer()
                                .when(lit, |d| d.bg(hover))
                                .on_hover(cx.listener(move |strip, over: &bool, _, cx| {
                                    if *over {
                                        strip.hover = Some(ix);
                                    } else if strip.hover == Some(ix) {
                                        strip.hover = None;
                                    }
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |strip, _, window, cx| {
                                    strip.open(hash.clone(), window, cx)
                                }))
                                .child(bar(c))
                                .child(
                                    words
                                        .child(avatar(
                                            &h.author_name,
                                            &h.author_email,
                                            (line * 0.78).min(18.),
                                            cx,
                                        ))
                                        .child(
                                            one_line()
                                                .flex_1()
                                                .text_color(fg)
                                                .child(h.summary.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_color(dim)
                                                .child(short_from_now(h.author_time, now)),
                                        ),
                                ),
                            about,
                        )
                    }
                    _ => block.child(bar(warm.opacity(0.35))).child(words.child(
                        div().italic().text_color(dim).child(match run.line {
                            Line::Staged => "Staged, not committed",
                            _ => "Not committed yet",
                        }),
                    )),
                };
                children.push(element);
            }
        }
        // The editor may move to a line while it is laid out, after this was drawn from.
        let (of, strip) = (self.view.clone(), cx.entity().downgrade());
        let check = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                if of.read(cx).scroll_position().0 != scroll {
                    let strip = strip.clone();
                    window.on_next_frame(move |_, cx| {
                        strip.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
        )
        .absolute()
        .size_0();
        div()
            .id("git-blame-strip")
            .debug_selector(|| "git-blame-strip".into())
            .flex_none()
            .relative()
            .w(px(WIDTH))
            .h_full()
            .overflow_hidden()
            .bg(color(t, "editorGutter.background"))
            .on_scroll_wheel(cx.listener(move |strip, ev: &ScrollWheelEvent, _, cx| {
                let by = f32::from(ev.delta.pixel_delta(height).y) / line;
                strip.view.update(cx, |v, cx| {
                    let (row, x) = v.scroll_position();
                    v.set_scroll_position((row - by, x), cx);
                });
            }))
            .children(children)
            .when(none, |d| {
                d.child(
                    div()
                        .p(px(10.))
                        .text_size(px(small))
                        .text_color(dim)
                        .child("No commit has this file yet."),
                )
            })
            .child(check)
    }
}

/// The authors shown above the functions of a document.
#[derive(Default)]
pub(crate) struct Authors {
    version: u64,
    blame: Option<Arc<Blame>>,
    pub(crate) lines: BTreeMap<u32, String>,
}

/// `Maya Chen and 2 others, 3 months ago`.
fn authors_line(blame: &Blame, lines: &[(u32, Line)], now: i64) -> Option<String> {
    let mut count: Vec<(&str, usize)> = Vec::new();
    let mut newest = None;
    for (_, line) in lines {
        let Line::Committed(ix) = line else { continue };
        let h = blame.hunks.get(*ix)?;
        newest = newest.max(Some(h.author_time));
        match count.iter_mut().find(|(n, _)| *n == h.author_name) {
            Some((_, n)) => *n += 1,
            None => count.push((&h.author_name, 1)),
        }
    }
    count.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let (main, _) = count.first()?;
    let who = match count.len() {
        1 => main.to_string(),
        2 => format!("{main} and {}", count[1].0),
        n => format!("{main} and {} others", n - 1),
    };
    Some(format!("{who}, {}", nv_scm::from_now(newest?, now)))
}

impl Workbench {
    /// `notvscode.git.toggleFileBlame`: the blame beside the active editor.
    pub fn git_toggle_file_blame(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self
            .active_document()
            .filter(|d| d.path.is_some() && d.diff.is_none() && d.pane.is_none())
        else {
            return;
        };
        let (id, view) = (doc.id, doc.cursor_view().clone());
        let key = view.entity_id();
        if self.git_line_key(id).is_none() && !self.git_blame.strips.contains_key(&key) {
            self.notify_info("This file is not in a Git repository with commits.", cx);
            return;
        }
        if self.git_blame.strips.remove(&key).is_none() {
            let wb = cx.entity();
            let strip = cx.new(|cx| BlameStrip::new(wb, view, id, cx));
            self.git_blame.strips.insert(key, strip);
            self.git_blame_want(id, cx);
        }
        // Those of closed editors go with it.
        let live: Vec<_> = self
            .documents
            .iter()
            .flat_map(|d| d.views().map(|(_, v)| v.entity_id()).collect::<Vec<_>>())
            .collect();
        self.git_blame.strips.retain(|k, _| live.contains(k));
        cx.notify();
    }

    /// The blame beside the active editor, when it shows.
    pub fn git_file_blame(&self) -> Option<Entity<BlameStrip>> {
        let view = self.active_document()?.cursor_view().entity_id();
        self.git_blame.strips.get(&view).cloned()
    }

    pub(crate) fn git_show_commit(
        &mut self,
        hash: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_git_tab(window, cx, move |tab, window, cx| {
            tab.go_to(&hash, window, cx)
        });
    }

    // ---- authors above functions -------------------------------------------------------------

    pub(crate) fn git_toggle_authors(&mut self, cx: &mut Context<Self>) {
        let on = !crate::folder::storage(cx).is_some_and(|s| s.git_authors);
        crate::folder::update_storage(cx, |s| s.git_authors = on);
        let had: Vec<DocId> = self.git_authors.drain().map(|(id, _)| id).collect();
        for id in had {
            self.code_lens_redraw(id, cx);
        }
        self.git_authors_sync(cx);
        cx.notify();
    }

    /// The authors of the active document's functions, when the text, the blame or HEAD is
    /// another than they were worked out for.
    pub(crate) fn git_authors_sync(&mut self, cx: &mut Context<Self>) {
        if !crate::folder::storage(cx).is_some_and(|s| s.git_authors) {
            return;
        }
        let Some((id, view)) = self
            .active_document()
            .filter(|d| d.path.is_some() && d.diff.is_none() && d.pane.is_none())
            .map(|d| (d.id, d.primary_view().clone()))
        else {
            return;
        };
        self.git_blame_want(id, cx);
        let Some(blame) = self.git_blame_of(id) else {
            return;
        };
        let (version, total, parsed) = {
            let editor = view.read(cx).editor();
            // A parse of the same text that finished later has other functions.
            let parsed = editor
                .last_document_symbols()
                .is_some_and(|(_, fresh)| fresh);
            (editor.version(), editor.rope().len_lines() as u32, parsed)
        };
        // This runs on every move of the cursor.
        let same = |a: &Authors| {
            a.version == version && a.blame.as_ref().is_some_and(|b| Arc::ptr_eq(b, &blame))
        };
        if parsed && self.git_authors.get(&id).is_some_and(same) {
            return;
        }
        // While the changes of an edit are worked out the lines stay as they are.
        let Some((_, lines)) = self.git_blame_rows(id, version, 0..total) else {
            return;
        };
        let ranges = view.update(cx, |v, cx| {
            use nv_syntax::SymbolKind::*;
            v.update_editor(cx, |editor| {
                // A big file's outline comes later, with `EditorEvent::SyntaxParsed`.
                if !editor.refresh_document_symbols() {
                    return None;
                }
                let mut out = Vec::new();
                let (symbols, _) = editor.last_document_symbols()?;
                let mut stack: Vec<&nv_syntax::Symbol> = symbols.iter().collect();
                while let Some(s) = stack.pop() {
                    if matches!(
                        s.kind,
                        Function | Method | Constructor | Class | Struct | Enum | Interface
                    ) {
                        out.push(s.range.clone());
                    }
                    stack.extend(&s.children);
                }
                let rope = editor.rope();
                let rows = out.into_iter().map(|r| {
                    (
                        rope.byte_to_line(r.start) as u32,
                        rope.byte_to_line(r.end) as u32,
                    )
                });
                Some(rows.collect::<Vec<_>>())
            })
        });
        let Some(ranges) = ranges else { return };
        let now = now();
        let mut out = BTreeMap::new();
        for (first, last) in ranges {
            let from = lines.partition_point(|(r, _)| *r < first);
            let to = lines.partition_point(|(r, _)| *r <= last);
            if let Some(text) = authors_line(&blame, &lines[from..to], now) {
                out.entry(first).or_insert(text);
            }
        }
        self.git_authors.insert(
            id,
            Authors {
                version,
                blame: Some(blame),
                lines: out,
            },
        );
        self.code_lens_redraw(id, cx);
    }

    /// A click on the authors of the function at `line`: the history of its lines.
    pub(crate) fn git_authors_click(
        &mut self,
        id: DocId,
        line: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.scm.repository().map(|r| r.root().to_path_buf()) else {
            return;
        };
        let Some((path, view)) = self
            .doc(id)
            .and_then(|d| Some((d.path.clone()?, d.primary_view().clone())))
        else {
            return;
        };
        let Ok(path) = path.strip_prefix(root).map(std::path::PathBuf::from) else {
            return;
        };
        let end = view.update(cx, |v, cx| {
            v.update_editor(cx, |editor| {
                let mut stack: Vec<nv_syntax::Symbol> = editor.document_symbols().to_vec();
                let rope = editor.rope();
                let mut end = line;
                while let Some(s) = stack.pop() {
                    if rope.byte_to_line(s.range.start) as u32 == line {
                        end = end.max(rope.byte_to_line(s.range.end) as u32);
                    }
                    stack.extend(s.children);
                }
                end
            })
        });
        self.with_git_tab(window, cx, move |tab, window, cx| {
            tab.show_file(Some((path, Some(line + 1..=end + 1))), window, cx)
        });
    }

    /// What the authors' lines say, by row. For tests.
    #[doc(hidden)]
    pub fn git_authors_for_test(&self, id: DocId) -> Vec<(u32, String)> {
        let lines = self.git_authors.get(&id).map(|a| a.lines.clone());
        lines.unwrap_or_default().into_iter().collect()
    }
}

pub(crate) fn register_annotate_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    let git = Some("Git");
    register(
        reg,
        "notvscode.git.toggleFileBlame",
        "Toggle File Blame",
        git,
        |wb, _, cx| wb.git_toggle_file_blame(cx),
    );
    register(
        reg,
        "notvscode.git.toggleAuthors",
        "Toggle Authors Above Functions",
        git,
        |wb, _, cx| wb.git_toggle_authors(cx),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_one_commit_are_one_run() {
        let c = Line::Committed;
        let lines = [
            (0, c(1)),
            (1, c(1)),
            (2, Line::NotCommitted),
            (3, c(1)),
            (7, c(1)),
        ];
        let got: Vec<_> = runs(&lines).iter().map(|r| (r.first, r.last)).collect();
        assert_eq!(got, [(0, 1), (2, 2), (3, 7)], "a fold is no gap");
    }

    #[test]
    fn heat_runs_from_the_oldest_to_the_newest() {
        assert_eq!(heat(10, 10, 20), 0.);
        assert_eq!(heat(20, 10, 20), 1.);
        assert_eq!(heat(15, 10, 20), 0.5);
        assert_eq!(heat(5, 5, 5), 1., "one commit is as new as it gets");
    }
}
