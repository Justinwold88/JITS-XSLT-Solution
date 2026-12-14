//! Tests for the 27 core functions (XPath 1.0 §4), evaluated through
//! `evaluate` with the default `CoreFunctions`: every function with its
//! edge cases, the spec traps (`round()` on negative halves, `substring()`
//! with `NaN` and infinities, XML-only whitespace, names of every node kind,
//! `id()` and `lang()`), type and arity errors, how functions count against
//! `EvalLimits`, and nodes from more than one document.

use jits_xslt_tree::{
    DocId, Document, DocumentPool, DocumentStore, NodeId, NodeKind, NodeRef, XmlParser, XmlRsParser,
};
use jits_xslt_xpath::{
    evaluate, parse, Arity, Context, CoreFunctions, EvalLimits, ExpandedName, FunctionResolver,
    Namespaces, NativeFunction, Value, Variables, XPathError, XPathFunction,
};

/// The fixture. `item/@key` is declared an ID in the internal DTD subset,
/// and `p:item` has an `xml:id`, so `id()` finds all three items. Languages
/// come from `xml:lang` on `doc`, the second `item`, its `note` (an empty
/// language) and `text`. Written without line breaks between tags, so every
/// text node is one the assertions name.
const XML: &str = concat!(
    "<!DOCTYPE doc [<!ATTLIST item key ID #IMPLIED>]>",
    "<?first some data?>",
    "<doc xmlns:p='urn:p' xml:lang='en'>",
    "<item key='i1' n='1'>One</item>",
    "<item key='i2' n='2.5' xml:lang='de-AT'>Zwei<note xml:lang=''>none</note></item>",
    "<p:item xml:id='x3' n='-4'>  spaced \t out\n text\u{a0} </p:item>",
    "<refs>i2 x3</refs>",
    "<refs>i1\tnope i2</refs>",
    "<!--remark-->",
    "<?target instruction data?>",
    "<def xmlns='urn:d'/>",
    "<text xml:lang='EN-gb'>h\u{e9}llo w\u{f6}rld \u{1F600}</text>",
    "</doc>",
);

struct Fixture {
    doc: Document,
    namespaces: Namespaces,
}

impl Fixture {
    fn new() -> Self {
        let doc = XmlRsParser::with_secure_defaults().parse(XML).unwrap();
        let mut namespaces = Namespaces::new();
        namespaces.insert("p", "urn:p");
        // Another prefix for the same URI: `name()` still gives the prefix
        // the document used.
        namespaces.insert("q", "urn:p");
        namespaces.insert("d", "urn:d");
        Self { doc, namespaces }
    }

    fn ctx(&self) -> Context<'_> {
        Context::new(&self.doc).with_namespaces(&self.namespaces)
    }

    /// Evaluates `expr` with the first node `at` selects as the context node.
    fn eval_at(&self, at: &str, expr: &str) -> Result<Value, XPathError> {
        let node = match evaluate(&parse(at).unwrap(), &self.ctx()) {
            Ok(Value::NodeSet(nodes)) if !nodes.is_empty() => nodes[0],
            other => panic!("{at:?} gave {other:?}, not a node"),
        };
        let expr = parse(expr).unwrap_or_else(|e| panic!("{expr:?} does not parse: {e}"));
        evaluate(&expr, &self.ctx().with_node(node))
    }

    fn value_at(&self, at: &str, expr: &str) -> Value {
        self.eval_at(at, expr)
            .unwrap_or_else(|e| panic!("{expr:?} at {at:?} failed: {e}"))
    }

    fn value(&self, expr: &str) -> Value {
        self.value_at("/", expr)
    }

    fn string_at(&self, at: &str, expr: &str) -> String {
        match self.value_at(at, expr) {
            Value::String(s) => s,
            other => panic!("{expr:?} gave {other:?}, not a string"),
        }
    }

    fn string(&self, expr: &str) -> String {
        self.string_at("/", expr)
    }

    fn number_at(&self, at: &str, expr: &str) -> f64 {
        match self.value_at(at, expr) {
            Value::Number(n) => n,
            other => panic!("{expr:?} gave {other:?}, not a number"),
        }
    }

    fn number(&self, expr: &str) -> f64 {
        self.number_at("/", expr)
    }

    fn is_true_at(&self, at: &str, expr: &str) -> bool {
        match self.value_at(at, expr) {
            Value::Boolean(b) => b,
            other => panic!("{expr:?} gave {other:?}, not a boolean"),
        }
    }

    fn is_true(&self, expr: &str) -> bool {
        self.is_true_at("/", expr)
    }

    /// Labels of the node-set `expr` selects from the root.
    fn nodes(&self, expr: &str) -> Vec<String> {
        match self.value(expr) {
            Value::NodeSet(nodes) => nodes
                .iter()
                .map(|node| {
                    assert_eq!(node.doc, DocId::PRIMARY);
                    label(&self.doc, node.node)
                })
                .collect(),
            other => panic!("{expr:?} gave {other:?}, not a node-set"),
        }
    }

    fn error(&self, expr: &str) -> String {
        match self.eval_at("/", expr) {
            Err(e) => e.to_string(),
            Ok(v) => panic!("{expr:?} gave {v:?}, not an error"),
        }
    }
}

