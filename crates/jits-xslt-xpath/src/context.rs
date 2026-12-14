//! The evaluation context (§1): the documents, the context node, position
//! and size, and the namespaces, variables and functions an expression can
//! see, plus the limits that bound its work.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;

use jits_xslt_tree::{DocId, Document, DocumentStore, NodeKind, NodeRef, XML_NAMESPACE_URI};

use crate::error::XPathError;
use crate::functions::CoreFunctions;
use crate::value::{document_in, Value};

/// A namespace URI and a local name: the identity of a variable or a function
/// once its prefix is resolved. `namespace` is `None` for unprefixed names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExpandedName<'a> {
    /// The namespace URI, or `None` for no namespace.
    pub namespace: Option<&'a str>,
    /// The local part.
    pub local: &'a str,
}

/// Resolves the prefixes an expression uses (`p:name`, `p:*`, `$p:var`,
/// `p:func()`) to namespace URIs. In XSLT these are the namespaces in scope
/// on the stylesheet element that holds the expression.
///
/// Unprefixed names are never resolved: in XPath 1.0 they are always in no
/// namespace, whatever the default namespace is. The `xml` prefix is always
/// bound, even if the resolver does not know it.
pub trait NamespaceResolver {
    /// The namespace URI bound to `prefix`, or `None` if it is not declared.
    fn namespace_uri(&self, prefix: &str) -> Option<&str>;
}

/// Looks up the values of variables (`$name`).
pub trait VariableResolver {
    /// The value bound to `name`, or `None` if it has no binding.
    ///
    /// The nodes of a node-set must belong to documents in the store of the
    /// context the expression is evaluated with. The evaluator panics on a
    /// node from any other document, as it does on a [`NodeId`] past the end
    /// of its document.
    ///
    /// [`NodeId`]: jits_xslt_tree::NodeId
    fn variable(&self, name: ExpandedName<'_>) -> Option<&Value>;
}

/// Looks up functions by name. The core library (Step 2.5), the XSLT
/// functions (`key()`, `current()`, ...) and extension functions all plug in
/// through this trait.
pub trait FunctionResolver {
    /// The function called `name`, or `None` if there is none.
    fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction>;
}

/// A function that expressions can call.
pub trait XPathFunction {
    /// How many arguments it takes. The evaluator checks this before it
    /// evaluates the arguments, so `call` always gets an accepted number.
    fn arity(&self) -> Arity;

    /// Calls the function with its evaluated arguments.
    ///
    /// `ctx` is the context of the call: its node, position and size are
    /// those of the expression that contains the call. A node-set result does
    /// not have to be sorted; the evaluator sorts it. Its nodes must belong
    /// to documents in `ctx`'s store, as for [`VariableResolver::variable`].
    ///
    /// A function may evaluate other expressions with `ctx`; their steps and
    /// nesting count towards the evaluation that called it. One that does a
    /// lot of work of its own should count it with [`Context::charge`].
    ///
    /// # Errors
    ///
    /// Whatever the function reports, typically [`XPathError::TypeError`].
    fn call(&self, ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError>;
}

/// How many arguments a function takes: at least `min`, and at most `max`
/// (`None` for no upper limit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arity {
    /// The fewest arguments.
    pub min: usize,
    /// The most arguments, or `None` for no upper limit.
    pub max: Option<usize>,
}

impl Arity {
    /// Exactly `n` arguments.
    #[must_use]
    pub const fn exactly(n: usize) -> Self {
        Self {
            min: n,
            max: Some(n),
        }
    }

    /// From `min` to `max` arguments.
    #[must_use]
    pub const fn between(min: usize, max: usize) -> Self {
        Self {
            min,
            max: Some(max),
        }
    }

    /// `min` arguments or more.
    #[must_use]
    pub const fn at_least(min: usize) -> Self {
        Self { min, max: None }
    }

