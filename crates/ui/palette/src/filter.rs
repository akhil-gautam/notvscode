use nucleo_matcher::{
    Matcher,
    pattern::{CaseMatching, Normalization, Pattern},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: &'static str,
    pub label: String,
    pub keybinding: Option<String>,
}

struct Hay<'a> {
    ix: usize,
    s: &'a str,
}
impl AsRef<str> for Hay<'_> {
    fn as_ref(&self) -> &str {
        self.s
    }
}

/// Indices of matching items, best score first. Empty/whitespace query → all indices in order.
pub fn filter(matcher: &mut Matcher, query: &str, items: &[PaletteItem]) -> Vec<usize> {
    let q = query.trim();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
    let hays = items
        .iter()
        .enumerate()
        .map(|(ix, it)| Hay { ix, s: &it.label });
    pattern
        .match_list(hays, matcher)
        .into_iter()
        .map(|(h, _score)| h.ix)
        .collect()
}
