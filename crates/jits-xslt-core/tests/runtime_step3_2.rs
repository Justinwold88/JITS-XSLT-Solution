//! Step 3.2 runtime acceptance & regression matrix (ADR-0008).
//!
//! Runtime acceptance and regression cases for the Step 3.2 implementation.
//! Run them with `cargo test -p jits-xslt-core --test runtime_step3_2`.

use std::collections::HashMap;

use jits_xslt_core::{EngineConfig, ResourceLoader, Stylesheet, XsltError};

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

fn config_with_external_resources() -> EngineConfig {
    EngineConfig {
        allow_external_resources: true,
        ..EngineConfig::secure_defaults()
    }
}

#[test]
fn builtin_rules_traverse_elements_and_copy_text_only() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
    </xsl:stylesheet>";
    let xml = "<root><!-- ignored --><a>Hello <b>world</b></a><?pi skip?></root>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "Hello world");
}

#[test]
fn rule_conflict_prefers_import_precedence_then_priority_then_document_order() {
    let loader = MemoryLoader {
        resources: HashMap::from([(
            "https://example.test/base.xsl".to_owned(),
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
                <xsl:template match='item' priority='99'>imported</xsl:template>\
            </xsl:stylesheet>"
                .to_owned(),
        )]),
    };
    let main_xsl =
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:import href='base.xsl'/>\
        <xsl:output method='text'/>\
        <xsl:template match='item' priority='1'>first</xsl:template>\
        <xsl:template match='item' priority='1'>last-wins</xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile_with_loader(
        main_xsl,
        &config_with_external_resources(),
        &loader,
        Some("https://example.test/main.xsl"),
    )
    .unwrap();
    assert_eq!(
        sheet.transform("<root><item/></root>").unwrap(),
        "last-wins"
    );
}

#[test]
fn modes_isolate_rules_and_builtin_recursion_preserves_mode() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='/'>\
            <xsl:apply-templates select='root' mode='toc'/>|\
            <xsl:apply-templates select='root' mode='body'/>\
        </xsl:template>\
        <xsl:template match='title' mode='toc'>T:<xsl:value-of select='.'/></xsl:template>\
        <xsl:template match='title' mode='body'>B:<xsl:value-of select='.'/></xsl:template>\
    </xsl:stylesheet>";
    let xml = "<root><section><title>Intro</title></section></root>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "T:Intro|B:Intro");
}

#[test]
fn apply_templates_updates_position_and_last_and_rejects_scalar_select() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='/'>\
            <xsl:apply-templates select='list/item'/>\
        </xsl:template>\
        <xsl:template match='item'>\
            <xsl:value-of select='position()'/>/<xsl:value-of select='last()'/>:\
            <xsl:value-of select='.'/>;\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet
            .transform("<list><item>a</item><item>b</item><item>c</item></list>")
            .unwrap(),
        "1/3:a;2/3:b;3/3:c;"
    );

    let bad_xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:template match='/'><xsl:apply-templates select='1 + 2'/></xsl:template>\
    </xsl:stylesheet>";
    let bad_sheet = Stylesheet::compile(bad_xsl, &EngineConfig::secure_defaults()).unwrap();
    let err = bad_sheet.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "scalar apply-templates select must fail with a runtime error"
    );
}

#[test]
fn call_template_preserves_focus_binds_params_and_supports_match_plus_name() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='item' name='fmt'>\
            <xsl:param name='prefix' select=\"'def'\"/>\
            <xsl:value-of select='$prefix'/>=<xsl:value-of select='.'/>\
        </xsl:template>\
        <xsl:template match='root'>\
            <xsl:for-each select='item'>\
                <xsl:call-template name='fmt'>\
                    <xsl:with-param name='prefix' select=\"'hi'\"/>\
                </xsl:call-template>\
            </xsl:for-each>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform("<root><item>42</item></root>").unwrap(),
        "hi=42"
    );
}

#[test]
fn apply_imports_invokes_lower_precedence_rule_in_same_mode() {
    let loader = MemoryLoader {
        resources: HashMap::from([(
            "https://example.test/base.xsl".to_owned(),
            "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
                <xsl:template match='item'>[<xsl:value-of select='.'/>]</xsl:template>\
            </xsl:stylesheet>"
                .to_owned(),
        )]),
    };
    let main_xsl =
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:import href='base.xsl'/>\
        <xsl:output method='text'/>\
        <xsl:template match='item'>(<xsl:apply-imports/>)</xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile_with_loader(
        main_xsl,
        &config_with_external_resources(),
        &loader,
        Some("https://example.test/main.xsl"),
    )
    .unwrap();
    assert_eq!(
        sheet.transform("<root><item>x</item></root>").unwrap(),
        "([x])"
    );
}

