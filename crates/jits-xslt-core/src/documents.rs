//! The documents of one transformation (XSLT 1.0 §12.1, ADR-0006, ADR-0010).
//!
//! The source document is [`DocId::PRIMARY`]. `document()` adds more while an
//! XPath expression is being evaluated, and the evaluator only holds a shared
//! `&dyn DocumentStore` at that point. So the store grows through `&self`:
//! every extra document goes into a write-once [`OnceCell`] slot of a
//! fixed-length table. A slot never changes once it is filled, so a
//! `&Document` handed out earlier stays valid while later documents are
//! added. That keeps the crate free of `unsafe` code, and the length of the
//! table is also the limit on how many documents one transformation can load.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use jits_xslt_tree::{DocId, Document, DocumentStore, XmlParser, XmlRsParser};

use crate::XsltError;

/// The most documents one transformation can hold, the source document
/// included. Each one is parsed under the parser's secure limits, so this
/// bounds the memory that `document()` calls in a loop can take.
pub(crate) const MAX_DOCUMENTS: usize = 1024;

/// Parses XML text under the secure parser limits. A leading byte order mark
/// (U+FEFF) is not part of the document (XML 1.0 §4.3.3, Appendix F), so it
/// is dropped first: `fs::read_to_string` keeps it.
pub(crate) fn parse_xml_text(text: &str) -> Result<Document, XsltError> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    XmlRsParser::with_secure_defaults()
        .parse(text)
        .map_err(XsltError::Tree)
}

/// What a document was loaded as, so that asking for it again returns the
/// same [`DocId`] (and therefore the same nodes, which `generate-id()`,
/// `|` and `=` rely on).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum DocumentKey {
    /// A resolved URI, without its fragment.
    Uri(String),
    /// A stylesheet module that has no URI, by its index in
    /// `Stylesheet::modules`.
    Module(usize),
}

#[derive(Debug)]
struct Entry {
    document: Arc<Document>,
    base_uri: Option<String>,
}

/// The source document plus every document `document()` has loaded.
#[derive(Debug)]
pub(crate) struct TransformDocuments {
    primary: Entry,
    /// Slots for `DocId(1)` onwards. Allocated on the first `document()`
    /// load, so a transformation that loads nothing pays nothing.
    extra: OnceCell<Box<[OnceCell<Entry>]>>,
    /// How many documents the store holds, the primary one included.
    len: Cell<usize>,
    keys: RefCell<HashMap<DocumentKey, DocId>>,
}

impl TransformDocuments {
    /// A store that holds only the source document, with its base URI.
    pub(crate) fn new(source: Document, base_uri: Option<&str>) -> Self {
        let mut keys = HashMap::new();
        if let Some(uri) = base_uri {
            keys.insert(DocumentKey::Uri(uri.to_owned()), DocId::PRIMARY);
        }
        Self {
            primary: Entry {
                document: Arc::new(source),
                base_uri: base_uri.map(str::to_owned),
            },
            extra: OnceCell::new(),
            len: Cell::new(1),
            keys: RefCell::new(keys),
        }
    }

    fn entry(&self, id: DocId) -> Option<&Entry> {
        match id.index() {
            0 => Some(&self.primary),
            index => self.extra.get()?.get(index - 1)?.get(),
        }
    }

    /// The base URI of document `id`: the source's from `TransformOptions`,
    /// or the URI a loaded document came from.
    pub(crate) fn base_uri(&self, id: DocId) -> Option<&str> {
        self.entry(id)?.base_uri.as_deref()
    }

    /// The document already stored under `key`, if any.
    pub(crate) fn find(&self, key: &DocumentKey) -> Option<DocId> {
        self.keys.borrow().get(key).copied()
    }

