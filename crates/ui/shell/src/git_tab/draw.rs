//! How the Git tab looks.
use super::{
    Act, AiState, Detail, GitTab, Pick, Section, SideRow, best_label, pick_of, short, strings,
};
use crate::{code_actions::ReasonTip, globals::ThemeExt, theme_ext::color};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight, Hsla, KeyDownEvent, MouseButton,
    PathBuilder, Pixels, Render, SharedString, Stateful, TextAlign, Window, canvas, div, hsla, img,
    point, prelude::*, px, relative, uniform_list,
};
use nv_icons::{Icon, icon};
use nv_scm::{
    from_now,
    graph::{GraphRow, Label, LabelKind, Scope},
    inspect::{ChangedFile, FileStatus},
    rewrite::{Action, Step},
};
use nv_widgets::TextInputStyle;
use std::ops::Range;

pub(super) mod metrics {
    pub const TOOLBAR: f32 = 44.;
    pub const ROW: f32 = 28.;
    pub const SIDE_ROW: f32 = 26.;
    pub const FILE_ROW: f32 = 26.;
    pub const LANE: f32 = 14.;
    pub const LANE_LEFT: f32 = 16.;
    /// More lanes than these are cut off, so that the messages stay in sight.
    pub const MAX_LANES: u16 = 14;
    pub const LINE: f32 = 2.;
    pub const DOT: f32 = 4.5;
    pub const SIDEBAR: f32 = 236.;
    pub const DETAILS: f32 = 372.;
    /// Below these widths the details go under the graph, and the sidebar goes.
    pub const WIDE: f32 = 1060.;
    pub const MEDIUM: f32 = 720.;
    pub const AUTHOR: f32 = 150.;
    pub const DATE: f32 = 110.;
    pub const HASH: f32 = 70.;
}
use metrics as m;

pub(super) fn input_style(cx: &App) -> TextInputStyle {
    let t = cx.theme();
    TextInputStyle {
        background: gpui::transparent_black(),
        foreground: color(t, "input.foreground"),
        placeholder: color(t, "input.placeholderForeground"),
        selection: color(t, "editor.selectionBackground"),
        cursor: color(t, "editorCursor.foreground"),
    }
}

/// The colors the tab draws with, looked up once a frame.
#[derive(Clone)]
struct Look {
    bg: Hsla,
    side: Hsla,
    fg: Hsla,
    dim: Hsla,
    line: Hsla,
    hover: Hsla,
    active: Hsla,
    active_fg: Hsla,
    idle: Hsla,
    accent: Hsla,
    button: Hsla,
    button_fg: Hsla,
    input: Hsla,
    input_line: Hsla,
    error: Hsla,
    warning: Hsla,
    added: Hsla,
    removed: Hsla,
    changed: Hsla,
    lanes: [Hsla; 8],
}

impl Look {
    fn of(cx: &App) -> Look {
        let t = cx.theme();
        let c = |key| color(t, key);
        Look {
            bg: c("editor.background"),
            side: c("sideBar.background"),
            fg: c("editor.foreground"),
            dim: c("descriptionForeground"),
            line: c("panel.border"),
            hover: c("list.hoverBackground"),
            active: c("list.activeSelectionBackground"),
            active_fg: c("list.activeSelectionForeground"),
            idle: c("list.inactiveSelectionBackground"),
            accent: c("textLink.foreground"),
            button: c("button.background"),
            button_fg: c("button.foreground"),
            input: c("input.background"),
            input_line: c("input.border"),
            error: c("errorForeground"),
            warning: c("editorWarning.foreground"),
            added: c("gitDecoration.addedResourceForeground"),
            removed: c("gitDecoration.deletedResourceForeground"),
            changed: c("gitDecoration.modifiedResourceForeground"),
            lanes: [
                c("charts.blue"),
                c("charts.orange"),
                c("charts.green"),
                c("charts.purple"),
                c("charts.red"),
                c("scmGraph.foreground4"),
                c("scmGraph.foreground2"),
                c("charts.yellow"),
            ],
        }
    }

    fn lane(&self, color: u16) -> Hsla {
        self.lanes[color as usize % self.lanes.len()]
    }

    fn status(&self, s: FileStatus) -> Hsla {
        match s {
            FileStatus::Added | FileStatus::Copied => self.added,
            FileStatus::Deleted => self.removed,
            FileStatus::Renamed => self.accent,
            FileStatus::Modified | FileStatus::TypeChanged => self.changed,
        }
    }
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `Fri, 1 Jan 2027, 14:05`, in the Mac's time zone.
pub(crate) fn full_date(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0).map_or_else(String::new, |d| {
        d.with_timezone(&chrono::Local)
            .format("%a, %-d %b %Y, %H:%M")
            .to_string()
    })
}

/// The numbers of `#12` in a message, each once.
fn issue_numbers(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        if c == '#' && !before.is_alphanumeric() && before != '&' {
            let rest = &text[at + 1..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let after = rest[digits..].chars().next();
            let n = &rest[..digits];
            if (1..=9).contains(&digits)
                && !after.is_some_and(char::is_alphanumeric)
                && !out.iter().any(|o| o == n)
            {
                out.push(n.to_string());
            }
        }
        before = c;
    }
    out
}

/// The first letters of a name's first and last words.
fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|w| w.chars().next());
    let first = words.next();
    first
        .into_iter()
        .chain(words.next_back())
        .flat_map(char::to_uppercase)
        .take(2)
        .collect()
}

/// A person's color, always the same one.
fn person_color(email: &str) -> Hsla {
    let hash = email.to_lowercase().bytes().fold(2166136261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16777619)
    });
    hsla((hash % 360) as f32 / 360., 0.45, 0.42, 1.)
}

/// Somebody's photo, over the initials that show until it is there, or for good.
pub(crate) fn avatar(name: &str, email: &str, size: f32, cx: &App) -> Div {
    let photo = crate::git_photos::photo_of(email, cx);
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .bg(person_color(email))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.42))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(initials(name))
        .children(photo.map(|photo| {
            img(photo)
                .absolute()
                .top_0()
                .left_0()
                .size(px(size))
                .rounded_full()
        }))
}

pub(crate) fn one_line() -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

pub(crate) fn tip<E: gpui::StatefulInteractiveElement>(e: E, text: impl Into<String>) -> E {
    let text = text.into();
    e.tooltip(move |_, cx| cx.new(|_| ReasonTip(text.clone())).into())
}

