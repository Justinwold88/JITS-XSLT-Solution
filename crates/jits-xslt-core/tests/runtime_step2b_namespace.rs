//! Step 2B-1 (ADR-0011): computed names for `xsl:element` and
//! `xsl:attribute` with a `namespace` attribute, prefix hints, and the
//! default-namespace rules of XSLT 1.0 sections 7.1.2 and 7.1.3.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

/// Wraps `body` in a stylesheet whose root template runs it, with XML output
/// and no XML declaration. `extra_ns` adds declarations to the stylesheet
/// element.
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

fn run(extra_ns: &str, body: &str) -> String {
    transform(&stylesheet(extra_ns, body)).expect("transform should succeed")
}

/// Test 1 (namespace-3108 and the other unbound-prefix failures): with a
/// `namespace` attribute the prefix in `name` need not be bound, and it is
/// kept in the output.
#[test]
fn element_with_unbound_prefix_and_namespace_keeps_prefix() {
    let output = run(
        "",
        r#"<xsl:element name="az:foo" namespace="http://barz.com/"/>"#,
    );
    assert_eq!(output.trim(), r#"<az:foo xmlns:az="http://barz.com/"/>"#);
}

/// Test 2: an unprefixed name with a `namespace` attribute puts the element
/// in that namespace through the default namespace, not a generated prefix.
#[test]
fn unprefixed_element_with_namespace_uses_default_namespace() {
    let output = run(
        "",
        r#"<xsl:element name="foo" namespace="http://barz.com/"/>"#,
    );
    assert_eq!(output.trim(), r#"<foo xmlns="http://barz.com/"/>"#);
}

/// Test 3: `namespace=""` drops the prefix and puts the element in no
/// namespace, undeclaring an inherited default namespace.
#[test]
fn empty_namespace_drops_prefix_inside_default_namespace() {
    let output = run(
        "",
        r#"<out xmlns="http://default.uri/"><xsl:element name="az:foo" namespace=""/></out>"#,
    );
    assert_eq!(
        output.trim(),
        r#"<out xmlns="http://default.uri/"><foo xmlns=""/></out>"#
    );
}

/// Test 4: an attribute whose prefix the element already binds to another
/// URI gets a generated prefix, and the element's binding is kept. (The
/// element uses `p` itself here, because literal result elements do not yet
/// copy unused namespace declarations; see the PDF's "Not in this patch".)
#[test]
fn attribute_prefix_collision_keeps_element_binding() {
    let output = run(
        "",
        r#"<p:out xmlns:p="http://a.uri/"><xsl:attribute name="p:a" namespace="http://b.uri/">v</xsl:attribute></p:out>"#,
    );
    let trimmed = output.trim();
    assert!(
        trimmed.contains(r#"xmlns:p="http://a.uri/""#),
        "element binding lost: {trimmed}"
    );
    assert!(
        trimmed.contains(r#"xmlns:ns0="http://b.uri/""#) && trimmed.contains(r#"ns0:a="v""#),
        "attribute was not given a generated prefix: {trimmed}"
    );
    assert!(
        !trimmed.contains(r#"xmlns:p="http://b.uri/""#),
        "attribute overwrote the element's prefix: {trimmed}"
    );
}

/// Test 5: an unprefixed `xsl:attribute` is in no namespace even when the
/// stylesheet declares a default namespace.
#[test]
fn unprefixed_attribute_ignores_stylesheet_default_namespace() {
    let output = run(
        r#"xmlns="http://default.uri/""#,
        r#"<xsl:element name="out" namespace=""><xsl:attribute name="a">v</xsl:attribute></xsl:element>"#,
    );
    assert_eq!(output.trim(), r#"<out a="v"/>"#);
}

/// Test 6: without a `namespace` attribute an undeclared prefix is still an
/// error.
#[test]
fn element_with_unbound_prefix_and_no_namespace_is_an_error() {
    let result = transform(&stylesheet("", r#"<xsl:element name="nope:foo"/>"#));
    assert!(
        matches!(result, Err(XsltError::Runtime(_))),
        "expected a runtime error, got {result:?}"
    );
}

/// An unprefixed `xsl:element` without a `namespace` attribute takes the
/// default namespace in scope on the instruction (section 7.1.2).
#[test]
fn unprefixed_element_without_namespace_uses_stylesheet_default() {
    let output = run(
        r#"xmlns="http://default.uri/""#,
        r#"<xsl:element name="foo"/>"#,
    );
    assert_eq!(output.trim(), r#"<foo xmlns="http://default.uri/"/>"#);
}

/// The reserved `xmlns` prefix is rejected even with a `namespace` attribute.
#[test]
fn xmlns_prefix_is_rejected() {
    let result = transform(&stylesheet(
        "",
        r#"<xsl:element name="xmlns:foo" namespace="http://barz.com/"/>"#,
    ));
    assert!(
        matches!(result, Err(XsltError::Runtime(_))),
        "got {result:?}"
    );
}
