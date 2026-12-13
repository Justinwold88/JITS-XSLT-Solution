//! Nodes from more than one document. A [`DocId`] names a document, a
//! [`NodeRef`] names a node in one of them, and a [`DocumentStore`] finds the
//! [`Document`] behind a [`DocId`].
//!
//! XPath evaluates against one document, but XSLT's `document()` function
//! brings in others, and a node-set can then mix nodes from all of them. A
//! single [`Document`] is a store of one; a [`DocumentPool`] holds several.

use crate::document::Document;
use crate::node::NodeId;

/// Names a document in a [`DocumentStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocId(pub u32);

impl DocId {
    /// The main document: a [`Document`] used as a store on its own, or the
    /// first document added to a [`DocumentPool`].
    pub const PRIMARY: DocId = DocId(0);

    /// Returns the id as an index, for stores that keep their documents in a
    /// `Vec`.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// A node in one of several documents: the document, and the node in it.
///
/// `NodeRef`s order by document first and then by [`NodeId`]. Sorting them
/// keeps each document's nodes together and in document order, with the
/// documents in [`DocId`] order. XPath 1.0 only defines document order
/// within one document; ordering whole documents by id makes the order
/// across documents stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeRef {
    /// The document the node belongs to.
    pub doc: DocId,
    /// The node within that document.
    pub node: NodeId,
}

impl NodeRef {
    /// The node `node` of the document `doc`.
    #[must_use]
    pub const fn new(doc: DocId, node: NodeId) -> Self {
        Self { doc, node }
    }

    /// The node `node` of the primary document.
    #[must_use]
    pub const fn primary(node: NodeId) -> Self {
        Self::new(DocId::PRIMARY, node)
    }
}

/// Finds documents by [`DocId`].
pub trait DocumentStore {
    /// Returns the document with id `id`, or `None` if the store has none.
    fn document(&self, id: DocId) -> Option<&Document>;
}

/// A document is a store of one: it is [`DocId::PRIMARY`].
impl DocumentStore for Document {
    fn document(&self, id: DocId) -> Option<&Document> {
        (id == DocId::PRIMARY).then_some(self)
    }
}

/// A [`DocumentStore`] that owns its documents and numbers them in the order
/// they are added, starting at [`DocId::PRIMARY`].
#[derive(Debug, Clone, Default)]
pub struct DocumentPool {
    documents: Vec<Document>,
}

impl DocumentPool {
    /// Returns an empty pool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `document` and returns its id: [`DocId::PRIMARY`] for the first
    /// document, then `DocId(1)`, `DocId(2)` and so on.
    ///
    /// # Panics
    ///
    /// Panics if the pool already holds 2^32 documents, the most a `DocId`
    /// can number.
    pub fn add(&mut self, document: Document) -> DocId {
        let id = u32::try_from(self.documents.len())
            .expect("a DocumentPool holds at most 2^32 documents");
        self.documents.push(document);
        DocId(id)
    }

    /// Returns the number of documents in the pool.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Returns whether the pool holds no documents.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }
}

impl DocumentStore for DocumentPool {
    fn document(&self, id: DocId) -> Option<&Document> {
        self.documents.get(id.index())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{XmlParser, XmlRsParser};

    #[test]
    fn a_document_is_a_store_of_one() {
        let doc = Document::default();
        let found = doc.document(DocId::PRIMARY).expect("the primary document");
        assert!(std::ptr::eq(found, &doc));
        assert!(doc.document(DocId(1)).is_none());
    }

    #[test]
    fn a_pool_numbers_documents_in_the_order_they_are_added() {
        let parser = XmlRsParser::with_secure_defaults();
        let mut pool = DocumentPool::new();
        assert!(pool.is_empty());
        let first = pool.add(parser.parse("<first/>").unwrap());
        let second = pool.add(parser.parse("<second/>").unwrap());
        assert_eq!((first, second), (DocId::PRIMARY, DocId(1)));
        assert_eq!(pool.len(), 2);
        let element_name = |id| {
            let doc = pool.document(id).unwrap();
            doc.qualified_name(doc.document_element().unwrap())
        };
        assert_eq!(element_name(first), "first");
        assert_eq!(element_name(second), "second");
        assert!(pool.document(DocId(2)).is_none());
    }

    #[test]
    fn node_refs_order_by_document_then_by_node() {
        let mut refs = vec![
            NodeRef::new(DocId(1), NodeId(0)),
            NodeRef::primary(NodeId(5)),
            NodeRef::new(DocId(1), NodeId(2)),
            NodeRef::primary(NodeId(1)),
        ];
        refs.sort_unstable();
        assert_eq!(
            refs,
            [
                NodeRef::primary(NodeId(1)),
                NodeRef::primary(NodeId(5)),
                NodeRef::new(DocId(1), NodeId(0)),
                NodeRef::new(DocId(1), NodeId(2)),
            ]
        );
    }
}
