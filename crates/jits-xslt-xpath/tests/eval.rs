//! Evaluator tests: all 13 axes and the node tests on a document with
//! namespaces, attributes, comments, processing instructions and mixed text;
//! predicates, filters and unions; operators and comparisons with their edge
//! cases; variables and function calls; node-sets that mix documents; and the
//! evaluation limits.

use std::fs;
use std::path::Path;

use jits_xslt_tree::{
    DocId, Document, DocumentPool, DocumentStore, NodeId, NodeKind, NodeRef, XmlParser, XmlRsParser,
};
use jits_xslt_xpath::{
    evaluate, parse, Arity, CompiledExpr, Context, EvalLimits, ExpandedName, FunctionResolver,
    NamespaceResolver, Namespaces, NativeFunction, Value, Variables, XPathError, XPathFunction,
};

/// Written without line breaks between tags, so every text node below is one
/// that the assertions name.
const XML: &str = concat!(
    "<?pi-before data?>",
    "<!--before-->",
    "<r xmlns:m='urn:meta' id='r1' m:lang='en'>",
    "start",
    "<a n='1'>a1<b n='1.1'/><b n='1.2'>b-text</b></a>",
    "<a n='2'><!--inside--><?target data?><b n='2.1'/></a>",
    "<m:c n='3'><d/></m:c>",
    "<x xmlns='urn:default'><y>inner</y></x>",
    "end",
    "</r>",
    "<!--after-->",
);

// ----- test functions -------------------------------------------------------
//
// The real core library comes in Step 2.5. These few show how functions plug
// in, and give the tests `position()`, `last()` and friends.

static POSITION: NativeFunction = NativeFunction::new(Arity::exactly(0), |ctx, _| {
    Ok(Value::Number(ctx.position() as f64))
});
static LAST: NativeFunction = NativeFunction::new(Arity::exactly(0), |ctx, _| {
    Ok(Value::Number(ctx.size() as f64))
});
static COUNT: NativeFunction = NativeFunction::new(Arity::exactly(1), |_, args| match &args[0] {
    Value::NodeSet(nodes) => Ok(Value::Number(nodes.len() as f64)),
    other => Err(XPathError::TypeError {
        context: "the argument of count()".to_owned(),
        expected: "a node-set",
        found: other.type_name(),
    }),
});
static NOT: NativeFunction = NativeFunction::new(Arity::exactly(1), |_, args| {
    Ok(Value::Boolean(!args[0].to_boolean()))
});
static TRUE: NativeFunction =
    NativeFunction::new(Arity::exactly(0), |_, _| Ok(Value::Boolean(true)));
static STRING: NativeFunction = NativeFunction::new(Arity::between(0, 1), |ctx, args| {
    match args.first() {
        Some(value) => ctx.string(value),
        None => ctx.string_value(ctx.node()),
    }
    .map(Value::String)
});
/// `ext:echo(x)` returns its argument.
static ECHO: NativeFunction =
    NativeFunction::new(Arity::exactly(1), |_, mut args| Ok(args.remove(0)));
/// `ext:reverse(nodes)` returns the nodes in reverse document order, which
/// the evaluator must put back in order.
static REVERSE: NativeFunction =
    NativeFunction::new(Arity::exactly(1), |_, mut args| match args.remove(0) {
        Value::NodeSet(mut nodes) => {
            nodes.reverse();
            Ok(Value::NodeSet(nodes))
        }
        other => Ok(other),
    });
/// `ext:spin(n)` does `n` steps of pretend work.
static SPIN: NativeFunction = NativeFunction::new(Arity::exactly(1), |ctx, args| {
    let steps = args[0].to_number(ctx.document()) as u64;
    ctx.charge(steps)?;
    Ok(Value::Boolean(true))
});
/// `ext:evaluate(s)` parses the string `s` and evaluates it with the context
/// it was called with, so its steps and nesting count towards the caller's.
static EVALUATE: NativeFunction = NativeFunction::new(Arity::exactly(1), |ctx, args| {
    let source = ctx.string(&args[0])?;
    evaluate(&parse(&source)?, ctx)
});
/// `ext:concat(...)` takes at least two arguments.
static CONCAT: NativeFunction = NativeFunction::new(Arity::at_least(2), |ctx, args| {
    let mut out = String::new();
    for arg in &args {
        out.push_str(&ctx.string(arg)?);
    }
    Ok(Value::String(out))
});

struct TestFunctions;

impl FunctionResolver for TestFunctions {
    fn function(&self, name: ExpandedName<'_>) -> Option<&dyn XPathFunction> {
        let function: &'static NativeFunction = match (name.namespace, name.local) {
            (None, "position") => &POSITION,
            (None, "last") => &LAST,
            (None, "count") => &COUNT,
            (None, "not") => &NOT,
            (None, "true") => &TRUE,
            (None, "string") => &STRING,
            (Some("urn:ext"), "echo") => &ECHO,
            (Some("urn:ext"), "reverse") => &REVERSE,
            (Some("urn:ext"), "spin") => &SPIN,
            (Some("urn:ext"), "concat") => &CONCAT,
            (Some("urn:ext"), "evaluate") => &EVALUATE,
            _ => return None,
        };
        Some(function)
    }
}

// ----- fixture --------------------------------------------------------------

struct Fixture {
    doc: Document,
    namespaces: Namespaces,
    variables: Variables,
}

impl Fixture {
    fn new() -> Self {
        let doc = XmlRsParser::with_secure_defaults().parse(XML).unwrap();
        let mut namespaces = Namespaces::new();
        namespaces.insert("m", "urn:meta");
        namespaces.insert("meta", "urn:meta");
        namespaces.insert("d", "urn:default");
        namespaces.insert("ext", "urn:ext");
        namespaces.insert("v", "urn:vars");
        let mut fixture = Self {
            doc,
            namespaces,
            variables: Variables::new(),
        };
        let a1 = fixture.node("a#1");
        let a2 = fixture.node("a#2");
        let mut variables = Variables::new();
        variables.insert("two", Value::Number(2.0));
        variables.insert("num", Value::Number(7.5));
        variables.insert("str", Value::String("text".to_owned()));
        variables.insert("nodes", Value::node_set(vec![a2, a1]));
        // Deliberately out of order: the evaluator must sort it.
        variables.insert("unsorted", Value::NodeSet(vec![a2, a1, a2]));
        variables.insert_ns("urn:vars", "x", Value::String("in vars".to_owned()));
        fixture.variables = variables;
        fixture
    }

