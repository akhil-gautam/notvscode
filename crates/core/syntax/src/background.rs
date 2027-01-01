//! Parse jobs for big texts, run by one shared worker thread: every document's job goes into
//! one queue, the visible documents' first and, among equals, the newest. A job holds a
//! snapshot of the rope (a clone shares the text, it is not a copy) and a clone of the
//! current tree (a reference count) as the old tree. The result comes back over a channel the
//! owner polls. The worker never runs two parses at once, so restoring many big documents
//! costs one parse's working memory, not one per document.
//!
//! Big trees are also dropped here, off the UI thread: freeing millions of nodes takes
//! tens of milliseconds.
use crate::{Language, Symbol, budget::Account, outline::symbols_of};
use nv_text::Rope;
use std::{
    ops::ControlFlow,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    thread::ThreadId,
    time::{Duration, Instant},
};
use tree_sitter::{ParseOptions, ParseState, Parser, Tree};

/// Jobs queued or running.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
/// Parses running on the worker right now, and the most there ever were.
static EXECUTING: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// Source of recency stamps, and of generations: monotonic, never reused.
static STAMP: AtomicU64 = AtomicU64::new(1);
/// Parses the worker has started (tests).
static STARTED: AtomicUsize = AtomicUsize::new(0);

/// How many parses the worker has started since the process began (tests).
#[doc(hidden)]
pub fn parses_executed() -> usize {
    STARTED.load(Ordering::SeqCst)
}

/// How many parse jobs are queued or running right now (a test checks a dropped state
/// cancels its job).
#[doc(hidden)]
pub fn parse_jobs_running() -> usize {
    RUNNING.load(Ordering::SeqCst)
}

/// The most parses that ever ran at once since [`reset_parse_peak`] (the worker keeps it at 1).
#[doc(hidden)]
pub fn parse_peak_concurrency() -> usize {
    PEAK.load(Ordering::SeqCst)
}

#[doc(hidden)]
pub fn reset_parse_peak() {
    PEAK.store(EXECUTING.load(Ordering::SeqCst), Ordering::SeqCst);
}

/// A fresh recency stamp: larger is newer.
pub(crate) fn next_stamp() -> u64 {
    STAMP.fetch_add(1, Ordering::Relaxed)
}

/// What the owner and the worker share about one job.
struct Meta {
    /// The document's account: the worker reads its rank when it picks the next job.
    account: Arc<Account>,
    started: AtomicBool,
    cancelled: AtomicBool,
    /// Set once, by whoever ends the job (the worker when it is done, the owner on cancel).
    done: AtomicBool,
}

