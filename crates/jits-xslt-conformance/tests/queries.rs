//! `--queries` mode: query files load strictly and evaluate like cases.

use std::fs;
use std::path::PathBuf;

use jits_xslt_conformance::run::{evaluate_query, Actual};
use jits_xslt_conformance::suite::load_queries;

/// A fresh directory with one document, `doc.xml`, and a query file.
fn setup(name: &str, queries: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "jits-xslt-conformance-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/doc.xml"), "<a><b>one</b><b>two</b></a>").unwrap();
    let file = dir.join("queries.json");
    fs::write(&file, queries).unwrap();
    file
}

#[test]
fn queries_are_evaluated_at_their_contexts() {
    let file = setup(
        "evaluate",
        r#"{
          "documents": "docs",
          "queries": [
            { "id": "root", "doc": "doc.xml", "expr": "count(//b)" },
            { "id": "second", "doc": "doc.xml", "context": "(//*)[3]", "expr": "string(.)" },
            { "id": "nodes", "doc": "doc.xml", "context": "/a", "expr": "b" }
          ]
        }"#,
    );
    let queries = load_queries(&file).unwrap();
    let results: Vec<(&str, Actual)> = queries
        .queries
        .iter()
        .map(|(id, query)| {
            (
                id.as_str(),
                evaluate_query(query, &queries.documents).unwrap(),
            )
        })
        .collect();
    assert_eq!(results[0], ("root", Actual::Number(2.0)));
    assert_eq!(results[1], ("second", Actual::String("two".to_owned())));
    let Actual::Nodes(nodes) = &results[2].1 else {
        panic!("{:?}", results[2]);
    };
    let paths: Vec<&str> = nodes.iter().map(|node| node.path.as_str()).collect();
    assert_eq!(paths, ["/a/b[1]", "/a/b[2]"]);
    fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn a_query_file_is_read_strictly() {
    for (name, text) in [
        (
            "duplicate",
            r#"{"documents": "docs", "queries": [
            {"id": "q", "doc": "doc.xml", "expr": "1"},
            {"id": "q", "doc": "doc.xml", "expr": "2"}]}"#,
        ),
        (
            "unknown-key",
            r#"{"documents": "docs", "queries": [
            {"id": "q", "doc": "doc.xml", "expr": "1", "expect": {"number": 1}}]}"#,
        ),
        (
            "no-doc",
            r#"{"documents": "docs", "queries": [{"id": "q", "expr": "1"}]}"#,
        ),
        (
            "missing-doc",
            r#"{"documents": "docs", "queries": [
            {"id": "q", "doc": "other.xml", "expr": "1"}]}"#,
        ),
        ("no-documents", r#"{"queries": []}"#),
    ] {
        let file = setup(name, text);
        assert!(load_queries(&file).is_err(), "{name} loaded");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