/// `item#1` for an element with an `n` attribute, else its name.
fn label(doc: &Document, id: NodeId) -> String {
    match doc.attribute_by_name(id, "n") {
        Some(n) => format!("{}#{}", doc.qualified_name(id), doc.value(n)),
        None => doc.qualified_name(id),
    }
}

/// Whether `n` is negative zero, which `string()` writes as `0`.
fn is_negative_zero(n: f64) -> bool {
    n == 0.0 && n.is_sign_negative()
}

// ----- the library ----------------------------------------------------------

#[test]
fn the_27_functions_resolve_by_name_with_their_arities() {
    let at_most = Some;
    for (name, min, max) in [
        ("last", 0, at_most(0)),
        ("position", 0, at_most(0)),
        ("count", 1, at_most(1)),
        ("id", 1, at_most(1)),
        ("local-name", 0, at_most(1)),
        ("namespace-uri", 0, at_most(1)),
        ("name", 0, at_most(1)),
        ("string", 0, at_most(1)),
        ("concat", 2, None),
        ("starts-with", 2, at_most(2)),
        ("contains", 2, at_most(2)),
        ("substring-before", 2, at_most(2)),
        ("substring-after", 2, at_most(2)),
        ("substring", 2, at_most(3)),
        ("string-length", 0, at_most(1)),
        ("normalize-space", 0, at_most(1)),
        ("translate", 3, at_most(3)),
        ("boolean", 1, at_most(1)),
        ("not", 1, at_most(1)),
        ("true", 0, at_most(0)),
        ("false", 0, at_most(0)),
        ("lang", 1, at_most(1)),
        ("number", 0, at_most(1)),
        ("sum", 1, at_most(1)),
        ("floor", 1, at_most(1)),
        ("ceiling", 1, at_most(1)),
        ("round", 1, at_most(1)),
    ] {
        let found = CoreFunctions::find(ExpandedName {
            namespace: None,
            local: name,
        })
        .unwrap_or_else(|| panic!("{name}() is missing"));
        assert_eq!(found.arity(), Arity { min, max }, "{name}()");
        // The resolver trait gives the same function.
        let resolved = CoreFunctions
            .function(ExpandedName {
                namespace: None,
                local: name,
            })
            .unwrap();
        assert_eq!(resolved.arity(), found.arity());
    }
    for (namespace, local) in [
        (None, "nope"),
        (None, "key"),
        (None, "document"),
        (None, "Count"),
        (Some("urn:p"), "count"),
        (Some(""), "count"),
    ] {
        assert!(CoreFunctions::find(ExpandedName { namespace, local }).is_none());
    }
}

/// Resolves nothing.
struct NoFunctions;

impl FunctionResolver for NoFunctions {
    fn function(&self, _name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
        None
    }
}

#[test]
fn every_context_starts_with_the_core_functions_until_they_are_replaced() {
    let doc = XmlRsParser::with_secure_defaults()
        .parse("<a><b/><b/></a>")
        .unwrap();
    let expr = parse("count(//b)").unwrap();
    assert_eq!(evaluate(&expr, &Context::new(&doc)), Ok(Value::Number(2.0)));
    let mut pool = DocumentPool::new();
    pool.add(doc.clone());
    let ctx = Context::with_documents(&pool, NodeRef::primary(NodeId::ROOT));
    assert_eq!(evaluate(&expr, &ctx), Ok(Value::Number(2.0)));
    assert_eq!(
        evaluate(&expr, &Context::new(&doc).with_functions(&NoFunctions)),
        Err(XPathError::UnknownFunction {
            name: "count".to_owned()
        })
    );
    assert_eq!(
        evaluate(
            &expr,
            &Context::new(&doc)
                .with_functions(&NoFunctions)
                .with_functions(&CoreFunctions)
        ),
        Ok(Value::Number(2.0))
    );
}

// ----- §4.1 node-set functions ----------------------------------------------

