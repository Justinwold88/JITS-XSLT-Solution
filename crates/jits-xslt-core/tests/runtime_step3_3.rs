//! Step 3.3 TDD acceptance matrix (ADR-0009).
//!
//! Tests start `#[ignore]` and are enabled milestone-by-milestone as M1-M6 land:
//! - M1: `xsl:sort` (§10)
//! - M2: `xsl:key` and `key()` (§12.2)
//! - M3: `xsl:number` (§7.7)
//! - M4: `xsl:decimal-format` and `format-number()` (§12.3)
//! - M5: source-tree `xsl:strip-space` and `xsl:preserve-space` (§3.4)
//! - M6: `xsl:attribute-set` and `use-attribute-sets` (§7.1.4)

use std::path::PathBuf;

use jits_xslt_core::{EngineConfig, Stylesheet, XsltError};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

// ============================================================================
// M1: xsl:sort (§10)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M1: xsl:sort"]
fn xsl_sort_for_each_numeric_descending_and_secondary_text_key() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/items">
            <xsl:for-each select="item">
              <xsl:sort select="@score" data-type="number" order="descending"/>
              <xsl:sort select="@name" data-type="text" order="ascending"/>
              <xsl:value-of select="@name"/>
              <xsl:text>=</xsl:text>
              <xsl:value-of select="@score"/>
              <xsl:if test="position() != last()">,</xsl:if>
            </xsl:for-each>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<items>
        <item name="beta" score="2"/>
        <item name="alpha" score="10"/>
        <item name="delta" score="2"/>
        <item name="gamma" score="10"/>
    </items>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform(xml).unwrap(),
        "alpha=10,gamma=10,beta=2,delta=2"
    );
}

#[test]
#[ignore = "Step 3.3 M1: xsl:sort"]
fn xsl_sort_apply_templates_updates_position_last_and_preserves_stability() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/list">
            <xsl:apply-templates select="row">
              <xsl:sort select="@group"/>
            </xsl:apply-templates>
          </xsl:template>
          <xsl:template match="row">
            <xsl:value-of select="position()"/>
            <xsl:text>/</xsl:text>
            <xsl:value-of select="last()"/>
            <xsl:text>:</xsl:text>
            <xsl:value-of select="."/>
            <xsl:text>;</xsl:text>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<list>
        <row group="b">b1</row>
        <row group="a">a1</row>
        <row group="b">b2</row>
        <row group="a">a2</row>
    </list>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform(xml).unwrap(),
        "1/4:a1;2/4:a2;3/4:b1;4/4:b2;"
    );
}

#[test]
#[ignore = "Step 3.3 M1: xsl:sort"]
fn xsl_sort_evaluates_avt_order_and_data_type_in_outer_context() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/data">
            <xsl:for-each select="n">
              <xsl:sort select="." data-type="{../@kind}" order="{../@dir}"/>
              <xsl:value-of select="."/>
              <xsl:if test="position() != last()">,</xsl:if>
            </xsl:for-each>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<data kind="number" dir="ascending"><n>10</n><n>2</n><n>1</n></data>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "1,2,10");
}

// ============================================================================
// M2: xsl:key and key() (§12.2)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M2: xsl:key and key()"]
fn xsl_key_basic_lookup_and_multiple_keys_with_same_name_union() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:key name="by-tag" match="entry" use="@tag"/>
          <xsl:key name="by-tag" match="alias" use="@tag"/>
          <xsl:template match="/">
            <xsl:for-each select="key('by-tag', 'rust')">
              <xsl:value-of select="."/>
              <xsl:if test="position() != last()">,</xsl:if>
            </xsl:for-each>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<doc>
        <entry tag="rust">core</entry>
        <entry tag="xml">parser</entry>
        <alias tag="rust">wasm</alias>
    </doc>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "core,wasm");
}

#[test]
#[ignore = "Step 3.3 M2: xsl:key and key()"]
fn xsl_key_nodeset_second_argument_returns_deduped_document_order() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:key name="by-id" match="item" use="@id"/>
          <xsl:template match="/root">
            <xsl:for-each select="key('by-id', refs/ref)">
              <xsl:value-of select="."/>
              <xsl:if test="position() != last()">,</xsl:if>
            </xsl:for-each>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<root>
        <refs><ref>b</ref><ref>a</ref><ref>b</ref></refs>
        <item id="a">first</item>
        <item id="b">second</item>
    </root>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "first,second");
}

