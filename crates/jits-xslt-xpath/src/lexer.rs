//! The XPath 1.0 tokenizer (W3C XPath 1.0 §3.7, "Lexical Structure").
//!
//! XPath keywords are not reserved. Whether `*`, `and`, `or`, `div` and `mod`
//! are operators or names depends on the token before them, and whether a name
//! is an axis, a node type test, a function or a name test depends on what
//! comes after it. The lexer settles both, so the parser never looks back.

use crate::ast::{Axis, NodeTest, QName};
use crate::error::{Span, XPathError};
use crate::XPathLimits;

/// A token and where it is in the expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    /// What the token is.
    pub kind: TokenKind,
    /// Where it is.
    pub span: Span,
}

/// The four node type tests (§3.7 `NodeType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeType {
    /// `comment`
    Comment,
    /// `text`
    Text,
    /// `processing-instruction`
    ProcessingInstruction,
    /// `node`
    Node,
}

/// The kinds of XPath 1.0 token (§3.7 `ExprToken`).
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `.`
    Dot,
    /// `..`
    DotDot,
    /// `@`
    At,
    /// `,`
    Comma,
    /// `::`
    DoubleColon,
    /// `/`
    Slash,
    /// `//`
    DoubleSlash,
    /// `|`
    Pipe,
    /// `+`
    Plus,
    /// `-`, for both subtraction and unary minus.
    Minus,
    /// `=`
    Equal,
    /// `!=`
    NotEqual,
    /// `<`
    Less,
    /// `<=`
    LessEqual,
    /// `>`
    Greater,
    /// `>=`
    GreaterEqual,
    /// `and` as an operator.
    And,
    /// `or` as an operator.
    Or,
    /// `mod` as an operator.
    Mod,
    /// `div` as an operator.
    Div,
    /// `*` as the multiplication operator.
    Multiply,
    /// `*`, `prefix:*` or a QName used as a name test: always
    /// [`NodeTest::Wildcard`], [`NodeTest::NamespaceWildcard`] or
    /// [`NodeTest::Name`].
    NameTest(NodeTest),
    /// `comment`, `text`, `processing-instruction` or `node`, followed by `(`.
    NodeType(NodeType),
    /// Any other name followed by `(`.
    FunctionName(QName),
    /// A name followed by `::`.
    AxisName(Axis),
    /// A quoted string, without its quotes.
    Literal(String),
    /// A number such as `12`, `12.5`, `.5` or `5.`.
    Number(f64),
    /// `$` followed by a QName.
    Variable(QName),
}

impl TokenKind {
    /// Whether this token is an `Operator` in the sense of §3.7.
    #[must_use]
    pub fn is_operator(&self) -> bool {
        matches!(
            self,
            Self::And
                | Self::Or
                | Self::Mod
                | Self::Div
                | Self::Multiply
                | Self::Slash
                | Self::DoubleSlash
                | Self::Pipe
                | Self::Plus
                | Self::Minus
                | Self::Equal
                | Self::NotEqual
                | Self::Less
                | Self::LessEqual
                | Self::Greater
                | Self::GreaterEqual
        )
    }
}

/// Splits an expression into tokens.
///
/// # Errors
///
/// [`XPathError::InputTooLong`] before any scanning when `input` is longer than
/// `limits.max_input_bytes`. Otherwise the first `UnexpectedChar`,
/// `UnterminatedString`, `UnknownAxis`, or `UnexpectedToken` (for a `$` without
/// a name).
pub fn tokenize(input: &str, limits: &XPathLimits) -> Result<Vec<Token>, XPathError> {
    if input.len() > limits.max_input_bytes {
        return Err(XPathError::InputTooLong {
            len: input.len(),
            max: limits.max_input_bytes,
        });
    }
    let mut lexer = Lexer {
        src: input,
        pos: 0,
        tokens: Vec::new(),
    };
    while let Some(token) = lexer.next_token()? {
        lexer.tokens.push(token);
    }
    Ok(lexer.tokens)
}

