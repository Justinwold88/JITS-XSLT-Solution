//! Step 3.4 edge cases beyond the ADR-0010 acceptance matrix in
//! `runtime_step3_4.rs`: `document()` loading, caching and base URIs,
//! `generate-id()` across documents, `unparsed-entity-uri()` resolution,
//! `xsl:namespace-alias` precedence, `TransformOptions` parameters, and the
//! HTML `<meta>` / output-encoding details of the serializer.

use std::cell::RefCell;
use std::collections::HashMap;

use jits_xslt_core::{
    EngineConfig, ExpandedQName, ResourceLoader, Stylesheet, TransformOptions, Value, XsltError,
};

/// An in-memory loader that records every URI it is asked to load.
struct MemoryLoader {
    resources: HashMap<&'static str, &'static str>,
    loads: RefCell<Vec<String>>,
}

impl MemoryLoader {
    fn new(resources: &[(&'static str, &'static str)]) -> Self {
        Self {
            resources: resources.iter().copied().collect(),
            loads: RefCell::new(Vec::new()),
        }
    }
}

impl ResourceLoader for MemoryLoader {
    fn load(&self, uri: &str) -> Result<String, XsltError> {
        self.loads.borrow_mut().push(uri.to_owned());
        self.resources
            .get(uri)
            .map(|text| (*text).to_owned())
            .ok_or_else(|| XsltError::Runtime(format!("no resource `{uri}`")))
    }
}

fn allow_external() -> EngineConfig {
    EngineConfig {
        allow_external_resources: true,
        ..EngineConfig::secure_defaults()
    }
}

fn text_stylesheet(templates: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          {templates}
        </xsl:stylesheet>"#
    )
}

/// Compiles `xsl` with base URI `https://example.test/style/main.xsl` and
/// runs it on `xml` (base URI `https://example.test/data/in.xml`).
fn run_with_loader(xsl: &str, xml: &str, loader: &MemoryLoader) -> Result<String, XsltError> {
    let stylesheet = Stylesheet::compile_with_loader(
        xsl,
        &allow_external(),
        loader,
        Some("https://example.test/style/main.xsl"),
    )?;
    let options = TransformOptions::new()
        .with_base_uri("https://example.test/data/in.xml")
        .with_loader(loader);
    stylesheet.transform_with_options(xml, &options)
}

// ---------------------------------------------------------------------------
// M1: document()
// ---------------------------------------------------------------------------

#[test]
fn document_loads_once_per_uri_and_keeps_node_identity() {
    let loader = MemoryLoader::new(&[(
        "https://example.test/style/lookup.xml",
        "<codes><c k='a'>Alpha</c><c k='b'>Beta</c></codes>",
    )]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/">
          <xsl:value-of select="concat(
            count(document('lookup.xml')//c | document('lookup.xml')//c), '|',
            generate-id(document('lookup.xml')) = generate-id(document('lookup.xml')), '|',
            document('lookup.xml')//c[@k = 'b'], '|',
            count(document('lookup.xml') | /))"/>
        </xsl:template>"#,
    );
    let out = run_with_loader(&xsl, "<doc/>", &loader).unwrap();
    assert_eq!(out, "2|true|Beta|2");
    assert_eq!(
        *loader.loads.borrow(),
        ["https://example.test/style/lookup.xml"],
        "repeated document() calls must reuse the first load"
    );
}

#[test]
fn document_resolves_node_values_against_their_own_document() {
    // String arguments resolve against the stylesheet, node-set arguments
    // against the node's document, and a second argument overrides both.
    let loader = MemoryLoader::new(&[
        ("https://example.test/style/a.xml", "<a>from-style</a>"),
        ("https://example.test/data/a.xml", "<a>from-data</a>"),
        (
            "https://example.test/data/sub/list.xml",
            "<list><ref>b.xml</ref></list>",
        ),
        ("https://example.test/data/sub/b.xml", "<b>nested</b>"),
    ]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/doc">
          <xsl:value-of select="concat(
            document('a.xml'), '|',
            document(ref), '|',
            document('a.xml', ref), '|',
            document(document('sub/list.xml', .)/list/ref))"/>
        </xsl:template>"#,
    );
    let out = run_with_loader(&xsl, "<doc><ref>a.xml</ref></doc>", &loader).unwrap();
    assert_eq!(out, "from-style|from-data|from-data|nested");
}

