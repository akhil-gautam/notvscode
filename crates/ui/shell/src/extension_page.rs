//! An extension's page (`workbench.editor.extension`): what it is, what can be done with it, and
//! its description, in a tab.
use crate::{
    documents::{PaneDoc, PaneKind, update_workbench},
    extensions::Extensions,
    extensions_view::{Item, State, item_of, short},
    git_tab::draw::one_line,
    globals::ThemeExt,
    markdown_preview::MarkdownPreview,
    theme_ext::color,
    workbench::Workbench,
};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FontWeight, Render, WeakEntity, Window, div,
    img, prelude::*, px,
};
use nv_extensions::{ExtensionId, GalleryError, Untrusted};
use nv_icons::{Icon, icon};
use nv_process::CancelToken;
use nv_workspace::OpenMode;
use std::path::{Path, PathBuf};

/// `.extension-editor > .header`: the picture and the space around it.
const PICTURE: f32 = 96.;
const AROUND: f32 = 20.;
const NO_TEXT: &str = "No README available.";

enum Text {
    Waiting,
    /// Why there is none.
    None(String),
    Here(Entity<MarkdownPreview>),
}

pub struct ExtensionPage {
    wb: WeakEntity<Workbench>,
    /// As it was last seen: the store's numbers stay when it is installed and removed.
    item: Item,
    text: Text,
    focus: FocusHandle,
    cancel: CancelToken,
}

impl Drop for ExtensionPage {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The README of an installed extension, and the folder it is in.
fn readme_in(folder: &Path) -> Option<String> {
    let named = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.eq_ignore_ascii_case("readme.md")
    };
    let all = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path());
    let bytes = std::fs::read(all.into_iter().find(named)?).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

impl Workbench {
    /// Whether `id` may not run here because the folder is not trusted.
    pub(crate) fn held_back(&self, id: &ExtensionId, cx: &App) -> bool {
        let here = cx.try_global::<Extensions>().and_then(|a| a.find(id));
        here.is_some_and(|e| e.enabled && e.manifest.untrusted == Untrusted::Off)
            && !self.is_workspace_trusted()
    }

    /// Shows the page of `item`. `keep`: the keyboard stays where it is, and the next page takes
    /// this one's tab.
    pub(crate) fn open_extension_page(
        &mut self,
        item: Item,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = keep.then(|| window.focused(cx)).flatten();
        let mode = match keep {
            true => OpenMode::Preview,
            false => OpenMode::Pinned,
        };
        let kind = PaneKind::Extension(item.id.key());
        let of = |p: &PaneDoc| p.kind == kind;
        let open = self
            .documents
            .iter()
            .find(|d| d.pane.as_ref().is_some_and(of));
        if let Some(doc) = open.map(|d| d.id) {
            self.show_document(doc, mode, window, cx);
        } else {
            let (wb, title) = (cx.weak_entity(), format!("Extension: {}", item.title));
            let page = cx.new(|cx| {
                cx.observe_global::<Extensions>(|_, cx| cx.notify())
                    .detach();
                ExtensionPage {
                    wb,
                    item,
                    text: Text::Waiting,
                    focus: cx.focus_handle(),
                    cancel: CancelToken::new(),
                }
            });
            self.read_extension_text(&page, window, cx);
            let pane = PaneDoc {
                kind,
                focus: page.read(cx).focus.clone(),
                view: page.into(),
            };
            self.insert_pane(pane, Some(&title), mode, window, cx);
        }
        match front {
            Some(front) => window.focus(&front, cx),
            None => self.focus_active_editor(window, cx),
        }
    }

