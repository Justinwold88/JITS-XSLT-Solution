#![no_main]

use jits_xslt_core::{EngineConfig, Stylesheet};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(xsl) = std::str::from_utf8(data) {
        let cfg = EngineConfig::secure_defaults();
        let _ = Stylesheet::compile(xsl, &cfg);
    }
});
