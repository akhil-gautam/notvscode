//! The index from display rows to buffer rows.

/// A Fenwick tree over the number of display rows each buffer row contributes
/// (0 hidden, 1 plain, n wrapped).
#[derive(Clone, Debug)]
pub(crate) struct RowIndex {
    weights: Vec<u32>,
    /// 1-based Fenwick tree; `tree[0]` is unused.
    tree: Vec<u32>,
}

// `weight`, `set` and `splice` are for the wrap layer, which re-weights single rows.
#[allow(dead_code)]
impl RowIndex {
    pub fn build(weights: Vec<u32>) -> Self {
        let n = weights.len();
        let mut tree = vec![0; n + 1];
        tree[1..].copy_from_slice(&weights);
        for i in 1..=n {
            let j = i + i.isolate_lowest_one();
            if j <= n {
                tree[j] = tree[j].saturating_add(tree[i]);
            }
        }
        Self { weights, tree }
    }

    /// Buffer rows.
    pub fn len(&self) -> u32 {
        self.weights.len() as u32
    }

    /// Display rows.
    pub fn total(&self) -> u32 {
        self.prefix(self.len())
    }

    pub fn weight(&self, buffer_row: u32) -> u32 {
        self.weights.get(buffer_row as usize).copied().unwrap_or(0)
    }

    pub fn set(&mut self, buffer_row: u32, weight: u32) {
        let Some(old) = self.weights.get_mut(buffer_row as usize) else {
            return;
        };
        let previous = std::mem::replace(old, weight);
        let mut i = buffer_row as usize + 1;
        while i < self.tree.len() {
            self.tree[i] = self.tree[i].saturating_sub(previous).saturating_add(weight);
            i += i.isolate_lowest_one();
        }
    }

    /// Display rows before buffer row `buffer_rows`.
    pub fn prefix(&self, buffer_rows: u32) -> u32 {
        let mut i = (buffer_rows as usize).min(self.weights.len());
        let mut sum = 0u32;
        while i > 0 {
            sum = sum.saturating_add(self.tree[i]);
            i -= i.isolate_lowest_one();
        }
        sum
    }

    /// The buffer row holding display row `row` and the index of `row` within it; `None` past
    /// the end.
    pub fn find(&self, row: u32) -> Option<(u32, u32)> {
        let n = self.weights.len();
        let mut pos = 0usize;
        let mut remaining = row;
        let mut step = n.checked_next_power_of_two().unwrap_or(0);
        while step > 0 {
            let next = pos + step;
            if next <= n && self.tree[next] <= remaining {
                pos = next;
                remaining -= self.tree[next];
            }
            step >>= 1;
        }
        (pos < n).then_some((pos as u32, remaining))
    }

    /// Buffer rows `first..first + old_len` become `new_weights`.
    pub fn splice(&mut self, first: u32, old_len: u32, new_weights: Vec<u32>) {
        let first = (first as usize).min(self.weights.len());
        let end = first
            .saturating_add(old_len as usize)
            .min(self.weights.len());
        let mut weights = std::mem::take(&mut self.weights);
        weights.splice(first..end, new_weights);
        *self = Self::build(weights);
    }
}

#[cfg(test)]
mod tests {
    use super::RowIndex;
    use proptest::prelude::*;

    #[test]
    fn find_skips_zero_weight_rows_and_counts_within_wrapped_ones() {
        let index = RowIndex::build(vec![1, 0, 0, 3, 1]);
        assert_eq!(index.total(), 5);
        assert_eq!(index.find(0), Some((0, 0)));
        assert_eq!(index.find(1), Some((3, 0)));
        assert_eq!(index.find(3), Some((3, 2)));
        assert_eq!(index.find(4), Some((4, 0)));
        assert_eq!(index.find(5), None);
        assert_eq!(index.prefix(3), 1);
        assert_eq!(index.prefix(4), 4);
    }

    #[test]
    fn an_empty_index_finds_nothing() {
        let index = RowIndex::build(Vec::new());
        assert_eq!(index.total(), 0);
        assert_eq!(index.find(0), None);
    }

    proptest! {
        #[test]
        fn set_and_splice_agree_with_a_plain_vector(
            weights in proptest::collection::vec(0u32..4, 0..40),
            sets in proptest::collection::vec((0u32..45, 0u32..4), 0..8),
            splice in (0u32..45, 0u32..10, proptest::collection::vec(0u32..4, 0..6)),
        ) {
            let mut model = weights.clone();
            let mut index = RowIndex::build(weights);
            for (row, w) in sets {
                index.set(row, w);
                if let Some(slot) = model.get_mut(row as usize) {
                    *slot = w;
                }
            }
            let (first, old_len, new) = splice;
            index.splice(first, old_len, new.clone());
            let first = (first as usize).min(model.len());
            let end = (first + old_len as usize).min(model.len());
            model.splice(first..end, new);
            prop_assert_eq!(index.len() as usize, model.len());
            prop_assert_eq!(index.total(), model.iter().sum::<u32>());
            let mut display = 0;
            for (row, w) in model.iter().enumerate() {
                prop_assert_eq!(index.prefix(row as u32), display);
                for within in 0..*w {
                    prop_assert_eq!(index.find(display + within), Some((row as u32, within)));
                }
                display += w;
            }
            prop_assert_eq!(index.find(display), None);
        }
    }
}
