#![no_main]

use jits_xslt_xpath::{parse_with_limits, XPathError, XPathLimits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };
    let limits = XPathLimits::secure_defaults();
    let Ok(expr) = parse_with_limits(source, limits) else {
        return;
    };
    // `Display` writes the unabbreviated form, which must parse back to the
    // same tree. It can be longer and more deeply parenthesized than the
    // input, so it gets more room. Running out of that room is not a bug.
    let canonical = expr.to_string();
    let roomier = XPathLimits {
        max_input_bytes: usize::MAX,
        max_depth: 2 * limits.max_depth,
    };
    match parse_with_limits(&canonical, roomier) {
        Ok(again) => assert_eq!(again, expr, "{canonical:?} parses to a different tree"),
        Err(XPathError::DepthLimitExceeded { .. }) => {}
        Err(err) => panic!("{canonical:?}, the canonical form of {source:?}, fails: {err}"),
    }
});