#[test]
fn identity_transform_preserves_elements_attributes_and_children() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='xml' omit-xml-declaration='yes'/>\
        <xsl:template match='@*|node()'>\
            <xsl:copy>\
                <xsl:apply-templates select='@*|node()'/>\
            </xsl:copy>\
        </xsl:template>\
    </xsl:stylesheet>";
    let xml = "<doc id=\"1\"><p class=\"lead\">Hi &amp; bye</p></doc>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), xml);
}

#[test]
fn html_serialization_handles_void_elements_script_and_boolean_attributes() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='html' indent='no'/>\
        <xsl:template match='/'>\
            <html><body>\
                <br/>\
                <input type='checkbox' checked='checked'/>\
                <script>if (a &lt; b) {}</script>\
            </body></html>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    let html = sheet.transform("<root/>").unwrap();
    assert!(
        html.contains("<br>"),
        "HTML void element must omit end tag: {html}"
    );
    assert!(
        !html.contains("</br>"),
        "HTML void element must not emit </br>: {html}"
    );
    assert!(
        html.contains("if (a < b) {}"),
        "HTML script text must not be entity-escaped: {html}"
    );
    assert!(
        html.contains("checked>") || html.contains("checked "),
        "HTML boolean attribute should be minimized: {html}"
    );
}

#[test]
fn enforces_recursion_depth_and_output_byte_limits() {
    let recurse_xsl =
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:template match='/'><xsl:call-template name='loop'/></xsl:template>\
        <xsl:template name='loop'><xsl:call-template name='loop'/></xsl:template>\
    </xsl:stylesheet>";
    let small_recursion = EngineConfig {
        max_recursion_depth: 16,
        ..EngineConfig::secure_defaults()
    };
    let recurse_sheet = Stylesheet::compile(recurse_xsl, &small_recursion).unwrap();
    let err = recurse_sheet.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "infinite recursion must fail with a bounded recursion error"
    );

    let output_xsl =
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='/'>0123456789ABCDEF</xsl:template>\
    </xsl:stylesheet>";
    let exact_limit = EngineConfig {
        max_output_bytes: 16,
        ..EngineConfig::secure_defaults()
    };
    let exact_sheet = Stylesheet::compile(output_xsl, &exact_limit).unwrap();
    assert_eq!(
        exact_sheet.transform("<root/>").unwrap(),
        "0123456789ABCDEF"
    );

    let over_limit = EngineConfig {
        max_output_bytes: 15,
        ..EngineConfig::secure_defaults()
    };
    let over_sheet = Stylesheet::compile(output_xsl, &over_limit).unwrap();
    let err = over_sheet.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "output exceeding max_output_bytes must fail with a bounded output error"
    );
}

#[test]
fn current_function_tracks_outer_node_inside_xpath_predicates() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='/doc'>\
            <xsl:for-each select='refs/ref'>\
                <xsl:value-of select='/doc/items/item[@id = current()/@target]'/>;\
            </xsl:for-each>\
        </xsl:template>\
    </xsl:stylesheet>";
    let xml = "<doc>\
        <items><item id='a'>Alpha</item><item id='b'>Beta</item></items>\
        <refs><ref target='b'/><ref target='a'/></refs>\
    </doc>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "Beta;Alpha;");
}

#[test]
fn lazy_global_variables_resolve_out_of_order_and_reject_cycles() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:variable name='a' select='concat($b, \"!\")'/>\
        <xsl:variable name='b' select=\"'ok'\"/>\
        <xsl:template match='/'><xsl:value-of select='$a'/></xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "ok!");

    let cyclic_xsl =
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:variable name='a' select='$b'/>\
        <xsl:variable name='b' select='$a'/>\
        <xsl:template match='/'><xsl:value-of select='$a'/></xsl:template>\
    </xsl:stylesheet>";
    let cyclic = Stylesheet::compile(cyclic_xsl, &EngineConfig::secure_defaults()).unwrap();
    let err = cyclic.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "circular global variable dependency must fail with a runtime error"
    );
}

