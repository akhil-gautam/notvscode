//! Diagnostic decorations: where squiggles go, kept in place while the text is edited until
//! the server sends new ones (VS Code's `MarkerDecorations`).
use crate::{Editor, words};
use nv_text::{Assoc, ChangeSet};
use std::ops::Range;

/// VS Code's `MarkerSeverity`, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Hint,
    Info,
    Warning,
    Error,
}

/// How far from a position a word is looked for.
const WORD_WINDOW: usize = 256;

/// A diagnostic as reported: a byte range into the current text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range<usize>,
    pub severity: Severity,
    /// The `Unnecessary` tag: faded text.
    pub unnecessary: bool,
    /// The `Deprecated` tag: struck-through text.
    pub deprecated: bool,
}

/// The squiggle under a decoration (VS Code's `squiggly-*` class names).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Squiggle {
    Error,
    Warning,
    Info,
    Hint,
    /// A hint tagged unnecessary: no squiggle, the text fades.
    Unnecessary,
}

/// How the decorated text itself is drawn (VS Code's `squiggly-inline-*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InlineStyle {
    Unnecessary,
    Deprecated,
    /// The cmd+hover link of Go to Definition (`goto-definition-link`).
    Link,
    /// A semantic token, by its style number ([`crate::SemanticToken::style`]).
    Semantic(u32),
    /// A bracket pair colour (`bracket-highlighting-N`, `unexpected-closing-bracket`).
    Bracket(crate::BracketClass),
    /// A control character's picture or `[U+XXXX]` form (`mtkcontrol`).
    Control,
    /// A matched bracket (`bracket-match-inline`): its colour is `editorBracketMatch.foreground`.
    BracketMatch,
    /// Underlined, the colour kept (an inlay hint part that has a command or location, under
    /// the pointer).
    Underline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticDecoration {
    pub range: Range<usize>,
    pub squiggle: Option<Squiggle>,
    pub inline: Option<InlineStyle>,
    /// Paint order: errors over warnings over infos over hints.
    pub z: u8,
}

impl Editor {
    /// Replace the diagnostic decorations (a server published new diagnostics).
    pub fn set_diagnostics(&mut self, diagnostics: &[Diagnostic]) {
        let mut decorations: Vec<DiagnosticDecoration> =
            diagnostics.iter().map(|d| self.decoration_for(d)).collect();
        decorations.sort_by_key(|d| (d.range.start, d.z));
        self.diag_max_end = max_end_tree(&decorations);
        self.diagnostics = decorations;
        self.diagnostics_generation += 1;
    }

    /// Visit the decorations overlapping the closed byte interval `[lo, hi]` in
    /// [`Self::diagnostics`] order. Prunes by the segment's max end and its smallest start,
    /// so work follows the intervals near the window, not everything starting above it.
    pub fn for_each_diagnostic_near(
        &self,
        lo: usize,
        hi: usize,
        mut visit: impl FnMut(&DiagnosticDecoration),
    ) {
        if self.diagnostics.is_empty() || hi < lo || self.diag_max_end.is_empty() {
            return;
        }
        fn walk(
            node: usize,
            (nlo, nhi): (usize, usize),
            (lo, hi): (usize, usize),
            decos: &[DiagnosticDecoration],
            max_end: &[usize],
            visit: &mut dyn FnMut(&DiagnosticDecoration),
        ) {
            let Some(first) = decos.get(nlo) else { return };
            if max_end[node] < lo || first.range.start > hi {
                return;
            }
            if nhi - nlo == 1 {
                visit(first);
                return;
            }
            let mid = nlo + (nhi - nlo) / 2;
            walk(2 * node, (nlo, mid), (lo, hi), decos, max_end, visit);
            walk(2 * node + 1, (mid, nhi), (lo, hi), decos, max_end, visit);
        }
        let cap = self.diag_max_end.len() / 2;
        walk(
            1,
            (0, cap),
            (lo, hi),
            &self.diagnostics,
            &self.diag_max_end,
            &mut visit,
        );
    }

