//! Integration tests for the XPath 1.0 parser: the classic lexer and parser
//! traps, abbreviations, precedence, every `select` and `test` expression in
//! the corpus stylesheets, and the security limits.
//!
//! Most checks compare the unabbreviated form that `Display` writes, which
//! shows the tree's shape: every step is spelled out and every operator
//! expression is in parentheses.

use std::fs;
use std::path::{Path, PathBuf};

use jits_xslt_tree::{Document, NodeKind, XmlParser, XmlRsParser};
use jits_xslt_xpath::{
    parse, parse_with_limits, Axis, BinaryOp, Expr, LocationPath, NodeTest, QName, Span, Step,
    XPathError, XPathLimits,
};

/// Parses `source` and returns its unabbreviated form, after checking that
/// the unabbreviated form parses back to the same tree.
fn canonical(source: &str) -> String {
    let expr = parse(source).unwrap_or_else(|err| panic!("{source:?} should parse: {err}"));
    let text = expr.to_string();
    assert_eq!(
        parse(&text).as_ref(),
        Ok(&expr),
        "{text:?}, the canonical form of {source:?}, parses to a different tree"
    );
    text
}

fn path(absolute: bool, steps: Vec<Step>) -> Expr {
    Expr::Path(LocationPath { absolute, steps })
}

fn named(axis: Axis, local: &str) -> Step {
    Step::new(axis, NodeTest::Name(QName::unprefixed(local)))
}

fn with_predicates(mut step: Step, predicates: Vec<Expr>) -> Step {
    step.predicates = predicates;
    step
}

// ----- §3.7 traps -----------------------------------------------------------

#[test]
fn keywords_are_names_where_no_operator_is_expected() {
    assert_eq!(canonical("div/div"), "child::div/child::div");
    assert_eq!(canonical("and[or]"), "child::and[child::or]");
    assert_eq!(
        canonical("div/and/or/mod"),
        "child::div/child::and/child::or/child::mod"
    );
    assert_eq!(canonical("div div div"), "(child::div div child::div)");
    assert_eq!(canonical("mod mod mod"), "(child::mod mod child::mod)");
    assert_eq!(
        canonical("or or and and and"),
        "(child::or or (child::and and child::and))"
    );
}

#[test]
fn star_is_multiply_only_after_an_operand() {
    assert_eq!(canonical("a * b"), "(child::a * child::b)");
    assert_eq!(canonical("*/a"), "child::*/child::a");
    assert_eq!(canonical("a/*"), "child::a/child::*");
    assert_eq!(canonical("(*)[1]"), "(child::*)[1]");
    assert_eq!(canonical("* * *"), "(child::* * child::*)");
    assert_eq!(canonical("@*"), "attribute::*");
    assert_eq!(canonical("count(*)"), "count(child::*)");
    assert_eq!(canonical("2*3"), "(2 * 3)");
    assert_eq!(canonical("$x*$y"), "($x * $y)");
}

#[test]
fn hyphens_and_dots_belong_to_names() {
    assert_eq!(canonical("a-b"), "child::a-b");
    assert_eq!(canonical("a - b"), "(child::a - child::b)");
    assert_eq!(canonical("a -b"), "(child::a - child::b)");
    assert_eq!(canonical("a.b"), "child::a.b");
    assert_eq!(canonical("5-3"), "(5 - 3)");
    // The variable named `a-1`, not `$a - 1`.
    assert_eq!(canonical("$a-1"), "$a-1");
    // The name `a-` followed by the name `b`, which §3.7 makes an error.
    assert_eq!(
        parse("a- b"),
        Err(XPathError::TrailingTokens {
            span: Span::new(3, 4),
            found: "'b'".to_owned()
        })
    );
}

#[test]
fn unary_minus_stacks() {
    assert_eq!(canonical("1 - -2"), "(1 - -(2))");
    assert_eq!(canonical("--1"), "-(-(1))");
    assert_eq!(canonical("- - - 1"), "-(-(-(1)))");
    assert_eq!(canonical("-2 * 3"), "(-(2) * 3)");
    assert_eq!(canonical("2 * -3"), "(2 * -(3))");
    // Unary minus binds more loosely than `|`.
    assert_eq!(canonical("-a|b"), "-((child::a | child::b))");
}

