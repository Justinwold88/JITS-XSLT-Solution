//! The evaluator: computes the [`Value`] of an [`Expr`] against a
//! [`Context`] (XPath 1.0 §2 to §4).
//!
//! Every node-set it builds is in document order without duplicates, so
//! steps and unions finish with `sort_unstable` and `dedup`. Predicates count
//! positions in axis order: nearest first on reverse axes, document order
//! everywhere else (§2.4, §3.3).
//!
//! Nodes are [`NodeRef`]s, so a node-set can hold nodes of several documents
//! (XSLT's `document()` brings them in). A location path starts at the root
//! of the context node's document, and each step walks the axis in the
//! document of the node it starts from.
//!
//! Work is counted against [`EvalLimits`](crate::EvalLimits): one step per
//! expression node evaluated and per predicate tested, one per node an axis
//! visits, one per node scanned to build a string-value, and one per 8 bytes
//! of text copied (string-values, literals, strings from variables). A
//! collection of nodes that grows past `max_node_set_size` is deduplicated,
//! and if it is still too large the evaluation stops; so does a function
//! that returns a node-set that large.
//!
//! `eval` reaches nested expressions through the functions below, so every
//! level of nesting puts several of their frames on the stack. As in the
//! parser, those frames are kept small: errors travel boxed, `eval` only
//! dispatches, each kind of expression has a function of its own, and the
//! work done once the nested values are back (operators, sorting, building
//! errors) happens in separate functions whose frames are gone before the
//! next level starts. The deepest expressions the parser accepts by default
//! need about 0.7 MiB of stack in a debug build and 0.3 MiB in a release
//! build on x86-64. `EvalLimits::max_depth` bounds the nesting of trees built
//! some other way.

use std::collections::HashSet;

use jits_xslt_tree::{DocId, Document, NodeId, NodeKind, NodeRef};

use crate::ast::{Axis, BinaryOp, Expr, LocationPath, QName, Step};
use crate::axes::{axis_nodes, NodeMatcher};
use crate::context::{Context, ExpandedName, Usage, XPathFunction};
use crate::error::XPathError;
use crate::value::{document_in, string_to_number, Value};

/// Errors travel boxed inside the evaluator, as in the parser: with the
/// 64-byte `XPathError` inline, every `Result` held in the recursive frames
/// below would be twice as big. `?` boxes an `XPathError` from the public
/// `Context` methods on the way through.
type Evaluated<T> = Result<T, Box<XPathError>>;

/// Evaluates `expr` against `ctx`.
///
/// Each call counts its steps and nesting from zero, except when a function
/// calls it with the context it was given: then the work counts towards the
/// evaluation that called the function.
///
/// # Errors
///
/// The evaluation errors of [`XPathError`]: undefined variables, unknown
/// functions, wrong argument counts, type errors, undeclared prefixes, and
/// [`XPathError::EvalLimitExceeded`] when `ctx`'s limits are reached.
pub fn evaluate(expr: &Expr, ctx: &Context<'_>) -> Result<Value, XPathError> {
    let usage = Usage::default();
    eval(expr, &ctx.counting_in(&usage)).map_err(|err| *err)
}

/// Evaluates one expression node: one step, and one level of nesting while
/// it lasts.
fn eval(expr: &Expr, ctx: &Context<'_>) -> Evaluated<Value> {
    let _level = ctx.enter()?;
    match expr {
        Expr::Or(operands) => or(operands, ctx),
        Expr::And(operands) => and(operands, ctx),
        Expr::Binary(op, left, right) => binary(*op, left, right, ctx),
        Expr::Negate(operand) => negate(operand, ctx),
        Expr::Union(members) => union(members, ctx),
        Expr::Path(path) => location_path(path, ctx),
        Expr::Filter {
            primary,
            predicates,
            tail,
        } => filter(primary, predicates, tail.as_ref(), ctx),
        Expr::Variable(name) => variable(name, ctx),
        Expr::Literal(text) => literal(text, ctx),
        Expr::Number(n) => Ok(Value::Number(*n)),
        Expr::FunctionCall { name, args } => function_call(name, args, ctx),
    }
}

// ----- location paths, steps and predicates (§2) ----------------------------

/// A location path (§2): its steps one after another, from the root of the
/// context node's document or from the context node.
fn location_path(path: &LocationPath, ctx: &Context<'_>) -> Evaluated<Value> {
    let start = if path.absolute {
        NodeRef::new(ctx.node().doc, NodeId::ROOT)
    } else {
        ctx.node()
    };
    let mut nodes = vec![start];
    for step in &path.steps {
        nodes = step_nodes(&nodes, step, ctx)?;
    }
    Ok(Value::NodeSet(nodes))
}

