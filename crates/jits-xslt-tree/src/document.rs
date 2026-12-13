//! The immutable arena document and its read-only accessors.

use std::collections::HashMap;

use crate::dtd::Dtd;
use crate::interner::{Interner, Symbol};
use crate::node::{NodeData, NodeId, NodeKind, NodeRange, QName};

/// An immutable XML document stored as a flat, pre-ordered arena of nodes.
///
/// Build one with [`DocumentBuilder`](crate::DocumentBuilder) (or, from Step
/// 2.2 on, with an [`XmlParser`](crate::XmlParser)). Within the arena, each
/// element is followed first by its namespace nodes, then by its attribute
/// nodes, then by its descendants, which is exactly XPath 1.0 document order
/// (§5). `NodeId(0)` is always the root.
#[derive(Debug, Clone)]
pub struct Document {
    pub(crate) nodes: Vec<NodeData>,
    pub(crate) interner: Interner,
    /// ID value -> element, for XPath `id()`.
    pub(crate) ids: HashMap<Box<str>, NodeId>,
    pub(crate) dtd: Option<Box<Dtd>>,
}

impl Default for Document {
    /// A document that holds only a root node.
    fn default() -> Self {
        let mut root = NodeData::new(NodeKind::Root, None, Box::from(""));
        root.subtree_end = 1;
        Self {
            nodes: vec![root],
            interner: Interner::new(),
            ids: HashMap::new(),
            dtd: None,
        }
    }
}

impl Document {
    // ----- whole-document access -------------------------------------------

    /// Returns the root node id (always `NodeId::ROOT`).
    #[must_use]
    pub fn root(&self) -> NodeId {
        NodeId::ROOT
    }

    /// Returns the number of nodes in the arena, including the root and all
    /// attribute and namespace nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the interner that owns every name and namespace URI in this document.
    #[must_use]
    pub fn interner(&self) -> &Interner {
        &self.interner
    }

    /// Returns the record for `id`, or `None` if `id` is not from this document.
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&NodeData> {
        self.nodes.get(id.index())
    }

    /// Returns the record for `id`.
    ///
    /// # Panics
    ///
    /// Panics if `id` is not from this document.
    #[must_use]
    pub fn node(&self, id: NodeId) -> &NodeData {
        &self.nodes[id.index()]
    }

    /// Iterates over every node id in document order.
    pub fn all_nodes(&self) -> NodeRange {
        // The builder guarantees the length fits in a u32.
        NodeRange::new(0, self.nodes.len() as u32)
    }

    /// Returns the single element child of the root, if there is one.
    #[must_use]
    pub fn document_element(&self) -> Option<NodeId> {
        self.children(NodeId::ROOT)
            .find(|&c| self.kind(c) == NodeKind::Element)
    }

    /// Returns the element whose `ID`-typed attribute (declared in the DTD) or
    /// `xml:id` attribute has this value. This is the lookup behind XPath
    /// `id()`. When several elements share an ID, the first one wins.
    #[must_use]
    pub fn element_by_id(&self, id: &str) -> Option<NodeId> {
        self.ids.get(id).copied()
    }

    /// Returns the DTD metadata from the document's `<!DOCTYPE>`, if it had one.
    #[must_use]
    pub fn dtd(&self) -> Option<&Dtd> {
        self.dtd.as_deref()
    }

    /// Returns the system identifier of an unparsed entity, for XSLT
    /// `unparsed-entity-uri()`. The URI is returned as written, unresolved.
    #[must_use]
    pub fn unparsed_entity_uri(&self, name: &str) -> Option<&str> {
        self.dtd()?.unparsed_entity(name).map(|e| &*e.system_id)
    }

    // ----- per-node properties ---------------------------------------------

    /// Returns the kind of `id`.
    #[must_use]
    pub fn kind(&self, id: NodeId) -> NodeKind {
        self.node(id).kind
    }

    /// Returns the resolved name of an element, attribute, namespace, or PI node.
    #[must_use]
    pub fn name(&self, id: NodeId) -> Option<QName> {
        self.node(id).name
    }

