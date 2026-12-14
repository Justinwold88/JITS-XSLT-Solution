//! Which parts of XPath 1.0 the suite's expressions use, so the report can
//! show that the pass rate is measured over the whole language: every axis,
//! node test, abbreviation, operator and core function.

use std::collections::BTreeMap;

use jits_xslt_xpath::lexer::{tokenize, NodeType, TokenKind};
use jits_xslt_xpath::{parse_with_limits, Axis, Expr, LocationPath, NodeTest, XPathLimits};

/// The 27 functions of the core function library (§4).
pub const CORE_FUNCTIONS: [&str; 27] = [
    "last",
    "position",
    "count",
    "id",
    "local-name",
    "namespace-uri",
    "name",
    "string",
    "concat",
    "starts-with",
    "contains",
    "substring-before",
    "substring-after",
    "substring",
    "string-length",
    "normalize-space",
    "translate",
    "boolean",
    "not",
    "true",
    "false",
    "lang",
    "number",
    "sum",
    "floor",
    "ceiling",
    "round",
];

/// The node tests (§2.3), as the report names them.
pub const NODE_TESTS: [&str; 8] = [
    "name",
    "*",
    "prefix:*",
    "node()",
    "text()",
    "comment()",
    "processing-instruction()",
    "processing-instruction('target')",
];

/// The abbreviations of §2.5 that have their own tokens.
pub const ABBREVIATIONS: [&str; 4] = ["@", "//", ".", ".."];

/// The operators (§3.3 to §3.5), with unary minus apart from subtraction.
pub const OPERATORS: [&str; 15] = [
    "or", "and", "=", "!=", "<", "<=", ">", ">=", "+", "-", "*", "div", "mod", "unary -", "|",
];

/// How often each item of one kind is used.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    /// Uses per item, for every required item (zero if unused) and any other
    /// item the expressions use (such as a function outside the core
    /// library).
    pub counts: BTreeMap<String, usize>,
    required: Vec<&'static str>,
}

impl Tally {
    fn new(required: &[&'static str]) -> Self {
        Self {
            counts: required.iter().map(|&item| (item.to_owned(), 0)).collect(),
            required: required.to_vec(),
        }
    }

    fn add(&mut self, item: &str) {
        *self.counts.entry(item.to_owned()).or_default() += 1;
    }

    /// How many items are required.
    #[must_use]
    pub fn required(&self) -> usize {
        self.required.len()
    }

    /// The required items no expression uses, in the order they are listed.
    #[must_use]
    pub fn missing(&self) -> Vec<&'static str> {
        self.required
            .iter()
            .copied()
            .filter(|&item| self.counts.get(item).copied().unwrap_or(0) == 0)
            .collect()
    }
}

/// What the suite's expressions use.
#[derive(Debug, Clone)]
pub struct Coverage {
    /// Axes written out as `axis::`.
    pub axes: Tally,
    /// Node tests.
    pub node_tests: Tally,
    /// Abbreviations.
    pub abbreviations: Tally,
    /// Operators.
    pub operators: Tally,
    /// Functions, by name.
    pub functions: Tally,
}

impl Default for Coverage {
    fn default() -> Self {
        Self::new()
    }
}

impl Coverage {
    /// Nothing used yet.
    #[must_use]
    pub fn new() -> Self {
        let axes: Vec<&'static str> = Axis::ALL.iter().map(|axis| axis.name()).collect();
        Self {
            axes: Tally::new(&axes),
            node_tests: Tally::new(&NODE_TESTS),
            abbreviations: Tally::new(&ABBREVIATIONS),
            operators: Tally::new(&OPERATORS),
            functions: Tally::new(&CORE_FUNCTIONS),
        }
    }

