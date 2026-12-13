//! Event-driven construction of a [`Document`].
//!
//! [`DocumentBuilder`] receives the same stream of events an XML parser
//! produces (start tag, namespace declaration, attribute, text, end tag, ...)
//! and lays the nodes out in the arena in XPath document order. Tests use it
//! to hand-build documents; Step 2.2 will drive it from the real XML parser.

use std::collections::HashMap;

use crate::document::Document;
use crate::dtd::Dtd;
use crate::interner::{Interner, Symbol, XMLNS_NAMESPACE_URI, XML_NAMESPACE_URI};
use crate::node::{NodeData, NodeId, NodeKind, QName};
use crate::TreeError;

/// A namespace binding in scope: prefix (`Symbol::EMPTY` for the default
/// namespace) and namespace URI.
type Binding = (Symbol, Symbol);

/// An element whose start tag has been flushed and whose end tag is pending.
#[derive(Debug)]
struct OpenElement {
    id: NodeId,
    /// Every namespace binding in scope on this element, in the order their
    /// namespace nodes were laid out.
    scope: Vec<Binding>,
}

/// A start tag that is still collecting namespace declarations and attributes.
///
/// It is held back because, in document order, an element's namespace nodes
/// come before its attribute nodes, but an XML parser may report `xmlns`
/// declarations and ordinary attributes interleaved.
#[derive(Debug)]
struct PendingElement {
    prefix: Option<Symbol>,
    local: Symbol,
    lexical: String,
    /// Declared prefix (`Symbol::EMPTY` = default) and URI (`None` = `xmlns=""`).
    declarations: Vec<(Symbol, Option<Symbol>)>,
    attributes: Vec<PendingAttribute>,
}

#[derive(Debug)]
struct PendingAttribute {
    prefix: Option<Symbol>,
    local: Symbol,
    lexical: String,
    value: Box<str>,
    /// Registers the value in the document's ID index (DTD `ID` type or `xml:id`).
    is_id: bool,
}

/// Builds an immutable [`Document`] from a stream of parse events.
///
/// ```
/// use jits_xslt_tree::DocumentBuilder;
///
/// let mut b = DocumentBuilder::new();
/// b.start_element("greeting")?;
/// b.attribute("lang", "en")?;
/// b.text("Hello, ")?;
/// b.text("world")?; // merged with the previous text node
/// b.end_element()?;
/// let doc = b.finish()?;
///
/// let greeting = doc.document_element().unwrap();
/// assert_eq!(doc.string_value(greeting), "Hello, world");
/// # Ok::<(), jits_xslt_tree::TreeError>(())
/// ```
///
/// Text and several elements may appear directly under the root. A
/// well-formed XML document never produces that, but XSLT result tree
/// fragments do, and they reuse this builder.
#[derive(Debug)]
pub struct DocumentBuilder {
    nodes: Vec<NodeData>,
    interner: Interner,
    /// Open elements; the root is always at the bottom.
    open: Vec<OpenElement>,
    pending: Option<PendingElement>,
    /// Character data not yet written to the arena, so that adjacent text
    /// events become a single text node (XPath 1.0 §5.7).
    pending_text: String,
    /// ID value -> element, first occurrence wins, for XPath `id()`.
    ids: HashMap<Box<str>, NodeId>,
    dtd: Option<Box<Dtd>>,
}