    /// Whether a call with `count` arguments is allowed.
    #[must_use]
    pub const fn accepts(self, count: usize) -> bool {
        count >= self.min
            && match self.max {
                Some(max) => count <= max,
                None => true,
            }
    }
}

/// The signature of a function written as a plain Rust `fn`.
pub type NativeFn = fn(&Context<'_>, Vec<Value>) -> Result<Value, XPathError>;

/// An [`XPathFunction`] made from an [`Arity`] and a plain `fn`, for functions
/// that need nothing but the context and their arguments. It can be a
/// `static`, so a resolver can hand out `&'static` references to it.
#[derive(Debug, Clone, Copy)]
pub struct NativeFunction {
    arity: Arity,
    call: NativeFn,
}

impl NativeFunction {
    /// A function that takes `arity` arguments and runs `call`.
    #[must_use]
    pub const fn new(arity: Arity, call: NativeFn) -> Self {
        Self { arity, call }
    }
}

impl XPathFunction for NativeFunction {
    fn arity(&self) -> Arity {
        self.arity
    }

    fn call(&self, ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
        (self.call)(ctx, args)
    }
}

/// A simple [`NamespaceResolver`]: a map from prefixes to namespace URIs.
#[derive(Debug, Clone, Default)]
pub struct Namespaces {
    map: HashMap<String, String>,
}

impl Namespaces {
    /// An empty map. The `xml` prefix still resolves.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds `prefix` to `uri`, replacing any earlier binding of `prefix`.
    pub fn insert(&mut self, prefix: &str, uri: &str) {
        self.map.insert(prefix.to_owned(), uri.to_owned());
    }
}

impl NamespaceResolver for Namespaces {
    fn namespace_uri(&self, prefix: &str) -> Option<&str> {
        self.map.get(prefix).map(String::as_str)
    }
}

/// A simple [`VariableResolver`]: a list of bindings.
#[derive(Debug, Clone, Default)]
pub struct Variables {
    bindings: Vec<(Option<String>, String, Value)>,
}

impl Variables {
    /// No bindings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the unprefixed variable `$name`, replacing any earlier binding.
    pub fn insert(&mut self, name: &str, value: Value) {
        self.bind(None, name, value);
    }

    /// Binds the variable with namespace URI `namespace` and local name
    /// `local`, which an expression refers to as `$p:local` for any prefix
    /// `p` bound to `namespace`.
    pub fn insert_ns(&mut self, namespace: &str, local: &str, value: Value) {
        self.bind(Some(namespace), local, value);
    }

    fn bind(&mut self, namespace: Option<&str>, local: &str, value: Value) {
        let key = ExpandedName { namespace, local };
        match self
            .bindings
            .iter_mut()
            .find(|(ns, l, _)| same_name(ns, l, key))
        {
            Some(binding) => binding.2 = value,
            None => self
                .bindings
                .push((namespace.map(str::to_owned), local.to_owned(), value)),
        }
    }
}

impl VariableResolver for Variables {
    fn variable(&self, name: ExpandedName<'_>) -> Option<&Value> {
        self.bindings
            .iter()
            .find(|(ns, l, _)| same_name(ns, l, name))
            .map(|(_, _, value)| value)
    }
}

fn same_name(namespace: &Option<String>, local: &str, name: ExpandedName<'_>) -> bool {
    namespace.as_deref() == name.namespace && local == name.local
}

/// Bounds on the work of one evaluation, so a hostile expression or document
/// gets an [`XPathError::EvalLimitExceeded`] instead of running for hours or
/// exhausting memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvalLimits {
    /// The most steps one call to `evaluate` may take. Evaluating an
    /// expression node or testing a predicate takes one step, each node an
    /// axis visits takes one, and building the string-value of a node takes
    /// one for each node of its subtree. Text costs steps too: every 8 bytes
    /// of a string-value, a string literal, a string copied from a variable
    /// or a string a function makes take one (see [`Context::charge_text`]).
    /// Functions can take more through [`Context::charge`].
    pub max_steps: u64,
    /// The most nodes one node-set may hold.
    pub max_node_set_size: usize,
    /// How deeply evaluations may nest. An expression node evaluated inside
    /// another is one level deeper, and so is a predicate being tested,
    /// because testing one passes through more of the evaluator's functions
    /// than any other kind of nesting. What a function evaluates with the
    /// context it was given counts on from the function call's level. Every
    /// level takes stack, so this keeps a deeply nested expression from
    /// overflowing it, however the expression was built.
    pub max_depth: usize,
}

impl EvalLimits {
    /// 100 million steps, about a hundred passes over the largest document
    /// `ParserLimits::secure_defaults` accepts; 10 million nodes per
    /// node-set, the same as libxml2's `XPATH_MAX_NODESET_LENGTH`; and 1,000
    /// levels of nesting. Anything [`parse`](crate::parse) accepts with its
    /// default limits nests at most 645 levels deep, and 1,000 levels of the
    /// most stack-hungry kind need about 1.4 MiB of stack in a debug build
    /// and 0.55 MiB in a release build on x86-64, under the 2 MiB Rust gives
    /// a spawned thread.
    #[must_use]
    pub const fn secure_defaults() -> Self {
        Self {
            max_steps: 100_000_000,
            max_node_set_size: 10_000_000,
            max_depth: 1_000,
        }
    }
}

impl Default for EvalLimits {
    fn default() -> Self {
        Self::secure_defaults()
    }
}

/// Resolves nothing. The default namespaces and variables of a [`Context`].
struct Nothing;

impl NamespaceResolver for Nothing {
    fn namespace_uri(&self, _prefix: &str) -> Option<&str> {
        None
    }
}

impl VariableResolver for Nothing {
    fn variable(&self, _name: ExpandedName<'_>) -> Option<&Value> {
        None
    }
}

static NOTHING: Nothing = Nothing;

/// The default functions of a [`Context`].
static CORE_FUNCTIONS: CoreFunctions = CoreFunctions;

/// What one evaluation has used so far, shared by every context derived from
/// the one `evaluate` was given.
#[derive(Debug, Default)]
pub(crate) struct Usage {
    steps: Cell<u64>,
    depth: Cell<usize>,
}

/// One level of nesting in the evaluation in progress, given back when it is
/// dropped, so the depth comes back down on every path out of a function,
/// errors included.
#[derive(Debug)]
pub(crate) struct Level<'a> {
    usage: Option<&'a Usage>,
}

