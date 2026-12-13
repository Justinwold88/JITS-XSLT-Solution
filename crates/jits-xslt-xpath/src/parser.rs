//! Recursive-descent parser for the XPath 1.0 grammar (W3C XPath 1.0 §3).
//!
//! There is one function per precedence level, lowest first: `or`, `and`,
//! equality, relational, additive, multiplicative, unary minus, union, path or
//! filter, primary. Each level parses its operands by calling the next level.
//! Abbreviations are expanded while steps are built (§2.5), so the tree holds
//! only full steps.
//!
//! A depth counter goes up for every nested expression (parentheses,
//! predicates, function arguments), every unary minus, and every operator in
//! a left-grouped chain. Past `XPathLimits::max_depth` parsing stops with
//! [`XPathError::DepthLimitExceeded`], which bounds both the recursion here
//! and the depth of the tree that later code walks.
//!
//! Each level of nesting passes through about 20 of these functions, so their
//! stack frames are kept small: results travel as 16-byte
//! `Result<Box<Expr>, Box<XPathError>>` values, and nodes are built in the
//! small functions at the end of this file, so the 72-byte `Expr` values
//! never sit in a frame that stays on the stack while the parser recurses.
//! At the 128-level limit the parser needs about 0.6 MiB of stack in a debug
//! build and under 0.3 MiB in a release build, against 2 MiB for a spawned
//! thread and 8 MiB for the main thread on Linux.

use std::iter::Peekable;
use std::vec::IntoIter;

use crate::ast::{Axis, BinaryOp, Expr, LocationPath, NodeTest, QName, Step};
use crate::error::{Span, XPathError};
use crate::lexer::{tokenize, NodeType, Token, TokenKind};
use crate::XPathLimits;

/// Parses an XPath 1.0 expression with [`XPathLimits::secure_defaults`].
///
/// # Errors
///
/// See [`parse_with_limits`].
pub fn parse(input: &str) -> Result<Expr, XPathError> {
    parse_with_limits(input, XPathLimits::secure_defaults())
}

/// Parses an XPath 1.0 expression.
///
/// # Errors
///
/// [`XPathError::InputTooLong`] or [`XPathError::DepthLimitExceeded`] when the
/// expression exceeds `limits`, and the other variants when it is malformed.
pub fn parse_with_limits(input: &str, limits: XPathLimits) -> Result<Expr, XPathError> {
    let tokens = tokenize(input, &limits)?;
    let mut parser = Parser {
        input,
        tokens: tokens.into_iter().peekable(),
        depth: 0,
        max_depth: limits.max_depth,
    };
    let expr = parser.parse_or().map_err(|err| *err)?;
    match parser.tokens.next() {
        None => Ok(*expr),
        Some(token) => Err(XPathError::TrailingTokens {
            found: parser.describe(Some(&token)),
            span: token.span,
        }),
    }
}

/// What the parsing functions return. Both sides are boxed so that a
/// `Parsed<Box<Expr>>` is 16 bytes instead of 72 (see the module notes).
type Parsed<T> = Result<T, Box<XPathError>>;

/// Parses the operand of an operator level.
type Level<'a> = fn(&mut Parser<'a>) -> Parsed<Box<Expr>>;

struct Parser<'a> {
    input: &'a str,
    tokens: Peekable<IntoIter<Token>>,
    depth: usize,
    max_depth: usize,
}

impl<'a> Parser<'a> {
    // ----- levels 1 to 6: operators --------------------------------------

    /// `OrExpr ::= AndExpr ('or' AndExpr)*`
    fn parse_or(&mut self) -> Parsed<Box<Expr>> {
        self.parse_flat(&TokenKind::Or, Self::parse_and, Expr::Or)
    }

    /// `AndExpr ::= EqualityExpr ('and' EqualityExpr)*`
    fn parse_and(&mut self) -> Parsed<Box<Expr>> {
        self.parse_flat(&TokenKind::And, Self::parse_equality, Expr::And)
    }