/// §3.7: "If there is a preceding token and the preceding token is not one of
/// `@`, `::`, `(`, `[`, `,` or an Operator, then a `*` must be recognized as a
/// MultiplyOperator and an NCName must be recognized as an OperatorName."
fn expects_operator(prev: Option<&TokenKind>) -> bool {
    match prev {
        None => false,
        Some(kind) => {
            !(kind.is_operator()
                || matches!(
                    kind,
                    TokenKind::At
                        | TokenKind::DoubleColon
                        | TokenKind::LParen
                        | TokenKind::LBracket
                        | TokenKind::Comma
                ))
        }
    }
}

struct Lexer<'a> {
    src: &'a str,
    /// Byte offset of the next unread character.
    pos: usize,
    /// Tokens so far. The last one drives the §3.7 rule.
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    /// Scans the next token, or returns `None` at the end of the input.
    fn next_token(&mut self) -> Result<Option<Token>, XPathError> {
        self.skip_whitespace();
        let start = self.pos;
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        let kind = match c {
            '\'' | '"' => self.scan_literal(c)?,
            '0'..='9' => self.scan_number(),
            '.' if self.peek_at(1).is_some_and(|d| d.is_ascii_digit()) => self.scan_number(),
            '$' => self.scan_variable()?,
            c if is_name_start_char(c) => self.scan_name()?,
            c => self.scan_symbol(c)?,
        };
        Ok(Some(Token {
            kind,
            span: Span::new(start, self.pos),
        }))
    }

    /// Punctuation and operators: one or two ASCII characters.
    fn scan_symbol(&mut self, c: char) -> Result<TokenKind, XPathError> {
        let (kind, len) = match (c, self.peek_at(1)) {
            ('/', Some('/')) => (TokenKind::DoubleSlash, 2),
            ('.', Some('.')) => (TokenKind::DotDot, 2),
            (':', Some(':')) => (TokenKind::DoubleColon, 2),
            ('!', Some('=')) => (TokenKind::NotEqual, 2),
            ('<', Some('=')) => (TokenKind::LessEqual, 2),
            ('>', Some('=')) => (TokenKind::GreaterEqual, 2),
            ('(', _) => (TokenKind::LParen, 1),
            (')', _) => (TokenKind::RParen, 1),
            ('[', _) => (TokenKind::LBracket, 1),
            (']', _) => (TokenKind::RBracket, 1),
            ('.', _) => (TokenKind::Dot, 1),
            ('@', _) => (TokenKind::At, 1),
            (',', _) => (TokenKind::Comma, 1),
            ('/', _) => (TokenKind::Slash, 1),
            ('|', _) => (TokenKind::Pipe, 1),
            ('+', _) => (TokenKind::Plus, 1),
            ('-', _) => (TokenKind::Minus, 1),
            ('=', _) => (TokenKind::Equal, 1),
            ('<', _) => (TokenKind::Less, 1),
            ('>', _) => (TokenKind::Greater, 1),
            ('*', _) if self.expects_operator() => (TokenKind::Multiply, 1),
            ('*', _) => (TokenKind::NameTest(NodeTest::Wildcard), 1),
            _ => {
                return Err(XPathError::UnexpectedChar {
                    span: Span::new(self.pos, self.pos + c.len_utf8()),
                    found: c,
                })
            }
        };
        self.pos += len;
        Ok(kind)
    }

    /// `'...'` or `"..."`. XPath 1.0 has no escapes: a literal ends at the next
    /// quote of the same kind, and the other kind may appear inside it.
    fn scan_literal(&mut self, quote: char) -> Result<TokenKind, XPathError> {
        let start = self.pos;
        let body = start + 1;
        match self.src[body..].find(quote) {
            Some(len) => {
                self.pos = body + len + 1;
                Ok(TokenKind::Literal(self.src[body..body + len].to_owned()))
            }
            None => Err(XPathError::UnterminatedString {
                span: Span::new(start, self.src.len()),
            }),
        }
    }

    /// `Digits ('.' Digits?)? | '.' Digits`. There is no sign (`-` is an
    /// operator) and no exponent (`1e5` is the number 1 followed by the name
    /// `e5`).
    fn scan_number(&mut self) -> TokenKind {
        let start = self.pos;
        self.skip_digits();
        if self.peek() == Some('.') {
            self.pos += 1;
            self.skip_digits();
        }
        // Digits with at most one dot always parse. Very long numbers round to
        // the nearest double, and enormous ones become infinity.
        let value = self.src[start..self.pos].parse().unwrap_or(f64::NAN);
        TokenKind::Number(value)
    }

    /// `$` followed directly by a QName, with no space in between.
    fn scan_variable(&mut self) -> Result<TokenKind, XPathError> {
        self.pos += 1;
        match self.peek() {
            Some(c) if is_name_start_char(c) => {
                let first = self.scan_ncname();
                Ok(TokenKind::Variable(self.finish_qname(first)))
            }
            next => Err(XPathError::UnexpectedToken {
                span: Span::new(self.pos, self.pos + next.map_or(0, char::len_utf8)),
                found: next.map_or_else(|| "end of expression".to_owned(), |c| format!("{c:?}")),
                expected: "a variable name directly after '$'",
            }),
        }
    }

    /// An NCName, and then whatever §3.7 makes of it.
    fn scan_name(&mut self) -> Result<TokenKind, XPathError> {
        let start = self.pos;
        let first = self.scan_ncname();
        if self.expects_operator() {
            if let Some(operator) = operator_name(first) {
                return Ok(operator);
            }
        }
        if self.peek() == Some(':') && self.peek_at(1) == Some('*') {
            self.pos += 2;
            return Ok(TokenKind::NameTest(NodeTest::NamespaceWildcard(
                first.to_owned(),
            )));
        }
        let name = self.finish_qname(first);
        // Look past whitespace: `child :: x` and `text ()` are allowed.
        let after = self.src[self.pos..].trim_start_matches(is_xpath_whitespace);
        if after.starts_with("::") && name.prefix.is_none() {
            return Axis::from_name(&name.local).map(TokenKind::AxisName).ok_or(
                XPathError::UnknownAxis {
                    span: Span::new(start, self.pos),
                    name: name.local,
                },
            );
        }
        if after.starts_with('(') {
            if let Some(node_type) = node_type(&name) {
                return Ok(TokenKind::NodeType(node_type));
            }
            return Ok(TokenKind::FunctionName(name));
        }
        Ok(TokenKind::NameTest(NodeTest::Name(name)))
    }

    /// Consumes an NCName. The next character must be a name start character.
    fn scan_ncname(&mut self) -> &'a str {
        let start = self.pos;
        let rest = &self.src[start..];
        let len = rest
            .char_indices()
            .skip(1)
            .find(|&(_, c)| !is_name_char(c))
            .map_or(rest.len(), |(i, _)| i);
        self.pos += len;
        &self.src[start..self.pos]
    }

    /// After an NCName: a `:` directly followed by another NCName makes a
    /// QName. `a::b` is not one; that `::` belongs to an axis.
    fn finish_qname(&mut self, first: &str) -> QName {
        if self.peek() == Some(':') && self.peek_at(1).is_some_and(is_name_start_char) {
            self.pos += 1;
            let local = self.scan_ncname();
            return QName::prefixed(first, local);
        }
        QName::unprefixed(first)
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(n)
    }

    fn skip_whitespace(&mut self) {
        let rest = &self.src[self.pos..];
        self.pos += rest.len() - rest.trim_start_matches(is_xpath_whitespace).len();
    }

    fn skip_digits(&mut self) {
        let rest = &self.src[self.pos..];
        self.pos += rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    }

    fn expects_operator(&self) -> bool {
        expects_operator(self.tokens.last().map(|token| &token.kind))
    }
}