impl Drop for Level<'_> {
    fn drop(&mut self) {
        if let Some(usage) = self.usage {
            usage.depth.set(usage.depth.get() - 1);
        }
    }
}

/// Everything an expression is evaluated against (§1): the documents, the
/// context node, the context position and size (both 1-based), the
/// namespaces, variables and functions in scope, and the limits.
///
/// The documents are a [`DocumentStore`]. [`Context::new`] takes a single
/// [`Document`], which is a store of one; [`Context::with_documents`] takes
/// any store, such as a [`DocumentPool`](jits_xslt_tree::DocumentPool), for
/// expressions that work across documents.
///
/// A `Context` is a handful of references and numbers, so it is `Copy`.
/// Build one with [`Context::new`] or [`Context::with_documents`] and the
/// `with_` methods:
///
/// ```
/// use jits_xslt_tree::{XmlParser, XmlRsParser};
/// use jits_xslt_xpath::{evaluate, parse, Context, Value, Variables};
///
/// let doc = XmlRsParser::with_secure_defaults().parse("<a><b/><b/></a>").unwrap();
/// let mut variables = Variables::new();
/// variables.insert("n", Value::Number(2.0));
/// let ctx = Context::new(&doc).with_variables(&variables);
///
/// let expr = parse("/a/b[$n]").unwrap();
/// let Value::NodeSet(nodes) = evaluate(&expr, &ctx).unwrap() else { panic!() };
/// assert_eq!(nodes.len(), 1);
/// ```
#[derive(Clone, Copy)]
pub struct Context<'a> {
    /// Every document the evaluation can reach.
    documents: &'a dyn DocumentStore,
    /// A node of a document in `documents`, as `with_documents` and
    /// `with_node` check.
    node: NodeRef,
    position: usize,
    size: usize,
    namespaces: &'a dyn NamespaceResolver,
    variables: &'a dyn VariableResolver,
    functions: &'a dyn FunctionResolver,
    limits: EvalLimits,
    /// What the evaluation in progress has used, shared with every context
    /// the evaluator derives from this one. `None` until `evaluate` starts
    /// counting.
    usage: Option<&'a Usage>,
}