impl Meta {
    fn finish(&self) {
        if !self.done.swap(true, Ordering::SeqCst) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// A queued or running parse: the result (`None`: timed out, cancelled or failed), and the
/// handle that reorders or stops it.
pub(crate) struct Job {
    pub rx: Receiver<Option<Tree>>,
    meta: Arc<Meta>,
}

impl Job {
    /// Stops the job: dropped from the queue, or cut short while it parses.
    pub fn cancel(&self) {
        self.meta.cancelled.store(true, Ordering::Relaxed);
        self.meta.finish();
        // A result that finished but was never read is a whole tree: not freed here, on the
        // owner's thread.
        while let Ok(result) = self.rx.try_recv() {
            if let Some(tree) = result {
                discard_tree(tree, usize::MAX);
            }
        }
    }

    /// The worker has taken the job up (it is no longer a candidate for being replaced).
    pub fn started(&self) -> bool {
        self.meta.started.load(Ordering::Relaxed)
    }
}

struct Task {
    meta: Arc<Meta>,
    language: tree_sitter::Language,
    rope: Rope,
    old_tree: Option<Tree>,
    timeout: Duration,
    delay: Duration,
    tx: Sender<Option<Tree>>,
}

#[derive(Default)]
struct Queue {
    tasks: Mutex<Vec<Task>>,
    wake: Condvar,
}

static QUEUE: OnceLock<Option<Arc<Queue>>> = OnceLock::new();

/// The shared queue, with its worker thread started on first use. `None` when no thread
/// could be started.
fn queue() -> Option<&'static Arc<Queue>> {
    QUEUE
        .get_or_init(|| {
            let queue = Arc::new(Queue::default());
            let worker = queue.clone();
            match std::thread::Builder::new()
                .name("syntax-parse".into())
                .spawn(move || work(&worker))
            {
                Ok(_) => Some(queue),
                Err(err) => {
                    tracing::warn!(%err, "could not start the parse worker; parsing in place");
                    None
                }
            }
        })
        .as_ref()
}

/// Queues the parse of `rope` from `old_tree` (already edited to match `rope`), after `delay`
/// (tests), which a cancel cuts short. `None` when there is no worker.
pub(crate) fn spawn(
    language: &Arc<Language>,
    rope: Rope,
    old_tree: Option<Tree>,
    timeout: Duration,
    delay: Duration,
    account: Arc<Account>,
) -> Option<Job> {
    let queue = queue()?;
    let meta = Arc::new(Meta {
        account,
        started: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        done: AtomicBool::new(false),
    });
    let (tx, rx) = channel();
    RUNNING.fetch_add(1, Ordering::SeqCst);
    let task = Task {
        meta: meta.clone(),
        language: language.ts_language(),
        rope,
        old_tree,
        timeout,
        delay,
        tx,
    };
    queue
        .tasks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(task);
    queue.wake.notify_one();
    Some(Job { rx, meta })
}

fn work(queue: &Queue) {
    loop {
        let task = {
            let mut tasks = queue.tasks.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                // Cancelled tasks leave the queue here but are freed after the lock is
                // released: a task holds a tree reference, and the UI thread waits on this
                // lock to queue a job.
                let (dead, live): (Vec<Task>, Vec<Task>) = std::mem::take(&mut *tasks)
                    .into_iter()
                    .partition(|t| t.meta.cancelled.load(Ordering::Relaxed));
                *tasks = live;
                let best = tasks
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, t)| t.meta.account.rank())
                    .map(|(i, _)| i);
                if !dead.is_empty() {
                    drop(tasks);
                    drop(dead);
                    tasks = queue.tasks.lock().unwrap_or_else(|e| e.into_inner());
                    continue;
                }
                if let Some(i) = best {
                    break tasks.swap_remove(i);
                }
                tasks = queue.wake.wait(tasks).unwrap_or_else(|e| e.into_inner());
            }
        };
        let meta = task.meta.clone();
        meta.started.store(true, Ordering::Relaxed);
        STARTED.fetch_add(1, Ordering::SeqCst);
        let now = EXECUTING.fetch_add(1, Ordering::SeqCst) + 1;
        PEAK.fetch_max(now, Ordering::SeqCst);
        // A panicking parse drops its sender: the owner sees a failed job, the worker lives.
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| run(task)));
        EXECUTING.fetch_sub(1, Ordering::SeqCst);
        meta.finish();
    }
}

fn run(task: Task) {
    let Task {
        meta,
        language,
        rope,
        old_tree,
        timeout,
        delay,
        tx,
    } = task;
    let flag = &meta.cancelled;
    let wake = Instant::now() + delay;
    while let Some(left) = wake.checked_duration_since(Instant::now()) {
        if flag.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(5)));
    }
    let mut parser = Parser::new();
    if parser.set_language(&language).is_err() {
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
    // The old tree and the parser go with the thread's stack: free them here, not on the UI.
    tx.send(tree).ok();
}

// ---- outlines of big texts -----------------------------------------------------------------

/// An outline being built on the outline thread: the walk visits the whole tree, which takes
/// longer than a frame for a big text. Dropping it cancels a walk that has not started.
pub struct OutlineJob {
    rx: Receiver<Vec<Symbol>>,
    cancelled: Arc<AtomicBool>,
}

