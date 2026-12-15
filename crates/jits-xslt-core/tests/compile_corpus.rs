use std::path::PathBuf;

use jits_xslt_core::{EngineConfig, Stylesheet};

#[test]
fn all_corpus_stylesheets_compile_and_produce_template_rules() {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut stylesheets: Vec<_> = std::fs::read_dir(&corpus)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", corpus.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "xsl"))
        .collect();
    stylesheets.sort();
    assert_eq!(
        stylesheets.len(),
        20,
        "expected the reviewed 20-file corpus"
    );

    for path in stylesheets {
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let stylesheet = Stylesheet::compile(&source, &EngineConfig::secure_defaults())
            .unwrap_or_else(|error| panic!("{} failed to compile: {error}", path.display()));
        assert!(
            !stylesheet.template_rules().is_empty(),
            "{} compiled without a template rule",
            path.display()
        );
    }
}

#[test]
fn recursive_string_replace_executes_the_real_world_corpus_case() {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let stylesheet_source = std::fs::read_to_string(corpus.join("15-recursive-string-replace.xsl"))
        .expect("read recursive string replacement stylesheet");
    let input = std::fs::read_to_string(corpus.join("15-recursive-string-replace.xml"))
        .expect("read recursive string replacement input");
    let stylesheet = Stylesheet::compile(&stylesheet_source, &EngineConfig::secure_defaults())
        .expect("compile recursive string replacement stylesheet");

    assert_eq!(
        stylesheet
            .transform(&input)
            .expect("run recursive replacement"),
        "jits-xslt is fast; jits-xslt is in C."
    );
}
