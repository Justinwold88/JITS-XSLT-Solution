//! Step 2B-3 (ADR-0011): `xsl:number`. Variables in `count` and `from`
//! predicates, the `from` node counting itself at every level, attribute
//! nodes left out of `level="any"`, and string recovery for values that
//! can't be formatted (XSLT 1.0 section 7.7, erratum E24).

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn stylesheet(top: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}">
             <xsl:output method="text"/>
             {top}
           </xsl:stylesheet>"#
    )
}

fn transform(top: &str, source: &str) -> Result<String, XsltError> {
    let config = EngineConfig::secure_defaults();
    let stylesheet = Stylesheet::compile(&stylesheet(top), &config)?;
    stylesheet.transform(source)
}

fn run(top: &str, source: &str) -> String {
    let output = transform(top, source).expect("transform should succeed");
    output.split_whitespace().collect()
}

/// number-1902: a local variable in a `count` predicate. The third `foo`
/// matches its own pattern, and no earlier sibling has `bar="3"`, so it is
/// numbered 1.
#[test]
fn local_variable_in_count_predicate() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:for-each select="doc/foo">
               <xsl:variable name="n" select="count(preceding-sibling::*) + 1"/>
               <xsl:number count="foo[@bar = $n]"/><xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc><foo bar="1"/><foo bar="9"/><foo bar="3"/></doc>"#,
    );
    assert_eq!(output, "1;;1;");
}

/// number-1601: a template parameter in a `count` predicate, with
/// `level="multiple"`.
#[test]
fn parameter_in_count_predicate_level_multiple() {
    let output = run(
        r#"<xsl:template match="/"><xsl:apply-templates select="//lesson"/></xsl:template>
           <xsl:template match="lesson">
             <xsl:param name="role" select="'tutor'"/>
             <xsl:number level="multiple" count="lesson | unit[@role = $role]"
                         format="1.1"/><xsl:text>;</xsl:text>
           </xsl:template>"#,
        r#"<doc><unit role="tutor"><lesson/><lesson/></unit>
               <unit role="other"><lesson/></unit>
               <unit role="tutor"><lesson/></unit></doc>"#,
    );
    assert_eq!(output, "1.1;1.2;1;2.1;");
}

/// A global variable in a predicate is evaluated before matching.
#[test]
fn global_variable_in_count_predicate() {
    let output = run(
        r#"<xsl:variable name="wanted" select="'y'"/>
           <xsl:template match="/">
             <xsl:for-each select="doc/i[@k = 'y']">
               <xsl:number level="any" count="i[@k = $wanted]"/><xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc><i k="y"/><i k="n"/><i k="y"/></doc>"#,
    );
    assert_eq!(output, "1;2;");
}

/// Template match patterns stay variable-free (XSLT 1.0 section 5.3).
#[test]
fn template_match_still_rejects_variables() {
    let result = transform(
        r#"<xsl:variable name="v" select="'a'"/>
           <xsl:template match="/"><xsl:apply-templates select="doc/*"/></xsl:template>
           <xsl:template match="*[name() = $v]">x</xsl:template>"#,
        "<doc><a/></doc>",
    );
    assert!(result.is_err(), "a variable in a template match must fail");
}

/// number-1801: with `level="any"`, a node matching both `from` and `count`
/// starts the count at 1.
#[test]
fn level_any_counts_the_from_node() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:for-each select="doc/a">
               <xsl:number level="any" count="a" from="a[@mark]"/><xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc><a mark="1"/><a/><a/><a mark="1"/><a/></doc>"#,
    );
    assert_eq!(output, "1;2;3;1;2;");
}

/// number-1501: `level="any"` leaves out attributes other than the node being
/// numbered, because they are not on the preceding or ancestor axes. For
/// `b/@id` that leaves `doc`, `a`, `b` and the attribute itself.
#[test]
fn level_any_leaves_out_other_attributes() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:for-each select="//@id">
               <xsl:number level="any" count="* | @*"/><xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc x="1"><a id="a" y="2"/><b id="b"/></doc>"#,
    );
    assert_eq!(output, "3;4;");
}

/// `level="single"`: the `from` node is in the counted region, so a node
/// that matches both is numbered.
#[test]
fn level_single_counts_the_from_node() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:for-each select="//sec">
               <xsl:number count="sec" from="sec"/><xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc><sec/><sec/></doc>"#,
    );
    assert_eq!(output, "1;2;");
}

/// number-3229: `level="multiple"` includes the `from` node in the list.
#[test]
fn level_multiple_includes_the_from_node() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:for-each select="//c">
               <xsl:number level="multiple" count="b | c" from="b" format="1-1"/>
               <xsl:text>;</xsl:text>
             </xsl:for-each>
           </xsl:template>"#,
        r#"<doc><b/><b><c/><c/></b></doc>"#,
    );
    assert_eq!(output, "2-1;2-2;");
}

/// Erratum E24: NaN, infinities and numbers below 0.5 are written as
/// `string(value)`, with no padding from the format.
#[test]
fn value_below_one_half_or_not_finite_is_written_as_a_string() {
    let output = run(
        r#"<xsl:template match="/">
             <xsl:number value="0" format="01"/><xsl:text>;</xsl:text>
             <xsl:number value="-3" format="01"/><xsl:text>;</xsl:text>
             <xsl:number value="0.4" format="01"/><xsl:text>;</xsl:text>
             <xsl:number value="number('x')"/><xsl:text>;</xsl:text>
             <xsl:number value="1 div 0"/><xsl:text>;</xsl:text>
             <xsl:number value="0.6" format="01"/><xsl:text>;</xsl:text>
           </xsl:template>"#,
        "<doc/>",
    );
    assert_eq!(output, "0;-3;0.4;NaN;Infinity;01;");
}
