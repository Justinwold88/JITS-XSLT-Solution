//! The 13 axes (§2.2) and node tests (§2.3) over a
//! [`jits_xslt_tree::Document`].
//!
//! The tree stores nodes in document order: each element is followed by its
//! namespace nodes, its attribute nodes and then its descendants, and
//! `subtree_end` marks where its subtree stops. So the descendant, following
//! and preceding axes are plain scans over a range of node ids that jump over
//! namespace and attribute nodes, with no recursion and no allocation.

use std::iter::FusedIterator;

use jits_xslt_tree::{Document, NodeId, NodeKind, NodeRange, Symbol};

use crate::ast::{Axis, NodeTest};
use crate::context::{resolve_prefix, NamespaceResolver};
use crate::error::XPathError;

/// Iterates over the nodes on `axis` from `node`, in axis order: document
/// order on forward axes, and nearest first (reverse document order) on
/// reverse axes. This is the order in which predicates count positions
/// (§2.4).
///
/// As §2.2 requires, `following` and `preceding` exclude the node's
/// descendants and ancestors, and only the `attribute` and `namespace` axes
/// hold attribute and namespace nodes. An attribute or namespace node comes
/// before its element's children in document order, so the children are on
/// its `following` axis, and its `preceding` axis is its element's.
pub fn axis_nodes(doc: &Document, axis: Axis, node: NodeId) -> AxisNodes<'_> {
    let kind = doc.kind(node);
    let has_subtree = matches!(kind, NodeKind::Root | NodeKind::Element);
    let owner = match kind {
        NodeKind::Attribute | NodeKind::Namespace => doc.parent(node),
        _ => None,
    };
    let state = match axis {
        Axis::Child => State::Next(doc.first_child(node)),
        Axis::Descendant if has_subtree => State::Forward {
            next: first_descendant(doc, node),
            end: doc.subtree_end(node).0,
        },
        Axis::Descendant => State::Next(None),
        Axis::DescendantOrSelf if has_subtree => State::Forward {
            next: node.0,
            end: doc.subtree_end(node).0,
        },
        Axis::DescendantOrSelf | Axis::SelfAxis => State::One(Some(node)),
        Axis::Parent => State::One(doc.parent(node)),
        Axis::Ancestor => State::Up(doc.parent(node)),
        Axis::AncestorOrSelf => State::Up(Some(node)),
        Axis::FollowingSibling => State::Next(doc.next_sibling(node)),
        Axis::PrecedingSibling => State::Prev(doc.prev_sibling(node)),
        Axis::Following => State::Forward {
            next: match owner {
                Some(element) => first_descendant(doc, element),
                None => doc.subtree_end(node).0,
            },
            end: u32::try_from(doc.node_count()).unwrap_or(u32::MAX),
        },
        Axis::Preceding => {
            let origin = owner.unwrap_or(node).0;
            State::Backward {
                above: origin,
                origin,
            }
        }
        Axis::Attribute => State::Range(doc.attributes(node)),
        Axis::Namespace => State::Range(doc.namespaces(node)),
    };
    AxisNodes { doc, state }
}

/// The nodes on one axis from one node. See [`axis_nodes`].
#[derive(Debug, Clone)]
pub struct AxisNodes<'a> {
    doc: &'a Document,
    state: State,
}

#[derive(Debug, Clone)]
enum State {
    /// `self` and `parent`: at most one node.
    One(Option<NodeId>),
    /// `child` and `following-sibling`: follow the next-sibling links.
    Next(Option<NodeId>),
    /// `preceding-sibling`: follow the previous-sibling links.
    Prev(Option<NodeId>),
    /// `ancestor` and `ancestor-or-self`: follow the parent links.
    Up(Option<NodeId>),
    /// `attribute` and `namespace`: a run of ids.
    Range(NodeRange),
    /// `descendant`, `descendant-or-self` and `following`: every id in
    /// `next..end`, jumping over namespace and attribute nodes.
    Forward { next: u32, end: u32 },
    /// `preceding`: every id below `above`, nearest first, leaving out the
    /// ancestors of `origin` and all namespace and attribute nodes.
    Backward { above: u32, origin: u32 },
}

