//! What the manifests of extensions add to the window besides commands: view containers, views,
//! the text of empty views, menu items, and the icons of commands.
use crate::extension_commands::intern;
use nv_extensions::Installed;
use nv_keymap::{ContextKeys, WhenExpr};
use nv_theme::ThemeKind;
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::HashMap,
    path::{Path, PathBuf},
};

/// A picture: one of the icon font's, or files of the extension.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Picture {
    Glyph(char),
    Files { light: PathBuf, dark: PathBuf },
}

impl Picture {
    /// The `icon` of something in a manifest of the extension in `folder`.
    fn of(icon: &Value, folder: &Path) -> Option<Picture> {
        if let Some(text) = icon.as_str() {
            let name = text.strip_prefix("$(").and_then(|t| t.strip_suffix(')'));
            return match name {
                Some(name) => nv_icons::codicon(name).map(Picture::Glyph),
                None => inside(folder, text).map(|f| Picture::Files {
                    light: f.clone(),
                    dark: f,
                }),
            };
        }
        let file = |which: &str| inside(folder, icon[which].as_str()?);
        let (light, dark) = (file("light"), file("dark"));
        Some(Picture::Files {
            light: light.clone().or(dark.clone())?,
            dark: dark.or(light)?,
        })
    }
}

/// The file `relative` of the extension in `folder`, if that is in there.
fn inside(folder: &Path, relative: &str) -> Option<PathBuf> {
    use std::path::Component;
    let relative = Path::new(relative);
    let fine = |c| matches!(c, Component::Normal(_) | Component::CurDir);
    relative
        .components()
        .all(fine)
        .then(|| folder.join(relative))
}

/// A view container: an item of the activity bar or a tab of the panel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Container {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) icon: Option<Picture>,
    pub(crate) in_panel: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct View {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) container: &'static str,
    when: When,
    pub(crate) collapsed: bool,
    /// Its content is a web page.
    pub(crate) is_web: bool,
}

impl View {
    pub(crate) fn shows(&self, ctx: &ContextKeys) -> bool {
        self.when.holds(ctx)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct MenuItem {
    pub(crate) command: &'static str,
    when: When,
    pub(crate) group: String,
    pub(crate) order: f64,
    /// The label of a menu of its own, whose name `command` is then.
    pub(crate) submenu: Option<&'static str>,
}

/// A `when` clause.
#[derive(Clone, Debug)]
enum When {
    Always,
    If(WhenExpr),
    /// It could not be read.
    Never,
}

impl When {
    fn of(v: &Value) -> When {
        match v.as_str().filter(|w| !w.trim().is_empty()) {
            None => When::Always,
            Some(text) => WhenExpr::parse(text).map_or(When::Never, When::If),
        }
    }

    fn holds(&self, ctx: &ContextKeys) -> bool {
        match self {
            When::Always => true,
            When::If(w) => w.eval(ctx),
            When::Never => false,
        }
    }
}

/// A colour theme.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExtensionTheme {
    pub(crate) label: String,
    /// What the setting has for it.
    pub(crate) id: String,
    pub(crate) kind: ThemeKind,
    path: PathBuf,
}

impl ExtensionTheme {
    pub(crate) fn file(&self) -> nv_theme::ThemeFile {
        nv_theme::ThemeFile {
            path: self.path.clone(),
            variant: None,
            known_as: Some((self.id.clone(), self.kind)),
        }
    }
}

/// The colour themes of a manifest.
fn themes_of<'a>(e: &'a Installed) -> impl Iterator<Item = ExtensionTheme> + 'a {
    list(&e.manifest.json["contributes"]["themes"]).filter_map(|t| {
        let path = inside(&e.folder, t["path"].as_str()?)?;
        let label = text(&t["label"]).or(t["id"].as_str());
        let label = label.map(str::to_string);
        let label = label.or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))?;
        Some(ExtensionTheme {
            id: t["id"].as_str().unwrap_or(&label).to_string(),
            label,
            kind: ThemeKind::from_ui_theme(t["uiTheme"].as_str().unwrap_or("vs-dark"))
                .unwrap_or(ThemeKind::Dark),
            path,
        })
    })
}