    /// `EqualityExpr ::= RelationalExpr (('=' | '!=') RelationalExpr)*`
    fn parse_equality(&mut self) -> Parsed<Box<Expr>> {
        self.parse_binary(Self::parse_relational, |kind| match kind {
            TokenKind::Equal => Some(BinaryOp::Equal),
            TokenKind::NotEqual => Some(BinaryOp::NotEqual),
            _ => None,
        })
    }

    /// `RelationalExpr ::= AdditiveExpr (('<' | '<=' | '>' | '>=') AdditiveExpr)*`
    fn parse_relational(&mut self) -> Parsed<Box<Expr>> {
        self.parse_binary(Self::parse_additive, |kind| match kind {
            TokenKind::Less => Some(BinaryOp::Less),
            TokenKind::LessEqual => Some(BinaryOp::LessEqual),
            TokenKind::Greater => Some(BinaryOp::Greater),
            TokenKind::GreaterEqual => Some(BinaryOp::GreaterEqual),
            _ => None,
        })
    }

    /// `AdditiveExpr ::= MultiplicativeExpr (('+' | '-') MultiplicativeExpr)*`
    fn parse_additive(&mut self) -> Parsed<Box<Expr>> {
        self.parse_binary(Self::parse_multiplicative, |kind| match kind {
            TokenKind::Plus => Some(BinaryOp::Add),
            TokenKind::Minus => Some(BinaryOp::Subtract),
            _ => None,
        })
    }

    /// `MultiplicativeExpr ::= UnaryExpr (('*' | 'div' | 'mod') UnaryExpr)*`
    fn parse_multiplicative(&mut self) -> Parsed<Box<Expr>> {
        self.parse_binary(Self::parse_unary, |kind| match kind {
            TokenKind::Multiply => Some(BinaryOp::Multiply),
            TokenKind::Div => Some(BinaryOp::Divide),
            TokenKind::Mod => Some(BinaryOp::Modulo),
            _ => None,
        })
    }

    /// `operand (op operand)*` as one flat list, or the operand alone when
    /// there is no `op`. Used for `or`, `and` and `|`.
    fn parse_flat(
        &mut self,
        op: &TokenKind,
        operand: Level<'a>,
        build: fn(Vec<Expr>) -> Expr,
    ) -> Parsed<Box<Expr>> {
        let first = operand(self)?;
        if !self.at(op) {
            return Ok(first);
        }
        let mut operands = Vec::new();
        push_unboxed(&mut operands, first);
        while self.eat(op) {
            push_unboxed(&mut operands, operand(self)?);
        }
        Ok(list_node(build, operands))
    }

    /// `operand (op operand)*`, grouped to the left: `a - b - c` is
    /// `(a - b) - c`. Each operator nests the tree one level deeper, so each
    /// one counts against `max_depth`.
    fn parse_binary(
        &mut self,
        operand: Level<'a>,
        operator: fn(&TokenKind) -> Option<BinaryOp>,
    ) -> Parsed<Box<Expr>> {
        let mut left = operand(self)?;
        let mut levels = 0;
        while let Some((op, span)) = self
            .tokens
            .peek()
            .and_then(|token| operator(&token.kind).map(|op| (op, token.span)))
        {
            self.enter(span)?;
            levels += 1;
            self.advance();
            let right = operand(self)?;
            left = binary_node(op, left, right);
        }
        self.depth -= levels;
        Ok(left)
    }

    // ----- levels 7 and 8: unary minus and union -------------------------

    /// `UnaryExpr ::= UnionExpr | '-' UnaryExpr`. Minus signs stack: `--1` is
    /// `-(-(1))`.
    fn parse_unary(&mut self) -> Parsed<Box<Expr>> {
        let Some(span) = self.span_if(&TokenKind::Minus) else {
            return self.parse_union();
        };
        self.enter(span)?;
        self.advance();
        let operand = self.parse_unary()?;
        self.leave();
        Ok(negate_node(operand))
    }

    /// `UnionExpr ::= PathExpr ('|' PathExpr)*`
    fn parse_union(&mut self) -> Parsed<Box<Expr>> {
        self.parse_flat(&TokenKind::Pipe, Self::parse_path_or_filter, Expr::Union)
    }