#[test]
fn names_become_axes_node_types_or_functions_by_what_follows() {
    assert_eq!(canonical("child :: x"), "child::x");
    assert_eq!(canonical("child"), "child::child");
    assert_eq!(canonical("text"), "child::text");
    assert_eq!(canonical("text ()"), "child::text()");
    assert_eq!(canonical("node()"), "child::node()");
    assert_eq!(canonical("comment()"), "child::comment()");
    assert_eq!(canonical("namespace::*"), "namespace::*");
    assert_eq!(canonical("foo (1)"), "foo(1)");
    // A prefixed name is never a node type test.
    assert_eq!(canonical("ext:node()"), "ext:node()");
}

#[test]
fn processing_instruction_tests_keep_their_target() {
    assert_eq!(
        parse("processing-instruction('xml-stylesheet')"),
        Ok(path(
            false,
            vec![Step::new(
                Axis::Child,
                NodeTest::ProcessingInstruction(Some("xml-stylesheet".to_owned()))
            )]
        ))
    );
    assert_eq!(
        canonical("processing-instruction('xml-stylesheet')"),
        "child::processing-instruction('xml-stylesheet')"
    );
    assert_eq!(
        canonical("processing-instruction()"),
        "child::processing-instruction()"
    );
}

// ----- abbreviations and paths ----------------------------------------------

#[test]
fn abbreviations_expand_to_full_steps() {
    assert_eq!(
        parse("//a//b"),
        Ok(path(
            true,
            vec![
                Step::new(Axis::DescendantOrSelf, NodeTest::Node),
                named(Axis::Child, "a"),
                Step::new(Axis::DescendantOrSelf, NodeTest::Node),
                named(Axis::Child, "b"),
            ]
        ))
    );
    assert_eq!(
        canonical("//a//b"),
        "/descendant-or-self::node()/child::a/descendant-or-self::node()/child::b"
    );
    assert_eq!(canonical("."), "self::node()");
    assert_eq!(canonical(".."), "parent::node()");
    assert_eq!(canonical("@id"), "attribute::id");
    assert_eq!(canonical("../@id"), "parent::node()/attribute::id");
    assert_eq!(
        canonical(".//p"),
        "self::node()/descendant-or-self::node()/child::p"
    );
    assert_eq!(canonical("/a/b"), "/child::a/child::b");
    assert_eq!(
        canonical("a//@x"),
        "child::a/descendant-or-self::node()/attribute::x"
    );
}

#[test]
fn root_is_an_absolute_path_with_no_steps() {
    assert_eq!(parse("/"), Ok(path(true, vec![])));
    assert_eq!(canonical("/"), "/");
    assert_eq!(canonical("/ | /a"), "(/ | /child::a)");
    assert_eq!(canonical("count(/)"), "count(/)");
    assert_eq!(canonical("(/) * 2"), "((/) * 2)");
    // After `/`, `*` is a name test (§3.7), so this is `/*` followed by `2`.
    assert!(matches!(
        parse("/ * 2"),
        Err(XPathError::TrailingTokens { .. })
    ));
}

#[test]
fn chained_predicates_stay_separate() {
    assert_eq!(
        parse("a[1][2]"),
        Ok(path(
            false,
            vec![with_predicates(
                named(Axis::Child, "a"),
                vec![Expr::Number(1.0), Expr::Number(2.0)]
            )]
        ))
    );
    assert_eq!(canonical("a[1][2]"), "child::a[1][2]");
}

