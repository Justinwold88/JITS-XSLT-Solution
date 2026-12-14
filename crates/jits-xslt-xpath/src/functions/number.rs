//! Number functions (§4.4): `number()`, `sum()`, `floor()`, `ceiling()` and
//! `round()`.

use super::{exactly, into_node_set, optional};
use crate::context::{Arity, Context, NativeFunction};
use crate::error::XPathError;
use crate::value::{string_to_number, Value};

pub(super) static NUMBER: NativeFunction = NativeFunction::new(Arity::between(0, 1), number);
pub(super) static SUM: NativeFunction = NativeFunction::new(Arity::exactly(1), sum);
pub(super) static FLOOR: NativeFunction = NativeFunction::new(Arity::exactly(1), floor);
pub(super) static CEILING: NativeFunction = NativeFunction::new(Arity::exactly(1), ceiling);
pub(super) static ROUND: NativeFunction = NativeFunction::new(Arity::exactly(1), round_);

/// `number(object?)`: the argument converted to a number (§4.4), or the
/// context node's string-value converted.
fn number(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let n = match optional(args) {
        Some(value) => ctx.number(&value)?,
        None => string_to_number(&ctx.string_value(ctx.node())?),
    };
    Ok(Value::Number(n))
}

/// `sum(node-set)`: the sum of the nodes' string-values converted to
/// numbers, added in document order. `0` for an empty node-set, `NaN` if
/// any string-value is not a number.
fn sum(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [nodes] = exactly(args);
    let mut total = 0.0;
    for node in into_node_set("sum", nodes)? {
        total += string_to_number(&ctx.string_value(node)?);
    }
    Ok(Value::Number(total))
}

/// `floor(number)`: the largest integer not greater than the argument.
/// `NaN`, the infinities and both zeros stay as they are.
fn floor(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [value] = exactly(args);
    Ok(Value::Number(ctx.number(&value)?.floor()))
}

/// `ceiling(number)`: the smallest integer not less than the argument, so
/// `ceiling(-0.5)` is negative zero. `NaN`, the infinities and both zeros
/// stay as they are.
fn ceiling(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [value] = exactly(args);
    Ok(Value::Number(ctx.number(&value)?.ceil()))
}

/// `round(number)`; see [`round`].
fn round_(ctx: &Context<'_>, args: Vec<Value>) -> Result<Value, XPathError> {
    let [value] = exactly(args);
    Ok(Value::Number(round(ctx.number(&value)?)))
}

/// XPath `round()` (§4.4): the integer closest to `n`, and of two equally
/// close, the one closer to positive infinity. So `round(2.5)` is 3 and
/// `round(-2.5)` is -2. `NaN` and the infinities stay as they are, and
/// anything from -0.5 up to negative zero gives negative zero.
///
/// `f64::round` rounds halves away from zero instead, which differs only on
/// negative halves (`-0.5`, `-1.5`, ...). There `ceil` gives the XPath
/// answer, negative zero included. `fract` is exact for every `f64`, so the
/// test for a half cannot be fooled by rounding.
pub(super) fn round(n: f64) -> f64 {
    if n.fract() == -0.5 {
        n.ceil()
    } else {
        n.round()
    }
}

#[cfg(test)]
mod tests {
    use super::round;

    /// Checks one result: `-0.0` and `0.0` compare equal, so the sign is
    /// checked separately.
    fn assert_rounds(n: f64, expected: f64) {
        let got = round(n);
        if expected.is_nan() {
            assert!(got.is_nan(), "round({n}) = {got}");
        } else {
            assert_eq!(got, expected, "round({n})");
            assert_eq!(
                got.is_sign_negative(),
                expected.is_sign_negative(),
                "sign of round({n}) = {got}"
            );
        }
    }

    #[test]
    fn halves_round_towards_positive_infinity() {
        for (n, expected) in [
            (0.5, 1.0),
            (1.5, 2.0),
            (2.5, 3.0),
            (-0.5, -0.0),
            (-1.5, -1.0),
            (-2.5, -2.0),
            (-0.2, -0.0),
            (-0.0, -0.0),
            (0.0, 0.0),
            (0.2, 0.0),
            (-0.7, -1.0),
            (2.4, 2.0),
            (-2.6, -3.0),
            // The largest double below 0.5: `floor(n + 0.5)` would give 1.
            (0.499_999_999_999_999_94, 0.0),
            (-0.499_999_999_999_999_94, -0.0),
            // From 2^52 on, every double is an integer; `n + 0.5` would round
            // to the next even one.
            (4_503_599_627_370_497.0, 4_503_599_627_370_497.0),
            (-4_503_599_627_370_497.0, -4_503_599_627_370_497.0),
            (4_503_599_627_370_495.5, 4_503_599_627_370_496.0),
            (-4_503_599_627_370_495.5, -4_503_599_627_370_495.0),
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
            (f64::NAN, f64::NAN),
            (f64::MAX, f64::MAX),
            (f64::MIN_POSITIVE, 0.0),
            (-f64::MIN_POSITIVE, -0.0),
        ] {
            assert_rounds(n, expected);
        }
    }

    #[test]
    fn every_result_is_the_nearest_integer_with_halves_going_up() {
        // Numbers around every half from -40 to 40, at a few scales of
        // distance, plus a spread of larger ones.
        let mut numbers = Vec::new();
        for half in -80..=80 {
            let h = f64::from(half) / 2.0;
            for d in [0.0, 1e-9, 1e-15, 0.1, 0.25] {
                numbers.extend([h - d, h + d]);
            }
        }
        let mut x = 1.0_f64;
        while x < 1e300 {
            numbers.extend([x, -x, x + 0.5, -x - 0.5]);
            x *= 3.7;
        }
        for n in numbers {
            let r = round(n);
            assert_eq!(r, r.trunc(), "round({n}) = {r} is not an integer");
            let distance = (r - n).abs();
            assert!(distance <= 0.5, "round({n}) = {r} is too far");
            if distance == 0.5 {
                assert!(r > n, "round({n}) = {r} took the lower half");
            }
            if r == 0.0 {
                assert_eq!(
                    r.is_sign_negative(),
                    n < 0.0 || n.is_sign_negative(),
                    "round({n})"
                );
            }
        }
    }
}