    /// Gets the description: from the disk when it is installed, else from the store.
    fn read_extension_text(
        &mut self,
        page: &Entity<ExtensionPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        let (id, cancel) = {
            let p = page.read(cx);
            (p.item.id.clone(), p.cancel.clone())
        };
        let folder = all.find(&id).map(|e| e.folder.clone());
        let gallery = all.gallery();
        let dir = folder.clone();
        let text = cx.background_executor().spawn(async move {
            if let Some(text) = folder.as_deref().and_then(readme_in) {
                return Ok(Some(text));
            }
            let release = gallery.release(&id, &cancel)?;
            gallery.readme(&release, &cancel)
        });
        let page = page.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let text = text.await;
            let show =
                move |wb: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                    wb.show_extension_text(&page, text, dir, window, cx)
                };
            update_workbench(&this, cx, show).await;
        })
        .detach();
    }

    fn show_extension_text(
        &mut self,
        page: &WeakEntity<ExtensionPage>,
        text: Result<Option<String>, GalleryError>,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Closed since.
        let Some(page) = page.upgrade() else { return };
        let text = match text {
            Ok(Some(text)) if !text.trim().is_empty() => {
                Text::Here(self.markdown_of(&text, folder, window, cx))
            }
            Ok(_) => Text::None(NO_TEXT.into()),
            Err(why) => Text::None(why.to_string()),
        };
        page.update(cx, |p, cx| {
            p.text = text;
            cx.notify();
        });
    }
}

type Act = fn(&mut Workbench, ExtensionId, &mut Window, &mut Context<Workbench>);

impl ExtensionPage {
    /// Takes in what changed since: installed, switched off, a newer version.
    fn refresh(&mut self, cx: &App) {
        let Some(all) = cx.try_global::<Extensions>() else {
            return;
        };
        let old = &self.item;
        let item = match item_of(&old.id, all) {
            Some(now) => Item {
                downloads: old.downloads,
                rating: old.rating,
                verified: old.verified,
                deprecated: old.deprecated,
                picture: now.picture.or_else(|| old.picture.clone()),
                ..now
            },
            None => Item {
                state: match all.is_busy(&old.id) {
                    true => State::Busy,
                    false => State::Available,
                },
                ..old.clone()
            },
        };
        self.item = item;
    }