/// `and`, `or`, `mod` and `div`, when §3.7 says an operator comes next.
fn operator_name(name: &str) -> Option<TokenKind> {
    match name {
        "and" => Some(TokenKind::And),
        "or" => Some(TokenKind::Or),
        "mod" => Some(TokenKind::Mod),
        "div" => Some(TokenKind::Div),
        _ => None,
    }
}

/// The node type tests. A prefixed name such as `my:text` is never one.
fn node_type(name: &QName) -> Option<NodeType> {
    if name.prefix.is_some() {
        return None;
    }
    match name.local.as_str() {
        "comment" => Some(NodeType::Comment),
        "text" => Some(NodeType::Text),
        "processing-instruction" => Some(NodeType::ProcessingInstruction),
        "node" => Some(NodeType::Node),
        _ => None,
    }
}

/// XPath `ExprWhitespace` is XML's `S`: exactly these four characters.
fn is_xpath_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// XML 1.0 (Fifth Edition) `NameStartChar`, without `:` because an NCName
/// cannot contain one.
fn is_name_start_char(c: char) -> bool {
    matches!(
        c,
        'A'..='Z'
            | '_'
            | 'a'..='z'
            | '\u{C0}'..='\u{D6}'
            | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}'
            | '\u{370}'..='\u{37D}'
            | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}'
            | '\u{2070}'..='\u{218F}'
            | '\u{2C00}'..='\u{2FEF}'
            | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}'
            | '\u{FDF0}'..='\u{FFFD}'
            | '\u{10000}'..='\u{EFFFF}'
    )
}

