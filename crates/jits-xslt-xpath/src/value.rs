//! The four XPath 1.0 data types and the conversions between them (§1, §4).

use jits_xslt_tree::{DocId, Document, DocumentStore, NodeRef};

/// The result of evaluating an expression.
///
/// A `NodeSet` is always sorted in ascending [`NodeRef`] order and never
/// holds the same node twice. Within a document that is document order, and
/// the nodes of different documents follow each other in [`DocId`] order.
/// The evaluator keeps to this, and it sorts node-sets that come from
/// variables and functions. Use [`Value::node_set`] to build one from nodes
/// in any order.
///
/// Every node must belong to a document in the [`DocumentStore`] of the
/// context it is used with.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// An unordered collection of nodes without duplicates, stored in
    /// document order.
    NodeSet(Vec<NodeRef>),
    /// `true` or `false`.
    Boolean(bool),
    /// A double-precision IEEE 754 number, including `NaN`, both infinities
    /// and negative zero.
    Number(f64),
    /// A sequence of characters.
    String(String),
}

impl Value {
    /// A node-set from nodes in any order: sorts them into document order and
    /// removes duplicates.
    #[must_use]
    pub fn node_set(mut nodes: Vec<NodeRef>) -> Self {
        if !is_document_order(&nodes) {
            nodes.sort_unstable();
            nodes.dedup();
        }
        Self::NodeSet(nodes)
    }

    /// The type's name with an article, for error messages: `a node-set`,
    /// `a boolean`, `a number` or `a string`.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::NodeSet(_) => "a node-set",
            Self::Boolean(_) => "a boolean",
            Self::Number(_) => "a number",
            Self::String(_) => "a string",
        }
    }

    /// XPath `boolean()` (§4.3): a node-set is true when it is not empty, a
    /// number when it is neither zero nor `NaN`, a string when it is not empty.
    #[must_use]
    pub fn to_boolean(&self) -> bool {
        match self {
            Self::NodeSet(nodes) => !nodes.is_empty(),
            Self::Boolean(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.is_empty(),
        }
    }

    /// XPath `number()` (§4.4). A string must be a number in the XPath
    /// grammar, with an optional `-` and whitespace around it, or it gives
    /// `NaN`: there is no `+` and no exponent. A node-set converts the
    /// string-value of its first node, so an empty node-set gives `NaN`.
    /// `true` is 1, `false` is 0.
    ///
    /// `docs` holds the nodes' documents. A [`Document`] is a store of one,
    /// so `value.to_number(&doc)` works for nodes of a single document.
    ///
    /// # Panics
    ///
    /// Panics if the first node of a node-set belongs to no document in
    /// `docs`.
    #[must_use]
    pub fn to_number(&self, docs: &dyn DocumentStore) -> f64 {
        match self {
            Self::NodeSet(nodes) => nodes.first().map_or(f64::NAN, |&first| {
                string_to_number(&string_value(docs, first))
            }),
            Self::Boolean(b) => f64::from(u8::from(*b)),
            Self::Number(n) => *n,
            Self::String(s) => string_to_number(s),
        }
    }

    /// XPath `string()` (§4.2). A node-set gives the string-value of its first
    /// node, or `""` when it is empty. A number is written in plain decimal
    /// notation with the fewest digits that read back as the same number,
    /// never with an exponent; the special values are `NaN`, `Infinity`,
    /// `-Infinity`, and `0` for both zeros.
    ///
    /// `docs` holds the nodes' documents, as for [`to_number`](Self::to_number).
    ///
    /// # Panics
    ///
    /// Panics if the first node of a node-set belongs to no document in
    /// `docs`.
    #[must_use]
    pub fn to_string(&self, docs: &dyn DocumentStore) -> String {
        match self {
            Self::NodeSet(nodes) => nodes
                .first()
                .map_or_else(String::new, |&first| string_value(docs, first)),
            Self::Boolean(b) => b.to_string(),
            Self::Number(n) => number_to_string(*n),
            Self::String(s) => s.clone(),
        }
    }
}

/// Whether `nodes` is sorted in document order without duplicates.
pub(crate) fn is_document_order(nodes: &[NodeRef]) -> bool {
    nodes.windows(2).all(|pair| pair[0] < pair[1])
}

/// The document `doc` in `docs`.
///
/// # Panics
///
/// Panics if `docs` does not hold it. Every node in a value must belong to a
/// document in the store it is used with.
pub(crate) fn document_in(docs: &dyn DocumentStore, doc: DocId) -> &Document {
    docs.document(doc)
        .unwrap_or_else(|| panic!("{doc:?} is not in the document store"))
}

/// The string-value of `node`, from its own document in `docs`.
fn string_value(docs: &dyn DocumentStore, node: NodeRef) -> String {
    document_in(docs, node.doc).string_value(node.node)
}