    /// The five tallies, with the names the report gives them.
    #[must_use]
    pub fn tallies(&self) -> [(&'static str, &Tally); 5] {
        [
            ("axes", &self.axes),
            ("node_tests", &self.node_tests),
            ("abbreviations", &self.abbreviations),
            ("operators", &self.operators),
            ("functions", &self.functions),
        ]
    }

    /// Counts what `source` uses. An expression that does not parse (an
    /// error case) counts for the tokens it has, if it tokenizes.
    pub fn add(&mut self, source: &str, limits: XPathLimits) {
        if let Ok(tokens) = tokenize(source, &limits) {
            let mut kinds = tokens.iter().map(|token| &token.kind).peekable();
            while let Some(kind) = kinds.next() {
                match kind {
                    TokenKind::AxisName(axis) => self.axes.add(axis.name()),
                    TokenKind::NameTest(NodeTest::Name(_)) => self.node_tests.add("name"),
                    TokenKind::NameTest(NodeTest::Wildcard) => self.node_tests.add("*"),
                    TokenKind::NameTest(NodeTest::NamespaceWildcard(_)) => {
                        self.node_tests.add("prefix:*");
                    }
                    TokenKind::NodeType(node_type) => {
                        let test = match node_type {
                            NodeType::Node => "node()",
                            NodeType::Text => "text()",
                            NodeType::Comment => "comment()",
                            NodeType::ProcessingInstruction => {
                                // `processing-instruction` `(` `'target'` `)`
                                let mut ahead = kinds.clone();
                                ahead.next();
                                match ahead.next() {
                                    Some(TokenKind::Literal(_)) => {
                                        "processing-instruction('target')"
                                    }
                                    _ => "processing-instruction()",
                                }
                            }
                        };
                        self.node_tests.add(test);
                    }
                    TokenKind::At => self.abbreviations.add("@"),
                    TokenKind::DoubleSlash => self.abbreviations.add("//"),
                    TokenKind::Dot => self.abbreviations.add("."),
                    TokenKind::DotDot => self.abbreviations.add(".."),
                    TokenKind::FunctionName(name) => match &name.prefix {
                        None => self.functions.add(&name.local),
                        Some(prefix) => self.functions.add(&format!("{prefix}:{}", name.local)),
                    },
                    _ => {}
                }
            }
        }
        if let Ok(expr) = parse_with_limits(source, limits) {
            self.operators_in(&expr);
        }
    }

    fn operators_in(&mut self, expr: &Expr) {
        match expr {
            Expr::Or(operands) => {
                self.operators.add("or");
                operands.iter().for_each(|e| self.operators_in(e));
            }
            Expr::And(operands) => {
                self.operators.add("and");
                operands.iter().for_each(|e| self.operators_in(e));
            }
            Expr::Union(operands) => {
                self.operators.add("|");
                operands.iter().for_each(|e| self.operators_in(e));
            }
            Expr::Binary(op, left, right) => {
                self.operators.add(op.symbol());
                self.operators_in(left);
                self.operators_in(right);
            }
            Expr::Negate(operand) => {
                self.operators.add("unary -");
                self.operators_in(operand);
            }
            Expr::Path(path) => self.operators_in_path(path),
            Expr::Filter {
                primary,
                predicates,
                tail,
            } => {
                self.operators_in(primary);
                predicates.iter().for_each(|e| self.operators_in(e));
                if let Some(path) = tail {
                    self.operators_in_path(path);
                }
            }
            Expr::FunctionCall { args, .. } => args.iter().for_each(|e| self.operators_in(e)),
            Expr::Variable(_) | Expr::Literal(_) | Expr::Number(_) => {}
        }
    }

    fn operators_in_path(&mut self, path: &LocationPath) {
        for step in &path.steps {
            step.predicates.iter().for_each(|e| self.operators_in(e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_operators_are_counted() {
        let mut coverage = Coverage::new();
        let limits = XPathLimits::secure_defaults();
        coverage.add("-count(//p:*[@x] | ../text()) div 2", limits);
        coverage.add(
            "processing-instruction('a') or following::comment()",
            limits,
        );
        coverage.add("1 +", limits);
        let used = |tally: &Tally| -> Vec<(String, usize)> {
            tally
                .counts
                .iter()
                .filter(|(_, &n)| n > 0)
                .map(|(k, &n)| (k.clone(), n))
                .collect()
        };
        let pairs = |items: &[(&str, usize)]| -> Vec<(String, usize)> {
            items.iter().map(|&(k, n)| (k.to_owned(), n)).collect()
        };
        assert_eq!(used(&coverage.axes), pairs(&[("following", 1)]));
        assert_eq!(
            used(&coverage.node_tests),
            pairs(&[
                ("comment()", 1),
                ("name", 1),
                ("prefix:*", 1),
                ("processing-instruction('target')", 1),
                ("text()", 1),
            ])
        );
        assert_eq!(
            used(&coverage.abbreviations),
            pairs(&[("..", 1), ("//", 1), ("@", 1)])
        );
        // `1 +` does not parse, so its `+` is not counted.
        assert_eq!(
            used(&coverage.operators),
            pairs(&[("div", 1), ("or", 1), ("unary -", 1), ("|", 1)])
        );
        assert_eq!(used(&coverage.functions), pairs(&[("count", 1)]));
        assert_eq!(coverage.functions.missing().len(), 26);
    }
}
