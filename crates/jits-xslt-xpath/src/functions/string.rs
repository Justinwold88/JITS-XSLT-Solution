//! String functions (§4.2): `string()`, `concat()`, `starts-with()`,
//! `contains()`, `substring-before()`, `substring-after()`, `substring()`,
//! `string-length()`, `normalize-space()` and `translate()`.
//!
//! Positions and lengths count characters (`char`s), not bytes.

use std::collections::HashMap;

use super::number::round;
use super::{exactly, into_string, made, string_or_context_node};
use crate::context::{Arity, Context, NativeFunction};
use crate::error::XPathError;
use crate::value::{is_xml_whitespace, Value};

pub(super) static STRING: NativeFunction = NativeFunction::new(Arity::between(0, 1), string);
pub(super) static CONCAT: NativeFunction = NativeFunction::new(Arity::at_least(2), concat);
pub(super) static STARTS_WITH: NativeFunction = NativeFunction::new(Arity::exactly(2), starts_with);
pub(super) static CONTAINS: NativeFunction = NativeFunction::new(Arity::exactly(2), contains);
pub(super) static SUBSTRING_BEFORE: NativeFunction =
    NativeFunction::new(Arity::exactly(2), substring_before);
pub(super) static SUBSTRING_AFTER: NativeFunction =
    NativeFunction::new(Arity::exactly(2), substring_after);
pub(super) static SUBSTRING: NativeFunction = NativeFunction::new(Arity::between(2, 3), substring);
pub(super) static STRING_LENGTH: NativeFunction =
    NativeFunction::new(Arity::between(0, 1), string_length);
pub(super) static NORMALIZE_SPACE: NativeFunction =
    NativeFunction::new(Arity::between(0, 1), normalize_space);
pub(super) static TRANSLATE: NativeFunction = NativeFunction::new(Arity::exactly(3), translate);

/// `string(object?)`: the argument converted to a string, or the context
/// node's string-value.
fn string(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    string_or_context_node(ctx, args).map(Value::String)
}

/// `concat(string, string, string*)`: the arguments converted to strings,
/// one after the other. Its result is as long as all its arguments
/// together, so it counts the result as it grows and stops at `max_steps`
/// before it copies more.
fn concat(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let mut out = String::new();
    for arg in args {
        let text = into_string(ctx, arg)?;
        ctx.charge_text(text.len())?;
        if out.is_empty() {
            out = text;
        } else {
            out.push_str(&text);
        }
    }
    Ok(Value::String(out))
}

/// `starts-with(string, string)`: whether the first string starts with the
/// second. Every string starts with `""`.
fn starts_with(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let (text, prefix) = two_strings(ctx, args)?;
    Ok(Value::Boolean(text.starts_with(&*prefix)))
}

/// `contains(string, string)`: whether the second string occurs in the
/// first. Every string contains `""`.
fn contains(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let (text, part) = two_strings(ctx, args)?;
    Ok(Value::Boolean(text.contains(&*part)))
}

/// `substring-before(string, string)`: the part of the first string before
/// the first occurrence of the second, or `""` if it does not occur. With
/// `""` as the second argument, that is `""`.
fn substring_before(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let (text, part) = two_strings(ctx, args)?;
    let before = text.find(&*part).map_or("", |at| &text[..at]);
    made(ctx, before.to_owned())
}

/// `substring-after(string, string)`: the part of the first string after the
/// first occurrence of the second, or `""` if it does not occur. With `""`
/// as the second argument, that is the whole first string.
fn substring_after(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let (text, part) = two_strings(ctx, args)?;
    let after = text.find(&*part).map_or("", |at| &text[at + part.len()..]);
    made(ctx, after.to_owned())
}

/// `substring(string, number, number?)` (§4.2): the characters whose
/// position p, counting from 1, has p >= round(start) and, when there is a
/// length, p < round(start) + round(length). The comparisons and the sum
/// follow IEEE 754, so `NaN` anywhere selects nothing, and so does a start
/// of `-Infinity` with a length of `Infinity`, whose sum is `NaN`.
fn substring(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let mut args = args.into_iter();
    let (Some(text), Some(start), length) = (args.next(), args.next(), args.next()) else {
        panic!("substring() takes 2 or 3 arguments");
    };
    let text = into_string(ctx, text)?;
    let start = round(ctx.number(&start)?);
    let end = match length {
        Some(length) => Some(start + round(ctx.number(&length)?)),
        None => None,
    };
    let before_end = |p: f64| end.map_or(true, |end| p < end);
    let selected: String = text
        .chars()
        .enumerate()
        .map(|(i, c)| ((i + 1) as f64, c))
        .take_while(|&(p, _)| before_end(p))
        .filter(|&(p, _)| p >= start)
        .map(|(_, c)| c)
        .collect();
    made(ctx, selected)
}

/// `string-length(string?)`: the number of characters in the argument, or
/// in the context node's string-value.
fn string_length(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let text = string_or_context_node(ctx, args)?;
    Ok(Value::Number(text.chars().count() as f64))
}

/// `normalize-space(string?)`: the argument, or the context node's
/// string-value, without leading and trailing whitespace and with every run
/// of whitespace inside replaced by one space. Whitespace means the four
/// XML whitespace characters (space, tab, carriage return, line feed) and
/// nothing else, so a no-break space stays.
fn normalize_space(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let text = string_or_context_node(ctx, args)?;
    let mut out = String::with_capacity(text.len());
    for word in text.split(is_xml_whitespace).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    made(ctx, out)
}

/// `translate(string, string, string)`: the first string with each character
/// that occurs in the second replaced by the character at the same position
/// in the third, or removed if the third is shorter. A character that occurs
/// more than once in the second string is translated by its first
/// occurrence.
///
/// The table is a hash map, so the work is linear in the lengths of the
/// three strings, however long the second one is. The result has at most
/// as many characters as the first string, but up to four times its bytes
/// (one-byte characters replaced by four-byte ones), and it is counted
/// against `max_steps` once made.
fn translate(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [text, from, to] = exactly(args);
    let text = into_string(ctx, text)?;
    let from = into_string(ctx, from)?;
    let to = into_string(ctx, to)?;
    let mut replacements = to.chars();
    let mut table: HashMap<char, Option<char>> = HashMap::new();
    for c in from.chars() {
        // `next()` for every character of `from`, so positions stay aligned
        // even when `c` is a repeat that the table already has.
        let replacement = replacements.next();
        table.entry(c).or_insert(replacement);
    }
    let translated: String = text
        .chars()
        .filter_map(|c| table.get(&c).copied().unwrap_or(Some(c)))
        .collect();
    made(ctx, translated)
}

/// The two string arguments of `starts-with()`, `contains()`,
/// `substring-before()` and `substring-after()`.
fn two_strings(ctx: &Context<'_>, args: Vec<Value>) -> Result<(String, String), XPathError> {
    let [first, second] = exactly(args);
    Ok((into_string(ctx, first)?, into_string(ctx, second)?))
}
