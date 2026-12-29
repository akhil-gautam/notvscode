//! Where brackets do not count. VS Code's bracket pair tree only matches brackets in tokens
//! of standard type "other": strings, comments and regexes are skipped (its TextMate
//! tokenizer says which). This answers the same question from the syntax tree.
use crate::SyntaxState;
use std::ops::Range;
use tree_sitter::{Node, Tree, TreeCursor};

/// Nested template literals deeper than this are skipped whole.
const MAX_TEMPLATE_DEPTH: usize = 64;

/// What the syntax tree says about the brackets in a byte range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BracketRegions {
    /// Sorted, disjoint byte ranges of strings, comments and regexes (clipped to nothing:
    /// a range may stick out of the window it was asked for).
    pub skip: Vec<Range<usize>>,
    /// Sorted offsets of the `<` and `>` that open and close type arguments or parameters.
    /// VS Code's TypeScript grammar marks every other `<` and `>` (comparisons, shifts,
    /// arrows, JSX tags, type assertions) as an unbalanced bracket scope.
    pub angles: Vec<usize>,
    /// Sorted offsets of the `${` that open a template substitution. VS Code's tokenizer
    /// reads `${` as one bracket only where the grammar gives it one token (a template
    /// literal); `$` before a `{` anywhere else (JSX text) is a `$` and a `{`.
    pub template_opens: Vec<usize>,
}

/// What a node kind means to the walk, worked out once per kind id.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Unknown,
    Code,
    Literal,
    Template,
    Angled,
}

/// Node kinds whose text brackets never pair in: the tree-sitter counterpart of the
/// `comment`, `string` and `regex` token types. Kind names are compared ignoring ASCII case
/// (tree-sitter-xml's `Comment`, `AttValue`); a kind is classified once per tree walk.
pub fn is_literal_kind(kind: &str) -> bool {
    const KINDS: &[&str] = &[
        "char_literal",
        "character_literal",
        "rune_literal",
        "character",
        "regex",
        "regex_literal",
        "heredoc_body",
        "heredoc_content",
        "block_scalar",
        "double_quote_scalar",
        "single_quote_scalar",
        "quoted_attribute_value",
        "attvalue",
        "pseudoattvalue",
        "cdsect",
        "systemliteral",
        "pubidliteral",
        "entityvalue",
    ];
    contains_ignore_case(kind, "comment")
        || contains_ignore_case(kind, "string")
        || KINDS.iter().any(|k| kind.eq_ignore_ascii_case(k))
}