impl Default for DocumentBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentBuilder {
    /// Creates a builder holding only the root node.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: vec![NodeData::new(NodeKind::Root, None, Box::from(""))],
            interner: Interner::new(),
            open: vec![OpenElement {
                id: NodeId::ROOT,
                // The xml prefix is implicitly bound on every element.
                scope: vec![(Symbol::XML_PREFIX, Symbol::XML_NAMESPACE)],
            }],
            pending: None,
            pending_text: String::new(),
            ids: HashMap::new(),
            dtd: None,
        }
    }

    /// Returns how many nodes are in the arena so far, including the root and
    /// all attribute and namespace nodes. Parsers use this to enforce a node
    /// limit while building.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Attaches DTD metadata to the document being built.
    pub fn set_dtd(&mut self, dtd: Dtd) {
        self.dtd = Some(Box::new(dtd));
    }

    /// Returns the interner, for example to look up symbols while building.
    #[must_use]
    pub fn interner(&self) -> &Interner {
        &self.interner
    }

    /// Opens an element named by the lexical QName `name` (`local` or `prefix:local`).
    ///
    /// The prefix is resolved when the start tag is complete, so namespace
    /// declarations on the same tag may follow this call.
    pub fn start_element(&mut self, name: &str) -> Result<(), TreeError> {
        self.flush()?;
        let (prefix, local) = self.split_qname(name)?;
        if prefix == Some(Symbol::XMLNS_PREFIX) {
            return Err(TreeError::InvalidName(name.to_owned()));
        }
        self.pending = Some(PendingElement {
            prefix,
            local,
            lexical: name.to_owned(),
            declarations: Vec::new(),
            attributes: Vec::new(),
        });
        Ok(())
    }

    /// Adds a namespace declaration to the current start tag: `prefix` is
    /// `None` for `xmlns="uri"` and `Some(p)` for `xmlns:p="uri"`.
    /// `xmlns=""` undeclares the default namespace.
    pub fn namespace(&mut self, prefix: Option<&str>, uri: &str) -> Result<(), TreeError> {
        let bad = |why: &str| {
            let p = prefix.map_or_else(|| "xmlns".to_owned(), |p| format!("xmlns:{p}"));
            Err(TreeError::InvalidNamespaceDeclaration(format!(
                "{p}=\"{uri}\": {why}"
            )))
        };
        if self.pending.is_none() {
            return Err(TreeError::MalformedTree(
                "namespace declaration outside a start tag",
            ));
        }
        // Namespaces in XML 1.0 §3: the reserved prefixes and URIs.
        match prefix {
            Some("xmlns") => return bad("the xmlns prefix cannot be declared"),
            Some("xml") if uri != XML_NAMESPACE_URI => {
                return bad("the xml prefix is bound to the XML namespace")
            }
            Some(p) if p != "xml" && uri == XML_NAMESPACE_URI => {
                return bad("the XML namespace may only be bound to xml")
            }
            None if uri == XML_NAMESPACE_URI => {
                return bad("the XML namespace cannot be the default")
            }
            Some("") => return bad("empty prefix"),
            Some(p) if p.contains(':') => return bad("prefix contains a colon"),
            Some(_) if uri.is_empty() => return bad("a prefix cannot be undeclared in XML 1.0"),
            _ => {}
        }
        if uri == XMLNS_NAMESPACE_URI {
            return bad("the xmlns namespace cannot be declared");
        }

        let prefix_sym = match prefix {
            Some(p) => self.intern(p)?,
            None => Symbol::EMPTY,
        };
        let uri_sym = if uri.is_empty() {
            None
        } else {
            Some(self.intern(uri)?)
        };
        let pending = self.pending.as_mut().ok_or(TreeError::MalformedTree(
            "namespace declaration outside a start tag",
        ))?;
        if pending.declarations.iter().any(|&(p, _)| p == prefix_sym) {
            return bad("declared twice on the same element");
        }
        pending.declarations.push((prefix_sym, uri_sym));
        Ok(())
    }

    /// Adds an attribute to the current start tag. `name` is a lexical QName.
    /// Do not pass `xmlns` declarations here; use [`namespace`](Self::namespace).
    pub fn attribute(&mut self, name: &str, value: &str) -> Result<(), TreeError> {
        self.add_attribute(name, value, false)
    }

    /// Adds an attribute whose value identifies its element for XPath `id()`:
    /// one declared with type `ID` in the DTD, or `xml:id`. When two elements
    /// share an ID, the first in document order wins.
    pub fn id_attribute(&mut self, name: &str, value: &str) -> Result<(), TreeError> {
        self.add_attribute(name, value, true)
    }

    fn add_attribute(&mut self, name: &str, value: &str, is_id: bool) -> Result<(), TreeError> {
        if self.pending.is_none() {
            return Err(TreeError::MalformedTree("attribute outside a start tag"));
        }
        let (prefix, local) = self.split_qname(name)?;
        if prefix == Some(Symbol::XMLNS_PREFIX)
            || (prefix.is_none() && local == Symbol::XMLNS_PREFIX)
        {
            return Err(TreeError::InvalidName(name.to_owned()));
        }
        let pending = self
            .pending
            .as_mut()
            .ok_or(TreeError::MalformedTree("attribute outside a start tag"))?;
        pending.attributes.push(PendingAttribute {
            prefix,
            local,
            lexical: name.to_owned(),
            value: Box::from(value),
            is_id,
        });
        Ok(())
    }

    /// Appends character data. Consecutive calls produce one text node;
    /// empty strings produce nothing.
    pub fn text(&mut self, text: &str) -> Result<(), TreeError> {
        self.flush_pending_element()?;
        self.pending_text.push_str(text);
        Ok(())
    }

    /// Appends a comment node.
    pub fn comment(&mut self, text: &str) -> Result<(), TreeError> {
        self.flush()?;
        let node = NodeData::new(NodeKind::Comment, None, Box::from(text));
        self.push_child(node)?;
        Ok(())
    }

    /// Appends a processing-instruction node with the given target and data.
    pub fn processing_instruction(&mut self, target: &str, data: &str) -> Result<(), TreeError> {
        self.flush()?;
        if target.is_empty() || target.contains(':') {
            return Err(TreeError::InvalidName(target.to_owned()));
        }
        let target = self.intern(target)?;
        let node = NodeData::new(
            NodeKind::ProcessingInstruction,
            Some(QName::local(target)),
            Box::from(data),
        );
        self.push_child(node)?;
        Ok(())
    }

    /// Closes the most recently opened element.
    pub fn end_element(&mut self) -> Result<(), TreeError> {
        self.flush()?;
        if self.open.len() < 2 {
            return Err(TreeError::MalformedTree(
                "end_element without a matching start_element",
            ));
        }
        let end = self.len_u32()?;
        if let Some(el) = self.open.pop() {
            self.nodes[el.id.index()].subtree_end = end;
        }
        Ok(())
    }

    /// Finishes the document. Every opened element must have been closed.
    pub fn finish(mut self) -> Result<Document, TreeError> {
        self.flush()?;
        if self.open.len() != 1 {
            return Err(TreeError::MalformedTree(
                "unclosed element at end of document",
            ));
        }
        let end = self.len_u32()?;
        self.nodes[NodeId::ROOT.index()].subtree_end = end;
        Ok(Document {
            nodes: self.nodes,
            interner: self.interner,
            ids: self.ids,
            dtd: self.dtd,
        })
    }

    // ----- internals --------------------------------------------------------

    fn intern(&mut self, s: &str) -> Result<Symbol, TreeError> {
        self.interner
            .intern(s)
            .ok_or(TreeError::LimitExceeded("interner is full"))
    }

    fn len_u32(&self) -> Result<u32, TreeError> {
        u32::try_from(self.nodes.len())
            .map_err(|_| TreeError::LimitExceeded("more than u32::MAX nodes"))
    }

    /// Splits `prefix:local` and interns both parts.
    fn split_qname(&mut self, name: &str) -> Result<(Option<Symbol>, Symbol), TreeError> {
        let invalid = || TreeError::InvalidName(name.to_owned());
        let (prefix, local) = match name.split_once(':') {
            Some((p, l)) => (Some(p), l),
            None => (None, name),
        };
        if local.is_empty() || local.contains(':') || prefix == Some("") {
            return Err(invalid());
        }
        let prefix = match prefix {
            Some(p) => Some(self.intern(p)?),
            None => None,
        };
        let local = self.intern(local)?;
        Ok((prefix, local))
    }

    /// Writes out any buffered start tag and buffered text.
    fn flush(&mut self) -> Result<(), TreeError> {
        self.flush_pending_element()?;
        self.flush_text()
    }

    fn flush_text(&mut self) -> Result<(), TreeError> {
        if self.pending_text.is_empty() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.pending_text).into_boxed_str();
        self.push_child(NodeData::new(NodeKind::Text, None, text))?;
        Ok(())
    }

    /// Appends `node` to the arena as the last child of the innermost open
    /// element and returns its id. Leaf nodes get their `subtree_end` here.
    fn push_child(&mut self, mut node: NodeData) -> Result<NodeId, TreeError> {
        let id = NodeId(self.len_u32()?);
        if id.0 == u32::MAX {
            return Err(TreeError::LimitExceeded("more than u32::MAX nodes"));
        }
        let parent = self.open.last().map_or(NodeId::ROOT, |o| o.id);
        let prev = self.nodes[parent.index()].last_child;

        node.parent = Some(parent);
        node.prev_sibling = prev;
        node.subtree_end = id.0 + 1;
        self.nodes.push(node);

        match prev {
            Some(p) => self.nodes[p.index()].next_sibling = Some(id),
            None => self.nodes[parent.index()].first_child = Some(id),
        }
        self.nodes[parent.index()].last_child = Some(id);
        Ok(id)
    }

    /// Appends an attribute or namespace node owned by `element`. These have a
    /// parent but are not children, so no sibling links are set.
    fn push_owned(&mut self, element: NodeId, mut node: NodeData) -> Result<(), TreeError> {
        let id = self.len_u32()?;
        if id == u32::MAX {
            return Err(TreeError::LimitExceeded("more than u32::MAX nodes"));
        }
        node.parent = Some(element);
        node.subtree_end = id + 1;
        self.nodes.push(node);
        Ok(())
    }

    /// Resolves and writes out the buffered start tag: the element node, then
    /// its namespace nodes, then its attribute nodes.
    fn flush_pending_element(&mut self) -> Result<(), TreeError> {
        let Some(pending) = self.pending.take() else {
            return Ok(());
        };

        // 1. Compute the namespaces in scope on the new element.
        let mut scope = self
            .open
            .last()
            .map(|o| o.scope.clone())
            .unwrap_or_default();
        for &(prefix, uri) in &pending.declarations {
            let existing = scope.iter().position(|&(p, _)| p == prefix);
            match (existing, uri) {
                (Some(i), Some(uri)) => scope[i].1 = uri,
                (None, Some(uri)) => scope.push((prefix, uri)),
                (Some(i), None) => {
                    scope.remove(i);
                }
                (None, None) => {}
            }
        }
        let lookup = |prefix: Symbol| scope.iter().find(|&&(p, _)| p == prefix).map(|&(_, u)| u);

        // 2. Resolve the element name. Unprefixed elements take the default namespace.
        let namespace = match pending.prefix {
            Some(p) => Some(
                lookup(p).ok_or_else(|| TreeError::UndeclaredPrefix(pending.lexical.clone()))?,
            ),
            None => lookup(Symbol::EMPTY),
        };
        let name = QName {
            prefix: pending.prefix,
            namespace,
            local: pending.local,
        };

        // 3. Resolve attribute names. Unprefixed attributes are in no namespace.
        let mut attributes: Vec<(QName, Box<str>, bool)> =
            Vec::with_capacity(pending.attributes.len());
        for attr in pending.attributes {
            let namespace = match attr.prefix {
                Some(p) => Some(
                    lookup(p).ok_or_else(|| TreeError::UndeclaredPrefix(attr.lexical.clone()))?,
                ),
                None => None,
            };
            let qname = QName {
                prefix: attr.prefix,
                namespace,
                local: attr.local,
            };
            if attributes.iter().any(|(q, _, _)| q.expanded_eq(&qname)) {
                return Err(TreeError::DuplicateAttribute(attr.lexical));
            }
            attributes.push((qname, attr.value, attr.is_id));
        }

        // 4. Lay out element, namespace nodes, attribute nodes.
        let element =
            self.push_child(NodeData::new(NodeKind::Element, Some(name), Box::from("")))?;
        let namespaces_start = self.len_u32()?;
        for &(prefix, uri) in &scope {
            let uri_text = Box::from(self.interner.resolve(uri));
            let node = NodeData::new(NodeKind::Namespace, Some(QName::local(prefix)), uri_text);
            self.push_owned(element, node)?;
        }
        let attributes_start = self.len_u32()?;
        for (qname, value, is_id) in attributes {
            if is_id && !self.ids.contains_key(&value) {
                self.ids.insert(value.clone(), element);
            }
            self.push_owned(
                element,
                NodeData::new(NodeKind::Attribute, Some(qname), value),
            )?;
        }
        let attributes_end = self.len_u32()?;

        let el = &mut self.nodes[element.index()];
        el.namespaces_start = namespaces_start;
        el.attributes_start = attributes_start;
        el.attributes_end = attributes_end;
        el.subtree_end = attributes_end;

        self.open.push(OpenElement { id: element, scope });
        Ok(())
    }
}