    fn ctx(&self) -> Context<'_> {
        Context::new(&self.doc)
            .with_namespaces(&self.namespaces)
            .with_variables(&self.variables)
            .with_functions(&TestFunctions)
    }

    /// The node with this label. See [`label`].
    fn node(&self, wanted: &str) -> NodeRef {
        self.doc
            .all_nodes()
            .find(|&id| label(&self.doc, id) == wanted)
            .map(NodeRef::primary)
            .unwrap_or_else(|| panic!("no node labelled {wanted}"))
    }

    /// The label of a node, which must be in the fixture's document.
    fn label(&self, node: NodeRef) -> String {
        assert_eq!(node.doc, DocId::PRIMARY, "{node:?}");
        label(&self.doc, node.node)
    }

    fn eval_at(&self, at: &str, expr: &str) -> Result<Value, XPathError> {
        let expr = parse(expr).unwrap_or_else(|e| panic!("{expr:?} does not parse: {e}"));
        evaluate(&expr, &self.ctx().with_node(self.node(at)))
    }

    /// Labels of the node-set `expr` selects from the node labelled `at`.
    fn nodes_at(&self, at: &str, expr: &str) -> Vec<String> {
        match self.eval_at(at, expr) {
            Ok(Value::NodeSet(nodes)) => nodes.iter().map(|&node| self.label(node)).collect(),
            other => panic!("{expr:?} gave {other:?}, not a node-set"),
        }
    }

    fn nodes(&self, expr: &str) -> Vec<String> {
        self.nodes_at("/", expr)
    }

    fn value(&self, expr: &str) -> Value {
        self.eval_at("/", expr)
            .unwrap_or_else(|e| panic!("{expr:?} failed: {e}"))
    }

    fn string(&self, expr: &str) -> String {
        self.value(expr).to_string(&self.doc)
    }

    fn is_true(&self, expr: &str) -> bool {
        match self.value(expr) {
            Value::Boolean(b) => b,
            other => panic!("{expr:?} gave {other:?}, not a boolean"),
        }
    }

    fn error(&self, expr: &str) -> XPathError {
        match self.eval_at("/", expr) {
            Err(e) => e,
            Ok(v) => panic!("{expr:?} gave {v:?}, not an error"),
        }
    }
}

/// A short, unique label: `/`, `r`, `a#1` (an element with its `n`
/// attribute), `@n=1`, `'text'`, `<!--comment-->`, `<?target?>`, `xmlns:m`.
fn label(doc: &Document, id: NodeId) -> String {
    match doc.kind(id) {
        NodeKind::Root => "/".to_owned(),
        NodeKind::Element => match doc.attribute_by_name(id, "n") {
            Some(n) => format!("{}#{}", doc.qualified_name(id), doc.value(n)),
            None => doc.qualified_name(id),
        },
        NodeKind::Attribute => format!("@{}={}", doc.qualified_name(id), doc.value(id)),
        NodeKind::Namespace => match doc.local_name(id) {
            "" => "xmlns".to_owned(),
            prefix => format!("xmlns:{prefix}"),
        },
        NodeKind::Text => format!("'{}'", doc.value(id)),
        NodeKind::Comment => format!("<!--{}-->", doc.value(id)),
        NodeKind::ProcessingInstruction => format!("<?{}?>", doc.local_name(id)),
    }
}

// ----- the 13 axes ----------------------------------------------------------

#[test]
fn every_axis_selects_what_section_2_2_says() {
    let f = Fixture::new();
    assert_eq!(f.nodes_at("b#1.2", "child::node()"), ["'b-text'"]);
    assert_eq!(
        f.nodes_at("a#1", "descendant::node()"),
        ["'a1'", "b#1.1", "b#1.2", "'b-text'"]
    );
    assert_eq!(
        f.nodes_at("a#1", "descendant-or-self::*"),
        ["a#1", "b#1.1", "b#1.2"]
    );
    assert_eq!(f.nodes_at("b#1.2", "parent::node()"), ["a#1"]);
    assert_eq!(f.nodes_at("b#1.2", "ancestor::node()"), ["/", "r", "a#1"]);
    assert_eq!(
        f.nodes_at("b#1.2", "ancestor-or-self::*"),
        ["r", "a#1", "b#1.2"]
    );
    assert_eq!(
        f.nodes_at("a#1", "following-sibling::node()"),
        ["a#2", "m:c#3", "x", "'end'"]
    );
    assert_eq!(
        f.nodes_at("a#2", "preceding-sibling::node()"),
        ["'start'", "a#1"]
    );
    // Not the descendant 'b-text'.
    assert_eq!(
        f.nodes_at("b#1.2", "following::node()"),
        [
            "a#2",
            "<!--inside-->",
            "<?target?>",
            "b#2.1",
            "m:c#3",
            "d",
            "x",
            "y",
            "'inner'",
            "'end'",
            "<!--after-->"
        ]
    );
    // Not the ancestors a#2, r and the root.
    assert_eq!(
        f.nodes_at("b#2.1", "preceding::node()"),
        [
            "<?pi-before?>",
            "<!--before-->",
            "'start'",
            "a#1",
            "'a1'",
            "b#1.1",
            "b#1.2",
            "'b-text'",
            "<!--inside-->",
            "<?target?>"
        ]
    );
    assert_eq!(f.nodes_at("r", "attribute::*"), ["@id=r1", "@m:lang=en"]);
    assert_eq!(f.nodes_at("r", "namespace::*"), ["xmlns:xml", "xmlns:m"]);
    assert_eq!(
        f.nodes_at("y", "namespace::*"),
        ["xmlns:xml", "xmlns:m", "xmlns"]
    );
    assert_eq!(f.nodes_at("b#1.2", "self::node()"), ["b#1.2"]);
}

#[test]
fn attributes_and_namespaces_appear_only_on_their_own_axes() {
    let f = Fixture::new();
    assert!(f
        .nodes("//node()")
        .iter()
        .all(|n| !n.starts_with('@') && !n.starts_with("xmlns")));
    assert_eq!(f.nodes_at("@n=1", "parent::*"), ["a#1"]);
    assert_eq!(f.nodes_at("@n=1", "child::node()"), Vec::<String>::new());
    assert_eq!(
        f.nodes_at("@n=1", "following-sibling::node()"),
        Vec::<String>::new()
    );
    // An attribute comes before its element's children in document order
    // and they are not its descendants, so they are on its following axis.
    assert_eq!(
        f.nodes_at("@n=1", "following::*"),
        ["b#1.1", "b#1.2", "a#2", "b#2.1", "m:c#3", "d", "x", "y"]
    );
    // Its preceding axis is its element's.
    assert_eq!(
        f.nodes_at("@n=2", "preceding::*"),
        ["a#1", "b#1.1", "b#1.2"]
    );
}