/// One location step from every node of `input` (§2.1): the nodes on the
/// axis that pass the node test, filtered by the predicates separately for
/// each input node, then merged into document order.
fn step_nodes(input: &[NodeRef], step: &Step, ctx: &Context<'_>) -> Evaluated<Vec<NodeRef>> {
    // Prepared for the context node's document first, even for an empty
    // input, so an undeclared prefix is always reported.
    let mut test = StepTest::new(step, ctx.node().doc, ctx)?;
    // Without predicates, an input node inside the subtree of an earlier one
    // adds no new descendants. Skipping it keeps `a//b` linear when `a`
    // elements nest.
    let skip_nested = step.predicates.is_empty()
        && matches!(step.axis, Axis::Descendant | Axis::DescendantOrSelf);
    let mut covered_until = NodeRef::primary(NodeId::ROOT);
    let mut out = Collector::new(ctx);
    for &node in input {
        test.prepare_for(node.doc, step, ctx)?;
        if skip_nested && is_covered(node, test.document, &mut covered_until) {
            continue;
        }
        let mut candidates = axis_matches(step.axis, node, &test, ctx)?;
        for predicate in &step.predicates {
            candidates = apply_predicate(candidates, predicate, ctx)?;
        }
        out.add(candidates, ctx)?;
    }
    out.finish(ctx)
}

/// For the descendant shortcut: whether `node` is inside a subtree already
/// walked. `covered_until` is the first node after those subtrees; a node of
/// a later document always comes after it. If `node` is not covered, its own
/// subtree is added. An attribute or namespace node is never a descendant,
/// so it is never covered.
fn is_covered(node: NodeRef, doc: &Document, covered_until: &mut NodeRef) -> bool {
    let is_attribute_like = matches!(
        doc.kind(node.node),
        NodeKind::Attribute | NodeKind::Namespace
    );
    if node < *covered_until && !is_attribute_like {
        return true;
    }
    let end = NodeRef::new(node.doc, doc.subtree_end(node.node));
    *covered_until = (*covered_until).max(end);
    false
}

/// A step's node test, prepared for the names of one document. Every
/// document interns its own names, so the test is prepared again when the
/// input moves on to another document; the input is sorted, so that happens
/// once per document.
struct StepTest<'a> {
    doc: DocId,
    document: &'a Document,
    matcher: NodeMatcher,
}

impl<'a> StepTest<'a> {
    fn new(step: &Step, doc: DocId, ctx: &Context<'a>) -> Evaluated<Self> {
        let document = document_in(ctx.documents(), doc);
        let matcher = NodeMatcher::new(
            document,
            step.axis,
            &step.node_test,
            ctx.namespace_resolver(),
        )?;
        Ok(Self {
            doc,
            document,
            matcher,
        })
    }

    /// Prepares the test for the document `doc`, unless it already is.
    fn prepare_for(&mut self, doc: DocId, step: &Step, ctx: &Context<'a>) -> Evaluated<()> {
        if doc != self.doc {
            *self = Self::new(step, doc, ctx)?;
        }
        Ok(())
    }
}

/// The nodes on `axis` from `node` that pass the node test, in axis order.
/// Each node the axis visits is one step.
fn axis_matches(
    axis: Axis,
    node: NodeRef,
    test: &StepTest<'_>,
    ctx: &Context<'_>,
) -> Evaluated<Vec<NodeRef>> {
    let doc = test.document;
    let mut visited = 0;
    let mut matches = Vec::new();
    for id in axis_nodes(doc, axis, node.node) {
        visited += 1;
        if test.matcher.matches(doc, id) {
            matches.push(NodeRef::new(node.doc, id));
        }
    }
    ctx.charge(visited)?;
    Ok(matches)
}

/// Keeps the nodes for which `predicate` is true (§2.4). Positions count
/// from 1 in the order of `nodes`.
fn apply_predicate(
    nodes: Vec<NodeRef>,
    predicate: &Expr,
    ctx: &Context<'_>,
) -> Evaluated<Vec<NodeRef>> {
    // `[2]` picks one node without evaluating anything per node.
    if let Expr::Number(n) = predicate {
        return pick(nodes, *n, ctx);
    }
    // Testing a predicate is a level of its own (see `EvalLimits::max_depth`).
    let _level = ctx.enter()?;
    let size = nodes.len();
    let mut kept = Vec::new();
    for (index, &node) in nodes.iter().enumerate() {
        let position = index + 1;
        let value = eval(predicate, &ctx.with_focus(node, position, size))?;
        if keeps(&value, position) {
            kept.push(node);
        }
    }
    Ok(kept)
}