    // ----- level 9: path and filter expressions --------------------------

    /// `PathExpr ::= LocationPath | FilterExpr (('/' | '//') RelativeLocationPath)?`
    ///
    /// The first token decides. `$x`, `(`, a literal, a number or a function
    /// name starts a filter expression; anything that can start a step, or
    /// `/` or `//`, starts a location path.
    fn parse_path_or_filter(&mut self) -> Parsed<Box<Expr>> {
        match self.peek_kind() {
            Some(
                TokenKind::Variable(_)
                | TokenKind::LParen
                | TokenKind::Literal(_)
                | TokenKind::Number(_)
                | TokenKind::FunctionName(_),
            ) => self.parse_filter(),
            Some(kind) if starts_path(kind) => self.parse_path_expr(),
            _ => Err(self.unexpected("an expression")),
        }
    }

    /// `LocationPath ::= RelativeLocationPath | AbsoluteLocationPath`
    fn parse_path_expr(&mut self) -> Parsed<Box<Expr>> {
        let path = if self.peek_kind().is_some_and(starts_step) {
            self.parse_relative_path()?
        } else {
            self.parse_absolute_path()?
        };
        Ok(path_node(path))
    }

    /// `FilterExpr ::= PrimaryExpr Predicate*`, then an optional `/...` or
    /// `//...` path. A primary with neither is returned as it is.
    fn parse_filter(&mut self) -> Parsed<Box<Expr>> {
        let primary = self.parse_primary()?;
        let predicates = self.parse_predicates()?;
        let mut steps = Vec::new();
        self.parse_slash_steps(&mut steps)?;
        if predicates.is_empty() && steps.is_empty() {
            return Ok(primary);
        }
        Ok(filter_node(primary, predicates, steps))
    }

    /// `AbsoluteLocationPath ::= '/' RelativeLocationPath? | '//' RelativeLocationPath`
    fn parse_absolute_path(&mut self) -> Parsed<LocationPath> {
        let mut steps = Vec::new();
        if self.eat(&TokenKind::DoubleSlash) {
            steps.push(descendant_or_self());
            steps.push(self.parse_required_step("a location step after '//'")?);
        } else {
            self.expect(&TokenKind::Slash, "'/'")?;
            // `/` alone is the root. Anything that can start a step continues
            // the path, so `/ * 2` reads `*` as a name test, as §3.7 says.
            if !self.peek_kind().is_some_and(starts_step) {
                return Ok(LocationPath {
                    absolute: true,
                    steps,
                });
            }
            steps.push(self.parse_step()?);
        }
        self.parse_slash_steps(&mut steps)?;
        Ok(LocationPath {
            absolute: true,
            steps,
        })
    }

    /// `RelativeLocationPath ::= Step (('/' | '//') Step)*`
    fn parse_relative_path(&mut self) -> Parsed<LocationPath> {
        let mut steps = vec![self.parse_step()?];
        self.parse_slash_steps(&mut steps)?;
        Ok(LocationPath {
            absolute: false,
            steps,
        })
    }

    /// Any number of `/Step` and `//Step`. A `//` adds the step
    /// `descendant-or-self::node()` that it stands for.
    fn parse_slash_steps(&mut self, steps: &mut Vec<Step>) -> Parsed<()> {
        loop {
            if self.eat(&TokenKind::Slash) {
                steps.push(self.parse_required_step("a location step after '/'")?);
            } else if self.eat(&TokenKind::DoubleSlash) {
                steps.push(descendant_or_self());
                steps.push(self.parse_required_step("a location step after '//'")?);
            } else {
                return Ok(());
            }
        }
    }

    /// A step that the grammar requires, as after `/` in `a/b`.
    fn parse_required_step(&mut self, expected: &'static str) -> Parsed<Step> {
        if self.peek_kind().is_some_and(starts_step) {
            self.parse_step()
        } else {
            Err(self.unexpected(expected))
        }
    }

