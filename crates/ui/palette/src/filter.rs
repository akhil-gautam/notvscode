use nucleo_matcher::{
    Matcher,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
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
///
/// The query is one fuzzy atom per word (`AtomKind::Fuzzy`), so `!`, `^`, `'` and `$` are
/// ordinary characters as in VS Code's palette, not nucleo's negation/anchor syntax.
pub fn filter(matcher: &mut Matcher, query: &str, items: &[PaletteItem]) -> Vec<usize> {
    let q = query.trim();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    let pattern = Pattern::new(
        q,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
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