impl<'a> Context<'a> {
    /// A context at the root of `document`, with position and size 1, no
    /// namespaces or variables, the core functions ([`CoreFunctions`]), and
    /// [`EvalLimits::secure_defaults`]. `document` is the only document, as
    /// [`DocId::PRIMARY`].
    #[must_use]
    pub fn new(document: &'a Document) -> Self {
        Self::at(document, NodeRef::primary(document.root()))
    }

    /// A context at `node`, which may be in any document of `documents`,
    /// with the same defaults as [`Context::new`]. An absolute path such as
    /// `/a` starts at the root of the context node's document.
    ///
    /// ```
    /// use jits_xslt_tree::{DocumentPool, NodeId, NodeRef, XmlParser, XmlRsParser};
    /// use jits_xslt_xpath::{evaluate, parse, Context};
    ///
    /// let parser = XmlRsParser::with_secure_defaults();
    /// let mut pool = DocumentPool::new();
    /// pool.add(parser.parse("<main/>").unwrap());
    /// let other = pool.add(parser.parse("<other>text</other>").unwrap());
    ///
    /// let ctx = Context::with_documents(&pool, NodeRef::new(other, NodeId::ROOT));
    /// let value = evaluate(&parse("/other").unwrap(), &ctx).unwrap();
    /// assert_eq!(value.to_string(&pool), "text");
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if `node` is not a node of a document in `documents`.
    #[must_use]
    pub fn with_documents(documents: &'a dyn DocumentStore, node: NodeRef) -> Self {
        check_node(documents, node);
        Self::at(documents, node)
    }

    fn at(documents: &'a dyn DocumentStore, node: NodeRef) -> Self {
        Self {
            documents,
            node,
            position: 1,
            size: 1,
            namespaces: &NOTHING,
            variables: &NOTHING,
            functions: &CORE_FUNCTIONS,
            limits: EvalLimits::secure_defaults(),
            usage: None,
        }
    }

    /// Sets the context node, which may be in any document of the context's
    /// store. For a context made with [`Context::new`], that is
    /// `NodeRef::primary(id)`.
    ///
    /// # Panics
    ///
    /// Panics if `node` is not a node of a document in the store.
    #[must_use]
    pub fn with_node(self, node: NodeRef) -> Self {
        check_node(self.documents, node);
        Self { node, ..self }
    }

    /// Sets the context position and size, as `position()` and `last()`
    /// return them.
    #[must_use]
    pub fn with_position(self, position: usize, size: usize) -> Self {
        Self {
            position,
            size,
            ..self
        }
    }

    /// Sets the namespace prefixes the expression can use.
    #[must_use]
    pub fn with_namespaces(self, namespaces: &'a dyn NamespaceResolver) -> Self {
        Self { namespaces, ..self }
    }

    /// Sets the variable bindings.
    #[must_use]
    pub fn with_variables(self, variables: &'a dyn VariableResolver) -> Self {
        Self { variables, ..self }
    }

    /// Sets the function library, in place of the core functions. A resolver
    /// that only adds functions can pass every other name on to
    /// [`CoreFunctions::find`].
    #[must_use]
    pub fn with_functions(self, functions: &'a dyn FunctionResolver) -> Self {
        Self { functions, ..self }
    }

    /// Sets the evaluation limits.
    #[must_use]
    pub fn with_limits(self, limits: EvalLimits) -> Self {
        Self { limits, ..self }
    }