    /// Stores `document` under `key` and returns its new id.
    pub(crate) fn add(
        &self,
        key: DocumentKey,
        document: Arc<Document>,
        base_uri: Option<String>,
    ) -> Result<DocId, XsltError> {
        let index = self.len.get();
        if index >= MAX_DOCUMENTS {
            return Err(XsltError::Runtime(format!(
                "document() cannot load more than {MAX_DOCUMENTS} documents in one transformation"
            )));
        }
        let slots = self.extra.get_or_init(|| {
            (1..MAX_DOCUMENTS)
                .map(|_| OnceCell::new())
                .collect::<Vec<_>>()
                .into_boxed_slice()
        });
        let entry = Entry { document, base_uri };
        if slots[index - 1].set(entry).is_err() {
            // `len` only grows, so the slot at `len` has never been filled.
            return Err(XsltError::Runtime(
                "document store slot was already filled".to_owned(),
            ));
        }
        self.len.set(index + 1);
        // `index` < MAX_DOCUMENTS, which fits in a u32.
        let id = DocId(index as u32);
        self.keys.borrow_mut().insert(key, id);
        Ok(id)
    }
}

impl DocumentStore for TransformDocuments {
    fn document(&self, id: DocId) -> Option<&Document> {
        self.entry(id).map(|entry| &*entry.document)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jits_xslt_tree::{DocId, DocumentStore, NodeId};

    use super::{parse_xml_text, DocumentKey, TransformDocuments, MAX_DOCUMENTS};
    use crate::XsltError;

    fn element_name(store: &TransformDocuments, id: DocId) -> String {
        let document = store.document(id).expect("document is stored");
        document.qualified_name(document.document_element().expect("has an element"))
    }

    #[test]
    fn documents_added_through_a_shared_reference_keep_earlier_borrows_valid() {
        let store = TransformDocuments::new(parse_xml_text("<source/>").unwrap(), Some("s.xml"));
        let source = store.document(DocId::PRIMARY).unwrap();
        let first = store
            .add(
                DocumentKey::Uri("a.xml".to_owned()),
                Arc::new(parse_xml_text("<a/>").unwrap()),
                Some("a.xml".to_owned()),
            )
            .unwrap();
        let a = store.document(first).unwrap();
        let second = store
            .add(
                DocumentKey::Module(0),
                Arc::new(parse_xml_text("<b/>").unwrap()),
                None,
            )
            .unwrap();
        // Both earlier borrows are still usable after later additions.
        assert_eq!(source.kind(NodeId::ROOT), a.kind(NodeId::ROOT));
        assert_eq!((first, second), (DocId(1), DocId(2)));
        assert_eq!(element_name(&store, DocId::PRIMARY), "source");
        assert_eq!(element_name(&store, first), "a");
        assert_eq!(element_name(&store, second), "b");
        assert!(store.document(DocId(3)).is_none());
        assert_eq!(
            store.find(&DocumentKey::Uri("s.xml".to_owned())),
            Some(DocId::PRIMARY)
        );
        assert_eq!(
            store.find(&DocumentKey::Uri("a.xml".to_owned())),
            Some(first)
        );
        assert_eq!(store.find(&DocumentKey::Module(0)), Some(second));
        assert_eq!(store.base_uri(first), Some("a.xml"));
        assert_eq!(store.base_uri(second), None);
    }

    #[test]
    fn the_store_refuses_documents_past_its_limit() {
        let store = TransformDocuments::new(parse_xml_text("<s/>").unwrap(), None);
        let shared = Arc::new(parse_xml_text("<d/>").unwrap());
        for index in 1..MAX_DOCUMENTS {
            store
                .add(DocumentKey::Module(index), Arc::clone(&shared), None)
                .unwrap();
        }
        assert!(matches!(
            store.add(DocumentKey::Module(0), shared, None),
            Err(XsltError::Runtime(message)) if message.contains("1024")
        ));
    }

    #[test]
    fn a_leading_byte_order_mark_is_not_part_of_the_document() {
        let document = parse_xml_text("\u{FEFF}<doc>x</doc>").unwrap();
        assert_eq!(document.string_value(NodeId::ROOT), "x");
    }
}
