//! Settings > Themes: every pack of notvscode's as a card with its day and its night half drawn
//! in their own colors, the user's themes after them, and the ways to make one: Export
//! Template writes a pack file that explains itself, Import Theme takes it back (or any VS
//! Code theme file) into the themes folder, where every save of it shows at once.
//!
//! A click on a half shows it and makes the pack the pair that light and dark mode, and
//! `Toggle between Light/Dark Themes`, go between.
use crate::{
    documents::update_workbench,
    globals::ThemeExt,
    settings::{self, Change},
    settings_commands::DirtyPolicy,
    settings_editor::{SettingsEditor, metrics as page},
    theme_ext::{color, hsla_of},
    theming,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, Context, FontWeight, Hsla, IntoElement, PathPromptOptions, PromptLevel,
    ScrollHandle, SharedString, Stateful, Window, div, prelude::*, px,
};
use nv_icons::{Icon, icon};
use nv_settings::editor_model::Scope;
use nv_theme::{PACKS, Pack, Palette, ThemeKind, Variant};
use std::path::{Path, PathBuf};

pub mod strings {
    pub const TAB: &str = "Themes";
    pub const FOLLOW: &str = "Match my Mac: day themes in light mode, night themes in dark mode";
    pub const SURPRISE: &str = "Surprise Me";
    pub const IMPORT: &str = "Import Theme…";
    pub const EXPORT: &str = "Export Template…";
    pub const YOURS: &str = "Your themes";
    pub const OURS: &str = "notvscode themes";
    pub const NONE_YET: &str = "None yet. Export a template, change its colors, then import it. \
                                VS Code theme files work too.";
    pub const IN_USE: &str = "In use";
    pub const REMIX: &str = "Use as Template…";
    pub const EDIT: &str = "Edit";
    pub const REMOVE: &str = "Remove";
    pub const EXPORTED: &str = "Your template is open. Change any color and save it, then \
                                choose Import Theme in Settings > Themes.";
}

mod metrics {
    pub const CARD_WIDTH: f32 = 380.;
    pub const CARD_MAX_WIDTH: f32 = 520.;
    pub const GAP: f32 = 24.;
    pub const RADIUS: f32 = 6.;
    pub const CODE_SIZE: f32 = 10.;
    pub const CODE_LINE: f32 = 15.;
}

/// The largest theme file taken: VS Code's own are under 20 KB.
const MAX_THEME_BYTES: u64 = 2 * 1024 * 1024;

/// One theme of a card.
#[derive(Clone, Debug)]
pub struct Half {
    /// The `workbench.colorTheme` value that picks it.
    pub value: String,
    pub kind: ThemeKind,
    palette: Palette,
}

impl Half {
    fn is_dark(&self) -> bool {
        matches!(self.kind, ThemeKind::Dark | ThemeKind::HighContrastDark)
    }
}

/// A pack of ours, or one of the user's theme files.
#[derive(Clone, Debug)]
pub struct Card {
    pub name: String,
    pub about: String,
    pub halves: Vec<Half>,
    /// The user's file.
    pub path: Option<PathBuf>,
}

impl Card {
    fn of(pack: &Pack) -> Card {
        Card {
            name: pack.name.into(),
            about: pack.tagline.into(),
            halves: Variant::BOTH
                .map(|v| Half {
                    value: pack.id(v).into(),
                    kind: v.kind(),
                    palette: pack.palette(v),
                })
                .into(),
            path: None,
        }
    }

    fn of_file(path: PathBuf) -> Option<Card> {
        let read = nv_theme::read_theme_file(&path).ok()?;
        Some(Card {
            about: read.about.unwrap_or_default(),
            halves: read
                .themes
                .into_iter()
                .map(|(value, kind, _, palette)| Half {
                    value,
                    kind,
                    palette,
                })
                .collect(),
            name: read.name,
            path: Some(path),
        })
    }
}

/// The Themes tab's state.
pub struct Gallery {
    pub yours: Vec<Card>,
    scroll: ScrollHandle,
}

fn your_cards(cx: &App) -> Vec<Card> {
    let Some(dir) = settings::user_themes_dir(cx) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = nv_theme::list_user_themes(&dir)
        .into_iter()
        .map(|e| e.path)
        .collect();
    // A pack is listed once for each half.
    let mut seen = std::collections::HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
    paths.into_iter().filter_map(Card::of_file).collect()
}

