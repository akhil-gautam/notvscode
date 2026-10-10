//! The memory the syntax trees of all open documents may hold. A tree is about 30 times the
//! size of its text; past [`TREE_BUDGET`] the trees of the documents painted least recently
//! are dropped, and a document parses again when it is painted. A document painted in the
//! current or the previous frame is never dropped, and neither is the one installing a tree.
//!
//! Visibility is stamped by painting: every editor view marks its state painted for the
//! current epoch ([`SyntaxState::mark_painted`]), and the window advances the epoch once per
//! frame ([`advance_visibility_epoch`]). Nothing runs per open document per frame.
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

/// Frames counted so far; starts above 1 so a state never painted is not "recent".
static EPOCH: AtomicU64 = AtomicU64::new(2);

/// One frame passed: the window calls this once per frame (or refresh). A counter, nothing
/// more.
pub fn advance_visibility_epoch() {
    EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// The current frame count (tests).
#[doc(hidden)]
pub fn visibility_epoch() -> u64 {
    EPOCH.load(Ordering::Relaxed)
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
    /// The epoch a view last painted the document in; 0 when none did.
    pub painted: AtomicU64,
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

    /// Painted in the current or the previous frame.
    pub fn visible(&self) -> bool {
        let painted = self.painted.load(Ordering::Relaxed);
        painted != 0 && painted + 1 >= visibility_epoch()
    }

    /// Larger parses and keeps its tree first: visible, then the most recently painted, then
    /// the newest.
    pub fn rank(&self) -> (bool, u64, u64) {
        (
            self.visible(),
            self.painted.load(Ordering::Relaxed),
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
    let (budget, accounts) = REGISTRY.with(|r| {
        let r = r.borrow();
        let accounts: Vec<(Arc<Account>, Option<Hook>)> = r
            .entries
            .iter()
            .filter_map(|(w, h)| w.upgrade().map(|a| (a, h.clone())))
            .collect();
        (r.budget, accounts)
    });
    let mut total: usize = accounts
        .iter()
        .filter(|(a, _)| !a.evict.load(Ordering::SeqCst))
        .map(|(a, _)| a.bytes.load(Ordering::SeqCst))
        .sum();
    let mut victims: Vec<usize> = Vec::new();
    while total > budget {
        let oldest = accounts
            .iter()
            .enumerate()
            .filter(|(i, (a, _))| {
                !Arc::ptr_eq(a, installing)
                    && !a.visible()
                    && !a.evict.load(Ordering::SeqCst)
                    && a.bytes.load(Ordering::SeqCst) > 0
                    && !victims.contains(i)
            })
            .min_by_key(|(_, (a, _))| a.rank());
        let Some((i, (victim, _))) = oldest else {
            break;
        };
        victim.evict.store(true, Ordering::SeqCst);
        total -= victim.bytes.load(Ordering::SeqCst);
        victims.push(i);
    }
    // The registry is not borrowed now: a hook may make states of its own.
    for i in victims {
        if let Some(hook) = &accounts[i].1 {
            hook();
        }
    }
}
