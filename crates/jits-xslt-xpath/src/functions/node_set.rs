//! Node-set functions (§4.1): `last()`, `position()`, `count()`, `id()`,
//! `local-name()`, `namespace-uri()` and `name()`.

use std::collections::BTreeSet;

use jits_xslt_tree::{Document, NodeId, NodeRef};

use super::{exactly, into_node_set, into_string, made, optional};
use crate::context::{Arity, Context, NativeFunction};
use crate::error::XPathError;
use crate::eval::too_many_nodes;
use crate::value::{document_in, is_xml_whitespace, Value};

pub(super) static LAST: NativeFunction = NativeFunction::new(Arity::exactly(0), last);
pub(super) static POSITION: NativeFunction = NativeFunction::new(Arity::exactly(0), position);
pub(super) static COUNT: NativeFunction = NativeFunction::new(Arity::exactly(1), count);
pub(super) static ID: NativeFunction = NativeFunction::new(Arity::exactly(1), id);
pub(super) static LOCAL_NAME: NativeFunction =
    NativeFunction::new(Arity::between(0, 1), local_name);
pub(super) static NAMESPACE_URI: NativeFunction =
    NativeFunction::new(Arity::between(0, 1), namespace_uri);
pub(super) static NAME: NativeFunction = NativeFunction::new(Arity::between(0, 1), name);

/// `last()`: the context size.
fn last(ctx: &Context<'_>, _args: Vec<Value>) -> Result<Value, XPathError> {
    Ok(Value::Number(ctx.size() as f64))
}

/// `position()`: the context position.
fn position(ctx: &Context<'_>, _args: Vec<Value>) -> Result<Value, XPathError> {
    Ok(Value::Number(ctx.position() as f64))
}

/// `count(node-set)`: the number of nodes.
fn count(_ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [nodes] = exactly(args);
    let nodes = into_node_set("count", nodes)?;
    Ok(Value::Number(nodes.len() as f64))
}

/// `id(object)`: the elements of the context node's document whose ID is one
/// of the whitespace-separated tokens of the argument's string value. For a
/// node-set, that is the union over the string-value of each node, which
/// may come from any document: the IDs are always looked up in the context
/// node's. An element has an ID if an attribute declared with type `ID` in
/// the DTD, or an `xml:id` attribute, gives it one (see
/// [`Document::element_by_id`]).
fn id(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [arg] = exactly(args);
    let doc = ctx.node().doc;
    let document = ctx.document();
    let max = ctx.limits().max_node_set_size;
    // A set, so a token repeated any number of times adds one element at
    // most, and the elements come out in document order.
    let mut found = BTreeSet::new();
    let mut look_up = |text: &str| {
        for token in text.split(is_xml_whitespace).filter(|t| !t.is_empty()) {
            if let Some(element) = document.element_by_id(token) {
                found.insert(element);
                if found.len() > max {
                    return Err(*too_many_nodes(max));
                }
            }
        }
        Ok(())
    };
    match arg {
        Value::NodeSet(nodes) => {
            for node in nodes {
                look_up(&ctx.string_value(node)?)?;
            }
        }
        other => look_up(&into_string(ctx, other)?)?,
    }
    let elements = found.into_iter().map(|element| NodeRef::new(doc, element));
    Ok(Value::NodeSet(elements.collect()))
}

/// `local-name(node-set?)`: the local part of the name of the first node in
/// document order. For a namespace node that is its prefix (`""` for the
/// default namespace), for a processing instruction its target; the root,
/// text and comment nodes have no name.
fn local_name(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    name_of_first(ctx, args, "local-name", |doc, node| {
        doc.local_name(node).to_owned()
    })
}

/// `namespace-uri(node-set?)`: the namespace URI of the name of the first
/// node in document order, or `""`. Only elements and attributes can have
/// one: a namespace node's name is its prefix, in no namespace.
fn namespace_uri(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    name_of_first(ctx, args, "namespace-uri", |doc, node| {
        doc.namespace_uri(node).unwrap_or("").to_owned()
    })
}

/// `name(node-set?)`: the qualified name of the first node in document
/// order, with the prefix it was written with (`m:c`), or `""`. For a
/// namespace node that is its prefix, for a processing instruction its
/// target.
fn name(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    name_of_first(ctx, args, "name", Document::qualified_name)
}

/// The shared part of the three name functions: the first node of the
/// argument, or the context node without one, and `""` for an empty
/// node-set.
fn name_of_first(
    ctx: &Context<'_>,
    args: Vec<Value>,
    function: &str,
    name: impl Fn(&Document, NodeId) -> String,
) -> Result<Value, XPathError> {
    let first = match optional(args) {
        Some(nodes) => into_node_set(function, nodes)?.first().copied(),
        None => Some(ctx.node()),
    };
    match first {
        Some(node) => made(ctx, name(document_in(ctx.documents(), node.doc), node.node)),
        None => Ok(Value::String(String::new())),
    }
}