#[test]
fn document_with_an_empty_reference_returns_the_base_node_document() {
    let loader = MemoryLoader::new(&[]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/doc">
          <xsl:value-of select="concat(
            count(document(@self) | /), '|',
            count(document('', /)), '|',
            count(document(missing, /)), '|',
            count(document('x.xml', missing)))"/>
        </xsl:template>"#,
    );
    let out = run_with_loader(&xsl, r#"<doc self=""/>"#, &loader).unwrap();
    assert_eq!(out, "1|1|0|0");
    assert!(loader.loads.borrow().is_empty(), "nothing should be loaded");
}

#[test]
fn document_fragment_selects_the_element_with_that_id() {
    let loader = MemoryLoader::new(&[(
        "https://example.test/style/parts.xml",
        r#"<!DOCTYPE parts [<!ATTLIST part id ID #IMPLIED>]>
           <parts><part id="p1">one</part><part id="p2">two</part></parts>"#,
    )]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/">
          <xsl:value-of select="concat(
            document('parts.xml#p2'), '|',
            count(document('parts.xml#nope')), '|',
            name(document('parts.xml#p1')), '|',
            count(document('parts.xml#xpointer(/)')))"/>
        </xsl:template>"#,
    );
    let out = run_with_loader(&xsl, "<doc/>", &loader).unwrap();
    assert_eq!(out, "two|0|part|0");
    assert_eq!(loader.loads.borrow().len(), 1);
}

#[test]
fn document_applies_strip_space_to_loaded_documents_and_the_stylesheet() {
    let loader = MemoryLoader::new(&[(
        "https://example.test/style/spaced.xml",
        "<list>\n  <item>a</item>\n  <item>b</item>\n</list>",
    )]);
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:t="urn:table" exclude-result-prefixes="t">
      <xsl:output method="text"/>
      <xsl:strip-space elements="*"/>
      <t:table>
        <t:row>x</t:row>
      </t:table>
      <xsl:template match="/">
        <xsl:value-of select="concat(
          count(document('spaced.xml')/list/node()), '|',
          count(document('')/*/t:table/node()))"/>
      </xsl:template>
    </xsl:stylesheet>"#;
    assert_eq!(run_with_loader(xsl, "<doc/>", &loader).unwrap(), "2|1");
}

#[test]
fn document_empty_string_in_an_imported_module_returns_that_module() {
    let loader = MemoryLoader::new(&[
        (
            "https://example.test/style/lib/base.xsl",
            r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
            xmlns:t="urn:table">
          <t:name>base</t:name>
          <xsl:template name="who">
            <xsl:value-of select="document('')/*/t:name"/>
            <xsl:text>/</xsl:text>
            <xsl:value-of select="document('data.xml')/d"/>
          </xsl:template>
        </xsl:stylesheet>"#,
        ),
        ("https://example.test/style/lib/data.xml", "<d>lib-data</d>"),
    ]);
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:t="urn:table">
      <xsl:import href="lib/base.xsl"/>
      <xsl:output method="text"/>
      <t:name>main</t:name>
      <xsl:template match="/">
        <xsl:value-of select="document('')/*/t:name"/>
        <xsl:text>:</xsl:text>
        <xsl:call-template name="who"/>
      </xsl:template>
    </xsl:stylesheet>"#;
    assert_eq!(
        run_with_loader(xsl, "<doc/>", &loader).unwrap(),
        "main:base/lib-data"
    );
}

#[test]
fn document_load_errors_are_reported_as_xslt_errors() {
    let loader = MemoryLoader::new(&[("https://example.test/style/bad.xml", "<oops>")]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/"><xsl:value-of select="count(document($name))"/></xsl:template>
           <xsl:param name="name" select="'missing.xml'"/>"#,
    );
    let missing = run_with_loader(&xsl, "<doc/>", &loader).unwrap_err();
    assert!(
        matches!(&missing, XsltError::Runtime(message) if message.contains("missing.xml")),
        "the loader's own error should come back: {missing:?}"
    );

    let stylesheet = Stylesheet::compile_with_loader(
        &xsl,
        &allow_external(),
        &loader,
        Some("https://example.test/style/main.xsl"),
    )
    .unwrap();
    let options = TransformOptions::new()
        .with_loader(&loader)
        .with_string_param("name", "bad.xml");
    assert!(matches!(
        stylesheet.transform_with_options("<doc/>", &options),
        Err(XsltError::Tree(_))
    ));
}

