//! WebAssembly front end for `JITS-XSLT-Solution`.
//!
//! Note: `#[wasm_bindgen]` generates extern "C" FFI glue; all core crates enforce `#![forbid(unsafe_code)]`.

use jits_xslt_core::{EngineConfig, Stylesheet};
use wasm_bindgen::prelude::*;

fn config_with_max_output(max_output_bytes: usize) -> EngineConfig {
    let mut config = EngineConfig::secure_defaults();
    if max_output_bytes > 0 {
        config.max_output_bytes = max_output_bytes;
    }
    config
}

fn transform_inner(xsl: &str, xml: &str, max_output_bytes: usize) -> Result<String, String> {
    let config = config_with_max_output(max_output_bytes);
    let stylesheet = Stylesheet::compile(xsl, &config).map_err(|err| err.to_string())?;
    stylesheet.transform(xml).map_err(|err| err.to_string())
}

/// Returns the crate version string for smoke-testing WASM initialization.
#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Transforms an XML string using an XSLT 1.0 stylesheet string with secure defaults.
#[wasm_bindgen]
pub fn transform(xsl: &str, xml: &str) -> Result<String, JsValue> {
    transform_inner(xsl, xml, 0).map_err(|err| JsValue::from_str(&err))
}

/// Transforms an XML string using an XSLT 1.0 stylesheet with an explicit output byte cap.
///
/// Passing `0` for `max_output_bytes` uses `EngineConfig::secure_defaults().max_output_bytes`.
#[wasm_bindgen]
pub fn transform_with_limits(
    xsl: &str,
    xml: &str,
    max_output_bytes: usize,
) -> Result<String, JsValue> {
    transform_inner(xsl, xml, max_output_bytes).map_err(|err| JsValue::from_str(&err))
}

/// Stateful XSLT 1.0 processor mirroring the browser `XSLTProcessor` lifecycle.
#[wasm_bindgen]
#[derive(Debug, Default)]
pub struct WasmXsltProcessor {
    max_output_bytes: usize,
    stylesheet: Option<Stylesheet>,
}

#[wasm_bindgen]
impl WasmXsltProcessor {
    /// Creates a new processor with secure defaults.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the maximum serialized output size in bytes (`0` restores the 32 MiB default).
    pub fn set_max_output_bytes(&mut self, max_output_bytes: usize) {
        self.max_output_bytes = max_output_bytes;
    }

    /// Compiles and stores an XSLT 1.0 stylesheet for repeated transforms.
    pub fn import_stylesheet(&mut self, xsl: &str) -> Result<(), JsValue> {
        self.import_stylesheet_inner(xsl)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Transforms an XML input string using the previously imported stylesheet.
    pub fn transform_to_string(&self, xml: &str) -> Result<String, JsValue> {
        self.transform_to_string_inner(xml)
            .map_err(|err| JsValue::from_str(&err))
    }
}

impl WasmXsltProcessor {
    fn import_stylesheet_inner(&mut self, xsl: &str) -> Result<(), String> {
        let config = config_with_max_output(self.max_output_bytes);
        let compiled = Stylesheet::compile(xsl, &config).map_err(|err| err.to_string())?;
        self.stylesheet = Some(compiled);
        Ok(())
    }

    fn transform_to_string_inner(&self, xml: &str) -> Result<String, String> {
        let stylesheet = self
            .stylesheet
            .as_ref()
            .ok_or_else(|| "no stylesheet imported".to_owned())?;
        stylesheet.transform(xml).map_err(|err| err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_XSL: &str = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="no"/>
  <xsl:template match="/doc"><h1><xsl:value-of select="title"/></h1></xsl:template>
</xsl:stylesheet>"#;

    const SAMPLE_XML: &str = "<doc><title>Hello WASM</title></doc>";

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }

    #[test]
    fn transform_inner_renders_html() {
        let out = transform_inner(SAMPLE_XSL, SAMPLE_XML, 0).expect("transform should succeed");
        assert_eq!(out, "<h1>Hello WASM</h1>");
    }

    #[test]
    fn transform_inner_enforces_max_output_bytes() {
        let err = transform_inner(SAMPLE_XSL, SAMPLE_XML, 4)
            .expect_err("tiny max_output_bytes should fail");
        assert!(
            err.contains("output limit exceeded"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn processor_reuses_imported_stylesheet() {
        let mut proc = WasmXsltProcessor::new();
        assert!(proc.transform_to_string_inner(SAMPLE_XML).is_err());

        proc.set_max_output_bytes(1024);
        proc.import_stylesheet_inner(SAMPLE_XSL)
            .expect("stylesheet should compile");

        let first = proc
            .transform_to_string_inner(SAMPLE_XML)
            .expect("first transform should succeed");
        let second = proc
            .transform_to_string_inner("<doc><title>Second</title></doc>")
            .expect("second transform should succeed");

        assert_eq!(first, "<h1>Hello WASM</h1>");
        assert_eq!(second, "<h1>Second</h1>");
    }
}
