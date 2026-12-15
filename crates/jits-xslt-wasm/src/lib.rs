//! WebAssembly front end for `JITS-XSLT-Solution`.
//!
//! Note: `#[wasm_bindgen]` generates extern "C" FFI glue; all core crates enforce `#![forbid(unsafe_code)]`.

use std::collections::BTreeMap;

use jits_xslt_core::{
    EngineConfig, ExpandedQName, OutputMethod, ResourceLoader, Stylesheet, TransformOptions, Value,
    XsltError,
};
use wasm_bindgen::prelude::*;

/// In-memory synchronous [`ResourceLoader`] populated by an async JS preloader (ADR-0005).
#[derive(Debug, Default, Clone)]
struct MapResourceLoader {
    resources: BTreeMap<String, String>,
}

impl MapResourceLoader {
    fn insert(&mut self, uri: impl Into<String>, content: impl Into<String>) {
        self.resources.insert(uri.into(), content.into());
    }

    fn clear(&mut self) {
        self.resources.clear();
    }

    fn len(&self) -> usize {
        self.resources.len()
    }
}

impl ResourceLoader for MapResourceLoader {
    fn load(&self, uri: &str) -> Result<String, XsltError> {
        self.resources
            .get(uri)
            .cloned()
            .ok_or_else(|| XsltError::Compile(format!("preloaded resource not found: {uri}")))
    }
}

fn config_with_limits(max_output_bytes: usize, allow_external_resources: bool) -> EngineConfig {
    let mut config = EngineConfig::secure_defaults();
    config.allow_external_resources = allow_external_resources;
    if max_output_bytes > 0 {
        config.max_output_bytes = max_output_bytes;
    }
    config
}

fn normalize_qname(namespace_uri: Option<&str>, local_name: &str) -> ExpandedQName {
    match namespace_uri {
        Some(ns) if !ns.is_empty() => ExpandedQName {
            namespace: Some(ns.to_owned()),
            local: local_name.to_owned(),
        },
        _ => ExpandedQName::local(local_name),
    }
}

