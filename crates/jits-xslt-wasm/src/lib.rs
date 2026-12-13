//! WebAssembly front end for `JITS-XSLT-Solution`.
//!
//! Note: `#[wasm_bindgen]` generates extern "C" FFI glue; all core crates enforce `#![forbid(unsafe_code)]`.

use jits_xslt_core::{EngineConfig, Stylesheet};
use wasm_bindgen::prelude::*;

/// Returns the crate version string for smoke-testing WASM initialization.
#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Transforms an XML string using an XSLT 1.0 stylesheet string.
#[wasm_bindgen]
pub fn transform(xsl: &str, xml: &str) -> Result<String, JsValue> {
    let config = EngineConfig::secure_defaults();
    let stylesheet =
        Stylesheet::compile(xsl, &config).map_err(|err| JsValue::from_str(&err.to_string()))?;
    stylesheet
        .transform(xml)
        .map_err(|err| JsValue::from_str(&err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }
}
