//! The Extensions view over a store that is made up here: nothing reaches the net.
use crate::support::{self, Harness};
use gpui::TestAppContext;
use nv_extensions::{ExtensionId, Fetch, FetchError, Gallery, Store, Version};
use nv_process::CancelToken;
use nv_shell::{
    extensions::{Extensions, load_extensions},
    extensions_view::{Row, State},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use zip::{ZipWriter, write::SimpleFileOptions};

/// Answers by the part of the address, and what was asked.
#[derive(Clone, Default)]
struct Net {
    answers: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Net {
    fn put(&self, at: &str, answer: impl Into<Vec<u8>>) {
        self.answers
            .lock()
            .unwrap()
            .insert(at.into(), answer.into());
    }

    /// Puts an extension into the store.
    fn add(&self, id: &str, version: &str, needs: &[&str]) {
        let (publisher, name) = id.split_once('.').unwrap();
        let package = package(id, version);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p");
        std::fs::write(&file, &package).unwrap();
        let base = format!("https://open-vsx.org/f/{id}-{version}");
        self.put(
            &format!("{base}.md"),
            format!("# About {name}\n\nIt does things."),
        );
        let needs: Vec<Value> = needs
            .iter()
            .map(|n| n.split_once('.').unwrap())
            .map(|(p, n)| json!({"namespace": p, "extension": n}))
            .collect();
        let of = json!({"extensions": [{
            "namespace": publisher, "name": name, "version": version, "preRelease": false,
            "engines": {"vscode": "^1.90.0"}, "dependencies": needs,
            "files": {"download": format!("{base}.vsix"), "sha256": format!("{base}.sha256"),
                "readme": format!("{base}.md")},
        }]});
        self.put(
            &format!("extensionId={id}&targetPlatform=universal"),
            of.to_string(),
        );
        self.put(&format!("{base}.vsix"), package);
        let sum = nv_extensions::gallery::checksum(&file).unwrap();
        self.put(&format!("{base}.sha256"), sum);
    }

    fn asked(&self, part: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|u| u.contains(part)).count()
    }
}

impl Fetch for Net {
    fn get(&self, url: &str, _: &CancelToken) -> Result<Vec<u8>, FetchError> {
        self.asked.lock().unwrap().push(url.into());
        let answers = self.answers.lock().unwrap();
        // The longest part that fits is the one that was meant.
        let hits = answers.iter().filter(|(k, _)| url.contains(k.as_str()));
        let hit = hits.max_by_key(|(k, _)| k.len());
        hit.map(|(_, v)| v.clone())
            .ok_or_else(|| FetchError::Failed("404".into()))
    }

    fn download(
        &self,
        url: &str,
        to: &Path,
        _: u64,
        cancel: &CancelToken,
    ) -> Result<(), FetchError> {
        std::fs::write(to, self.get(url, cancel)?).map_err(|e| FetchError::Failed(e.to_string()))
    }
}

fn package(id: &str, version: &str) -> Vec<u8> {
    let (publisher, name) = id.split_once('.').unwrap();
    let manifest = json!({
        "publisher": publisher, "name": name, "version": version, "engines": {"vscode": "^1.90.0"},
        "displayName": format!("The {name}"), "description": "does things", "main": "./main.js",
    });
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("extension/package.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(manifest.to_string().as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn found(id: &str, title: &str) -> Value {
    let (publisher, name) = id.split_once('.').unwrap();
    json!({
        "namespace": publisher, "name": name, "displayName": title, "version": "1.0.0",
        "description": "does things", "downloadCount": 1_234_567, "averageRating": 4.5,
        "verified": true, "files": {},
    })
}

/// A window whose store holds `a.tool` (which needs `b.base`) and `b.base`.
fn setup(cx: &mut TestAppContext) -> (Harness, Net, PathBuf) {
    let net = Net::default();
    net.put("targetPlatform=", r#"{"extensions": []}"#);
    net.put("extension-control", r#"{"malicious": []}"#);
    let popular = json!({"extensions": [found("a.tool", "The tool"), found("b.base", "The base")]});
    net.put("sortBy=downloadCount", popular.to_string());
    let one = json!({"extensions": [found("a.tool", "The tool")]});
    net.put("query=tool", one.to_string());
    net.put("query=nothing", r#"{"extensions": []}"#);
    net.add("a.tool", "1.0.0", &["b.base"]);
    net.add("b.base", "1.0.0", &[]);
    let theirs = net.clone();
    let h = support::setup_with(cx, |_| {});
    let root = h.dir.join("extensions");
    cx.update(|cx| {
        let gallery = Gallery::new(Box::new(theirs), "darwin-arm64", Version::new(1, 143, 0));
        load_extensions(
            Extensions::new(Store::new(&root), gallery, root.join("../pictures")),
            cx,
        );
    });
    cx.run_until_parked();
    (h, net, root)
}

fn run(h: &Harness, cx: &mut TestAppContext, command: &str) {
    h.window
        .update(cx, |wb, window, cx| wb.run_command(command, window, cx))
        .unwrap();
    cx.run_until_parked();
}

/// The list in short: `# Title 2`, `a.tool 1.0.0 Available`, or a message.
fn list(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    cx.run_until_parked();
    let rows = h
        .window
        .update(cx, |wb, _, cx| wb.extension_rows(cx))
        .unwrap();
    let text = |r: Row| match r {
        Row::Title(t, n, _) => format!("# {t} {n}"),
        Row::Message(m) => m,
        Row::Item(i) => match i.state {
            State::Installed { on, newer } => {
                format!("{} {} on={on} newer={newer}", i.id, i.version)
            }
            s => format!("{} {} {s:?}", i.id, i.version),
        },
    };
    rows.into_iter().map(text).collect()
}

fn type_in(h: &Harness, cx: &mut TestAppContext, text: &str) {
    h.window
        .update(cx, |wb, _, cx| {
            let q = wb.extensions_view().unwrap().query.clone();
            q.update(cx, |i, cx| i.set_text(text, cx));
        })
        .unwrap();
    cx.run_until_parked();
}

fn errors(h: &Harness, cx: &mut TestAppContext) -> Vec<String> {
    h.window
        .update(cx, |wb, _, _| {
            let all = wb.notifications().items().iter();
            all.map(|n| n.raw_message().to_string()).collect()
        })
        .unwrap()
}

fn dialog(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.window
        .update(cx, |wb, _, cx| wb.dialog_message_for_test(cx))
        .unwrap()
}

#[gpui::test]
fn the_view_lists_the_stores_most_used_and_searches_after_a_pause(cx: &mut TestAppContext) {
    let (h, net, _) = setup(cx);
    h.click(cx, "activity-extensions");
    assert_eq!(
        list(&h, cx),
        [
            "# Popular 2",
            "a.tool 1.0.0 Available",
            "b.base 1.0.0 Available"
        ]
    );
    assert!(h.bounds(cx, "extension-row-1").is_some());
    assert!(h.bounds(cx, "sidebar-message").is_none());
    type_in(&h, cx, "to");
    type_in(&h, cx, "tool");
    assert!(h.bounds(cx, "extensions-waiting").is_some());
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(list(&h, cx), ["a.tool 1.0.0 Available"]);
    assert_eq!(
        net.asked("query=to&"),
        0,
        "typed on before the pause was over"
    );
    type_in(&h, cx, "nothing");
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(list(&h, cx), ["No extensions found."]);
    // Without the net it says why, and the same words ask again.
    type_in(&h, cx, "offline");
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(
        list(&h, cx),
        ["the extension store could not be reached: 404"]
    );
    net.put("query=offline", r#"{"extensions": []}"#);
    run(&h, cx, "workbench.view.extensions");
    assert_eq!(list(&h, cx), ["No extensions found."]);
}

#[gpui::test]
fn installing_asks_about_new_publishers_once_and_brings_what_is_needed(cx: &mut TestAppContext) {
    let (h, net, root) = setup(cx);
    run(&h, cx, "workbench.view.extensions");
    h.click(cx, "extension-install-1");
    let question = "Do you trust the publisher \"a\" and 1 other?";
    assert_eq!(dialog(&h, cx).as_deref(), Some(question));
    assert_eq!(
        net.asked(".vsix"),
        0,
        "nothing is downloaded before the answer"
    );
    h.click(cx, "dialog-button-1");
    assert!(!root.join("a.tool-1.0.0").exists());
    assert!(
        list(&h, cx).contains(&"a.tool 1.0.0 Available".to_string()),
        "as before"
    );

    h.click(cx, "extension-install-1");
    h.click(cx, "dialog-button-0");
    assert_eq!(
        list(&h, cx),
        [
            "# Installed 2",
            "b.base 1.0.0 on=true newer=false",
            "a.tool 1.0.0 on=true newer=false",
            "# Popular 2",
            "a.tool 1.0.0 on=true newer=false",
            "b.base 1.0.0 on=true newer=false",
        ]
    );
    assert!(root.join("a.tool-1.0.0/package.json").is_file());
    assert!(errors(&h, cx).is_empty());

    // Needed by another: it stays, and the reason shows.
    let id = |s: &str| ExtensionId::parse(s).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.uninstall_extension(id("a.tool"), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    h.window
        .update(cx, |wb, window, cx| {
            wb.install_extension(id("a.tool"), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(dialog(&h, cx), None, "trusted since");
    assert!(root.join("a.tool-1.0.0/package.json").is_file());
}

#[gpui::test]
fn an_installed_one_is_switched_updated_and_removed_from_its_menu(cx: &mut TestAppContext) {
    let (h, net, root) = setup(cx);
    let file = h.dir.join("mine.vsix");
    std::fs::write(&file, package("b.base", "1.0.0")).unwrap();
    h.window
        .update(cx, |wb, window, cx| {
            wb.show_extensions(window, cx);
            wb.install_extension_package(file, window, cx)
        })
        .unwrap();
    type_in(&h, cx, "@installed");
    assert_eq!(list(&h, cx), ["b.base 1.0.0 on=true newer=false"]);
    h.click(cx, "extension-row-0");
    run(&h, cx, "notvscode.extensions.disable");
    assert_eq!(list(&h, cx), ["b.base 1.0.0 on=false newer=false"]);

    net.add("b.base", "1.1.0", &[]);
    run(&h, cx, "workbench.extensions.action.checkForUpdates");
    assert_eq!(list(&h, cx), ["b.base 1.0.0 on=false newer=true"]);
    h.click(cx, "extension-update-0");
    h.click(cx, "dialog-button-0");
    assert_eq!(list(&h, cx), ["b.base 1.1.0 on=false newer=false"]);
    assert!(!root.join("b.base-1.0.0").exists());

    run(&h, cx, "notvscode.extensions.enable");
    assert_eq!(list(&h, cx), ["b.base 1.1.0 on=true newer=false"]);
    run(&h, cx, "notvscode.extensions.uninstall");
    assert_eq!(list(&h, cx), ["No extensions found."]);
    assert!(errors(&h, cx).is_empty());
}

#[gpui::test]
fn a_damaged_download_installs_nothing_and_says_so(cx: &mut TestAppContext) {
    let (h, net, root) = setup(cx);
    net.put(
        "b.base-1.0.0.vsix",
        "something else entirely, and longer than the other name",
    );
    net.put(
        "https://open-vsx.org/f/b.base-1.0.0.vsix",
        "not the package",
    );
    run(&h, cx, "workbench.view.extensions");
    h.click(cx, "extension-install-1");
    h.click(cx, "dialog-button-0");
    let want = "Unable to install extension 'a.tool': the download of b.base is damaged";
    assert_eq!(errors(&h, cx), [want]);
    assert!(list(&h, cx).contains(&"a.tool 1.0.0 Available".to_string()));
    assert!(
        !root.join("a.tool-1.0.0").exists(),
        "nor the one that needs it"
    );
}

#[gpui::test]
fn the_arrow_keys_walk_from_the_box_through_the_list(cx: &mut TestAppContext) {
    let (h, _, _) = setup(cx);
    run(&h, cx, "workbench.view.extensions");
    let mut keys = |k: &str| {
        cx.simulate_keystrokes(h.any, k);
        cx.run_until_parked();
        run(&h, cx, "workbench.extensions.action.copyExtensionId");
        cx.read_from_clipboard().and_then(|c| c.text())
    };
    assert_eq!(keys("down").as_deref(), Some("a.tool"));
    assert_eq!(keys("down").as_deref(), Some("b.base"));
    assert_eq!(keys("down").as_deref(), Some("b.base"));
    assert_eq!(keys("up").as_deref(), Some("a.tool"));
    keys("up");
    cx.simulate_input(h.any, "x");
    let text = h
        .window
        .update(cx, |wb, _, cx| {
            wb.extensions_view()
                .unwrap()
                .query
                .read(cx)
                .text()
                .to_string()
        })
        .unwrap();
    assert_eq!(text, "x", "back in the box");
}

/// The name of the tab in front.
fn page(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    cx.run_until_parked();
    let name = |wb: &nv_shell::Workbench| wb.active_document()?.virtual_name.clone();
    h.window.update(cx, |wb, _, _| name(wb)).unwrap()
}

#[gpui::test]
fn an_extension_has_a_page_with_its_description_and_buttons(cx: &mut TestAppContext) {
    let (h, net, root) = setup(cx);
    run(&h, cx, "workbench.view.extensions");
    h.click(cx, "extension-row-1");
    assert_eq!(page(&h, cx).as_deref(), Some("Extension: The tool"));
    assert!(h.bounds(cx, "extension-page").is_some());
    assert!(h.bounds(cx, "markdown-preview").is_some(), "its text");
    assert_eq!(net.asked("a.tool-1.0.0.md"), 1);
    assert!(h.bounds(cx, "extension-page-Uninstall").is_none());
    // The list kept the keyboard. Without the net a page says why it has no text.
    let mut answers = net.answers.lock().unwrap();
    answers.remove("https://open-vsx.org/f/b.base-1.0.0.md");
    drop(answers);
    cx.simulate_keystrokes(h.any, "down");
    cx.simulate_keystrokes(h.any, "enter");
    assert_eq!(page(&h, cx).as_deref(), Some("Extension: The base"));
    assert!(h.bounds(cx, "extension-page-message").is_some());
    h.click(cx, "extension-page-Install");
    h.click(cx, "dialog-button-0");
    assert!(root.join("b.base-1.0.0/package.json").is_file());
    assert!(h.bounds(cx, "extension-page-Install").is_none());
    h.click(cx, "extension-page-Disable");
    assert!(h.bounds(cx, "extension-page-note").is_some());
    h.click(cx, "extension-page-Enable");
    h.click(cx, "extension-page-Uninstall");
    assert!(h.bounds(cx, "extension-page-Install").is_some());
    assert!(!root.join("b.base-1.0.0").exists());
    assert!(errors(&h, cx).is_empty());
}
