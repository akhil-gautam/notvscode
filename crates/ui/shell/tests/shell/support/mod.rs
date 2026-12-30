//! Shared harness for the shell's file tests: a workbench window with a temp directory.
#![allow(dead_code)] // each test binary uses a different subset

pub mod fake;
pub mod git;
pub mod menus;

use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use nv_agent_host::{AgentRef, AgentSession, Input};
use nv_agent_panel::{AgentPanel, Agents, Launcher};
use nv_agents::{AgentSpec, Detected, Protocol};
use nv_fake_agent::{Script, Step, Turn, in_process};
use nv_jsonrpc::Peer;
use nv_keymap::ContextKeys;
use nv_shell::{Workbench, chat::AgentHostGlobal};
use nv_threads::{Thread, ThreadStore};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Harness {
    pub window: WindowHandle<Workbench>,
    pub any: AnyWindowHandle,
    _dir: tempfile::TempDir,
    pub dir: PathBuf,
}

/// A workbench whose chat view has no agents.
pub fn setup(cx: &mut TestAppContext) -> Harness {
    start(cx, None::<fn(&Path) -> Script>, |_| {})
}

/// [`setup`], with `configure` run after `init` and before the window opens.
pub fn setup_with(cx: &mut TestAppContext, configure: impl FnOnce(&mut gpui::App)) -> Harness {
    start(cx, None::<fn(&Path) -> Script>, configure)
}

/// A workbench whose chat view runs the fake agent in the temp directory, on the script
/// `script` makes for that directory.
pub fn setup_chat(cx: &mut TestAppContext, script: impl FnOnce(&Path) -> Script) -> Harness {
    // The fake agent answers from its own threads.
    cx.executor().allow_parking();
    start(cx, Some(script), |_| {})
}

/// [`setup_chat`], with `configure` run after `init` and before the window opens.
pub fn setup_chat_with(
    cx: &mut TestAppContext,
    script: impl FnOnce(&Path) -> Script,
    configure: impl FnOnce(&mut gpui::App),
) -> Harness {
    cx.executor().allow_parking();
    start(cx, Some(script), configure)
}

fn start(
    cx: &mut TestAppContext,
    script: Option<impl FnOnce(&Path) -> Script>,
    configure: impl FnOnce(&mut gpui::App),
) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    let script = script.map(|f| f(&path));
    let agents = match &script {
        Some(_) => Agents {
            list: vec![Detected {
                spec: fake_spec(),
                binary: Some(PathBuf::from("/usr/bin/true")),
                version: Some("1.0.0".into()),
            }],
            ..Agents::default()
        },
        None => Agents::default(),
    };
    let host = AgentHostGlobal {
        launcher: Rc::new(FakeLauncher(script.unwrap_or_default())),
        agents: Some(agents),
        store: None,
        cwd: Some(path.clone()),
    };
    cx.update(|cx| {
        nv_shell::init(cx);
        cx.set_global(host);
        // The harness's folders are trusted unless a test says otherwise (`configure` runs
        // after this and may load its own `storage.json`).
        let trusted = path.clone();
        nv_shell::folder::update_storage(cx, move |s| {
            s.workspace_trust.set_paths_trust(&[trusted], true)
        });
        // Nothing here starts a program outside the app or reads the machine's shell list: the
        // external terminal fails (a test that wants it records the call with its own
        // runner) and Select Default Profile finds no shells.
        cx.set_global(nv_shell::terminal_actions::ExternalTerminalRunner(Rc::new(
            |_, _, _| Err(std::io::Error::other("no external terminal in tests")),
        )));
        cx.set_global(nv_shell::terminal_actions::ProfileSources {
            shells: Some(String::new()),
            exists: Arc::new(|_: &Path| false),
        });
        configure(cx);
    });
    let window = cx.add_window(Workbench::new);
    // The test platform does not activate new windows; focus events need an active one.
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    Harness {
        window,
        any: window.into(),
        _dir: dir,
        dir: path,
    }
}

fn fake_spec() -> AgentSpec {
    AgentSpec {
        id: "fake".into(),
        name: "Fake Agent".into(),
        command: "nv-fake".into(),
        args: Vec::new(),
        env: BTreeMap::new(),
        protocol: Protocol::Acp,
        builtin: true,
    }
}

/// One turn of fake agent steps.
pub fn steps(steps: serde_json::Value) -> Script {
    Script {
        turns: vec![Turn {
            when: None,
            steps: serde_json::from_value::<Vec<Step>>(steps).expect("steps"),
        }],
        ..Script::default()
    }
}

