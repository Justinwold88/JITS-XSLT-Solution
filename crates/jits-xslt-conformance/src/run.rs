//! Running one case: building its context, evaluating its expression and
//! comparing the result with what the case expects.

use std::collections::BTreeMap;

use jits_xslt_tree::{DocId, Document, DocumentStore, NodeRef};
use jits_xslt_xpath::{
    evaluate, parse, parse_with_limits, Context, Namespaces, Value, Variables, XPathError,
};

use crate::paths::{node_path, sort_unordered_runs};
use crate::suite::{Binding, Case, ErrorKind, Expected, Query, Suite};

/// What evaluating a case gave, in the same terms as [`Expected`].
#[derive(Debug, Clone, PartialEq)]
pub enum Actual {
    /// A node-set, in the order the evaluator returned it (which is document
    /// order).
    Nodes(Vec<NodeEntry>),
    /// A string.
    String(String),
    /// A number.
    Number(f64),
    /// A boolean.
    Boolean(bool),
    /// An error, its kind and its message.
    Error(ErrorKind, String),
}

/// One node of a node-set result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeEntry {
    /// Its canonical path.
    pub path: String,
    /// Its own value: an attribute's value, a namespace node's URI, the text
    /// of a text node, comment or processing instruction, and nothing for
    /// the root and elements. The libxml2 comparison uses it to check
    /// namespace nodes, which libxml2 reports without their element.
    pub value: String,
}

/// A case's result and whether it is the expected one.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// What the evaluator gave, or `None` for a skipped case.
    pub actual: Option<Actual>,
    /// Whether it matches [`Case::expect`]. Always `false` for a skipped
    /// case.
    pub passed: bool,
}

/// A problem with the case itself rather than with the evaluator: its
/// context expression does not select exactly one node, a variable's
/// expression does not select nodes, or a document is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseError(pub String);

/// The documents of one case, numbered the way the case says: the primary
/// document is `DocId(0)` and `more_docs` follow.
struct Store<'a> {
    documents: Vec<(&'a str, &'a Document)>,
}

impl DocumentStore for Store<'_> {
    fn document(&self, id: DocId) -> Option<&Document> {
        self.documents.get(id.index()).map(|&(_, doc)| doc)
    }
}

impl<'a> Store<'a> {
    fn id_of(&self, name: &str) -> Option<DocId> {
        let index = self.documents.iter().position(|&(n, _)| n == name)?;
        Some(DocId(u32::try_from(index).ok()?))
    }

    /// The canonical path of `node`, with the document's name in front when
    /// it is not the primary document, and its value.
    fn entry(&self, node: NodeRef) -> NodeEntry {
        let (name, doc) = self.documents[node.doc.index()];
        let path = node_path(doc, node.node);
        NodeEntry {
            path: if node.doc == DocId::PRIMARY {
                path
            } else {
                format!("{name}:{path}")
            },
            value: doc.value(node.node).to_owned(),
        }
    }
}

/// Runs `case` against the suite's documents.
///
/// # Errors
///
/// Returns a [`CaseError`] when the case cannot be run as written.
pub fn run_case(case: &Case, suite: &Suite) -> Result<Outcome, CaseError> {
    if case.skip.is_some() {
        return Ok(Outcome {
            actual: None,
            passed: false,
        });
    }
    let actual = evaluate_query(&case.query, &suite.documents)?;
    let passed = matches(&case.expect, &actual);
    Ok(Outcome {
        actual: Some(actual),
        passed,
    })
}