#[test]
fn last_position_and_count() {
    let f = Fixture::new();
    assert_eq!(f.nodes("/doc/*[position() = last()]"), ["text"]);
    assert_eq!(f.nodes("/doc/*[last() - 1]"), ["def"]);
    assert_eq!(f.nodes("//item[position() > 1]"), ["item#2.5"]);
    // Outside a predicate the position and size are the context's own: 1.
    assert_eq!(f.number("position() + last()"), 2.0);
    // Seven elements: the comment and the processing instruction are not.
    assert_eq!(f.number("count(/doc/*)"), 7.0);
    assert_eq!(f.number("count(/doc/node())"), 9.0);
    assert_eq!(f.number("count(//item | //q:item)"), 3.0);
    assert_eq!(f.number("count(//nothing)"), 0.0);
    // `xml`, which every element has, and `p`.
    assert_eq!(f.number("count(/doc/namespace::*)"), 2.0);
}

#[test]
fn id_finds_elements_by_dtd_ids_and_xml_id() {
    let f = Fixture::new();
    assert_eq!(f.nodes("id('i1')"), ["item#1"]);
    // Tokens in any order and with any XML whitespace, duplicates and
    // unknown IDs: the elements come back once each, in document order.
    assert_eq!(f.nodes("id('x3 i1')"), ["item#1", "p:item#-4"]);
    assert_eq!(f.nodes("id(' i2\ti2\n nope ')"), ["item#2.5"]);
    assert_eq!(
        f.nodes("id('i2\u{a0}x3')"),
        Vec::<String>::new(),
        "a no-break space does not separate IDs"
    );
    // A node-set: the tokens of every node's string-value.
    assert_eq!(f.nodes("id(//refs[1])"), ["item#2.5", "p:item#-4"]);
    assert_eq!(f.nodes("id(//refs)"), ["item#1", "item#2.5", "p:item#-4"]);
    // Other types convert to a string first.
    assert!(f.nodes("id(1)").is_empty());
    assert!(f.nodes("id('')").is_empty());
    assert!(f.nodes("id(//nothing)").is_empty());
    // IDs are case-sensitive, and `n` is not an ID.
    assert!(f.nodes("id('I1')").is_empty());
    assert!(f.nodes("id('2.5')").is_empty());
    // A path can follow it.
    assert_eq!(f.string("string(id('i2')/@n)"), "2.5");
    assert_eq!(f.nodes("id('i2')/note"), ["note"]);
}

#[test]
fn names_of_every_kind_of_node() {
    let f = Fixture::new();
    let xml = "http://www.w3.org/XML/1998/namespace";
    // (node, name(), local-name(), namespace-uri())
    for (node, name, local, uri) in [
        ("/", "", "", ""),
        ("/doc", "doc", "doc", ""),
        ("//p:item", "p:item", "item", "urn:p"),
        // The prefix the document used, not the one in the expression.
        ("//q:item", "p:item", "item", "urn:p"),
        ("//d:def", "def", "def", "urn:d"),
        ("/doc/@xml:lang", "xml:lang", "lang", xml),
        ("//item[1]/@key", "key", "key", ""),
        // A namespace node's name is its prefix, in no namespace.
        ("/doc/namespace::p", "p", "p", ""),
        ("/doc/namespace::xml", "xml", "xml", ""),
        ("//d:def/namespace::*[. = 'urn:d']", "", "", ""),
        // A processing instruction's name is its target.
        ("//processing-instruction('target')", "target", "target", ""),
        ("/processing-instruction()", "first", "first", ""),
        ("//comment()", "", "", ""),
        ("//item[1]/text()", "", "", ""),
    ] {
        for (function, expected) in [
            ("name", name),
            ("local-name", local),
            ("namespace-uri", uri),
        ] {
            // With the node as the argument...
            assert_eq!(
                f.string(&format!("{function}({node})")),
                expected,
                "{function}({node})"
            );
            // ...and as the context node, without an argument.
            assert_eq!(
                f.string_at(node, &format!("{function}()")),
                expected,
                "{function}() at {node}"
            );
        }
    }
    // The first node in document order, and "" for an empty node-set.
    assert_eq!(f.string("name(//p:item | /doc/item)"), "item");
    assert_eq!(f.string("name(//refs/.. | //p:item)"), "doc");
    assert_eq!(f.string("local-name(//nothing)"), "");
    assert_eq!(f.string("name(//nothing)"), "");
    assert_eq!(f.string("namespace-uri(//nothing)"), "");
}

// ----- §4.2 string functions ------------------------------------------------