    /// `Step ::= AxisSpecifier NodeTest Predicate* | '.' | '..'`
    fn parse_step(&mut self) -> Parsed<Step> {
        if let Some(axis) = self.eat_abbreviated_step()? {
            return Ok(Step::new(axis, NodeTest::Node));
        }
        let axis = self.parse_axis()?;
        let node_test = self.parse_node_test()?;
        let predicates = self.parse_predicates()?;
        Ok(Step {
            axis,
            node_test,
            predicates,
        })
    }

    /// `.` (`self::node()`) or `..` (`parent::node()`). XPath 1.0 allows no
    /// predicate after them.
    fn eat_abbreviated_step(&mut self) -> Parsed<Option<Axis>> {
        let axis = match self.peek_kind() {
            Some(TokenKind::Dot) => Axis::SelfAxis,
            Some(TokenKind::DotDot) => Axis::Parent,
            _ => return Ok(None),
        };
        self.advance();
        if self.at(&TokenKind::LBracket) {
            return Err(self.unexpected(
                "no predicate after '.' or '..' in XPath 1.0 \
                 (write self::node()[...] or parent::node()[...])",
            ));
        }
        Ok(Some(axis))
    }

    /// `AxisName '::'`, `@` (the attribute axis), or nothing (the child axis).
    fn parse_axis(&mut self) -> Parsed<Axis> {
        match self.peek_kind() {
            Some(&TokenKind::AxisName(axis)) => {
                self.advance();
                // The lexer only makes an axis name when `::` follows.
                self.expect(&TokenKind::DoubleColon, "'::' after the axis name")?;
                Ok(axis)
            }
            Some(TokenKind::At) => {
                self.advance();
                Ok(Axis::Attribute)
            }
            _ => Ok(Axis::Child),
        }
    }

    /// `NodeTest ::= NameTest | NodeType '(' ')' | 'processing-instruction' '(' Literal ')'`
    fn parse_node_test(&mut self) -> Parsed<NodeTest> {
        match self.peek_kind() {
            Some(TokenKind::NameTest(_)) => match self.tokens.next() {
                Some(Token {
                    kind: TokenKind::NameTest(test),
                    ..
                }) => Ok(test),
                _ => Err(self.invalid_node_test("a name test")),
            },
            Some(&TokenKind::NodeType(node_type)) => {
                self.advance();
                self.parse_node_type_test(node_type)
            }
            _ => Err(self.invalid_node_test("a name, '*' or a node type test such as text()")),
        }
    }

    /// The `(...)` after a node type. Only `processing-instruction` takes an
    /// argument, and it must be a literal.
    fn parse_node_type_test(&mut self, node_type: NodeType) -> Parsed<NodeTest> {
        // The lexer only makes a node type when `(` follows.
        self.expect(&TokenKind::LParen, "'(' after the node type")?;
        let (test, expected) = match node_type {
            NodeType::Comment => (NodeTest::Comment, "')': comment() takes no argument"),
            NodeType::Text => (NodeTest::Text, "')': text() takes no argument"),
            NodeType::Node => (NodeTest::Node, "')': node() takes no argument"),
            NodeType::ProcessingInstruction => match self.eat_literal() {
                Some(target) => (NodeTest::ProcessingInstruction(Some(target)), "')'"),
                None => (
                    NodeTest::ProcessingInstruction(None),
                    "a string literal or ')'",
                ),
            },
        };
        if self.eat(&TokenKind::RParen) {
            Ok(test)
        } else {
            Err(self.invalid_node_test(expected))
        }
    }

    /// `Predicate*`. Each `[...]` holds a full expression, one level deeper.
    fn parse_predicates(&mut self) -> Parsed<Vec<Expr>> {
        let mut predicates = Vec::new();
        while let Some(span) = self.span_if(&TokenKind::LBracket) {
            self.advance();
            push_unboxed(&mut predicates, self.parse_nested(span)?);
            self.expect(&TokenKind::RBracket, "']' to close the predicate")?;
        }
        Ok(predicates)
    }

    // ----- level 10: primary expressions ---------------------------------

