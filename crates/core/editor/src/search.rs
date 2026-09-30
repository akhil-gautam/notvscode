//! Literal text search over the rope, for Cmd+D and Select All Occurrences: Knuth–Morris–Pratt
//! over bytes (match case) or single-char-lowercased chars (ignore case), chunk by chunk, so a
//! search neither copies the document nor compiles the needle.
use nv_text::Rope;
use std::ops::Range;

/// The non-overlapping occurrences of `needle` in `rope[range]` that `valid` accepts, left to
/// right, at most `limit`. A rejected occurrence is skipped whole, as a regex search resumes
/// after it (VS Code's whole-word check works this way).
pub(crate) fn find(
    rope: &Rope,
    range: Range<usize>,
    needle: &str,
    match_case: bool,
    limit: usize,
    valid: impl Fn(Range<usize>) -> bool,
) -> Vec<Range<usize>> {
    let pattern: Vec<u32> = if match_case {
        needle.bytes().map(u32::from).collect()
    } else {
        needle.chars().map(|c| u32::from(fold(c))).collect()
    };
    let mut found = Vec::new();
    if pattern.is_empty() || limit == 0 {
        return found;
    }
    let mut kmp = Kmp::new(&pattern);
    // Where `chunks_in` starts: the range start clipped left.
    let mut at = rope.clip(range.start.min(rope.len_bytes()), nv_text::Bias::Left);
    for chunk in rope.chunks_in(range) {
        let mut step = |unit: u32, len: usize| -> bool {
            if let Some(m) = kmp.push(unit, at) {
                let m = m..at + len;
                if valid(m.clone()) {
                    found.push(m);
                }
                kmp.reset();
            }
            at += len;
            found.len() >= limit
        };
        let done = if match_case {
            chunk.bytes().any(|b| step(u32::from(b), 1))
        } else {
            chunk
                .chars()
                .any(|c| step(u32::from(fold(c)), c.len_utf8()))
        };
        if done {
            break;
        }
    }
    found
}

/// Simple case folding: a char whose lowercase is one char (VS Code searches with the `i`
/// regex flag, which folds char by char).
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

struct Kmp<'a> {
    pattern: &'a [u32],
    failure: Vec<usize>,
    matched: usize,
    /// Start offsets of the last `pattern.len()` units, as a ring.
    starts: Vec<usize>,
    count: usize,
}

impl<'a> Kmp<'a> {
    fn new(pattern: &'a [u32]) -> Self {
        let mut failure = vec![0; pattern.len()];
        let mut k = 0;
        for i in 1..pattern.len() {
            while k > 0 && pattern[i] != pattern[k] {
                k = failure[k - 1];
            }
            if pattern[i] == pattern[k] {
                k += 1;
            }
            failure[i] = k;
        }
        Kmp {
            pattern,
            failure,
            matched: 0,
            starts: vec![0; pattern.len()],
            count: 0,
        }
    }

    /// Feed the unit starting at byte `at`; the start of an occurrence it completes.
    fn push(&mut self, unit: u32, at: usize) -> Option<usize> {
        let m = self.pattern.len();
        self.starts[self.count % m] = at;
        self.count += 1;
        while self.matched > 0 && self.pattern[self.matched] != unit {
            self.matched = self.failure[self.matched - 1];
        }
        if self.pattern[self.matched] == unit {
            self.matched += 1;
        }
        (self.matched == m).then(|| self.starts[(self.count - m) % m])
    }

    fn reset(&mut self) {
        self.matched = 0;
    }
}