fn contains_ignore_case(hay: &str, needle: &str) -> bool {
    hay.as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

impl SyntaxState {
    /// The skipped regions and type-argument angle brackets that touch `range`, walking only
    /// the nodes that touch it. `angle_parents` are the kinds whose `<` and `>` children are
    /// brackets (empty: collect none). `None` without a tree (syntax off or too large).
    pub fn bracket_regions(
        &mut self,
        range: Range<usize>,
        angle_parents: &[&str],
    ) -> Option<BracketRegions> {
        let tree = self.tree()?;
        let mut out = BracketRegions::default();
        let mut classes = Classes::new(tree.language().node_kind_count());
        walk(tree, &range, angle_parents, &mut classes, &mut out, 0);
        // A type argument list is read before the lists nested in it.
        out.angles.sort_unstable();
        Some(out)
    }
}

/// The [`Class`] of each node kind id, filled as the kinds are met: comparing kind names
/// for every node of a window would be most of its cost.
struct Classes(Vec<Class>);

impl Classes {
    fn new(kinds: usize) -> Classes {
        Classes(vec![Class::Unknown; kinds])
    }

    fn of(&mut self, node: Node, angle_parents: &[&str]) -> Class {
        let id = node.kind_id() as usize;
        match self.0.get(id) {
            Some(Class::Unknown) | None => {}
            Some(&class) => return class,
        }
        let kind = node.kind();
        let class = if kind == "template_string" {
            Class::Template
        } else if is_literal_kind(kind) {
            Class::Literal
        } else if angle_parents.contains(&kind) {
            Class::Angled
        } else {
            Class::Code
        };
        if let Some(slot) = self.0.get_mut(id) {
            *slot = class;
        }
        class
    }
}

/// Children of one node read when looking for the brackets open around an offset: a bracket
/// is among the first few (`a[0]`'s `[` is the second), so a huge list costs no more.
const MAX_CHILD_SCAN: usize = 64;

impl SyntaxState {
    /// The bracket pairs open around `offset` (opened before it, closed at or after it), as
    /// indices into `pairs`, outermost first: the brackets among the first children of the
    /// nodes that contain `offset`. This is the stack a scan from the start of the text would
    /// hold there, for code the grammar parsed without recovery. `angle_parents` are the kinds
    /// whose `<` and `>` count (see [`BracketRegions::angles`]). `None` without a tree.
    pub fn open_brackets_at(
        &mut self,
        offset: usize,
        pairs: &[(&str, &str)],
        angle_parents: &[&str],
    ) -> Option<Vec<usize>> {
        let tree = self.tree()?;
        let mut chain = Vec::new();
        let mut node = Some(tree.root_node().descendant_for_byte_range(offset, offset)?);
        while let Some(n) = node {
            chain.push(n);
            node = n.parent();
        }
        let mut open = Vec::new();
        for ancestor in chain.into_iter().rev() {
            if ancestor.start_byte() >= offset {
                continue;
            }
            let angled = angle_parents.contains(&ancestor.kind())
                && ancestor
                    .parent()
                    .is_none_or(|p| p.kind() != "type_assertion");
            let mut mine: Vec<usize> = Vec::new();
            let mut cursor = ancestor.walk();
            if !cursor.goto_first_child() {
                continue;
            }
            for _ in 0..MAX_CHILD_SCAN {
                let child = cursor.node();
                if child.start_byte() >= offset {
                    break;
                }
                if !child.is_named() && !child.is_missing() {
                    let kind = child.kind();
                    let is_angle = kind == "<" || kind == ">";
                    if !is_angle || angled {
                        if let Some(ix) = pairs.iter().position(|p| p.0 == kind) {
                            mine.push(ix);
                        } else if let Some(at) = mine.iter().rposition(|&ix| pairs[ix].1 == kind) {
                            mine.truncate(at);
                        }
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
            open.extend(mine);
        }
        Some(open)
    }

    /// Whether the bracket opening at `offset` has its closer as the last token of the node
    /// it belongs to, the way a parse without recovery has it. `None` without a tree.
    pub fn has_closer(&mut self, offset: usize, pairs: &[(&str, &str)]) -> Option<bool> {
        let tree = self.tree()?;
        let opener = tree
            .root_node()
            .descendant_for_byte_range(offset, offset + 1)?;
        if opener.start_byte() != offset || opener.is_named() {
            return Some(false);
        }
        let Some(parent) = opener.parent() else {
            return Some(false);
        };
        let closes = |close: &str| {
            let end = parent.end_byte();
            let from = end.saturating_sub(close.len());
            from > offset
                && tree
                    .root_node()
                    .descendant_for_byte_range(from, end)
                    .is_some_and(|c| {
                        c.kind() == close
                            && !c.is_missing()
                            && !c.is_named()
                            && c.parent().is_some_and(|p| p.id() == parent.id())
                    })
        };
        Some(pairs.iter().any(|p| p.0 == opener.kind() && closes(p.1)))
    }
}

fn walk(
    tree: &Tree,
    window: &Range<usize>,
    angle_parents: &[&str],
    classes: &mut Classes,
    out: &mut BracketRegions,
    depth: usize,
) {
    let mut cursor = tree.walk();
    walk_from(&mut cursor, window, angle_parents, classes, out, depth);
}

/// Pre-order over the subtree under `cursor` (the cursor's node and what is below it).
fn walk_from(
    cursor: &mut TreeCursor,
    window: &Range<usize>,
    angle_parents: &[&str],
    classes: &mut Classes,
    out: &mut BracketRegions,
    depth: usize,
) {
    let root = cursor.node();
    loop {
        let node = cursor.node();
        // Pre-order starts never decrease: nothing after this is in the window.
        if node.start_byte() >= window.end && node != root {
            return;
        }
        let mut descend = false;
        if node.end_byte() > window.start && node.start_byte() < window.end {
            match classes.of(node, angle_parents) {
                Class::Template if depth < MAX_TEMPLATE_DEPTH => {
                    template(node, window, angle_parents, classes, out, depth);
                }
                Class::Template | Class::Literal => push_skip(out, node.byte_range()),
                Class::Angled => {
                    angles(node, window, out);
                    descend = true;
                }
                Class::Code | Class::Unknown => descend = true,
            }
        }
        if descend {
            // Below a node that starts inside the window its first child is the first
            // one to look at.
            let child = if node.start_byte() >= window.start {
                cursor.goto_first_child().then_some(0)
            } else {
                cursor.goto_first_child_for_byte(window.start).map(|_| 0)
            };
            if child.is_some() {
                continue;
            }
        }
        loop {
            if cursor.node() == root {
                return;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// A template literal is string around its `${…}` substitutions, which are code.
fn template(
    node: Node,
    window: &Range<usize>,
    angle_parents: &[&str],
    classes: &mut Classes,
    out: &mut BracketRegions,
    depth: usize,
) {
    let mut at = node.start_byte();
    let mut walker = node.walk();
    for child in node.children(&mut walker) {
        if child.kind() != "template_substitution" {
            continue;
        }
        if child.start_byte() > at {
            push_skip(out, at..child.start_byte());
        }
        if child.end_byte() > window.start && child.start_byte() < window.end {
            if window.contains(&child.start_byte()) {
                out.template_opens.push(child.start_byte());
            }
            let mut cursor = child.walk();
            walk_from(&mut cursor, window, angle_parents, classes, out, depth + 1);
        }
        at = child.end_byte();
    }
    if node.end_byte() > at {
        push_skip(out, at..node.end_byte());
    }
}

fn angles(node: Node, window: &Range<usize>, out: &mut BracketRegions) {
    // A type assertion's `<T>` is the grammar's `meta.brace.angle`, an unbalanced scope.
    if node.parent().is_some_and(|p| p.kind() == "type_assertion") {
        return;
    }
    let mut walker = node.walk();
    for child in node.children(&mut walker) {
        if matches!(child.kind(), "<" | ">") && window.contains(&child.start_byte()) {
            out.angles.push(child.start_byte());
        }
    }
}

/// Keep `skip` sorted and disjoint: pre-order gives sorted ranges, and a literal inside
/// another (a string in a substitution in a template) is never visited twice.
fn push_skip(out: &mut BracketRegions, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    match out.skip.last_mut() {
        Some(last) if range.start < last.end => last.end = last.end.max(range.end),
        _ => out.skip.push(range),
    }
}

#[cfg(test)]
mod tests {
    use super::is_literal_kind;

    #[test]
    fn literal_kinds_cover_the_new_grammars() {
        for kind in [
            "comment",
            "line_comment",
            "Comment",
            "string",
            "string_literal",
            "interpreted_string_literal",
            "raw_string_literal",
            "string_content",
            "string_scalar",
            "char_literal",
            "character_literal",
            "rune_literal",
            "character",
            "regex",
            "regex_literal",
            "heredoc_body",
            "heredoc_content",
            "block_scalar",
            "double_quote_scalar",
            "single_quote_scalar",
            "quoted_attribute_value",
            "AttValue",
            "PseudoAttValue",
            "CDSect",
            "SystemLiteral",
            "PubidLiteral",
            "EntityValue",
        ] {
            assert!(is_literal_kind(kind), "{kind}");
        }
        for kind in [
            "identifier",
            "function_declaration",
            "call_expression",
            "block",
            "element",
            "tag_name",
            "STag",
            "flow_node",
            "",
        ] {
            assert!(!is_literal_kind(kind), "{kind}");
        }
    }
}