impl Iterator for AxisNodes<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let doc = self.doc;
        match &mut self.state {
            State::One(node) => node.take(),
            State::Next(cursor) => {
                let id = (*cursor)?;
                *cursor = doc.next_sibling(id);
                Some(id)
            }
            State::Prev(cursor) => {
                let id = (*cursor)?;
                *cursor = doc.prev_sibling(id);
                Some(id)
            }
            State::Up(cursor) => {
                let id = (*cursor)?;
                *cursor = doc.parent(id);
                Some(id)
            }
            State::Range(range) => range.next(),
            State::Forward { next, end } => {
                if *next >= *end {
                    return None;
                }
                let id = NodeId(*next);
                *next = match doc.kind(id) {
                    // Jump over the element's namespace and attribute nodes.
                    NodeKind::Element => first_descendant(doc, id),
                    _ => id.0 + 1,
                };
                Some(id)
            }
            State::Backward { above, origin } => loop {
                // Id 0 is the root, which is an ancestor of every node.
                if *above <= 1 {
                    return None;
                }
                let id = NodeId(*above - 1);
                match doc.kind(id) {
                    // Jump to the element that owns it, which comes next.
                    NodeKind::Attribute | NodeKind::Namespace => {
                        *above = doc.parent(id).map_or(id.0, |element| element.0 + 1);
                    }
                    _ => {
                        *above = id.0;
                        // An ancestor's subtree reaches past the origin.
                        if doc.subtree_end(id).0 <= *origin {
                            return Some(id);
                        }
                    }
                }
            },
        }
    }
}

impl FusedIterator for AxisNodes<'_> {}

/// The first id after a root or element node's own namespace and attribute
/// nodes: its first child, or the end of its subtree if it has none.
fn first_descendant(doc: &Document, node: NodeId) -> u32 {
    doc.first_child(node)
        .map_or_else(|| doc.subtree_end(node).0, |child| child.0)
}

/// The kind of node that `*` and name tests select on `axis` (§2.3):
/// attributes on the `attribute` axis, namespace nodes on the `namespace`
/// axis, and elements on the other eleven.
#[must_use]
pub fn principal_node_kind(axis: Axis) -> NodeKind {
    match axis {
        Axis::Attribute => NodeKind::Attribute,
        Axis::Namespace => NodeKind::Namespace,
        _ => NodeKind::Element,
    }
}

/// Whether `node` passes `test` on `axis` (§2.3).
///
/// - `*` matches every node of the axis's principal node kind.
/// - A name matches nodes of the principal kind with that expanded name. An
///   unprefixed name is in no namespace: XPath 1.0 never applies the default
///   namespace to it, so `item` does not match `<item xmlns="urn:x"/>`.
/// - `p:*` matches nodes of the principal kind in the namespace bound to `p`.
/// - `node()` matches every node; `text()`, `comment()` and
///   `processing-instruction()` match nodes of that kind, and
///   `processing-instruction('t')` only those with target `t`.
///
/// When testing many nodes, build a [`NodeMatcher`] once instead.
///
/// # Errors
///
/// [`XPathError::UndeclaredNamespacePrefix`] when the test uses a prefix that
/// `namespaces` does not bind.
pub fn matches_node_test(
    doc: &Document,
    axis: Axis,
    node: NodeId,
    test: &NodeTest,
    namespaces: &dyn NamespaceResolver,
) -> Result<bool, XPathError> {
    Ok(NodeMatcher::new(doc, axis, test, namespaces)?.matches(doc, node))
}