    /// Changes whenever [`Editor::set_diagnostics`] runs, so views know to redraw.
    pub fn diagnostics_generation(&self) -> u64 {
        self.diagnostics_generation
    }

    /// The diagnostic decorations in text order.
    pub fn diagnostics(&self) -> &[DiagnosticDecoration] {
        &self.diagnostics
    }

    /// VS Code `MarkerDecorations._createDecorationRange` and `_createDecorationOption`.
    fn decoration_for(&self, d: &Diagnostic) -> DiagnosticDecoration {
        let rope = self.rope();
        let len = rope.len_bytes();
        let start = rope.clip(d.range.start.min(len), nv_text::Bias::Left);
        let mut end = rope
            .clip(d.range.end.min(len), nv_text::Bias::Right)
            .max(start);
        let row = self.row_of(start);
        let line_end = rope.line_range(row).end;
        if d.severity == Severity::Hint && !d.unnecessary && !d.deprecated {
            // A plain hint's dots cover two characters from its start.
            let two: usize = rope
                .slice(start..line_end.min(start + 8))
                .chars()
                .take(2)
                .map(char::len_utf8)
                .sum();
            end = start + two;
        }
        if start == end {
            // Only the text around the position is looked at, never the whole line (a
            // minified file is one line): a word longer than `WORD_WINDOW` each way is cut.
            let from = rope.clip(start.saturating_sub(WORD_WINDOW), nv_text::Bias::Left);
            let from = from.max(rope.line_range(row).start);
            let to = rope.clip((start + WORD_WINDOW).min(line_end), nv_text::Bias::Right);
            let window = rope.slice(from..to);
            // The line ends in whitespace from here on, or the word is in the window.
            let text_follows = {
                let mut at = start;
                let mut found = false;
                while at < line_end && !found {
                    let next = rope.clip((at + WORD_WINDOW).min(line_end), nv_text::Bias::Right);
                    found = rope.slice(at..next).chars().any(|c| c != ' ' && c != '\t');
                    at = next.max(at + 1);
                }
                found
            };
            if text_follows
                && let Some(w) =
                    words::word_at(&window, start - from, &self.options.word_separators)
            {
                return self.decoration(d, from + w.start..from + w.end);
            }
        }
        self.decoration(d, start..end)
    }

    fn decoration(&self, d: &Diagnostic, range: Range<usize>) -> DiagnosticDecoration {
        let (squiggle, z) = match d.severity {
            Severity::Hint if d.deprecated => (None, 0),
            Severity::Hint if d.unnecessary => (Some(Squiggle::Unnecessary), 0),
            Severity::Hint => (Some(Squiggle::Hint), 0),
            Severity::Info => (Some(Squiggle::Info), 10),
            Severity::Warning => (Some(Squiggle::Warning), 20),
            Severity::Error => (Some(Squiggle::Error), 30),
        };
        // The deprecated class is set after the unnecessary one and wins.
        let inline = if d.deprecated {
            Some(InlineStyle::Deprecated)
        } else if d.unnecessary {
            Some(InlineStyle::Unnecessary)
        } else {
            None
        };
        DiagnosticDecoration {
            range,
            squiggle,
            inline,
            z,
        }
    }

    /// Move the decorations with an edit; they never grow when typing at their edges.
    pub(crate) fn map_diagnostics(&mut self, changes: &ChangeSet) {
        for d in &mut self.diagnostics {
            let start = changes.map(d.range.start, Assoc::After);
            let end = changes.map(d.range.end, Assoc::Before).max(start);
            d.range = start..end;
        }
        self.diag_max_end = max_end_tree(&self.diagnostics);
    }
}

fn max_end_tree(decorations: &[DiagnosticDecoration]) -> Vec<usize> {
    let cap = decorations.len().next_power_of_two().max(1);
    let mut tree = vec![0; cap * 2];
    for (i, d) in decorations.iter().enumerate() {
        tree[cap + i] = d.range.end;
    }
    for i in (1..cap).rev() {
        tree[i] = tree[2 * i].max(tree[2 * i + 1]);
    }
    tree
}