/// `[n]` for a number `n`: the node at position `n`, if there is one. It
/// counts as the one step evaluating `n` would take.
fn pick(nodes: Vec<NodeRef>, n: f64, ctx: &Context<'_>) -> Evaluated<Vec<NodeRef>> {
    ctx.charge(1)?;
    let in_range = n >= 1.0 && n.fract() == 0.0 && n <= nodes.len() as f64;
    Ok(if in_range {
        vec![nodes[n as usize - 1]]
    } else {
        Vec::new()
    })
}

/// Whether a predicate's value keeps the node at `position`: a number must
/// equal the position, any other value is converted with `boolean()`.
fn keeps(value: &Value, position: usize) -> bool {
    match value {
        Value::Number(n) => *n == position as f64,
        other => other.to_boolean(),
    }
}

/// `primary[p1][p2]/tail` (§3.3). Predicates on a filter expression count in
/// document order, whatever axis built the node-set, so
/// `(preceding-sibling::*)[1]` is the first sibling, not the nearest.
fn filter(
    primary: &Expr,
    predicates: &[Expr],
    tail: Option<&LocationPath>,
    ctx: &Context<'_>,
) -> Evaluated<Value> {
    let value = eval(primary, ctx)?;
    if predicates.is_empty() && tail.is_none() {
        return Ok(value);
    }
    let mut nodes = filtered_node_set(value, predicates.is_empty())?;
    for predicate in predicates {
        nodes = apply_predicate(nodes, predicate, ctx)?;
    }
    for step in tail.map_or(&[][..], |path| &path.steps) {
        nodes = step_nodes(&nodes, step, ctx)?;
    }
    Ok(Value::NodeSet(nodes))
}

/// The value before a filter's `[` or `/`, which must be a node-set.
fn filtered_node_set(value: Value, only_a_path_follows: bool) -> Evaluated<Vec<NodeRef>> {
    let what = if only_a_path_follows {
        "the expression before '/'"
    } else {
        "the expression before '['"
    };
    node_set(value, what)
}

/// `a | b | ...` (§3.3): every operand must be a node-set.
fn union(members: &[Expr], ctx: &Context<'_>) -> Evaluated<Value> {
    let mut merged = Collector::new(ctx);
    for member in members {
        let value = eval(member, ctx)?;
        merged.add_operand(value, ctx)?;
    }
    merged.finish(ctx).map(Value::NodeSet)
}

/// Collects the nodes of a step or a union, which may hold duplicates until
/// [`finish`](Self::finish) sorts them into document order. Once it holds
/// more than `compact_at` ids it sorts and deduplicates them early, and if
/// it still holds more than `max_node_set_size` nodes, that is an error.
/// The threshold then doubles with the collection, so sorting stays cheap.
struct Collector {
    nodes: Vec<NodeRef>,
    compact_at: usize,
}

impl Collector {
    fn new(ctx: &Context<'_>) -> Self {
        Self {
            nodes: Vec::new(),
            compact_at: ctx.limits().max_node_set_size,
        }
    }

    fn add(&mut self, mut nodes: Vec<NodeRef>, ctx: &Context<'_>) -> Evaluated<()> {
        self.nodes.append(&mut nodes);
        if self.nodes.len() <= self.compact_at {
            return Ok(());
        }
        let max = ctx.limits().max_node_set_size;
        self.nodes.sort_unstable();
        self.nodes.dedup();
        if self.nodes.len() > max {
            return Err(too_many_nodes(max));
        }
        self.compact_at = max.max(self.nodes.len().saturating_mul(2));
        Ok(())
    }

    /// Adds one operand of `|`. Copying its nodes in is one step per node.
    fn add_operand(&mut self, value: Value, ctx: &Context<'_>) -> Evaluated<()> {
        let nodes = node_set(value, "each operand of '|'")?;
        ctx.charge(nodes.len() as u64)?;
        self.add(nodes, ctx)
    }

    /// The nodes in document order without duplicates, checked against
    /// `max_node_set_size`.
    fn finish(mut self, ctx: &Context<'_>) -> Evaluated<Vec<NodeRef>> {
        self.nodes.sort_unstable();
        self.nodes.dedup();
        let max = ctx.limits().max_node_set_size;
        if self.nodes.len() > max {
            return Err(too_many_nodes(max));
        }
        Ok(self.nodes)
    }
}

