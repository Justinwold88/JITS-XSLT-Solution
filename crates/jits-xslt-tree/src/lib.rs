//! Arena-allocated XML tree and parser trait boundary for `JITS-XSLT-Solution`.
//!
//! A [`Document`] is an immutable, flat `Vec` of [`NodeData`] records addressed
//! by [`NodeId`]s in pre-order, so comparing two `NodeId`s compares document
//! order (ADR-0001). Element, attribute, prefix, and namespace names are
//! interned as [`Symbol`]s (ADR-0003). Build documents with
//! [`DocumentBuilder`], or parse XML with [`XmlRsParser`], which drives the
//! builder from the `xml` crate (ADR-0002) under [`ParserLimits`] (ADR-0004).
//!
//! When an XSLT transformation reads more than one document, a [`NodeRef`]
//! names a node by its [`DocId`] and [`NodeId`], and a [`DocumentStore`] such
//! as a [`DocumentPool`] finds the document behind each [`DocId`].

#![forbid(unsafe_code)]

mod builder;
mod document;
pub mod dtd;
mod interner;
mod node;
pub mod parser;
mod store;

use std::fmt;

pub use builder::DocumentBuilder;
pub use document::{Ancestors, Children, Document};
pub use dtd::{AttributeDecl, AttributeDefault, AttributeType, Dtd, UnparsedEntity};
pub use interner::{Interner, Symbol, XMLNS_NAMESPACE_URI, XML_NAMESPACE_URI};
pub use node::{NodeData, NodeId, NodeKind, NodeRange, QName};
pub use parser::{ParserLimits, XmlRsParser, MAX_ENTITY_EXPANSION_DEPTH};
pub use store::{DocId, DocumentPool, DocumentStore, NodeRef};

/// Errors returned while building or parsing a [`Document`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// The parser is a stub. No parser in this crate returns it any more;
    /// it remains for placeholder parsers in tests and fuzz harnesses.
    NotImplemented,
    /// Input exceeded configured security limits.
    LimitExceeded(&'static str),
    /// An element or attribute used a prefix with no namespace declaration in scope.
    UndeclaredPrefix(String),
    /// Two attributes on one element share an expanded name.
    DuplicateAttribute(String),
    /// A namespace declaration broke a Namespaces in XML 1.0 rule.
    InvalidNamespaceDeclaration(String),
    /// A name was not a valid lexical QName.
    InvalidName(String),
    /// Builder events arrived in an impossible order (for example an
    /// unmatched end tag).
    MalformedTree(&'static str),
    /// The input is not well-formed XML.
    ParseError {
        /// 1-based line of the error.
        line: u64,
        /// 1-based column of the error.
        col: u64,
        /// What the parser found wrong.
        message: String,
    },
    /// The DTD declares an external parsed entity (`<!ENTITY x SYSTEM "...">`).
    /// These are never loaded (XXE protection), so the document is rejected
    /// rather than silently parsed with the entity's text missing.
    ExternalEntityForbidden(String),
    /// The DOCTYPE names an external DTD subset (`SYSTEM` or `PUBLIC`). It is
    /// never fetched, and the document is rejected (ADR-0002). Holds the
    /// system identifier.
    ExternalDtdForbidden(String),
    /// The DTD uses a feature this crate does not support, such as parameter
    /// entities, or is malformed.
    UnsupportedDtd(String),
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "XML tree parsing is not yet implemented"),
            Self::LimitExceeded(msg) => write!(f, "tree limit exceeded: {msg}"),
            Self::UndeclaredPrefix(name) => write!(f, "undeclared namespace prefix in '{name}'"),
            Self::DuplicateAttribute(name) => write!(f, "duplicate attribute '{name}'"),
            Self::InvalidNamespaceDeclaration(msg) => {
                write!(f, "invalid namespace declaration {msg}")
            }
            Self::InvalidName(name) => write!(f, "invalid XML name '{name}'"),
            Self::MalformedTree(msg) => write!(f, "malformed tree: {msg}"),
            Self::ParseError { line, col, message } => {
                write!(f, "XML parse error at {line}:{col}: {message}")
            }
            Self::ExternalEntityForbidden(name) => {
                write!(f, "external entity '{name}' is forbidden")
            }
            Self::ExternalDtdForbidden(system_id) => {
                write!(f, "external DTD '{system_id}' is forbidden")
            }
            Self::UnsupportedDtd(msg) => write!(f, "unsupported DTD: {msg}"),
        }
    }
}

impl std::error::Error for TreeError {}

/// Trait abstracting the underlying Rust XML parser backend (see ADR-0002).
pub trait XmlParser {
    /// Parses a UTF-8 XML string into an arena-backed [`Document`].
    fn parse(&self, xml: &str) -> Result<Document, TreeError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_id_preserves_document_order() {
        assert!(NodeId(0) < NodeId(1));
        assert!(NodeId(1) < NodeId(42));
    }

    #[test]
    fn empty_document_holds_only_the_root() {
        let doc = Document::default();
        assert_eq!(doc.node_count(), 1);
        assert_eq!(doc.kind(doc.root()), NodeKind::Root);
        assert_eq!(doc.first_child(doc.root()), None);
        assert_eq!(doc.string_value(doc.root()), "");
    }
}
