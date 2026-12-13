//! Source positions and the errors the lexer, the parser and the evaluator
//! report.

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

/// Why an expression could not be parsed or evaluated.
///
/// The parse errors, from [`XPathError::InputTooLong`] to
/// [`XPathError::TrailingTokens`], carry the [`Span`] of the text at fault,
/// except `InputTooLong` itself. A `found` field describes that text for
/// messages, for example `')'`, `string 'abc'`, `number 12` or
/// `end of expression`.
///
/// The evaluation errors, from [`XPathError::UndefinedVariable`] on, carry no
/// span, because the expression tree does not record positions. Names in them
/// are written the way the expression wrote them, such as `p:x`.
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
    /// A variable reference `$name` with no binding in the context.
    UndefinedVariable {
        /// The variable's name, without the `$`.
        name: String,
    },
    /// A call to a function that the context's function resolver does not
    /// know.
    UnknownFunction {
        /// The function's name.
        name: String,
    },
    /// A function called with too few or too many arguments.
    InvalidArity {
        /// The function's name.
        name: String,
        /// The fewest arguments it takes.
        min: usize,
        /// The most arguments it takes, or `None` for no upper limit.
        max: Option<usize>,
        /// How many it was given.
        found: usize,
    },
    /// A value of the wrong type, such as a number where a node-set is needed
    /// in `1 | a` or `'text'/a`. XPath 1.0 converts between strings, numbers
    /// and booleans freely, but never from them to node-sets.
    TypeError {
        /// What needed the value, such as `each operand of '|'`.
        context: String,
        /// The type it needs, such as `a node-set`.
        expected: &'static str,
        /// The type it got, such as `a number`.
        found: &'static str,
    },
    /// A name test, variable or function name uses a prefix that the
    /// context's namespace resolver does not know. The `xml` prefix is always
    /// known.
    UndeclaredNamespacePrefix {
        /// The prefix.
        prefix: String,
    },
    /// Evaluation went past one of the context's `EvalLimits`.
    EvalLimitExceeded {
        /// What was counted: `steps`, `nodes in one node-set` or
        /// `levels of nesting`.
        what: &'static str,
        /// The limit.
        max: u64,
    },
}

impl XPathError {
    /// Where in the expression the error is, or `None` for
    /// [`XPathError::InputTooLong`] and the evaluation errors.
    #[must_use]
    pub fn span(&self) -> Option<Span> {
        match self {
            Self::InputTooLong { .. }
            | Self::UndefinedVariable { .. }
            | Self::UnknownFunction { .. }
            | Self::InvalidArity { .. }
            | Self::TypeError { .. }
            | Self::UndeclaredNamespacePrefix { .. }
            | Self::EvalLimitExceeded { .. } => None,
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
            Self::UndefinedVariable { name } => write!(f, "variable ${name} is not defined"),
            Self::UnknownFunction { name } => write!(f, "unknown function {name}()"),
            Self::InvalidArity {
                name,
                min,
                max,
                found,
            } => write!(
                f,
                "function {name}() takes {}, found {found}",
                describe_arity(*min, *max)
            ),
            Self::TypeError {
                context,
                expected,
                found,
            } => write!(f, "{context} must be {expected}, found {found}"),
            Self::UndeclaredNamespacePrefix { prefix } => {
                write!(f, "namespace prefix '{prefix}' is not declared")
            }
            Self::EvalLimitExceeded { what, max } => {
                write!(f, "XPath evaluation exceeded the limit of {max} {what}")
            }
        }
    }
}

/// `no arguments`, `1 argument`, `2 or 3 arguments`, `at least 2 arguments`,
/// and so on.
fn describe_arity(min: usize, max: Option<usize>) -> String {
    let plural = |n: usize| if n == 1 { "argument" } else { "arguments" };
    match max {
        Some(0) => "no arguments".to_owned(),
        Some(max) if max == min => format!("{min} {}", plural(min)),
        Some(max) if min == 0 => format!("at most {max} {}", plural(max)),
        Some(max) if max == min + 1 => format!("{min} or {max} arguments"),
        Some(max) => format!("{min} to {max} arguments"),
        None => format!("at least {min} {}", plural(min)),
    }
}

impl std::error::Error for XPathError {}
