//! Every real-world `.xml` and `.xsl` file in `corpus/` must parse (Step 2.2).

mod common;

use std::path::PathBuf;

use common::assert_links_consistent;
use jits_xslt_tree::{XmlParser, XmlRsParser};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

#[test]
fn every_corpus_file_parses() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir())
        .expect("corpus directory must exist")
        .map(|e| e.expect("readable dir entry").path())
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("xml" | "xsl")))
        .collect();
    files.sort();
    assert_eq!(files.len(), 40, "expected 20 .xml + 20 .xsl files");

    let parser = XmlRsParser::with_secure_defaults();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("corpus files are UTF-8");
        let doc = parser
            .parse(&text)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(doc.document_element().is_some(), "{}", path.display());
        assert_links_consistent(&doc);
        // The byte-oriented entry point must agree with the &str one.
        let from_bytes = parser.parse_bytes(text.as_bytes()).unwrap();
        assert_eq!(
            from_bytes.node_count(),
            doc.node_count(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn stylesheets_get_the_xsl_namespace() {
    let text = std::fs::read_to_string(corpus_dir().join("08-muenchian-grouping.xsl")).unwrap();
    let doc = XmlRsParser::with_secure_defaults().parse(&text).unwrap();
    let root = doc.document_element().unwrap();
    assert_eq!(
        doc.namespace_uri(root),
        Some("http://www.w3.org/1999/XSL/Transform")
    );
    assert_eq!(doc.local_name(root), "stylesheet");
}