/// A node test prepared for one axis and one document: its prefix resolved
/// and its names looked up in the document's interner, so testing a node
/// compares a few integers. A name the document never uses can match nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeMatcher {
    test: Prepared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prepared {
    AnyNode,
    Kind(NodeKind),
    Name {
        kind: NodeKind,
        namespace: Option<Symbol>,
        local: Symbol,
    },
    InNamespace {
        kind: NodeKind,
        namespace: Symbol,
    },
    PiTarget(Symbol),
    Nothing,
}

impl NodeMatcher {
    /// Prepares `test` for nodes on `axis` in `doc`.
    ///
    /// # Errors
    ///
    /// [`XPathError::UndeclaredNamespacePrefix`] when the test uses a prefix
    /// that `namespaces` does not bind.
    pub fn new(
        doc: &Document,
        axis: Axis,
        test: &NodeTest,
        namespaces: &dyn NamespaceResolver,
    ) -> Result<Self, XPathError> {
        let principal = principal_node_kind(axis);
        let interner = doc.interner();
        let namespace_symbol = |prefix: &str| -> Result<Option<Symbol>, XPathError> {
            let uri = resolve_prefix(namespaces, prefix).ok_or_else(|| {
                XPathError::UndeclaredNamespacePrefix {
                    prefix: prefix.to_owned(),
                }
            })?;
            Ok(interner.get(uri))
        };
        let test = match test {
            NodeTest::Node => Prepared::AnyNode,
            NodeTest::Text => Prepared::Kind(NodeKind::Text),
            NodeTest::Comment => Prepared::Kind(NodeKind::Comment),
            NodeTest::ProcessingInstruction(None) => {
                Prepared::Kind(NodeKind::ProcessingInstruction)
            }
            NodeTest::ProcessingInstruction(Some(target)) => interner
                .get(target)
                .map_or(Prepared::Nothing, Prepared::PiTarget),
            NodeTest::Wildcard => Prepared::Kind(principal),
            NodeTest::NamespaceWildcard(prefix) => match namespace_symbol(prefix)? {
                Some(namespace) => Prepared::InNamespace {
                    kind: principal,
                    namespace,
                },
                None => Prepared::Nothing,
            },
            NodeTest::Name(name) => {
                let namespace = match &name.prefix {
                    None => None,
                    Some(prefix) => match namespace_symbol(prefix)? {
                        Some(namespace) => Some(namespace),
                        None => {
                            return Ok(Self {
                                test: Prepared::Nothing,
                            })
                        }
                    },
                };
                match interner.get(&name.local) {
                    Some(local) => Prepared::Name {
                        kind: principal,
                        namespace,
                        local,
                    },
                    None => Prepared::Nothing,
                }
            }
        };
        Ok(Self { test })
    }

