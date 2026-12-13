//! Memory-safe XPath 1.0 expression parser for `JITS-XSLT-Solution`.
//!
//! Update 2 of Step 2.3: source spans, error types, security limits, the
//! unabbreviated XPath 1.0 AST, and the §3.7 context-sensitive lexer.

#![forbid(unsafe_code)]

pub mod ast;
mod error;
pub mod lexer;

pub use ast::{Axis, BinaryOp, Expr, LocationPath, NodeTest, QName, Step};
pub use error::{Span, XPathError};

/// Bounds that keep parsing cheap on hostile input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XPathLimits {
    /// Longest expression accepted, in bytes. Checked before any scanning.
    pub max_input_bytes: usize,
    /// Deepest nesting accepted. Each parenthesis, predicate, function
    /// argument list and unary minus adds a level. So does each operator in a
    /// chain such as `a + b + c`, because the tree it builds is nested that
    /// deep. `or`, `and` and `|` build flat lists and add none.
    pub max_depth: usize,
}

impl XPathLimits {
    /// 64 KiB of input and 128 levels of nesting.
    #[must_use]
    pub const fn secure_defaults() -> Self {
        Self {
            max_input_bytes: 64 * 1024,
            max_depth: 128,
        }
    }
}

impl Default for XPathLimits {
    fn default() -> Self {
        Self::secure_defaults()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_defaults_match_the_plan() {
        let limits = XPathLimits::default();
        assert_eq!(limits.max_input_bytes, 65_536);
        assert_eq!(limits.max_depth, 128);
    }
}
