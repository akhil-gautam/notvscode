//! The memory the syntax trees of all open documents may hold. A tree is about 30 times the
//! size of its text; past [`TREE_BUDGET`] the trees of the documents painted least recently
//! are dropped, and a document parses again when it is painted. A document painted in the
//! current or the previous frame is never dropped, and neither is the one installing a tree.
//!
//! Visibility is stamped by painting: every editor view marks its state painted on its
//! window's frame clock ([`SyntaxState::mark_painted`]), and the window advances that clock
//! once per frame ([`advance_visibility_epoch`]). The clock decides whether a document is
//! visible; which hidden document was painted last is a process-wide sequence number, since
//! two windows' frame counts say nothing about each other. Nothing runs per open document per
//! frame.
//!
//! The registry and the budget belong to the thread that owns the states (the UI thread; each
//! test thread has its own), so tests cannot evict each other.
use crate::background::next_stamp;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc, Weak as ArcWeak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

/// Estimated bytes a tree holds per byte of text.
pub const TREE_BYTES_PER_TEXT_BYTE: usize = 32;
/// The most the trees of all documents may hold (estimated).
pub const TREE_BUDGET: usize = 160 * 1024 * 1024;

/// Frame clocks: one per window, so a window's frames never age another window's documents
/// (an idle window draws nothing, and its documents stay on screen). Slot 0 is the shared
/// fallback clock of the windows that find no free one: they all advance it, so they age
/// each other's documents (as one window would), but never those of windows 1 to 63.
pub const FRAME_CLOCKS: usize = 64;
/// A clock starts above 1 so a state never painted is not "recent".
const CLOCK_START: u64 = 2;
const FRAME_BITS: u32 = 56;
const FRAME_MASK: u64 = (1 << FRAME_BITS) - 1;

static CLOCKS: [AtomicU64; FRAME_CLOCKS] = [const { AtomicU64::new(CLOCK_START) }; FRAME_CLOCKS];
/// The order of paints across every window: larger is later.
static PAINT_SEQ: AtomicU64 = AtomicU64::new(1);

static TAKEN: [AtomicBool; FRAME_CLOCKS] = [const { AtomicBool::new(false) }; FRAME_CLOCKS];

/// Takes a clock for a new window; `None` when all are taken (use slot 0).
pub fn allocate_frame_clock() -> Option<u8> {
    (1..FRAME_CLOCKS)
        .find(|&i| {
            TAKEN[i]
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        })
        .map(|i| i as u8)
}

/// Gives a closed window's clock back. The count is kept, so what was painted on it stays
/// old for the next window that takes it.
pub fn release_frame_clock(slot: u8) {
    if slot != 0 {
        TAKEN[usize::from(slot) % FRAME_CLOCKS].store(false, Ordering::SeqCst);
    }
}

/// Whether `slot` is held by a window (tests).
#[doc(hidden)]
pub fn frame_clock_taken(slot: u8) -> bool {
    TAKEN[usize::from(slot) % FRAME_CLOCKS].load(Ordering::SeqCst)
}

/// One frame of the window with this clock passed: its workbench calls this once per frame.
/// A counter, nothing more.
pub fn advance_visibility_epoch(slot: u8) {
    CLOCKS[usize::from(slot) % FRAME_CLOCKS].fetch_add(1, Ordering::Relaxed);
}

/// The frame count of a clock (tests).
#[doc(hidden)]
pub fn visibility_epoch(slot: u8) -> u64 {
    CLOCKS[usize::from(slot) % FRAME_CLOCKS].load(Ordering::Relaxed)
}

/// Slot and frame of a paint on the clock of `slot`, packed.
pub(crate) fn paint_stamp(slot: u8) -> u64 {
    (u64::from(slot) << FRAME_BITS) | (visibility_epoch(slot) & FRAME_MASK)
}

/// Called when the budget flags an account: drops the owning state's tree.
type Hook = Rc<dyn Fn()>;

struct Registry {
    budget: usize,
    entries: Vec<(ArcWeak<Account>, Option<Hook>)>,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = const {
        RefCell::new(Registry { budget: TREE_BUDGET, entries: Vec::new() })
    };
}

/// Replaces this thread's budget (tests); returns the old one.
#[doc(hidden)]
pub fn set_tree_budget(bytes: usize) -> usize {
    REGISTRY.with(|r| std::mem::replace(&mut r.borrow_mut().budget, bytes))
}