#[test]
fn every_axis_from_the_root() {
    let f = Fixture::new();
    for (axis, expected) in [
        ("ancestor", 0),
        ("ancestor-or-self", 1),
        ("attribute", 0),
        ("child", 4),
        ("descendant", 20),
        ("descendant-or-self", 21),
        ("following", 0),
        ("following-sibling", 0),
        ("namespace", 0),
        ("parent", 0),
        ("preceding", 0),
        ("preceding-sibling", 0),
        ("self", 1),
    ] {
        let found = f.nodes(&format!("{axis}::node()")).len();
        assert_eq!(found, expected, "{axis}::node() from the root");
    }
}

// ----- node tests -----------------------------------------------------------

#[test]
fn star_and_names_select_the_principal_node_kind() {
    let f = Fixture::new();
    assert_eq!(f.nodes_at("r", "*"), ["a#1", "a#2", "m:c#3", "x"]);
    assert_eq!(f.nodes_at("r", "@*"), ["@id=r1", "@m:lang=en"]);
    assert_eq!(f.nodes_at("r", "namespace::m"), ["xmlns:m"]);
    assert_eq!(f.nodes_at("r", "text()"), ["'start'", "'end'"]);
    assert_eq!(
        f.nodes("//comment()"),
        ["<!--before-->", "<!--inside-->", "<!--after-->"]
    );
    assert_eq!(
        f.nodes("//processing-instruction()"),
        ["<?pi-before?>", "<?target?>"]
    );
    assert_eq!(
        f.nodes("//processing-instruction('target')"),
        ["<?target?>"]
    );
    assert_eq!(
        f.nodes("//processing-instruction('nope')"),
        Vec::<String>::new()
    );
    assert_eq!(f.nodes("//nonexistent"), Vec::<String>::new());
}

#[test]
fn prefixes_match_by_namespace_uri_and_unprefixed_names_have_none() {
    let f = Fixture::new();
    // Any prefix bound to the same URI works.
    assert_eq!(f.nodes("//m:c"), ["m:c#3"]);
    assert_eq!(f.nodes("//meta:c"), ["m:c#3"]);
    assert_eq!(f.nodes("//m:*"), ["m:c#3"]);
    assert_eq!(f.nodes("/r/@m:lang"), ["@m:lang=en"]);
    assert_eq!(f.nodes("/r/@m:*"), ["@m:lang=en"]);
    // An unprefixed name is in no namespace.
    assert_eq!(f.nodes("//c"), Vec::<String>::new());
    assert_eq!(f.nodes("/r/@lang"), Vec::<String>::new());
    // XPath 1.0 never applies the default namespace to unprefixed names, so
    // `y`, which is in urn:default, needs a prefix.
    assert_eq!(f.nodes("//y"), Vec::<String>::new());
    assert_eq!(f.nodes("//d:x/d:y"), ["y"]);
}

#[test]
fn undeclared_prefixes_are_errors() {
    let f = Fixture::new();
    let undeclared = XPathError::UndeclaredNamespacePrefix {
        prefix: "zz".to_owned(),
    };
    assert_eq!(f.error("//zz:y"), undeclared);
    assert_eq!(f.error("//zz:*"), undeclared);
    assert_eq!(f.error("$zz:v"), undeclared);
    assert_eq!(f.error("zz:f()"), undeclared);
    // Even when the step is never reached.
    assert_eq!(f.error("/nothing/zz:y"), undeclared);
    assert_eq!(
        undeclared.to_string(),
        "namespace prefix 'zz' is not declared"
    );
    // The xml prefix is always bound.
    assert_eq!(f.nodes("//@xml:lang"), Vec::<String>::new());
}

// ----- location paths and predicates ----------------------------------------

#[test]
fn location_paths_merge_into_document_order() {
    let f = Fixture::new();
    assert_eq!(f.nodes("/"), ["/"]);
    assert_eq!(f.nodes("/r/a"), ["a#1", "a#2"]);
    assert_eq!(f.nodes_at("r", "a/b"), ["b#1.1", "b#1.2", "b#2.1"]);
    assert_eq!(f.nodes_at("b#2.1", "/r/a/@n"), ["@n=1", "@n=2"]);
    assert_eq!(f.nodes("//b/.."), ["a#1", "a#2"]);
    assert_eq!(f.nodes("//b/ancestor::*"), ["r", "a#1", "a#2"]);
    assert_eq!(f.nodes("//b/following-sibling::*"), ["b#1.2"]);
}

#[test]
fn predicates_count_per_context_node_and_in_axis_order() {
    let f = Fixture::new();
    // `//b[1]` is the first b child of each parent; `(//b)[1]` the first b.
    assert_eq!(f.nodes("//b[1]"), ["b#1.1", "b#2.1"]);
    assert_eq!(f.nodes("(//b)[1]"), ["b#1.1"]);
    // On a reverse axis, 1 is the nearest node...
    assert_eq!(f.nodes_at("b#2.1", "preceding::*[1]"), ["b#1.2"]);
    assert_eq!(f.nodes_at("b#2.1", "ancestor::*[1]"), ["a#2"]);
    assert_eq!(
        f.nodes_at("b#2.1", "preceding-sibling::node()[1]"),
        ["<?target?>"]
    );
    assert_eq!(f.nodes_at("b#2.1", "ancestor-or-self::*[last()]"), ["r"]);
    // ...but a parenthesized filter counts in document order.
    assert_eq!(f.nodes_at("b#2.1", "(preceding::*)[1]"), ["a#1"]);
    assert_eq!(f.nodes_at("b#2.1", "(ancestor::*)[1]"), ["r"]);
    assert_eq!(
        f.nodes_at("b#2.1", "(preceding-sibling::node())[1]"),
        ["<!--inside-->"]
    );
    // Each predicate renumbers what the one before it kept.
    assert_eq!(f.nodes("(//b)[position() > 1][1]"), ["b#1.2"]);
    assert_eq!(f.nodes("//b[position() = last()]"), ["b#1.2", "b#2.1"]);
}