/// The error for a node-set larger than `max_node_set_size`.
pub(crate) fn too_many_nodes(max: usize) -> Box<XPathError> {
    Box::new(XPathError::EvalLimitExceeded {
        what: "nodes in one node-set",
        max: max as u64,
    })
}

/// The nodes of `value`, or a type error naming `what` had to be a node-set.
fn node_set(value: Value, what: &str) -> Evaluated<Vec<NodeRef>> {
    match value {
        Value::NodeSet(nodes) => Ok(nodes),
        other => Err(Box::new(XPathError::TypeError {
            context: what.to_owned(),
            expected: "a node-set",
            found: other.type_name(),
        })),
    }
}

// ----- `or`, `and` and arithmetic (§3.4, §3.5) ------------------------------

/// `a or b or ...`, stopping at the first operand that is true.
fn or(operands: &[Expr], ctx: &Context<'_>) -> Evaluated<Value> {
    for operand in operands {
        if eval(operand, ctx)?.to_boolean() {
            return Ok(Value::Boolean(true));
        }
    }
    Ok(Value::Boolean(false))
}

/// `a and b and ...`, stopping at the first operand that is false.
fn and(operands: &[Expr], ctx: &Context<'_>) -> Evaluated<Value> {
    for operand in operands {
        if !eval(operand, ctx)?.to_boolean() {
            return Ok(Value::Boolean(false));
        }
    }
    Ok(Value::Boolean(true))
}

/// `-operand`.
fn negate(operand: &Expr, ctx: &Context<'_>) -> Evaluated<Value> {
    let value = eval(operand, ctx)?;
    negative(&value, ctx)
}

/// `-value`, once the operand is back. (A function of its own so `negate`
/// keeps a small frame while the operand is evaluated; `operate` and `call`
/// are split off for the same reason.)
fn negative(value: &Value, ctx: &Context<'_>) -> Evaluated<Value> {
    Ok(Value::Number(-ctx.number(value)?))
}

/// A binary operator: both operands, left first, then [`operate`].
fn binary(op: BinaryOp, left: &Expr, right: &Expr, ctx: &Context<'_>) -> Evaluated<Value> {
    let left = eval(left, ctx)?;
    let right = eval(right, ctx)?;
    operate(op, &left, &right, ctx)
}

/// Applies a binary operator to the values of its operands.
fn operate(op: BinaryOp, left: &Value, right: &Value, ctx: &Context<'_>) -> Evaluated<Value> {
    let arithmetic: fn(f64, f64) -> f64 = match op {
        BinaryOp::Add => |a, b| a + b,
        BinaryOp::Subtract => |a, b| a - b,
        BinaryOp::Multiply => |a, b| a * b,
        // IEEE 754: 1 div 0 is Infinity, 0 div 0 is NaN.
        BinaryOp::Divide => |a, b| a / b,
        // Truncated remainder, with the sign of the dividend: 5 mod -2 is 1
        // and -5 mod 2 is -1, which is what Rust's `%` does.
        BinaryOp::Modulo => |a, b| a % b,
        BinaryOp::Equal
        | BinaryOp::NotEqual
        | BinaryOp::Less
        | BinaryOp::LessEqual
        | BinaryOp::Greater
        | BinaryOp::GreaterEqual => return compare(op, left, right, ctx).map(Value::Boolean),
    };
    Ok(Value::Number(arithmetic(
        ctx.number(left)?,
        ctx.number(right)?,
    )))
}

// ----- variables and function calls (§3.1, §3.2) ----------------------------

/// A string literal: a copy of its text, which costs steps like any other
/// text, so a long literal in a predicate cannot be copied for free once per
/// node.
fn literal(text: &str, ctx: &Context<'_>) -> Evaluated<Value> {
    ctx.charge_text(text.len())?;
    Ok(Value::String(text.to_owned()))
}

/// `$name`: a copy of the variable's value.
fn variable(name: &QName, ctx: &Context<'_>) -> Evaluated<Value> {
    let namespace = namespace_of(name, ctx)?;
    let value = ctx
        .variable(ExpandedName {
            namespace,
            local: &name.local,
        })
        .ok_or_else(|| {
            Box::new(XPathError::UndefinedVariable {
                name: name.to_string(),
            })
        })?;
    // Copying a large node-set or string is work too.
    match value {
        Value::NodeSet(nodes) => ctx.charge(nodes.len() as u64)?,
        Value::String(text) => ctx.charge_text(text.len())?,
        Value::Boolean(_) | Value::Number(_) => {}
    }
    Ok(sorted(value.clone()))
}

