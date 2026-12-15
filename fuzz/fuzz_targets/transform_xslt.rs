#![no_main]

use jits_xslt_core::{EngineConfig, Stylesheet};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let split = data
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(data.len() / 2);
    let (xsl_bytes, rest) = data.split_at(split);
    let xml_bytes = rest.strip_prefix(&[0]).unwrap_or(rest);

    let (Ok(xsl), Ok(xml)) = (std::str::from_utf8(xsl_bytes), std::str::from_utf8(xml_bytes))
    else {
        return;
    };

    let cfg = EngineConfig {
        allow_external_resources: false,
        max_recursion_depth: 32,
        max_output_bytes: 65_536,
    };

    if let Ok(stylesheet) = Stylesheet::compile(xsl, &cfg) {
        let _ = stylesheet.transform(xml);
    }
});
