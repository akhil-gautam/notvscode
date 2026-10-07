//! The memory the syntax trees of all open documents may hold. A tree is about 30 times the
//! size of its text; past [`TREE_BUDGET`] the trees of the documents shown least recently
//! are dropped, and a document parses again when it is shown. A visible document is never
//! dropped.
use crate::background::next_stamp;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

/// Estimated bytes a tree holds per byte of text.
pub const TREE_BYTES_PER_TEXT_BYTE: usize = 32;
/// The most the trees of all documents may hold (estimated).
pub const TREE_BUDGET: usize = 160 * 1024 * 1024;

static BUDGET: AtomicUsize = AtomicUsize::new(TREE_BUDGET);
static REGISTRY: Mutex<Vec<Weak<Account>>> = Mutex::new(Vec::new());

/// Replaces the budget (tests); returns the old one.
#[doc(hidden)]
pub fn set_tree_budget(bytes: usize) -> usize {
    BUDGET.swap(bytes, Ordering::SeqCst)
}

/// One document's tree, as the budget sees it. Shared with the registry; the state it
/// belongs to is on the UI thread and applies a drop it was asked for.
pub(crate) struct Account {
    /// Estimated size of the tree held now; 0 without one.
    pub bytes: AtomicUsize,
    pub visible: AtomicBool,
    /// When the document was last shown (or made), larger is newer.
    pub stamp: AtomicU64,
    /// The budget wants this document's tree dropped.
    pub evict: AtomicBool,
}

impl Account {
    pub fn register() -> Arc<Account> {
        let account = Arc::new(Account {
            bytes: AtomicUsize::new(0),
            visible: AtomicBool::new(false),
            stamp: AtomicU64::new(next_stamp()),
            evict: AtomicBool::new(false),
        });
        let mut registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
        registry.retain(|w| w.strong_count() > 0);
        registry.push(Arc::downgrade(&account));
        account
    }
}

/// Marks the least recently shown hidden documents for dropping until the rest fit.
pub(crate) fn rebalance() {
    let budget = BUDGET.load(Ordering::SeqCst);
    let registry = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    let accounts: Vec<Arc<Account>> = registry.iter().filter_map(Weak::upgrade).collect();
    let mut total: usize = accounts
        .iter()
        .filter(|a| !a.evict.load(Ordering::SeqCst))
        .map(|a| a.bytes.load(Ordering::SeqCst))
        .sum();
    while total > budget {
        let oldest = accounts
            .iter()
            .filter(|a| {
                !a.visible.load(Ordering::SeqCst)
                    && !a.evict.load(Ordering::SeqCst)
                    && a.bytes.load(Ordering::SeqCst) > 0
            })
            .min_by_key(|a| a.stamp.load(Ordering::SeqCst));
        let Some(victim) = oldest else { break };
        victim.evict.store(true, Ordering::SeqCst);
        total -= victim.bytes.load(Ordering::SeqCst);
    }
}
