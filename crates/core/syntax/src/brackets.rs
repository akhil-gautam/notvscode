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
/// `comment`, `string` and `regex` token types.
fn is_literal(kind: &str) -> bool {
    kind.contains("comment") || kind.contains("string") || matches!(kind, "char_literal" | "regex")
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
        } else if is_literal(kind) {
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