/// The pack in use, else the first.
fn current_pack(cx: &App) -> &'static Pack {
    nv_theme::pack_of(&cx.theme().name).map_or(&PACKS[0], |(p, _)| p)
}

impl SettingsEditor {
    /// Show the Themes tab.
    pub fn show_gallery(&mut self, cx: &mut Context<Self>) {
        if self.gallery.is_none() {
            self.gallery = Some(Gallery {
                yours: your_cards(cx),
                scroll: ScrollHandle::new(),
            });
        }
        cx.notify();
    }

    /// The Themes tab, when it is shown.
    pub fn gallery(&self) -> Option<&Gallery> {
        self.gallery.as_ref()
    }

    /// A theme file, the theme or a setting changed.
    pub(crate) fn reload_gallery(&mut self, cx: &mut Context<Self>) {
        if self.gallery.is_some() {
            let yours = your_cards(cx);
            if let Some(g) = &mut self.gallery {
                g.yours = yours;
            }
            cx.notify();
        }
    }

    pub(crate) fn render_gallery(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(gallery) = &self.gallery else {
            return div().into_any_element();
        };
        let muted = color(cx.theme(), "descriptionForeground");
        let mut grid = div().flex().flex_wrap().gap(px(metrics::GAP));
        for pack in PACKS {
            grid = grid.child(self.render_card(&Card::of(pack), cx));
        }
        let mut yours = div().flex().flex_wrap().gap(px(metrics::GAP));
        for card in &gallery.yours {
            yours = yours.child(self.render_card(card, cx));
        }
        if gallery.yours.is_empty() {
            yours = yours.child(
                div()
                    .debug_selector(|| "themes-none-yet".into())
                    .text_color(muted)
                    .child(strings::NONE_YET),
            );
        }
        let title = |text: &'static str| {
            div()
                .mb(px(12.))
                .text_size(px(page::GROUP_TITLE_FONT_SIZES[2]))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        // The user's own come first, once there are any.
        let own = div().mb(px(32.)).child(title(strings::YOURS)).child(yours);
        let ours = div().mb(px(32.)).child(title(strings::OURS)).child(grid);
        let sections = if gallery.yours.is_empty() {
            [ours, own]
        } else {
            [own, ours]
        };
        div()
            .id("themes-gallery")
            .debug_selector(|| "themes-gallery".into())
            .flex_1()
            .min_h_0()
            .mt(px(page::BODY_MARGIN_TOP))
            .px(px(page::HEADER_PADDING_X))
            .pb(px(metrics::GAP))
            .overflow_y_scroll()
            .track_scroll(&gallery.scroll)
            .child(self.render_actions(cx))
            .children(sections)
            .into_any_element()
    }

