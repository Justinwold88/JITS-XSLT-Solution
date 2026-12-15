//! Step 3.2 runtime acceptance & regression matrix (ADR-0008).
//!
//! Tests are marked `#[ignore]` while Step 3.2 runtime milestones are authored so
//! `main` stays green. Run them locally as a live scorecard with:
//! `cargo test -p jits-xslt-core --test runtime_step3_2 -- --ignored`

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
#[ignore = "Step 3.2 runtime pending"]
fn builtin_rules_traverse_elements_and_copy_text_only() {
    let xsl = "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
        <xsl:output method='text'/>\
    </xsl:stylesheet>";
    let xml = "<root><!-- ignored --><a>Hello <b>world</b></a><?pi skip?></root>";
    let sheet = Stylesheet::compile(xsl, &EngineConfig::secure_defaults()).unwrap();
    assert_eq!(sheet.transform(xml).unwrap(), "Hello world");
}

#[test]
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
#[ignore = "Step 3.2 runtime pending"]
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
