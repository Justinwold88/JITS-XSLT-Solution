//! PR 2C-3: empty instructions, comment text, and the namespace nodes that
//! literal result elements copy from the stylesheet.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn compile(version: &str, root_attributes: &str, body: &str) -> Result<Stylesheet, XsltError> {
    let xsl = format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="{XSL_NS}" {root_attributes}>
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    );
    Stylesheet::compile(&xsl, &EngineConfig::secure_defaults())
}

fn run(root_attributes: &str, template: &str) -> String {
    let body = format!(r#"<xsl:template match="/">{template}</xsl:template>"#);
    compile("1.0", root_attributes, &body)
        .expect("stylesheet compiles")
        .transform("<doc/>")
        .expect("transform runs")
}

fn compile_error(version: &str, template: &str) -> String {
    let body = format!(r#"<xsl:template match="/">{template}</xsl:template>"#);
    match compile(version, "", &body) {
        Err(XsltError::Compile(message)) => message,
        other => panic!("expected a compile error, got {other:?}"),
    }
}

// Empty instructions (XSLT 1.0 sections 5.6, 7.6.1, 7.7, 10 and 11.3).

/// copy-0104: an element inside xsl:copy-of is an error.
#[test]
fn copy_of_with_a_child_element_is_an_error() {
    let message = compile_error(
        "1.0",
        r#"<out><xsl:copy-of select="."><in/></xsl:copy-of></out>"#,
    );
    assert_eq!(message, "xsl:copy-of must be empty");
}

/// The same holds in forwards-compatible mode, as in copy-0104 itself.
#[test]
fn copy_of_with_a_child_is_an_error_in_forwards_compatible_mode() {
    let message = compile_error(
        "2.0",
        r#"<out><xsl:copy-of select="."><in/></xsl:copy-of></out>"#,
    );
    assert_eq!(message, "xsl:copy-of must be empty");
}

/// Text inside xsl:value-of, xsl:number, xsl:apply-imports or xsl:sort is
/// an error too.
#[test]
fn other_empty_instructions_reject_content() {
    for template in [
        r#"<xsl:value-of select="1">x</xsl:value-of>"#,
        r#"<xsl:number>x</xsl:number>"#,
        r#"<xsl:apply-imports><in/></xsl:apply-imports>"#,
        r#"<xsl:apply-templates><xsl:sort>x</xsl:sort></xsl:apply-templates>"#,
    ] {
        let message = compile_error("1.0", template);
        assert!(message.ends_with("must be empty"), "{template}: {message}");
    }
}

/// Whitespace inside an empty instruction is allowed.
#[test]
fn whitespace_inside_an_empty_instruction_is_allowed() {
    let out = run(
        "",
        "<out><xsl:value-of select=\"1\">\n  </xsl:value-of></out>",
    );
    assert_eq!(out, "<out>1</out>");
}

/// Later XSLT versions give xsl:value-of content, so a version 2.0
/// stylesheet that uses it still compiles here.
#[test]
fn value_of_content_is_allowed_in_forwards_compatible_mode() {
    let body = r#"<xsl:template match="/"><out><xsl:value-of select="1">x</xsl:value-of></out></xsl:template>"#;
    let stylesheet = compile("2.0", "", body).expect("stylesheet compiles");
    assert_eq!(stylesheet.transform("<doc/>").unwrap(), "<out>1</out>");
}

// Comment text (section 7.4).

/// construct-node-007: `--` and a trailing `-` get a space.
#[test]
fn comment_hyphens_are_separated() {
    let out = run(
        "",
        "<out><xsl:comment> Testing the double --</xsl:comment><xsl:comment> Testing the single -</xsl:comment></out>",
    );
    assert_eq!(
        out,
        "<out><!-- Testing the double - - --><!-- Testing the single - --></out>"
    );
}

/// Three hyphens in a row become three separated hyphens.
#[test]
fn comment_runs_of_hyphens_are_all_separated() {
    let out = run("", "<out><xsl:comment>a---b</xsl:comment></out>");
    assert_eq!(out, "<out><!--a- - -b--></out>");
}

/// A single hyphen inside the text is left alone.
#[test]
fn comment_single_inner_hyphen_is_unchanged() {
    let out = run("", "<out><xsl:comment>a-b</xsl:comment></out>");
    assert_eq!(out, "<out><!--a-b--></out>");
}

/// Processing-instruction data keeps its existing `?>` fix-up (section 7.3).
#[test]
fn processing_instruction_question_mark_is_separated() {
    let out = run(
        "",
        r#"<out><xsl:processing-instruction name="pi">a ?&gt; b</xsl:processing-instruction></out>"#,
    );
    assert_eq!(out, "<out><?pi a ? > b?></out>");
}

// Namespace nodes on literal result elements (section 7.1.1).

/// attribute-0601 and namespace-1601: a stylesheet namespace is copied to
/// the literal result element even when nothing uses it.
#[test]
fn stylesheet_namespaces_are_copied() {
    let out = run(r#"xmlns:ped="http://ped.test.com""#, "<root><Out/></root>");
    assert_eq!(
        out,
        r#"<root xmlns:ped="http://ped.test.com"><Out/></root>"#
    );
}

/// The XSLT namespace itself is never copied.
#[test]
fn xslt_namespace_is_not_copied() {
    let out = run("", "<root/>");
    assert_eq!(out, "<root/>");
}

/// exclude-result-prefixes on xsl:stylesheet removes the namespace.
#[test]
fn exclude_result_prefixes_on_the_stylesheet() {
    let out = run(
        r#"xmlns:a="urn:a" xmlns:b="urn:b" exclude-result-prefixes="a""#,
        "<root/>",
    );
    assert_eq!(out, r#"<root xmlns:b="urn:b"/>"#);
}

/// xsl:exclude-result-prefixes on a literal result element covers it and
/// its descendants, but not its parent.
#[test]
fn exclude_result_prefixes_on_a_literal_result_element() {
    let out = run(
        r#"xmlns:a="urn:a""#,
        r#"<root><inner xsl:exclude-result-prefixes="a"><leaf/></inner></root>"#,
    );
    assert_eq!(
        out,
        r#"<root xmlns:a="urn:a"><inner><leaf/></inner></root>"#
    );
}

/// `#default` excludes the default namespace, but an element in that
/// namespace still declares it, because its name needs it.
#[test]
fn hash_default_excludes_the_default_namespace() {
    let out = run(
        r##"xmlns="urn:d" xmlns:a="urn:a" exclude-result-prefixes="#default a""##,
        "<root/>",
    );
    assert_eq!(out, r#"<root xmlns="urn:d"/>"#);
}

/// Extension namespaces are not copied (section 14.1).
#[test]
fn extension_namespaces_are_not_copied() {
    let out = run(
        r#"xmlns:ext="urn:ext" extension-element-prefixes="ext""#,
        "<root/>",
    );
    assert_eq!(out, "<root/>");
}

/// A namespace already declared on an ancestor is not declared again.
#[test]
fn copied_namespace_is_declared_once() {
    let out = run(r#"xmlns:a="urn:a""#, "<root><child/></root>");
    assert_eq!(out, r#"<root xmlns:a="urn:a"><child/></root>"#);
}

/// xsl:namespace-alias replaces the URI of a copied namespace node.
#[test]
fn copied_namespace_follows_namespace_alias() {
    let out = run(
        r#"xmlns:a="urn:alias" xmlns:r="urn:real" exclude-result-prefixes="r""#,
        r#"<root/>"#,
    );
    // Without an alias, `a` is copied as it is.
    assert_eq!(out, r#"<root xmlns:a="urn:alias"/>"#);
    let body = r#"<xsl:namespace-alias stylesheet-prefix="a" result-prefix="r"/>
        <xsl:template match="/"><root/></xsl:template>"#;
    let aliased = compile(
        "1.0",
        r#"xmlns:a="urn:alias" xmlns:r="urn:real" exclude-result-prefixes="r""#,
        body,
    )
    .expect("stylesheet compiles")
    .transform("<doc/>")
    .unwrap();
    assert_eq!(aliased, r#"<root xmlns:a="urn:real"/>"#);
}