/// Looks the function up and checks the number of arguments, then
/// evaluates them in order and calls it.
fn function_call(name: &QName, args: &[Expr], ctx: &Context<'_>) -> Evaluated<Value> {
    let function = find_function(name, args.len(), ctx)?;
    let mut values = Vec::with_capacity(args.len());
    for arg in args {
        values.push(eval(arg, ctx)?);
    }
    call(function, values, ctx)
}

/// Calls `function` with the evaluated arguments. A node-set it returns is
/// put in document order and held to `max_node_set_size`, like every other.
fn call(function: &dyn XPathFunction, args: Vec<Value>, ctx: &Context<'_>) -> Evaluated<Value> {
    let value = sorted(function.call(ctx, args)?);
    let max = ctx.limits().max_node_set_size;
    match value {
        Value::NodeSet(nodes) if nodes.len() > max => Err(too_many_nodes(max)),
        value => Ok(value),
    }
}

/// The function called `name`, if it takes `count` arguments.
fn find_function<'a>(
    name: &QName,
    count: usize,
    ctx: &Context<'a>,
) -> Evaluated<&'a dyn XPathFunction> {
    let namespace = namespace_of(name, ctx)?;
    let function = ctx
        .function(ExpandedName {
            namespace,
            local: &name.local,
        })
        .ok_or_else(|| {
            Box::new(XPathError::UnknownFunction {
                name: name.to_string(),
            })
        })?;
    let arity = function.arity();
    if !arity.accepts(count) {
        return Err(Box::new(XPathError::InvalidArity {
            name: name.to_string(),
            min: arity.min,
            max: arity.max,
            found: count,
        }));
    }
    Ok(function)
}

/// The namespace URI of a prefixed name, or `None` for an unprefixed one.
fn namespace_of<'a>(name: &QName, ctx: &Context<'a>) -> Evaluated<Option<&'a str>> {
    match &name.prefix {
        None => Ok(None),
        Some(prefix) => ctx.namespace_uri(prefix).map(Some).ok_or_else(|| {
            Box::new(XPathError::UndeclaredNamespacePrefix {
                prefix: prefix.clone(),
            })
        }),
    }
}

/// Puts a node-set from a variable or a function into document order.
fn sorted(value: Value) -> Value {
    match value {
        Value::NodeSet(nodes) => Value::node_set(nodes),
        other => other,
    }
}

// ----- comparisons (§3.4) ---------------------------------------------------

/// `=`, `!=`, `<`, `<=`, `>` and `>=` (§3.4).
///
/// A comparison with a node-set is true if it is true for at least one node,
/// so `item != 'x'` means "some item is not 'x'", which is not the same as
/// `not(item = 'x')`. A node-set compared with a boolean is converted to a
/// boolean first.
fn compare(op: BinaryOp, left: &Value, right: &Value, ctx: &Context<'_>) -> Evaluated<bool> {
    match (left, right) {
        (Value::NodeSet(nodes), other) => compare_node_set(op, nodes, other, ctx),
        // `x < nodes` is `nodes > x`: keep the node-set on the left.
        (other, Value::NodeSet(nodes)) => compare_node_set(mirror(op), nodes, other, ctx),
        _ => Ok(compare_values(op, left, right, ctx)),
    }
}

/// The operator that gives the same result with the operands swapped.
fn mirror(op: BinaryOp) -> BinaryOp {
    match op {
        BinaryOp::Less => BinaryOp::Greater,
        BinaryOp::LessEqual => BinaryOp::GreaterEqual,
        BinaryOp::Greater => BinaryOp::Less,
        BinaryOp::GreaterEqual => BinaryOp::LessEqual,
        other => other,
    }
}

/// Compares two values that are not node-sets. `=` and `!=` compare as
/// booleans if either is a boolean, else as numbers if either is a number,
/// else as strings. The other four always compare as numbers.
fn compare_values(op: BinaryOp, left: &Value, right: &Value, ctx: &Context<'_>) -> bool {
    let docs = ctx.documents();
    match op {
        BinaryOp::Equal | BinaryOp::NotEqual => {
            let either = |is: fn(&Value) -> bool| is(left) || is(right);
            let equal = if either(|v| matches!(v, Value::Boolean(_))) {
                left.to_boolean() == right.to_boolean()
            } else if either(|v| matches!(v, Value::Number(_))) {
                left.to_number(docs) == right.to_number(docs)
            } else {
                left.to_string(docs) == right.to_string(docs)
            };
            // For numbers too: IEEE 754 makes `NaN != NaN` true.
            equal == (op == BinaryOp::Equal)
        }
        _ => compare_numbers(op, left.to_number(docs), right.to_number(docs)),
    }
}