/// One document's tree, as the budget sees it. The worker reads it too (to order its queue).
pub(crate) struct Account {
    /// Estimated size of the tree held now; 0 without one.
    pub bytes: AtomicUsize,
    /// Where and when a view last painted the document: the window's clock slot and its
    /// frame, packed (see `paint_stamp`); 0 when none did.
    pub painted: AtomicU64,
    /// The process-wide sequence number of that paint (`PAINT_SEQ`): ranks hidden documents
    /// across windows; 0 when none painted.
    pub painted_seq: AtomicU64,
    /// When the document's state was made (larger is newer).
    pub created: u64,
    /// The budget wants this document's tree dropped.
    pub evict: AtomicBool,
}

impl Account {
    pub fn register() -> Arc<Account> {
        let account = Arc::new(Account {
            bytes: AtomicUsize::new(0),
            painted: AtomicU64::new(0),
            painted_seq: AtomicU64::new(0),
            created: next_stamp(),
            evict: AtomicBool::new(false),
        });
        REGISTRY.with(|r| {
            let mut r = r.borrow_mut();
            r.entries.retain(|(w, _)| w.strong_count() > 0);
            r.entries.push((Arc::downgrade(&account), None));
        });
        account
    }

    /// Painted in the current or the previous frame of its own window.
    pub fn visible(&self) -> bool {
        let painted = self.painted.load(Ordering::Relaxed);
        painted != 0
            && (painted & FRAME_MASK) + 1 >= visibility_epoch((painted >> FRAME_BITS) as u8)
    }

    /// Stamps a paint on the clock of `slot`: its frame (for `visible`) and its place in the
    /// order of all paints (for `rank`).
    pub fn mark_painted(&self, slot: u8) {
        self.painted.store(paint_stamp(slot), Ordering::Relaxed);
        self.painted_seq
            .store(PAINT_SEQ.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
    }

    /// Larger parses and keeps its tree first: visible, then the most recently painted (in
    /// any window), then the newest.
    pub fn rank(&self) -> (bool, u64, u64) {
        (
            self.visible(),
            self.painted_seq.load(Ordering::Relaxed),
            self.created,
        )
    }
}

/// What to call when the budget flags this account: it drops the state's tree at once, so
/// hidden documents give their memory back without being polled.
pub(crate) fn set_hook(account: &Arc<Account>, hook: Hook) {
    REGISTRY.with(|r| {
        if let Some(entry) = r
            .borrow_mut()
            .entries
            .iter_mut()
            .find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(account)))
        {
            entry.1 = Some(hook);
        }
    });
}

/// Flags the documents painted least recently until the rest fit, never `installing` (the
/// state that just got a tree) and never a visible one, and has each drop its tree.
pub(crate) fn rebalance(installing: &Arc<Account>) {
    // The common case, one install per keystroke: under budget, nothing allocates.
    let (budget, total) = REGISTRY.with(|r| {
        let r = r.borrow();
        let total: usize = r
            .entries
            .iter()
            .filter_map(|(w, _)| w.upgrade())
            .filter(|a| !a.evict.load(Ordering::SeqCst))
            .map(|a| a.bytes.load(Ordering::SeqCst))
            .sum();
        (r.budget, total)
    });
    if total <= budget {
        return;
    }
    let mut total = total;
    // Over budget: flag victims one at a time, least recently painted first.
    let mut hooks: Vec<Hook> = Vec::new();
    while total > budget {
        let victim = REGISTRY.with(|r| {
            let r = r.borrow();
            r.entries
                .iter()
                .filter_map(|(w, h)| w.upgrade().map(|a| (a, h)))
                .filter(|(a, _)| {
                    !Arc::ptr_eq(a, installing)
                        && !a.visible()
                        && !a.evict.load(Ordering::SeqCst)
                        && a.bytes.load(Ordering::SeqCst) > 0
                })
                .min_by_key(|(a, _)| a.rank())
                .map(|(a, h)| (a, h.clone()))
        });
        let Some((victim, hook)) = victim else { break };
        victim.evict.store(true, Ordering::SeqCst);
        total -= victim.bytes.load(Ordering::SeqCst);
        hooks.extend(hook);
    }
    // The registry is not borrowed now: a hook may make states of its own.
    for hook in hooks {
        hook();
    }
}