fn transform_inner(xsl: &str, xml: &str, max_output_bytes: usize) -> Result<String, String> {
    let config = config_with_limits(max_output_bytes, false);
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
    allow_external_resources: bool,
    base_uri: Option<String>,
    resources: MapResourceLoader,
    params: BTreeMap<ExpandedQName, Value>,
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

    /// Enables or disables loading preloaded external resources (`xsl:include`, `xsl:import`, `document()`).
    pub fn set_allow_external_resources(&mut self, allow: bool) {
        self.allow_external_resources = allow;
    }

    /// Sets the base URI used to resolve relative `xsl:include`, `xsl:import`, and `document()` references.
    pub fn set_base_uri(&mut self, base_uri: Option<String>) {
        self.base_uri = base_uri.filter(|uri| !uri.is_empty());
    }

    /// Registers a preloaded XML/XSLT resource in the in-memory virtual loader.
    pub fn set_resource(&mut self, uri: &str, content: &str) {
        self.resources.insert(uri, content);
    }

    /// Clears all preloaded resources from the virtual loader.
    pub fn clear_resources(&mut self) {
        self.resources.clear();
    }

    /// Returns the number of preloaded resources currently registered.
    #[must_use]
    pub fn resource_count(&self) -> usize {
        self.resources.len()
    }

    /// Sets a top-level `xsl:param` string value (matching `XSLTProcessor.setParameter`).
    pub fn set_parameter(&mut self, namespace_uri: Option<String>, local_name: &str, value: &str) {
        let qname = normalize_qname(namespace_uri.as_deref(), local_name);
        self.params.insert(qname, Value::String(value.to_owned()));
    }

    /// Gets a previously set top-level `xsl:param` string value (matching `XSLTProcessor.getParameter`).
    #[must_use]
    pub fn get_parameter(&self, namespace_uri: Option<String>, local_name: &str) -> Option<String> {
        let qname = normalize_qname(namespace_uri.as_deref(), local_name);
        match self.params.get(&qname) {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// Removes a top-level `xsl:param` value (matching `XSLTProcessor.removeParameter`).
    pub fn remove_parameter(&mut self, namespace_uri: Option<String>, local_name: &str) {
        let qname = normalize_qname(namespace_uri.as_deref(), local_name);
        self.params.remove(&qname);
    }

    /// Clears all top-level `xsl:param` values (matching `XSLTProcessor.clearParameters`).
    pub fn clear_parameters(&mut self) {
        self.params.clear();
    }

    /// Compiles and stores an XSLT 1.0 stylesheet for repeated transforms.
    pub fn import_stylesheet(&mut self, xsl: &str) -> Result<(), JsValue> {
        self.import_stylesheet_inner(xsl)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Returns the resolved output method (`"xml"`, `"html"`, `"text"`) of the imported stylesheet, if any.
    #[must_use]
    pub fn output_method(&self) -> Option<String> {
        self.stylesheet
            .as_ref()
            .and_then(|sheet| sheet.output_profile().method.as_ref())
            .map(|method| match method {
                OutputMethod::Xml => "xml".to_owned(),
                OutputMethod::Html => "html".to_owned(),
                OutputMethod::Text => "text".to_owned(),
                OutputMethod::Other(qname) => qname.local.clone(),
            })
    }

    /// Transforms an XML input string using the previously imported stylesheet.
    pub fn transform_to_string(&self, xml: &str) -> Result<String, JsValue> {
        self.transform_to_string_inner(xml)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Resets the processor, clearing the stylesheet, parameters, resources, and base URI.
    pub fn reset(&mut self) {
        self.stylesheet = None;
        self.params.clear();
        self.resources.clear();
        self.base_uri = None;
    }
}

impl WasmXsltProcessor {
    fn import_stylesheet_inner(&mut self, xsl: &str) -> Result<(), String> {
        let config = config_with_limits(self.max_output_bytes, self.allow_external_resources);
        let compiled = Stylesheet::compile_with_loader(
            xsl,
            &config,
            &self.resources,
            self.base_uri.as_deref(),
        )
        .map_err(|err| err.to_string())?;
        self.stylesheet = Some(compiled);
        Ok(())
    }

    fn transform_to_string_inner(&self, xml: &str) -> Result<String, String> {
        let stylesheet = self
            .stylesheet
            .as_ref()
            .ok_or_else(|| "no stylesheet imported".to_owned())?;
        let mut options = TransformOptions::new().with_loader(&self.resources);
        if let Some(base_uri) = self.base_uri.as_deref() {
            options = options.with_base_uri(base_uri);
        }
        for (name, value) in &self.params {
            options = options.with_param(name.clone(), value.clone());
        }
        stylesheet
            .transform_with_options(xml, &options)
            .map_err(|err| err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_XSL: &str = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="html" indent="no"/>
  <xsl:param name="heading" select="'Hello WASM'"/>
  <xsl:template match="/doc"><h1><xsl:value-of select="$heading"/> - <xsl:value-of select="title"/></h1></xsl:template>
</xsl:stylesheet>"#;

    const SAMPLE_XML: &str = "<doc><title>World</title></doc>";

    #[test]
    fn version_is_non_empty() {
        assert!(!version().is_empty());
    }

    #[test]
    fn transform_inner_renders_html() {
        let out = transform_inner(SAMPLE_XSL, SAMPLE_XML, 0).expect("transform should succeed");
        assert_eq!(out, "<h1>Hello WASM - World</h1>");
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
    fn processor_reuses_imported_stylesheet_and_parameters() {
        let mut proc = WasmXsltProcessor::new();
        assert!(proc.transform_to_string_inner(SAMPLE_XML).is_err());

        proc.set_max_output_bytes(1024);
        proc.import_stylesheet_inner(SAMPLE_XSL)
            .expect("stylesheet should compile");
        assert_eq!(proc.output_method().as_deref(), Some("html"));

        proc.set_parameter(None, "heading", "Custom");
        assert_eq!(
            proc.get_parameter(None, "heading").as_deref(),
            Some("Custom")
        );

        let first = proc
            .transform_to_string_inner(SAMPLE_XML)
            .expect("first transform should succeed");
        assert_eq!(first, "<h1>Custom - World</h1>");

        proc.remove_parameter(None, "heading");
        assert_eq!(proc.get_parameter(None, "heading"), None);
        let second = proc
            .transform_to_string_inner(SAMPLE_XML)
            .expect("second transform should succeed");
        assert_eq!(second, "<h1>Hello WASM - World</h1>");

        proc.set_parameter(None, "heading", "Temp");
        proc.clear_parameters();
        assert_eq!(proc.get_parameter(None, "heading"), None);
    }

    #[test]
    fn processor_preloaded_resources_support_include_and_document() {
        let main_xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:output method="text"/>
  <xsl:include href="common.xsl"/>
  <xsl:template match="/doc">
    <xsl:call-template name="emit-note"/>
    <xsl:value-of select="document('extra.xml')/extra"/>
  </xsl:template>
</xsl:stylesheet>"#;

        let common_xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template name="emit-note">Note:</xsl:template>
</xsl:stylesheet>"#;

        let extra_xml = "<extra>Loaded</extra>";

        // Blocked when allow_external_resources is false (secure default).
        let mut blocked = WasmXsltProcessor::new();
        blocked.set_base_uri(Some("https://example.com/xsl/main.xsl".to_owned()));
        blocked.set_resource("https://example.com/xsl/common.xsl", common_xsl);
        assert!(blocked.import_stylesheet_inner(main_xsl).is_err());

        // Allowed when opted in with preloaded resources.
        let mut proc = WasmXsltProcessor::new();
        proc.set_allow_external_resources(true);
        proc.set_base_uri(Some("https://example.com/xsl/main.xsl".to_owned()));
        proc.set_resource("https://example.com/xsl/common.xsl", common_xsl);
        proc.set_resource("https://example.com/xsl/extra.xml", extra_xml);
        assert_eq!(proc.resource_count(), 2);

        proc.import_stylesheet_inner(main_xsl)
            .expect("preloaded include should compile");
        let output = proc
            .transform_to_string_inner(SAMPLE_XML)
            .expect("preloaded document() should resolve");
        assert_eq!(output.trim(), "Note:Loaded");

        proc.reset();
        assert_eq!(proc.resource_count(), 0);
        assert!(proc.output_method().is_none());
        assert!(proc.transform_to_string_inner(SAMPLE_XML).is_err());
    }
}