#[test]
#[ignore = "Step 3.3 M2: xsl:key and key()"]
fn xsl_key_muenchian_grouping_corpus_case() {
    let corpus = corpus_dir();
    let xsl = std::fs::read_to_string(corpus.join("08-muenchian-grouping.xsl")).unwrap();
    let xml = std::fs::read_to_string(corpus.join("08-muenchian-grouping.xml")).unwrap();
    let sheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    let out = sheet.transform(&xml).unwrap();
    let rust_pos = out.find(r#"<group name="rust">"#).expect("rust group");
    let xml_pos = out.find(r#"<group name="xml">"#).expect("xml group");
    assert!(rust_pos < xml_pos, "groups must be sorted alphabetically");
    assert!(
        out.find("Programming Rust").unwrap() < out.find("Rust Atomics").unwrap(),
        "rust titles must be sorted"
    );
    assert!(
        out.find("DocBook Guide").unwrap() < out.find("XSLT Programmer's Reference").unwrap(),
        "xml titles must be sorted"
    );
}

// ============================================================================
// M3: xsl:number (§7.7)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M3: xsl:number"]
fn xsl_number_value_expression_and_roman_alphabetic_zero_padded_formats() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/">
            <xsl:number value="7" format="001"/>
            <xsl:text>|</xsl:text>
            <xsl:number value="4" format="I"/>
            <xsl:text>|</xsl:text>
            <xsl:number value="9" format="i"/>
            <xsl:text>|</xsl:text>
            <xsl:number value="27" format="a"/>
            <xsl:text>|</xsl:text>
            <xsl:number value="2" format="(A)"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "007|IV|ix|aa|(B)");
}

#[test]
#[ignore = "Step 3.3 M3: xsl:number"]
fn xsl_number_single_and_multiple_level_with_count_and_from() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="section">
            <xsl:number level="multiple" count="chapter|section" format="1.1"/>
            <xsl:text> </xsl:text>
            <xsl:value-of select="@name"/>
            <xsl:text>;</xsl:text>
            <xsl:apply-templates select="section"/>
          </xsl:template>
          <xsl:template match="chapter">
            <xsl:apply-templates select="section"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<book>
        <chapter><section name="Intro"/><section name="Scope"/></chapter>
        <chapter><section name="Design"/></chapter>
    </book>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform(xml).unwrap(),
        "1.1 Intro;1.2 Scope;2.1 Design;"
    );
}

#[test]
#[ignore = "Step 3.3 M3: xsl:number"]
fn xsl_number_any_level_and_grouping_separator() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/doc">
            <xsl:for-each select=".//note">
              <xsl:number level="any" count="note" from="part"/>
              <xsl:if test="position() != last()">,</xsl:if>
            </xsl:for-each>
            <xsl:text>|</xsl:text>
            <xsl:number value="1234567" grouping-separator="," grouping-size="3"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = r#"<doc>
        <part><p><note/></p><p><note/></p></part>
        <part><p><note/></p></part>
    </doc>"#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "1,2,1|1,234,567");
}

#[test]
#[ignore = "Step 3.3 M3: xsl:number"]
fn xsl_number_docbook_and_legal_statute_corpus_cases() {
    let corpus = corpus_dir();

    let docbook_xsl = std::fs::read_to_string(corpus.join("04-docbook-article.xsl")).unwrap();
    let docbook_xml = std::fs::read_to_string(corpus.join("04-docbook-article.xml")).unwrap();
    let docbook_sheet =
        Stylesheet::compile(&docbook_xsl, &EngineConfig::secure_defaults()).unwrap();
    let docbook_out = docbook_sheet.transform(&docbook_xml).unwrap();
    assert!(docbook_out.contains("<h2>1. Introduction</h2>"));
    assert!(docbook_out.contains("<h2>2. Design</h2>"));

    let statute_xsl = std::fs::read_to_string(corpus.join("06-legal-statute.xsl")).unwrap();
    let statute_xml = std::fs::read_to_string(corpus.join("06-legal-statute.xml")).unwrap();
    let statute_sheet =
        Stylesheet::compile(&statute_xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        statute_sheet.transform(&statute_xml).unwrap(),
        "Open Standards Act
         Section 1. Definitions
           (a) Engine means a compliant processor.
           (b) Suite means a public test collection.
         Section 2. Compliance
           (a) Results shall be published openly.
"
    );
}

// ============================================================================
// M4: xsl:decimal-format and format-number() (§12.3)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M4: xsl:decimal-format and format-number()"]
fn format_number_default_grouping_decimals_negative_and_percent() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/">
            <xsl:value-of select="format-number(1234567.89, '#,##0.00')"/>
            <xsl:text>|</xsl:text>
            <xsl:value-of select="format-number(-42.5, '#,##0.00;(#,##0.00)')"/>
            <xsl:text>|</xsl:text>
            <xsl:value-of select="format-number(0.125, '0.0%')"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform("<root/>").unwrap(),
        "1,234,567.89|(42.50)|12.5%"
    );
}