/// Converts a string to a number the way XPath `number()` does (§4.4).
///
/// The string must be optional whitespace, an optional `-`, a number in the
/// XPath grammar (`Digits ('.' Digits?)? | '.' Digits`) and optional
/// whitespace; anything else is `NaN`. So there is no `+`, no exponent (`1e5`
/// is `NaN`), and no `Infinity` or `NaN` spelled out. Whitespace means the
/// four XML whitespace characters only. The result is the nearest double, as
/// IEEE 754 rounding requires, so a very long digit string gives infinity.
pub(crate) fn string_to_number(s: &str) -> f64 {
    let s = s.trim_matches(is_xml_whitespace);
    let digits = s.strip_prefix('-').unwrap_or(s);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let has_digit = !whole.is_empty() || !fraction.is_empty();
    if has_digit && all_digits(whole) && all_digits(fraction) {
        // Rust's parser accepts this grammar (`5.`, `.5` and `-.5` included)
        // and rounds to the nearest double.
        s.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// Whether `c` is XML whitespace (the `S` production): space, tab, carriage
/// return or line feed. XPath means these four wherever it says whitespace;
/// Rust's `char::is_whitespace` would also take a no-break space and others.
pub(crate) fn is_xml_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Writes a number the way XPath `string()` does (§4.2): `NaN`, `Infinity`,
/// `-Infinity`, `0` for both zeros, integers without a decimal point, and
/// other numbers in plain decimal notation with the fewest digits that read
/// back as the same number. There is never an exponent, so `1e21` is written
/// as a 1 followed by 21 zeros.
pub(crate) fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_owned()
    } else if n == 0.0 {
        // Both 0 and -0.
        "0".to_owned()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else {
        // Rust's `Display` for `f64` already writes the shortest round-trip
        // digits, never uses an exponent, and leaves out `.0` on integers.
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use jits_xslt_tree::{DocumentPool, NodeId, XmlParser, XmlRsParser};

    use super::*;

    #[test]
    fn strings_convert_to_numbers_only_in_the_xpath_grammar() {
        for (text, expected) in [
            ("12", 12.0),
            ("  12\t\r\n", 12.0),
            ("-3.5", -3.5),
            ("0012.50", 12.5),
            (".5", 0.5),
            ("5.", 5.0),
            ("-.5", -0.5),
        ] {
            assert_eq!(string_to_number(text), expected, "{text:?}");
        }
        for text in [
            "", " ", "-", ".", "-.", "+1", "1e5", "1E5", "Infinity", "NaN", "inf", "1 2", "- 1",
            "1.2.3", "0x10", "1,5", "\u{a0}1", "1\u{a0}", "١",
        ] {
            assert!(string_to_number(text).is_nan(), "{text:?}");
        }
    }

    #[test]
    fn negative_zero_and_huge_numbers_follow_ieee_754() {
        let negative_zero = string_to_number("-0");
        assert_eq!(negative_zero, 0.0);
        assert!(negative_zero.is_sign_negative());
        assert_eq!(string_to_number(&"9".repeat(400)), f64::INFINITY);
        assert_eq!(
            string_to_number(&format!("-{}", "9".repeat(400))),
            f64::NEG_INFINITY
        );
    }

    #[test]
    fn numbers_convert_to_strings_without_exponents() {
        for (n, expected) in [
            (f64::NAN, "NaN"),
            (0.0, "0"),
            (-0.0, "0"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
            (3.0, "3"),
            (-3.0, "-3"),
            (2.5, "2.5"),
            (-0.5, "-0.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1000000000000000000000"),
            (1e-7, "0.0000001"),
            (1.0 / 3.0, "0.3333333333333333"),
        ] {
            assert_eq!(number_to_string(n), expected, "{n:?}");
        }
    }

    #[test]
    fn booleans_follow_section_4_3() {
        assert!(!Value::NodeSet(vec![]).to_boolean());
        assert!(Value::NodeSet(vec![NodeRef::primary(NodeId::ROOT)]).to_boolean());
        assert!(!Value::Number(0.0).to_boolean());
        assert!(!Value::Number(-0.0).to_boolean());
        assert!(!Value::Number(f64::NAN).to_boolean());
        assert!(Value::Number(-1.0).to_boolean());
        assert!(!Value::String(String::new()).to_boolean());
        assert!(Value::String("false".to_owned()).to_boolean());
    }

    #[test]
    fn node_set_sorts_by_document_then_node_and_removes_duplicates() {
        let other = |id| NodeRef::new(DocId(1), NodeId(id));
        let primary = |id| NodeRef::primary(NodeId(id));
        let set = Value::node_set(vec![other(1), primary(3), primary(1), other(1), primary(2)]);
        assert_eq!(
            set,
            Value::NodeSet(vec![primary(1), primary(2), primary(3), other(1)])
        );
    }

    #[test]
    fn a_node_set_converts_through_its_first_nodes_own_document() {
        let parser = XmlRsParser::with_secure_defaults();
        let mut pool = DocumentPool::new();
        pool.add(parser.parse("<a>first</a>").unwrap());
        let second = pool.add(parser.parse("<b>2.5</b>").unwrap());
        let set = Value::NodeSet(vec![NodeRef::new(second, NodeId::ROOT)]);
        assert_eq!(set.to_string(&pool), "2.5");
        assert_eq!(set.to_number(&pool), 2.5);
    }

    #[test]
    #[should_panic(expected = "DocId(1) is not in the document store")]
    fn a_node_of_a_document_outside_the_store_is_a_bug() {
        let doc = Document::default();
        let set = Value::NodeSet(vec![NodeRef::new(DocId(1), NodeId::ROOT)]);
        let _ = set.to_string(&doc);
    }

    #[test]
    fn empty_node_sets_convert_to_nan_and_the_empty_string() {
        let doc = Document::default();
        let empty = Value::NodeSet(vec![]);
        assert!(empty.to_number(&doc).is_nan());
        assert_eq!(empty.to_string(&doc), "");
        assert_eq!(Value::Boolean(true).to_number(&doc), 1.0);
        assert_eq!(Value::Boolean(false).to_string(&doc), "false");
    }
}