#[test]
fn filter_expressions_keep_predicates_and_a_trailing_path() {
    assert_eq!(
        parse("id('x')//item[1]"),
        Ok(Expr::Filter {
            primary: Box::new(Expr::FunctionCall {
                name: QName::unprefixed("id"),
                args: vec![Expr::Literal("x".to_owned())],
            }),
            predicates: vec![],
            tail: Some(LocationPath {
                absolute: false,
                steps: vec![
                    Step::new(Axis::DescendantOrSelf, NodeTest::Node),
                    with_predicates(named(Axis::Child, "item"), vec![Expr::Number(1.0)]),
                ],
            }),
        })
    );
    assert_eq!(
        canonical("id('x')//item[1]"),
        "id('x')/descendant-or-self::node()/child::item[1]"
    );
    assert_eq!(
        parse("($a | $b)[last()]"),
        Ok(Expr::Filter {
            primary: Box::new(Expr::Union(vec![
                Expr::Variable(QName::unprefixed("a")),
                Expr::Variable(QName::unprefixed("b")),
            ])),
            predicates: vec![Expr::FunctionCall {
                name: QName::unprefixed("last"),
                args: vec![],
            }],
            tail: None,
        })
    );
    assert_eq!(canonical("($a | $b)[last()]"), "($a | $b)[last()]");
    assert_eq!(canonical("$nodes[1]/@id"), "$nodes[1]/attribute::id");
    assert_eq!(canonical("f()[1][2]"), "f()[1][2]");
    assert_eq!(canonical("(f()[1])[2]"), "(f()[1])[2]");
    // Parentheses around a primary expression leave no trace.
    assert_eq!(canonical("(((1)))"), "1");
}

#[test]
fn a_parenthesized_path_is_filtered_as_a_whole() {
    // `(a)[1]` is the first `a` child overall; `a[1]` is a predicate on the step.
    assert_eq!(canonical("(a)[1]"), "(child::a)[1]");
    assert_eq!(canonical("a[1]"), "child::a[1]");
    assert_ne!(parse("(a)[1]"), parse("a[1]"));
}

#[test]
fn ancestor_or_self_with_a_namespace_wildcard_and_predicate() {
    assert_eq!(
        parse("ancestor-or-self::ns:*[@id='1']"),
        Ok(path(
            false,
            vec![with_predicates(
                Step::new(
                    Axis::AncestorOrSelf,
                    NodeTest::NamespaceWildcard("ns".to_owned())
                ),
                vec![Expr::Binary(
                    BinaryOp::Equal,
                    Box::new(path(false, vec![named(Axis::Attribute, "id")])),
                    Box::new(Expr::Literal("1".to_owned())),
                )]
            )]
        ))
    );
    assert_eq!(
        canonical("ancestor-or-self::ns:*[@id='1']"),
        "ancestor-or-self::ns:*[(attribute::id = '1')]"
    );
}

#[test]
fn every_axis_name_is_recognized() {
    for axis in Axis::ALL {
        let source = format!("{}::node()", axis.name());
        assert_eq!(
            parse(&source),
            Ok(path(false, vec![Step::new(axis, NodeTest::Node)])),
            "{source}"
        );
    }
}

// ----- operators -------------------------------------------------------------

#[test]
fn operators_follow_xpath_precedence() {
    assert_eq!(canonical("1 + 2 * 3"), "(1 + (2 * 3))");
    assert_eq!(canonical("1 - 2 - 3"), "((1 - 2) - 3)");
    assert_eq!(canonical("8 div 4 div 2"), "((8 div 4) div 2)");
    assert_eq!(canonical("7 mod 4 * 2"), "((7 mod 4) * 2)");
    assert_eq!(canonical("1 < 2 = 3 > 4"), "((1 < 2) = (3 > 4))");
    assert_eq!(canonical("1 <= 2 >= 3"), "((1 <= 2) >= 3)");
    assert_eq!(
        canonical("a = b != c"),
        "((child::a = child::b) != child::c)"
    );
    assert_eq!(canonical("a | b = c"), "((child::a | child::b) = child::c)");
    assert_eq!(
        canonical("1 + 2 < 3 * 4 = true()"),
        "(((1 + 2) < (3 * 4)) = true())"
    );
}

#[test]
fn or_and_and_build_flat_lists() {
    assert_eq!(
        parse("a or b and c"),
        Ok(Expr::Or(vec![
            path(false, vec![named(Axis::Child, "a")]),
            Expr::And(vec![
                path(false, vec![named(Axis::Child, "b")]),
                path(false, vec![named(Axis::Child, "c")]),
            ]),
        ]))
    );
    assert_eq!(
        canonical("a or b or c"),
        "(child::a or child::b or child::c)"
    );
    assert_eq!(
        canonical("a and b or c and d"),
        "((child::a and child::b) or (child::c and child::d))"
    );
}