#[test]
fn string_and_concat() {
    let f = Fixture::new();
    assert_eq!(f.string_at("//item[1]", "string()"), "One");
    assert_eq!(f.string("string(//item[2])"), "Zweinone");
    assert_eq!(f.string("string(//nothing)"), "");
    assert_eq!(f.string("string(1 div 0)"), "Infinity");
    assert_eq!(f.string("string(-0.5)"), "-0.5");
    assert_eq!(f.string("string(true())"), "true");
    assert_eq!(f.string("concat('a', 'b')"), "ab");
    // Each argument converts to a string; a node-set through its first node.
    assert_eq!(f.string("concat('a', 1, true(), //item/@n)"), "a1true1");
    assert_eq!(
        f.string("concat(//refs, '|', //refs[2], '|')"),
        "i2 x3|i1\tnope i2|"
    );
    assert_eq!(f.string("concat('', '')"), "");
}

#[test]
fn searching_strings() {
    let f = Fixture::new();
    assert!(f.is_true("starts-with('abc', 'ab')"));
    assert!(f.is_true("starts-with('abc', '')"));
    assert!(f.is_true("starts-with('', '')"));
    assert!(!f.is_true("starts-with('abc', 'b')"));
    assert!(!f.is_true("starts-with('ab', 'abc')"));
    assert!(f.is_true("contains('abc', 'bc')"));
    assert!(f.is_true("contains('abc', '')"));
    assert!(f.is_true("contains(//text, '\u{1F600}')"));
    assert!(!f.is_true("contains('abc', 'cb')"));
    assert!(f.is_true("contains(1.5, '.')"));
    assert_eq!(f.string("substring-before('1999/04/01', '/')"), "1999");
    assert_eq!(f.string("substring-before('1999/04/01', 'x')"), "");
    assert_eq!(f.string("substring-before('abc', '')"), "");
    assert_eq!(f.string("substring-after('1999/04/01', '/')"), "04/01");
    assert_eq!(f.string("substring-after('1999/04/01', '19')"), "99/04/01");
    assert_eq!(f.string("substring-after('abc', 'x')"), "");
    assert_eq!(f.string("substring-after('abc', '')"), "abc");
    assert_eq!(
        f.string("substring-after(//text, 'w\u{f6}')"),
        "rld \u{1F600}"
    );
}

#[test]
fn substring_counts_characters_and_follows_ieee_754() {
    let f = Fixture::new();
    for (expr, expected) in [
        // The examples of §4.2.
        ("substring('12345', 2, 3)", "234"),
        ("substring('12345', 2)", "2345"),
        ("substring('12345', 1.5, 2.6)", "234"),
        ("substring('12345', 0, 3)", "12"),
        ("substring('12345', 0 div 0, 3)", ""),
        ("substring('12345', 1, 0 div 0)", ""),
        ("substring('12345', -42, 1 div 0)", "12345"),
        ("substring('12345', -1 div 0, 1 div 0)", ""),
        // More rounding: round(-0.5) is -0, so positions below 2 remain.
        ("substring('12345', -0.5, 2)", "1"),
        ("substring('12345', 0.5, 1)", "1"),
        ("substring('12345', 2.5, 1)", "3"),
        ("substring('12345', 1.5)", "2345"),
        ("substring('12345', 5)", "5"),
        ("substring('12345', 6)", ""),
        ("substring('12345', 3, -1)", ""),
        ("substring('12345', 1 div 0)", ""),
        ("substring('12345', -1 div 0)", "12345"),
        ("substring('', 1, 1)", ""),
        // Characters, not bytes.
        ("substring(//text, 2, 4)", "\u{e9}llo"),
        ("substring('\u{1F600}a\u{1F600}', 2)", "a\u{1F600}"),
        ("substring('\u{1F600}a\u{1F600}', 3, 1)", "\u{1F600}"),
    ] {
        assert_eq!(f.string(expr), expected, "{expr}");
    }
}

#[test]
fn string_length_and_normalize_space() {
    let f = Fixture::new();
    assert_eq!(f.number("string-length('')"), 0.0);
    // 13 characters in 18 bytes.
    assert_eq!(f.number("string-length(//text)"), 13.0);
    // A combining accent is a character of its own.
    assert_eq!(f.number("string-length('e\u{301}')"), 2.0);
    assert_eq!(f.number_at("//item[1]", "string-length()"), 3.0);
    assert_eq!(f.number("string-length(12.50)"), 4.0);
    // Only the four XML whitespace characters count: the no-break space
    // before the last space stays.
    assert_eq!(
        f.string("normalize-space(//p:item)"),
        "spaced out text\u{a0}"
    );
    assert_eq!(
        f.string_at("//p:item", "normalize-space()"),
        "spaced out text\u{a0}"
    );
    assert_eq!(f.string("normalize-space('  a \t\r\n b  ')"), "a b");
    assert_eq!(
        f.string("normalize-space('\u{a0}x\u{a0}')"),
        "\u{a0}x\u{a0}"
    );
    assert_eq!(
        f.string("normalize-space('\u{2003}x\u{3000}')"),
        "\u{2003}x\u{3000}"
    );
    assert_eq!(f.string("normalize-space('   ')"), "");
    assert_eq!(f.string("normalize-space('')"), "");
}

