//! Selection ranges (LSP `textDocument/selectionRange`): the chain a server gives for a
//! position, as the byte ranges Expand Selection walks (VS Code's `C5o`).
use crate::position::to_byte_range;
use nv_text::Rope;
use std::ops::Range;

/// The ranges of one position's reply, innermost first, each strictly larger than and
/// containing the one before. A parent that does not contain its child, or equals it, is
/// skipped. Offsets are bytes of `text`.
pub fn chain(top: &lsp_types::SelectionRange, text: &Rope) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut cur = Some(top);
    while let Some(node) = cur {
        let r = to_byte_range(text, &node.range);
        let keep = match out.last() {
            None => true,
            Some(prev) => r.start <= prev.start && prev.end <= r.end && r != *prev,
        };
        if keep {
            out.push(r);
        }
        cur = node.parent.as_deref();
    }
    out
}

/// The chains of a batched reply, one per requested position; `None` when the reply's
/// length differs from the number of positions (the bundle ignores it). A chain whose
/// innermost range does not contain its position is dropped to empty.
pub fn chains(
    reply: Option<Vec<lsp_types::SelectionRange>>,
    positions: &[usize],
    text: &Rope,
) -> Option<Vec<Vec<Range<usize>>>> {
    let reply = reply?;
    if reply.len() != positions.len() {
        return None;
    }
    Some(
        reply
            .iter()
            .zip(positions)
            .map(|(r, &p)| {
                let c = chain(r, text);
                c.into_iter()
                    .skip_while(|r| !(r.start <= p && p <= r.end))
                    .collect()
            })
            .collect(),
    )
}