#[test]
fn literals_and_numbers() {
    assert_eq!(parse("\"it's\""), Ok(Expr::Literal("it's".to_owned())));
    assert_eq!(
        parse("'say \"hi\"'"),
        Ok(Expr::Literal("say \"hi\"".to_owned()))
    );
    assert_eq!(canonical("concat('a', \"b'c\")"), "concat('a', \"b'c\")");
    assert_eq!(canonical(".5 + 5."), "(0.5 + 5)");
    assert_eq!(parse("12.34"), Ok(Expr::Number(12.34)));
    assert_eq!(parse("007"), Ok(Expr::Number(7.0)));
    // No exponents and no escapes in XPath 1.0.
    assert!(matches!(
        parse("1e5"),
        Err(XPathError::TrailingTokens { .. })
    ));
    assert!(matches!(
        parse("'it''s'"),
        Err(XPathError::TrailingTokens { .. })
    ));
    // A number too large for a double is infinity, and still round-trips.
    let huge = format!("1{}", "0".repeat(400));
    assert_eq!(parse(&huge), Ok(Expr::Number(f64::INFINITY)));
    canonical(&huge);
}

#[test]
fn expressions_from_the_step_2_3_plan() {
    let cases = [
        (
            "book[count(. | key('books-by-cat', @category)[1]) = 1]",
            "child::book[(count((self::node() | key('books-by-cat', attribute::category)[1])) = 1)]",
        ),
        ("(position() - 1) * 90 + 10", "(((position() - 1) * 90) + 10)"),
        (
            "concat(groupId, ',', artifactId, ',', version)",
            "concat(child::groupId, ',', child::artifactId, ',', child::version)",
        ),
        (
            "count(testcase[not(failure)])",
            "count(child::testcase[not(child::failure)])",
        ),
        ("@*|node()", "(attribute::* | child::node())"),
    ];
    for (source, expected) in cases {
        assert_eq!(canonical(source), expected, "{source}");
    }
}

// ----- the corpus ------------------------------------------------------------

const XSLT_NAMESPACE: &str = "http://www.w3.org/1999/XSL/Transform";

#[test]
fn every_select_and_test_expression_in_the_corpus_parses() {
    let parser = XmlRsParser::with_secure_defaults();
    let stylesheets = corpus_stylesheets();
    assert_eq!(stylesheets.len(), 20, "the corpus has 20 stylesheets");
    let mut parsed = Vec::new();
    let mut failures = Vec::new();
    for file in &stylesheets {
        let source = fs::read_to_string(file).expect("read stylesheet");
        let doc = parser
            .parse(&source)
            .unwrap_or_else(|err| panic!("{}: {err}", file.display()));
        let expressions = xslt_expressions(&doc);
        assert!(
            !expressions.is_empty(),
            "{} has no select or test attribute",
            file.display()
        );
        for (attribute, expression) in expressions {
            match parse(expression) {
                Ok(_) => parsed.push(expression.to_owned()),
                Err(err) => failures.push(format!(
                    "{}: {attribute}=\"{expression}\": {err}",
                    file.display()
                )),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "failed to parse:\n{}",
        failures.join("\n")
    );
    assert_eq!(parsed.len(), 78, "select and test attributes in the corpus");
    for expected in [
        "book[count(. | key('books-by-cat', @category)[1]) = 1]",
        "concat(groupId, ',', artifactId, ',', version)",
        "count(testcase[not(failure)])",
        "@*|node()",
    ] {
        assert!(
            parsed.iter().any(|expression| expression == expected),
            "the corpus no longer has {expected}"
        );
    }
}

fn corpus_stylesheets() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("read corpus directory")
        .map(|entry| entry.expect("corpus entry").path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "xsl"))
        .collect();
    files.sort();
    files
}