#[test]
fn document_needs_permission_even_with_a_loader_but_same_document_references_do_not() {
    let loader = MemoryLoader::new(&[("https://example.test/style/a.xml", "<a/>")]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/">
          <xsl:value-of select="count(document('#top') | document(''))"/>
          <xsl:value-of select="count(document('a.xml'))"/>
        </xsl:template>"#,
    );
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    let options = TransformOptions::new().with_loader(&loader);
    let error = stylesheet
        .transform_with_options("<doc/>", &options)
        .unwrap_err();
    assert_eq!(
        error,
        XsltError::ExternalResourceDisabled("a.xml".to_owned())
    );
    assert!(loader.loads.borrow().is_empty());
}

// ---------------------------------------------------------------------------
// M2: generate-id() and unparsed-entity-uri()
// ---------------------------------------------------------------------------

#[test]
fn generate_id_differs_across_documents_and_node_kinds() {
    let loader = MemoryLoader::new(&[("https://example.test/style/other.xml", "<doc a='1'/>")]);
    let xsl = text_stylesheet(
        r#"<xsl:template match="/doc">
          <xsl:value-of select="concat(
            generate-id(.) != generate-id(document('other.xml')/doc), '|',
            generate-id(@a) != generate-id(document('other.xml')/doc/@a), '|',
            generate-id(namespace::xml) != generate-id(.), '|',
            generate-id(text()) != generate-id(.), '|',
            generate-id(/) != generate-id(document('other.xml')))"/>
        </xsl:template>"#,
    );
    let out = run_with_loader(&xsl, "<doc a='1'>t</doc>", &loader).unwrap();
    assert_eq!(out, "true|true|true|true|true");
}

#[test]
fn generate_id_rejects_a_non_node_set_argument() {
    let xsl = text_stylesheet(
        r#"<xsl:template match="/"><xsl:value-of select="generate-id('x')"/></xsl:template>"#,
    );
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    assert!(matches!(
        stylesheet.transform("<doc/>"),
        Err(XsltError::XPath(_))
    ));
}

#[test]
fn unparsed_entity_uri_resolves_relative_system_ids_against_the_source_base_uri() {
    let xsl = text_stylesheet(
        r#"<xsl:template match="/">
          <xsl:value-of select="concat(unparsed-entity-uri('pic'), '|', unparsed-entity-uri(' pic'))"/>
        </xsl:template>"#,
    );
    let xml = r#"<!DOCTYPE doc [
      <!NOTATION gif SYSTEM "image/gif">
      <!ENTITY pic SYSTEM "../img/pic.gif" NDATA gif>
    ]><doc/>"#;
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(stylesheet.transform(xml).unwrap(), "../img/pic.gif|");
    let options = TransformOptions::new().with_base_uri("https://example.test/data/in.xml");
    assert_eq!(
        stylesheet.transform_with_options(xml, &options).unwrap(),
        "https://example.test/img/pic.gif|"
    );
}

#[test]
fn function_available_reports_the_new_functions() {
    let xsl = text_stylesheet(
        r#"<xsl:template match="/">
          <xsl:value-of select="concat(function-available('document'),
            function-available('generate-id'), function-available('unparsed-entity-uri'))"/>
        </xsl:template>"#,
    );
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(stylesheet.transform("<doc/>").unwrap(), "truetruetrue");
}

// ---------------------------------------------------------------------------
// M3: xsl:namespace-alias and TransformOptions
// ---------------------------------------------------------------------------

#[test]
fn namespace_alias_uses_the_result_prefix_even_when_it_is_declared_elsewhere() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="a" result-prefix="b"
          xmlns:a="urn:alias" xmlns:b="urn:real"/>
      <xsl:template match="/">
        <out><v xmlns="urn:alias"/></out>
      </xsl:template>
    </xsl:stylesheet>"#;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        stylesheet.transform("<doc/>").unwrap(),
        // `v` also copies its default namespace node, aliased to urn:real
        // (XSLT 1.0 section 7.1.1).
        r#"<out><b:v xmlns="urn:real" xmlns:b="urn:real"/></out>"#
    );
}

#[test]
fn namespace_alias_to_default_without_a_default_namespace_means_no_namespace() {
    let xsl = r##"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:a="urn:alias">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="a" result-prefix="#default"/>
      <xsl:template match="/"><a:out a:keep="1"/></xsl:template>
    </xsl:stylesheet>"##;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        stylesheet.transform("<doc/>").unwrap(),
        r#"<out keep="1"/>"#
    );
}

