//! Step 3.4 / Gate 3 TDD acceptance test matrix (ADR-0010).
//!
//! Each test starts `#[ignore]` and is enabled milestone-by-milestone as
//! Milestones M1–M4 land in `jits-xslt-core`:
//! - M1: `document("")` self-lookup & secure external-resource blocking
//! - M2: `generate-id()` & `unparsed-entity-uri()`
//! - M3: `xsl:namespace-alias` (prefixed, `#default`, import precedence)
//! - M4: HTML §16.2 `<head>` `<meta http-equiv="Content-Type">` & `US-ASCII`/`ISO-8859-1` output

use std::fs;
use std::path::PathBuf;

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

fn run(xsl: &str, xml: &str) -> String {
    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(xsl, &config).expect("stylesheet should compile");
    stylesheet.transform(xml).expect("transform should succeed")
}

fn corpus_path(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(file)
}

// ---------------------------------------------------------------------------
// M1: document() (§12.1)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Step 3.4 M1: document()"]
fn document_empty_string_reads_stylesheet_lookup_table_under_secure_defaults() {
    let xsl = r#"<xsl:stylesheet version="1.0"
        xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:lut="urn:jits:lut"
        exclude-result-prefixes="lut">
      <xsl:output method="text"/>
      <lut:codes>
        <lut:entry key="US">United States</lut:entry>
        <lut:entry key="DE">Germany</lut:entry>
      </lut:codes>
      <xsl:template match="/order">
        <xsl:variable name="c" select="@country"/>
        <xsl:value-of select="document('')//lut:entry[@key = $c]"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    let out = run(xsl, r#"<order country="DE"/>"#);
    assert_eq!(out, "Germany");
}

#[test]
#[ignore = "Step 3.4 M1: document()"]
fn document_blocks_external_uri_when_external_resources_disabled() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/">
        <xsl:value-of select="document('other.xml')/root"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(xsl, &config).expect("stylesheet should compile");
    let err = stylesheet
        .transform("<doc/>")
        .expect_err("external document() must be rejected under secure defaults");
    assert!(
        matches!(err, XsltError::ExternalResourceDisabled(_)),
        "expected ExternalResourceDisabled, got: {err:?}"
    );
}

#[test]
#[ignore = "Step 3.4 M1: document()"]
fn document_empty_nodeset_argument_returns_empty_nodeset() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/doc">
        <xsl:value-of select="count(document(missing))"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    assert_eq!(run(xsl, "<doc/>"), "0");
}

// ---------------------------------------------------------------------------
// M2: generate-id() and unparsed-entity-uri() (§12.4)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Step 3.4 M2: generate-id()"]
fn generate_id_is_stable_unique_and_valid_ncname() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/doc">
        <xsl:variable name="a1" select="generate-id(item[1])"/>
        <xsl:variable name="a2" select="generate-id(item[1])"/>
        <xsl:variable name="b1" select="generate-id(item[2])"/>
        <xsl:variable name="empty" select="generate-id(nonexistent)"/>
        <xsl:value-of select="concat($a1 = $a2, '|', $a1 != $b1, '|', string-length($empty), '|', $a1)"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    let out = run(xsl, "<doc><item>A</item><item>B</item></doc>");
    let parts: Vec<&str> = out.split('|').collect();
    assert_eq!(parts.len(), 4, "unexpected output: {out}");
    assert_eq!(parts[0], "true", "generate-id must be stable");
    assert_eq!(parts[1], "true", "distinct nodes must get distinct IDs");
    assert_eq!(parts[2], "0", "empty node-set must yield empty string");
    let id = parts[3];
    assert!(!id.is_empty(), "non-empty node must yield non-empty ID");
    assert!(
        id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()),
        "generated ID must start with an ASCII letter: {id}"
    );
    assert!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "generated ID must be ASCII NCName-safe: {id}"
    );
}

#[test]
#[ignore = "Step 3.4 M2: generate-id()"]
fn generate_id_defaults_to_context_node_and_distinguishes_attributes() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/doc">
        <xsl:value-of select="concat(generate-id() = generate-id(.), '|', generate-id(.) != generate-id(@id))"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    assert_eq!(run(xsl, r#"<doc id="x"/>"#), "true|true");
}

#[test]
#[ignore = "Step 3.4 M2: generate-id()"]
fn generate_id_uses_first_node_in_document_order() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/doc">
        <xsl:value-of select="generate-id(item[2] | item[1]) = generate-id(item[1])"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    assert_eq!(run(xsl, "<doc><item/><item/></doc>"), "true");
}

#[test]
#[ignore = "Step 3.4 M2: unparsed-entity-uri()"]
fn unparsed_entity_uri_resolves_dtd_ndata_entities_and_missing_is_empty() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text"/>
      <xsl:template match="/doc">
        <xsl:value-of select="concat(unparsed-entity-uri('logo'), '|', unparsed-entity-uri('missing'))"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    let xml = r#"<!DOCTYPE doc [
      <!NOTATION png SYSTEM "image/png">
      <!ENTITY logo SYSTEM "https://example.org/assets/logo.png" NDATA png>
    ]>
    <doc/>"#;

    assert_eq!(run(xsl, xml), "https://example.org/assets/logo.png|");
}

