//! Step 2C-3 (ADR-0012): remaining XSLT 1.0 edge cases — empty-element
//! validation (§11.3 / §7.6.1), `xsl:comment` / `xsl:processing-instruction`
//! recovery (§7.4 / §7.3), LRE stylesheet namespace copying (§7.1.1),
//! XPath 1.0 predicate `not((...) or ...)` (§3.4), and `strip-space` `prefix:*`.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn compile_and_run(extra_ns: &str, xml: &str, body: &str) -> Result<String, XsltError> {
    let xsl = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}" {extra_ns}>
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    );
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults())?;
    stylesheet.transform(xml)
}

#[test]
fn copy_of_with_child_element_is_compile_error() {
    let err = compile_and_run(
        "",
        "<doc/>",
        r#"<xsl:template match="/"><out><xsl:copy-of select="."><in/></xsl:copy-of></out></xsl:template>"#,
    )
    .expect_err("xsl:copy-of must reject non-empty content per XSLT 1.0 §11.3");
    assert!(
        matches!(err, XsltError::Compile(_)),
        "expected compile error, got: {err:?}"
    );
}

#[test]
fn value_of_with_child_element_is_compile_error() {
    let err = compile_and_run(
        "",
        "<doc/>",
        r#"<xsl:template match="/"><out><xsl:value-of select="."><in/></xsl:value-of></out></xsl:template>"#,
    )
    .expect_err("xsl:value-of must reject non-empty content per XSLT 1.0 §7.6.1");
    assert!(
        matches!(err, XsltError::Compile(_)),
        "expected compile error, got: {err:?}"
    );
}

#[test]
fn comment_recovers_double_hyphen_and_trailing_hyphen() {
    let out = compile_and_run(
        "",
        "<doc/>",
        r#"<xsl:template match="/"><out><xsl:comment>a--b-</xsl:comment></out></xsl:template>"#,
    )
    .expect("comment recovery should succeed");
    assert_eq!(out, "<out><!--a- -b- --></out>");
}

#[test]
fn processing_instruction_recovers_closing_delimiter() {
    let out = compile_and_run(
        "",
        "<doc/>",
        r#"<xsl:template match="/"><out><xsl:processing-instruction name="pi">data ?&gt; more</xsl:processing-instruction></out></xsl:template>"#,
    )
    .expect("processing-instruction recovery should succeed");
    assert_eq!(out, "<out><?pi data ? > more?></out>");
}

#[test]
fn lre_copies_in_scope_stylesheet_namespaces() {
    let out = compile_and_run(
        r#"xmlns:ped="http://ped.test.com""#,
        "<doc/>",
        r#"<xsl:template match="/"><root><child/></root></xsl:template>"#,
    )
    .expect("transform succeeds");
    assert!(
        out.contains(r#"xmlns:ped="http://ped.test.com""#),
        "expected in-scope stylesheet namespace on <root>, got: {out}"
    );
}

#[test]
fn predicate_not_with_parenthesized_or_and_descendant_equality() {
    let xml = r#"<doc>
        <a squish="1">skip-squish</a>
        <a><b>target</b>skip-target</a>
        <a><b>other</b>winner</a>
    </doc>"#;
    let out = compile_and_run(
        "",
        xml,
        r#"<xsl:template match="doc"><out><xsl:value-of select="a[not(('target'=descendant::*) or @squish)]"/></out></xsl:template>"#,
    )
    .expect("transform succeeds");
    assert_eq!(out, "<out>otherwinner</out>");
}

#[test]
fn strip_space_prefix_wildcard_strips_only_matching_namespace() {
    let xml = r#"<doc xmlns:a="http://a.uri/" xmlns:b="http://b.uri/">
        <a:x>   <a:y/>   </a:x>
        <b:x>   <b:y/>   </b:x>
    </doc>"#;
    let out = compile_and_run(
        r#"xmlns:a="http://a.uri/" xmlns:b="http://b.uri/""#,
        xml,
        r#"<xsl:strip-space elements="doc a:*"/>
           <xsl:template match="/"><o><xsl:copy-of select="doc/*"/></o></xsl:template>"#,
    )
    .expect("transform succeeds");
    assert!(
        out.contains("<a:x") && out.contains("><a:y/></a:x>"),
        "expected whitespace stripped inside a:x, got: {out}"
    );
    assert!(
        out.contains("<b:x") && out.contains("   <b:y/>   "),
        "expected whitespace preserved inside b:x, got: {out}"
    );
}