#[test]
fn namespace_alias_from_the_importing_stylesheet_wins() {
    let loader = MemoryLoader::new(&[(
        "https://example.test/style/base.xsl",
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
            xmlns:a="urn:alias" xmlns:low="urn:low">
          <xsl:namespace-alias stylesheet-prefix="a" result-prefix="low"/>
        </xsl:stylesheet>"#,
    )]);
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:a="urn:alias" xmlns:high="urn:high" xmlns:other="urn:other">
      <xsl:import href="base.xsl"/>
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="a" result-prefix="other"/>
      <xsl:namespace-alias stylesheet-prefix="a" result-prefix="high"/>
      <xsl:template match="/"><a:out/></xsl:template>
    </xsl:stylesheet>"#;
    let out = run_with_loader(xsl, "<doc/>", &loader).unwrap();
    // `out` copies the stylesheet's namespace nodes (section 7.1.1): `a` is
    // aliased to urn:high, and `high` and `other` are copied as they are.
    assert_eq!(
        out,
        r#"<high:out xmlns:a="urn:high" xmlns:high="urn:high" xmlns:other="urn:other"/>"#
    );
}

#[test]
fn namespace_alias_does_not_touch_xsl_element_or_copied_nodes() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:a="urn:alias" xmlns:r="urn:real">
      <xsl:output method="xml" omit-xml-declaration="yes"/>
      <xsl:namespace-alias stylesheet-prefix="a" result-prefix="r"/>
      <xsl:template match="/">
        <wrap><xsl:element name="a:made"/><xsl:copy-of select="*"/></wrap>
      </xsl:template>
    </xsl:stylesheet>"#;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        stylesheet
            .transform(r#"<a:src xmlns:a="urn:alias"/>"#)
            .unwrap(),
        // `wrap` copies `a` (aliased to urn:real) and `r`, as libxslt does.
        r#"<wrap xmlns:a="urn:real" xmlns:r="urn:real"><a:made xmlns:a="urn:alias"/><a:src xmlns:a="urn:alias"/></wrap>"#
    );
}

#[test]
fn namespace_alias_with_an_undeclared_prefix_does_not_compile() {
    let xsl = r##"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:namespace-alias stylesheet-prefix="nope" result-prefix="#default"/>
    </xsl:stylesheet>"##;
    assert!(matches!(
        Stylesheet::compile(xsl, &EngineConfig::secure_defaults()),
        Err(XsltError::Compile(message)) if message.contains("nope")
    ));
}

#[test]
fn transform_options_bind_top_level_params_only() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
        xmlns:p="urn:params">
      <xsl:output method="text"/>
      <xsl:param name="title" select="'default'"/>
      <xsl:param name="p:count" select="1"/>
      <xsl:param name="untouched">body</xsl:param>
      <xsl:variable name="fixed" select="'variable'"/>
      <xsl:template match="/">
        <xsl:value-of select="concat($title, '|', $p:count + 1, '|', $untouched, '|', $fixed)"/>
      </xsl:template>
    </xsl:stylesheet>"#;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        stylesheet.transform("<doc/>").unwrap(),
        "default|2|body|variable"
    );
    let options = TransformOptions::new()
        .with_string_param("title", "given")
        .with_param(
            ExpandedQName::with_namespace("urn:params", "count"),
            Value::Number(41.0),
        )
        .with_string_param("fixed", "ignored: a variable, not a param")
        .with_string_param("undeclared", "ignored");
    assert_eq!(
        stylesheet
            .transform_with_options("<doc/>", &options)
            .unwrap(),
        "given|42|body|variable"
    );
    assert_eq!(
        String::from_utf8(
            stylesheet
                .transform_to_bytes_with_options("<doc/>", &options)
                .unwrap()
        )
        .unwrap(),
        "given|42|body|variable"
    );
}

