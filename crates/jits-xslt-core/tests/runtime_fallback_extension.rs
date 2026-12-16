//! `xsl:fallback` inside known instructions (XSLT 1.0 section 15) and
//! extension elements declared with `extension-element-prefixes` (XSLT 1.0
//! section 14.1). The engine implements no extension elements, so only their
//! `xsl:fallback` children run.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";
const EXT_NS: &str = "http://example.com/ext";

fn transform(xsl: &str) -> Result<String, XsltError> {
    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(xsl, &config)?;
    stylesheet.transform("<doc/>")
}

fn stylesheet(root_attributes: &str, template: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}" xmlns:ext="{EXT_NS}" {root_attributes}>
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             <xsl:template match="/">{template}</xsl:template>
           </xsl:stylesheet>"#
    )
}

fn run(root_attributes: &str, template: &str) -> String {
    transform(&stylesheet(root_attributes, template)).expect("transform should succeed")
}

/// version-005 style: `xsl:fallback` inside an instruction the engine knows
/// is ignored, and the instruction itself still runs.
#[test]
fn fallback_inside_known_instruction_is_a_no_op() {
    let output = run(
        "",
        r#"<xsl:element name="out">a<xsl:fallback>X</xsl:fallback></xsl:element>"#,
    );
    assert_eq!(output, "<out>a</out>");
}

/// `xsl:fallback` as a direct child of a literal result element is ignored too.
#[test]
fn fallback_inside_literal_result_element_is_a_no_op() {
    let output = run("", r#"<out>a<xsl:fallback>X</xsl:fallback>b</out>"#);
    // The stylesheet's `ext` namespace is copied onto `out` (section 7.1.1).
    assert_eq!(output, format!(r#"<out xmlns:ext="{EXT_NS}">ab</out>"#));
}

/// An element whose prefix the stylesheet names in
/// `extension-element-prefixes` runs its `xsl:fallback` children only.
#[test]
fn extension_element_declared_on_stylesheet_runs_fallback() {
    let output = run(
        r#"extension-element-prefixes="ext""#,
        r#"<out><ext:thing>ignored<xsl:fallback>F</xsl:fallback></ext:thing></out>"#,
    );
    assert_eq!(output, "<out>F</out>");
}

/// Every `xsl:fallback` child runs, in document order.
#[test]
fn extension_element_runs_every_fallback() {
    let output = run(
        r#"extension-element-prefixes="ext""#,
        r#"<out><ext:thing><xsl:fallback>1</xsl:fallback><xsl:fallback>2</xsl:fallback></ext:thing></out>"#,
    );
    assert_eq!(output, "<out>12</out>");
}

/// A literal result element can declare extension prefixes with
/// `xsl:extension-element-prefixes`, and the declaration covers its
/// descendants.
#[test]
fn extension_element_declared_on_literal_result_element() {
    let output = run(
        "",
        r#"<out xsl:extension-element-prefixes="ext"><inner><ext:thing><xsl:fallback>F</xsl:fallback></ext:thing></inner></out>"#,
    );
    assert_eq!(output, "<out><inner>F</inner></out>");
}

/// `#default` names the default namespace.
#[test]
fn hash_default_names_the_default_namespace() {
    let output = run(
        "",
        &format!(
            r##"<out><thing xmlns="{EXT_NS}" xsl:extension-element-prefixes="#default"><xsl:fallback>F</xsl:fallback></thing></out>"##
        ),
    );
    // `out` is outside the `#default` declaration, so it still copies the
    // stylesheet's `ext` namespace (section 7.1.1).
    assert_eq!(output, format!(r#"<out xmlns:ext="{EXT_NS}">F</out>"#));
}

/// Without `extension-element-prefixes`, an element in another namespace is
/// still a literal result element and is copied to the output.
#[test]
fn undeclared_namespace_stays_literal() {
    let output = run(
        "",
        r#"<out><ext:thing>kept<xsl:fallback>F</xsl:fallback></ext:thing></out>"#,
    );
    assert_eq!(
        output,
        format!(r#"<out xmlns:ext="{EXT_NS}"><ext:thing>kept</ext:thing></out>"#)
    );
}

/// An extension element with no `xsl:fallback` is an error when it is
/// instantiated (XSLT 1.0 section 15).
#[test]
fn extension_element_without_fallback_is_an_error() {
    let result = transform(&stylesheet(
        r#"extension-element-prefixes="ext""#,
        r#"<out><ext:thing/></out>"#,
    ));
    assert!(result.is_err(), "expected an error, got {result:?}");
}
