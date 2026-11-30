//! A window with the agent panel, driving the scripted fake agent in process.
#![allow(dead_code)] // each test binary uses a different subset

use gpui::{
    AnyWindowHandle, Context, Entity, Focusable, Render, TestAppContext, VisualTestContext, Window,
    WindowHandle, div, prelude::*, px,
};
use nv_agent_host::{AgentRef, AgentSession, Input};
use nv_agent_panel::{AgentPanel, Agents, ChatColors, Documents, Launcher, NoEditors};
use nv_agents::{AgentSpec, Detected, Protocol};
use nv_fake_agent::{Script, Step, Turn, in_process};
use nv_jsonrpc::Peer;
use nv_keymap::ContextKeys;
use nv_theme::Theme;
use nv_threads::{Thread, ThreadStore};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

static ISOLATE: std::sync::Once = std::sync::Once::new();
static GIT_HOME: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();

extern "C" fn remove_git_home() {
    if let Some(home) = GIT_HOME.get() {
        let _ = std::fs::remove_dir_all(home.path());
    }
}

/// Every git of this test binary (the test's and the panel's worktree commands) runs with a
/// temp HOME, no system config and an empty global config: nothing of the user's (aliases,
/// credential helpers, `includeIf`, `core.fsmonitor`) reaches a test (pre-audit G-03).
pub fn isolate() {
    ISOLATE.call_once(|| {
        let home = GIT_HOME.get_or_init(|| tempfile::tempdir().unwrap());
        let global = home.path().join("gitconfig");
        std::fs::write(&global, "").unwrap();
        // SAFETY: runs once, before `main` (below), while the process has one thread.
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("GIT_CONFIG_GLOBAL", &global);
            libc::atexit(remove_git_home);
        }
    });
}

/// Runs before `main`: `set_var` is not safe once the test threads read the environment.
#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};

#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static ISOLATE_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn init() {
        isolate();
    }
    init
};

pub fn spec(id: &str, name: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        name: name.into(),
        command: format!("nv-{id}"),
        args: Vec::new(),
        env: BTreeMap::new(),
        protocol: Protocol::Acp,
        builtin: true,
    }
}

/// Two installed fake agents and one that is not installed.
pub fn agents() -> Agents {
    let installed = |spec| Detected {
        spec,
        binary: Some(PathBuf::from("/usr/bin/true")),
        version: Some("1.0.0".into()),
    };
    Agents {
        list: vec![
            installed(spec("fake", "Fake Agent")),
            installed(spec("other", "Other Agent")),
            Detected {
                spec: spec("missing", "Missing Agent"),
                binary: None,
                version: None,
            },
        ],
        path_var: String::new(),
        warnings: Vec::new(),
    }
}

pub fn steps(steps: serde_json::Value) -> Script {
    Script {
        turns: vec![Turn {
            when: None,
            steps: serde_json::from_value::<Vec<Step>>(steps).expect("steps"),
        }],
        ..Script::default()
    }
}

/// Starts the fake agent with the script for its id; records who was started on what.
#[derive(Default)]
pub struct FakeLauncher {
    pub scripts: RefCell<BTreeMap<String, Script>>,
    pub started: RefCell<Vec<(String, usize)>>,
}