    fn button(
        &self,
        label: &'static str,
        main: bool,
        act: Act,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let (bg, fg, over) = match main {
            true => (
                "extensionButton.prominentBackground",
                "extensionButton.prominentForeground",
                "extensionButton.prominentHoverBackground",
            ),
            false => (
                "button.secondaryBackground",
                "button.secondaryForeground",
                "button.secondaryHoverBackground",
            ),
        };
        let over = color(t, over);
        let (wb, id) = (self.wb.clone(), self.item.id.clone());
        div()
            .id(label)
            .debug_selector(move || format!("extension-page-{label}"))
            .h(px(26.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(4.))
            .bg(color(t, bg))
            .text_color(color(t, fg))
            .hover(move |d| d.bg(over))
            .on_click(move |_, window, cx| {
                let id = id.clone();
                wb.update(cx, |wb, cx| act(wb, id, window, cx)).ok();
            })
            .child(label)
            .into_any_element()
    }

    fn buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all: &[(&'static str, bool, Act)] = match self.item.state {
            State::Available => &[("Install", true, Workbench::install_extension)],
            State::Busy => &[("Cancel", false, |wb, id, _, cx| {
                wb.cancel_extension(&id, cx)
            })],
            State::Installed { on, newer } => {
                let update: (_, _, Act) = ("Update", true, Workbench::install_extension);
                let off: (_, _, Act) = ("Disable", false, |wb, id, window, cx| {
                    wb.enable_extension(id, false, window, cx)
                });
                let enable: (_, _, Act) = ("Enable", true, |wb, id, window, cx| {
                    wb.enable_extension(id, true, window, cx)
                });
                let gone: (_, _, Act) = ("Uninstall", false, Workbench::uninstall_extension);
                let switch = if on { off } else { enable };
                let list = newer.then_some(update).into_iter().chain([switch, gone]);
                return list.map(|(l, m, a)| self.button(l, m, a, cx)).collect();
            }
        };
        let all = all.iter();
        all.map(|(l, m, a)| self.button(l, *m, *a, cx)).collect()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let buttons = self.buttons(cx);
        let held = self
            .wb
            .upgrade()
            .is_some_and(|wb| wb.read(cx).held_back(&self.item.id, cx));
        let (t, item) = (cx.theme(), &self.item);
        let quiet = color(t, "descriptionForeground");
        let letter = item.title.chars().next().unwrap_or('?').to_uppercase();
        let picture = div()
            .flex_none()
            .size(px(PICTURE))
            .rounded(px(10.))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when(item.picture.is_none(), |d| {
                d.bg(color(t, "badge.background"))
                    .text_color(color(t, "badge.foreground"))
                    .text_size(px(40.))
                    .child(letter.to_string())
            })
            .children(item.picture.clone().map(|p| img(p).size(px(PICTURE))));
        let fact = |i: Option<Icon>, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(i.map(|i| icon(i, px(14.), quiet)))
                .child(text)
        };
        let sure = color(t, "extensionIcon.verifiedForeground");
        let link = color(t, "textLink.foreground");
        let id = &item.id;
        let store = format!(
            "https://open-vsx.org/extension/{}/{}",
            id.publisher(),
            id.name()
        );
        let facts = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(14.))
            .text_color(quiet)
            .child(
                fact(None, id.publisher().to_string()).when(item.verified, |d| {
                    d.child(icon(Icon::VerifiedFilled, px(14.), sure))
                }),
            )
            .child(format!("v{}", item.version))
            .children((item.downloads).map(|n| fact(Some(Icon::CloudDownload), short(n))))
            .children((item.rating).map(|r| fact(Some(Icon::StarFull), format!("{r:.1}"))))
            .child(
                div()
                    .id("extension-page-store")
                    .cursor_pointer()
                    .text_color(link)
                    .hover(|d| d.underline())
                    .on_click(move |_, _, cx| {
                        nv_agent_panel::open_web_link(&store, cx);
                    })
                    .child("Open VSX"),
            );
        let off = matches!(item.state, State::Installed { on: false, .. });
        let here = cx.try_global::<Extensions>().and_then(|a| a.find(&item.id));
        let idle = here.is_some_and(|e| !crate::extension_data::does_something(&e.manifest));
        let note = match () {
            _ if held => Some("Disabled in Restricted Mode: trust this folder to use it."),
            _ if off => Some("Disabled"),
            _ if idle => Some("Nothing in this extension works in this app yet."),
            _ if item.deprecated => Some("Its publisher no longer looks after this extension."),
            _ => None,
        };
        div()
            .flex_none()
            .p(px(AROUND))
            .flex()
            .gap(px(AROUND))
            .border_b_1()
            .border_color(color(t, "widget.border"))
            .child(picture)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        one_line()
                            .text_size(px(24.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(item.title.clone()),
                    )
                    .child(facts)
                    .child(div().child(item.about.clone()))
                    .child(
                        div()
                            .pt(px(4.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(buttons)
                            .children(note.map(|text| {
                                div()
                                    .debug_selector(|| "extension-page-note".into())
                                    .text_color(quiet)
                                    .child(text)
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for ExtensionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(cx);
        let header = self.header(cx);
        let t = cx.theme();
        let message = |text: String| {
            div()
                .debug_selector(|| "extension-page-message".into())
                .p(px(AROUND))
                .text_color(color(t, "descriptionForeground"))
                .child(text)
                .into_any_element()
        };
        let text = match &self.text {
            Text::Waiting => message("Loading...".into()),
            Text::None(why) => message(why.clone()),
            Text::Here(text) => text.clone().into_any_element(),
        };
        div()
            .id("extension-page")
            .debug_selector(|| "extension-page".into())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .bg(color(t, "editor.background"))
            .text_color(color(t, "editor.foreground"))
            .child(header)
            .child(div().flex_1().min_h_0().child(text))
    }
}