/// The lines and the dot of a commit's row.
fn paint_row(row: &GraphRow, kind: Dot, look: &Look, bounds: Bounds<Pixels>, window: &mut Window) {
    let x = |lane: u16| bounds.left() + px(m::LANE_LEFT + f32::from(lane) * m::LANE);
    let (top, bottom) = (bounds.top(), bounds.bottom());
    let mid = top + bounds.size.height / 2.;
    let mut line =
        |color: Hsla, dashed: bool, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>| {
            let mut b = PathBuilder::stroke(px(m::LINE));
            if dashed {
                b = b.dash_array(&[px(3.), px(3.)]);
            }
            b.move_to(from);
            if from.x == to.x {
                b.line_to(to);
            } else {
                // It leaves and arrives straight, so rows join without a corner.
                let half = (to.y - from.y) / 2.;
                b.cubic_bezier_to(to, point(from.x, from.y + half), point(to.x, to.y - half));
            }
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        };
    let here = point(x(row.lane), mid);
    for s in &row.pass {
        line(
            look.lane(s.color),
            false,
            point(x(s.lane), top),
            point(x(s.lane), bottom),
        );
    }
    for s in &row.from {
        line(look.lane(s.color), false, point(x(s.lane), top), here);
    }
    for s in &row.to {
        line(
            look.lane(s.color),
            kind == Dot::Working,
            here,
            point(x(s.lane), bottom),
        );
    }
    let color = look.lane(row.color);
    let mut dot = |radius: f32, fill: Hsla, ring: Hsla, width: f32| {
        let r = px(radius);
        window.paint_quad(gpui::quad(
            Bounds::from_corners(point(here.x - r, here.y - r), point(here.x + r, here.y + r)),
            r,
            fill,
            px(width),
            ring,
            gpui::BorderStyle::default(),
        ));
    };
    match kind {
        Dot::Commit => dot(m::DOT, color, color, 0.),
        Dot::Merge => dot(m::DOT - 0.5, look.bg, color, 2.),
        Dot::Working => dot(m::DOT + 0.5, look.bg, color, 2.),
        Dot::Head => {
            dot(m::DOT + 2.5, look.bg, color, 2.);
            dot(m::DOT - 1.5, color, color, 0.);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dot {
    Commit,
    Merge,
    Working,
    Head,
}

/// It shrinks, down to its icon, when its row is short of room: long names first, and the
/// current branch and short names only when that is not enough.
fn label_pill(label: &Label, look: &Look, lane: Hsla) -> Div {
    let (glyph, tint) = match label.kind {
        LabelKind::Current => (Icon::Check, lane),
        LabelKind::DetachedHead => (Icon::GitCommit, look.warning),
        LabelKind::Local => (Icon::GitBranch, lane),
        LabelKind::Remote => (Icon::Cloud, lane),
        LabelKind::Tag => (Icon::Tag, look.changed),
    };
    let current = label.kind == LabelKind::Current;
    let last = current || label.name.chars().count() <= 10;
    div()
        .flex_shrink(if last { 1. } else { 1e5 })
        .min_w(px(25.))
        .max_w(px(190.))
        .overflow_hidden()
        .h(px(18.))
        .px(px(6.))
        .gap(px(4.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .border_1()
        .border_color(tint.opacity(if current { 0.9 } else { 0.45 }))
        .bg(tint.opacity(if current { 0.28 } else { 0.12 }))
        .text_size(px(11.))
        .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
        .child(div().flex_none().child(icon(glyph, px(11.), tint)))
        .child(one_line().child(label.name.clone()))
}

/// `+12 −3`.
fn counts(lines: Option<(u32, u32)>, look: &Look) -> Div {
    let row = div().flex_none().flex().gap(px(6.)).text_size(px(11.));
    match lines {
        None => row.text_color(look.dim).child("binary"),
        Some((a, r)) => row
            .when(a > 0, |d| {
                d.child(div().text_color(look.added).child(format!("+{a}")))
            })
            .when(r > 0, |d| {
                d.child(div().text_color(look.removed).child(format!("−{r}")))
            }),
    }
}

/// Five squares, green for the lines that came and red for those that went.
fn change_bar(added: u32, removed: u32, look: &Look) -> Div {
    let total = added + removed;
    let green = if total == 0 {
        0
    } else {
        ((f64::from(added) / f64::from(total)) * 5.).round() as u32
    };
    div()
        .flex()
        .flex_none()
        .gap(px(2.))
        .children((0..5).map(|i| {
            div().size(px(7.)).rounded(px(1.5)).bg(match i {
                _ if total == 0 => look.dim.opacity(0.4),
                i if i < green => look.added,
                _ => look.removed,
            })
        }))
}

impl GitTab {
    // ---- parts -------------------------------------------------------------------------------

    /// A button of the toolbar, with a name when `label` is not empty.
    fn tool(
        &self,
        id: &'static str,
        glyph: Icon,
        label: impl Into<SharedString>,
        tooltip: &str,
        look: &Look,
    ) -> Stateful<Div> {
        let label = label.into();
        let hover = look.hover;
        tip(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .child(icon(glyph, px(16.), look.fg))
                .when(!label.is_empty(), |d| d.child(label)),
            tooltip,
        )
    }

    fn primary(&self, id: &'static str, label: &str, on: bool, look: &Look) -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_none()
            .h(px(28.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(look.button)
            .text_color(look.button_fg)
            .map(|d| match on {
                true => d.cursor_pointer().hover(|d| d.opacity(0.9)),
                false => d.opacity(0.45),
            })
            .child(label.to_string())
    }

    fn render_toolbar(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let head = self.head_name();
        let branch = self.refs.branches.iter().find(|b| b.current);
        let (ahead, behind) = branch.map_or((0, 0), |b| (b.ahead, b.behind));
        let count = |n: u32| match n {
            0 => String::new(),
            n => format!(" {n}"),
        };
        let run = |command: &'static str| {
            cx.listener(move |tab: &mut GitTab, _: &ClickEvent, window, cx| {
                tab.act(Act::Run(command), window, cx)
            })
        };
        let name = self
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let wide = self.width.get() >= m::MEDIUM;
        let text = |s: &str| if wide { s.to_string() } else { String::new() };
        let detached = self.refs.head.as_ref().filter(|h| h.branch.is_none());
        let on = detached.map_or(head, |h| format!("{} (no branch)", short(&h.commit)));
        div()
            .flex_none()
            .h(px(m::TOOLBAR))
            .px(px(12.))
            .gap(px(4.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(look.line)
            .child(
                one_line()
                    .mr(px(4.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.unwrap_or_default()),
            )
            .child(
                tip(
                    div()
                        .id("git-branch")
                        .debug_selector(|| "git-branch".into())
                        .max_w(px(260.))
                        .h(px(26.))
                        .px(px(10.))
                        .gap(px(6.))
                        .flex()
                        .items_center()
                        .rounded(px(13.))
                        .bg(look.lanes[0].opacity(0.16))
                        .cursor_pointer()
                        .hover(|d| d.bg(look.lanes[0].opacity(0.26)))
                        .child(icon(Icon::GitBranch, px(14.), look.lanes[0]))
                        .child(one_line().font_weight(FontWeight::MEDIUM).child(on))
                        .child(icon(Icon::ChevronDown, px(12.), look.dim)),
                    "Check out a branch or tag",
                )
                .on_click(run("git.checkout")),
            )
            .child(
                self.tool(
                    "git-fetch",
                    Icon::Sync,
                    text("Fetch"),
                    "Fetch from the remote",
                    look,
                )
                .on_click(run("git.fetch")),
            )
            .child(
                self.tool(
                    "git-pull",
                    Icon::ArrowDown,
                    format!("{}{}", text("Pull"), count(behind)),
                    &format!("Pull {behind} commits"),
                    look,
                )
                .on_click(run("git.pull")),
            )
            .child(
                self.tool(
                    "git-push",
                    Icon::ArrowUp,
                    format!("{}{}", text("Push"), count(ahead)),
                    &format!("Push {ahead} commits"),
                    look,
                )
                .on_click(run("git.push")),
            )
            .child(
                self.tool(
                    "git-new-branch",
                    Icon::Add,
                    text("Branch"),
                    "New branch from here",
                    look,
                )
                .on_click(cx.listener(|tab, _, window, cx| {
                    let at = tab.head_name();
                    tab.act(Act::NewBranch(at), window, cx)
                })),
            )
            .child(
                self.tool(
                    "git-stash",
                    Icon::SaveAll,
                    text("Stash"),
                    "Stash the changes",
                    look,
                )
                .on_click(run("git.stash")),
            )
            .child(div().flex_1())
            .children(self.busy.as_ref().map(|b| {
                one_line()
                    .text_color(look.dim)
                    .debug_selector(|| "git-busy".into())
                    .child(format!("{b}…"))
            }))
            .children(self.undo.as_ref().map(|u| {
                let words = format!("Undo {}", u.label);
                let about = format!("Put the branch back at {}", short(&u.point.commit));
                self.tool("git-undo", Icon::Discard, words, &about, look)
                    .border_1()
                    .border_color(look.line)
                    .on_click(cx.listener(|tab, _, window, cx| tab.undo(window, cx)))
            }))
            .child(
                self.tool("git-refresh", Icon::Refresh, "", "Refresh", look)
                    .on_click(cx.listener(|tab, _, window, cx| {
                        tab.reload(true, window, cx);
                        tab.act(Act::Run("git.refresh"), window, cx);
                    })),
            )
    }

    /// The question or the trouble at the top: a name to type, an operation that stopped at a
    /// conflict, an error.
    fn render_bars(&self, look: &Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let bar = |tint: Hsla| {
            div()
                .flex_none()
                .min_h(px(40.))
                .px(px(12.))
                .py(px(6.))
                .gap(px(10.))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(look.line)
                .bg(tint.opacity(0.12))
        };
        if let Some(ask) = &self.ask {
            out.push(
                bar(look.accent)
                    .child(one_line().flex_none().child(ask.title.clone()))
                    .child(
                        self.field(look)
                            .flex_1()
                            .max_w(px(520.))
                            .debug_selector(|| "git-answer".into())
                            .child(self.answer.clone()),
                    )
                    .child(
                        self.primary("git-answer-ok", ask.button, true, look)
                            .on_click(cx.listener(|tab, _, window, cx| tab.answer(window, cx))),
                    )
                    .child(
                        self.tool(
                            "git-answer-cancel",
                            Icon::Close,
                            "",
                            "Cancel (Escape)",
                            look,
                        )
                        .on_click(cx.listener(|tab, _, window, cx| tab.cancel(window, cx))),
                    )
                    .into_any_element(),
            );
        }
        let state = self.wb.upgrade().and_then(|wb| {
            let wb = wb.read(cx);
            let s = wb.scm.state()?;
            Some((
                s.rebase_in_progress,
                s.merge_in_progress,
                s.cherry_pick_in_progress,
            ))
        });
        let stopped = match state {
            Some((true, _, _)) => Some(("A rebase", "git.rebaseAbort", true)),
            Some((_, true, _)) => Some(("A merge", "git.mergeAbort", false)),
            Some((_, _, true)) => Some(("A cherry-pick", "git.cherryPickAbort", false)),
            _ => None,
        };
        if let Some((what, abort, goes_on)) = stopped {
            let next = if goes_on { "continue" } else { "commit" };
            out.push(
                bar(look.warning)
                    .debug_selector(|| "git-stopped".into())
                    .child(icon(Icon::Warning, px(16.), look.warning))
                    .child(div().flex_1().child(format!(
                        "{what} is waiting. Resolve the conflicts, stage the files, then {next}."
                    )))
                    .child(
                        self.tool(
                            "git-resolve",
                            Icon::SourceControl,
                            "Show Conflicts",
                            "",
                            look,
                        )
                        .on_click(cx.listener(|tab, _, window, cx| {
                            tab.act(Act::Run("workbench.view.scm"), window, cx)
                        })),
                    )
                    .when(goes_on, |d| {
                        d.child(
                            self.primary("git-continue", "Continue", true, look)
                                .on_click(cx.listener(|tab, _, window, cx| {
                                    tab.operate(
                                        "Continuing".into(),
                                        None,
                                        |r| r.rebase_continue().map(|_| None),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    })
                    .child(
                        self.tool(
                            "git-abort",
                            Icon::Close,
                            "Abort",
                            "Go back to before it",
                            look,
                        )
                        .on_click(cx.listener(
                            move |tab, _, window, cx| tab.act(Act::Run(abort), window, cx),
                        )),
                    )
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.error {
            out.push(
                bar(look.error)
                    .debug_selector(|| "git-error".into())
                    .child(icon(Icon::Error, px(16.), look.error))
                    .child(div().flex_1().min_w_0().child(error.clone()))
                    .child(
                        self.tool("git-error-close", Icon::Close, "", "Dismiss", look)
                            .on_click(cx.listener(|tab, _, _, cx| {
                                tab.error = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn field(&self, look: &Look) -> Div {
        div()
            .min_w_0()
            .h(px(28.))
            .px(px(8.))
            .gap(px(6.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(look.input_line)
            .bg(look.input)
    }

    // ---- sidebar -----------------------------------------------------------------------------

    fn render_sidebar(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let count = self.side.len();
        let paint = look.clone();
        div()
            .flex_none()
            .w(px(m::SIDEBAR))
            .h_full()
            .flex()
            .flex_col()
            .bg(look.side)
            .border_r_1()
            .border_color(look.line)
            .child(
                div().flex_none().p(px(8.)).child(
                    self.field(look)
                        .child(icon(Icon::Filter, px(14.), look.dim))
                        .child(div().flex_1().min_w_0().child(self.filter.clone())),
                ),
            )
            .child(
                uniform_list(
                    "git-side",
                    count,
                    cx.processor(move |tab: &mut GitTab, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| tab.render_side_row(ix, &paint, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.side_scroll)
                .flex_1(),
            )
    }

    fn render_side_row(
        &self,
        ix: usize,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let row = *self.side.get(ix)?;
        let refs = &self.refs;
        let hover = look.hover;
        let base = div()
            .id(("git-side", ix))
            .debug_selector(move || format!("git-side-{ix}"))
            .w_full()
            .h(px(m::SIDE_ROW))
            .pr(px(10.))
            .gap(px(6.))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .on_click(cx.listener(move |tab, ev: &ClickEvent, window, cx| {
                tab.click_side(ix, ev.click_count() >= 2, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |tab, ev: &gpui::MouseDownEvent, window, cx| {
                    tab.side_menu(ix, ev.position, window, cx)
                }),
            );
        let small = |text: String| {
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(look.dim)
                .child(text)
        };
        let entry = |lead: AnyElement, name: String| {
            base.pl(px(26.))
                .child(lead)
                .child(one_line().flex_1().child(name))
        };
        let glyph = |glyph: Icon, tint: Hsla| icon(glyph, px(14.), tint).into_any_element();
        Some(match row {
            SideRow::Header(section, n) => {
                let closed = self.closed.contains(&section);
                let glyph = if closed {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                let count = match (section, &self.people) {
                    (Section::People, None) => String::new(),
                    _ => n.to_string(),
                };
                div()
                    .id(("git-side", ix))
                    .debug_selector(move || format!("git-side-{ix}"))
                    .w_full()
                    .h(px(m::SIDE_ROW))
                    .pl(px(8.))
                    .pr(px(10.))
                    .gap(px(4.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.dim)
                    .hover(move |d| d.bg(hover))
                    .on_click(
                        cx.listener(move |tab, _, window, cx| {
                            tab.click_side(ix, false, window, cx)
                        }),
                    )
                    .child(icon(glyph, px(14.), look.dim))
                    .child(div().flex_1().child(section.title()))
                    .child(count)
            }
            SideRow::Branch(i) => {
                let b = refs.branches.get(i)?;
                let which = match (b.current, b.remote) {
                    (true, _) => Icon::Check,
                    (_, true) => Icon::Cloud,
                    _ => Icon::GitBranch,
                };
                let tint = if b.current { look.lanes[0] } else { look.dim };
                let mut track = String::new();
                if b.ahead > 0 {
                    track.push_str(&format!("↑{}", b.ahead));
                }
                if b.behind > 0 {
                    track.push_str(&format!(" ↓{}", b.behind));
                }
                if b.gone {
                    track.push_str("gone");
                }
                let about = format!(
                    "{}\n\n{}, {}{}",
                    b.subject,
                    b.author,
                    from_now(b.date, now()),
                    match (&b.upstream, b.gone) {
                        (Some(u), true) => format!("\n\n{u} was deleted on the remote"),
                        (Some(u), false) => format!("\n\nTracks {u}"),
                        _ => String::new(),
                    }
                );
                tip(
                    entry(glyph(which, tint), b.name.clone())
                        .when(b.current, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(small(track.trim().to_string())),
                    about,
                )
            }
            SideRow::Stash(i) => {
                let s = refs.stashes.get(i)?;
                let picked = self.picked == Some(Pick::Stash(s.hash.clone()));
                entry(glyph(Icon::SaveAll, look.dim), s.description.clone())
                    .when(picked, |d| d.bg(look.idle))
                    .child(small(nv_scm::short_from_now(s.commit_time, now())))
            }
            SideRow::Tag(i) => {
                let tag = refs.tags.get(i)?;
                entry(glyph(Icon::Tag, look.dim), tag.name.clone())
                    .child(small(nv_scm::short_from_now(tag.date, now())))
            }
            SideRow::Worktree(i) => {
                let w = refs.worktrees.get(i)?;
                let name = w.path.file_name().map(|n| n.to_string_lossy().into_owned());
                let here = w.path == self.root;
                let which = if here { Icon::Check } else { Icon::Folder };
                let tint = if here { look.lanes[0] } else { look.dim };
                tip(
                    entry(glyph(which, tint), name.unwrap_or_default()).child(
                        one_line()
                            .max_w(px(100.))
                            .text_size(px(11.))
                            .text_color(look.dim)
                            .child(w.branch.clone().unwrap_or_else(|| "no branch".into())),
                    ),
                    w.path.display().to_string(),
                )
            }
            SideRow::Person(i) => {
                let p = self.people.as_ref()?.get(i)?;
                tip(
                    entry(
                        avatar(&p.name, &p.email, 16., cx).into_any_element(),
                        p.name.clone(),
                    )
                    .child(small(p.commits.to_string())),
                    format!("Show the commits of {}", p.name),
                )
            }
        })
    }

    // ---- the graph ---------------------------------------------------------------------------

    fn render_search(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let typed = !self.search.read(cx).text().is_empty();
        let chip = |id: &'static str, text: String| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .max_w(px(240.))
                .h(px(24.))
                .px(px(8.))
                .gap(px(6.))
                .flex()
                .items_center()
                .rounded(px(12.))
                .bg(look.accent.opacity(0.16))
                .cursor_pointer()
                .child(one_line().child(text))
                .child(icon(Icon::Close, px(12.), look.dim))
        };
        let segment = |id: &'static str, text: &'static str, scope: Scope| {
            let on = self.scope == scope;
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h_full()
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .cursor_pointer()
                .map(|d| match on {
                    true => d.bg(look.idle).font_weight(FontWeight::MEDIUM),
                    false => d.text_color(look.dim),
                })
                .child(text)
                .on_click(
                    cx.listener(move |tab, _, window, cx| tab.set_scope(scope.clone(), window, cx)),
                )
        };
        div()
            .flex_none()
            .px(px(10.))
            .py(px(8.))
            .gap(px(8.))
            .flex()
            .items_center()
            .child(
                tip(self.field(look).id("git-search"), strings::SEARCH_HELP)
                    .flex_1()
                    .debug_selector(|| "git-search".into())
                    .child(icon(Icon::SearchLarge, px(14.), look.dim))
                    .child(div().flex_1().min_w_0().child(self.search.clone()))
                    .when(typed, |d| {
                        let asking = self.finding.is_some();
                        let (glyph, about) = match asking {
                            true => (Icon::DebugStop, "Stop"),
                            false => (
                                Icon::Sparkle,
                                "Search in your own words: have AI turn this into a search",
                            ),
                        };
                        let button = div()
                            .id("git-search-ai")
                            .debug_selector(|| "git-search-ai".into())
                            .flex_none()
                            .cursor_pointer()
                            .child(icon(glyph, px(14.), look.accent))
                            .on_click(cx.listener(|tab, _, window, cx| {
                                cx.stop_propagation();
                                tab.find_with_ai(window, cx)
                            }));
                        let d = d.child(tip(button, about));
                        let found = self.shown.len();
                        let more = if self.more { "+" } else { "" };
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(look.dim)
                                .child(match asking {
                                    true => "Thinking…".to_string(),
                                    false => format!("{found}{more} found"),
                                }),
                        )
                        .child(
                            div()
                                .id("git-search-clear")
                                .debug_selector(|| "git-search-clear".into())
                                .cursor_pointer()
                                .child(icon(Icon::Close, px(14.), look.dim))
                                .on_click(
                                    cx.listener(|tab, _, window, cx| {
                                        tab.set_search("", window, cx)
                                    }),
                                ),
                        )
                    }),
            )
            .children(self.file.as_ref().map(|(path, lines)| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                let name = name.unwrap_or_default();
                let text = match lines {
                    Some(l) if l.start() == l.end() => format!("{name}, line {}", l.start()),
                    Some(l) => format!("{name}, lines {}–{}", l.start(), l.end()),
                    None => format!("History of {name}"),
                };
                chip("git-file-chip", text)
                    .on_click(cx.listener(|tab, _, window, cx| tab.show_file(None, window, cx)))
            }))
            .children(match &self.scope {
                Scope::Refs(refs) => Some(
                    chip(
                        "git-scope-chip",
                        format!("Only {}", short(&refs.join(", "))),
                    )
                    .on_click(
                        cx.listener(|tab, _, window, cx| tab.set_scope(Scope::All, window, cx)),
                    ),
                ),
                _ => None,
            })
            .when(self.file.is_none(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(28.))
                        .p(px(2.))
                        .flex()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(look.input_line)
                        .child(segment("git-scope-all", "All", Scope::All))
                        .child(segment("git-scope-head", "Current", Scope::Head)),
                )
            })
    }

    fn graph_width(&self) -> f32 {
        let lanes = self.lanes.clamp(1, m::MAX_LANES);
        m::LANE_LEFT * 2. + f32::from(lanes - 1) * m::LANE
    }

    /// Whether the author, date and hash have room, given how wide the list is.
    fn columns(&self) -> (bool, bool, bool) {
        let mut w = self.width.get();
        if w >= m::MEDIUM {
            w -= m::SIDEBAR;
        }
        if self.width.get() >= m::WIDE {
            w -= m::DETAILS;
        }
        let w = w - self.graph_width();
        (w >= 520., w >= 340., w >= 600.)
    }

    fn render_graph(&self, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let count = self.shown.len();
        if count == 0 {
            let text = if !self.loaded {
                "Reading the repository…"
            } else if !self.search.read(cx).text().is_empty() {
                "No commit matches this search."
            } else {
                "No commits yet."
            };
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(look.dim)
                .debug_selector(|| "git-empty".into())
                .child(text)
                .into_any_element();
        }
        let (author, date, hash) = self.columns();
        let head = |text: &'static str, width: f32| div().flex_none().w(px(width)).child(text);
        let paint = look.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(look.line)
                    .text_size(px(11.))
                    .text_color(look.dim)
                    .child(head("", self.graph_width()))
                    .child(div().flex_1().child("Commit"))
                    .when(author, |d| d.child(head("Author", m::AUTHOR)))
                    .when(date, |d| d.child(head("Date", m::DATE)))
                    .when(hash, |d| d.child(head("Hash", m::HASH))),
            )
            .child(
                uniform_list(
                    "git-graph",
                    count,
                    cx.processor(move |tab: &mut GitTab, range: Range<usize>, window, cx| {
                        if range.end + 80 >= tab.shown.len() && tab.more && !tab.loading {
                            cx.defer_in(window, |tab, window, cx| tab.load_more(window, cx));
                        }
                        let now = now();
                        let focused = tab.focus.is_focused(window);
                        range
                            .filter_map(|ix| tab.render_commit(ix, now, focused, &paint, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .debug_selector(|| "git-graph".into())
                .track_scroll(&self.scroll)
                .flex_1(),
            )
            .into_any_element()
    }

    fn render_commit(
        &self,
        ix: usize,
        now: i64,
        focused: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let c = self.shown.get(ix)?;
        let row = self.rows.get(ix)?.clone();
        let selected = self.picked.as_ref() == Some(&pick_of(c));
        let compared =
            matches!(&self.picked, Some(Pick::Compare(a, b)) if *a == c.hash || *b == c.hash);
        let working = c.hash.is_empty();
        let head = self.refs.head.as_ref().is_some_and(|h| h.commit == c.hash);
        let dot = match () {
            _ if working => Dot::Working,
            _ if head => Dot::Head,
            _ if c.parents.len() > 1 => Dot::Merge,
            _ => Dot::Commit,
        };
        let lane = look.lane(row.color);
        let (author, date, hash) = self.columns();
        let paint = look.clone();
        let hover = look.hover;
        let strong = selected && focused;
        let dim = if strong {
            look.active_fg.opacity(0.8)
        } else {
            look.dim
        };
        let cell = |width: f32| {
            one_line()
                .flex_none()
                .w(px(width))
                .pr(px(8.))
                .text_color(dim)
        };
        let hidden = c.labels.len().saturating_sub(3);
        let merge = c.parents.len() > 1;
        Some(
            div()
                .id(("git-commit", ix))
                .debug_selector(move || format!("git-commit-{ix}"))
                .w_full()
                .h(px(m::ROW))
                .pr(px(12.))
                .flex()
                .items_center()
                .cursor_pointer()
                .map(|d| match (strong, selected || compared) {
                    (true, _) => d.bg(look.active).text_color(look.active_fg),
                    (_, true) => d.bg(look.idle),
                    _ => d.hover(move |d| d.bg(hover)),
                })
                .on_click(cx.listener(move |tab, ev: &ClickEvent, window, cx| {
                    tab.click_commit(ix, ev, window, cx)
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |tab, ev: &gpui::MouseDownEvent, window, cx| {
                        tab.commit_menu(ix, ev.position, window, cx)
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(self.graph_width()))
                        .h_full()
                        .overflow_hidden()
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    paint_row(&row, dot, &paint, bounds, window)
                                },
                            )
                            .size_full(),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .pr(px(12.))
                        .gap(px(6.))
                        .flex()
                        .items_center()
                        .when(!c.labels.is_empty(), |d| {
                            let pills = c.labels.iter().take(3).enumerate().map(|(n, l)| {
                                tip(
                                    label_pill(l, look, lane)
                                        .id(("git-label", ix * 3 + n))
                                        .debug_selector(move || format!("git-label-{ix}-{n}")),
                                    l.name.clone(),
                                )
                            });
                            // The rest of the column is the message's.
                            d.child(
                                div()
                                    .flex_none()
                                    .max_w(relative(0.65))
                                    .flex()
                                    .gap(px(6.))
                                    .overflow_hidden()
                                    .children(pills),
                            )
                        })
                        .when(hidden > 0, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_color(dim)
                                    .child(format!("+{hidden}")),
                            )
                        })
                        .child(
                            one_line()
                                .debug_selector(move || format!("git-subject-{ix}"))
                                .flex_1()
                                .when(merge && !strong, |d| d.text_color(look.dim))
                                .when(working, |d| d.italic())
                                .child(match working {
                                    true => format!("{} ({})", strings::UNCOMMITTED, self.changed),
                                    false => c.subject.clone(),
                                }),
                        ),
                )
                .when(!author && !working, |d| {
                    let who = div()
                        .id(("git-who", ix))
                        .debug_selector(move || format!("git-who-{ix}"))
                        .flex_none()
                        .mr(px(10.));
                    d.child(tip(
                        who.child(avatar(&c.author, &c.email, 18., cx)),
                        c.author.clone(),
                    ))
                })
                .when(author, |d| {
                    d.child(cell(m::AUTHOR).when(!working, |d| {
                        d.debug_selector(move || format!("git-who-{ix}"))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(avatar(&c.author, &c.email, 18., cx))
                            .child(one_line().child(c.author.clone()))
                    }))
                })
                .when(date, |d| {
                    d.child(cell(m::DATE).when(!working, |d| d.child(from_now(c.author_date, now))))
                })
                .when(hash, |d| {
                    d.child(cell(m::HASH).when(!working, |d| d.child(short(&c.hash).to_string())))
                }),
        )
    }

    fn click_commit(
        &mut self,
        ix: usize,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus.clone(), cx);
        let Some(c) = self.shown.get(ix).cloned() else {
            return;
        };
        let pick = pick_of(&c);
        // Command or Shift with a second commit compares the two, the older one first.
        let together = ev.modifiers().platform || ev.modifiers().shift;
        if together
            && let (Some(Pick::Commit(a)), Pick::Commit(b)) = (&self.picked, &pick)
            && a != b
        {
            let at = self.selected_row().unwrap_or(0);
            let (old, new) = if at > ix {
                (a.clone(), b.clone())
            } else {
                (b.clone(), a.clone())
            };
            return self.pick(Pick::Compare(old, new), window, cx);
        }
        if ev.click_count() >= 2
            && let Some(label) = best_label(&c.labels)
        {
            let act = match label.kind {
                LabelKind::Local => Act::Checkout(label.name.clone()),
                LabelKind::Remote => Act::CheckoutRemote(label.name.clone()),
                _ => return,
            };
            return self.act(act, window, cx);
        }
        if self.picked.as_ref() != Some(&pick) {
            self.pick(pick, window, cx);
        }
    }

    // ---- details -----------------------------------------------------------------------------

    fn render_details(&self, under: bool, look: &Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let frame = div()
            .id("git-details")
            .debug_selector(|| "git-details".into())
            .flex()
            .flex_col()
            .min_h_0()
            .border_color(look.line)
            .map(|d| match under {
                // An answer needs room to be read.
                true => d
                    .w_full()
                    .flex_none()
                    .h(relative(if self.told().is_some() { 0.64 } else { 0.42 }))
                    .border_t_1(),
                false => d.flex_none().w(px(m::DETAILS)).h_full().border_l_1(),
            });
        if self.picked == Some(Pick::Working) {
            let count = self.working.len();
            let s = if count == 1 { "" } else { "s" };
            let paint = look.clone();
            return frame
                .child(
                    div()
                        .flex_none()
                        .p(px(16.))
                        .pb(px(10.))
                        .gap(px(12.))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(strings::UNCOMMITTED),
                                )
                                .child(
                                    div()
                                        .text_color(look.dim)
                                        .child(format!("{count} file{s} since the last commit")),
                                ),
                        )
                        .child(
                            self.primary("git-open-scm", "Review and Commit", true, look)
                                .on_click(cx.listener(|tab, _, window, cx| {
                                    tab.act(Act::Run("workbench.view.scm"), window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(self.ai_buttons(look, cx))
                        .flex_none()
                        .px(px(16.))
                        .pb(px(14.))
                        .border_b_1()
                        .border_color(look.line),
                )
                .children(self.render_told(look, cx))
                .child(
                    uniform_list(
                        "git-working",
                        count,
                        cx.processor(move |tab: &mut GitTab, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|ix| tab.render_working(ix, &paint, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1(),
                );
        }
        let Some(d) = self.detail.clone() else {
            return frame;
        };
        let (added, removed) = d
            .files
            .iter()
            .filter_map(|f| f.lines)
            .fold((0, 0), |s, l| (s.0 + l.0, s.1 + l.1));
        let count = d.files.len();
        let s = if count == 1 { "" } else { "s" };
        let paint = look.clone();
        frame
            .child(self.render_heading(&d, look, cx))
            .children(self.render_told(look, cx))
            .child(
                div()
                    .flex_none()
                    .h(px(30.))
                    .px(px(16.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_b_1()
                    .border_color(look.line)
                    .child(div().flex_1().child(format!("{count} file{s} changed")))
                    .child(counts(Some((added, removed)), look))
                    .child(change_bar(added, removed, look)),
            )
            .child(
                uniform_list(
                    "git-files",
                    count,
                    cx.processor(move |tab: &mut GitTab, range: Range<usize>, _, cx| {
                        let Some(d) = tab.detail.clone() else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|ix| {
                                Some(tab.render_file(ix, d.files.get(ix)?, &paint, cx))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.file_scroll)
                .flex_1(),
            )
    }

    fn render_heading(&self, d: &Detail, look: &Look, cx: &mut Context<Self>) -> Stateful<Div> {
        let top = div()
            .id("git-heading")
            .flex_none()
            .max_h(relative(if self.told().is_some() { 0.38 } else { 0.55 }))
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(10.))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(21.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(d.title.clone()),
            );
        if let Some((old, new)) = d.apart {
            let some = |n: u32| match n {
                0 => "no commits".to_string(),
                1 => "1 commit".to_string(),
                n => format!("{n} commits"),
            };
            let (a, b) = match &self.picked {
                Some(Pick::Compare(a, b)) => (short(a), short(b)),
                _ => ("the first", "the second"),
            };
            return top
                .child(
                    div()
                        .text_color(look.dim)
                        .child(format!("{b} has {} that {a} lacks.", some(new)))
                        .child(format!("{a} has {} that {b} lacks.", some(old))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(self.ai_buttons(look, cx)),
                );
        }
        let hash = d.hash.clone();
        let web = self
            .refs
            .web
            .as_ref()
            .map(|w| (w.name(), w.commit(&d.hash)));
        let issues: Vec<(String, String)> = self.refs.web.as_ref().map_or_else(Vec::new, |w| {
            issue_numbers(&format!("{}\n{}", d.title, d.body))
                .into_iter()
                .filter_map(|n| Some((n.clone(), w.issue(&n)?)))
                .take(4)
                .collect()
        });
        top.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(avatar(&d.author, &d.email, 30., cx))
                .child(
                    div()
                        .min_w_0()
                        .child(
                            one_line()
                                .font_weight(FontWeight::MEDIUM)
                                .child(d.author.clone()),
                        )
                        .child(
                            one_line()
                                .text_size(px(11.))
                                .text_color(look.dim)
                                .child(format!(
                                    "{} · {}",
                                    from_now(d.date, now()),
                                    full_date(d.date)
                                )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    self.small_button("git-copy-hash", Icon::Copy, short(&d.hash).into(), look)
                        .on_click(cx.listener(move |tab, _, window, cx| {
                            tab.act(Act::Copy("Hash", hash.clone()), window, cx)
                        })),
                )
                .children(d.parents.iter().enumerate().map(|(i, p)| {
                    let to = p.clone();
                    let ids = ["git-parent-0", "git-parent-1", "git-parent-2"];
                    let id = ids[i.min(2)];
                    self.small_button(id, Icon::GitCommit, format!("Parent {}", short(p)), look)
                        .on_click(cx.listener(move |tab, _, window, cx| tab.go_to(&to, window, cx)))
                }))
                .children(web.map(|(name, url)| {
                    self.small_button("git-web", Icon::Remote, format!("Open on {name}"), look)
                        .on_click(cx.listener(move |tab, _, window, cx| {
                            tab.act(Act::OpenUrl(url.clone()), window, cx)
                        }))
                }))
                .children(issues.into_iter().enumerate().map(|(i, (number, url))| {
                    let id = ["git-issue-0", "git-issue-1", "git-issue-2", "git-issue-3"][i];
                    self.small_button(id, Icon::References, format!("#{number}"), look)
                        .on_click(cx.listener(move |tab, _, window, cx| {
                            tab.act(Act::OpenUrl(url.clone()), window, cx)
                        }))
                }))
                .children(self.ai_buttons(look, cx)),
        )
        .when(!d.body.is_empty(), |e| {
            e.child(div().line_height(px(19.)).child(d.body.clone()))
        })
    }

    /// What an AI agent can be asked about what is selected.
    fn ai_buttons(&self, look: &Look, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let ids = ["git-ai-0", "git-ai-1", "git-ai-2", "git-ai-3"];
        let jobs = self.ai_jobs().iter().zip(ids);
        jobs.map(|(&job, id)| {
            let button = self.small_button(id, Icon::Sparkle, job.button().into(), look);
            tip(button, job.about())
                .on_click(cx.listener(move |tab, _, window, cx| tab.ask_ai(job, window, cx)))
        })
        .collect()
    }

    /// The agent's answer about what is selected, or that it is at work.
    fn render_told(&self, look: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let told = self.told()?;
        let working = told.state == AiState::Working;
        let close = if working { "Stop" } else { "Close" };
        let small = |id: &'static str, glyph: Icon, about: &str| {
            let hover = look.hover;
            tip(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .flex_none()
                    .p(px(3.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(icon(glyph, px(14.), look.dim)),
                about,
            )
        };
        let text = told.text.clone();
        let heading = div()
            .flex_none()
            .h(px(34.))
            .pl(px(12.))
            .pr(px(8.))
            .gap(px(6.))
            .flex()
            .items_center()
            .child(icon(Icon::Sparkle, px(14.), look.accent))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(told.job.title()),
            )
            .child(
                one_line()
                    .flex_1()
                    .text_size(px(11.))
                    .text_color(look.dim)
                    .child(format!("by {}", told.agent)),
            )
            .when(told.state == AiState::Done, |d| {
                d.child(
                    small("git-ai-copy", Icon::Copy, "Copy").on_click(cx.listener(
                        move |tab, _, window, cx| {
                            tab.act(Act::Copy("Answer", text.clone()), window, cx)
                        },
                    )),
                )
            })
            .child(
                small(
                    "git-ai-close",
                    if working {
                        Icon::DebugStop
                    } else {
                        Icon::Close
                    },
                    close,
                )
                .on_click(cx.listener(|tab, _, _, cx| tab.close_told(cx))),
            );
        let body = match &told.state {
            AiState::Failed(why) => div()
                .debug_selector(|| "git-ai-failed".into())
                .flex()
                .gap(px(8.))
                .child(icon(Icon::Error, px(16.), look.error))
                .child(div().flex_1().min_w_0().child(why.clone()))
                .into_any_element(),
            AiState::Working if told.text.is_empty() => div()
                .text_color(look.dim)
                .child("Reading the changes…")
                .into_any_element(),
            _ => self.told_text(told, look, cx),
        };
        let commits = told.split.as_ref().map(|(groups, _)| {
            let n = groups.len();
            let s = if n == 1 { "" } else { "s" };
            div().flex_none().px(px(12.)).pb(px(12.)).flex().child(tip(
                self.primary(
                    "git-ai-commit",
                    &format!("Make {n} Commit{s}"),
                    self.busy.is_none(),
                    look,
                )
                .on_click(cx.listener(|tab, _, window, cx| tab.make_commits(window, cx))),
                "You can undo this from the toolbar",
            ))
        });
        Some(
            div()
                .debug_selector(|| "git-ai".into())
                .flex_none()
                .m(px(12.))
                .max_h(relative(0.46))
                .min_h_0()
                .flex()
                .flex_col()
                .rounded(px(8.))
                .border_1()
                .border_color(look.accent.opacity(0.35))
                .bg(look.accent.opacity(0.06))
                .child(heading)
                .child(
                    div()
                        .id("git-ai-text")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(12.))
                        .pb(px(12.))
                        .child(body),
                )
                .children(commits)
                .into_any_element(),
        )
    }

    /// An answer's Markdown, laid out again only when it grew or the theme changed.
    fn told_text(&self, told: &super::Told, look: &Look, cx: &App) -> AnyElement {
        let style = crate::markdown_view::MarkdownStyle {
            ui_font: ".SystemUIFont".into(),
            code_font: "Menlo".into(),
            font_size: 13.,
            line_height: 19.,
            foreground: look.fg,
            link: look.accent,
            code_background: color(cx.theme(), "textCodeBlock.background"),
            tokens: Vec::new(),
        };
        let key = (look.fg, told.text.len());
        let mut drawn = told.drawn.borrow_mut();
        let fresh = matches!(&*drawn, Some((fg, len, _)) if (*fg, *len) == key);
        if !fresh && let Some(wb) = self.wb.upgrade() {
            let blocks = nv_lsp::markdown::parse(&told.text);
            let nodes = crate::markdown_view::build(&blocks, &style, &wb.read(cx).languages);
            *drawn = Some((key.0, key.1, std::rc::Rc::new(nodes)));
        }
        match &*drawn {
            Some((_, _, nodes)) => crate::markdown_view::render(nodes, &style, "git-ai"),
            None => div().into_any_element(),
        }
    }

    fn small_button(
        &self,
        id: &'static str,
        glyph: Icon,
        label: String,
        look: &Look,
    ) -> Stateful<Div> {
        let hover = look.hover;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .h(px(22.))
            .px(px(7.))
            .gap(px(5.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .border_1()
            .border_color(look.line)
            .text_size(px(11.))
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(icon(glyph, px(12.), look.dim))
            .child(label)
    }

    fn render_file(
        &self,
        ix: usize,
        file: &ChangedFile,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = file
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let folder = file.path.parent().map(|p| p.display().to_string());
        let hover = look.hover;
        let about = match &file.old_path {
            Some(old) => format!("{} → {}", old.display(), file.path.display()),
            None => file.path.display().to_string(),
        };
        tip(
            div()
                .id(("git-file", ix))
                .debug_selector(move || format!("git-file-{ix}"))
                .w_full()
                .h(px(m::FILE_ROW))
                .px(px(16.))
                .gap(px(8.))
                .flex()
                .items_center()
                .cursor_pointer()
                .map(|d| match self.file_at == Some(ix) {
                    true => d.bg(look.idle),
                    false => d.hover(move |d| d.bg(hover)),
                })
                .on_click(cx.listener(move |tab, _, window, cx| tab.open_file(ix, window, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |tab, ev: &gpui::MouseDownEvent, window, cx| {
                        tab.file_menu(ix, ev.position, window, cx)
                    }),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(12.))
                        .text_align(TextAlign::Center)
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(look.status(file.status))
                        .child(file.status.letter()),
                )
                .child(
                    one_line()
                        .flex_none()
                        .max_w(px(200.))
                        .child(name.unwrap_or_default()),
                )
                .child(
                    one_line()
                        .flex_1()
                        .text_size(px(11.))
                        .text_color(look.dim)
                        .child(folder.unwrap_or_default()),
                )
                .child(counts(file.lines, look)),
            about,
        )
    }

    /// A file that is not committed; a click opens its change.
    fn render_working(
        &self,
        ix: usize,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (kind, r) = self.working.get(ix)?.clone();
        let path = r.path.strip_prefix(&self.root).unwrap_or(&r.path);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let folder = path.parent().map(|p| p.display().to_string());
        let tint = color(cx.theme(), r.status.color_key());
        let hover = look.hover;
        let letter = r.status.letter();
        Some(
            div()
                .id(("git-working", ix))
                .debug_selector(move || format!("git-working-{ix}"))
                .w_full()
                .h(px(m::FILE_ROW))
                .px(px(16.))
                .gap(px(8.))
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .on_click(cx.listener(move |tab, _, window, cx| {
                    let r = r.clone();
                    tab.on_workbench(window, cx, move |wb, window, cx| {
                        wb.open_resource(kind, r, nv_workspace::OpenMode::Preview, window, cx)
                    })
                }))
                .child(
                    div()
                        .flex_none()
                        .w(px(12.))
                        .text_align(TextAlign::Center)
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(tint)
                        .child(letter),
                )
                .child(
                    one_line()
                        .flex_none()
                        .max_w(px(200.))
                        .child(name.unwrap_or_default()),
                )
                .child(
                    one_line()
                        .flex_1()
                        .text_size(px(11.))
                        .text_color(look.dim)
                        .child(folder.unwrap_or_default()),
                )
                .when(kind == nv_scm::GroupKind::Index, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(look.dim)
                            .child("staged"),
                    )
                }),
        )
    }

    // ---- editing commits ---------------------------------------------------------------------

    fn render_plan(&self, look: &Look, cx: &mut Context<Self>) -> Div {
        let Some(plan) = &self.plan else { return div() };
        let ready = plan.changed() && plan.problem().is_none();
        let onto = match &plan.base {
            Some(base) => format!("On top of {}", short(base)),
            None => "From the first commit".into(),
        };
        let rows: Vec<AnyElement> = plan
            .steps
            .iter()
            .enumerate()
            .rev()
            .map(|(ix, step)| self.render_step(ix, step, plan.at == ix, look, cx))
            .collect();
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .debug_selector(|| "git-plan".into())
            .child(
                div()
                    .flex_none()
                    .p(px(16.))
                    .gap(px(12.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(look.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("Edit commits of '{}'", self.head_name())),
                            )
                            .child(div().text_color(look.dim).child(plan.summary()))
                            .children(plan.problem().map(|p| {
                                div()
                                    .text_color(look.error)
                                    .debug_selector(|| "git-plan-problem".into())
                                    .child(p)
                            }))
                            .when(plan.pushed, |d| {
                                d.child(div().text_color(look.warning).child(
                                    "A remote already has these commits: pushing them again will need a forced push.",
                                ))
                            }),
                    )
                    .child(
                        self.tool("git-plan-cancel", Icon::Close, "Cancel", "Escape", look)
                            .on_click(cx.listener(|tab, _, window, cx| tab.cancel(window, cx))),
                    )
                    .child(
                        self.primary("git-plan-run", "Apply", ready, look)
                            .on_click(cx.listener(|tab, _, window, cx| tab.plan_run(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("git-plan-steps")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py(px(8.))
                    .children(rows)
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(10.))
                            .text_color(look.dim)
                            .child(format!(
                                "{onto}. Drag a commit to move it. Keys: P keep, R reword, S squash, F fixup, D drop, ⌥↑ ⌥↓ move."
                            )),
                    ),
            )
    }

    fn render_step(
        &self,
        ix: usize,
        step: &Step,
        at: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dropped = step.action == Action::Drop;
        let joined = matches!(step.action, Action::Squash | Action::Fixup);
        let choice = |action: Action, name: &'static str, about: &'static str| {
            let on = step.action == action;
            let tint = match action {
                Action::Pick => look.dim,
                Action::Reword => look.accent,
                Action::Squash | Action::Fixup => look.changed,
                Action::Drop => look.removed,
            };
            tip(
                div()
                    .id((name, ix))
                    .debug_selector(move || format!("git-step-{ix}-{name}"))
                    .h(px(20.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .map(|d| match on {
                        true => d
                            .bg(tint.opacity(0.22))
                            .text_color(look.fg)
                            .font_weight(FontWeight::SEMIBOLD),
                        false => d.text_color(look.dim).hover(|d| d.bg(look.hover)),
                    })
                    .child(name)
                    .on_click(cx.listener(move |tab, _, window, cx| {
                        cx.stop_propagation();
                        tab.plan_set(ix, action, window, cx)
                    })),
                about,
            )
        };
        let text = step.message.as_ref().unwrap_or(&step.subject).clone();
        let ghost = DraggedStep {
            from: ix,
            text: text.clone(),
        };
        let line = look.accent;
        div()
            .id(("git-step", ix))
            .debug_selector(move || format!("git-step-{ix}"))
            .h(px(34.))
            .mx(px(8.))
            .px(px(8.))
            .gap(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .when(at, |d| d.bg(look.idle))
            .on_click(cx.listener(move |tab, _, _, cx| {
                if let Some(plan) = &mut tab.plan {
                    plan.at = ix;
                }
                cx.notify();
            }))
            .on_drag(ghost, |step, _, _, cx| cx.new(|_| step.clone()))
            .drag_over::<DraggedStep>(move |d, _, _, _| d.border_t_2().border_color(line))
            .on_drop(
                cx.listener(move |tab, step: &DraggedStep, _, cx| {
                    tab.plan_shift(step.from, ix, cx)
                }),
            )
            .child(icon(Icon::KebabVertical, px(14.), look.dim))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(2.))
                    .child(choice(Action::Pick, "Keep", "Keep the commit as it is"))
                    .child(choice(Action::Reword, "Reword", "Change its message"))
                    .child(choice(
                        Action::Squash,
                        "Squash",
                        "Join it to the commit below, with both messages",
                    ))
                    .child(choice(
                        Action::Fixup,
                        "Fixup",
                        "Join it to the commit below, without its message",
                    ))
                    .child(choice(Action::Drop, "Drop", "Leave it out")),
            )
            .child(
                one_line()
                    .flex_1()
                    .when(joined, |d| d.pl(px(16.)))
                    .when(dropped, |d| d.line_through().text_color(look.dim))
                    .child(text),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(look.dim)
                    .child(short(&step.hash).to_string()),
            )
            .into_any_element()
    }

    // ---- keys --------------------------------------------------------------------------------

    /// Escape: the question, then the plan, then the search, then what narrows the log.
    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus.clone(), cx);
        if self.ask.take().is_some() || self.plan.take().is_some() {
            cx.notify();
        } else if !self.search.read(cx).text().is_empty() {
            self.set_search("", window, cx);
        } else if self.file.is_some() {
            self.show_file(None, window, cx);
        } else if self.scope != Scope::All {
            self.set_scope(Scope::All, window, cx);
        }
    }

    pub(super) fn on_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let typing = !self.focus.is_focused(window);
        let used = match key {
            "escape" => {
                self.cancel(window, cx);
                true
            }
            "enter" if typing && self.ask.is_some() => {
                self.answer(window, cx);
                true
            }
            // From the search box into what it found.
            "enter" | "down" if typing && !self.shown.is_empty() => {
                window.focus(&self.focus.clone(), cx);
                self.move_by(0, window, cx);
                true
            }
            "f" if mods.platform && !mods.shift && !mods.alt => {
                window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
                self.search.update(cx, |input, cx| input.select_all(cx));
                true
            }
            _ if typing || mods.platform || mods.control => false,
            _ if self.plan.is_some() => self.plan_key(key, mods.alt, window, cx),
            "up" | "k" => {
                self.move_by(-1, window, cx);
                true
            }
            "down" | "j" => {
                self.move_by(1, window, cx);
                true
            }
            "pageup" | "pagedown" => {
                let step = if key == "pageup" { -15 } else { 15 };
                self.move_by(step, window, cx);
                true
            }
            "home" => {
                self.move_by(isize::MIN, window, cx);
                true
            }
            "/" => {
                window.focus(&gpui::Focusable::focus_handle(self.search.read(cx), cx), cx);
                true
            }
            "enter" => {
                self.open_file(self.file_at.unwrap_or(0), window, cx);
                true
            }
            // Through the files of the commit.
            "left" | "right" => {
                let count = self.detail.as_ref().map_or(0, |d| d.files.len());
                let at = match (key, self.file_at) {
                    (_, None) => 0,
                    ("right", Some(at)) => (at + 1).min(count.saturating_sub(1)),
                    (_, Some(at)) => at.saturating_sub(1),
                };
                self.file_at = (count > 0).then_some(at);
                self.file_scroll
                    .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
                cx.notify();
                true
            }
            _ => false,
        };
        if used {
            cx.stop_propagation();
        }
    }
}

/// A commit of the plan while it is dragged.
#[derive(Clone)]
struct DraggedStep {
    from: usize,
    text: String,
}

impl Render for DraggedStep {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(look.line)
            .bg(look.side)
            .text_color(look.fg)
            .text_size(px(12.))
            .child(self.text.clone())
    }
}

impl Render for GitTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let width = self.width.clone();
        let tab = cx.entity().downgrade();
        let handle = window.window_handle();
        // What fits depends on the tab's own width, known once it is laid out.
        let measure = canvas(
            move |bounds, _, cx| {
                let now = f32::from(bounds.size.width);
                if (width.get() - now).abs() > 0.5 {
                    width.set(now);
                    let tab = tab.clone();
                    cx.defer(move |cx| {
                        handle
                            .update(cx, |_, _, cx| tab.update(cx, |_, cx| cx.notify()).ok())
                            .ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let root = div()
            .id("git-tab")
            .debug_selector(|| "git-tab".into())
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.bg)
            .text_color(look.fg)
            .text_size(px(13.))
            .on_key_down(cx.listener(Self::on_key))
            .child(measure);
        if self.root.as_os_str().is_empty() {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "git-none".into())
                    .child(icon(Icon::SourceControl, px(40.), look.dim))
                    .child(
                        div()
                            .text_color(look.dim)
                            .child("This folder has no Git repository."),
                    )
                    .child(
                        self.primary("git-open-view", "Open Source Control", true, &look)
                            .on_click(cx.listener(|tab, _, window, cx| {
                                tab.act(Act::Run("workbench.view.scm"), window, cx)
                            })),
                    ),
            );
        }
        let width = self.width.get();
        let (side, wide) = (width >= m::MEDIUM, width >= m::WIDE);
        let middle = if self.plan.is_some() {
            self.render_plan(&look, cx)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.render_search(&look, cx))
                .child(self.render_graph(&look, cx))
                .when(!wide, |d| d.child(self.render_details(true, &look, cx)))
        };
        root.child(self.render_toolbar(&look, cx))
            .children(self.render_bars(&look, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(side, |d| d.child(self.render_sidebar(&look, cx)))
                    .child(middle)
                    .when(wide && self.plan.is_none(), |d| {
                        d.child(self.render_details(false, &look, cx))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_numbers_are_found_once_and_colors_are_not_issues() {
        assert_eq!(
            issue_numbers("Fix (#41), #7 and #41; a#3, #ff0, #12ab"),
            ["41", "7"]
        );
        assert!(issue_numbers("# 1 #").is_empty());
    }

    #[test]
    fn initials_are_of_the_first_and_last_names() {
        assert_eq!(initials("Zoë van der Berg"), "ZB");
        assert_eq!(initials("élodie"), "É");
        assert_eq!(initials(""), "");
    }
}