#[test]
fn a_number_predicate_compares_with_the_position_and_anything_else_is_a_boolean() {
    let f = Fixture::new();
    assert_eq!(f.nodes("/r/a[2]"), ["a#2"]);
    assert_eq!(f.nodes("/r/a[1 + 1]"), ["a#2"]);
    assert_eq!(f.nodes("/r/a[$two]"), ["a#2"]);
    assert_eq!(f.nodes("/r/a[@n = 2]"), ["a#2"]);
    for nothing in ["0", "-1", "1.5", "3", "0 div 0", "1 div 0"] {
        assert_eq!(
            f.nodes(&format!("/r/a[{nothing}]")),
            Vec::<String>::new(),
            "[{nothing}]"
        );
    }
    // Booleans, strings and node-sets are true or false for every node.
    assert_eq!(f.nodes("/r/a[2 = 2]"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("/r/a['0']"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("/r/a[string(2)]"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("/r/a['']"), Vec::<String>::new());
    assert_eq!(f.nodes("/r/a[b]"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("/r/a[text()]"), ["a#1"]);
}

// ----- filters and unions ---------------------------------------------------

#[test]
fn filter_expressions_apply_predicates_then_the_rest_of_the_path() {
    let f = Fixture::new();
    assert_eq!(f.nodes("$nodes"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("$nodes[2]"), ["a#2"]);
    assert_eq!(f.nodes("$nodes[last()]/b"), ["b#2.1"]);
    assert_eq!(f.nodes("$nodes/b"), ["b#1.1", "b#1.2", "b#2.1"]);
    assert_eq!(f.nodes("$nodes//text()"), ["'a1'", "'b-text'"]);
    assert_eq!(f.nodes("($nodes | /r/m:c)[last()]"), ["m:c#3"]);
    // A node-set from a variable or a function is put in document order.
    assert_eq!(f.nodes("$unsorted"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("$unsorted[1]"), ["a#1"]);
    assert_eq!(f.nodes("ext:reverse(//b)[1]"), ["b#1.1"]);
}

#[test]
fn filters_and_unions_need_node_sets() {
    let f = Fixture::new();
    let type_error = |context: &str, found: &'static str| XPathError::TypeError {
        context: context.to_owned(),
        expected: "a node-set",
        found,
    };
    assert_eq!(
        f.error("$num[1]"),
        type_error("the expression before '['", "a number")
    );
    assert_eq!(
        f.error("(1)[1]"),
        type_error("the expression before '['", "a number")
    );
    assert_eq!(
        f.error("$str/b"),
        type_error("the expression before '/'", "a string")
    );
    assert_eq!(
        f.error("/r/a | 'x'"),
        type_error("each operand of '|'", "a string")
    );
    assert_eq!(
        f.error("(1 = 1) | /r"),
        type_error("each operand of '|'", "a boolean")
    );
    assert_eq!(
        f.error("$str/b").to_string(),
        "the expression before '/' must be a node-set, found a string"
    );
}

#[test]
fn unions_merge_and_remove_duplicates() {
    let f = Fixture::new();
    assert_eq!(
        f.nodes("//b | /r/a"),
        ["a#1", "b#1.1", "b#1.2", "a#2", "b#2.1"]
    );
    assert_eq!(f.nodes("//a | //a | $nodes"), ["a#1", "a#2"]);
    assert_eq!(f.nodes("/r/@id | /r | /"), ["/", "r", "@id=r1"]);
}

// ----- operators ------------------------------------------------------------

#[test]
fn or_and_and_stop_at_the_first_deciding_operand() {
    let f = Fixture::new();
    assert!(f.is_true("1 = 1 or $missing"));
    assert!(!f.is_true("1 = 2 and $missing"));
    assert_eq!(
        f.error("1 = 2 or $missing"),
        XPathError::UndefinedVariable {
            name: "missing".to_owned()
        }
    );
    assert!(f.is_true("0 or '' or /r"));
    assert!(!f.is_true("1 and 'x' and //nothing"));
}

#[test]
fn arithmetic_follows_ieee_754() {
    let f = Fixture::new();
    for (expr, expected) in [
        ("1 div 0", "Infinity"),
        ("-1 div 0", "-Infinity"),
        ("1 div -0", "-Infinity"),
        ("0 div 0", "NaN"),
        ("-0", "0"),
        ("5 mod 2", "1"),
        ("5 mod -2", "1"),
        ("-5 mod 2", "-1"),
        ("-5 mod -2", "-1"),
        ("5.5 mod 2", "1.5"),
        ("5 mod 0", "NaN"),
        ("1 - -2", "3"),
        ("--1", "1"),
        ("0.1 + 0.2", "0.30000000000000004"),
        ("'3' * '4'", "12"),
        ("'abc' + 1", "NaN"),
        ("(1 = 1) + 1", "2"),
        ("/r/a/@n + 1", "2"),
        ("//nothing + 1", "NaN"),
        ("7 div 2", "3.5"),
    ] {
        assert_eq!(f.string(expr), expected, "{expr}");
    }
}

#[test]
fn node_set_comparisons_are_existential() {
    let f = Fixture::new();
    // The b/@n values are 1.1, 1.2 and 2.1.
    assert!(f.is_true("//b/@n = '1.2'"));
    assert!(f.is_true("//b/@n != '1.2'"));
    assert!(!f.is_true("not(//b/@n = '1.2')"));
    assert!(f.is_true("//b/@n = 2.1"));
    assert!(f.is_true("//b/@n > 2"));
    assert!(!f.is_true("//b/@n > 3"));
    assert!(f.is_true("//b/@n < 1.15"));
    // With the node-set on the right.
    assert!(f.is_true("2 < //b/@n"));
    assert!(!f.is_true("3 < //b/@n"));
    assert!(f.is_true("1.15 > //b/@n"));
    assert!(f.is_true("'1.2' = //b/@n"));
}

#[test]
fn comparing_two_node_sets_looks_for_one_matching_pair() {
    let f = Fixture::new();
    // a/@n: 1 and 2. b/@n: 1.1, 1.2 and 2.1.
    assert!(!f.is_true("//a/@n = //b/@n"));
    assert!(f.is_true("//b/@n = //b/@n"));
    assert!(f.is_true("//a/@n != //a/@n"));
    assert!(!f.is_true("/r/@id != /r/@id"));
    assert!(f.is_true("//a/@n < //b/@n"));
    assert!(f.is_true("//b/@n < //a/@n"));
    assert!(f.is_true("//b/@n > //a/@n"));
    assert!(f.is_true("//a/@n >= //b/@n"));
    assert!(!f.is_true("//a/@n > //m:c/@n"));
    // Strings that are not numbers never compare with < and friends.
    assert!(!f.is_true("//text() < //text()"));
    assert!(!f.is_true("//text() >= //text()"));
}

#[test]
fn empty_node_sets_and_the_boolean_special_case() {
    let f = Fixture::new();
    assert!(!f.is_true("//nothing = ''"));
    assert!(!f.is_true("//nothing != ''"));
    assert!(!f.is_true("//nothing = //nothing"));
    assert!(!f.is_true("//nothing != /r"));
    // A node-set compared with a boolean becomes a boolean first.
    assert!(f.is_true("//nothing = (1 = 2)"));
    assert!(f.is_true("//nothing != true()"));
    assert!(f.is_true("//b = true()"));
    assert!(f.is_true("true() > //nothing"));
}

#[test]
fn other_comparisons_follow_the_section_3_4_conversion_order() {
    let f = Fixture::new();
    // = and != use booleans if either side is one, then numbers, then strings.
    assert!(f.is_true("1 = true()"));
    assert!(f.is_true("'false' = true()"));
    assert!(f.is_true("0 = (1 = 2)"));
    assert!(f.is_true("'1.0' = 1"));
    assert!(!f.is_true("'1.0' = '1'"));
    assert!(f.is_true("-0 = 0"));
    // <, <=, > and >= always compare numbers.
    assert!(!f.is_true("'10' < '9'"));
    assert!(f.is_true("'10' > '9'"));
    assert!(!f.is_true("'a' < 'b'"));
    assert!(f.is_true("true() > 0"));
    // NaN is unequal to everything, itself included.
    assert!(!f.is_true("0 div 0 = 0 div 0"));
    assert!(f.is_true("0 div 0 != 0 div 0"));
    assert!(!f.is_true("0 div 0 < 1"));
    assert!(f.is_true("1 div 0 > 99999999"));
}

// ----- variables and functions ----------------------------------------------

#[test]
fn variables_resolve_by_expanded_name() {
    let f = Fixture::new();
    assert_eq!(f.value("$two"), Value::Number(2.0));
    assert_eq!(f.string("$v:x"), "in vars");
    assert_eq!(
        f.error("$missing"),
        XPathError::UndefinedVariable {
            name: "missing".to_owned()
        }
    );
    assert_eq!(
        f.error("$m:x"),
        XPathError::UndefinedVariable {
            name: "m:x".to_owned()
        }
    );
    assert_eq!(
        f.error("$missing").to_string(),
        "variable $missing is not defined"
    );
}

#[test]
fn functions_are_dispatched_through_the_resolver() {
    let f = Fixture::new();
    assert_eq!(f.value("count(//b)"), Value::Number(3.0));
    assert_eq!(f.string("ext:echo('hi')"), "hi");
    assert_eq!(f.string("ext:concat('a', 1, //b/@n)"), "a11.1");
    // Functions see the context node.
    assert_eq!(
        f.eval_at("a#2", "string(b/@n)"),
        Ok(Value::String("2.1".to_owned()))
    );
    assert_eq!(
        f.eval_at("b#1.2", "string()"),
        Ok(Value::String("b-text".to_owned()))
    );
}

#[test]
fn unknown_functions_and_wrong_argument_counts_are_errors() {
    let f = Fixture::new();
    assert_eq!(
        f.error("nope()"),
        XPathError::UnknownFunction {
            name: "nope".to_owned()
        }
    );
    assert_eq!(
        f.error("ext:nope(1)"),
        XPathError::UnknownFunction {
            name: "ext:nope".to_owned()
        }
    );
    // The argument count is checked before the arguments are evaluated.
    assert_eq!(
        f.error("last($missing)"),
        XPathError::InvalidArity {
            name: "last".to_owned(),
            min: 0,
            max: Some(0),
            found: 1
        }
    );
    for (expr, message) in [
        ("last(1)", "function last() takes no arguments, found 1"),
        ("count()", "function count() takes 1 argument, found 0"),
        (
            "string(1, 2)",
            "function string() takes at most 1 argument, found 2",
        ),
        (
            "ext:concat('a')",
            "function ext:concat() takes at least 2 arguments, found 1",
        ),
        ("nope()", "unknown function nope()"),
    ] {
        assert_eq!(f.error(expr).to_string(), message, "{expr}");
    }
    assert_eq!(
        f.error("count(1)"),
        XPathError::TypeError {
            context: "the argument of count()".to_owned(),
            expected: "a node-set",
            found: "a number"
        }
    );
}

#[test]
fn compiled_expressions_evaluate_too() {
    let f = Fixture::new();
    let compiled = CompiledExpr::compile("count(/r/a)").unwrap();
    assert_eq!(compiled.evaluate(&f.ctx()), Ok(Value::Number(2.0)));
}

// ----- several documents ----------------------------------------------------

/// Two documents for the multi-document tests. They intern their names in
/// different orders, so a name test prepared for one would not work in the
/// other.
const LIBRARY: &str = concat!(
    "<lib>",
    "<book n='1' id='b1' price='10'><title>Alpha</title></book>",
    "<book n='2' id='b2' price='30'><title>Beta</title></book>",
    "</lib>",
);
const SHOP: &str = concat!(
    "<shop>",
    "<title>Shop</title>",
    "<item n='1' ref='b2' price='20'/>",
    "<item n='2' ref='b9' price='40'/>",
    "</shop>",
);

/// The library and the shop in one pool, with variables that hold nodes of
/// both: `$books` (library), `$shop` and `$items` (shop).
struct TwoDocuments {
    pool: DocumentPool,
    library: DocId,
    shop: DocId,
    variables: Variables,
}

impl TwoDocuments {
    fn new() -> Self {
        let parser = XmlRsParser::with_secure_defaults();
        let mut pool = DocumentPool::new();
        let library = pool.add(parser.parse(LIBRARY).unwrap());
        let shop = pool.add(parser.parse(SHOP).unwrap());
        let mut two = Self {
            pool,
            library,
            shop,
            variables: Variables::new(),
        };
        let mut variables = Variables::new();
        variables.insert("books", Value::node_set(two.elements(library, "book")));
        variables.insert("shop", Value::node_set(two.elements(shop, "shop")));
        variables.insert("items", Value::node_set(two.elements(shop, "item")));
        two.variables = variables;
        two
    }

    /// The elements called `name` in the document `doc`.
    fn elements(&self, doc: DocId, name: &str) -> Vec<NodeRef> {
        let document = self.pool.document(doc).unwrap();
        document
            .all_nodes()
            .filter(|&id| document.kind(id) == NodeKind::Element && document.local_name(id) == name)
            .map(|id| NodeRef::new(doc, id))
            .collect()
    }

    fn value_at(&self, at: NodeRef, expr: &str) -> Value {
        let ctx = Context::with_documents(&self.pool, at)
            .with_variables(&self.variables)
            .with_functions(&TestFunctions);
        evaluate(&parse(expr).unwrap(), &ctx).unwrap_or_else(|e| panic!("{expr:?} failed: {e}"))
    }

    /// Labels of the node-set `expr` selects from `at`, each with its
    /// document's name: `library:book#1`, `shop:/`.
    fn nodes_at(&self, at: NodeRef, expr: &str) -> Vec<String> {
        match self.value_at(at, expr) {
            Value::NodeSet(nodes) => nodes.iter().map(|&node| self.label(node)).collect(),
            other => panic!("{expr:?} gave {other:?}, not a node-set"),
        }
    }

    fn label(&self, node: NodeRef) -> String {
        let name = if node.doc == self.library {
            "library"
        } else {
            "shop"
        };
        let doc = self.pool.document(node.doc).unwrap();
        format!("{name}:{}", label(doc, node.node))
    }

    fn is_true(&self, expr: &str) -> bool {
        match self.value_at(NodeRef::new(self.library, NodeId::ROOT), expr) {
            Value::Boolean(b) => b,
            other => panic!("{expr:?} gave {other:?}, not a boolean"),
        }
    }
}

#[test]
fn nodes_of_two_documents_merge_by_document_then_in_document_order() {
    let two = TwoDocuments::new();
    let at = NodeRef::new(two.library, NodeId::ROOT);
    // The library was added to the pool first, so its nodes come first,
    // whatever the order of the operands.
    let all = [
        "library:book#1",
        "library:book#2",
        "shop:item#1",
        "shop:item#2",
    ];
    assert_eq!(two.nodes_at(at, "$items | $books"), all);
    assert_eq!(two.nodes_at(at, "$books | $items | $books"), all);
    assert_eq!(
        two.value_at(at, "count($items | $books)"),
        Value::Number(4.0)
    );
    // Positions count in that order too.
    assert_eq!(two.nodes_at(at, "($items | $books)[1]"), ["library:book#1"]);
    assert_eq!(
        two.nodes_at(at, "($items | $books)[last()]"),
        ["shop:item#2"]
    );
    // Each step walks the document of the node it starts from, with the name
    // test prepared for that document's names.
    let library = two.pool.document(two.library).unwrap();
    let shop = two.pool.document(two.shop).unwrap();
    assert_ne!(
        library.interner().get("title"),
        shop.interner().get("title")
    );
    assert_eq!(
        two.nodes_at(at, "($shop | $books)/title/text()"),
        ["library:'Alpha'", "library:'Beta'", "shop:'Shop'"]
    );
    // `//` from nodes of both documents: the shop element is not inside a
    // book's subtree, although its NodeId is smaller than the books' ones.
    assert_eq!(
        two.nodes_at(at, "($shop | $books)//text()"),
        ["library:'Alpha'", "library:'Beta'", "shop:'Shop'"]
    );
    // A node-set converts through its first node, read from that node's own
    // document.
    let mixed = two.value_at(at, "$items | $books");
    assert_eq!(mixed.to_string(&two.pool), "Alpha");
    assert_eq!(
        two.value_at(at, "string($items | $shop)"),
        Value::String("Shop".to_owned())
    );
}

#[test]
fn an_absolute_path_starts_at_the_root_of_the_context_nodes_document() {
    let two = TwoDocuments::new();
    let item = two.elements(two.shop, "item")[0];
    assert_eq!(two.nodes_at(item, "/"), ["shop:/"]);
    assert_eq!(two.nodes_at(item, "/*"), ["shop:shop"]);
    assert_eq!(two.nodes_at(item, "//title/text()"), ["shop:'Shop'"]);
    assert!(two.nodes_at(item, "/lib").is_empty());
    // From a book, the same paths stay in the library.
    let book = two.elements(two.library, "book")[1];
    assert_eq!(two.nodes_at(book, "/"), ["library:/"]);
    assert_eq!(
        two.nodes_at(book, "//title/text()"),
        ["library:'Alpha'", "library:'Beta'"]
    );
    // In a predicate, `/` is the root of the node being tested.
    assert_eq!(
        two.nodes_at(item, "$books[/lib]"),
        ["library:book#1", "library:book#2"]
    );
    assert!(two.nodes_at(item, "$books[/shop]").is_empty());
    assert_eq!(
        two.nodes_at(book, "($items | $books)[/shop]"),
        ["shop:item#1", "shop:item#2"]
    );
    // `Context::document` is the context node's document.
    let ctx = Context::with_documents(&two.pool, item);
    assert!(std::ptr::eq(
        ctx.document(),
        two.pool.document(two.shop).unwrap()
    ));
    assert!(ctx.document_of(DocId(2)).is_none());
}

#[test]
fn comparisons_between_documents_follow_section_3_4() {
    let two = TwoDocuments::new();
    // `=` and `!=` look for one pair of nodes, one from each document.
    assert!(two.is_true("$books/@id = $items/@ref"));
    assert!(two.is_true("$items[1]/@ref = $books[2]/@id"));
    assert!(two.is_true("$books/@id != $items/@ref"));
    assert!(!two.is_true("$books/@price = $items/@price"));
    assert!(two.is_true("$books/@price != $items/@price"));
    assert!(!two.is_true("$books/title = $shop/title"));
    // `<` and the others compare the numbers on both sides: prices 10 and
    // 30 in the library, 20 and 40 in the shop.
    assert!(two.is_true("$books/@price < $items/@price"));
    assert!(two.is_true("$items/@price < $books/@price"));
    assert!(!two.is_true("$items/@price[. = 40] < $books/@price"));
    assert!(two.is_true("$books/@price >= $items/@price[. = 20]"));
    assert!(!two.is_true("$books/@price >= $items/@price[. = 40]"));
}

// ----- limits ---------------------------------------------------------------

fn with_limits(
    f: &Fixture,
    expr: &str,
    max_steps: u64,
    max_node_set_size: usize,
) -> Result<Value, XPathError> {
    let ctx = f.ctx().with_limits(EvalLimits {
        max_steps,
        max_node_set_size,
        ..EvalLimits::secure_defaults()
    });
    evaluate(&parse(expr).unwrap(), &ctx)
}

#[test]
fn steps_count_expression_nodes_and_visited_nodes() {
    let f = Fixture::new();
    let too_many_steps = |max| XPathError::EvalLimitExceeded { what: "steps", max };
    // `1` is one expression node.
    assert_eq!(with_limits(&f, "1", 1, 10), Ok(Value::Number(1.0)));
    assert_eq!(with_limits(&f, "1", 0, 10), Err(too_many_steps(0)));
    // `/r` is one expression node plus the root's four children.
    assert!(with_limits(&f, "/r", 5, 10).is_ok());
    assert_eq!(with_limits(&f, "/r", 4, 10), Err(too_many_steps(4)));
    // Functions can count their own work.
    assert!(with_limits(&f, "ext:spin(90)", 100, 10).is_ok());
    assert_eq!(
        with_limits(&f, "ext:spin(1000)", 100, 10),
        Err(too_many_steps(100))
    );
    assert_eq!(
        too_many_steps(100).to_string(),
        "XPath evaluation exceeded the limit of 100 steps"
    );
}

#[test]
fn node_sets_are_limited_after_duplicates_are_removed() {
    let f = Fixture::new();
    let too_big = |max| XPathError::EvalLimitExceeded {
        what: "nodes in one node-set",
        max,
    };
    assert_eq!(with_limits(&f, "//node()", 1_000, 3), Err(too_big(3)));
    assert_eq!(with_limits(&f, "//b", 1_000, 2), Err(too_big(2)));
    // Three distinct nodes, however often they are repeated.
    assert!(with_limits(&f, "/r/a/b | /r/a/b | /r/a/b | /r/a/b", 1_000, 3).is_ok());
    // The three b elements have six ancestors between them, but only three
    // different ones.
    assert!(with_limits(&f, "/r/a/b/ancestor::*", 1_000, 3).is_ok());
}

#[test]
fn a_runaway_expression_stops_at_the_step_limit() {
    // 2,000 elements: four nested `//*` would visit 2,000^4 nodes.
    let xml = format!("<r>{}</r>", "<e/>".repeat(2_000));
    let doc = XmlRsParser::with_secure_defaults().parse(&xml).unwrap();
    let ctx = Context::new(&doc).with_limits(EvalLimits {
        max_steps: 1_000_000,
        max_node_set_size: 10_000_000,
        ..EvalLimits::secure_defaults()
    });
    let expr = parse("//*[//*[//*[//*]]]").unwrap();
    assert_eq!(
        evaluate(&expr, &ctx),
        Err(XPathError::EvalLimitExceeded {
            what: "steps",
            max: 1_000_000
        })
    );
}

#[test]
fn nested_descendant_steps_stay_linear() {
    // 200 nested elements: `//*//*` without the skip would visit about
    // 200 * 200 / 2 nodes in its second step.
    let xml = format!("{}{}", "<e>".repeat(200), "</e>".repeat(200));
    let doc = XmlRsParser::with_secure_defaults().parse(&xml).unwrap();
    let ctx = Context::new(&doc).with_limits(EvalLimits {
        max_steps: 2_000,
        max_node_set_size: 10_000,
        ..EvalLimits::secure_defaults()
    });
    let Ok(Value::NodeSet(nodes)) = evaluate(&parse("//*//*").unwrap(), &ctx) else {
        panic!("//*//* failed");
    };
    assert_eq!(nodes.len(), 199);
}

/// Expressions nested `n` levels deep as the parser counts them, one for each
/// kind of nesting and two for the combinations that take the most stack per
/// level, with what they give at the `r` of `<r><b/></r>` when `$v` is `r`.
fn nested(n: usize) -> [(&'static str, String, Result<Value, XPathError>); 8] {
    let r = Ok(Value::NodeSet(vec![NodeRef::primary(NodeId(1))]));
    [
        (
            "predicates",
            format!("{}1{}", "self::node()[".repeat(n), "]".repeat(n)),
            r.clone(),
        ),
        (
            "filter predicates",
            format!("{}1{}", "(.)[".repeat(n), "]".repeat(n)),
            r.clone(),
        ),
        (
            "filtered parentheses",
            format!("{}.{}", "(".repeat(n), ")[1]".repeat(n)),
            r.clone(),
        ),
        (
            "function arguments",
            format!("{}1{}", "ext:echo(".repeat(n), ")".repeat(n)),
            Ok(Value::Number(1.0)),
        ),
        (
            "unary minus",
            format!("{}1", "-".repeat(n)),
            Ok(Value::Number(1.0)),
        ),
        (
            "operator chain",
            format!("1{}", "+1".repeat(n)),
            Ok(Value::Number(n as f64 + 1.0)),
        ),
        (
            // `/y` needs a node-set and gets the number 1, but only after
            // the innermost argument has been evaluated.
            "or, and, union, function argument and filter",
            format!(
                "{}1{}",
                "a or b and c | ext:echo(".repeat(n),
                ")/y".repeat(n)
            ),
            Err(XPathError::TypeError {
                context: "the expression before '/'".to_owned(),
                expected: "a node-set",
                found: "a number",
            }),
        ),
        (
            "or, and, union, filter and step predicate",
            format!(
                "{}1{}",
                "a or b and c | $v/self::node()[".repeat(n),
                "]".repeat(n)
            ),
            Ok(Value::Boolean(true)),
        ),
    ]
}

#[test]
fn the_deepest_parsed_expressions_evaluate_in_a_small_stack() {
    // 1 MiB, as in the parser's test. Running out of stack would abort the
    // test process.
    let worker = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            let doc = XmlRsParser::with_secure_defaults()
                .parse("<r><b/></r>")
                .unwrap();
            let r = NodeRef::primary(doc.document_element().unwrap());
            let mut variables = Variables::new();
            variables.insert("v", Value::NodeSet(vec![r]));
            let mut namespaces = Namespaces::new();
            namespaces.insert("ext", "urn:ext");
            let ctx = Context::new(&doc)
                .with_node(r)
                .with_namespaces(&namespaces)
                .with_variables(&variables)
                .with_functions(&TestFunctions);
            let max = jits_xslt_xpath::XPathLimits::secure_defaults().max_depth;
            for (kind, source, expected) in nested(max) {
                let expr = parse(&source).unwrap_or_else(|e| panic!("{kind}: {e}"));
                assert_eq!(evaluate(&expr, &ctx), expected, "{kind}");
            }
        })
        .expect("spawn thread");
    worker
        .join()
        .expect("evaluating at the parser's depth limit");
}

#[test]
fn nesting_deeper_than_max_depth_is_an_error() {
    let f = Fixture::new();
    let with_depth = |max_depth, expr: &str| {
        let ctx = f.ctx().with_limits(EvalLimits {
            max_depth,
            ..EvalLimits::secure_defaults()
        });
        evaluate(&parse(expr).unwrap(), &ctx)
    };
    let too_deep = |max| {
        Err(XPathError::EvalLimitExceeded {
            what: "levels of nesting",
            max,
        })
    };
    // `--1` is three expression nodes, each inside the one before.
    assert_eq!(with_depth(3, "--1"), Ok(Value::Number(1.0)));
    assert_eq!(with_depth(2, "--1"), too_deep(2));
    // A predicate is a level of its own: the path, the predicate, `=`, then
    // the numbers.
    assert!(with_depth(4, "self::node()[1 = 1]").is_ok());
    assert_eq!(with_depth(3, "self::node()[1 = 1]"), too_deep(3));
    // What a function evaluates nests inside the call: the call, then `-`
    // and `1` inside it. (The string argument is evaluated and done before
    // the function runs.)
    assert_eq!(with_depth(3, "ext:evaluate('-1')"), Ok(Value::Number(-1.0)));
    assert_eq!(with_depth(3, "ext:evaluate('--1')"), too_deep(3));
    assert_eq!(
        XPathError::EvalLimitExceeded {
            what: "levels of nesting",
            max: 3
        }
        .to_string(),
        "XPath evaluation exceeded the limit of 3 levels of nesting"
    );
}

#[test]
fn trees_built_without_the_parser_are_held_to_max_depth() {
    // The parser would refuse anything this deep; the evaluator must stop
    // it too instead of overflowing the stack.
    let negated = |levels: usize| {
        let mut expr = jits_xslt_xpath::ast::Expr::Number(1.0);
        for _ in 0..levels {
            expr = jits_xslt_xpath::ast::Expr::Negate(Box::new(expr));
        }
        expr
    };
    let doc = Document::default();
    let ctx = Context::new(&doc);
    let max = EvalLimits::secure_defaults().max_depth;
    // `max - 1` minus signs and the number make `max` levels.
    assert_eq!(evaluate(&negated(max - 1), &ctx), Ok(Value::Number(-1.0)));
    assert_eq!(
        evaluate(&negated(max), &ctx),
        Err(XPathError::EvalLimitExceeded {
            what: "levels of nesting",
            max: max as u64
        })
    );
}

// ----- the corpus -----------------------------------------------------------

const XSLT_NAMESPACE: &str = "http://www.w3.org/1999/XSL/Transform";

/// The namespaces in scope on one element of a stylesheet, as XSLT uses them
/// for the expressions in that element's attributes.
struct InScope<'d> {
    doc: &'d Document,
    element: NodeId,
}

impl NamespaceResolver for InScope<'_> {
    fn namespace_uri(&self, prefix: &str) -> Option<&str> {
        self.doc
            .namespaces(self.element)
            .find(|&ns| self.doc.local_name(ns) == prefix)
            .map(|ns| self.doc.value(ns))
    }
}

#[test]
fn every_corpus_expression_evaluates_against_its_input_document() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let parser = XmlRsParser::with_secure_defaults();
    let mut stylesheets: Vec<_> = fs::read_dir(&corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "xsl"))
        .collect();
    stylesheets.sort();
    let (mut expressions, mut needs_functions_or_variables) = (0, 0);
    let (mut evaluations, mut nodes_selected) = (0, 0);
    for xsl_path in &stylesheets {
        let xsl = parser
            .parse(&fs::read_to_string(xsl_path).unwrap())
            .unwrap();
        let input = parser
            .parse(&fs::read_to_string(xsl_path.with_extension("xml")).unwrap())
            .unwrap();
        // XSLT would evaluate these at the nodes its templates match. Trying
        // every element and the root covers those and more.
        let context_nodes: Vec<_> = input
            .all_nodes()
            .filter(|&id| matches!(input.kind(id), NodeKind::Root | NodeKind::Element))
            .collect();
        for element in xsl.all_nodes() {
            if xsl.kind(element) != NodeKind::Element
                || xsl.namespace_uri(element) != Some(XSLT_NAMESPACE)
            {
                continue;
            }
            for attribute in ["select", "test"] {
                let Some(attr) = xsl.attribute_by_name(element, attribute) else {
                    continue;
                };
                let source = xsl.value(attr);
                let expr = parse(source).unwrap();
                let namespaces = InScope { doc: &xsl, element };
                let ctx = Context::new(&input).with_namespaces(&namespaces);
                expressions += 1;
                let mut needs = false;
                for &node in &context_nodes {
                    evaluations += 1;
                    match evaluate(&expr, &ctx.with_node(NodeRef::primary(node))) {
                        Ok(Value::NodeSet(nodes)) => nodes_selected += nodes.len(),
                        Ok(_) => {}
                        // The core functions arrive in Step 2.5 and XSLT
                        // variables in Step 3.
                        Err(
                            XPathError::UnknownFunction { .. }
                            | XPathError::UndefinedVariable { .. },
                        ) => {
                            needs = true;
                        }
                        Err(other) => panic!("{}: {source:?} failed: {other}", xsl_path.display()),
                    }
                }
                needs_functions_or_variables += usize::from(needs);
            }
        }
    }
    assert_eq!(stylesheets.len(), 20);
    assert_eq!(expressions, 78);
    // Counted when this test was written. A corpus change moves them, and so
    // do the core functions in Step 2.5.
    assert_eq!(evaluations, 641);
    assert_eq!(nodes_selected, 153);
    assert_eq!(needs_functions_or_variables, 16);
}