    /// Returns the local part of the node's name as a string, or `""` for nodes
    /// without a name. For a namespace node this is its prefix; for a PI it is
    /// the target. This is what XPath `local-name()` returns.
    #[must_use]
    pub fn local_name(&self, id: NodeId) -> &str {
        self.node(id)
            .name
            .map_or("", |q| self.interner.resolve(q.local))
    }

    /// Returns the namespace URI of an element or attribute, or `None`.
    /// This is what XPath `namespace-uri()` returns (as `""` when `None`).
    #[must_use]
    pub fn namespace_uri(&self, id: NodeId) -> Option<&str> {
        self.node(id)
            .name
            .and_then(|q| q.namespace)
            .map(|ns| self.interner.resolve(ns))
    }

    /// Returns the prefix the node's name was written with, if any.
    #[must_use]
    pub fn prefix(&self, id: NodeId) -> Option<&str> {
        self.node(id)
            .name
            .and_then(|q| q.prefix)
            .map(|p| self.interner.resolve(p))
    }

    /// Returns the node's qualified name as written (`prefix:local` or `local`),
    /// or `""` for nodes without a name. This is what XPath `name()` returns.
    #[must_use]
    pub fn qualified_name(&self, id: NodeId) -> String {
        match (self.prefix(id), self.local_name(id)) {
            (Some(p), local) => format!("{p}:{local}"),
            (None, local) => local.to_owned(),
        }
    }

    /// Returns the node's own text: attribute value, namespace URI, text,
    /// comment, or PI data. Empty for root and element nodes; see
    /// [`string_value`](Self::string_value) for the XPath string-value.
    #[must_use]
    pub fn value(&self, id: NodeId) -> &str {
        &self.node(id).value
    }

    // ----- tree links -------------------------------------------------------