    /// `PrimaryExpr ::= VariableReference | '(' Expr ')' | Literal | Number | FunctionCall`
    fn parse_primary(&mut self) -> Parsed<Box<Expr>> {
        let Some(token) = self.tokens.next() else {
            return Err(self.unexpected("an expression"));
        };
        match token.kind {
            TokenKind::LParen => self.parse_parenthesized(token.span),
            TokenKind::FunctionName(name) => self.parse_function_call(name, token.span),
            _ => self.leaf(token),
        }
    }

    /// `$name`, a literal or a number.
    fn leaf(&self, token: Token) -> Parsed<Box<Expr>> {
        let expr = match token.kind {
            TokenKind::Variable(name) => Expr::Variable(name),
            TokenKind::Literal(value) => Expr::Literal(value),
            TokenKind::Number(value) => Expr::Number(value),
            _ => return Err(self.unexpected_token(&token, "an expression")),
        };
        Ok(Box::new(expr))
    }

    /// `'(' Expr ')'`, after the `(`. The parentheses leave no trace in the
    /// tree: `(1)` is the number 1.
    fn parse_parenthesized(&mut self, opened_at: Span) -> Parsed<Box<Expr>> {
        let inner = self.parse_nested(opened_at)?;
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(inner)
    }

    /// `FunctionCall ::= FunctionName '(' (Argument (',' Argument)*)? ')'`
    fn parse_function_call(&mut self, name: QName, name_span: Span) -> Parsed<Box<Expr>> {
        // The lexer only makes a function name when `(` follows.
        self.expect(&TokenKind::LParen, "'(' after the function name")?;
        let mut args = Vec::new();
        if !self.eat(&TokenKind::RParen) {
            loop {
                push_unboxed(&mut args, self.parse_nested(name_span)?);
                if self.eat(&TokenKind::RParen) {
                    break;
                }
                self.expect(&TokenKind::Comma, "',' or ')' after a function argument")?;
            }
        }
        Ok(call_node(name, args))
    }

    // ----- nesting depth -------------------------------------------------

    /// A full expression inside `( )`, `[ ]` or a function's argument list,
    /// one level deeper. `opened_at` is the token that opened the level.
    fn parse_nested(&mut self, opened_at: Span) -> Parsed<Box<Expr>> {
        self.enter(opened_at)?;
        let expr = self.parse_or()?;
        self.leave();
        Ok(expr)
    }

    fn enter(&mut self, span: Span) -> Parsed<()> {
        if self.depth >= self.max_depth {
            return Err(Box::new(XPathError::DepthLimitExceeded {
                span,
                max: self.max_depth,
            }));
        }
        self.depth += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    // ----- token helpers -------------------------------------------------

    /// Skips the next token. A function of its own so the discarded 80-byte
    /// `Option<Token>` does not take a slot in the caller's frame.
    fn advance(&mut self) {
        self.tokens.next();
    }

    fn peek_kind(&mut self) -> Option<&TokenKind> {
        self.tokens.peek().map(|token| &token.kind)
    }

    fn at(&mut self, kind: &TokenKind) -> bool {
        self.peek_kind() == Some(kind)
    }

    /// Consumes the next token if it is `kind`.
    fn eat(&mut self, kind: &TokenKind) -> bool {
        self.tokens.next_if(|token| token.kind == *kind).is_some()
    }

    /// The span of the next token, if it is `kind`. Does not consume it.
    fn span_if(&mut self, kind: &TokenKind) -> Option<Span> {
        self.tokens
            .peek()
            .filter(|token| token.kind == *kind)
            .map(|token| token.span)
    }

    /// Consumes the next token if it is a literal, and returns its text.
    fn eat_literal(&mut self) -> Option<String> {
        match self
            .tokens
            .next_if(|token| matches!(token.kind, TokenKind::Literal(_)))
        {
            Some(Token {
                kind: TokenKind::Literal(value),
                ..
            }) => Some(value),
            _ => None,
        }
    }

    fn expect(&mut self, kind: &TokenKind, expected: &'static str) -> Parsed<()> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(self.unexpected(expected))
        }
    }

    // ----- errors --------------------------------------------------------

