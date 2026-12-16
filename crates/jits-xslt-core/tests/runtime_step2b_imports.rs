//! Step 2B-4 (ADR-0011): `xsl:import` inside an included module (XSLT 1.0
//! section 2.6.2), stylesheet text on both sides of a comment (section 3.4),
//! and element content whitespace in source documents with a DTD
//! (XML 1.0 section 2.10).

use std::collections::HashMap;

use jits_xslt_core::{EngineConfig, ResourceLoader, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";
const BASE: &str = "https://example.test/";

struct MemoryLoader {
    resources: HashMap<String, String>,
}

impl ResourceLoader for MemoryLoader {
    fn load(&self, uri: &str) -> Result<String, XsltError> {
        self.resources
            .get(uri)
            .cloned()
            .ok_or_else(|| XsltError::Compile(format!("missing test resource `{uri}`")))
    }
}

fn module(body: &str) -> String {
    format!(r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}">{body}</xsl:stylesheet>"#)
}

fn compile(main: &str, files: &[(&str, String)]) -> Result<Stylesheet, XsltError> {
    let loader = MemoryLoader {
        resources: files
            .iter()
            .map(|(name, text)| (format!("{BASE}{name}"), text.clone()))
            .collect(),
    };
    let config = EngineConfig {
        allow_external_resources: true,
        ..EngineConfig::secure_defaults()
    };
    Stylesheet::compile_with_loader(main, &config, &loader, Some(&format!("{BASE}main.xsl")))
}

fn run(xsl: &str, xml: &str) -> String {
    let stylesheet =
        Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).expect("stylesheet compiles");
    stylesheet.transform(xml).expect("transform succeeds")
}

/// import-0501 style: an `xsl:include` after other declarations brings in a
/// module that starts with its own `xsl:import`. That is allowed, and the
/// imported rule has lower precedence than the including stylesheet's.
#[test]
fn included_module_may_start_with_import() {
    let files = [
        (
            "inc.xsl",
            module(r#"<xsl:import href="imp.xsl"/><xsl:template match="b">inc</xsl:template>"#),
        ),
        (
            "imp.xsl",
            module(
                r#"<xsl:template match="a">imp-a</xsl:template>
                   <xsl:template match="b">imp-b</xsl:template>"#,
            ),
        ),
    ];
    let main = module(
        r#"<xsl:output method="text"/>
           <xsl:template match="/"><xsl:apply-templates select="r/*"/></xsl:template>
           <xsl:include href="inc.xsl"/>"#,
    );
    let stylesheet = compile(&main, &files).expect("an import inside an included module is valid");
    assert_eq!(
        stylesheet.transform("<r><a/>,<b/></r>").unwrap(),
        "imp-ainc"
    );
}

/// The import-first rule still applies inside each module: an `xsl:import`
/// after an `xsl:include` in the same module is an error.
#[test]
fn import_after_include_in_the_same_module_is_an_error() {
    let files = [("inc.xsl", module("")), ("imp.xsl", module(""))];
    let main = module(r#"<xsl:include href="inc.xsl"/><xsl:import href="imp.xsl"/>"#);
    assert!(compile(&main, &files).is_err());
}

/// The rule also applies inside the included module itself.
#[test]
fn import_after_a_declaration_in_an_included_module_is_an_error() {
    let files = [
        (
            "inc.xsl",
            module(r#"<xsl:template match="b"/><xsl:import href="imp.xsl"/>"#),
        ),
        ("imp.xsl", module("")),
    ];
    let main = module(r#"<xsl:include href="inc.xsl"/>"#);
    assert!(compile(&main, &files).is_err());
}

/// id-016 style: text on both sides of a comment in a template is one run,
/// so the whitespace after the comment is kept.
#[test]
fn stylesheet_text_is_merged_across_comments() {
    let xsl = module(
        r#"<xsl:output method="text"/>
           <xsl:template match="/">a<!-- note -->  <xsl:value-of select="'b'"/></xsl:template>"#,
    );
    assert_eq!(run(&xsl, "<r/>"), "a  b");
}

/// A run that is still whitespace only after merging is stripped as before.
#[test]
fn whitespace_only_text_around_a_comment_is_still_stripped() {
    let xsl = module(
        r#"<xsl:output method="text"/>
           <xsl:template match="/">  <!-- note -->  <xsl:value-of select="'b'"/></xsl:template>"#,
    );
    assert_eq!(run(&xsl, "<r/>"), "b");
}

fn text_children(xml: &str) -> String {
    let xsl = module(
        r#"<xsl:output method="text"/>
           <xsl:template match="/"><xsl:value-of select="count(/r/text())"/></xsl:template>"#,
    );
    run(&xsl, xml)
}

/// id-003 style: whitespace between children of an element the DTD declares
/// with element-only content gets no text node.
#[test]
fn element_content_whitespace_is_dropped() {
    let xml = "<!DOCTYPE r [<!ELEMENT r (a*)><!ELEMENT a EMPTY>]>\n<r>\n  <a/>\n  <a/>\n</r>";
    assert_eq!(text_children(xml), "0");
}

/// Mixed content, `ANY` and documents without a declaration keep their
/// whitespace text nodes.
#[test]
fn whitespace_in_mixed_or_undeclared_content_is_kept() {
    let mixed = "<!DOCTYPE r [<!ELEMENT r (#PCDATA|a)*>]>\n<r>\n  <a/>\n</r>";
    let any = "<!DOCTYPE r [<!ELEMENT r ANY>]>\n<r>\n  <a/>\n</r>";
    let none = "<r>\n  <a/>\n</r>";
    assert_eq!(text_children(mixed), "2");
    assert_eq!(text_children(any), "2");
    assert_eq!(text_children(none), "2");
}
