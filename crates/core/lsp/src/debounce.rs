//! VS Code's `LanguageFeatureDebounceService`: the wait before a provider is asked again
//! after an edit or a scroll is a sliding average of how long its last six requests took,
//! kept between a floor and a ceiling. Until a request has been timed it is 1.5 times the
//! floor.
use std::{collections::VecDeque, time::Duration};

/// How many request durations the average covers (`p1t(6)`).
const WINDOW: usize = 6;

/// A feature's adaptive wait: `{min, max}` as the bundle registers it (`max` is `min`
/// squared unless a feature gives its own).
#[derive(Clone, Debug)]
pub struct Adaptive {
    min: Duration,
    max: Duration,
    samples: VecDeque<Duration>,
}

impl Adaptive {
    pub const fn limits(min_ms: u64, max_ms: u64) -> (Duration, Duration) {
        (Duration::from_millis(min_ms), Duration::from_millis(max_ms))
    }

    pub fn new(min_ms: u64, max_ms: u64) -> Adaptive {
        let (min, max) = Adaptive::limits(min_ms, max_ms);
        Adaptive {
            min,
            max,
            samples: VecDeque::with_capacity(WINDOW),
        }
    }

    /// Inlay hints: `{min: 25}`, the ceiling 25².
    pub fn inlay_hints() -> Adaptive {
        Adaptive::new(25, 625)
    }

    /// CodeLens resolving and reloading: `{min: 250}`.
    pub fn code_lens() -> Adaptive {
        Adaptive::new(250, 62_500)
    }

    /// Document links: `{min: 1000, max: 4000}`.
    pub fn links() -> Adaptive {
        Adaptive::new(1000, 4000)
    }

    /// Folding ranges: `{min: 200}`.
    pub fn folding() -> Adaptive {
        Adaptive::new(200, 40_000)
    }

    /// Note how long a request took.
    pub fn record(&mut self, took: Duration) {
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(took);
    }

    /// The wait before the next request.
    pub fn delay(&self) -> Duration {
        if self.samples.is_empty() {
            return self.min.mul_f64(1.5).min(self.max);
        }
        let total: Duration = self.samples.iter().sum();
        (total / self.samples.len() as u32).clamp(self.min, self.max)
    }
}
