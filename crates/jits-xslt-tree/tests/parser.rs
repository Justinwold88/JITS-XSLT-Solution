//! Step 2.2 behavior tests: data model, DTD metadata, security limits, errors.
//! The corpus lives in `corpus_parse.rs`, the hostile fixtures in
//! `security_suite.rs`.

mod common;

use common::assert_links_consistent;
use jits_xslt_tree::{
    Document, NodeId, NodeKind, ParserLimits, TreeError, XmlParser, XmlRsParser, XML_NAMESPACE_URI,
};

fn parse(xml: &str) -> Result<Document, TreeError> {
    XmlRsParser::with_secure_defaults().parse(xml)
}

fn with_limits(limits: ParserLimits) -> XmlRsParser {
    XmlRsParser::new(limits)
}

fn ok(xml: &str) -> Document {
    let doc = parse(xml).unwrap_or_else(|e| panic!("{e}\n{xml}"));
    assert_links_consistent(&doc);
    doc
}

fn elements<'a>(doc: &'a Document, local: &'a str) -> impl Iterator<Item = NodeId> + 'a {
    doc.all_nodes()
        .filter(move |&n| doc.kind(n) == NodeKind::Element && doc.local_name(n) == local)
}

fn first(doc: &Document, local: &str) -> NodeId {
    elements(doc, local).next().unwrap()
}

// ----- data model ---------------------------------------------------------------