    /// `UnexpectedToken` at the next token, or at the end of the expression.
    fn unexpected(&mut self, expected: &'static str) -> Box<XPathError> {
        let (span, found) = self.describe_next();
        Box::new(XPathError::UnexpectedToken {
            span,
            found,
            expected,
        })
    }

    /// `UnexpectedToken` at a token that was already taken from the stream.
    fn unexpected_token(&self, token: &Token, expected: &'static str) -> Box<XPathError> {
        Box::new(XPathError::UnexpectedToken {
            span: token.span,
            found: self.describe(Some(token)),
            expected,
        })
    }

    /// `InvalidNodeTest` at the next token, or at the end of the expression.
    fn invalid_node_test(&mut self, expected: &'static str) -> Box<XPathError> {
        let (span, found) = self.describe_next();
        Box::new(XPathError::InvalidNodeTest {
            span,
            found,
            expected,
        })
    }

    fn describe_next(&mut self) -> (Span, String) {
        let next = self.tokens.peek().cloned();
        let end = self.input.len();
        let span = next
            .as_ref()
            .map_or(Span::new(end, end), |token| token.span);
        (span, self.describe(next.as_ref()))
    }

    /// How a token reads in a message: `')'`, `string 'abc'`, `number 12`, or
    /// `end of expression`.
    fn describe(&self, token: Option<&Token>) -> String {
        let Some(token) = token else {
            return "end of expression".to_owned();
        };
        let text = excerpt(&self.input[token.span.start..token.span.end]);
        match token.kind {
            TokenKind::Literal(_) => format!("string {text}"),
            TokenKind::Number(_) => format!("number {text}"),
            _ => format!("'{text}'"),
        }
    }
}

/// Whether a token can begin a location step.
fn starts_step(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Dot
            | TokenKind::DotDot
            | TokenKind::At
            | TokenKind::AxisName(_)
            | TokenKind::NameTest(_)
            | TokenKind::NodeType(_)
    )
}

/// Whether a token can begin a location path: a step, `/` or `//`.
fn starts_path(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Slash | TokenKind::DoubleSlash) || starts_step(kind)
}

/// `descendant-or-self::node()`, the step that `//` stands for.
fn descendant_or_self() -> Step {
    Step::new(Axis::DescendantOrSelf, NodeTest::Node)
}

/// At most 40 characters of `text`, so one huge token cannot flood a message.
fn excerpt(text: &str) -> String {
    const MAX_CHARS: usize = 40;
    match text.char_indices().nth(MAX_CHARS) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_owned(),
    }
}

// ----- building nodes ----------------------------------------------------------
//
// These take and return boxes, so the 72-byte `Expr` values they create live
// only in their own short-lived frames (see the module notes).

fn list_node(build: fn(Vec<Expr>) -> Expr, items: Vec<Expr>) -> Box<Expr> {
    Box::new(build(items))
}

fn binary_node(op: BinaryOp, left: Box<Expr>, right: Box<Expr>) -> Box<Expr> {
    Box::new(Expr::Binary(op, left, right))
}

fn negate_node(operand: Box<Expr>) -> Box<Expr> {
    Box::new(Expr::Negate(operand))
}

fn path_node(path: LocationPath) -> Box<Expr> {
    Box::new(Expr::Path(path))
}

fn filter_node(primary: Box<Expr>, predicates: Vec<Expr>, steps: Vec<Step>) -> Box<Expr> {
    let tail = (!steps.is_empty()).then_some(LocationPath {
        absolute: false,
        steps,
    });
    Box::new(Expr::Filter {
        primary,
        predicates,
        tail,
    })
}

fn call_node(name: QName, args: Vec<Expr>) -> Box<Expr> {
    Box::new(Expr::FunctionCall { name, args })
}

/// Moves an expression out of its box onto the end of `items`.
// Taking the box is the point: unboxing here, not in the caller, keeps the
// 72-byte `Expr` out of the caller's frame.
#[allow(clippy::boxed_local)]
fn push_unboxed(items: &mut Vec<Expr>, item: Box<Expr>) {
    items.push(*item);
}
