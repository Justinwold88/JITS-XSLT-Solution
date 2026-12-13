//! Memory-safe XPath 1.0 expression parser and evaluator for `JITS-XSLT-Solution`.
//!
//! Core XPath 1.0 parsing, axes, predicates, and core functions are authored directly in Phase 2.

#![forbid(unsafe_code)]

use std::fmt;

use jits_xslt_tree::NodeId;

/// XPath 1.0 four core value types.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    NodeSet(Vec<NodeId>),
    Boolean(bool),
    Number(f64),
    String(String),
}

/// Errors returned during XPath 1.0 compilation or evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XPathError {
    /// Placeholder error until Phase 2 XPath 1.0 implementation lands.
    NotImplemented,
}

impl fmt::Display for XPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "XPath 1.0 evaluation is not yet implemented"),
        }
    }
}

impl std::error::Error for XPathError {}

/// Compiled XPath 1.0 expression stub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledExpr {
    source: String,
}

impl CompiledExpr {
    /// Compiles an XPath 1.0 expression string.
    pub fn compile(expr: &str) -> Result<Self, XPathError> {
        let _ = expr;
        Err(XPathError::NotImplemented)
    }

    /// Returns the original expression source text.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_returns_not_implemented_in_phase_1() {
        assert_eq!(
            CompiledExpr::compile("/root/item"),
            Err(XPathError::NotImplemented)
        );
    }
}
