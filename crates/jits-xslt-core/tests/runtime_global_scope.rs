//! Global variables and attribute sets run in their own context.
//!
//! XSLT 1.0 section 11.4: a top-level `xsl:variable` or `xsl:param` is
//! evaluated with the root node as the current node, no matter where it is
//! first used, and a local variable with the same name does not hide it.
//! Section 7.1.4: an attribute set sees only top-level variables, never the
//! variables of the template that uses it.

use jits_xslt_core::{EngineConfig, Stylesheet};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";
const SOURCE: &str = "<doc><item>a</item><item>b</item><item>c</item></doc>";

fn run(body: &str) -> String {
    let xsl = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}">
             <xsl:output method="xml" omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    );
    let stylesheet =
        Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).expect("stylesheet compiles");
    stylesheet.transform(SOURCE).expect("transform runs")
}

/// A global first used deep in the tree still sees the root as its context.
#[test]
fn global_is_evaluated_at_the_root() {
    let out = run(r#"
        <xsl:variable name="here" select="name(.)"/>
        <xsl:variable name="top" select="name(*)"/>
        <xsl:template match="/"><out><xsl:apply-templates select="doc/item[2]"/></out></xsl:template>
        <xsl:template match="item"><r here="{$here}" top="{$top}"/></xsl:template>
    "#);
    assert_eq!(out, r#"<out><r here="" top="doc"/></out>"#);
}

/// count(*) in a global counts the root's children, not the user's.
#[test]
fn global_count_uses_the_root() {
    let out = run(r#"
        <xsl:variable name="n" select="count(//item) + count(*)"/>
        <xsl:template match="/"><xsl:apply-templates select="doc/item[1]"/></xsl:template>
        <xsl:template match="item"><n><xsl:value-of select="$n"/></n></xsl:template>
    "#);
    assert_eq!(out, "<n>4</n>");
}

/// A global used while a local param of the same name is in scope is still
/// evaluated, and code that names the global after the template sees it.
#[test]
fn local_param_does_not_stop_global_evaluation() {
    let out = run(r#"
        <xsl:variable name="toto" select="'global'"/>
        <xsl:variable name="uses" select="concat('via-', $toto)"/>
        <xsl:template match="/">
          <out><xsl:call-template name="t"><xsl:with-param name="toto" select="'local'"/></xsl:call-template></out>
        </xsl:template>
        <xsl:template name="t">
          <xsl:param name="toto"/>
          <r local="{$toto}" uses="{$uses}"/>
        </xsl:template>
    "#);
    assert_eq!(out, r#"<out><r local="local" uses="via-global"/></out>"#);
}

/// A global that refers to another global does not see the caller's locals.
#[test]
fn global_does_not_see_caller_locals() {
    let out = run(r#"
        <xsl:variable name="v" select="'global-v'"/>
        <xsl:variable name="w" select="$v"/>
        <xsl:template match="/">
          <xsl:variable name="v" select="'local-v'"/>
          <r><xsl:value-of select="$w"/></r>
        </xsl:template>
    "#);
    assert_eq!(out, "<r>global-v</r>");
}

/// position() and last() go back to the caller's values after a global is
/// evaluated in the middle of a for-each.
#[test]
fn position_and_size_are_restored() {
    let out = run(r#"
        <xsl:variable name="g" select="position() * 100 + last()"/>
        <xsl:template match="/">
          <out><xsl:for-each select="doc/item">
            <xsl:if test="position() = 2"><g><xsl:value-of select="$g"/></g></xsl:if>
            <p><xsl:value-of select="concat(position(), '/', last(), ':', .)"/></p>
          </xsl:for-each></out>
        </xsl:template>
    "#);
    assert_eq!(
        out,
        "<out><p>1/3:a</p><g>101</g><p>2/3:b</p><p>3/3:c</p></out>"
    );
}

/// current() inside a global is the root, and outside it is the user's node.
#[test]
fn current_is_restored() {
    let out = run(r#"
        <xsl:variable name="g" select="count(current()/doc)"/>
        <xsl:template match="/"><xsl:apply-templates select="doc/item[3]"/></xsl:template>
        <xsl:template match="item"><r g="{$g}" me="{current()}"/></xsl:template>
    "#);
    assert_eq!(out, r#"<r g="1" me="c"/>"#);
}

/// An attribute set reads the global, not the template's local of the same
/// name, and its focus is still the template's current node.
#[test]
fn attribute_set_sees_only_globals() {
    let out = run(r#"
        <xsl:variable name="v" select="'global'"/>
        <xsl:attribute-set name="s">
          <xsl:attribute name="v"><xsl:value-of select="$v"/></xsl:attribute>
          <xsl:attribute name="node"><xsl:value-of select="."/></xsl:attribute>
        </xsl:attribute-set>
        <xsl:template match="/"><xsl:apply-templates select="doc/item[2]"/></xsl:template>
        <xsl:template match="item">
          <xsl:variable name="v" select="'local'"/>
          <r xsl:use-attribute-sets="s" local="{$v}"/>
        </xsl:template>
    "#);
    assert_eq!(out, r#"<r v="global" node="b" local="local"/>"#);
}

/// The template's locals are back in scope after the attribute set runs.
#[test]
fn locals_are_back_after_attribute_set() {
    let out = run(r#"
        <xsl:variable name="v" select="'global'"/>
        <xsl:attribute-set name="s"><xsl:attribute name="a">x</xsl:attribute></xsl:attribute-set>
        <xsl:template match="/">
          <xsl:variable name="v" select="'local'"/>
          <xsl:element name="r" use-attribute-sets="s"><xsl:value-of select="$v"/></xsl:element>
        </xsl:template>
    "#);
    assert_eq!(out, r#"<r a="x">local</r>"#);
}

/// copy-of with a local variable that has no global of the same name.
#[test]
fn copy_of_local_without_global() {
    let out = run(r#"
        <xsl:template match="/">
          <xsl:variable name="only-local"><b>x</b></xsl:variable>
          <r><xsl:copy-of select="$only-local"/></r>
        </xsl:template>
    "#);
    assert_eq!(out, "<r><b>x</b></r>");
}