#[test]
fn translate_maps_characters_by_their_first_position() {
    let f = Fixture::new();
    for (expr, expected) in [
        // The examples of §4.2.
        ("translate('bar', 'abc', 'ABC')", "BAr"),
        ("translate('--aaa--', 'abc-', 'ABC')", "AAA"),
        // A repeated character uses its first position.
        ("translate('aaa', 'aa', 'bc')", "bbb"),
        ("translate('abcabc', 'cbac', 'xyzw')", "zyxzyx"),
        // Characters without a counterpart are removed.
        ("translate('abc', 'abc', '')", ""),
        ("translate('a-b-c', '-', '')", "abc"),
        // Extra characters in the third string are ignored.
        ("translate('abc', 'b', 'xyz')", "axc"),
        ("translate('abc', '', 'xyz')", "abc"),
        // Characters, not bytes.
        (
            "translate('h\u{e9}llo', '\u{e9}l', '\u{1F600}L')",
            "h\u{1F600}LLo",
        ),
        ("translate('\u{1F600}\u{1F600}x', '\u{1F600}', 'y')", "yyx"),
        ("translate(12.5, '.', ',')", "12,5"),
    ] {
        assert_eq!(f.string(expr), expected, "{expr}");
    }
}

#[test]
fn translate_stays_linear_with_long_strings() {
    // 30,000 distinct characters to map and 200,000 to translate: a table
    // searched from the start for every character would compare about
    // 3 x 10^9 times.
    let from: String = (0x4E00..).filter_map(char::from_u32).take(30_000).collect();
    let to: String = from.chars().rev().collect();
    let text: String = from.chars().cycle().take(200_000).collect();
    let mut variables = Variables::new();
    variables.insert("text", Value::String(text));
    variables.insert("from", Value::String(from.clone()));
    variables.insert("to", Value::String(to.clone()));
    let doc = Document::default();
    let ctx = Context::new(&doc).with_variables(&variables);
    let translated = evaluate(&parse("translate($text, $from, $to)").unwrap(), &ctx).unwrap();
    let Value::String(translated) = translated else {
        panic!("not a string")
    };
    assert_eq!(translated.chars().count(), 200_000);
    assert!(translated.starts_with(&to[..to.char_indices().nth(10).unwrap().0]));
}

// ----- §4.3 boolean functions -----------------------------------------------

#[test]
fn boolean_not_true_and_false() {
    let f = Fixture::new();
    for (expr, expected) in [
        ("boolean(1)", true),
        ("boolean(0)", false),
        ("boolean(-0)", false),
        ("boolean(0 div 0)", false),
        ("boolean(1 div 0)", true),
        ("boolean('')", false),
        ("boolean('false')", true),
        ("boolean(' ')", true),
        ("boolean(//item)", true),
        ("boolean(//nothing)", false),
        ("not(1)", false),
        ("not('')", true),
        ("not(//nothing)", true),
        ("true()", true),
        ("false()", false),
        ("true() = boolean('x')", true),
        ("not(false()) and true()", true),
    ] {
        assert_eq!(f.is_true(expr), expected, "{expr}");
    }
}

