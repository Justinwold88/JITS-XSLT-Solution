//! The XPath 1.0 syntax tree.
//!
//! The parser expands every abbreviation (W3C XPath 1.0 §2.5), so a tree only
//! holds full steps such as `child::para` or `descendant-or-self::node()`.
//! Nodes own their data (`String`, `Vec`, `Box`), so a tree has no lifetime
//! and can outlive the expression text.
//!
//! `Display` writes the unabbreviated form, with every operator expression in
//! parentheses: `a+b*c` prints as `(child::a + (child::b * child::c))`. For
//! any tree the parser produced, parsing that text gives back the same tree.

use std::fmt;

/// A qualified name: `para`, `xsl:template`, or the name in `$ns:var`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QName {
    /// The prefix before the colon, if there is one.
    pub prefix: Option<String>,
    /// The local part.
    pub local: String,
}

impl QName {
    /// A name without a prefix.
    #[must_use]
    pub fn unprefixed(local: &str) -> Self {
        Self {
            prefix: None,
            local: local.to_owned(),
        }
    }

    /// A name with a prefix, written `prefix:local`.
    #[must_use]
    pub fn prefixed(prefix: &str, local: &str) -> Self {
        Self {
            prefix: Some(prefix.to_owned()),
            local: local.to_owned(),
        }
    }
}

/// The 13 XPath 1.0 axes (§2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// `ancestor::`
    Ancestor,
    /// `ancestor-or-self::`
    AncestorOrSelf,
    /// `attribute::`, abbreviated `@`.
    Attribute,
    /// `child::`, the default when a step names no axis.
    Child,
    /// `descendant::`
    Descendant,
    /// `descendant-or-self::`, part of what `//` stands for.
    DescendantOrSelf,
    /// `following::`
    Following,
    /// `following-sibling::`
    FollowingSibling,
    /// `namespace::`
    Namespace,
    /// `parent::`, abbreviated `..` together with `node()`.
    Parent,
    /// `preceding::`
    Preceding,
    /// `preceding-sibling::`
    PrecedingSibling,
    /// `self::`, abbreviated `.` together with `node()`. (`Self` is a Rust keyword.)
    SelfAxis,
}

impl Axis {
    /// All 13 axes, in the order of the enum.
    pub const ALL: [Self; 13] = [
        Self::Ancestor,
        Self::AncestorOrSelf,
        Self::Attribute,
        Self::Child,
        Self::Descendant,
        Self::DescendantOrSelf,
        Self::Following,
        Self::FollowingSibling,
        Self::Namespace,
        Self::Parent,
        Self::Preceding,
        Self::PrecedingSibling,
        Self::SelfAxis,
    ];

    /// The axis with this XPath name, such as `following-sibling`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|axis| axis.name() == name)
    }

    /// Whether the axis runs backwards through the document, nearest node
    /// first, so that `[1]` picks the node closest to the context node
    /// (§2.4). These are `ancestor`, `ancestor-or-self`, `preceding`,
    /// `preceding-sibling`, and `parent`, which holds at most one node, so
    /// counting it either way gives the same result.
    #[must_use]
    pub const fn is_reverse(self) -> bool {
        matches!(
            self,
            Self::Ancestor
                | Self::AncestorOrSelf
                | Self::Parent
                | Self::Preceding
                | Self::PrecedingSibling
        )
    }

    /// The axis name as written in XPath.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ancestor => "ancestor",
            Self::AncestorOrSelf => "ancestor-or-self",
            Self::Attribute => "attribute",
            Self::Child => "child",
            Self::Descendant => "descendant",
            Self::DescendantOrSelf => "descendant-or-self",
            Self::Following => "following",
            Self::FollowingSibling => "following-sibling",
            Self::Namespace => "namespace",
            Self::Parent => "parent",
            Self::Preceding => "preceding",
            Self::PrecedingSibling => "preceding-sibling",
            Self::SelfAxis => "self",
        }
    }
}

