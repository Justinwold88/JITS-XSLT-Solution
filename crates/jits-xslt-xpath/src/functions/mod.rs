//! The XPath 1.0 core function library (§4): 27 functions in four groups,
//! one module each.
//!
//! [`CoreFunctions`] resolves them by name. Every [`Context`] starts with
//! it, and [`Context::with_functions`] replaces it with another resolver.
//!
//! [`Context::with_functions`]: crate::Context::with_functions

mod boolean;
mod node_set;
mod number;
mod string;

use jits_xslt_tree::NodeRef;

use crate::context::{Context, ExpandedName, FunctionResolver, XPathFunction};
use crate::error::XPathError;
use crate::value::Value;

/// The 27 functions of the XPath 1.0 core library (§4.1 to §4.4), resolved
/// by name: `last`, `position`, `count`, `id`, `local-name`,
/// `namespace-uri`, `name`; `string`, `concat`, `starts-with`, `contains`,
/// `substring-before`, `substring-after`, `substring`, `string-length`,
/// `normalize-space`, `translate`; `boolean`, `not`, `true`, `false`,
/// `lang`; `number`, `sum`, `floor`, `ceiling`, `round`.
///
/// Every [`Context`] uses `CoreFunctions` unless it is given other functions.
/// It holds no state, so a resolver that adds functions of its own, such as
/// XSLT's `key()` or `document()`, can hand every other name to
/// [`CoreFunctions::find`]:
///
/// ```
/// use jits_xslt_tree::{XmlParser, XmlRsParser};
/// use jits_xslt_xpath::{
///     evaluate, parse, Arity, Context, CoreFunctions, ExpandedName, FunctionResolver,
///     NativeFunction, Value, XPathFunction,
/// };
///
/// static ANSWER: NativeFunction =
///     NativeFunction::new(Arity::exactly(0), |_, _| Ok(Value::Number(42.0)));
///
/// /// The core functions plus `answer()`.
/// struct MoreFunctions;
///
/// impl FunctionResolver for MoreFunctions {
///     fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
///         match (name.namespace, name.local) {
///             (None, "answer") => Some(&ANSWER),
///             _ => CoreFunctions::find(name),
///         }
///     }
/// }
///
/// let doc = XmlRsParser::with_secure_defaults().parse("<a/>").unwrap();
/// let ctx = Context::new(&doc).with_functions(&MoreFunctions);
/// let value = evaluate(&parse("concat(answer(), '!')").unwrap(), &ctx).unwrap();
/// assert_eq!(value, Value::String("42!".to_owned()));
/// ```
///
/// Strings are sequences of characters, which XML defines as Unicode scalar
/// values, Rust's `char`. So `string-length()` and the positions of
/// `substring()` count `char`s, not bytes: `string-length('é')` is 1 when
/// the `é` is the single character U+00E9, and 2 when it is an `e` followed
/// by a combining accent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreFunctions;

impl CoreFunctions {
    /// The core function called `name`, or `None` if there is none. Core
    /// functions have no namespace, so a prefixed name never finds one.
    #[must_use]
    pub fn find(name: ExpandedName<'_>) -> Option<&'static dyn XPathFunction> {
        if name.namespace.is_some() {
            return None;
        }
        let function: &'static dyn XPathFunction = match name.local {
            // §4.1 Node-set functions
            "last" => &node_set::LAST,
            "position" => &node_set::POSITION,
            "count" => &node_set::COUNT,
            "id" => &node_set::ID,
            "local-name" => &node_set::LOCAL_NAME,
            "namespace-uri" => &node_set::NAMESPACE_URI,
            "name" => &node_set::NAME,
            // §4.2 String functions
            "string" => &string::STRING,
            "concat" => &string::CONCAT,
            "starts-with" => &string::STARTS_WITH,
            "contains" => &string::CONTAINS,
            "substring-before" => &string::SUBSTRING_BEFORE,
            "substring-after" => &string::SUBSTRING_AFTER,
            "substring" => &string::SUBSTRING,
            "string-length" => &string::STRING_LENGTH,
            "normalize-space" => &string::NORMALIZE_SPACE,
            "translate" => &string::TRANSLATE,
            // §4.3 Boolean functions
            "boolean" => &boolean::BOOLEAN,
            "not" => &boolean::NOT,
            "true" => &boolean::TRUE,
            "false" => &boolean::FALSE,
            "lang" => &boolean::LANG,
            // §4.4 Number functions
            "number" => &number::NUMBER,
            "sum" => &number::SUM,
            "floor" => &number::FLOOR,
            "ceiling" => &number::CEILING,
            "round" => &number::ROUND,
            _ => return None,
        };
        Some(function)
    }
}

impl FunctionResolver for CoreFunctions {
    fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
        Self::find(name)
    }
}

// ----- helpers shared by the four groups ------------------------------------

/// The arguments of a function that takes exactly `N`. The evaluator checks
/// the count before it calls a function, so another count is a bug in
/// whoever called the function directly.
fn exactly<const N: usize>(args: Vec<Value>) -> [Value; N] {
    args.try_into()
        .unwrap_or_else(|args: Vec<Value>| panic!("expected {N} arguments, found {}", args.len()))
}

/// The argument of a function that takes zero or one.
fn optional(args: Vec<Value>) -> Option<Value> {
    args.into_iter().next()
}

/// XPath `string()` of an argument. A string argument is handed back as it
/// is, without a copy.
fn into_string(ctx: &Context<'_>, value: Value) -> Result<String, XPathError> {
    match value {
        Value::String(text) => Ok(text),
        other => ctx.string(&other),
    }
}

/// The string argument of `string()`, `string-length()` and
/// `normalize-space()`, which default to the context node's string-value.
fn string_or_context_node(ctx: &Context<'_>, args: Vec<Value>) -> Result<String, XPathError> {
    match optional(args) {
        Some(value) => into_string(ctx, value),
        None => ctx.string_value(ctx.node()),
    }
}

/// A node-set argument. Nothing converts to a node-set, so any other type is
/// an error (§4).
fn into_node_set(function: &str, value: Value) -> Result<Vec<NodeRef>, XPathError> {
    match value {
        Value::NodeSet(nodes) => Ok(nodes),
        other => Err(XPathError::TypeError {
            context: format!("the argument of {function}()"),
            expected: "a node-set",
            found: other.type_name(),
        }),
    }
}

/// A string a function made, counted against `max_steps` like all text the
/// evaluator copies (see [`Context::charge_text`]).
fn made(ctx: &Context<'_>, text: String) -> Result<Value, XPathError> {
    ctx.charge_text(text.len())?;
    Ok(Value::String(text))
}
