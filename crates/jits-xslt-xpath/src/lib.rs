//! Memory-safe XPath 1.0 expression parser for `JITS-XSLT-Solution`.
//!
//! [`parse`] turns an expression such as `book[@id = $id]/title` into an
//! [`Expr`] tree in two stages:
//!
//! 1. [`lexer`] splits the text into tokens. It applies the XPath 1.0 §3.7
//!    rules that decide whether `*`, `and`, `or`, `div` and `mod` are
//!    operators or names, and whether a name is an axis, a node type test, a
//!    function or a name test.
//! 2. The parser builds the tree by recursive descent, one function per
//!    precedence level, and expands every abbreviation (§2.5): `@x` becomes
//!    `attribute::x`, `//` becomes `/descendant-or-self::node()/`, and so on.
//!
//! [`XPathLimits`] bounds the input length and the nesting depth, so hostile
//! input gets an error instead of exhausting memory or the stack. Evaluation
//! comes in a later step.
//!
//! ```
//! use jits_xslt_xpath::parse;
//!
//! let expr = parse("//item[@id = '1']").unwrap();
//! assert_eq!(
//!     expr.to_string(),
//!     "/descendant-or-self::node()/child::item[(attribute::id = '1')]"
//! );
//! ```

#![forbid(unsafe_code)]

pub mod ast;
pub mod axes;
mod context;
mod error;
pub mod lexer;
mod parser;
mod value;

pub use ast::{Axis, BinaryOp, Expr, LocationPath, NodeTest, QName, Step};
pub use context::{
    Arity, Context, EvalLimits, ExpandedName, FunctionResolver, NamespaceResolver, Namespaces,
    NativeFn, NativeFunction, VariableResolver, Variables, XPathFunction,
};
pub use error::{Span, XPathError};
pub use parser::{parse, parse_with_limits};
pub use value::Value;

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

/// A parsed expression together with its source text.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledExpr {
    source: String,
    expr: Expr,
}

impl CompiledExpr {
    /// Parses an XPath 1.0 expression with [`XPathLimits::secure_defaults`].
    ///
    /// # Errors
    ///
    /// Returns the [`XPathError`] that [`parse`] returns.
    pub fn compile(source: &str) -> Result<Self, XPathError> {
        let expr = parse(source)?;
        Ok(Self {
            source: source.to_owned(),
            expr,
        })
    }

    /// Returns the original expression text.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Returns the parsed expression tree.
    #[must_use]
    pub fn expr(&self) -> &Expr {
        &self.expr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_keeps_the_source_and_the_tree() {
        let compiled = CompiledExpr::compile("/root/item").unwrap();
        assert_eq!(compiled.source(), "/root/item");
        assert_eq!(compiled.expr().to_string(), "/child::root/child::item");
    }

    #[test]
    fn compile_reports_syntax_errors() {
        assert!(matches!(
            CompiledExpr::compile("/root/"),
            Err(XPathError::UnexpectedToken { .. })
        ));
    }

    #[test]
    fn secure_defaults_match_the_plan() {
        let limits = XPathLimits::default();
        assert_eq!(limits.max_input_bytes, 65_536);
        assert_eq!(limits.max_depth, 128);
    }
}