impl OutlineJob {
    /// The outline once it is built (empty when the walk failed), `None` while it is not.
    pub fn take(&self) -> Option<Vec<Symbol>> {
        match self.rx.try_recv() {
            Ok(list) => Some(list),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }
}

impl Drop for OutlineJob {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct Walk {
    language: &'static str,
    rope: Rope,
    tree: Tree,
    cancelled: Arc<AtomicBool>,
    tx: Sender<Vec<Symbol>>,
}

static WALKER: OnceLock<Option<Mutex<Sender<Walk>>>> = OnceLock::new();

/// Builds the outline of `rope` from `tree` on the outline thread; `None` when there is none.
pub(crate) fn spawn_outline(language: &'static str, rope: Rope, tree: Tree) -> Option<OutlineJob> {
    let walker = WALKER
        .get_or_init(|| {
            let (tx, rx) = channel::<Walk>();
            std::thread::Builder::new()
                .name("syntax-outline".into())
                .spawn(move || {
                    for walk in rx {
                        if walk.cancelled.load(Ordering::Relaxed) {
                            continue;
                        }
                        // A panicking walk drops its sender: an empty outline, and the
                        // thread lives.
                        let _ = std::panic::catch_unwind(AssertUnwindSafe(move || {
                            let list = symbols_of(walk.language, &walk.rope, &walk.tree);
                            walk.tx.send(list).ok();
                        }));
                    }
                })
                .ok()
                .map(|_| Mutex::new(tx))
        })
        .as_ref()?;
    let (tx, rx) = channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let walk = Walk {
        language,
        rope,
        tree,
        cancelled: cancelled.clone(),
        tx,
    };
    let sent = walker.lock().unwrap_or_else(|e| e.into_inner()).send(walk);
    sent.ok().map(|()| OutlineJob { rx, cancelled })
}

// ---- dropping big trees off the UI thread --------------------------------------------------

/// Text bytes from which a tree is freed on the drop thread.
pub(crate) const OFF_THREAD_DROP_BYTES: usize = 128 * 1024;

static DROPPER: OnceLock<Option<Mutex<Sender<Tree>>>> = OnceLock::new();
static DROPPED: AtomicUsize = AtomicUsize::new(0);
static DROP_THREAD: Mutex<Option<ThreadId>> = Mutex::new(None);

/// Trees the drop thread has freed so far (tests).
#[doc(hidden)]
pub fn trees_dropped_off_thread() -> usize {
    DROPPED.load(Ordering::SeqCst)
}

/// The thread that freed the last tree (tests).
#[doc(hidden)]
pub fn last_tree_drop_thread() -> Option<ThreadId> {
    *DROP_THREAD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Frees `tree`, which describes a text of `text_bytes`: a big one on the drop thread.
pub(crate) fn discard_tree(tree: Tree, text_bytes: usize) {
    discard_tree_if_over(tree, text_bytes, OFF_THREAD_DROP_BYTES);
}

/// Frees `tree` on the drop thread when `text_bytes >= threshold`.
pub(crate) fn discard_tree_if_over(tree: Tree, text_bytes: usize, threshold: usize) {
    if text_bytes < threshold {
        return;
    }
    let sender = DROPPER.get_or_init(|| {
        let (tx, rx) = channel::<Tree>();
        std::thread::Builder::new()
            .name("syntax-drop".into())
            .spawn(move || {
                for tree in rx {
                    *DROP_THREAD.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(std::thread::current().id());
                    drop(tree);
                    DROPPED.fetch_add(1, Ordering::SeqCst);
                }
            })
            .ok()
            .map(|_| Mutex::new(tx))
    });
    if let Some(sender) = sender {
        // A failed send hands the tree back: it is freed here after all.
        let _ = sender.lock().unwrap_or_else(|e| e.into_inner()).send(tree);
    }
}