/// XML 1.0 (Fifth Edition) `NameChar`, without `:`. It includes `-` and `.`,
/// so `a-b` and `a.b` are single names.
fn is_name_char(c: char) -> bool {
    is_name_start_char(c)
        || matches!(
            c,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(input: &str) -> Vec<TokenKind> {
        tokenize(input, &XPathLimits::secure_defaults())
            .unwrap_or_else(|err| panic!("{input:?}: {err}"))
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    fn name(local: &str) -> TokenKind {
        TokenKind::NameTest(NodeTest::Name(QName::unprefixed(local)))
    }

    const STAR: TokenKind = TokenKind::NameTest(NodeTest::Wildcard);

    #[test]
    fn keywords_are_names_unless_an_operator_is_expected() {
        assert_eq!(
            kinds("div/and/or/mod"),
            [
                name("div"),
                TokenKind::Slash,
                name("and"),
                TokenKind::Slash,
                name("or"),
                TokenKind::Slash,
                name("mod"),
            ]
        );
        assert_eq!(
            kinds("div div div"),
            [name("div"), TokenKind::Div, name("div")]
        );
        assert_eq!(
            kinds("1 div(2)"),
            [
                TokenKind::Number(1.0),
                TokenKind::Div,
                TokenKind::LParen,
                TokenKind::Number(2.0),
                TokenKind::RParen,
            ]
        );
    }

    #[test]
    fn star_is_multiply_only_after_an_operand() {
        assert_eq!(kinds("a * b"), [name("a"), TokenKind::Multiply, name("b")]);
        assert_eq!(kinds("*/*"), [STAR, TokenKind::Slash, STAR]);
        assert_eq!(kinds("* * *"), [STAR, TokenKind::Multiply, STAR]);
        assert_eq!(kinds("(*)"), [TokenKind::LParen, STAR, TokenKind::RParen]);
        assert_eq!(kinds("@*"), [TokenKind::At, STAR]);
        assert_eq!(
            kinds("f(*, *)"),
            [
                TokenKind::FunctionName(QName::unprefixed("f")),
                TokenKind::LParen,
                STAR,
                TokenKind::Comma,
                STAR,
                TokenKind::RParen,
            ]
        );
        assert_eq!(
            kinds("child::*"),
            [
                TokenKind::AxisName(Axis::Child),
                TokenKind::DoubleColon,
                STAR
            ]
        );
        assert_eq!(
            kinds(".*2"),
            [TokenKind::Dot, TokenKind::Multiply, TokenKind::Number(2.0)]
        );
    }

    #[test]
    fn hyphens_and_dots_belong_to_names() {
        assert_eq!(kinds("a-b"), [name("a-b")]);
        assert_eq!(kinds("a - b"), [name("a"), TokenKind::Minus, name("b")]);
        assert_eq!(kinds("a -b"), [name("a"), TokenKind::Minus, name("b")]);
        assert_eq!(kinds("a.b"), [name("a.b")]);
        assert_eq!(
            kinds("$a-1"),
            [TokenKind::Variable(QName::unprefixed("a-1"))]
        );
        assert_eq!(
            kinds("5-3"),
            [
                TokenKind::Number(5.0),
                TokenKind::Minus,
                TokenKind::Number(3.0)
            ]
        );
    }

    #[test]
    fn numbers_take_every_xpath_form() {
        assert_eq!(
            kinds(".5 + 5."),
            [
                TokenKind::Number(0.5),
                TokenKind::Plus,
                TokenKind::Number(5.0)
            ]
        );
        assert_eq!(
            kinds("123 12.34"),
            [TokenKind::Number(123.0), TokenKind::Number(12.34)]
        );
        // No exponents: `1e5` is the number 1 and the name `e5`.
        assert_eq!(kinds("1e5"), [TokenKind::Number(1.0), name("e5")]);
        assert_eq!(
            kinds("1..2"),
            [TokenKind::Number(1.0), TokenKind::Number(0.2)]
        );
        let huge = format!("1{}", "0".repeat(400));
        assert_eq!(kinds(&huge), [TokenKind::Number(f64::INFINITY)]);
    }

    #[test]
    fn names_followed_by_paren_or_double_colon() {
        assert_eq!(
            kinds("processing-instruction('xml-stylesheet')"),
            [
                TokenKind::NodeType(NodeType::ProcessingInstruction),
                TokenKind::LParen,
                TokenKind::Literal("xml-stylesheet".to_owned()),
                TokenKind::RParen,
            ]
        );
        assert_eq!(
            kinds("node()"),
            [
                TokenKind::NodeType(NodeType::Node),
                TokenKind::LParen,
                TokenKind::RParen
            ]
        );
        assert_eq!(
            kinds("text ()"),
            [
                TokenKind::NodeType(NodeType::Text),
                TokenKind::LParen,
                TokenKind::RParen
            ]
        );
        assert_eq!(kinds("text"), [name("text")]);
        assert_eq!(
            kinds("my:text()")[0],
            TokenKind::FunctionName(QName::prefixed("my", "text"))
        );
        assert_eq!(
            kinds("child :: x"),
            [
                TokenKind::AxisName(Axis::Child),
                TokenKind::DoubleColon,
                name("x")
            ]
        );
        assert_eq!(kinds("child"), [name("child")]);
    }

    #[test]
    fn qualified_names_and_namespace_wildcards() {
        assert_eq!(
            kinds("ns:a"),
            [TokenKind::NameTest(NodeTest::Name(QName::prefixed(
                "ns", "a"
            )))]
        );
        assert_eq!(
            kinds("ns:*"),
            [TokenKind::NameTest(NodeTest::NamespaceWildcard(
                "ns".to_owned()
            ))]
        );
        assert_eq!(
            kinds("$ns:v"),
            [TokenKind::Variable(QName::prefixed("ns", "v"))]
        );
    }

    #[test]
    fn literals_use_either_quote_and_have_no_escapes() {
        assert_eq!(
            kinds(r#"'say "hi"' "it's""#),
            [
                TokenKind::Literal("say \"hi\"".to_owned()),
                TokenKind::Literal("it's".to_owned()),
            ]
        );
        assert_eq!(kinds("''"), [TokenKind::Literal(String::new())]);
    }

    #[test]
    fn spans_are_byte_offsets() {
        let tokens = tokenize("é = 'ü'", &XPathLimits::secure_defaults()).unwrap();
        let spans: Vec<Span> = tokens.iter().map(|token| token.span).collect();
        assert_eq!(spans, [Span::new(0, 2), Span::new(3, 4), Span::new(5, 9)]);
    }

    #[test]
    fn lexical_errors() {
        let limits = XPathLimits::secure_defaults();
        let lex = |input: &str| tokenize(input, &limits).unwrap_err();
        assert_eq!(
            lex("#"),
            XPathError::UnexpectedChar {
                span: Span::new(0, 1),
                found: '#'
            }
        );
        assert!(matches!(
            lex("a ! b"),
            XPathError::UnexpectedChar { found: '!', .. }
        ));
        assert!(matches!(
            lex("a:"),
            XPathError::UnexpectedChar { found: ':', .. }
        ));
        assert!(matches!(
            lex("a\u{A0}b"),
            XPathError::UnexpectedChar {
                found: '\u{A0}',
                ..
            }
        ));
        assert_eq!(
            lex("'abc"),
            XPathError::UnterminatedString {
                span: Span::new(0, 4)
            }
        );
        assert_eq!(
            lex("foo::bar"),
            XPathError::UnknownAxis {
                span: Span::new(0, 3),
                name: "foo".to_owned()
            }
        );
        assert!(matches!(lex("$ x"), XPathError::UnexpectedToken { .. }));
        assert!(matches!(lex("$"), XPathError::UnexpectedToken { .. }));
        let too_long = "a".repeat(limits.max_input_bytes + 1);
        assert_eq!(
            lex(&too_long),
            XPathError::InputTooLong {
                len: limits.max_input_bytes + 1,
                max: limits.max_input_bytes
            }
        );
    }
}
