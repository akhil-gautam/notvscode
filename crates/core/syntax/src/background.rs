//! Parse jobs for big texts: a thread with its own `Parser`, a snapshot of the rope (a
//! clone shares the text, it is not a copy) and a clone of the current tree (a reference
//! count) as the old tree. The result comes back over a channel the owner polls.
use crate::Language;
use nv_text::Rope;
use std::{
    ops::ControlFlow,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};
use tree_sitter::{ParseOptions, ParseState, Parser, Tree};

/// Jobs whose thread is alive.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// How many parse threads are alive right now (a test checks a dropped state cancels its job).
#[doc(hidden)]
pub fn parse_jobs_running() -> usize {
    RUNNING.load(Ordering::SeqCst)
}

/// Counts a thread for as long as it lives, a panic included.
struct Alive;
impl Alive {
    fn new() -> Self {
        RUNNING.fetch_add(1, Ordering::SeqCst);
        Alive
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A running parse: the result (`None`: timed out, cancelled or failed), and the flag that
/// stops it.
pub(crate) struct Job {
    pub rx: Receiver<Option<Tree>>,
    pub cancel: Arc<AtomicBool>,
}

/// Parses `rope` on a new thread, from `old_tree` (already edited to match `rope`). After
/// `delay` (tests), which a cancel cuts short. `None` when no thread could be started.
pub(crate) fn spawn(
    language: &Arc<Language>,
    rope: Rope,
    old_tree: Option<Tree>,
    timeout: Duration,
    delay: Duration,
) -> Option<Job> {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let ts_language = language.ts_language();
    let (tx, rx) = channel();
    let alive = Alive::new();
    let started = std::thread::Builder::new()
        .name("syntax-parse".into())
        .spawn(move || {
            let _alive = alive;
            let wake = Instant::now() + delay;
            while let Some(left) = wake.checked_duration_since(Instant::now()) {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(left.min(Duration::from_millis(5)));
            }
            let mut parser = Parser::new();
            if parser.set_language(&ts_language).is_err() {
                tx.send(None).ok();
                return;
            }
            // A timeout past the clock's range means no deadline.
            let deadline = Instant::now().checked_add(timeout);
            let mut on_progress = |_: &ParseState| {
                if flag.load(Ordering::Relaxed) || deadline.is_some_and(|d| Instant::now() >= d) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            };
            // Raw chunks, never clipped: tree-sitter may resume between `\r` and `\n`.
            let mut input = |byte: usize, _: tree_sitter::Point| rope.bytes_from(byte);
            let tree = parser.parse_with_options(
                &mut input,
                old_tree.as_ref(),
                Some(ParseOptions::new().progress_callback(&mut on_progress)),
            );
            tx.send(tree).ok();
        });
    match started {
        Ok(_) => Some(Job { rx, cancel }),
        Err(err) => {
            // The closure never ran, so `alive` was dropped with it.
            tracing::warn!(%err, "could not start a parse thread; parsing in place");
            None
        }
    }
}