/// The theme a setting of `value` means, of those in `installed`.
pub(crate) fn theme_in(installed: &[Installed], value: &str) -> Option<ExtensionTheme> {
    let on = installed.iter().filter(|e| e.enabled);
    on.flat_map(themes_of).find(|t| t.is(value))
}

impl ExtensionTheme {
    pub(crate) fn is(&self, value: &str) -> bool {
        self.id == value || self.label == value
    }
}

/// Everything the extensions that are switched on add.
#[derive(Default)]
pub(crate) struct Points {
    pub(crate) containers: Vec<Container>,
    pub(crate) views: Vec<View>,
    /// The colours they bring: what each is in the kinds of themes.
    colors: HashMap<String, Value>,
    menus: HashMap<String, Vec<MenuItem>>,
    pub(crate) themes: Vec<ExtensionTheme>,
    /// The kinds of files they know.
    pub(crate) languages: nv_icon_theme::Languages,
    /// A file of snippets, and the languages it is for (none: it says so itself).
    pub(crate) snippets: Vec<(PathBuf, Option<&'static str>, &'static str)>,
    /// What they change of the defaults of settings.
    pub(crate) defaults: Vec<Value>,
    icons: HashMap<&'static str, Picture>,
    /// What an empty view says, by view.
    welcome: HashMap<String, Vec<(String, When)>>,
}