impl Launcher for FakeLauncher {
    fn start(
        &self,
        agent: &Detected,
        _: &str,
        cwd: PathBuf,
        thread: Thread,
        store: Option<ThreadStore>,
    ) -> io::Result<(AgentSession, async_channel::Receiver<Input>)> {
        let script = self
            .scripts
            .borrow()
            .get(&agent.spec.id)
            .cloned()
            .unwrap_or_default();
        self.started
            .borrow_mut()
            .push((agent.spec.id.clone(), thread.entries.len()));
        let (reader, writer) = in_process(script);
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

pub struct Host {
    pub panel: Entity<AgentPanel>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // The aux bar card's width.
        div().w(px(292.)).h(px(700.)).child(self.panel.clone())
    }
}

pub struct Harness {
    pub window: WindowHandle<Host>,
    pub any: AnyWindowHandle,
    pub panel: Entity<AgentPanel>,
    pub launcher: Rc<FakeLauncher>,
    pub dir: tempfile::TempDir,
    pub cx: VisualTestContext,
}

pub fn colors() -> ChatColors {
    ChatColors::from_theme(&Theme::dark_2026())
}

pub fn setup(cx: &mut TestAppContext, script: Script) -> Harness {
    setup_with(cx, script, Some(agents()), None)
}

pub fn setup_with(
    cx: &mut TestAppContext,
    script: Script,
    agents: Option<Agents>,
    store: Option<ThreadStore>,
) -> Harness {
    setup_in(cx, script, agents, store, |dir| dir.to_path_buf())
}

/// A git repository with one commit, in `dir`.
pub fn git_repo(dir: &Path) {
    isolate();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .expect("git")
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(dir.join("main.rs"), "fn main() {}\n").expect("write");
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
}

/// Like [`setup_with`], with the panel working in the folder `cwd` makes in the test's
/// directory.
pub fn setup_in(
    cx: &mut TestAppContext,
    script: Script,
    agents: Option<Agents>,
    store: Option<ThreadStore>,
    cwd: impl FnOnce(&Path) -> PathBuf,
) -> Harness {
    setup_docs(cx, script, agents, store, cwd, Rc::new(NoEditors))
}

/// [`setup_in`] with the editors `docs` (a fake that records what the panel asks of them).
pub fn setup_docs(
    cx: &mut TestAppContext,
    script: Script,
    agents: Option<Agents>,
    store: Option<ThreadStore>,
    cwd: impl FnOnce(&Path) -> PathBuf,
    docs: Rc<dyn Documents>,
) -> Harness {
    // The fake agent answers from its own threads.
    cx.executor().allow_parking();
    cx.update(|cx| nv_icons::register(cx).expect("codicons"));
    let dir = tempfile::tempdir().expect("tempdir");
    let cwd = cwd(&dir.path().canonicalize().expect("canonical"));
    let launcher = Rc::new(FakeLauncher::default());
    launcher.scripts.borrow_mut().insert("fake".into(), script);
    let l = launcher.clone();
    let window = cx.add_window(move |window, cx| {
        let panel = cx.new(|cx| {
            let mut p = AgentPanel::new(colors(), cwd, store, l, docs, cx);
            p.watch_focus(window, cx);
            if let Some(agents) = agents {
                p.set_agents(agents, cx);
            }
            p
        });
        let focus = panel.read(cx).input().focus_handle(cx);
        window.focus(&focus, cx);
        Host { panel }
    });
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    let panel = window.update(cx, |h, _, _| h.panel.clone()).unwrap();
    let any: AnyWindowHandle = window.into();
    let vcx = VisualTestContext::from_window(any, cx);
    cx.run_until_parked();
    Harness {
        window,
        any,
        panel,
        launcher,
        dir,
        cx: vcx,
    }
}

impl Harness {
    /// Click-free focus on the chat input (buttons take focus when clicked).
    pub fn focus_input(&mut self) {
        let panel = self.panel.clone();
        self.cx.update(|window, cx| {
            let focus = panel.read(cx).input().focus_handle(cx);
            window.focus(&focus, cx);
        });
    }

    pub fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
    }

    pub fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
    }

    pub fn read<R>(&mut self, f: impl FnOnce(&AgentPanel, &gpui::App) -> R) -> R {
        self.panel.read_with(&self.cx, |p, cx| f(p, cx))
    }

    pub fn input_text(&mut self) -> String {
        self.read(|p, cx| p.input().read(cx).text().to_string())
    }

    /// Run the app until `done` holds (the fake agent answers from its own thread).
    pub fn until(&mut self, what: &str, done: impl Fn(&AgentPanel, &gpui::App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.cx.run_until_parked();
            if self.read(|p, cx| done(p, cx)) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn context(&mut self) -> ContextKeys {
        let panel = self.panel.clone();
        self.cx.run_until_parked();
        self.cx.update(|_, cx| {
            let mut ctx = ContextKeys::new();
            panel.read(cx).write_context(&mut ctx, cx);
            ctx
        })
    }

    /// The bounds of the element tagged `selector`, if it was painted.
    pub fn bounds(&mut self, selector: &'static str) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        self.cx.debug_bounds(selector)
    }

    pub fn click(&mut self, selector: &'static str) {
        let b = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not on screen"));
        self.cx.simulate_click(b.center(), gpui::Modifiers::none());
        self.cx.run_until_parked();
    }
}

/// The text of the last response in the panel's thread.
pub fn said(p: &AgentPanel) -> String {
    p.thread()
        .entries
        .iter()
        .rev()
        .find_map(|e| match e {
            nv_threads::Entry::Agent { parts, .. } => Some(
                parts
                    .iter()
                    .filter_map(|p| match p {
                        nv_threads::Part::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}
