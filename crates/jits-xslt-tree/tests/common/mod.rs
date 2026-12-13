//! Helpers shared by the integration tests.

use jits_xslt_tree::{Document, NodeId, NodeKind};

/// Walks the tree by following links only, in XPath document order
/// (node, its namespaces, its attributes, then its children).
fn preorder_by_links(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    out.push(id);
    out.extend(doc.namespaces(id));
    out.extend(doc.attributes(id));
    let mut child = doc.first_child(id);
    while let Some(c) = child {
        preorder_by_links(doc, c, out);
        child = doc.next_sibling(c);
    }
}

/// Checks every structural invariant of the arena.
pub fn assert_links_consistent(doc: &Document) {
    // NodeId order is pre-order document order, and every node is reachable.
    let mut order = Vec::new();
    preorder_by_links(doc, doc.root(), &mut order);
    let expected: Vec<NodeId> = doc.all_nodes().collect();
    assert_eq!(order, expected, "link walk must visit 0..n in order");

    assert_eq!(doc.parent(doc.root()), None);
    assert_eq!(doc.kind(doc.root()), NodeKind::Root);

    for id in doc.all_nodes() {
        let kind = doc.kind(id);
        assert!(doc.subtree_end(id) > id);

        // Children: parent links back, siblings are symmetric, ids increase.
        let children: Vec<NodeId> = doc.children(id).collect();
        let mut reversed: Vec<NodeId> = doc.children(id).rev().collect();
        reversed.reverse();
        assert_eq!(children, reversed);
        assert_eq!(children.first().copied(), doc.first_child(id));
        assert_eq!(children.last().copied(), doc.last_child(id));
        for (i, &c) in children.iter().enumerate() {
            assert_eq!(doc.parent(c), Some(id));
            assert!(doc.is_descendant_of(c, id));
            assert!(c < doc.subtree_end(id));
            let prev = if i == 0 { None } else { Some(children[i - 1]) };
            assert_eq!(doc.prev_sibling(c), prev);
            assert_eq!(doc.next_sibling(c), children.get(i + 1).copied());
            if let Some(p) = prev {
                assert!(p < c);
                assert!(
                    doc.subtree_end(p) <= c,
                    "siblings' subtrees must not overlap"
                );
            }
            assert!(!matches!(
                doc.kind(c),
                NodeKind::Root | NodeKind::Attribute | NodeKind::Namespace
            ));
        }

        // Attributes and namespace nodes: owned by the element, never siblings.
        for owned in doc.namespaces(id).chain(doc.attributes(id)) {
            assert_eq!(kind, NodeKind::Element);
            assert_eq!(doc.parent(owned), Some(id));
            assert_eq!(doc.prev_sibling(owned), None);
            assert_eq!(doc.next_sibling(owned), None);
            assert_eq!(doc.first_child(owned), None);
            assert!(!doc.is_descendant_of(owned, id));
        }
        for ns in doc.namespaces(id) {
            assert_eq!(doc.kind(ns), NodeKind::Namespace);
        }
        for a in doc.attributes(id) {
            assert_eq!(doc.kind(a), NodeKind::Attribute);
        }

        // Ancestors end at the root and are in decreasing document order.
        let ancestors: Vec<NodeId> = doc.ancestors(id).collect();
        if id != doc.root() {
            assert_eq!(ancestors.last().copied(), Some(doc.root()));
        }
        assert!(ancestors.windows(2).all(|w| w[0] > w[1]));
        assert!(ancestors.iter().all(|&a| a < id));

        // No two adjacent text siblings (XPath 1.0 §5.7).
        if kind == NodeKind::Text {
            assert!(!doc.value(id).is_empty());
            if let Some(n) = doc.next_sibling(id) {
                assert_ne!(doc.kind(n), NodeKind::Text);
            }
        }
    }
}