/// The `select` and `test` attributes of XSLT instructions, with their values.
fn xslt_expressions(doc: &Document) -> Vec<(&str, &str)> {
    doc.all_nodes()
        .filter(|&node| {
            doc.kind(node) == NodeKind::Element && doc.namespace_uri(node) == Some(XSLT_NAMESPACE)
        })
        .flat_map(|element| doc.attributes(element))
        .filter(|&attr| {
            doc.namespace_uri(attr).is_none() && matches!(doc.local_name(attr), "select" | "test")
        })
        .map(|attr| (doc.local_name(attr), doc.value(attr)))
        .collect()
}

// ----- security limits -------------------------------------------------------

#[test]
fn oversized_input_is_rejected_before_scanning() {
    let max = XPathLimits::secure_defaults().max_input_bytes;
    // Even a string that would fail to lex is reported as too long.
    let too_long = "#".repeat(max + 1);
    assert_eq!(
        parse(&too_long),
        Err(XPathError::InputTooLong { len: max + 1, max })
    );
    assert!(parse(&"a".repeat(max)).is_ok(), "exactly at the limit");
}

#[test]
fn deep_parentheses_hit_the_depth_limit() {
    // The 129th `(` opens one level too many.
    assert_eq!(
        parse(&"(".repeat(200)),
        Err(XPathError::DepthLimitExceeded {
            span: Span::new(128, 129),
            max: 128
        })
    );
}

/// Expressions nested `n` levels deep, one for each kind of nesting.
fn nested(n: usize) -> [(&'static str, String); 5] {
    [
        (
            "parentheses",
            format!("{}1{}", "(".repeat(n), ")".repeat(n)),
        ),
        (
            "predicates",
            format!("{}1{}", "a[".repeat(n), "]".repeat(n)),
        ),
        (
            "function arguments",
            format!("{}1{}", "f(".repeat(n), ")".repeat(n)),
        ),
        ("unary minus", format!("{}1", "-".repeat(n))),
        ("operator chain", format!("1{}", "+1".repeat(n))),
    ]
}

#[test]
fn every_kind_of_nesting_counts_toward_the_depth_limit() {
    let max = XPathLimits::secure_defaults().max_depth;
    for (kind, source) in nested(max) {
        assert!(parse(&source).is_ok(), "{kind}: {max} levels should parse");
    }
    for (kind, source) in nested(max + 1) {
        assert!(
            matches!(parse(&source), Err(XPathError::DepthLimitExceeded { .. })),
            "{kind}: {} levels should fail",
            max + 1
        );
    }
}

#[test]
fn the_deepest_accepted_expressions_fit_in_a_small_stack() {
    // 1 MiB: half of what Rust gives a spawned thread, and what WebAssembly
    // gets by default. Running out of stack would abort the test process.
    let worker = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let max = XPathLimits::secure_defaults().max_depth;
            for (kind, source) in nested(max) {
                assert!(parse(&source).is_ok(), "{kind}");
            }
        })
        .expect("spawn thread");
    worker.join().expect("parsing at the depth limit");
}

#[test]
fn long_flat_lists_are_not_nesting() {
    let ors = vec!["@x = 1"; 1_000].join(" or ");
    assert!(matches!(parse(&ors), Ok(Expr::Or(operands)) if operands.len() == 1_000));
    let union = vec!["a"; 1_000].join(" | ");
    assert!(matches!(parse(&union), Ok(Expr::Union(members)) if members.len() == 1_000));
    let steps = vec!["a"; 1_000].join("/");
    assert!(matches!(parse(&steps), Ok(Expr::Path(path)) if path.steps.len() == 1_000));
    let args = format!("concat({})", vec!["'x'"; 1_000].join(", "));
    assert!(parse(&args).is_ok());
}

#[test]
fn custom_limits_are_respected() {
    let limits = XPathLimits {
        max_input_bytes: 16,
        max_depth: 2,
    };
    assert!(parse_with_limits("((1))", limits).is_ok());
    assert!(matches!(
        parse_with_limits("(((1)))", limits),
        Err(XPathError::DepthLimitExceeded { max: 2, .. })
    ));
    assert_eq!(
        parse_with_limits("a/b/c/d/e/f/g/h/i", limits),
        Err(XPathError::InputTooLong { len: 17, max: 16 })
    );
}