fn text(v: &Value) -> Option<&str> {
    v.as_str().or_else(|| v["value"].as_str())
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

impl Points {
    pub(crate) fn of(installed: &[Installed]) -> Points {
        let mut all = Points::default();
        for e in installed.iter().filter(|e| e.enabled) {
            all.add(&e.manifest.json["contributes"], &e.folder);
            all.themes.extend(themes_of(e));
            let name = intern(&e.manifest.display_name);
            for s in list(&e.manifest.json["contributes"]["snippets"]) {
                if let Some(path) = s["path"].as_str().and_then(|p| inside(&e.folder, p)) {
                    let language = s["language"].as_str().map(intern);
                    all.snippets.push((path, language, name));
                }
            }
            let defaults = &e.manifest.json["contributes"]["configurationDefaults"];
            if defaults.is_object() {
                all.defaults.push(defaults.clone());
            }
        }
        let on = installed.iter().filter(|e| e.enabled);
        let languages = on.flat_map(|e| list(&e.manifest.json["contributes"]["languages"]));
        all.languages = nv_icon_theme::Languages::of_manifests(languages);
        // `navigation` first, then the groups by name; in a group by number.
        for menu in all.menus.values_mut() {
            let first = |i: &MenuItem| i.group != "navigation";
            menu.sort_by(|a, b| {
                let groups = first(a).cmp(&first(b)).then_with(|| a.group.cmp(&b.group));
                groups.then(a.order.partial_cmp(&b.order).unwrap_or(Ordering::Equal))
            });
        }
        all
    }

    fn add(&mut self, contributes: &Value, folder: &Path) {
        for (place, in_panel) in [("activitybar", false), ("panel", true)] {
            for c in list(&contributes["viewsContainers"][place]) {
                let (Some(id), Some(title)) = (c["id"].as_str(), text(&c["title"])) else {
                    continue;
                };
                if self.container(id).is_none() {
                    self.containers.push(Container {
                        id: intern(id),
                        title: intern(title),
                        icon: Picture::of(&c["icon"], folder),
                        in_panel,
                    });
                }
            }
        }
        for (container, views) in contributes["views"].as_object().into_iter().flatten() {
            for v in list(views) {
                let (Some(id), Some(name)) = (v["id"].as_str(), text(&v["name"])) else {
                    continue;
                };
                if self.view(id).is_none() {
                    self.views.push(View {
                        id: intern(id),
                        name: intern(name),
                        container: intern(container),
                        when: When::of(&v["when"]),
                        collapsed: matches!(v["visibility"].as_str(), Some("collapsed" | "hidden")),
                        is_web: v["type"] == "webview",
                    });
                }
            }
        }
        for w in list(&contributes["viewsWelcome"]) {
            if let (Some(view), Some(contents)) = (w["view"].as_str(), text(&w["contents"])) {
                let all = self.welcome.entry(view.to_string()).or_default();
                all.push((contents.to_string(), When::of(&w["when"])));
            }
        }
        for c in list(&contributes["colors"]) {
            if let Some(id) = c["id"].as_str() {
                self.colors.insert(id.to_string(), c["defaults"].clone());
            }
        }
        let labels = list(&contributes["submenus"]);
        let labels = labels.filter_map(|s| Some((s["id"].as_str()?, intern(text(&s["label"])?))));
        let labels: HashMap<&str, &'static str> = labels.collect();
        for (menu, items) in contributes["menus"].as_object().into_iter().flatten() {
            let items = list(items).filter_map(|i| {
                let group = i["group"].as_str().unwrap_or_default();
                let (group, order) = group.split_once('@').unwrap_or((group, ""));
                let submenu = i["submenu"].as_str();
                let label = submenu.map(|id| labels.get(id).copied().unwrap_or(""));
                Some(MenuItem {
                    command: intern(i["command"].as_str().or(submenu)?),
                    submenu: label,
                    when: When::of(&i["when"]),
                    group: group.to_string(),
                    order: order.parse().unwrap_or(0.0),
                })
            });
            self.menus.entry(menu.clone()).or_default().extend(items);
        }
        let commands = &contributes["commands"];
        let one = commands.is_object().then_some(commands);
        for c in list(commands).chain(one) {
            if let (Some(id), Some(icon)) = (c["command"].as_str(), Picture::of(&c["icon"], folder))
            {
                self.icons.insert(intern(id), icon);
            }
        }
    }

    pub(crate) fn container(&self, id: &str) -> Option<&Container> {
        self.containers.iter().find(|c| c.id == id)
    }

    pub(crate) fn view(&self, id: &str) -> Option<&View> {
        self.views.iter().find(|v| v.id == id)
    }

    pub(crate) fn all_views(&self) -> &[View] {
        &self.views
    }

    pub(crate) fn views_of<'a>(&'a self, container: &'a str) -> impl Iterator<Item = &'a View> {
        self.views.iter().filter(move |v| v.container == container)
    }

    /// What colour `id` is in a theme that does not say: a colour, or the id of another.
    pub(crate) fn color(&self, id: &str, kind: ThemeKind) -> Option<&str> {
        let all = self.colors.get(id)?;
        let (own, like) = match kind {
            ThemeKind::Light => ("light", "light"),
            ThemeKind::Dark => ("dark", "dark"),
            ThemeKind::HighContrastLight => ("highContrastLight", "light"),
            ThemeKind::HighContrastDark => ("highContrast", "dark"),
        };
        all[own].as_str().or_else(|| all[like].as_str())
    }

    pub(crate) fn color_ids(&self) -> impl Iterator<Item = &str> {
        self.colors.keys().map(String::as_str)
    }

    /// Whether any extension adds to `menu`, in whatever context.
    pub(crate) fn has_menu(&self, menu: &str) -> bool {
        self.menus.get(menu).is_some_and(|m| !m.is_empty())
    }

    /// The items of `menu` that show in `ctx`, in order.
    pub(crate) fn menu<'a>(
        &'a self,
        menu: &str,
        ctx: &'a ContextKeys,
    ) -> impl Iterator<Item = &'a MenuItem> {
        let all = self.menus.get(menu).into_iter().flatten();
        all.filter(|i| i.when.holds(ctx))
    }

    pub(crate) fn icon(&self, command: &str) -> Option<&Picture> {
        self.icons.get(command)
    }

    /// What `view` says while it is empty.
    pub(crate) fn welcome(&self, view: &str, ctx: &ContextKeys) -> Vec<&str> {
        let all = self.welcome.get(view).into_iter().flatten();
        let shown = all.filter(|(_, when)| when.holds(ctx));
        shown.map(|(text, _)| text.as_str()).collect()
    }
}

/// A piece of a view's welcome text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Piece {
    Text(String),
    Link { label: String, target: String },
}