#[test]
fn transform_options_reject_node_set_params() {
    let xsl = text_stylesheet(r#"<xsl:param name="nodes"/><xsl:template match="/"/>"#);
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    let node = Value::node_set(vec![jits_xslt_tree::NodeRef::primary(
        jits_xslt_tree::NodeId::ROOT,
    )]);
    let options = TransformOptions::new().with_param(ExpandedQName::local("nodes"), node);
    assert!(matches!(
        stylesheet.transform_with_options("<doc/>", &options),
        Err(XsltError::Runtime(message)) if message.contains("nodes")
    ));
    let empty = TransformOptions::new()
        .with_param(ExpandedQName::local("nodes"), Value::node_set(Vec::new()));
    assert_eq!(
        stylesheet.transform_with_options("<doc/>", &empty).unwrap(),
        ""
    );
}

// ---------------------------------------------------------------------------
// M4: HTML <meta> and output encodings
// ---------------------------------------------------------------------------

fn run_secure(xsl: &str) -> String {
    Stylesheet::compile(xsl, &EngineConfig::secure_defaults())
        .unwrap()
        .transform("<doc/>")
        .unwrap()
}

#[test]
fn html_meta_replaces_an_existing_content_type_meta_and_follows_xsl_output() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="html" indent="no" encoding="ISO-8859-1" media-type="text/x-test"/>
      <xsl:template match="/">
        <HTML><HEAD><title>t</title><META HTTP-EQUIV=" content-type " CONTENT="old"/><meta name="k" content="v"/></HEAD></HTML>
      </xsl:template>
    </xsl:stylesheet>"#;
    assert_eq!(
        run_secure(xsl),
        r#"<HTML><HEAD><meta http-equiv="Content-Type" content="text/x-test; charset=ISO-8859-1"><title>t</title><meta name="k" content="v"></HEAD></HTML>"#
    );
}

#[test]
fn html_meta_is_added_to_an_empty_head_but_not_in_xml_output_or_namespaced_heads() {
    let html = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="html" indent="no"/>
      <xsl:template match="/"><html><head/><x:head xmlns:x="urn:x"/></html></xsl:template>
    </xsl:stylesheet>"#;
    assert_eq!(
        run_secure(html),
        r#"<html><head><meta http-equiv="Content-Type" content="text/html; charset=UTF-8"></head><x:head xmlns:x="urn:x"/></html>"#
    );
    let xml = html.replace(
        r#"method="html""#,
        r#"method="xml" omit-xml-declaration="yes""#,
    );
    assert_eq!(
        run_secure(&xml),
        r#"<html><head/><x:head xmlns:x="urn:x"/></html>"#
    );
}

#[test]
fn us_ascii_output_escapes_text_attributes_and_splits_cdata() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="xml" encoding="us-ascii" cdata-section-elements="c"/>
      <xsl:template match="/"><r a="&#xE9;&#x1F600;">&#xE9;<c>x&#xE9;]]&gt;y</c></r></xsl:template>
    </xsl:stylesheet>"#;
    assert_eq!(
        run_secure(xsl),
        "<?xml version=\"1.0\" encoding=\"us-ascii\"?><r a=\"&#233;&#128512;\">&#233;<c><![CDATA[x]]>&#233;<![CDATA[]]]]><![CDATA[>y]]></c></r>"
    );
}

#[test]
fn latin1_bytes_are_single_byte_and_the_string_form_stays_utf8() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text" encoding="ISO-8859-1"/>
      <xsl:template match="/">caf&#xE9; &#x20AC;</xsl:template>
    </xsl:stylesheet>"#;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(stylesheet.transform("<doc/>").unwrap(), "caf\u{E9} &#8364;");
    assert_eq!(
        stylesheet.transform_to_bytes("<doc/>").unwrap(),
        b"caf\xE9 &#8364;"
    );
}

#[test]
fn utf16_output_is_available_as_a_string_too() {
    let xsl = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
      <xsl:output method="text" encoding="UTF-16"/>
      <xsl:template match="/">h&#xE9;</xsl:template>
    </xsl:stylesheet>"#;
    let stylesheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(stylesheet.transform("<doc/>").unwrap(), "h\u{E9}");
    assert_eq!(
        stylesheet.transform_to_bytes("<doc/>").unwrap(),
        [0xFF, 0xFE, b'h', 0, 0xE9, 0]
    );
}

#[test]
fn a_byte_order_mark_before_the_source_or_stylesheet_is_ignored() {
    let xsl = format!(
        "\u{FEFF}{}",
        text_stylesheet(r#"<xsl:template match="/"><xsl:value-of select="/doc"/></xsl:template>"#)
    );
    let stylesheet = Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(stylesheet.transform("\u{FEFF}<doc>ok</doc>").unwrap(), "ok");
}