/// What a step selects on its axis (§2.3).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NodeTest {
    /// `*`: every node of the axis's principal node type.
    Wildcard,
    /// `prefix:*`: every node of the principal type in that prefix's namespace.
    NamespaceWildcard(String),
    /// A name such as `para` or `xsl:template`.
    Name(QName),
    /// `node()`: every node.
    Node,
    /// `text()`
    Text,
    /// `comment()`
    Comment,
    /// `processing-instruction()`, or `processing-instruction('target')`.
    ProcessingInstruction(Option<String>),
}

/// One location step: `axis::node-test[predicate]...`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Which nodes, relative to the context node, the step looks at.
    pub axis: Axis,
    /// Which of those nodes it keeps.
    pub node_test: NodeTest,
    /// Filters applied one after another, in order.
    pub predicates: Vec<Expr>,
}

impl Step {
    /// A step without predicates.
    #[must_use]
    pub fn new(axis: Axis, node_test: NodeTest) -> Self {
        Self {
            axis,
            node_test,
            predicates: Vec::new(),
        }
    }
}

/// A location path: an optional leading `/` and the steps after it.
///
/// `/` alone is `absolute: true` with no steps: the root node.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationPath {
    /// Whether the path starts at the root (`/...`) instead of the context node.
    pub absolute: bool,
    /// The steps, in order.
    pub steps: Vec<Step>,
}

/// The binary operators other than `or`, `and` and `|`, which have their own
/// [`Expr`] variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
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
    /// `+`
    Add,
    /// `-`
    Subtract,
    /// `*`
    Multiply,
    /// `div`
    Divide,
    /// `mod`
    Modulo,
}

impl BinaryOp {
    /// The operator as written in XPath.
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "!=",
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "div",
            Self::Modulo => "mod",
        }
    }
}

/// An XPath 1.0 expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// `a or b or ...`: two or more operands, tried left to right until one is
    /// true.
    Or(Vec<Expr>),
    /// `a and b and ...`: two or more operands, tried left to right until one
    /// is false.
    And(Vec<Expr>),
    /// A comparison or arithmetic operator. Chains group to the left:
    /// `a - b - c` is `(a - b) - c`.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// Unary minus: `-a`.
    Negate(Box<Expr>),
    /// `a | b | ...`: two or more node-set expressions.
    Union(Vec<Expr>),
    /// A location path such as `child::a/attribute::b`.
    Path(LocationPath),
    /// A primary expression with predicates, a path after it, or both:
    /// `$nodes[1]`, `id('x')//item`, `(a | b)[last()]/c`. The `tail` path is
    /// relative to each node the primary and predicates select.
    Filter {
        /// The expression being filtered.
        primary: Box<Expr>,
        /// Predicates applied to the whole node-set, in order.
        predicates: Vec<Expr>,
        /// The path after `/` or `//`, if any. Never absolute.
        tail: Option<LocationPath>,
    },
    /// `$name`
    Variable(QName),
    /// A string literal, without its quotes.
    Literal(String),
    /// A number literal. XPath 1.0 numbers are IEEE 754 doubles.
    Number(f64),
    /// `name(arg, ...)`
    FunctionCall {
        /// The function name.
        name: QName,
        /// The arguments, in order.
        args: Vec<Expr>,
    },
}

impl fmt::Display for QName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.prefix {
            Some(prefix) => write!(f, "{prefix}:{}", self.local),
            None => f.write_str(&self.local),
        }
    }
}

impl fmt::Display for Axis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Display for NodeTest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wildcard => f.write_str("*"),
            Self::NamespaceWildcard(prefix) => write!(f, "{prefix}:*"),
            Self::Name(name) => write!(f, "{name}"),
            Self::Node => f.write_str("node()"),
            Self::Text => f.write_str("text()"),
            Self::Comment => f.write_str("comment()"),
            Self::ProcessingInstruction(None) => f.write_str("processing-instruction()"),
            Self::ProcessingInstruction(Some(target)) => {
                f.write_str("processing-instruction(")?;
                write_literal(f, target)?;
                f.write_str(")")
            }
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}::{}", self.axis, self.node_test)?;
        for predicate in &self.predicates {
            write!(f, "[{predicate}]")?;
        }
        Ok(())
    }
}