    /// The context node's document.
    ///
    /// # Panics
    ///
    /// Panics if the store does not hold it. [`Context::with_documents`] and
    /// [`Context::with_node`] rule that out; inside an evaluation it can only
    /// happen at a node that a variable or a function took from a document
    /// outside the store.
    #[must_use]
    pub fn document(&self) -> &'a Document {
        document_in(self.documents, self.node.doc)
    }

    /// The document with id `id`, if the context's store holds one.
    #[must_use]
    pub fn document_of(&self, id: DocId) -> Option<&'a Document> {
        self.documents.document(id)
    }

    /// Every document the evaluation can reach.
    #[must_use]
    pub fn documents(&self) -> &'a dyn DocumentStore {
        self.documents
    }

    /// The context node.
    #[must_use]
    pub fn node(&self) -> NodeRef {
        self.node
    }

    /// The context position, from 1. `position()` returns it.
    #[must_use]
    pub fn position(&self) -> usize {
        self.position
    }

    /// The context size. `last()` returns it.
    #[must_use]
    pub fn size(&self) -> usize {
        self.size
    }

    /// The evaluation limits.
    #[must_use]
    pub fn limits(&self) -> EvalLimits {
        self.limits
    }

    /// The namespace URI bound to `prefix`. The `xml` prefix is always bound
    /// to `http://www.w3.org/XML/1998/namespace`.
    #[must_use]
    pub fn namespace_uri(&self, prefix: &str) -> Option<&'a str> {
        resolve_prefix(self.namespaces, prefix)
    }

    /// The value of the variable `name`, if it has one.
    #[must_use]
    pub fn variable(&self, name: ExpandedName<'_>) -> Option<&'a Value> {
        self.variables.variable(name)
    }

    /// The function called `name`, if there is one.
    #[must_use]
    pub fn function(&self, name: ExpandedName<'_>) -> Option<&'a dyn XPathFunction> {
        self.functions.function(name)
    }

    /// Counts `steps` against [`EvalLimits::max_steps`]. Functions that do a
    /// lot of work per call should use it, so a hostile expression cannot
    /// make them run unbounded. Outside `evaluate` nothing is counted.
    ///
    /// # Errors
    ///
    /// [`XPathError::EvalLimitExceeded`] once the evaluation has taken more
    /// than `max_steps` steps.
    pub fn charge(&self, steps: u64) -> Result<(), XPathError> {
        let Some(usage) = self.usage else {
            return Ok(());
        };
        let total = usage.steps.get().saturating_add(steps);
        usage.steps.set(total);
        if total > self.limits.max_steps {
            Err(XPathError::EvalLimitExceeded {
                what: "steps",
                max: self.limits.max_steps,
            })
        } else {
            Ok(())
        }
    }

    /// Counts `bytes` of text copied or made against
    /// [`EvalLimits::max_steps`]: one step per 8 bytes, rounded up. 8 bytes
    /// is the size of one node in a node-set, so a step pays for about the
    /// same memory whether it goes to nodes or to text, and the step limit
    /// bounds both. The evaluator counts the text it copies itself; a
    /// function that makes a new string should count it too.
    ///
    /// # Errors
    ///
    /// [`XPathError::EvalLimitExceeded`] once the evaluation has taken more
    /// than `max_steps` steps.
    pub fn charge_text(&self, bytes: usize) -> Result<(), XPathError> {
        self.charge(bytes.div_ceil(8) as u64)
    }

    /// The string-value of `node` (§5), counted against `max_steps`: one step
    /// for each node of its subtree, and one for every 8 bytes of the
    /// result.
    ///
    /// # Errors
    ///
    /// [`XPathError::EvalLimitExceeded`] when the step limit is reached.
    ///
    /// # Panics
    ///
    /// Panics if `node` belongs to no document in the context's store.
    pub fn string_value(&self, node: NodeRef) -> Result<String, XPathError> {
        let doc = document_in(self.documents, node.doc);
        let nodes = match doc.kind(node.node) {
            NodeKind::Root | NodeKind::Element => doc.subtree_end(node.node).0 - node.node.0,
            _ => 1,
        };
        // The nodes first, so a runaway expression stops before it copies.
        self.charge(u64::from(nodes))?;
        let text = doc.string_value(node.node);
        self.charge_text(text.len())?;
        Ok(text)
    }

    /// XPath `string()` of `value`, counted against `max_steps`, including
    /// the copy of a string.
    ///
    /// # Errors
    ///
    /// [`XPathError::EvalLimitExceeded`] when the step limit is reached.
    pub fn string(&self, value: &Value) -> Result<String, XPathError> {
        match value {
            Value::NodeSet(nodes) => match nodes.first() {
                Some(&first) => self.string_value(first),
                None => Ok(String::new()),
            },
            Value::String(text) => {
                self.charge_text(text.len())?;
                Ok(text.clone())
            }
            other => Ok(other.to_string(self.documents)),
        }
    }

    /// XPath `number()` of `value`, counted against `max_steps`.
    ///
    /// # Errors
    ///
    /// [`XPathError::EvalLimitExceeded`] when the step limit is reached.
    pub fn number(&self, value: &Value) -> Result<f64, XPathError> {
        match value {
            Value::NodeSet(_) => Ok(crate::value::string_to_number(&self.string(value)?)),
            other => Ok(other.to_number(self.documents)),
        }
    }

    /// The namespace resolver, for preparing node tests.
    pub(crate) fn namespace_resolver(&self) -> &'a dyn NamespaceResolver {
        self.namespaces
    }

    /// The same context with another focus, for predicates. (It takes
    /// `&self`, not `self` like the public `with_` methods, so the evaluator
    /// does not keep a copy of the whole context in its stack frame.)
    pub(crate) fn with_focus(&self, node: NodeRef, position: usize, size: usize) -> Self {
        Self {
            node,
            position,
            size,
            ..*self
        }
    }

    /// This context, counting in `usage` unless it already counts for an
    /// evaluation in progress (a function that evaluates another expression
    /// keeps the caller's count and depth).
    pub(crate) fn counting_in<'b>(&self, usage: &'b Usage) -> Context<'b>
    where
        'a: 'b,
    {
        Context {
            usage: Some(self.usage.unwrap_or(usage)),
            ..*self
        }
    }

    /// Starts evaluating something nested: one step, and one level deeper
    /// until the returned [`Level`] is dropped. On an error nothing has
    /// changed but the step count.
    pub(crate) fn enter(&self) -> Result<Level<'a>, Box<XPathError>> {
        self.charge(1)?;
        if let Some(usage) = self.usage {
            let depth = usage.depth.get() + 1;
            if depth > self.limits.max_depth {
                return Err(Box::new(XPathError::EvalLimitExceeded {
                    what: "levels of nesting",
                    max: self.limits.max_depth as u64,
                }));
            }
            usage.depth.set(depth);
        }
        Ok(Level { usage: self.usage })
    }
}