    /// Returns the parent of `id`. The parent of an attribute or namespace
    /// node is its element. The root has no parent.
    #[must_use]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// Returns the first child of `id`. Attributes and namespaces are not children.
    #[must_use]
    pub fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).first_child
    }

    /// Returns the last child of `id`.
    #[must_use]
    pub fn last_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).last_child
    }

    /// Returns the previous sibling of `id`. Attribute and namespace nodes have
    /// no siblings.
    #[must_use]
    pub fn prev_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).prev_sibling
    }

    /// Returns the next sibling of `id`.
    #[must_use]
    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).next_sibling
    }

    /// Iterates over the children of `id` in document order.
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            doc: self,
            front: self.first_child(id),
            back: self.last_child(id),
        }
    }

    /// Iterates over the ancestors of `id`, nearest first, ending at the root.
    pub fn ancestors(&self, id: NodeId) -> Ancestors<'_> {
        Ancestors {
            doc: self,
            next: self.parent(id),
        }
    }

    /// Returns the attribute nodes of an element in document order. Empty for
    /// every other node kind. Namespace declarations (`xmlns`, `xmlns:p`) are
    /// never attribute nodes.
    pub fn attributes(&self, id: NodeId) -> NodeRange {
        let n = self.node(id);
        if n.kind == NodeKind::Element {
            NodeRange::new(n.attributes_start, n.attributes_end)
        } else {
            NodeRange::empty()
        }
    }

    /// Returns the in-scope namespace nodes of an element: one per prefix in
    /// scope, including the implicit `xml` binding. Empty for every other node
    /// kind. Each element owns its own namespace nodes (XPath 1.0 §5.4).
    pub fn namespaces(&self, id: NodeId) -> NodeRange {
        let n = self.node(id);
        if n.kind == NodeKind::Element {
            NodeRange::new(n.namespaces_start, n.attributes_start)
        } else {
            NodeRange::empty()
        }
    }

    /// Finds an attribute of `element` by expanded name.
    #[must_use]
    pub fn attribute(
        &self,
        element: NodeId,
        namespace: Option<Symbol>,
        local: Symbol,
    ) -> Option<NodeId> {
        self.attributes(element).find(|&a| {
            self.node(a)
                .name
                .is_some_and(|q| q.namespace == namespace && q.local == local)
        })
    }

    /// Finds an attribute of `element` in no namespace by its local name.
    #[must_use]
    pub fn attribute_by_name(&self, element: NodeId, local: &str) -> Option<NodeId> {
        let local = self.interner.get(local)?;
        self.attribute(element, None, local)
    }

    /// Resolves `prefix` (`None` for the default namespace) against the
    /// namespaces in scope on `element`.
    #[must_use]
    pub fn lookup_namespace(&self, element: NodeId, prefix: Option<Symbol>) -> Option<Symbol> {
        let want = prefix.unwrap_or(Symbol::EMPTY);
        self.namespaces(element)
            .find(|&ns| self.node(ns).name.is_some_and(|q| q.local == want))
            .and_then(|ns| self.interner.get(self.value(ns)))
    }

    // ----- document order ---------------------------------------------------

    /// Returns `true` if `descendant` is a proper descendant of `ancestor`
    /// (children, grandchildren, and so on; not attributes or namespaces).
    #[must_use]
    pub fn is_descendant_of(&self, descendant: NodeId, ancestor: NodeId) -> bool {
        let a = self.node(ancestor);
        let first_child = a.attributes_end.max(ancestor.0 + 1);
        descendant.0 >= first_child && descendant.0 < a.subtree_end
    }

    /// Returns the exclusive end of the subtree rooted at `id`. Every node in
    /// `id + 1 .. subtree_end(id)` is a namespace, attribute, or descendant of `id`.
    #[must_use]
    pub fn subtree_end(&self, id: NodeId) -> NodeId {
        NodeId(self.node(id).subtree_end)
    }

    // ----- XPath string-value ----------------------------------------------

    /// Returns the XPath 1.0 string-value of a node (§5.1–§5.7):
    ///
    /// - root and element: the concatenation of all descendant text nodes in
    ///   document order;
    /// - attribute: the normalized attribute value;
    /// - namespace: the namespace URI;
    /// - text: the character data;
    /// - comment: the comment text, without `<!--` and `-->`;
    /// - processing instruction: the PI data, without the target.
    #[must_use]
    pub fn string_value(&self, id: NodeId) -> String {
        let n = self.node(id);
        match n.kind {
            NodeKind::Root | NodeKind::Element => {
                // Descendants are stored contiguously right after the node, so a
                // linear scan of the subtree replaces a recursive walk.
                let start = (id.0 + 1) as usize;
                let end = n.subtree_end as usize;
                let mut out = String::new();
                for d in &self.nodes[start..end] {
                    if d.kind == NodeKind::Text {
                        out.push_str(&d.value);
                    }
                }
                out
            }
            NodeKind::Attribute
            | NodeKind::Namespace
            | NodeKind::Text
            | NodeKind::Comment
            | NodeKind::ProcessingInstruction => n.value.to_string(),
        }
    }
}

/// Iterator over the children of a node. See [`Document::children`].
#[derive(Debug, Clone)]
pub struct Children<'a> {
    doc: &'a Document,
    front: Option<NodeId>,
    back: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let cur = self.front?;
        if self.front == self.back {
            self.front = None;
            self.back = None;
        } else {
            self.front = self.doc.next_sibling(cur);
        }
        Some(cur)
    }
}

impl DoubleEndedIterator for Children<'_> {
    fn next_back(&mut self) -> Option<NodeId> {
        let cur = self.back?;
        if self.front == self.back {
            self.front = None;
            self.back = None;
        } else {
            self.back = self.doc.prev_sibling(cur);
        }
        Some(cur)
    }
}

impl std::iter::FusedIterator for Children<'_> {}

/// Iterator over the ancestors of a node. See [`Document::ancestors`].
#[derive(Debug, Clone)]
pub struct Ancestors<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
}

impl Iterator for Ancestors<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let cur = self.next?;
        self.next = self.doc.parent(cur);
        Some(cur)
    }
}

impl std::iter::FusedIterator for Ancestors<'_> {}
