//! Step 2C-1 (ADR-0012): XSLT 1.0 §14.1 extension elements
//! (`extension-element-prefixes` / `xsl:extension-element-prefixes`) and §15
//! `xsl:fallback` behavior.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn stylesheet(extra_ns: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}" {extra_ns}>
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             <xsl:template match="/">{body}</xsl:template>
           </xsl:stylesheet>"#
    )
}

fn transform(xsl: &str) -> Result<String, XsltError> {
    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(xsl, &config)?;
    stylesheet.transform("<doc/>")
}

#[test]
fn extension_element_on_stylesheet_uses_fallback() {
    let xsl = stylesheet(
        r#"xmlns:ext="http://example.com/ext" extension-element-prefixes="ext" exclude-result-prefixes="ext""#,
        r#"<testing><ext:foo><ignored/><xsl:fallback>fallback</xsl:fallback></ext:foo></testing>"#,
    );
    assert_eq!(transform(&xsl).unwrap(), "<testing>fallback</testing>");
}

#[test]
fn extension_element_on_lre_uses_multiple_fallbacks_in_order() {
    let xsl = stylesheet(
        "",
        r#"<out xsl:extension-element-prefixes="burroughs cdc"
                xmlns:burroughs="http://www.burroughs.com/"
                xmlns:cdc="http://www.cdc.com/">
             <cdc:non-existent processing="magic">
               <bananas/>
               <pie>PIE!</pie>
               <xsl:fallback>Fallback 1 </xsl:fallback>
               <xsl:fallback>Fallback 2</xsl:fallback>
             </cdc:non-existent>
           </out>"#,
    );
    let out = transform(&xsl).unwrap();
    assert!(
        out.contains("Fallback 1 Fallback 2"),
        "expected both fallbacks in order, got: {out}"
    );
    assert!(
        !out.contains("PIE!") && !out.contains("bananas") && !out.contains("non-existent"),
        "non-fallback children and extension tag must not be emitted, got: {out}"
    );
}

#[test]
fn unexecuted_extension_element_without_fallback_does_not_error() {
    let xsl = stylesheet(
        r#"xmlns:ext="http://example.com/ext" extension-element-prefixes="ext" exclude-result-prefixes="ext""#,
        r#"<testing><xsl:if test="false()"><ext:foo/></xsl:if>ok</testing>"#,
    );
    assert_eq!(transform(&xsl).unwrap(), "<testing>ok</testing>");
}

#[test]
fn executed_extension_element_without_fallback_is_runtime_error() {
    let xsl = stylesheet(
        r#"xmlns:ext="http://example.com/ext" extension-element-prefixes="ext""#,
        r#"<testing><ext:foo/></testing>"#,
    );
    let err =
        transform(&xsl).expect_err("instantiated unknown extension without fallback must fail");
    assert!(
        matches!(err, XsltError::Runtime(_)),
        "expected runtime error, got: {err:?}"
    );
}

#[test]
fn extension_element_default_token_maps_default_namespace() {
    let xsl = stylesheet(
        r##"xmlns="http://example.com/default-ext" extension-element-prefixes="#default""##,
        r#"<xsl:element name="out" namespace=""><widget><xsl:fallback>ok</xsl:fallback></widget></xsl:element>"#,
    );
    assert_eq!(transform(&xsl).unwrap(), "<out>ok</out>");
}

#[test]
fn fallback_inside_known_instruction_is_noop() {
    let xsl = stylesheet(
        "",
        r#"<out><xsl:for-each select="/"><xsl:fallback>nope</xsl:fallback>ok</xsl:for-each></out>"#,
    );
    assert_eq!(transform(&xsl).unwrap(), "<out>ok</out>");
}

#[test]
fn extension_prefix_scoping_does_not_leak_to_siblings() {
    let xsl = stylesheet(
        r#"xmlns:ext="http://example.com/ext""#,
        r#"<root>
             <a xsl:extension-element-prefixes="ext"><ext:foo><xsl:fallback>fb</xsl:fallback></ext:foo></a>
             <b><ext:literal/></b>
           </root>"#,
    );
    let out = transform(&xsl).unwrap();
    assert!(
        out.contains("<a>fb</a>"),
        "expected fallback in <a>, got: {out}"
    );
    assert!(
        out.contains("<b><ext:literal/></b>") || out.contains("<ext:literal"),
        "expected literal <ext:literal/> in <b>, got: {out}"
    );
}