#[test]
fn unterminated_strings_are_rejected() {
    assert_eq!(
        parse("concat('abc, 1)"),
        Err(XPathError::UnterminatedString {
            span: Span::new(7, 15)
        })
    );
    assert_eq!(
        parse("\"abc"),
        Err(XPathError::UnterminatedString {
            span: Span::new(0, 4)
        })
    );
}

#[test]
fn unknown_axes_are_rejected() {
    assert_eq!(
        parse("foo::bar"),
        Err(XPathError::UnknownAxis {
            span: Span::new(0, 3),
            name: "foo".to_owned()
        })
    );
    assert_eq!(
        parse("a/sibling :: b"),
        Err(XPathError::UnknownAxis {
            span: Span::new(2, 9),
            name: "sibling".to_owned()
        })
    );
}

#[test]
fn trailing_tokens_are_rejected() {
    assert_eq!(
        parse("1 2"),
        Err(XPathError::TrailingTokens {
            span: Span::new(2, 3),
            found: "number 2".to_owned()
        })
    );
    assert_eq!(
        parse("a)"),
        Err(XPathError::TrailingTokens {
            span: Span::new(1, 2),
            found: "')'".to_owned()
        })
    );
    assert!(matches!(
        parse("$a $b"),
        Err(XPathError::TrailingTokens { .. })
    ));
}

#[test]
fn invalid_node_tests_are_rejected() {
    for source in [
        "child::5",
        "child::foo()",
        "child::$x",
        "@",
        "text(1)",
        "node('x')",
        "processing-instruction(1)",
        "processing-instruction('a' 'b')",
    ] {
        assert!(
            matches!(parse(source), Err(XPathError::InvalidNodeTest { .. })),
            "{source}: {:?}",
            parse(source)
        );
    }
}

#[test]
fn incomplete_expressions_say_what_was_expected() {
    let expected = |source: &str| match parse(source) {
        Err(XPathError::UnexpectedToken { expected, .. }) => expected,
        other => panic!("{source}: {other:?}"),
    };
    assert_eq!(expected(""), "an expression");
    assert_eq!(expected("1 +"), "an expression");
    assert_eq!(expected("(1"), "')'");
    assert_eq!(expected("a[1"), "']' to close the predicate");
    assert_eq!(expected("f(1,)"), "an expression");
    assert_eq!(expected("f(1 2)"), "',' or ')' after a function argument");
    assert_eq!(expected("a/"), "a location step after '/'");
    assert_eq!(expected("//"), "a location step after '//'");
    assert_eq!(expected("$"), "a variable name directly after '$'");
    assert!(expected(".[1]").starts_with("no predicate after '.' or '..'"));
}

#[test]
fn unexpected_characters_are_rejected() {
    for (source, found) in [("#", '#'), ("a ! b", '!'), ("a:", ':'), ("*:a", ':')] {
        assert!(
            matches!(parse(source), Err(XPathError::UnexpectedChar { found: f, .. }) if f == found),
            "{source}: {:?}",
            parse(source)
        );
    }
}

#[test]
fn error_messages_give_the_byte_offset() {
    let message = |source: &str| parse(source).unwrap_err().to_string();
    assert_eq!(
        message("(1"),
        "expected ')' at byte 2, found end of expression"
    );
    assert_eq!(
        message("1 2"),
        "unexpected number 2 at byte 2 after a complete expression"
    );
    assert_eq!(message("foo::bar"), "unknown axis 'foo' at byte 0");
    assert_eq!(
        message("child::5"),
        "invalid node test at byte 7: expected a name, '*' or a node type test such as text(), found number 5"
    );
    assert_eq!(
        message("'abc"),
        "string literal starting at byte 0 has no closing quote"
    );
    assert_eq!(message("a # b"), "unexpected character '#' at byte 2");
    assert_eq!(
        message(&"(".repeat(200)),
        "XPath expression nests more than 128 levels deep at byte 128"
    );
    // A huge token is shortened in the message.
    let long_name = "x".repeat(100);
    assert!(message(&format!("1 {long_name}")).contains(&format!("'{}...'", "x".repeat(40))));
}