#[test]
fn namespace_declarations_become_namespace_nodes() {
    let doc = ok(r#"<a:r xmlns:a="urn:a" xmlns="urn:d" x="1">
        <b xmlns=""><a:c xmlns:a="urn:a"/></b><d xmlns:z="urn:z"/></a:r>"#);
    let scope = |el: NodeId| {
        let mut v: Vec<(String, String)> = doc
            .namespaces(el)
            .map(|n| (doc.local_name(n).to_owned(), doc.value(n).to_owned()))
            .collect();
        v.sort();
        v
    };
    let s = |p: &str, u: &str| (p.to_owned(), u.to_owned());
    let xml = s("xml", XML_NAMESPACE_URI);

    let r = doc.document_element().unwrap();
    assert_eq!(doc.namespace_uri(r), Some("urn:a"));
    assert_eq!(scope(r), [s("", "urn:d"), s("a", "urn:a"), xml.clone()]);
    // xmlns declarations are not attributes.
    assert_eq!(doc.attributes(r).len(), 1);

    let b = first(&doc, "b");
    assert_eq!(doc.namespace_uri(b), None);
    assert_eq!(scope(b), [s("a", "urn:a"), xml.clone()]);

    // A redundant redeclaration changes nothing.
    let c = first(&doc, "c");
    assert_eq!(scope(c), [s("a", "urn:a"), xml.clone()]);

    let d = first(&doc, "d");
    assert_eq!(doc.namespace_uri(d), Some("urn:d"));
    assert_eq!(
        scope(d),
        [s("", "urn:d"), s("a", "urn:a"), xml, s("z", "urn:z")]
    );
}

#[test]
fn text_cdata_references_and_whitespace_merge() {
    let doc = ok("<r>a&amp;b<![CDATA[<c>]]>&#x41;&#66;\n  d<x/> </r>");
    let r = doc.document_element().unwrap();
    let kids: Vec<NodeKind> = doc.children(r).map(|c| doc.kind(c)).collect();
    assert_eq!(kids, [NodeKind::Text, NodeKind::Element, NodeKind::Text]);
    assert_eq!(doc.value(doc.first_child(r).unwrap()), "a&b<c>AB\n  d");
    assert_eq!(doc.string_value(r), "a&b<c>AB\n  d ");
}

#[test]
fn prolog_and_epilog_nodes() {
    let doc = ok(
        "<?xml version=\"1.0\"?>\n<?style  href=\"a\" ?>\n<!-- before -->\n<r/>\n<!--after-->\n",
    );
    let kinds: Vec<NodeKind> = doc.children(doc.root()).map(|c| doc.kind(c)).collect();
    assert_eq!(
        kinds,
        [
            NodeKind::ProcessingInstruction,
            NodeKind::Comment,
            NodeKind::Element,
            NodeKind::Comment
        ]
    );
    let pi = doc.first_child(doc.root()).unwrap();
    assert_eq!(doc.local_name(pi), "style");
    assert_eq!(doc.string_value(pi), "href=\"a\" ");
    assert_eq!(doc.string_value(doc.root()), "");
}

#[test]
fn attribute_values_are_normalized() {
    let doc = ok("<r a=\"x\ty\nz\" b=\"&#10;keep&#9;\" c='&lt;&quot;'/>");
    let r = doc.document_element().unwrap();
    let val = |n: &str| doc.string_value(doc.attribute_by_name(r, n).unwrap());
    assert_eq!(val("a"), "x y z");
    assert_eq!(val("b"), "\nkeep\t");
    assert_eq!(val("c"), "<\"");
}

#[test]
fn internal_entities_expand_including_markup() {
    let doc = ok(
        r#"<!DOCTYPE r [<!ENTITY co "ACME &amp; Co"><!ENTITY sig "<b>&co;</b>">]>
        <r t="&co;">&sig; rocks</r>"#,
    );
    let r = doc.document_element().unwrap();
    assert_eq!(doc.string_value(r), "ACME & Co rocks");
    assert_eq!(first(&doc, "b"), doc.first_child(r).unwrap());
    assert_eq!(
        doc.string_value(doc.attribute_by_name(r, "t").unwrap()),
        "ACME & Co"
    );
    assert_eq!(
        doc.dtd().unwrap().internal_entity("co"),
        Some("ACME &amp; Co")
    );
}

#[test]
fn entity_references_in_attributes_follow_section_3_3_3() {
    // The xml crate pastes replacement text into attributes unexpanded and
    // unnormalized; these values are recomputed from the source.
    let doc = ok(concat!(
        r#"<!DOCTYPE r [<!ENTITY c "a&#10;b"><!ENTITY n "[&c;]">"#,
        r#"<!ENTITY co "ACME &amp; Co"><!ATTLIST r t NMTOKENS #IMPLIED>]>"#,
        "<r q='&c;' w=\"&n;\" lit='&amp;co; &co;' keep='x&#10;y' gt='a>b &co;'\r\n",
        "   t='  &c;  ' plain='&amp;co;'/>"
    ));
    let r = doc.document_element().unwrap();
    let val = |n: &str| doc.string_value(doc.attribute_by_name(r, n).unwrap());
    assert_eq!(val("q"), "a b");
    assert_eq!(val("w"), "[a b]");
    assert_eq!(val("lit"), "&co; ACME & Co");
    assert_eq!(val("keep"), "x\ny");
    assert_eq!(val("gt"), "a>b ACME & Co");
    assert_eq!(val("t"), "a b");
    // No entity reference: the parser's own value is used.
    assert_eq!(val("plain"), "&co;");
}

#[test]
fn elements_from_entity_text_keep_their_attributes() {
    let doc = ok(
        r#"<!DOCTYPE r [<!ENTITY e "<i k='v' j='&#38;#60;'/>"><!ENTITY x "1">]><r a='&x;'>&e;<i k='src'/></r>"#,
    );
    let is: Vec<NodeId> = elements(&doc, "i").collect();
    let k = |el: NodeId| doc.string_value(doc.attribute_by_name(el, "k").unwrap());
    assert_eq!(k(is[0]), "v");
    assert_eq!(k(is[1]), "src");
    let r = doc.document_element().unwrap();
    assert_eq!(
        doc.string_value(doc.attribute_by_name(r, "a").unwrap()),
        "1"
    );
}

#[test]
fn markup_entities_are_rejected_in_attributes() {
    let err = parse(r#"<!DOCTYPE r [<!ENTITY m "<b/>">]><r a="&m;"/>"#).unwrap_err();
    assert!(matches!(err, TreeError::ParseError { .. }), "{err}");
}

#[test]
fn encoding_declarations_do_not_redecode_str_input() {
    let doc = ok("<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><r>caf\u{e9} \u{1F600}</r>");
    assert_eq!(doc.string_value(doc.root()), "caf\u{e9} \u{1F600}");
}

#[test]
fn parse_bytes_honors_declared_encodings() {
    let mut latin1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><r>caf".to_vec();
    latin1.push(0xE9);
    latin1.extend_from_slice(b"</r>");
    let doc = XmlRsParser::with_secure_defaults()
        .parse_bytes(&latin1)
        .unwrap();
    assert_eq!(doc.string_value(doc.root()), "caf\u{e9}");

    let mut utf16: Vec<u8> = vec![0xFF, 0xFE];
    for unit in "<r>\u{e9}</r>".encode_utf16() {
        utf16.extend_from_slice(&unit.to_le_bytes());
    }
    let doc = XmlRsParser::with_secure_defaults()
        .parse_bytes(&utf16)
        .unwrap();
    assert_eq!(doc.string_value(doc.root()), "\u{e9}");
}

// ----- DTD metadata --------------------------------------------------------------

const DTD_DOC: &str = r#"<!DOCTYPE lib [
  <!ATTLIST book key ID #IMPLIED
                 lang CDATA "en"
                 format CDATA #FIXED "print"
                 tags NMTOKENS #IMPLIED>
  <!ATTLIST shelf xml:id ID #IMPLIED>
  <!ENTITY cover SYSTEM "covers/one.png" NDATA png>
  <!NOTATION png SYSTEM "image/png">
]>
<lib>
  <book key="  b1 " tags="  a   b "/>
  <book key="b2" lang="de"/>
  <book key="b1">duplicate id: first one wins</book>
  <shelf xml:id="s1"/>
  <note xml:id="n1"/>
</lib>"#;

#[test]
fn id_attributes_feed_element_by_id() {
    let doc = ok(DTD_DOC);
    let books: Vec<NodeId> = elements(&doc, "book").collect();
    assert_eq!(doc.element_by_id("b1"), Some(books[0]));
    assert_eq!(doc.element_by_id("b2"), Some(books[1]));
    assert_eq!(doc.element_by_id("s1"), Some(first(&doc, "shelf")));
    // xml:id counts even without a DTD declaration, as in libxml2.
    assert_eq!(doc.element_by_id("n1"), Some(first(&doc, "note")));
    assert_eq!(doc.element_by_id("missing"), None);
    // ID values are tokenized: surrounding spaces removed.
    let key = doc.attribute_by_name(books[0], "key").unwrap();
    assert_eq!(doc.value(key), "b1");
    let tags = doc.attribute_by_name(books[0], "tags").unwrap();
    assert_eq!(doc.value(tags), "a b");
}

#[test]
fn default_and_fixed_attributes_are_added() {
    let doc = ok(DTD_DOC);
    let books: Vec<NodeId> = elements(&doc, "book").collect();
    let attr = |el: NodeId, n: &str| doc.attribute_by_name(el, n).map(|a| doc.string_value(a));
    assert_eq!(attr(books[0], "lang").as_deref(), Some("en"));
    assert_eq!(attr(books[1], "lang").as_deref(), Some("de"));
    assert_eq!(attr(books[0], "format").as_deref(), Some("print"));
    assert_eq!(attr(books[0], "missing"), None);
    // Defaults are real attribute nodes, in document order after the
    // specified ones.
    let names: Vec<String> = doc
        .attributes(books[0])
        .map(|a| doc.qualified_name(a))
        .collect();
    assert_eq!(names, ["key", "tags", "lang", "format"]);
}

#[test]
fn unparsed_entities_and_doctype_identifiers() {
    let doc = ok(DTD_DOC);
    assert_eq!(doc.unparsed_entity_uri("cover"), Some("covers/one.png"));
    assert_eq!(doc.unparsed_entity_uri("nope"), None);
    assert_eq!(doc.dtd().unwrap().name(), "lib");

    let doc = ok("<!DOCTYPE plain><plain/>");
    assert_eq!(doc.dtd().unwrap().name(), "plain");
    assert_eq!(doc.unparsed_entity_uri("x"), None);
}

// ----- security -------------------------------------------------------------------

#[test]
fn xxe_external_entities_are_rejected() {
    for xml in [
        r#"<!DOCTYPE r [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><r>&xxe;</r>"#,
        r#"<!DOCTYPE r [<!ENTITY xxe SYSTEM "http://169.254.169.254/latest/meta-data/">]><r>&xxe;</r>"#,
        r#"<!DOCTYPE r [<!ENTITY xxe PUBLIC "-//A//EN" "file:///c:/boot.ini">]><r a="&xxe;"/>"#,
    ] {
        assert_eq!(
            parse(xml).unwrap_err(),
            TreeError::ExternalEntityForbidden("xxe".to_owned()),
            "{xml}"
        );
    }
}

#[test]
fn parameter_entity_tricks_are_rejected() {
    for xml in [
        r#"<!DOCTYPE r [<!ENTITY % ext SYSTEM "http://evil.example/x.dtd"> %ext;]><r/>"#,
        r#"<!DOCTYPE r [<!ENTITY % p "<!ENTITY x 'y'>"> %p;]><r>&x;</r>"#,
    ] {
        assert!(
            matches!(parse(xml), Err(TreeError::UnsupportedDtd(_))),
            "{xml}"
        );
    }
}

#[test]
fn external_dtd_subsets_are_rejected_without_fetching() {
    // ADR-0002: SYSTEM and PUBLIC DTDs are rejected, never loaded.
    for (xml, system_id) in [
        (
            r#"<!DOCTYPE r SYSTEM "http://evil.example/never-fetched.dtd"><r>x</r>"#,
            "http://evil.example/never-fetched.dtd",
        ),
        (
            r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN"
               "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd"><html/>"#,
            "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd",
        ),
        (
            r#"<!DOCTYPE r SYSTEM "local.dtd" [<!ENTITY e "x">]><r>&e;</r>"#,
            "local.dtd",
        ),
    ] {
        assert_eq!(
            parse(xml).unwrap_err(),
            TreeError::ExternalDtdForbidden(system_id.to_owned())
        );
    }
}

fn billion_laughs(levels: usize, fanout: usize) -> String {
    let mut s = String::from("<!DOCTYPE lolz [<!ENTITY lol0 \"lol\">");
    for i in 1..=levels {
        s += &format!(
            "<!ENTITY lol{i} \"{}\">",
            format!("&lol{};", i - 1).repeat(fanout)
        );
    }
    s += &format!("]><lolz>&lol{levels};</lolz>");
    s
}

#[test]
fn billion_laughs_is_rejected() {
    let err = parse(&billion_laughs(9, 10)).unwrap_err();
    assert!(matches!(err, TreeError::LimitExceeded(_)), "{err}");
    // In an attribute default value too.
    let mut s = billion_laughs(9, 10);
    s = s.replace(
        "]><lolz>&lol9;</lolz>",
        "<!ATTLIST lolz a CDATA \"&lol9;\">]><lolz/>",
    );
    assert!(matches!(parse(&s), Err(TreeError::LimitExceeded(_))));
}

#[test]
fn entity_expansion_limit_cannot_overflow_the_parser() {
    // 255 would overflow the xml crate's u8 counter; it must be clamped.
    let parser = with_limits(ParserLimits {
        max_entity_expansion_depth: u8::MAX,
        max_entity_expansion_length: usize::MAX,
        ..ParserLimits::secure_defaults()
    });
    assert!(matches!(
        parser.parse(&billion_laughs(9, 10)),
        Err(TreeError::LimitExceeded(_))
    ));
}

#[test]
fn entity_expansion_depth_counts_every_reference() {
    // xml-rs counts every expansion inside one reference, siblings included:
    // `&all;` itself plus its inner references must stay within 10.
    let doc_with = |inner: usize| {
        let decls: String = (0..inner)
            .map(|i| format!("<!ENTITY e{i} \"x{i} \">"))
            .collect();
        let refs: String = (0..inner).map(|i| format!("&e{i};")).collect();
        format!("<!DOCTYPE r [{decls}<!ENTITY all \"{refs}\">]><r>&all;</r>")
    };
    let doc = ok(&doc_with(9));
    assert!(doc.string_value(doc.root()).starts_with("x0 x1 x2"));
    assert_eq!(
        parse(&doc_with(10)).unwrap_err(),
        TreeError::LimitExceeded("entity expansion")
    );
    // A raised limit accepts it.
    let generous = with_limits(ParserLimits {
        max_entity_expansion_depth: 64,
        ..ParserLimits::secure_defaults()
    });
    assert!(generous.parse(&doc_with(40)).is_ok());
}

#[test]
fn small_entity_trees_still_work() {
    // 7 expansions in total: within max_entity_expansion_depth (10).
    let doc = ok(&billion_laughs(2, 2));
    assert_eq!(doc.string_value(doc.root()), "lol".repeat(4));
}

#[test]
fn quadratic_blowup_hits_the_text_budget() {
    // One 50 KB entity referenced 500 times: each expansion is small, the
    // total (25 MB from 52 KB of input) is not.
    let big = "a".repeat(50_000);
    let refs = "&big;".repeat(500);
    let xml = format!("<!DOCTYPE r [<!ENTITY big \"{big}\">]><r>{refs}</r>");
    assert!(matches!(parse(&xml), Err(TreeError::LimitExceeded(_))));
}

#[test]
fn amplification_spread_over_many_nodes_hits_the_text_budget() {
    // The same blowup split across many elements and attributes, so no
    // single text node is large.
    let big = "b".repeat(20_000);
    let body = "<e a='&big;'>&big;</e>".repeat(100);
    let xml = format!("<!DOCTYPE r [<!ENTITY big \"{big}\">]><r>{body}</r>");
    assert_eq!(
        parse(&xml).unwrap_err(),
        TreeError::LimitExceeded("entity amplification (text budget)")
    );
}

#[test]
fn moderate_entity_use_stays_within_the_budget() {
    // 900 KB of text from a 10 KB input is under the 1 MiB floor.
    let block = "c".repeat(9_000);
    let refs = "&block;".repeat(100);
    let xml = format!("<!DOCTYPE r [<!ENTITY block \"{block}\">]><r>{refs}</r>");
    let doc = ok(&xml);
    assert_eq!(doc.string_value(doc.root()).len(), 900_000);
}

#[test]
fn depth_limit_is_enforced() {
    let nest = |depth: usize| format!("{}{}", "<d>".repeat(depth), "</d>".repeat(depth));
    assert!(parse(&nest(256)).is_ok());
    assert_eq!(
        parse(&nest(257)).unwrap_err(),
        TreeError::LimitExceeded("max nesting depth")
    );
    // Deeper documents are fine with a raised limit.
    let deep = with_limits(ParserLimits {
        max_depth: 5_000,
        ..ParserLimits::secure_defaults()
    });
    assert!(deep.parse(&nest(5_000)).is_ok());
}

#[test]
fn node_limit_covers_namespace_node_explosion() {
    // 50 prefixes declared once, inherited by 200 nested elements, would make
    // over 10,000 namespace nodes.
    let decls: String = (0..50)
        .map(|i| format!(" xmlns:p{i}=\"urn:{i}\""))
        .collect();
    let xml = format!("<r{decls}>{}{}</r>", "<e>".repeat(200), "</e>".repeat(200));
    let tight = with_limits(ParserLimits {
        max_nodes: 5_000,
        ..ParserLimits::secure_defaults()
    });
    assert_eq!(
        tight.parse(&xml).unwrap_err(),
        TreeError::LimitExceeded("max node count")
    );
    assert!(parse(&xml).is_ok());
}

#[test]
fn input_and_attribute_limits_are_enforced() {
    let small = with_limits(ParserLimits {
        max_input_bytes: 64,
        max_attributes: 2,
        ..ParserLimits::secure_defaults()
    });
    let long = format!("<r>{}</r>", "x".repeat(64));
    assert_eq!(
        small.parse(&long).unwrap_err(),
        TreeError::LimitExceeded("max input bytes")
    );
    assert_eq!(
        small.parse_bytes(long.as_bytes()).unwrap_err(),
        TreeError::LimitExceeded("max input bytes")
    );
    assert!(matches!(
        small.parse("<r a='1' b='2' c='3'/>"),
        Err(TreeError::LimitExceeded(_))
    ));
    assert!(small.parse("<r a='1' b='2'>ok</r>").is_ok());
}

// ----- malformed input ------------------------------------------------------------

#[test]
fn malformed_xml_returns_positioned_syntax_errors() {
    for (xml, line) in [
        ("<r><a></r>", 1),
        ("<r>\n<p:x/></r>", 2),
        ("<r a='1' a='2'/>", 1),
        ("<r/><r/>", 1),
        ("<r>&undefined;</r>", 1),
        ("<r>\n\n<</r>", 3),
        ("text outside", 1),
        ("<r xmlns:xml='urn:wrong'/>", 1),
        ("<r>\u{1}</r>", 1),
    ] {
        match parse(xml) {
            Err(TreeError::ParseError { line: l, .. }) => assert_eq!(l, line, "{xml:?}"),
            other => panic!("{xml:?}: expected a syntax error, got {other:?}"),
        }
    }
}

#[test]
fn truncated_and_empty_inputs_are_errors() {
    for xml in [
        "",
        "   ",
        "<",
        "<r",
        "<r>",
        "<?xml version='1.0'?>",
        "<!DOCTYPE r [",
    ] {
        assert!(parse(xml).is_err(), "{xml:?} should fail");
    }
}

#[test]
fn errors_display_cleanly() {
    let err = parse("<r>\n  <a></b></r>").unwrap_err();
    let text = err.to_string();
    assert!(text.starts_with("XML parse error at 2:"), "{text}");
}