impl fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("node", &self.node)
            .field("position", &self.position)
            .field("size", &self.size)
            .field("limits", &self.limits)
            .field("steps", &self.usage.map(|usage| usage.steps.get()))
            .field("depth", &self.usage.map(|usage| usage.depth.get()))
            .finish_non_exhaustive()
    }
}

/// Panics unless `node` is a node of a document in `documents`.
fn check_node(documents: &dyn DocumentStore, node: NodeRef) {
    let doc = document_in(documents, node.doc);
    assert!(
        doc.get(node.node).is_some(),
        "{:?} is not a node of {:?}",
        node.node,
        node.doc
    );
}

/// Resolves `prefix` with `namespaces`, falling back to the built-in binding
/// of `xml`.
pub(crate) fn resolve_prefix<'n>(
    namespaces: &'n dyn NamespaceResolver,
    prefix: &str,
) -> Option<&'n str> {
    namespaces
        .namespace_uri(prefix)
        .or_else(|| (prefix == "xml").then_some(XML_NAMESPACE_URI))
}

#[cfg(test)]
mod tests {
    use jits_xslt_tree::{DocumentPool, NodeId, XmlParser, XmlRsParser};

    use super::*;

    #[test]
    fn arity_accepts_its_range() {
        assert!(Arity::exactly(0).accepts(0));
        assert!(!Arity::exactly(0).accepts(1));
        assert!(Arity::between(2, 3).accepts(3));
        assert!(!Arity::between(2, 3).accepts(1));
        assert!(Arity::at_least(2).accepts(200));
        assert!(!Arity::at_least(2).accepts(1));
    }

    #[test]
    fn the_xml_prefix_is_always_bound() {
        let doc = Document::default();
        let ctx = Context::new(&doc);
        assert_eq!(ctx.namespace_uri("xml"), Some(XML_NAMESPACE_URI));
        assert_eq!(ctx.namespace_uri("a"), None);

        let mut namespaces = Namespaces::new();
        namespaces.insert("a", "urn:a");
        let ctx = ctx.with_namespaces(&namespaces);
        assert_eq!(ctx.namespace_uri("a"), Some("urn:a"));
        assert_eq!(ctx.namespace_uri("xml"), Some(XML_NAMESPACE_URI));
    }