#[test]
fn lang_uses_the_nearest_xml_lang_and_matches_sublanguages() {
    let f = Fixture::new();
    for (at, wanted, expected) in [
        // `doc` says `en`, and the first item has nothing of its own.
        ("/doc", "en", true),
        ("//item[1]", "en", true),
        ("//item[1]", "EN", true),
        ("//item[1]", "en-US", false),
        ("//item[1]", "e", false),
        ("//item[1]", "", false),
        // The nearest `xml:lang` wins: `de-AT`.
        ("//item[2]", "de", true),
        ("//item[2]", "DE-at", true),
        ("//item[2]", "de-AT-1996", false),
        ("//item[2]", "en", false),
        // An empty `xml:lang` is a language of its own: only `''` matches.
        ("//note", "", true),
        ("//note", "de", false),
        ("//text", "en", true),
        ("//text", "en-GB", true),
        ("//text", "gb", false),
        // Other kinds of nodes use their element's language.
        ("//item[2]/@n", "de", true),
        ("//item[1]/text()", "en", true),
        ("/doc/comment()", "en", true),
        ("/doc/namespace::p", "en", true),
        // Nothing above the root or a top-level PI has a language.
        ("/", "en", false),
        ("/processing-instruction()", "en", false),
    ] {
        assert_eq!(
            f.is_true_at(at, &format!("lang('{wanted}')")),
            expected,
            "lang('{wanted}') at {at}"
        );
    }
    assert_eq!(f.nodes("//*[lang('de')]"), ["item#2.5"]);
    // Every element but the second item and its note.
    assert_eq!(f.number("count(//*[lang('en')])"), 7.0);
    // A plain `lang` attribute is not `xml:lang`, and a document without
    // either has no language at all.
    for xml in ["<a lang='en'><b/></a>", "<a><b/></a>"] {
        let doc = XmlRsParser::with_secure_defaults().parse(xml).unwrap();
        let value = evaluate(&parse("//b[lang('en')]").unwrap(), &Context::new(&doc));
        assert_eq!(value, Ok(Value::NodeSet(vec![])), "{xml}");
    }
}

// ----- §4.4 number functions ------------------------------------------------

#[test]
fn number_and_sum() {
    let f = Fixture::new();
    assert_eq!(f.number("number('  12.5\n')"), 12.5);
    assert_eq!(f.number("number(true())"), 1.0);
    assert_eq!(f.number("number(//item[2]/@n)"), 2.5);
    assert_eq!(f.number_at("//item[2]/@n", "number()"), 2.5);
    for expr in [
        "number('1e2')",
        "number('+1')",
        "number('Infinity')",
        "number('\u{a0}1')",
        "number(//nothing)",
        "number()",
    ] {
        assert!(f.number(expr).is_nan(), "{expr}");
    }
    // Only `item` elements in no namespace: 1 + 2.5.
    assert_eq!(f.number("sum(//item/@n)"), 3.5);
    assert_eq!(f.number("sum(//@n)"), -0.5);
    assert_eq!(f.number("sum(//nothing)"), 0.0);
    assert!(f.number("sum(//refs)").is_nan());
}

#[test]
fn floor_ceiling_and_round() {
    let f = Fixture::new();
    for (expr, expected) in [
        ("floor(2.5)", 2.0),
        ("floor(-2.5)", -3.0),
        ("floor(-0.5)", -1.0),
        ("floor(0.5)", 0.0),
        ("floor('7.9')", 7.0),
        ("ceiling(2.1)", 3.0),
        ("ceiling(-2.9)", -2.0),
        ("ceiling(0.5)", 1.0),
        ("round(2.5)", 3.0),
        ("round(2.4999)", 2.0),
        ("round(-2.5)", -2.0),
        ("round(-1.5)", -1.0),
        ("round(-2.6)", -3.0),
        ("round(1 div 0)", f64::INFINITY),
        ("round(-1 div 0)", f64::NEG_INFINITY),
        ("floor(-1 div 0)", f64::NEG_INFINITY),
        ("ceiling(1 div 0)", f64::INFINITY),
    ] {
        assert_eq!(f.number(expr), expected, "{expr}");
    }
    for expr in ["round(0 div 0)", "floor(0 div 0)", "ceiling('x')"] {
        assert!(f.number(expr).is_nan(), "{expr}");
    }
    // Negative zero, which `1 div` turns into -Infinity.
    for expr in [
        "round(-0.5)",
        "round(-0.2)",
        "round(-0)",
        "ceiling(-0.5)",
        "floor(-0)",
    ] {
        assert!(is_negative_zero(f.number(expr)), "{expr}");
        assert_eq!(
            f.number(&format!("1 div {expr}")),
            f64::NEG_INFINITY,
            "1 div {expr}"
        );
    }
    assert!(!is_negative_zero(f.number("round(0.2)")));
}

// ----- errors ---------------------------------------------------------------

#[test]
fn node_set_arguments_must_be_node_sets() {
    let f = Fixture::new();
    for (expr, message) in [
        (
            "count('x')",
            "the argument of count() must be a node-set, found a string",
        ),
        (
            "sum(1)",
            "the argument of sum() must be a node-set, found a number",
        ),
        (
            "name(true())",
            "the argument of name() must be a node-set, found a boolean",
        ),
        (
            "local-name('x')",
            "the argument of local-name() must be a node-set, found a string",
        ),
        (
            "namespace-uri(1)",
            "the argument of namespace-uri() must be a node-set, found a number",
        ),
    ] {
        assert_eq!(f.error(expr), message, "{expr}");
    }
}