    /// The line above the cards: follow the system, Surprise Me, Import and Export.
    fn render_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let follow = theming::bool_setting(self.store(), theming::AUTO_DETECT);
        let t = cx.theme();
        let (check_bg, check_border, check_fg) = (
            color(t, "checkbox.background"),
            color(t, "checkbox.border"),
            color(t, "checkbox.foreground"),
        );
        let main = (
            color(t, "button.background"),
            color(t, "button.foreground"),
            color(t, "button.hoverBackground"),
        );
        let quiet = (
            color(t, "button.secondaryBackground"),
            color(t, "button.secondaryForeground"),
            color(t, "button.secondaryHoverBackground"),
        );
        let button =
            |id: &'static str, label: &'static str, (bg, fg, hover): (Hsla, Hsla, Hsla)| {
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .px(px(11.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .bg(bg)
                    .text_color(fg)
                    .hover(move |s| s.bg(hover))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .child(label)
            };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .mb(px(18.))
            .child(
                div()
                    .id("themes-follow")
                    .debug_selector(|| "themes-follow".into())
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(page::CHECKBOX_SIZE))
                            .mr(px(page::CHECKBOX_MARGIN_RIGHT))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .bg(check_bg)
                            .border_1()
                            .border_color(check_border)
                            .when(follow, |d| d.child(icon(Icon::Check, px(14.), check_fg))),
                    )
                    .child(strings::FOLLOW)
                    .on_click(cx.listener(move |ed, _, window, cx| {
                        ed.act(cx, window, move |wb, window, cx| {
                            wb.follow_system_theme(!follow, window, cx)
                        })
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(button("themes-surprise", strings::SURPRISE, main).on_click(
                        cx.listener(|ed, _, window, cx| {
                            ed.act(cx, window, |wb, window, cx| wb.surprise_theme(window, cx))
                        }),
                    ))
                    .child(
                        button("themes-import", strings::IMPORT, quiet).on_click(cx.listener(
                            |ed, _, window, cx| {
                                ed.act(cx, window, |wb, window, cx| wb.import_theme(window, cx))
                            },
                        )),
                    )
                    .child(
                        button("themes-export", strings::EXPORT, quiet).on_click(cx.listener(
                            |ed, _, window, cx| {
                                ed.act(cx, window, |wb, window, cx| {
                                    wb.export_theme_template(current_pack(cx), window, cx)
                                })
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn render_card(&self, card: &Card, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme();
        let current = t.name.clone();
        let (muted, link) = (
            color(t, "descriptionForeground"),
            color(t, "textLink.foreground"),
        );
        let in_use = card.halves.iter().any(|h| h.value == current);
        let slug = slug(&card.name);
        let action = |what: &'static str, label: &'static str| -> Stateful<gpui::Div> {
            let id = format!("theme-{what}-{slug}");
            div()
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id)
                .flex_none()
                .text_color(link)
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(label)
        };
        let actions = match &card.path {
            None => {
                let pack = PACKS.iter().find(|p| p.name == card.name);
                vec![action("remix", strings::REMIX).on_click(cx.listener(
                    move |ed, _, window, cx| {
                        if let Some(pack) = pack {
                            ed.act(cx, window, move |wb, window, cx| {
                                wb.export_theme_template(pack, window, cx)
                            })
                        }
                    },
                ))]
            }
            Some(path) => {
                let (edit, remove) = (path.clone(), path.clone());
                let name = card.name.clone();
                vec![
                    action("edit", strings::EDIT).on_click(cx.listener(
                        move |ed, _, window, cx| {
                            let path = edit.clone();
                            ed.act(cx, window, move |wb, window, cx| {
                                wb.open_path(path, window, cx)
                            })
                        },
                    )),
                    action("remove", strings::REMOVE).on_click(cx.listener(
                        move |ed, _, window, cx| {
                            let (path, name) = (remove.clone(), name.clone());
                            ed.act(cx, window, move |wb, window, cx| {
                                wb.remove_theme(path, &name, window, cx)
                            })
                        },
                    )),
                ]
            }
        };
        let title = div()
            .flex()
            .items_baseline()
            .gap(px(10.))
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(card.name.clone()),
            )
            .when(in_use, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(link)
                        .child(strings::IN_USE),
                )
            })
            .child(div().flex_1())
            .children(actions);
        let mut halves = div().flex().gap(px(8.)).mt(px(8.));
        for (ix, half) in card.halves.iter().enumerate() {
            halves = halves.child(self.render_half(card, ix, half.value == current, cx));
        }
        div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(metrics::CARD_WIDTH))
            .max_w(px(metrics::CARD_MAX_WIDTH))
            .min_w_0()
            .child(title)
            .child(
                div()
                    .text_color(muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(card.about.clone()),
            )
            .child(halves)
            .into_any_element()
    }

    /// A small editor in the colors of one half; a click shows the theme.
    fn render_half(
        &self,
        card: &Card,
        ix: usize,
        current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let half = &card.halves[ix];
        let p = &half.palette;
        let ring = if current {
            color(cx.theme(), "focusBorder")
        } else {
            color(cx.theme(), "widget.border")
        };
        let hover = color(cx.theme(), "focusBorder");
        let on = |c: nv_theme::Rgba| hsla_of(c);
        let selector = format!("theme-use-{}", slug(&half.value));
        let line = |parts: Vec<(&'static str, nv_theme::Rgba)>| {
            let mut row = div().h(px(metrics::CODE_LINE)).flex().whitespace_nowrap();
            for (text, c) in parts {
                row = row.child(div().text_color(on(c)).child(text));
            }
            row
        };
        let nbsp = "\u{a0}";
        let code = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .bg(on(p.background))
            .py(px(7.))
            .font_family("Menlo")
            .text_size(px(metrics::CODE_SIZE))
            .line_height(px(metrics::CODE_LINE))
            .children([
                line(vec![("// say hi", p.comment)]).px(px(8.)),
                line(vec![
                    ("fn", p.keyword),
                    (nbsp, p.text),
                    ("greet", p.function),
                    ("(", p.text),
                    ("n", p.variable),
                    (":", p.text),
                    (nbsp, p.text),
                    ("u8", p.ty),
                    (") {", p.text),
                ])
                .px(px(8.)),
                line(vec![
                    (nbsp, p.text),
                    (nbsp, p.text),
                    ("print", p.function),
                    ("(", p.text),
                    ("\"hello\"", p.string),
                    (");", p.text),
                ])
                .px(px(8.))
                .bg(on(p.selection)),
                line(vec![
                    (nbsp, p.text),
                    (nbsp, p.text),
                    ("n", p.variable),
                    (nbsp, p.text),
                    ("+", p.text),
                    (nbsp, p.text),
                    ("42", p.number),
                ])
                .px(px(8.)),
                line(vec![("}", p.text)]).px(px(8.)),
            ]);
        let bar = |c: nv_theme::Rgba, w: f32| div().h(px(3.)).w(px(w)).rounded(px(2.)).bg(on(c));
        let label = match (card.halves.len(), half.is_dark()) {
            (1, _) => "Use",
            (_, false) => Variant::Day.label(),
            (_, true) => Variant::Night.label(),
        };
        let status_ink = nv_theme::ink_on(p.statusbar);
        let siblings = card.halves.clone();
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex_1()
            .min_w_0()
            .cursor_pointer()
            .rounded(px(metrics::RADIUS + 2.))
            .border_2()
            .border_color(ring)
            .hover(move |s| s.border_color(hover))
            .overflow_hidden()
            .child(
                div()
                    .h(px(14.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded_t(px(metrics::RADIUS))
                    .bg(on(p.frame))
                    .children(
                        [p.red, p.yellow, p.green]
                            .map(|c| div().size(px(5.)).rounded(px(3.)).bg(on(c))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .child(
                        div()
                            .w(px(38.))
                            .flex_none()
                            .p(px(7.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .bg(on(p.sidebar))
                            .child(bar(p.muted, 16.))
                            .child(bar(p.accent, 24.))
                            .child(bar(p.text, 20.))
                            .child(bar(p.green, 22.))
                            .child(bar(p.yellow, 14.)),
                    )
                    .child(code),
            )
            .child(
                div()
                    .h(px(20.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_b(px(metrics::RADIUS))
                    .bg(on(p.statusbar))
                    .text_color(on(status_ink))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label)
                    .when(current, |d| {
                        d.child(icon(Icon::Check, px(12.), on(status_ink)))
                    }),
            )
            .on_click(cx.listener(move |ed, _, window, cx| {
                let halves = siblings.clone();
                ed.act(cx, window, move |wb, window, cx| {
                    wb.use_theme(&halves, ix, window, cx)
                })
            }))
            .into_any_element()
    }
}

/// A file or element name for `name`: `My Theme!` is `my-theme`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "theme" } else { out }.to_string()
}

impl Workbench {
    /// Settings on its Themes tab.
    pub fn open_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_editor(Scope::User, None, window, cx);
        if let Some(view) = self.settings_editor_view() {
            view.update(cx, |ed, cx| ed.show_gallery(cx));
        }
    }

    /// Show theme `pick` of a card, and make the card's halves the ones light and dark mode
    /// use.
    pub fn use_theme(
        &mut self,
        halves: &[Half],
        pick: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let follow = theming::bool_setting(&self.settings, theming::AUTO_DETECT);
        let pair = halves.len() > 1;
        for (ix, half) in halves.iter().enumerate() {
            let preferred = if half.is_dark() {
                theming::PREFERRED_DARK
            } else {
                theming::PREFERRED_LIGHT
            };
            if (pair || follow)
                && theming::string_setting(&self.settings, preferred) != half.value
                && self
                    .write_theme_setting(preferred, &half.value, window, cx)
                    .is_err()
            {
                // The writer said why.
                return;
            }
            if ix == pick && !follow {
                self.save_theme_setting(theming::COLOR_THEME, &half.value, window, cx);
            }
        }
    }

    /// `window.autoDetectColorScheme`, from the theme in use: its card's halves become the
    /// pair, so turning it on changes no more than the hour asks for.
    fn follow_system_theme(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on {
            let current = cx.theme().name.clone();
            let card = PACKS
                .iter()
                .map(Card::of)
                .chain(your_cards(cx))
                .find(|c| c.halves.iter().any(|h| h.value == current));
            if let Some(card) = card.filter(|c| c.halves.len() > 1) {
                let ix = card.halves.iter().position(|h| h.value == current);
                self.use_theme(&card.halves, ix.unwrap_or(0), window, cx);
            }
        }
        let change = Change::Set(theming::AUTO_DETECT.into(), serde_json::json!(on));
        self.write_setting(Scope::User, &change, DirtyPolicy::Refuse, window, cx)
            .ok();
    }

    /// Another of our packs, by chance, by day or by night as the theme in use is.
    pub fn surprise_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = matches!(
            cx.theme().kind,
            ThemeKind::Dark | ThemeKind::HighContrastDark
        );
        let current = nv_theme::pack_of(&cx.theme().name).map(|(p, _)| p.name);
        let others: Vec<&Pack> = PACKS.iter().filter(|p| Some(p.name) != current).collect();
        let chance = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_micros() as usize);
        let card = Card::of(others[chance % others.len()]);
        self.use_theme(&card.halves, usize::from(dark), window, cx);
    }

    /// Save a pack file made from `pack` where the user says, and open it.
    pub fn export_theme_template(
        &mut self,
        pack: &'static Pack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = format!("My {}", pack.name);
        let dir = self.default_save_dir();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{}.json", slug(&name))));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            update_workbench(&this, cx, |wb, window, cx| {
                let path = if path.extension().is_none() {
                    path.with_extension("json")
                } else {
                    path
                };
                let text = nv_theme::template(pack, &name);
                match nv_fs::write_atomic(&path, text.as_bytes()) {
                    Ok(()) => {
                        wb.open_path(path, window, cx);
                        wb.notify_info(strings::EXPORTED, cx);
                    }
                    Err(err) => {
                        wb.notify_error(format!("The template could not be saved: {err}"), cx);
                    }
                }
            })
            .await;
        })
        .detach();
    }

    /// Pick a theme file and add it to the user's themes.
    pub fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            update_workbench(&this, cx, |wb, window, cx| {
                wb.import_theme_file(&path, window, cx)
            })
            .await;
        })
        .detach();
    }