impl fmt::Display for LocationPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.absolute {
            f.write_str("/")?;
        }
        for (i, step) in self.steps.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            write!(f, "{step}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Or(operands) => write_list(f, operands, " or ", write_operand),
            Self::And(operands) => write_list(f, operands, " and ", write_operand),
            Self::Binary(op, left, right) => {
                f.write_str("(")?;
                write_operand(f, left)?;
                write!(f, " {} ", op.symbol())?;
                write_operand(f, right)?;
                f.write_str(")")
            }
            Self::Negate(operand) => write!(f, "-({operand})"),
            Self::Union(members) => write_list(f, members, " | ", write_union_member),
            Self::Path(path) => write!(f, "{path}"),
            Self::Filter {
                primary,
                predicates,
                tail,
            } => {
                // A path, a negation or another filter needs parentheses to
                // stay one primary expression: `(a)[1]` is not `a[1]`.
                if matches!(
                    **primary,
                    Self::Path(_) | Self::Negate(_) | Self::Filter { .. }
                ) {
                    write!(f, "({primary})")?;
                } else {
                    write!(f, "{primary}")?;
                }
                for predicate in predicates {
                    write!(f, "[{predicate}]")?;
                }
                match tail {
                    Some(tail) => write!(f, "/{tail}"),
                    None => Ok(()),
                }
            }
            Self::Variable(name) => write!(f, "${name}"),
            Self::Literal(value) => write_literal(f, value),
            Self::Number(value) => write_number(f, *value),
            Self::FunctionCall { name, args } => {
                write!(f, "{name}(")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{arg}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// `(a sep b sep c)`, writing each item with `write_item`.
fn write_list(
    f: &mut fmt::Formatter<'_>,
    items: &[Expr],
    separator: &str,
    write_item: fn(&mut fmt::Formatter<'_>, &Expr) -> fmt::Result,
) -> fmt::Result {
    f.write_str("(")?;
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            f.write_str(separator)?;
        }
        write_item(f, item)?;
    }
    f.write_str(")")
}

/// An operand of `or`, `and` or a binary operator. The root path `/` gets
/// parentheses: in `/ * 2` the `*` would read as a name test (§3.7).
fn write_operand(f: &mut fmt::Formatter<'_>, operand: &Expr) -> fmt::Result {
    match operand {
        Expr::Path(path) if path.absolute && path.steps.is_empty() => write!(f, "({operand})"),
        _ => write!(f, "{operand}"),
    }
}

/// A member of a union. A negation gets parentheses because unary minus binds
/// more loosely than `|`: `-a | b` means `-(a | b)`.
fn write_union_member(f: &mut fmt::Formatter<'_>, member: &Expr) -> fmt::Result {
    match member {
        Expr::Negate(_) => write!(f, "({member})"),
        _ => write!(f, "{member}"),
    }
}

/// XPath 1.0 literals have no escapes, so pick the quote the value lacks.
fn write_literal(f: &mut fmt::Formatter<'_>, value: &str) -> fmt::Result {
    if value.contains('\'') {
        write!(f, "\"{value}\"")
    } else {
        write!(f, "'{value}'")
    }
}

/// Rust prints finite doubles in plain decimal with the fewest digits that
/// read back to the same value, which is valid XPath. XPath has no exponent
/// syntax, so the only literal that becomes infinity is a digit string too
/// long for a double; write one of those.
fn write_number(f: &mut fmt::Formatter<'_>, value: f64) -> fmt::Result {
    if value.is_finite() {
        write!(f, "{value}")
    } else if value.is_nan() {
        f.write_str("(0 div 0)")
    } else {
        let sign = if value < 0.0 { "-" } else { "" };
        write!(f, "{sign}1{}", "0".repeat(309))
    }
}
