/// Every node of the tree in pre-order with its kind, byte range and start/end points, so a
/// tree comparison also pins the positions an incremental edit shifts.
pub fn shape(tree: &tree_sitter::Tree) -> Vec<(String, std::ops::Range<usize>, String)> {
    let mut out = Vec::new();
    let mut c = tree.walk();
    loop {
        let n = c.node();
        out.push((
            n.kind().to_string(),
            n.byte_range(),
            format!("{:?}-{:?}", n.start_position(), n.end_position()),
        ));
        if c.goto_first_child() {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                return out;
            }
        }
    }
}