/// The lines of a view's welcome text. A line that is nothing but a link is a button.
pub(crate) fn welcome_lines(text: &str) -> Vec<Vec<Piece>> {
    let line = |line: &str| {
        let (mut pieces, mut rest) = (Vec::new(), line);
        let mut plain = String::new();
        while let Some(at) = rest.find('[') {
            let link = rest[at + 1..].split_once("](").and_then(|(label, after)| {
                // A target can have a title after it: `[label](target "title")`.
                let (target, after) = after.split_once(')')?;
                let target = target.split_whitespace().next()?;
                (!label.contains(['[', ']'])).then_some((label, target, after))
            });
            let Some((label, target, after)) = link else {
                plain.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
                continue;
            };
            plain.push_str(&rest[..at]);
            if !plain.is_empty() {
                pieces.push(Piece::Text(std::mem::take(&mut plain)));
            }
            pieces.push(Piece::Link {
                label: label.to_string(),
                target: target.to_string(),
            });
            rest = after;
        }
        plain.push_str(rest);
        if !plain.is_empty() {
            pieces.push(Piece::Text(plain));
        }
        pieces
    };
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn points() -> Points {
        let mut all = Points::default();
        all.add(
            &json!({
                "viewsContainers": {
                    "activitybar": [{"id": "box", "title": "Box", "icon": "media/box.svg"}],
                    "panel": [{"id": "log", "title": "Log", "icon": "$(output)"}],
                },
                "views": {"box": [
                    {"id": "things", "name": "Things"},
                    {"id": "extra", "name": "Extra", "when": "more", "visibility": "collapsed"},
                ]},
                "viewsWelcome": [{"view": "things", "contents": "None.", "when": "!more"}],
                "menus": {"view/title": [
                    {"command": "z", "group": "b"},
                    {"command": "late", "group": "navigation@10", "when": "view == things"},
                    {"command": "soon", "group": "navigation@2", "when": "view == things"},
                    {"command": "other", "group": "navigation", "when": "view == extra"},
                    {"command": "broken", "when": "(("},
                ]},
                "commands": [
                    {"command": "soon", "title": "S", "icon": "$(add)"},
                    {"command": "late", "title": "L", "icon": {"light": "light/l.svg", "dark": "dark/d.svg"}},
                    {"command": "out", "title": "O", "icon": "../../outside.svg"},
                ],
            }),
            Path::new("/ext"),
        );
        all.menus.values_mut().for_each(|m| m.reverse());
        all
    }

    #[test]
    fn containers_views_and_icons_are_read() {
        let all = points();
        let file = Picture::Files {
            light: "/ext/media/box.svg".into(),
            dark: "/ext/media/box.svg".into(),
        };
        assert_eq!(all.container("box").unwrap().icon, Some(file));
        assert!(all.container("log").unwrap().in_panel);
        let mut ctx = ContextKeys::new();
        let shown = |ctx: &ContextKeys| -> Vec<&str> {
            let views = all.views_of("box").filter(|v| v.shows(ctx));
            views.map(|v| v.id).collect()
        };
        assert_eq!(shown(&ctx), ["things"]);
        assert_eq!(all.welcome("things", &ctx), ["None."]);
        ctx.set_bool("more", true);
        assert_eq!(shown(&ctx), ["things", "extra"]);
        assert!(all.welcome("things", &ctx).is_empty());
        assert!(matches!(all.icon("soon"), Some(Picture::Glyph(_))));
        assert!(all.icon("out").is_none(), "a file outside the extension");
    }

    #[test]
    fn a_menu_is_sorted_and_says_only_what_fits() {
        let mut all = points();
        let (items, mut ctx) = (all.menus.remove("view/title").unwrap(), ContextKeys::new());
        all.menus.insert("view/title".into(), items);
        for menu in all.menus.values_mut() {
            menu.sort_by(|a, b| a.order.total_cmp(&b.order));
        }
        ctx.set("view", "things");
        let of: Vec<&str> = all.menu("view/title", &ctx).map(|i| i.command).collect();
        assert_eq!(of, ["z", "soon", "late"]);
    }

    #[test]
    fn welcome_text_has_links_and_buttons() {
        let lines =
            welcome_lines("No [x] here.\n[Add](command:a.b)\nSee [docs](https://d \"D\") now.");
        let link = |label: &str, target: &str| Piece::Link {
            label: label.into(),
            target: target.into(),
        };
        let text = |t: &str| Piece::Text(t.into());
        assert_eq!(lines[0], [text("No [x] here.")]);
        assert_eq!(lines[1], [link("Add", "command:a.b")]);
        let docs = link("docs", "https://d");
        assert_eq!(lines[2], [text("See "), docs, text(" now.")]);
    }
}
