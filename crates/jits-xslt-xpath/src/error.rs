//! Source positions and the errors the lexer and parser report.

use std::fmt;

/// A byte range `start..end` in the expression text.
///
/// Offsets count bytes, not characters, so `&source[span.start..span.end]` is
/// always the text of the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// Offset of the first byte.
    pub start: usize,
    /// Offset just past the last byte.
    pub end: usize,
}

impl Span {
    /// Creates the span `start..end`.
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// Why an expression could not be parsed.
///
/// Every variant except [`XPathError::InputTooLong`] carries the [`Span`] of the
/// text at fault. A `found` field describes that text for messages, for
/// example `')'`, `string 'abc'`, `number 12` or `end of expression`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XPathError {
    /// The expression is longer than `XPathLimits::max_input_bytes`. Nothing
    /// was scanned.
    InputTooLong {
        /// Length of the expression, in bytes.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// The expression nests deeper than `XPathLimits::max_depth`.
    DepthLimitExceeded {
        /// The token that opened the level that was one too many.
        span: Span,
        /// The limit.
        max: usize,
    },
    /// A character that cannot start any XPath token, such as `#` or a lone `!`.
    UnexpectedChar {
        /// Where the character is.
        span: Span,
        /// The character.
        found: char,
    },
    /// A string literal with no closing quote.
    UnterminatedString {
        /// From the opening quote to the end of the expression.
        span: Span,
    },
    /// A token, or the end of the expression, where the grammar needs
    /// something else.
    UnexpectedToken {
        /// Where the token is (an empty span at the end for end of expression).
        span: Span,
        /// What was there.
        found: String,
        /// What the grammar needed.
        expected: &'static str,
    },
    /// A name followed by `::` that is not one of the 13 XPath axes.
    UnknownAxis {
        /// Where the name is.
        span: Span,
        /// The name.
        name: String,
    },
    /// After an axis, something that is not a name test or a node type test,
    /// or a node type test with a wrong argument, such as `text('x')`.
    InvalidNodeTest {
        /// Where the offending token is.
        span: Span,
        /// What was there.
        found: String,
        /// What the grammar needed.
        expected: &'static str,
    },
    /// More tokens after a complete expression, as in `1 2`.
    TrailingTokens {
        /// Where the first extra token is.
        span: Span,
        /// What it is.
        found: String,
    },
}

impl XPathError {
    /// Where in the expression the error is, or `None` for
    /// [`XPathError::InputTooLong`].
    #[must_use]
    pub fn span(&self) -> Option<Span> {
        match self {
            Self::InputTooLong { .. } => None,
            Self::DepthLimitExceeded { span, .. }
            | Self::UnexpectedChar { span, .. }
            | Self::UnterminatedString { span }
            | Self::UnexpectedToken { span, .. }
            | Self::UnknownAxis { span, .. }
            | Self::InvalidNodeTest { span, .. }
            | Self::TrailingTokens { span, .. } => Some(*span),
        }
    }
}

impl fmt::Display for XPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLong { len, max } => write!(
                f,
                "XPath expression is {len} bytes long, more than the limit of {max} bytes"
            ),
            Self::DepthLimitExceeded { span, max } => write!(
                f,
                "XPath expression nests more than {max} levels deep at byte {}",
                span.start
            ),
            Self::UnexpectedChar { span, found } => {
                write!(f, "unexpected character {found:?} at byte {}", span.start)
            }
            Self::UnterminatedString { span } => write!(
                f,
                "string literal starting at byte {} has no closing quote",
                span.start
            ),
            Self::UnexpectedToken {
                span,
                found,
                expected,
            } => write!(
                f,
                "expected {expected} at byte {}, found {found}",
                span.start
            ),
            Self::UnknownAxis { span, name } => {
                write!(f, "unknown axis '{name}' at byte {}", span.start)
            }
            Self::InvalidNodeTest {
                span,
                found,
                expected,
            } => write!(
                f,
                "invalid node test at byte {}: expected {expected}, found {found}",
                span.start
            ),
            Self::TrailingTokens { span, found } => write!(
                f,
                "unexpected {found} at byte {} after a complete expression",
                span.start
            ),
        }
    }
}

impl std::error::Error for XPathError {}
