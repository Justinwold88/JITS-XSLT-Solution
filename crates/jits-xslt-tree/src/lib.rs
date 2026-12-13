//! Arena-allocated XML tree and parser trait boundary for `JITS-XSLT-Solution`.
//!
//! A [`Document`] is an immutable, flat `Vec` of [`NodeData`] records addressed
//! by [`NodeId`]s in pre-order, so comparing two `NodeId`s compares document
//! order (ADR-0001). Element, attribute, prefix, and namespace names are
//! interned as [`Symbol`]s (ADR-0003). Build documents with
//! [`DocumentBuilder`]; from Step 2.2, an [`XmlParser`] drives the builder.

#![forbid(unsafe_code)]

mod builder;
mod document;
mod interner;
mod node;

use std::fmt;

pub use builder::DocumentBuilder;
pub use document::{Ancestors, Children, Document};
pub use interner::{Interner, Symbol, XMLNS_NAMESPACE_URI, XML_NAMESPACE_URI};
pub use node::{NodeData, NodeId, NodeKind, NodeRange, QName};

/// Errors returned while building or parsing a [`Document`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// Placeholder error until Phase 2 parser integration is implemented.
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