#[test]
#[ignore = "Step 3.3 M4: xsl:decimal-format and format-number()"]
fn format_number_named_european_decimal_format_and_special_values() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:decimal-format name="eu" decimal-separator="," grouping-separator="." NaN="N/A"/>
          <xsl:template match="/">
            <xsl:value-of select="format-number(1234.5, '#.##0,00', 'eu')"/>
            <xsl:text>|</xsl:text>
            <xsl:value-of select="format-number(number('bad'), '#.##0,00', 'eu')"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "1.234,50|N/A");
}

#[test]
#[ignore = "Step 3.3 M4: xsl:decimal-format and format-number()"]
fn format_number_ubl_invoice_corpus_case() {
    let corpus = corpus_dir();
    let xsl = std::fs::read_to_string(corpus.join("07-ubl-invoice.xsl")).unwrap();
    let xml = std::fs::read_to_string(corpus.join("07-ubl-invoice.xml")).unwrap();
    let sheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    let out = sheet.transform(&xml).unwrap();
    assert!(out.contains("<lineCount>2</lineCount>"));
    assert!(out.contains("<total>750.50</total>"));
}

// ============================================================================
// M5: Source-tree xsl:strip-space / xsl:preserve-space (§3.4)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M5: source-tree xsl:strip-space and xsl:preserve-space"]
fn strip_space_removes_source_whitespace_and_preserve_space_overrides() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:strip-space elements="*"/>
          <xsl:preserve-space elements="pre"/>
          <xsl:template match="/doc">
            <xsl:value-of select="count(box/text())"/>
            <xsl:text>:</xsl:text>
            <xsl:value-of select="count(pre/text())"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = "<doc><box>   
  </box><pre>   
  </pre></doc>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "0:1");
}

#[test]
#[ignore = "Step 3.3 M5: source-tree xsl:strip-space and xsl:preserve-space"]
fn strip_space_respects_xml_space_preserve_on_source_ancestors() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:strip-space elements="*"/>
          <xsl:template match="/doc">
            <xsl:value-of select="count(normal/text())"/>
            <xsl:text>:</xsl:text>
            <xsl:value-of select="count(kept/inner/text())"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let xml = "<doc><normal>   </normal><kept xml:space='preserve'><inner>   </inner></kept></doc>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "0:1");
}

// ============================================================================
// M6: xsl:attribute-set and use-attribute-sets (§7.1.4)
// ============================================================================

#[test]
#[ignore = "Step 3.3 M6: xsl:attribute-set"]
fn attribute_set_applies_to_literal_element_xsl_element_and_xsl_copy() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="xml" omit-xml-declaration="yes"/>
          <xsl:attribute-set name="box">
            <xsl:attribute name="role">panel</xsl:attribute>
          </xsl:attribute-set>
          <xsl:template match="/root">
            <wrap xsl:use-attribute-sets="box">
              <xsl:element name="dyn" use-attribute-sets="box"/>
              <xsl:for-each select="item">
                <xsl:copy use-attribute-sets="box"/>
              </xsl:for-each>
            </wrap>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform("<root><item/></root>").unwrap(),
        r#"<wrap role="panel"><dyn role="panel"/><item role="panel"/></wrap>"#
    );
}

#[test]
#[ignore = "Step 3.3 M6: xsl:attribute-set"]
fn attribute_set_merges_by_precedence_and_explicit_attributes_override() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="xml" omit-xml-declaration="yes"/>
          <xsl:attribute-set name="base">
            <xsl:attribute name="a">1</xsl:attribute>
            <xsl:attribute name="b">2</xsl:attribute>
          </xsl:attribute-set>
          <xsl:attribute-set name="derived" use-attribute-sets="base">
            <xsl:attribute name="b">20</xsl:attribute>
            <xsl:attribute name="c">30</xsl:attribute>
          </xsl:attribute-set>
          <xsl:template match="/">
            <out xsl:use-attribute-sets="derived" c="override"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform("<root/>").unwrap(),
        r#"<out a="1" b="20" c="override"/>"#
    );
}

#[test]
#[ignore = "Step 3.3 M6: xsl:attribute-set"]
fn attribute_set_detects_circular_use_attribute_sets_references() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:attribute-set name="a" use-attribute-sets="b">
            <xsl:attribute name="x">1</xsl:attribute>
          </xsl:attribute-set>
          <xsl:attribute-set name="b" use-attribute-sets="a">
            <xsl:attribute name="y">2</xsl:attribute>
          </xsl:attribute-set>
          <xsl:template match="/"><out xsl:use-attribute-sets="a"/></xsl:template>
        </xsl:stylesheet>
    "#;
    let err = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "circular xsl:attribute-set reference must fail compilation"
    );
}
