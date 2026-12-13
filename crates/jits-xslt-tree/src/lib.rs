//! Arena-allocated XML tree and parser trait boundary for `JITS-XSLT-Solution`.
//!
//! Core tree construction and XML parser integration are authored directly in Phase 2.

#![forbid(unsafe_code)]

use std::fmt;

/// Compact integer identifier for a node in an arena-allocated XML document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

/// Compact integer identifier for an interned XML name or namespace URI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Symbol(pub u32);

/// Errors returned while parsing XML into a `Document`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// Placeholder error until Phase 2 parser integration is implemented.
    NotImplemented,
    /// Input exceeded configured security limits.
    LimitExceeded(&'static str),
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "XML tree parsing is not yet implemented"),
            Self::LimitExceeded(msg) => write!(f, "tree limit exceeded: {msg}"),
        }
    }
}

impl std::error::Error for TreeError {}

/// Arena-backed XML document stub.
#[derive(Debug, Default)]
pub struct Document {
    node_count: usize,
}

impl Document {
    /// Returns the number of nodes currently stored in the arena.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.node_count
    }
}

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
    fn empty_document_starts_at_zero_nodes() {
        let doc = Document::default();
        assert_eq!(doc.node_count(), 0);
    }
}