// ---------------------------------------------------------------------------
// M3: xsl:namespace-alias (§7.1.1)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Step 3.4 M3: xsl:namespace-alias"]
fn namespace_alias_generates_xslt_stylesheet_from_prefixed_alias() {
    let xsl = r#"<xsl:stylesheet version="1.0"
        xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:axsl="http://www.w3.org/1999/XSL/TransformAlias">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="axsl" result-prefix="xsl"/>
      <xsl:template match="/spec">
        <axsl:stylesheet version="1.0">
          <axsl:template match="/">
            <out><xsl:value-of select="@name"/></out>
          </axsl:template>
        </axsl:stylesheet>
      </xsl:template>
    </xsl:stylesheet>"#;

    let out = run(xsl, r#"<spec name="demo"/>"#);
    assert!(
        out.contains("http://www.w3.org/1999/XSL/Transform"),
        "expected aliased XSLT namespace URI in output: {out}"
    );
    assert!(
        !out.contains("http://www.w3.org/1999/XSL/TransformAlias"),
        "alias namespace URI should not appear in output: {out}"
    );
    assert!(out.contains("<out>demo</out>"), "unexpected output: {out}");
}

#[test]
#[ignore = "Step 3.4 M3: xsl:namespace-alias"]
fn namespace_alias_supports_default_prefix_keyword() {
    let xsl = r##"<xsl:stylesheet version="1.0"
        xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns="urn:example:source"
        xmlns:out="urn:example:target">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="#default" result-prefix="out"/>
      <xsl:template match="/">
        <item>ok</item>
      </xsl:template>
    </xsl:stylesheet>"##;

    let out = run(xsl, "<root/>");
    assert!(
        out.contains("urn:example:target"),
        "expected target namespace URI in output: {out}"
    );
    assert!(
        !out.contains("urn:example:source"),
        "source default namespace URI should be aliased away: {out}"
    );
}

#[test]
#[ignore = "Step 3.4 M3: xsl:namespace-alias"]
fn namespace_alias_rewrites_prefixed_literal_attributes() {
    let xsl = r#"<xsl:stylesheet version="1.0"
        xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:axsl="http://www.w3.org/1999/XSL/TransformAlias">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="axsl" result-prefix="xsl"/>
      <xsl:template match="/">
        <html axsl:version="1.0"/>
      </xsl:template>
    </xsl:stylesheet>"#;

    let out = run(xsl, "<root/>");
    assert!(
        out.contains("http://www.w3.org/1999/XSL/Transform"),
        "expected aliased attribute namespace URI: {out}"
    );
    assert!(
        !out.contains("http://www.w3.org/1999/XSL/TransformAlias"),
        "alias namespace URI should not remain on attribute: {out}"
    );
}

// ---------------------------------------------------------------------------
// M4: HTML §16.2 <head> <meta> & Output Encodings
// ---------------------------------------------------------------------------

#[test]
#[ignore = "Step 3.4 M4: HTML meta injection"]
fn html_output_injects_content_type_meta_inside_head() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="html" encoding="UTF-8" indent="no"/>
      <xsl:template match="/">
        <html><head><title>Test</title></head><body><p>Hi</p></body></html>
      </xsl:template>
    </xsl:stylesheet>"#;

    let out = run(xsl, "<root/>");
    let head_pos = out.find("<head>").expect("output should contain <head>");
    let meta_pos = out
        .find(r#"<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">"#)
        .expect("output should contain §16.2 Content-Type meta tag");
    let title_pos = out
        .find("<title>Test</title>")
        .expect("output should contain <title>");
    assert!(
        head_pos < meta_pos && meta_pos < title_pos,
        "meta tag must appear immediately inside <head> before <title>: {out}"
    );
}

#[test]
#[ignore = "Step 3.4 M4: HTML meta injection"]
fn rss2_corpus_stylesheet_emits_head_content_type_meta() {
    let xsl = fs::read_to_string(corpus_path("01-rss2-feed.xsl")).expect("read rss2 xsl");
    let xml = fs::read_to_string(corpus_path("01-rss2-feed.xml")).expect("read rss2 xml");
    let out = run(&xsl, &xml);
    assert!(
        out.contains(r#"<meta http-equiv="Content-Type" content="text/html; charset=UTF-8">"#),
        "01-rss2-feed.xsl should emit §16.2 meta inside <head>: {out}"
    );
}

#[test]
#[ignore = "Step 3.4 M4: output encodings"]
fn xml_output_supports_iso_8859_1_and_us_ascii_encodings() {
    let xsl_ascii = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="xml" encoding="US-ASCII" omit-xml-declaration="yes"/>
      <xsl:template match="/"><p>caf&#xE9; &#x20AC;</p></xsl:template>
    </xsl:stylesheet>"#;
    let out_ascii = run(xsl_ascii, "<r/>");
    assert!(
        out_ascii.is_ascii(),
        "US-ASCII output must escape non-ASCII characters as character references: {out_ascii}"
    );
    assert!(
        out_ascii.contains("caf&#") && out_ascii.contains(';'),
        "expected numeric character reference in US-ASCII output: {out_ascii}"
    );

    let xsl_latin1 = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="xml" encoding="ISO-8859-1" omit-xml-declaration="yes"/>
      <xsl:template match="/"><p>caf&#xE9; &#x20AC;</p></xsl:template>
    </xsl:stylesheet>"#;
    let out_latin1 = run(xsl_latin1, "<r/>");
    assert!(
        !out_latin1.contains('\u{20AC}'),
        "Euro sign (> U+00FF) must be escaped in ISO-8859-1 output: {out_latin1}"
    );
}