/// Starts the fake agent in process.
struct FakeLauncher(Script);

impl Launcher for FakeLauncher {
    fn start(
        &self,
        agent: &Detected,
        _: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)> {
        let (reader, writer) = in_process(self.0.clone());
        let (peer, peer_rx) = Peer::from_streams(reader, writer);
        Ok(AgentSession::connect(
            AgentRef::of(&agent.spec),
            peer,
            peer_rx,
            cwd,
            thread,
            store,
        ))
    }
}

impl Harness {
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    pub fn open(&self, cx: &mut TestAppContext, path: &Path) {
        let path = path.to_path_buf();
        self.window
            .update(cx, |wb, window, cx| wb.open_path(path, window, cx))
            .unwrap();
        cx.run_until_parked();
    }

    pub fn text(&self, cx: &mut TestAppContext) -> String {
        self.window
            .update(cx, |wb, _, cx| {
                wb.active_view()
                    .map(|v| v.read(cx).editor().text())
                    .unwrap_or_default()
            })
            .unwrap()
    }

    pub fn title(&self, cx: &mut TestAppContext) -> String {
        self.window.update(cx, |wb, _, _| wb.title.clone()).unwrap()
    }

    /// The window's edited dot (some document is dirty).
    pub fn edited(&self, cx: &mut TestAppContext) -> bool {
        self.window.update(cx, |wb, _, _| wb.edited).unwrap()
    }

    /// The status bar's message (the last error).
    pub fn status_message(&self, cx: &mut TestAppContext) -> Option<String> {
        self.window
            .update(cx, |wb, _, _| wb.status_message())
            .unwrap()
    }

    pub fn status(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.window
            .update(cx, |wb, _, cx| wb.status_items(cx))
            .unwrap()
    }

    /// The context keys a keystroke in this window would see.
    pub fn context(&self, cx: &mut TestAppContext) -> ContextKeys {
        self.window.update(cx, |wb, _, cx| wb.context(cx)).unwrap()
    }

    pub fn context_true(&self, cx: &mut TestAppContext, key: &str) -> bool {
        self.context(cx).is_true(key)
    }

    pub fn panel(&self, cx: &mut TestAppContext) -> gpui::Entity<AgentPanel> {
        self.window
            .update(cx, |wb, _, _| wb.agent_panel.clone())
            .unwrap()
    }

    /// Run the app until `done` holds for the chat view (the fake agent answers from its own
    /// thread).
    pub fn until(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&AgentPanel, &gpui::App) -> bool,
    ) {
        let panel = self.panel(cx);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if panel.read_with(cx, |p, cx| done(p, cx)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The command `keys` runs in this window now, if any.
    pub fn resolves(&self, cx: &mut TestAppContext, keys: &str) -> Option<String> {
        let ctx = self.context(cx);
        let ks = gpui::Keystroke::parse(keys).unwrap();
        let chord = nv_shell::keys::to_chord(&ks)?;
        cx.update(|cx| {
            let km = &cx.global::<nv_shell::KeymapGlobal>().keymap;
            match km.resolve_chords(&[], &[chord], &ctx).0 {
                nv_keymap::Resolution::Match { command, .. } => Some(command),
                _ => None,
            }
        })
    }

    pub fn tabs(&self, cx: &mut TestAppContext) -> usize {
        self.window
            .update(cx, |wb, _, _| wb.documents.len())
            .unwrap()
    }
}

impl Harness {
    /// Where the element tagged `debug_selector(selector)` was drawn in the last frame.
    pub fn bounds(
        &self,
        cx: &mut TestAppContext,
        selector: &'static str,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let mut vcx = gpui::VisualTestContext::from_window(self.any, cx);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        vcx.debug_bounds(selector)
    }

    /// A list row spans its `view`, less `inset` at each side: all of it takes the pointer,
    /// not only its icon and text.
    pub fn assert_row_fills(
        &self,
        cx: &mut TestAppContext,
        row: &'static str,
        view: &'static str,
        inset: f32,
    ) {
        let r = self.bounds(cx, row).expect(row);
        let v = self.bounds(cx, view).expect(view);
        assert_eq!(
            (r.left() - v.left(), v.right() - r.right()),
            (gpui::px(inset), gpui::px(inset)),
            "{row} in {view}: {r:?} in {v:?}"
        );
    }

    /// A left click in the middle of the element tagged `selector`.
    pub fn click(&self, cx: &mut TestAppContext, selector: &'static str) {
        let bounds = self
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"));
        let mut vcx = gpui::VisualTestContext::from_window(self.any, cx);
        vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }
}
