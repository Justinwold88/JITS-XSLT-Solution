//! Node identifiers, node kinds, and the per-node record stored in the arena
//! (see ADR-0001).

use crate::interner::Symbol;

/// Compact integer identifier for a node in an arena-allocated XML document.
///
/// Nodes are stored in pre-order (document order), so for two nodes of the
/// same document `a < b` exactly when `a` comes before `b` in document order.
/// A `NodeId` is only meaningful for the [`Document`](crate::Document) that
/// produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

impl NodeId {
    /// The root node of every document.
    pub const ROOT: NodeId = NodeId(0);

    /// Returns the node's position in the arena.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// The seven node types of the XPath 1.0 data model (XPath 1.0 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    /// The document root. Exactly one per document, always `NodeId::ROOT`.
    Root,
    /// An element.
    Element,
    /// An attribute. Its parent is its element, but it is not a child of it.
    Attribute,
    /// An in-scope namespace binding of an element. Like attributes, its parent
    /// is its element, but it is not a child of it.
    Namespace,
    /// A run of character data. Adjacent text is always merged into one node.
    Text,
    /// A comment.
    Comment,
    /// A processing instruction.
    ProcessingInstruction,
}

/// A resolved XML name: optional prefix, optional namespace URI, and local part.
///
/// Two names are equal as XPath *expanded names* when `namespace` and `local`
/// are equal; the prefix is kept only for `name()` and serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QName {
    /// The prefix as written in the source, if any.
    pub prefix: Option<Symbol>,
    /// The namespace URI the name resolved to, or `None` for no namespace.
    pub namespace: Option<Symbol>,
    /// The local part of the name.
    pub local: Symbol,
}

impl QName {
    /// A name in no namespace, with no prefix.
    #[must_use]
    pub const fn local(local: Symbol) -> Self {
        Self {
            prefix: None,
            namespace: None,
            local,
        }
    }

    /// Returns `true` when both names have the same namespace URI and local part.
    #[must_use]
    pub fn expanded_eq(&self, other: &QName) -> bool {
        self.namespace == other.namespace && self.local == other.local
    }
}

/// One node record in the arena.
///
/// Links to other nodes are `Option<NodeId>` instead of pointers, which is
/// why the tree needs no `unsafe` code and no reference counting.
///
/// What `name` and `value` hold depends on `kind`:
///
/// | kind | `name` | `value` |
/// | :--- | :--- | :--- |
/// | Root | `None` | empty |
/// | Element | element name | empty |
/// | Attribute | attribute name | attribute value |
/// | Namespace | local part = prefix (`Symbol::EMPTY` for the default namespace) | namespace URI |
/// | Text | `None` | character data |
/// | Comment | `None` | comment text |
/// | ProcessingInstruction | local part = target | PI data |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeData {
    pub(crate) kind: NodeKind,
    pub(crate) name: Option<QName>,
    pub(crate) value: Box<str>,
    pub(crate) parent: Option<NodeId>,
    pub(crate) first_child: Option<NodeId>,
    pub(crate) last_child: Option<NodeId>,
    pub(crate) prev_sibling: Option<NodeId>,
    pub(crate) next_sibling: Option<NodeId>,
    /// Elements only: the namespace nodes occupy `namespaces_start..attributes_start`
    /// and the attribute nodes occupy `attributes_start..attributes_end`.
    pub(crate) namespaces_start: u32,
    pub(crate) attributes_start: u32,
    pub(crate) attributes_end: u32,
    /// Exclusive end of this node's subtree: every node with an id in
    /// `self + 1 .. subtree_end` is a namespace, attribute, or descendant of
    /// this node.
    pub(crate) subtree_end: u32,
}

impl NodeData {
    /// Creates a record with no links. The builder fills in links as it goes.
    pub(crate) fn new(kind: NodeKind, name: Option<QName>, value: Box<str>) -> Self {
        Self {
            kind,
            name,
            value,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
            namespaces_start: 0,
            attributes_start: 0,
            attributes_end: 0,
            subtree_end: 0,
        }
    }

    /// The node's kind.
    #[must_use]
    pub fn kind(&self) -> NodeKind {
        self.kind
    }

    /// The node's name, for elements, attributes, namespaces, and PIs.
    #[must_use]
    pub fn name(&self) -> Option<QName> {
        self.name
    }

    /// The node's own text: attribute value, namespace URI, text content,
    /// comment text, or PI data. Empty for root and element nodes.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

/// An iterator over a contiguous run of node ids, such as an element's
/// attributes or namespace nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRange {
    start: u32,
    end: u32,
}

impl NodeRange {
    pub(crate) const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// An empty range.
    pub(crate) const fn empty() -> Self {
        Self { start: 0, end: 0 }
    }
}

impl Iterator for NodeRange {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        if self.start < self.end {
            let id = NodeId(self.start);
            self.start += 1;
            Some(id)
        } else {
            None
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = (self.end - self.start) as usize;
        (n, Some(n))
    }
}

impl DoubleEndedIterator for NodeRange {
    fn next_back(&mut self) -> Option<NodeId> {
        if self.start < self.end {
            self.end -= 1;
            Some(NodeId(self.end))
        } else {
            None
        }
    }
}

impl ExactSizeIterator for NodeRange {}
impl std::iter::FusedIterator for NodeRange {}