fn compare_numbers(op: BinaryOp, a: f64, b: f64) -> bool {
    match op {
        BinaryOp::Equal => a == b,
        BinaryOp::NotEqual => a != b,
        BinaryOp::Less => a < b,
        BinaryOp::LessEqual => a <= b,
        BinaryOp::Greater => a > b,
        BinaryOp::GreaterEqual => a >= b,
        _ => false,
    }
}

/// `nodes op other`, true if it holds for at least one node.
fn compare_node_set(
    op: BinaryOp,
    nodes: &[NodeRef],
    other: &Value,
    ctx: &Context<'_>,
) -> Evaluated<bool> {
    match other {
        Value::NodeSet(others) => compare_node_sets(op, nodes, others, ctx),
        Value::Boolean(_) => Ok(compare_values(
            op,
            &Value::Boolean(!nodes.is_empty()),
            other,
            ctx,
        )),
        Value::Number(x) => {
            any_string_value(nodes, ctx, |s| compare_numbers(op, string_to_number(s), *x))
        }
        Value::String(text) if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) => {
            any_string_value(nodes, ctx, |s| (s == text) == (op == BinaryOp::Equal))
        }
        Value::String(text) => {
            let x = string_to_number(text);
            any_string_value(nodes, ctx, |s| compare_numbers(op, string_to_number(s), x))
        }
    }
}

/// Two node-sets: true if some pair of nodes, one from each side, compares
/// true. Each case takes linear time instead of trying every pair.
fn compare_node_sets(
    op: BinaryOp,
    left: &[NodeRef],
    right: &[NodeRef],
    ctx: &Context<'_>,
) -> Evaluated<bool> {
    let Some(&first) = left.first() else {
        return Ok(false);
    };
    if right.is_empty() {
        return Ok(false);
    }
    match op {
        BinaryOp::Equal => {
            // Collect the string-values of the smaller side, then look up
            // the other side's.
            let (small, large) = if left.len() <= right.len() {
                (left, right)
            } else {
                (right, left)
            };
            let mut values = HashSet::with_capacity(small.len());
            for &node in small {
                values.insert(ctx.string_value(node)?);
            }
            any_string_value(large, ctx, |s| values.contains(s))
        }
        BinaryOp::NotEqual => {
            // Some pair differs unless every node on both sides has the same
            // string-value.
            let first = ctx.string_value(first)?;
            let differs = |s: &str| s != first;
            Ok(any_string_value(&left[1..], ctx, differs)?
                || any_string_value(right, ctx, differs)?)
        }
        _ => {
            // Some `a < b` holds exactly when the smallest `a` is below the
            // largest `b`, and so on. NaN compares false with everything, so
            // it is left out.
            let (Some((left_low, left_high)), Some((right_low, right_high))) =
                (number_range(left, ctx)?, number_range(right, ctx)?)
            else {
                return Ok(false);
            };
            Ok(match op {
                BinaryOp::Less => left_low < right_high,
                BinaryOp::LessEqual => left_low <= right_high,
                BinaryOp::Greater => left_high > right_low,
                BinaryOp::GreaterEqual => left_high >= right_low,
                _ => false,
            })
        }
    }
}

/// Whether `test` holds for the string-value of at least one node.
fn any_string_value(
    nodes: &[NodeRef],
    ctx: &Context<'_>,
    test: impl Fn(&str) -> bool,
) -> Evaluated<bool> {
    for &node in nodes {
        if test(&ctx.string_value(node)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The smallest and largest number among the string-values of `nodes`,
/// leaving out NaN, or `None` if every one is NaN.
fn number_range(nodes: &[NodeRef], ctx: &Context<'_>) -> Evaluated<Option<(f64, f64)>> {
    let mut range: Option<(f64, f64)> = None;
    for &node in nodes {
        let n = string_to_number(&ctx.string_value(node)?);
        if !n.is_nan() {
            range = Some(range.map_or((n, n), |(low, high)| (low.min(n), high.max(n))));
        }
    }
    Ok(range)
}
