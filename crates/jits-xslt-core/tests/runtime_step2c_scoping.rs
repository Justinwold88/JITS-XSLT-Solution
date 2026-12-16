//! Step 2C-2 (ADR-0012): XSLT 1.0 §11.4 top-level variable/param evaluation
//! context (document root, empty local scopes) and §7.1.4 `xsl:attribute-set`
//! variable scoping (globals only, caller current node preserved).

use jits_xslt_core::{EngineConfig, Stylesheet};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn run(xml: &str, body: &str) -> String {
    let xsl = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}">
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    );
    let stylesheet =
        Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).expect("stylesheet compiles");
    stylesheet.transform(xml).expect("transform succeeds")
}

#[test]
fn global_variable_evaluates_against_root_node_not_template_node() {
    let out = run(
        "<doc><element1>hello</element1></doc>",
        r#"<xsl:variable name="v1" select="doc/element1"/>
           <xsl:variable name="v2" select="$v1"/>
           <xsl:template match="doc"><out><xsl:value-of select="$v2"/></out></xsl:template>"#,
    );
    assert_eq!(out, "<out>hello</out>");
}

#[test]
fn global_param_count_and_comment_see_document_root() {
    let out = run(
        "<!--top--><doc><a/><b/></doc>",
        r#"<xsl:param name="children" select="count(*)"/>
           <xsl:param name="c" select="comment()"/>
           <xsl:template match="doc">
             <out><xsl:value-of select="$children"/>:<xsl:value-of select="$c"/></out>
           </xsl:template>"#,
    );
    assert_eq!(out, "<out>1:top</out>");
}

#[test]
fn global_variable_does_not_see_local_template_param_shadowing() {
    let out = run(
        "<doc/>",
        r#"<xsl:variable name="tata" select="$toto"/>
           <xsl:param name="toto" select="'titi'"/>
           <xsl:template match="/">
             <xsl:param name="toto" select="'templ'"/>
             <out><xsl:value-of select="$toto"/>, <xsl:value-of select="$tata"/></out>
           </xsl:template>"#,
    );
    assert_eq!(out, "<out>templ, titi</out>");
}

#[test]
fn global_variable_evaluation_restores_caller_context() {
    let out = run(
        "<doc><item>a</item><item>b</item></doc>",
        r#"<xsl:variable name="root_tag" select="name(*)"/>
           <xsl:template match="/">
             <out>
               <xsl:for-each select="doc/item">
                 <xsl:variable name="local" select="."/>
                 <e pos="{position()}" last="{last()}" root="{$root_tag}" val="{$local}"/>
               </xsl:for-each>
             </out>
           </xsl:template>"#,
    );
    assert_eq!(
        out,
        r#"<out><e pos="1" last="2" root="doc" val="a"/><e pos="2" last="2" root="doc" val="b"/></out>"#
    );
}

#[test]
fn attribute_set_ignores_local_template_variables() {
    let out = run(
        "<doc/>",
        r#"<xsl:variable name="foo" select="'correct'"/>
           <xsl:attribute-set name="attrs">
             <xsl:attribute name="test"><xsl:value-of select="$foo"/></xsl:attribute>
           </xsl:attribute-set>
           <xsl:template match="/">
             <xsl:variable name="foo" select="'incorrect'"/>
             <out xsl:use-attribute-sets="attrs"/>
           </xsl:template>"#,
    );
    assert_eq!(out, r#"<out test="correct"/>"#);
}

#[test]
fn attribute_set_still_uses_caller_current_node() {
    let out = run(
        r#"<doc id="42"/>"#,
        r#"<xsl:attribute-set name="attrs">
             <xsl:attribute name="copied-id"><xsl:value-of select="@id"/></xsl:attribute>
           </xsl:attribute-set>
           <xsl:template match="doc">
             <out xsl:use-attribute-sets="attrs"/>
           </xsl:template>"#,
    );
    assert_eq!(out, r#"<out copied-id="42"/>"#);
}