/// Evaluates `query` against `documents`, which must hold every document
/// the query names.
///
/// # Errors
///
/// Returns a [`CaseError`] when the query cannot be run as written: a
/// document is missing, the context expression does not select exactly one
/// node, or a variable's expression does not select nodes.
pub fn evaluate_query(
    query: &Query,
    documents: &BTreeMap<String, Document>,
) -> Result<Actual, CaseError> {
    let names = std::iter::once(&query.doc).chain(&query.more_docs);
    let store = Store {
        documents: names
            .map(|name| {
                let doc = documents
                    .get(name)
                    .ok_or_else(|| CaseError(format!("document {name} was not loaded")))?;
                Ok((name.as_str(), doc))
            })
            .collect::<Result<_, CaseError>>()?,
    };

    let mut namespaces = Namespaces::new();
    for (prefix, uri) in &query.namespaces {
        namespaces.insert(prefix, uri);
    }
    let root_of = |id: DocId| {
        let doc = store
            .document(id)
            .expect("the store holds every DocId it hands out");
        Context::with_documents(&store, NodeRef::new(id, doc.root())).with_namespaces(&namespaces)
    };
    // Selects nodes for the case's set-up, with the default limits.
    let select = |source: &str, id: DocId, what: &str| -> Result<Vec<NodeRef>, CaseError> {
        let expr = parse(source).map_err(|e| CaseError(format!("{what} {source:?}: {e}")))?;
        match evaluate(&expr, &root_of(id)) {
            Ok(Value::NodeSet(nodes)) => Ok(nodes),
            Ok(other) => Err(CaseError(format!(
                "{what} {source:?} gives {}, not a node-set",
                other.type_name()
            ))),
            Err(e) => Err(CaseError(format!("{what} {source:?}: {e}"))),
        }
    };

    let mut variables = Variables::new();
    for (name, binding) in &query.variables {
        let value = match binding {
            Binding::String(s) => Value::String(s.clone()),
            Binding::Number(n) => Value::Number(*n),
            Binding::Boolean(b) => Value::Boolean(*b),
            Binding::Nodes {
                select: source,
                doc,
            } => {
                let id = match doc {
                    Some(doc) => store.id_of(doc).ok_or_else(|| {
                        CaseError(format!(
                            "variable ${name} uses {doc}, which is neither \"doc\" nor in \"more_docs\""
                        ))
                    })?,
                    None => DocId::PRIMARY,
                };
                Value::NodeSet(select(source, id, &format!("variable ${name}"))?)
            }
        };
        variables.insert(name, value);
    }

    let context = select(&query.context, DocId::PRIMARY, "context")?;
    let [node] = context[..] else {
        return Err(CaseError(format!(
            "context {:?} selects {} nodes, not 1",
            query.context,
            context.len()
        )));
    };

    let expr = match parse_with_limits(&query.expr, query.parse_limits) {
        Ok(expr) => expr,
        Err(e) => return Ok(error(&e)),
    };
    let ctx = Context::with_documents(&store, node)
        .with_position(query.position, query.size)
        .with_namespaces(&namespaces)
        .with_variables(&variables)
        .with_limits(query.limits);
    Ok(match evaluate(&expr, &ctx) {
        Ok(Value::NodeSet(nodes)) => {
            Actual::Nodes(nodes.into_iter().map(|node| store.entry(node)).collect())
        }
        Ok(Value::String(s)) => Actual::String(s),
        Ok(Value::Number(n)) => Actual::Number(n),
        Ok(Value::Boolean(b)) => Actual::Boolean(b),
        Err(e) => error(&e),
    })
}

fn error(e: &XPathError) -> Actual {
    Actual::Error(error_kind(e), e.to_string())
}

/// The [`ErrorKind`] of an [`XPathError`].
#[must_use]
pub fn error_kind(e: &XPathError) -> ErrorKind {
    match e {
        XPathError::InputTooLong { .. } | XPathError::DepthLimitExceeded { .. } => {
            ErrorKind::ParseLimit
        }
        XPathError::UnexpectedChar { .. }
        | XPathError::UnterminatedString { .. }
        | XPathError::UnexpectedToken { .. }
        | XPathError::UnknownAxis { .. }
        | XPathError::InvalidNodeTest { .. }
        | XPathError::TrailingTokens { .. } => ErrorKind::Syntax,
        XPathError::UndefinedVariable { .. } => ErrorKind::UndefinedVariable,
        XPathError::UnknownFunction { .. } => ErrorKind::UnknownFunction,
        XPathError::InvalidArity { .. } => ErrorKind::Arity,
        XPathError::TypeError { .. } => ErrorKind::Type,
        XPathError::UndeclaredNamespacePrefix { .. } => ErrorKind::UndeclaredPrefix,
        XPathError::EvalLimitExceeded { what, .. } => match *what {
            "steps" => ErrorKind::StepLimit,
            "nodes in one node-set" => ErrorKind::NodeSetLimit,
            _ => ErrorKind::DepthLimit,
        },
    }
}

/// Whether `actual` is the result `expected` describes.
#[must_use]
pub fn matches(expected: &Expected, actual: &Actual) -> bool {
    match (expected, actual) {
        (Expected::Nodes(want), Actual::Nodes(got)) => {
            let mut want = want.clone();
            let mut got: Vec<String> = got.iter().map(|node| node.path.clone()).collect();
            sort_unordered_runs(&mut want);
            sort_unordered_runs(&mut got);
            want == got
        }
        (Expected::String(want), Actual::String(got)) => want == got,
        (Expected::Number(want), Actual::Number(got)) => same_number(*want, *got),
        (Expected::Boolean(want), Actual::Boolean(got)) => want == got,
        (Expected::Error(want), Actual::Error(got, _)) => want == got,
        _ => false,
    }
}

/// Numbers compare exactly, except that `NaN` equals `NaN`. `0` and `-0`
/// differ, so the suite can check where IEEE 754 makes a negative zero.
#[must_use]
pub fn same_number(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}
