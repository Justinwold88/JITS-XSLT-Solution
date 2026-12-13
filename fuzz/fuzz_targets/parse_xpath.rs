#![no_main]

use jits_xslt_xpath::CompiledExpr;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(expr) = std::str::from_utf8(data) {
        let _ = CompiledExpr::compile(expr);
    }
});