    #[test]
    fn variables_replace_earlier_bindings_and_keep_namespaces_apart() {
        let mut variables = Variables::new();
        variables.insert("x", Value::Number(1.0));
        variables.insert("x", Value::Number(2.0));
        variables.insert_ns("urn:a", "x", Value::Number(3.0));
        let plain = ExpandedName {
            namespace: None,
            local: "x",
        };
        let in_a = ExpandedName {
            namespace: Some("urn:a"),
            local: "x",
        };
        assert_eq!(variables.variable(plain), Some(&Value::Number(2.0)));
        assert_eq!(variables.variable(in_a), Some(&Value::Number(3.0)));
    }

    #[test]
    fn nothing_is_counted_outside_an_evaluation() {
        let doc = Document::default();
        let ctx = Context::new(&doc).with_limits(EvalLimits {
            max_steps: 0,
            max_node_set_size: 0,
            max_depth: 0,
        });
        assert_eq!(ctx.charge(1_000), Ok(()));
        assert!(ctx.enter().is_ok());

        let usage = Usage::default();
        let counting = ctx.counting_in(&usage);
        assert_eq!(
            counting.charge(1),
            Err(XPathError::EvalLimitExceeded {
                what: "steps",
                max: 0
            })
        );
        assert_eq!(usage.steps.get(), 1);
    }

    #[test]
    fn depth_goes_back_down_and_a_failed_enter_changes_nothing() {
        let doc = Document::default();
        let ctx = Context::new(&doc).with_limits(EvalLimits {
            max_depth: 2,
            ..EvalLimits::secure_defaults()
        });
        let usage = Usage::default();
        let ctx = ctx.counting_in(&usage);
        let first = ctx.enter().unwrap();
        let second = ctx.enter().unwrap();
        assert_eq!(
            *ctx.enter().unwrap_err(),
            XPathError::EvalLimitExceeded {
                what: "levels of nesting",
                max: 2
            }
        );
        assert_eq!(usage.depth.get(), 2);
        drop(second);
        drop(first);
        assert_eq!(usage.depth.get(), 0);
        // A nested evaluation keeps counting where the outer one is.
        let inner = Usage::default();
        assert!(std::ptr::eq(ctx.counting_in(&inner).usage.unwrap(), &usage));
        assert_eq!(usage.steps.get(), 3);
    }

    #[test]
    fn a_context_finds_the_documents_of_its_nodes() {
        let doc = Document::default();
        let ctx = Context::new(&doc);
        assert_eq!(ctx.node(), NodeRef::primary(NodeId::ROOT));
        assert!(std::ptr::eq(ctx.document(), &doc));
        assert!(std::ptr::eq(ctx.document_of(DocId::PRIMARY).unwrap(), &doc));
        assert!(ctx.document_of(DocId(1)).is_none());

        let parser = XmlRsParser::with_secure_defaults();
        let mut pool = DocumentPool::new();
        let main = pool.add(parser.parse("<main/>").unwrap());
        let other = pool.add(parser.parse("<other/>").unwrap());
        let in_other = NodeRef::new(other, NodeId(1));
        let ctx = Context::with_documents(&pool, in_other);
        assert_eq!(ctx.node(), in_other);
        assert!(std::ptr::eq(ctx.document(), pool.document(other).unwrap()));
        // Moving the context node moves `document()` with it.
        let ctx = ctx.with_node(NodeRef::new(main, NodeId(1)));
        assert!(std::ptr::eq(ctx.document(), pool.document(main).unwrap()));
        assert!(std::ptr::eq(
            ctx.document_of(other).unwrap(),
            pool.document(other).unwrap()
        ));
    }

    #[test]
    #[should_panic(expected = "DocId(1) is not in the document store")]
    fn a_context_node_in_a_document_outside_the_store_is_refused() {
        let doc = Document::default();
        let _ = Context::new(&doc).with_node(NodeRef::new(DocId(1), NodeId::ROOT));
    }

    #[test]
    #[should_panic(expected = "NodeId(9) is not a node of DocId(0)")]
    fn a_context_node_past_the_end_of_its_document_is_refused() {
        let doc = Document::default();
        let _ = Context::with_documents(&doc, NodeRef::primary(NodeId(9)));
    }
}