    /// Copy the theme file at `path` into the themes folder and show its theme. A theme of
    /// that name is replaced only when the user says so.
    pub fn import_theme_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = settings::user_themes_dir(cx) else {
            return;
        };
        let (name, text, dest) = match plan_import(path, &dir) {
            Ok(plan) => plan,
            Err(why) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                self.notify_error(format!("“{file}” was not imported: {why}"), cx);
                return;
            }
        };
        let there = std::fs::read(&dest).ok();
        if there.is_none() || there.as_deref() == Some(text.as_bytes()) {
            return self.finish_import(dest, text, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("“{name}” is already one of your themes. Replace it?"),
            Some("Its colors are replaced with those of the file you picked."),
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                update_workbench(&this, cx, |wb, window, cx| {
                    wb.finish_import(dest, text, window, cx)
                })
                .await;
            }
        })
        .detach();
    }

    fn finish_import(
        &mut self,
        dest: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let written = dest
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| nv_fs::write_atomic(&dest, text.as_bytes()).map_err(|e| e.to_string()));
        if let Err(err) = written {
            self.notify_error(format!("The theme could not be saved: {err}"), cx);
            return;
        }
        let notes = nv_theme::read_theme_file(&dest).map_or_else(|_| Vec::new(), |r| r.notes);
        let Some(card) = Card::of_file(dest) else {
            return;
        };
        let dark = matches!(
            cx.theme().kind,
            ThemeKind::Dark | ThemeKind::HighContrastDark
        );
        let pick = card.halves.iter().position(|h| h.is_dark() == dark);
        self.use_theme(&card.halves, pick.unwrap_or(0), window, cx);
        // The theme in use can be the one replaced, under the same name.
        self.apply_color_theme(window, true, cx);
        self.open_themes(window, cx);
        if notes.is_empty() {
            self.notify_info(format!("“{}” is in your themes.", card.name), cx);
        } else {
            let more = match notes.len() {
                0..=3 => String::new(),
                n => format!("; and {} more", n - 3),
            };
            let first = notes.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
            self.notify_warning(
                format!(
                    "“{}” is in your themes. Worth fixing: {first}{more}.",
                    card.name
                ),
                cx,
            );
        }
    }

    /// Move one of the user's theme files to the Trash, after asking.
    pub fn remove_theme(
        &mut self,
        path: PathBuf,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = settings::user_themes_dir(cx) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Remove “{name}” from your themes?"),
            Some("Its file moves to the Trash."),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(0) = answer.await {
                update_workbench(&this, cx, |wb, window, cx| {
                    if let Err(err) = nv_workspace::move_to_trash(&path, &dir) {
                        wb.notify_error(format!("The theme was not removed: {err}"), cx);
                    }
                    // Without its file, the theme in use is the default one.
                    wb.apply_color_theme(window, true, cx);
                    if let Some(view) = wb.settings_editor_view() {
                        view.update(cx, |ed, cx| ed.reload_gallery(cx));
                    }
                })
                .await;
            }
        })
        .detach();
    }
}

