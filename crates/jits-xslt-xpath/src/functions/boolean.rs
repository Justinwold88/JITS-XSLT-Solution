//! Boolean functions (§4.3): `boolean()`, `not()`, `true()`, `false()` and
//! `lang()`.

use jits_xslt_tree::{NodeKind, Symbol};

use super::{exactly, into_string};
use crate::context::{Arity, Context, NativeFunction};
use crate::error::XPathError;
use crate::value::Value;

pub(super) static BOOLEAN: NativeFunction = NativeFunction::new(Arity::exactly(1), boolean);
pub(super) static NOT: NativeFunction = NativeFunction::new(Arity::exactly(1), not);
pub(super) static TRUE: NativeFunction = NativeFunction::new(Arity::exactly(0), true_);
pub(super) static FALSE: NativeFunction = NativeFunction::new(Arity::exactly(0), false_);
pub(super) static LANG: NativeFunction = NativeFunction::new(Arity::exactly(1), lang);

/// `boolean(object)`: the argument converted to a boolean (§4.3).
fn boolean(_ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [value] = exactly(args);
    Ok(Value::Boolean(value.to_boolean()))
}

/// `not(boolean)`: true if the argument converts to false.
fn not(_ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [value] = exactly(args);
    Ok(Value::Boolean(!value.to_boolean()))
}

/// `true()`.
fn true_(_ctx: &Context<'_>, _args: Vec<Value>) -> Result<Value, XPathError> {
    Ok(Value::Boolean(true))
}

/// `false()`.
fn false_(_ctx: &Context<'_>, _args: Vec<Value>) -> Result<Value, XPathError> {
    Ok(Value::Boolean(false))
}

/// `lang(string)`: whether the language of the context node, given by the
/// `xml:lang` attribute of the nearest element at or above it, is the
/// argument or a sublanguage of it. Case does not matter (ASCII letters
/// only, as in language tags), and `en` matches `en` and `en-US` but not
/// `english`. Without an `xml:lang` attribute on the way up, the result is
/// false. Each element looked at counts one step.
fn lang(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [wanted] = exactly(args);
    let wanted = into_string(ctx, wanted)?;
    let doc = ctx.document();
    // A document whose interner has no `lang` has no `xml:lang` attribute.
    let Some(lang) = doc.interner().get("lang") else {
        return Ok(Value::Boolean(false));
    };
    // `ancestor-or-self::*`: the context node if it is an element, else the
    // elements above it. An attribute's or namespace node's parent is its
    // element.
    let mut next = Some(ctx.node().node);
    while let Some(node) = next {
        if doc.kind(node) == NodeKind::Element {
            ctx.charge(1)?;
            if let Some(attr) = doc.attribute(node, Some(Symbol::XML_NAMESPACE), lang) {
                return Ok(Value::Boolean(is_language(doc.value(attr), &wanted)));
            }
        }
        next = doc.parent(node);
    }
    Ok(Value::Boolean(false))
}

/// Whether the language tag `tag` is `wanted` or a sublanguage of it,
/// ignoring ASCII case: `tag` equals `wanted`, or starts with `wanted`
/// followed by `-`.
fn is_language(tag: &str, wanted: &str) -> bool {
    let (tag, wanted) = (tag.as_bytes(), wanted.as_bytes());
    match tag.get(..wanted.len()) {
        Some(head) => {
            head.eq_ignore_ascii_case(wanted) && matches!(tag.get(wanted.len()), None | Some(b'-'))
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_language;

    #[test]
    fn language_tags_match_themselves_and_their_sublanguages() {
        for (tag, wanted) in [
            ("en", "en"),
            ("EN", "en"),
            ("en-US", "en"),
            ("en-us", "EN-US"),
            ("de-AT-1996", "de-at"),
            ("", ""),
            // `''` once the suffix `-x` is removed.
            ("-x", ""),
        ] {
            assert!(is_language(tag, wanted), "{tag:?} {wanted:?}");
        }
        for (tag, wanted) in [
            ("english", "en"),
            ("en", "en-US"),
            ("e", "en"),
            ("en", ""),
            ("en_US", "en"),
            // Only ASCII letters fold: the Kelvin sign is not `k`.
            ("\u{212A}a", "ka"),
        ] {
            assert!(!is_language(tag, wanted), "{tag:?} {wanted:?}");
        }
    }
}