#[test]
fn local_variable_shadows_global_and_restores_scope() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:variable name='v' select=\"'global'\"/>\
        <xsl:template match='/'>\
            <xsl:value-of select='$v'/>|\
            <xsl:if test='true()'>\
                <xsl:variable name='v' select=\"'local'\"/>\
                <xsl:value-of select='$v'/>\
            </xsl:if>|\
            <xsl:value-of select='$v'/>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "global|local|global");
}

#[test]
fn rtf_variable_supports_copy_of_and_string_conversion_and_attribute_last_wins() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='xml' omit-xml-declaration='yes'/>\
        <xsl:template match='/'>\
            <xsl:variable name='frag'><span>hi</span></xsl:variable>\
            <out>\
                <xsl:attribute name='k'>first</xsl:attribute>\
                <xsl:attribute name='k'>second</xsl:attribute>\
                <xsl:copy-of select='$frag'/>\
                <text><xsl:value-of select='string($frag)'/></text>\
            </out>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet.transform("<root/>").unwrap(),
        "<out k=\"second\"><span>hi</span><text>hi</text></out>"
    );
}

#[test]
fn disable_output_escaping_honors_element_text_only_and_html_auto_detects() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:template match='/'>\
            <html><body>\
                <p><xsl:text disable-output-escaping='yes'>&lt;b&gt;raw&lt;/b&gt;</xsl:text></p>\
            </body></html>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    let out = sheet.transform("<root/>").unwrap();
    assert!(
        out.contains("<b>raw</b>"),
        "DOE text in element content must not be re-escaped: {out}"
    );
    assert!(
        !out.starts_with("<?xml"),
        "omitted xsl:output with <html> root must auto-detect HTML: {out}"
    );
}

#[test]
fn forward_compatible_deferred_errors_and_fallbacks_behave_per_section_2_5() {
    let xsl = "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
        <xsl:template match='/'>\
            <xsl:if test='false()'><xsl:value-of select='['/></xsl:if>\
            <xsl:future><xsl:fallback>A</xsl:fallback><xsl:fallback>B</xsl:fallback></xsl:future>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "AB");

    let no_fallback =
        "<xsl:stylesheet version='1.1' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:template match='/'><xsl:future/></xsl:template>\
    </xsl:stylesheet>";
    let no_fb_sheet = Stylesheet::compile(no_fallback, &EngineConfig::secure_defaults()).unwrap();
    let err = no_fb_sheet.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "unknown instruction without xsl:fallback must fail at runtime"
    );
}

#[test]
fn xsl_message_terminate_yes_aborts_transformation() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:template match='/'>\
            <xsl:message terminate='yes'>stop here</xsl:message>\
        </xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    let err = sheet.transform("<root/>").unwrap_err();
    assert!(
        !matches!(err, XsltError::NotImplemented),
        "xsl:message terminate='yes' must return a termination error"
    );
}

#[test]
fn stylesheet_whitespace_is_stripped_but_xsl_text_is_preserved() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/">
            <xsl:text> keep </xsl:text>
            <xsl:value-of select="'value'"/>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), " keep value");
}

#[test]
fn stylesheet_xml_space_preserve_keeps_whitespace_only_text() {
    let xsl = r#"
        <xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:template match="/" xml:space="preserve"><xsl:text>V</xsl:text>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform("<root/>").unwrap(), "V\n          ");
}

#[test]
fn literal_result_elements_use_default_namespace_without_changing_xpath_names() {
    let xsl = r#"
        <xsl:stylesheet version="1.0"
            xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
            xmlns="http://www.w3.org/2000/svg">
          <xsl:output method="xml" omit-xml-declaration="yes"/>
          <xsl:template match="/">
            <svg><rect/><xsl:value-of select="count(root)"/></svg>
          </xsl:template>
        </xsl:stylesheet>
    "#;
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    let output = sheet.transform("<root/>").unwrap();
    assert_eq!(
        output,
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/>1</svg>"
    );
    assert!(!output.contains("ns0:"));
}

#[test]
fn xsl_copy_does_not_copy_source_attributes_or_children_implicitly() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='xml' omit-xml-declaration='yes'/>\
        <xsl:template match='root'><xsl:copy/></xsl:template>\
    </xsl:stylesheet>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(
        sheet
            .transform("<root secret='do-not-leak'><child>hidden</child></root>")
            .unwrap(),
        "<root/>"
    );
}