    /// Whether `node` passes the test. `node` must be from the document the
    /// matcher was prepared for.
    #[must_use]
    pub fn matches(&self, doc: &Document, node: NodeId) -> bool {
        let data = doc.node(node);
        match self.test {
            Prepared::AnyNode => true,
            Prepared::Kind(kind) => data.kind() == kind,
            Prepared::Name {
                kind,
                namespace,
                local,
            } => {
                data.kind() == kind
                    && data
                        .name()
                        .is_some_and(|q| q.namespace == namespace && q.local == local)
            }
            Prepared::InNamespace { kind, namespace } => {
                data.kind() == kind && data.name().is_some_and(|q| q.namespace == Some(namespace))
            }
            Prepared::PiTarget(target) => {
                data.kind() == NodeKind::ProcessingInstruction
                    && data.name().is_some_and(|q| q.local == target)
            }
            Prepared::Nothing => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use jits_xslt_tree::{XmlParser, XmlRsParser};

    use super::*;
    use crate::context::Namespaces;

    const XML: &str = concat!(
        "<r xmlns:a='urn:a' id='r1'>",
        "<p><c1/><c2 n='1'><g/></c2><c3/></p>",
        "<q a:x='2'>text<!--note--><?pi data?></q>",
        "</r>",
    );

    fn doc() -> Document {
        XmlRsParser::with_secure_defaults().parse(XML).unwrap()
    }

    /// A short label for a node: its name, `@name`, `#text`, `#comment`,
    /// `#pi`, `ns:prefix` or `/`.
    fn label(doc: &Document, id: NodeId) -> String {
        match doc.kind(id) {
            NodeKind::Root => "/".to_owned(),
            NodeKind::Element => doc.qualified_name(id),
            NodeKind::Attribute => format!("@{}", doc.qualified_name(id)),
            NodeKind::Namespace => format!("ns:{}", doc.local_name(id)),
            NodeKind::Text => "#text".to_owned(),
            NodeKind::Comment => "#comment".to_owned(),
            NodeKind::ProcessingInstruction => "#pi".to_owned(),
        }
    }

    fn find(doc: &Document, name: &str) -> NodeId {
        doc.all_nodes()
            .find(|&id| label(doc, id) == name)
            .unwrap_or_else(|| panic!("no node {name}"))
    }

    fn walk(doc: &Document, axis: Axis, from: &str) -> Vec<String> {
        axis_nodes(doc, axis, find(doc, from))
            .map(|id| label(doc, id))
            .collect()
    }

    #[test]
    fn forward_axes_run_in_document_order() {
        let doc = doc();
        assert_eq!(walk(&doc, Axis::Child, "p"), ["c1", "c2", "c3"]);
        assert_eq!(walk(&doc, Axis::Descendant, "p"), ["c1", "c2", "g", "c3"]);
        assert_eq!(walk(&doc, Axis::DescendantOrSelf, "c2"), ["c2", "g"]);
        assert_eq!(walk(&doc, Axis::FollowingSibling, "c1"), ["c2", "c3"]);
        assert_eq!(
            walk(&doc, Axis::Following, "c2"),
            ["c3", "q", "#text", "#comment", "#pi"]
        );
        assert_eq!(walk(&doc, Axis::Attribute, "r"), ["@id"]);
        assert_eq!(walk(&doc, Axis::Namespace, "r"), ["ns:xml", "ns:a"]);
        assert_eq!(walk(&doc, Axis::SelfAxis, "g"), ["g"]);
    }

    #[test]
    fn reverse_axes_run_nearest_first() {
        let doc = doc();
        assert_eq!(walk(&doc, Axis::Parent, "g"), ["c2"]);
        assert_eq!(walk(&doc, Axis::Ancestor, "g"), ["c2", "p", "r", "/"]);
        assert_eq!(
            walk(&doc, Axis::AncestorOrSelf, "g"),
            ["g", "c2", "p", "r", "/"]
        );
        assert_eq!(walk(&doc, Axis::PrecedingSibling, "c3"), ["c2", "c1"]);
        // Not p, r or the root: they are ancestors.
        assert_eq!(walk(&doc, Axis::Preceding, "c3"), ["g", "c2", "c1"]);
        assert_eq!(
            walk(&doc, Axis::Preceding, "#pi"),
            ["#comment", "#text", "c3", "g", "c2", "c1", "p"]
        );
    }

    #[test]
    fn every_axis_runs_in_the_direction_is_reverse_gives() {
        // From every node of the document, including the attribute and
        // namespace nodes: strictly descending ids on the reverse axes,
        // strictly ascending ones on the others.
        let doc = doc();
        for axis in Axis::ALL {
            for node in doc.all_nodes() {
                let ids: Vec<u32> = axis_nodes(&doc, axis, node).map(|id| id.0).collect();
                let in_direction = ids.windows(2).all(|pair| {
                    if axis.is_reverse() {
                        pair[0] > pair[1]
                    } else {
                        pair[0] < pair[1]
                    }
                });
                assert!(
                    in_direction,
                    "{} from {}: {ids:?}",
                    axis.name(),
                    label(&doc, node)
                );
            }
        }
    }

    #[test]
    fn attribute_and_namespace_nodes_are_only_on_their_own_axes() {
        let doc = doc();
        assert!(!walk(&doc, Axis::Descendant, "r")
            .iter()
            .any(|n| n.starts_with('@') || n.starts_with("ns:")));
        assert!(!walk(&doc, Axis::Preceding, "#pi")
            .iter()
            .any(|n| n.starts_with('@') || n.starts_with("ns:")));
        assert_eq!(walk(&doc, Axis::Child, "@n"), Vec::<String>::new());
        assert_eq!(
            walk(&doc, Axis::FollowingSibling, "@n"),
            Vec::<String>::new()
        );
        assert_eq!(walk(&doc, Axis::Parent, "@n"), ["c2"]);
        assert_eq!(walk(&doc, Axis::Ancestor, "ns:a"), ["r", "/"]);
    }

    #[test]
    fn attribute_and_namespace_nodes_precede_their_elements_children() {
        let doc = doc();
        // The children of c2 come after @n in document order, and they are
        // not its descendants, so they are on its following axis.
        assert_eq!(
            walk(&doc, Axis::Following, "@n"),
            ["g", "c3", "q", "#text", "#comment", "#pi"]
        );
        // Its preceding axis is c2's: c1, but not the ancestors p, r, /.
        assert_eq!(walk(&doc, Axis::Preceding, "@n"), ["c1"]);
        // The same for a namespace node of r: all of r's subtree follows it.
        assert_eq!(
            walk(&doc, Axis::Following, "ns:a"),
            ["p", "c1", "c2", "g", "c3", "q", "#text", "#comment", "#pi"]
        );
        assert_eq!(walk(&doc, Axis::Preceding, "ns:a"), Vec::<String>::new());
        assert_eq!(walk(&doc, Axis::Following, "/"), Vec::<String>::new());
        assert_eq!(walk(&doc, Axis::Preceding, "/"), Vec::<String>::new());
    }

    #[test]
    fn node_tests_use_the_principal_node_kind_and_expanded_names() {
        let doc = doc();
        let mut namespaces = Namespaces::new();
        namespaces.insert("b", "urn:a");
        let q = find(&doc, "q");
        let attribute = find(&doc, "@a:x");
        let test = |axis, node, test: NodeTest| {
            matches_node_test(&doc, axis, node, &test, &namespaces).unwrap()
        };

        assert!(test(Axis::Child, q, NodeTest::Wildcard));
        assert!(!test(Axis::Attribute, q, NodeTest::Wildcard));
        assert!(test(Axis::Attribute, attribute, NodeTest::Wildcard));
        assert!(!test(Axis::Child, attribute, NodeTest::Wildcard));
        // `a:x` is matched through any prefix bound to its namespace URI.
        let b_x = crate::ast::QName::prefixed("b", "x");
        assert!(test(Axis::Attribute, attribute, NodeTest::Name(b_x)));
        assert!(!test(
            Axis::Attribute,
            attribute,
            NodeTest::Name(crate::ast::QName::unprefixed("x"))
        ));
        assert!(test(
            Axis::Attribute,
            attribute,
            NodeTest::NamespaceWildcard("b".to_owned())
        ));
        assert!(test(Axis::Child, attribute, NodeTest::Node));
        assert!(!test(Axis::Child, q, NodeTest::Text));
        assert!(test(
            Axis::Child,
            find(&doc, "#pi"),
            NodeTest::ProcessingInstruction(Some("pi".to_owned()))
        ));
        assert!(!test(
            Axis::Child,
            find(&doc, "#pi"),
            NodeTest::ProcessingInstruction(Some("other".to_owned()))
        ));
    }

    #[test]
    fn an_undeclared_prefix_is_an_error() {
        let doc = doc();
        let result = matches_node_test(
            &doc,
            Axis::Child,
            doc.root(),
            &NodeTest::NamespaceWildcard("nope".to_owned()),
            &Namespaces::new(),
        );
        assert_eq!(
            result,
            Err(XPathError::UndeclaredNamespacePrefix {
                prefix: "nope".to_owned()
            })
        );
    }
}
