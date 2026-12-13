#![no_main]

use jits_xslt_tree::{Document, NodeKind, XmlParser, XmlRsParser};
use libfuzzer_sys::fuzz_target;

/// Touches every accessor so the tree code is fuzzed along with the parser,
/// and checks invariants that must hold for any successfully parsed document.
fn walk(doc: &Document) {
    let mut text_len = 0usize;
    for id in doc.all_nodes() {
        let _ = (doc.parent(id), doc.prev_sibling(id), doc.next_sibling(id));
        let _ = (
            doc.local_name(id),
            doc.namespace_uri(id),
            doc.qualified_name(id),
        );
        assert!(doc.children(id).all(|c| doc.parent(c) == Some(id)));
        assert!(doc
            .attributes(id)
            .chain(doc.namespaces(id))
            .all(|a| doc.parent(a) == Some(id)));
        if doc.kind(id) == NodeKind::Text {
            text_len += doc.value(id).len();
        }
    }
    assert_eq!(doc.string_value(doc.root()).len(), text_len);
}

fuzz_target!(|data: &[u8]| {
    let parser = XmlRsParser::with_secure_defaults();
    // The byte entry point detects encodings and byte-order marks itself.
    if let Ok(doc) = parser.parse_bytes(data) {
        walk(&doc);
    }
    if let Ok(xml) = std::str::from_utf8(data) {
        if let Ok(doc) = parser.parse(xml) {
            walk(&doc);
        }
    }
});