#[test]
fn argument_counts_are_checked() {
    let f = Fixture::new();
    for (expr, message) in [
        ("true(1)", "function true() takes no arguments, found 1"),
        ("lang()", "function lang() takes 1 argument, found 0"),
        (
            "concat('a')",
            "function concat() takes at least 2 arguments, found 1",
        ),
        (
            "substring('a')",
            "function substring() takes 2 or 3 arguments, found 1",
        ),
        (
            "substring('a', 1, 2, 3)",
            "function substring() takes 2 or 3 arguments, found 4",
        ),
        (
            "translate('a', 'b')",
            "function translate() takes 3 arguments, found 2",
        ),
        (
            "name(/, /)",
            "function name() takes at most 1 argument, found 2",
        ),
    ] {
        assert_eq!(f.error(expr), message, "{expr}");
    }
}

// ----- limits ---------------------------------------------------------------

fn with_limits(
    doc: &Document,
    variables: &Variables,
    expr: &str,
    max_steps: u64,
    max_nodes: usize,
) -> Result<Value, XPathError> {
    let ctx = Context::new(doc)
        .with_variables(variables)
        .with_limits(EvalLimits {
            max_steps,
            max_node_set_size: max_nodes,
            ..EvalLimits::secure_defaults()
        });
    evaluate(&parse(expr).unwrap(), &ctx)
}

fn too_many_steps(max: u64) -> XPathError {
    XPathError::EvalLimitExceeded { what: "steps", max }
}

#[test]
fn text_counts_against_max_steps() {
    let none = Variables::new();
    // One text node of 8,000 bytes. `string-length(/)` takes 1,006 steps:
    // 1 for the call, 1 for `/`, 4 for the nodes under the root (the root,
    // `a`, its `xml` namespace node and the text) and 1,000 for the 8,000
    // bytes of its string-value.
    let xml = format!("<a>{}</a>", "x".repeat(8_000));
    let doc = XmlRsParser::with_secure_defaults().parse(&xml).unwrap();
    assert_eq!(
        with_limits(&doc, &none, "string-length(/)", 1_006, 10),
        Ok(Value::Number(8_000.0))
    );
    assert_eq!(
        with_limits(&doc, &none, "string-length(/)", 1_005, 10),
        Err(too_many_steps(1_005))
    );
    // `concat()` counts the string it makes as it grows: 3,000 steps for
    // 24,000 bytes, on top of 1 + 1 for the two calls and 3 x 1,005 for the
    // arguments.
    let tripled = "string-length(concat(/, /, /))";
    assert_eq!(
        with_limits(&doc, &none, tripled, 6_017, 10),
        Ok(Value::Number(24_000.0))
    );
    assert_eq!(
        with_limits(&doc, &none, tripled, 6_016, 10),
        Err(too_many_steps(6_016))
    );
    // A string literal counts every time it is copied: here once for each
    // of the 8 nodes `//node()` selects (`a` and the seven `b`s).
    // `count(//node()['y'])` takes 44 steps; with 800 bytes in the literal
    // each copy takes 100 steps instead of 1: 44 - 8 + 800 = 836.
    let doc = XmlRsParser::with_secure_defaults()
        .parse("<a><b/><b/><b/><b/><b/><b/><b/></a>")
        .unwrap();
    assert!(with_limits(&doc, &none, "count(//node()['y'])", 44, 10).is_ok());
    assert!(with_limits(&doc, &none, "count(//node()['y'])", 43, 10).is_err());
    let literal = format!("count(//node()['{}'])", "y".repeat(800));
    assert_eq!(
        with_limits(&doc, &none, &literal, 836, 10),
        Ok(Value::Number(8.0))
    );
    assert_eq!(
        with_limits(&doc, &none, &literal, 835, 10),
        Err(too_many_steps(835))
    );
    // So does a string from a variable.
    let mut variables = Variables::new();
    variables.insert("s", Value::String("z".repeat(800)));
    assert!(with_limits(&doc, &variables, "count(//node()[$s])", 836, 10).is_ok());
    assert_eq!(
        with_limits(&doc, &variables, "count(//node()[$s])", 835, 10),
        Err(too_many_steps(835))
    );
}

#[test]
fn a_function_result_is_held_to_max_node_set_size() {
    let f = Fixture::new();
    let none = Variables::new();
    assert_eq!(
        with_limits(&f.doc, &none, "count(id('i1 i2 x3'))", 1_000, 3),
        Ok(Value::Number(3.0))
    );
    assert_eq!(
        with_limits(&f.doc, &none, "id('i1 i2 x3')", 1_000, 2),
        Err(XPathError::EvalLimitExceeded {
            what: "nodes in one node-set",
            max: 2
        })
    );
    // The limit is on distinct nodes: a token repeated 10,000 times finds
    // one element.
    let mut variables = Variables::new();
    variables.insert("many", Value::String("i1 ".repeat(10_000)));
    assert_eq!(
        with_limits(&f.doc, &variables, "count(id($many))", 10_000, 1),
        Ok(Value::Number(1.0))
    );
}

