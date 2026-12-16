//! Step 2B-2 (ADR-0011): `key()` in match patterns (XSLT 1.0 section 5.2).
//! Template rules, `xsl:number` `count` and `from`, and `xsl:key` `match`
//! all resolve `key()` anchors through the transformation's shared key index.

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

const SOURCE: &str = r#"<doc>
  <item id="a" kind="x"><sub>a1</sub></item>
  <item id="b" kind="y"><sub>b1</sub><sub>b2</sub></item>
  <item id="c" kind="x"><sub>c1</sub></item>
</doc>"#;

fn stylesheet(extra_ns: &str, top: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}" {extra_ns}>
             <xsl:output method="text"/>
             {top}
           </xsl:stylesheet>"#
    )
}

fn transform(xsl: &str) -> Result<String, XsltError> {
    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(xsl, &config)?;
    stylesheet.transform(SOURCE)
}

fn run(extra_ns: &str, top: &str) -> String {
    transform(&stylesheet(extra_ns, top)).expect("transform should succeed")
}

/// key-030 style: a template matches through `key()` before any XPath
/// expression has called `key()`, so the pattern itself must build the index.
#[test]
fn template_matches_key_pattern_without_prior_key_call() {
    let output = run(
        "",
        r#"<xsl:key name="by-kind" match="item" use="@kind"/>
           <xsl:template match="/"><xsl:apply-templates select="doc/item"/></xsl:template>
           <xsl:template match="key('by-kind', 'x')">[<xsl:value-of select="@id"/>]</xsl:template>
           <xsl:template match="item">(<xsl:value-of select="@id"/>)</xsl:template>"#,
    );
    assert_eq!(output, "[a](b)[c]");
}

/// key-038 to key-041 style: a key anchor followed by `//` steps and a
/// predicate.
#[test]
fn key_anchor_with_descendant_steps_and_predicate() {
    let output = run(
        "",
        r#"<xsl:key name="by-id" match="item" use="@id"/>
           <xsl:template match="/"><xsl:apply-templates select="//sub"/></xsl:template>
           <xsl:template match="key('by-id', 'b')//sub[starts-with(., 'b2')]">!</xsl:template>
           <xsl:template match="sub">.</xsl:template>"#,
    );
    assert_eq!(output, "..!.");
}

/// A union whose first branch is a key anchor still tries the other branch.
#[test]
fn union_with_key_branch() {
    let output = run(
        "",
        r#"<xsl:key name="by-id" match="item" use="@id"/>
           <xsl:template match="/"><xsl:apply-templates select="doc/item"/></xsl:template>
           <xsl:template match="key('by-id', 'a') | item[@id = 'c']">+</xsl:template>
           <xsl:template match="item">-</xsl:template>"#,
    );
    assert_eq!(output, "+-+");
}

/// `xsl:number` `count` with a key pattern counts only the keyed nodes.
#[test]
fn number_count_with_key_pattern() {
    let output = run(
        "",
        r#"<xsl:key name="by-kind" match="item" use="@kind"/>
           <xsl:template match="/">
             <xsl:for-each select="doc/item[@kind = 'x']">
               <xsl:number level="any" count="key('by-kind', 'x')"/>
               <xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
    );
    assert_eq!(output.split_whitespace().collect::<String>(), "1;2;");
}

/// A key name with a prefix is expanded with the pattern's own namespace
/// bindings.
#[test]
fn prefixed_key_name_in_pattern() {
    let output = run(
        r#"xmlns:k="urn:keys""#,
        r#"<xsl:key name="k:by-id" match="item" use="@id"/>
           <xsl:template match="/"><xsl:apply-templates select="doc/item"/></xsl:template>
           <xsl:template match="key('k:by-id', 'b')">B</xsl:template>
           <xsl:template match="item">_</xsl:template>"#,
    );
    assert_eq!(output, "_B_");
}

/// A pattern naming a key that no `xsl:key` declares matches nothing and
/// raises no error.
#[test]
fn undeclared_key_in_pattern_matches_nothing() {
    let output = run(
        "",
        r#"<xsl:template match="/"><xsl:apply-templates select="doc/item"/></xsl:template>
           <xsl:template match="key('missing', 'a')">?</xsl:template>
           <xsl:template match="item">_</xsl:template>"#,
    );
    assert_eq!(output, "___");
}

/// A key whose own `match` uses the same key cannot build its index. The
/// recursion guard turns that into an error instead of a hang.
#[test]
fn recursive_key_in_key_match_is_an_error() {
    let xsl = stylesheet(
        "",
        r#"<xsl:key name="loop" match="key('loop', 'a')" use="@id"/>
           <xsl:template match="/"><xsl:apply-templates select="doc/item"/></xsl:template>
           <xsl:template match="key('loop', 'a')">L</xsl:template>
           <xsl:template match="item">_</xsl:template>"#,
    );
    assert!(transform(&xsl).is_err(), "a self-referencing key must fail");
}

/// Indexes are kept per document: the same key value in the stylesheet,
/// read with `document('')`, matches stylesheet nodes but never source nodes,
/// and the reverse.
#[test]
fn key_index_is_scoped_to_each_document() {
    let output = run(
        r#"xmlns:t="urn:table""#,
        r#"<t:row id="a"/>
           <xsl:key name="by-id" match="item | t:row" use="@id"/>
           <xsl:template match="/">
             <xsl:apply-templates select="document('')//t:row"/>
             <xsl:apply-templates select="doc/item"/>
           </xsl:template>
           <xsl:template match="key('by-id', 'a')">
             <xsl:value-of select="concat('[', local-name(), ']')"/>
           </xsl:template>
           <xsl:template match="t:row | item">_</xsl:template>"#,
    );
    assert_eq!(
        output.split_whitespace().collect::<String>(),
        "[row][item]__"
    );
}