/// The name, text and place in `dir` of the theme file at `path`, or why it cannot be one of
/// the user's themes.
fn plan_import(path: &Path, dir: &Path) -> Result<(String, String, PathBuf), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_THEME_BYTES {
        return Err("it is too large to be a theme".into());
    }
    let mut text = std::fs::read_to_string(path)
        .map_err(|_| "it is not a text file that can be read".to_string())?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let explain = |err: nv_theme::ThemeError| match err {
        nv_theme::ThemeError::MissingInclude(file) => {
            format!("it needs another file, “{file}”")
        }
        nv_theme::ThemeError::Json(why) => format!("it is not a theme file ({why})"),
        other => other.to_string(),
    };
    let mut read = nv_theme::read_theme_text(&text, &stem).map_err(explain)?;
    if !nv_theme::looks_like_theme(&text) {
        return Err("it has no theme colors in it".into());
    }
    // One of the app's own names would always mean the app's theme.
    let taken = |r: &nv_theme::FileContents| {
        r.themes
            .iter()
            .any(|(label, ..)| nv_theme::builtin_theme_id(label).is_some())
    };
    if taken(&read) {
        let name = serde_json::json!(format!("My {}", read.name)).to_string();
        text = nv_jsonc::set_top_level_property(&text, "name", &name)
            .ok_or("its name could not be changed")?;
        read = nv_theme::read_theme_text(&text, &stem).map_err(explain)?;
    }
    let listed = nv_theme::list_user_themes(dir);
    let same = listed
        .iter()
        .find(|e| read.themes.iter().any(|(label, ..)| *label == e.label));
    let dest = match same {
        Some(entry) => entry.path.clone(),
        None => {
            let slug = slug(&read.name);
            (1..)
                .map(|n| match n {
                    1 => dir.join(format!("{slug}.json")),
                    n => dir.join(format!("{slug}-{n}.json")),
                })
                .find(|p| !p.exists())
                .expect("a free name")
        }
    };
    Ok((read.name, text, dest))
}

pub(crate) fn register_gallery_commands(
    reg: &mut nv_command::Registry<crate::globals::AppHandler>,
) {
    use crate::commands::register_on_workbench as register;
    let category = Some("Preferences");
    register(
        reg,
        "notvscode.themes.open",
        "Themes",
        category,
        |wb, window, cx| wb.open_themes(window, cx),
    );
    register(
        reg,
        "notvscode.themes.surprise",
        "Surprise Me with a Theme",
        category,
        |wb, window, cx| wb.surprise_theme(window, cx),
    );
    register(
        reg,
        "notvscode.themes.import",
        "Import Theme...",
        category,
        |wb, window, cx| wb.import_theme(window, cx),
    );
    register(
        reg,
        "notvscode.themes.export",
        "Export Theme Template...",
        category,
        |wb, window, cx| wb.export_theme_template(current_pack(cx), window, cx),
    );
}