/// `text17()` counts 17 bytes of text: 3 steps.
static TEXT17: NativeFunction = NativeFunction::new(Arity::exactly(0), |ctx, _| {
    ctx.charge_text(17)?;
    Ok(Value::Boolean(true))
});

struct Text17;

impl FunctionResolver for Text17 {
    fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
        (name.local == "text17").then_some(&TEXT17 as &dyn XPathFunction)
    }
}

#[test]
fn charge_text_takes_a_step_per_8_bytes_rounded_up() {
    let doc = Document::default();
    let run = |max_steps| {
        let ctx = Context::new(&doc)
            .with_functions(&Text17)
            .with_limits(EvalLimits {
                max_steps,
                ..EvalLimits::secure_defaults()
            });
        evaluate(&parse("text17()").unwrap(), &ctx)
    };
    // One step for the call, three for the text.
    assert_eq!(run(4), Ok(Value::Boolean(true)));
    assert_eq!(run(3), Err(too_many_steps(3)));
}

// ----- several documents ----------------------------------------------------

#[test]
fn functions_read_each_node_from_its_own_document() {
    let parser = XmlRsParser::with_secure_defaults();
    let mut pool = DocumentPool::new();
    let first = pool.add(parser.parse(XML).unwrap());
    let other = pool.add(
        parser
            .parse(
                "<other xml:lang='fr' xmlns:z='urn:z'><z:item xml:id='i1' n='9'>B</z:item></other>",
            )
            .unwrap(),
    );
    let element = |doc: DocId, name: &str| {
        let document = pool.document(doc).unwrap();
        let id = document
            .all_nodes()
            .find(|&id| document.kind(id) == NodeKind::Element && document.local_name(id) == name)
            .unwrap();
        NodeRef::new(doc, id)
    };
    let refs = element(first, "refs");
    let their_item = element(other, "item");
    let mut variables = Variables::new();
    variables.insert("refs", Value::NodeSet(vec![refs]));
    variables.insert(
        "mixed",
        Value::node_set(vec![their_item, element(first, "doc")]),
    );
    variables.insert("theirs", Value::NodeSet(vec![their_item]));
    let eval_at = |at: NodeRef, expr: &str| {
        let ctx = Context::with_documents(&pool, at).with_variables(&variables);
        evaluate(&parse(expr).unwrap(), &ctx).unwrap_or_else(|e| panic!("{expr}: {e}"))
    };
    let string = |value: Value| value.to_string(&pool);
    let ours_root = NodeRef::new(first, NodeId::ROOT);
    let their_root = NodeRef::new(other, NodeId::ROOT);
    // `id()` looks in the context node's document, wherever its argument's
    // nodes come from: `i1` is an `item` here and a `z:item` there.
    assert_eq!(string(eval_at(ours_root, "name(id('i1'))")), "item");
    assert_eq!(string(eval_at(their_root, "name(id('i1'))")), "z:item");
    assert_eq!(
        eval_at(their_root, "id($refs)"),
        Value::NodeSet(vec![]),
        "the tokens of the first document's refs are not IDs in the second"
    );
    assert_eq!(eval_at(ours_root, "count(id($refs))"), Value::Number(2.0));
    // Names come from each node's own document, whose names are interned
    // in their own order.
    assert_eq!(string(eval_at(ours_root, "name($theirs)")), "z:item");
    assert_eq!(
        string(eval_at(ours_root, "namespace-uri($theirs)")),
        "urn:z"
    );
    assert_eq!(string(eval_at(ours_root, "name($mixed)")), "doc");
    // 9 from their `z:item`, 1 and 2.5 from our `item`s.
    assert_eq!(
        eval_at(ours_root, "sum($theirs/@n | //item/@n)"),
        Value::Number(12.5)
    );
    assert_eq!(
        string(eval_at(ours_root, "concat($theirs, $refs)")),
        "Bi2 x3"
    );
    // `lang()` uses the context node's document too.
    assert_eq!(eval_at(their_item, "lang('fr')"), Value::Boolean(true));
    assert_eq!(eval_at(their_item, "lang('en')"), Value::Boolean(false));
    assert_eq!(eval_at(refs, "lang('en')"), Value::Boolean(true));
}
